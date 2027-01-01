//! Passive modifier-state instrumentation for input diagnosis.

use std::collections::HashMap;
#[cfg(windows)]
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

#[cfg(test)]
use serde_json::Value;

#[cfg(windows)]
use windows::Win32::UI::Accessibility::STICKYKEYS;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, VIRTUAL_KEY, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT,
};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETSTICKYKEYS, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};

use crate::keymap::{ModKind, modifier_held_via_os};

const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(2);
const MAX_KEYS_PER_EVENT: usize = 8;

#[cfg(windows)]
static UI_THREAD_ID: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ModifierLevels {
    ctrl: bool,
    shift: bool,
    alt: bool,
}

impl ModifierLevels {
    fn from_egui(modifiers: egui::Modifiers) -> Self {
        Self {
            ctrl: modifiers.ctrl,
            shift: modifiers.shift,
            alt: modifiers.alt,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SidedModifierLevels {
    lctrl: bool,
    rctrl: bool,
    lshift: bool,
    rshift: bool,
    lalt: bool,
    ralt: bool,
}

impl SidedModifierLevels {
    #[cfg(windows)]
    fn from_key_state(mut key_state: impl FnMut(VIRTUAL_KEY) -> bool) -> Self {
        Self {
            lctrl: key_state(VK_LCONTROL),
            rctrl: key_state(VK_RCONTROL),
            lshift: key_state(VK_LSHIFT),
            rshift: key_state(VK_RSHIFT),
            lalt: key_state(VK_LMENU),
            ralt: key_state(VK_RMENU),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SidedModifierSnapshot {
    async_state: SidedModifierLevels,
    sync_state: SidedModifierLevels,
}

impl SidedModifierSnapshot {
    fn extend_fields(self, fields: &mut Vec<(&'static str, mimageviewer_safe_log::SafeValue)>) {
        fields.extend([
            ("async_lctrl", crate::perf_value!(self.async_state.lctrl)),
            ("async_rctrl", crate::perf_value!(self.async_state.rctrl)),
            ("async_lshift", crate::perf_value!(self.async_state.lshift)),
            ("async_rshift", crate::perf_value!(self.async_state.rshift)),
            ("async_lalt", crate::perf_value!(self.async_state.lalt)),
            ("async_ralt", crate::perf_value!(self.async_state.ralt)),
            ("sync_lctrl", crate::perf_value!(self.sync_state.lctrl)),
            ("sync_rctrl", crate::perf_value!(self.sync_state.rctrl)),
            ("sync_lshift", crate::perf_value!(self.sync_state.lshift)),
            ("sync_rshift", crate::perf_value!(self.sync_state.rshift)),
            ("sync_lalt", crate::perf_value!(self.sync_state.lalt)),
            ("sync_ralt", crate::perf_value!(self.sync_state.ralt)),
        ]);
    }

    pub(crate) fn into_safe_fields(self) -> mimageviewer_safe_log::SafeFields {
        let mut fields = Vec::with_capacity(12);
        self.extend_fields(&mut fields);
        mimageviewer_safe_log::SafeFields::from_pairs(fields)
    }
}

#[cfg(windows)]
pub(crate) fn sample_sided_modifier_snapshot() -> SidedModifierSnapshot {
    SidedModifierSnapshot {
        async_state: SidedModifierLevels::from_key_state(|key| unsafe {
            GetAsyncKeyState(key.0 as i32) < 0
        }),
        sync_state: SidedModifierLevels::from_key_state(|key| unsafe {
            GetKeyState(key.0 as i32) < 0
        }),
    }
}

#[cfg(not(windows))]
pub(crate) fn sample_sided_modifier_snapshot() -> SidedModifierSnapshot {
    SidedModifierSnapshot::default()
}

#[cfg(windows)]
fn sticky_keys_flags() -> Option<u32> {
    let mut sticky_keys = STICKYKEYS {
        cbSize: std::mem::size_of::<STICKYKEYS>() as u32,
        ..STICKYKEYS::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETSTICKYKEYS,
            sticky_keys.cbSize,
            Some((&mut sticky_keys as *mut STICKYKEYS).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()
        .map(|_| sticky_keys.dwFlags.0)
    }
}

#[cfg(not(windows))]
fn sticky_keys_flags() -> Option<u32> {
    None
}

#[cfg(windows)]
pub(crate) fn ui_thread_id() -> u32 {
    UI_THREAD_ID.load(Ordering::Acquire)
}

#[cfg(not(windows))]
pub(crate) fn ui_thread_id() -> u32 {
    0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ModifierSnapshot {
    focused: bool,
    egui: ModifierLevels,
    egui_command: bool,
    os: Option<ModifierLevels>,
    sided: SidedModifierSnapshot,
    sticky_keys_flags: Option<u32>,
}

impl ModifierSnapshot {
    fn from_raw_input(ctx: &egui::Context, input: &egui::RawInput) -> Self {
        let modifiers = input.events.iter().fold(
            ctx.input_for(input.viewport_id, |i| i.modifiers),
            |current, event| match event {
                egui::Event::ModifiersChanged(modifiers) => *modifiers,
                _ => current,
            },
        );
        Self::new(input.viewport_id, input.focused, modifiers)
    }

    fn from_context(ctx: &egui::Context) -> Self {
        let (focused, modifiers) =
            ctx.input(|input| (input.viewport().focused.unwrap_or(true), input.modifiers));
        Self::new(ctx.viewport_id(), focused, modifiers)
    }

    fn new(viewport_id: egui::ViewportId, focused: bool, modifiers: egui::Modifiers) -> Self {
        let egui = ModifierLevels::from_egui(modifiers);
        let permit =
            crate::keyboard_input::focused_key_state_permit_for_viewport(viewport_id, focused);
        let os = permit.map(|permit| ModifierLevels {
            ctrl: modifier_held_via_os(permit, ModKind::Ctrl),
            shift: modifier_held_via_os(permit, ModKind::Shift),
            alt: modifier_held_via_os(permit, ModKind::Alt),
        });
        Self {
            focused,
            egui,
            egui_command: modifiers.command,
            os,
            sided: sample_sided_modifier_snapshot(),
            sticky_keys_flags: sticky_keys_flags(),
        }
    }
}

const fn modifier_levels_diverged(egui: ModifierLevels, os: ModifierLevels) -> bool {
    egui.ctrl != os.ctrl || egui.shift != os.shift || egui.alt != os.alt
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ModifierProbeTrigger {
    KeyEvent,
    Wheel,
    Heartbeat,
}

impl ModifierProbeTrigger {
    const fn as_str(self) -> &'static str {
        match self {
            Self::KeyEvent => "key_event",
            Self::Wheel => "wheel",
            Self::Heartbeat => "heartbeat",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ModifierProbeFrame {
    keys: Vec<mimageviewer_safe_log::SafeText>,
    wheel: bool,
}

impl ModifierProbeFrame {
    fn key_values(&self) -> mimageviewer_safe_log::SafeValue {
        mimageviewer_safe_log::SafeValue::array(self.keys.iter().map(|key| crate::perf_value!(key)))
    }

    fn from_raw_input(input: &egui::RawInput) -> Self {
        let mut keys = Vec::new();
        let mut wheel = false;
        for event in &input.events {
            match event {
                egui::Event::Key {
                    key,
                    pressed,
                    modifiers,
                    ..
                } if keys.len() < MAX_KEYS_PER_EVENT => {
                    let label = if crate::focus_debug::non_printable_key(*key)
                        || crate::focus_debug::diagnostic_chord(*key, *modifiers)
                    {
                        crate::focus_debug::key_label(*key)
                    } else {
                        crate::safe_format!("printable")
                    };
                    keys.push(crate::safe_format!(
                        "{label}:{}",
                        if *pressed { "pressed" } else { "released" }
                    ));
                }
                egui::Event::MouseWheel { .. } => wheel = true,
                _ => {}
            }
        }
        Self { keys, wheel }
    }
}

#[cfg(test)]
#[test]
fn printable_key_sequences_have_identical_probe_records() {
    fn frame(keys: [egui::Key; 3]) -> ModifierProbeFrame {
        let mut input = egui::RawInput::default();
        for key in keys {
            for pressed in [true, false] {
                input.events.push(egui::Event::Key {
                    key,
                    physical_key: Some(key),
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        ModifierProbeFrame::from_raw_input(&input)
    }
    let aba = frame([egui::Key::A, egui::Key::B, egui::Key::A]);
    let abc = frame([egui::Key::A, egui::Key::B, egui::Key::C]);
    assert_eq!(aba, abc);
    assert_eq!(aba.key_values().as_value(), abc.key_values().as_value());
    assert_eq!(
        aba.key_values().as_value(),
        &serde_json::json!([
            "printable:pressed",
            "printable:released",
            "printable:pressed",
            "printable:released",
            "printable:pressed",
            "printable:released"
        ])
    );
    assert_eq!(aba.keys[0].as_str(), "printable:pressed");
    assert_eq!(aba.keys[1].as_str(), "printable:released");
    let navigation = frame([egui::Key::ArrowRight, egui::Key::A, egui::Key::B]);
    assert_eq!(navigation.keys[0].as_str(), "ArrowRight:pressed");
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ModifierProbeEmission {
    trigger: ModifierProbeTrigger,
    frame: ModifierProbeFrame,
    snapshot: ModifierSnapshot,
}

#[derive(Clone, Copy, Debug)]
struct ViewportProbeTiming {
    last_emit_at: Instant,
    last_emitted_frame_token: Option<u64>,
}

#[derive(Default)]
struct ModifierProbeState {
    viewports: HashMap<egui::ViewportId, ViewportProbeTiming>,
}

impl ModifierProbeState {
    fn next(
        &mut self,
        viewport_id: egui::ViewportId,
        frame_token: Option<u64>,
        now: Instant,
        frame: &ModifierProbeFrame,
    ) -> Option<ModifierProbeTrigger> {
        let timing = self
            .viewports
            .entry(viewport_id)
            .or_insert(ViewportProbeTiming {
                last_emit_at: now,
                last_emitted_frame_token: None,
            });
        if frame_token.is_some() && timing.last_emitted_frame_token == frame_token {
            return None;
        }

        // The trigger is deliberately decided only from input-event presence and elapsed time.
        // The modifier snapshot is payload and cannot suppress the event.
        let trigger = if !frame.keys.is_empty() {
            ModifierProbeTrigger::KeyEvent
        } else if frame.wheel {
            ModifierProbeTrigger::Wheel
        } else if now.saturating_duration_since(timing.last_emit_at) >= HEARTBEAT_INTERVAL {
            ModifierProbeTrigger::Heartbeat
        } else {
            return None;
        };

        timing.last_emit_at = now;
        timing.last_emitted_frame_token = frame_token;
        Some(trigger)
    }
}

#[derive(Default)]
struct ModifierProbePlugin {
    state: ModifierProbeState,
}

impl egui::Plugin for ModifierProbePlugin {
    fn debug_name(&self) -> &'static str {
        "miv_modifier_probe"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        if !crate::perf::is_enabled() {
            return;
        }
        let frame = ModifierProbeFrame::from_raw_input(input);
        let frame_token = input.time.map(f64::to_bits);
        if let Some(trigger) =
            self.state
                .next(input.viewport_id, frame_token, Instant::now(), &frame)
        {
            let snapshot = ModifierSnapshot::from_raw_input(ctx, input);
            let emission = ModifierProbeEmission {
                trigger,
                frame,
                snapshot,
            };
            emit_modifier_probe(input.viewport_id, emission);
        }
    }
}

pub(crate) fn install(ctx: &egui::Context) {
    #[cfg(windows)]
    UI_THREAD_ID.store(
        unsafe { windows::Win32::System::Threading::GetCurrentThreadId() },
        Ordering::Release,
    );
    ctx.add_plugin(ModifierProbePlugin::default());
}

pub(crate) fn record_modified_action(
    ctx: &egui::Context,
    action: &'static str,
    source: &'static str,
) {
    if !crate::perf::is_enabled() {
        return;
    }
    let snapshot = ModifierSnapshot::from_context(ctx);
    let mut fields = snapshot_fields(viewport_label(ctx.viewport_id()), snapshot);
    fields.push(("action", crate::perf_value!(action)));
    fields.push(("source", crate::perf_value!(source)));
    crate::perf_event!(
        "input",
        "modified_action",
        seq = 0,
        mimageviewer_safe_log::SafeFields::from_pairs(fields)
    );
}

fn emit_modifier_probe(viewport_id: egui::ViewportId, emission: ModifierProbeEmission) {
    let mut fields = snapshot_fields(viewport_label(viewport_id), emission.snapshot);
    fields.push(("keys", emission.frame.key_values()));
    fields.push(("wheel", crate::perf_value!(emission.frame.wheel)));
    fields.push(("trigger", crate::perf_value!(emission.trigger.as_str())));
    crate::perf_event!(
        "input",
        "modifier_probe",
        seq = 0,
        mimageviewer_safe_log::SafeFields::from_pairs(fields)
    );
}

fn snapshot_fields(
    viewport: &'static str,
    snapshot: ModifierSnapshot,
) -> Vec<(&'static str, mimageviewer_safe_log::SafeValue)> {
    let mut fields = vec![
        ("viewport", crate::perf_value!(viewport)),
        ("focused", crate::perf_value!(snapshot.focused)),
        ("egui_ctrl", crate::perf_value!(snapshot.egui.ctrl)),
        ("egui_shift", crate::perf_value!(snapshot.egui.shift)),
        ("egui_alt", crate::perf_value!(snapshot.egui.alt)),
        ("egui_command", crate::perf_value!(snapshot.egui_command)),
        ("permit", crate::perf_value!(snapshot.os.is_some())),
        (
            "sticky_keys_flags",
            crate::perf_value!(snapshot.sticky_keys_flags),
        ),
    ];
    snapshot.sided.extend_fields(&mut fields);
    if let Some(os) = snapshot.os {
        fields.extend([
            ("os_ctrl", crate::perf_value!(os.ctrl)),
            ("os_shift", crate::perf_value!(os.shift)),
            ("os_alt", crate::perf_value!(os.alt)),
            (
                "diverged",
                crate::perf_value!(modifier_levels_diverged(snapshot.egui, os)),
            ),
        ]);
    }
    fields
}

fn viewport_label(viewport_id: egui::ViewportId) -> &'static str {
    if viewport_id == egui::ViewportId::ROOT {
        "main"
    } else {
        "fullscreen"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels(bits: u8) -> ModifierLevels {
        ModifierLevels {
            ctrl: bits & 0b001 != 0,
            shift: bits & 0b010 != 0,
            alt: bits & 0b100 != 0,
        }
    }

    fn snapshot(value: bool) -> ModifierSnapshot {
        ModifierSnapshot {
            focused: true,
            egui: ModifierLevels {
                ctrl: value,
                shift: value,
                alt: value,
            },
            egui_command: value,
            os: Some(ModifierLevels {
                ctrl: value,
                shift: value,
                alt: value,
            }),
            sided: SidedModifierSnapshot {
                async_state: SidedModifierLevels {
                    lctrl: value,
                    rctrl: value,
                    lshift: value,
                    rshift: value,
                    lalt: value,
                    ralt: value,
                },
                sync_state: SidedModifierLevels {
                    lctrl: !value,
                    rctrl: !value,
                    lshift: !value,
                    rshift: !value,
                    lalt: !value,
                    ralt: !value,
                },
            },
            sticky_keys_flags: Some(if value { 0x0000_01ff } else { 0 }),
        }
    }

    fn next_emission(
        state: &mut ModifierProbeState,
        viewport: egui::ViewportId,
        frame_token: Option<u64>,
        now: Instant,
        frame: ModifierProbeFrame,
        snapshot: ModifierSnapshot,
    ) -> Option<ModifierProbeEmission> {
        state
            .next(viewport, frame_token, now, &frame)
            .map(|trigger| ModifierProbeEmission {
                trigger,
                frame,
                snapshot,
            })
    }

    #[test]
    fn modifier_divergence_truth_table() {
        for egui_bits in 0_u8..8 {
            for os_bits in 0_u8..8 {
                assert_eq!(
                    modifier_levels_diverged(levels(egui_bits), levels(os_bits)),
                    egui_bits != os_bits
                );
            }
        }
    }

    #[test]
    fn modifier_probe_snapshot_fields_include_sided_async_sync_and_sticky_flags() {
        let fields = snapshot_fields("main", snapshot(true))
            .into_iter()
            .map(|(name, value)| (name, value.into_value()))
            .collect::<HashMap<_, _>>();

        for name in [
            "async_lctrl",
            "async_rctrl",
            "async_lshift",
            "async_rshift",
            "async_lalt",
            "async_ralt",
        ] {
            assert_eq!(fields.get(name), Some(&Value::Bool(true)), "{name}");
        }
        for name in [
            "sync_lctrl",
            "sync_rctrl",
            "sync_lshift",
            "sync_rshift",
            "sync_lalt",
            "sync_ralt",
        ] {
            assert_eq!(fields.get(name), Some(&Value::Bool(false)), "{name}");
        }
        assert_eq!(
            fields.get("sticky_keys_flags"),
            Some(&Value::from(0x0000_01ff_u32))
        );
    }

    #[test]
    fn modifier_probe_triggers_ignore_modifier_values() {
        let viewport = egui::ViewportId::ROOT;
        let start = Instant::now();
        for modifier_value in [false, true] {
            let mut state = ModifierProbeState::default();
            let emission = next_emission(
                &mut state,
                viewport,
                Some(1),
                start,
                ModifierProbeFrame {
                    keys: vec![crate::safe_format!("printable:pressed")],
                    wheel: false,
                },
                snapshot(modifier_value),
            );
            assert_eq!(emission.unwrap().trigger, ModifierProbeTrigger::KeyEvent);

            let mut state = ModifierProbeState::default();
            let emission = next_emission(
                &mut state,
                viewport,
                Some(1),
                start,
                ModifierProbeFrame {
                    keys: Vec::new(),
                    wheel: true,
                },
                snapshot(modifier_value),
            );
            assert_eq!(emission.unwrap().trigger, ModifierProbeTrigger::Wheel);

            let mut state = ModifierProbeState::default();
            assert!(
                next_emission(
                    &mut state,
                    viewport,
                    Some(1),
                    start,
                    ModifierProbeFrame::default(),
                    snapshot(modifier_value),
                )
                .is_none()
            );
            let emission = next_emission(
                &mut state,
                viewport,
                Some(2),
                start + HEARTBEAT_INTERVAL,
                ModifierProbeFrame::default(),
                snapshot(modifier_value),
            );
            assert_eq!(emission.unwrap().trigger, ModifierProbeTrigger::Heartbeat);
        }
    }

    #[test]
    fn modifier_probe_heartbeat_does_not_request_repaint() {
        let production_source = include_str!("modifier_probe.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        assert!(!production_source.contains("request_repaint"));
        assert!(!production_source.contains("request_repaint_after"));
    }
}
