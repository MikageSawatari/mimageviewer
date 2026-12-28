//! KeyPick input: adapters build ordered presses; one pure rule decides the result.
use super::*;
use crate::keymap::{KeyName, ModKind};
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Key(Result<KeyName, String>),
    Modifier(ModKind),
}
#[derive(Clone, Debug, PartialEq)]
struct Press {
    kind: Kind,
    modifiers: [bool; 3],
}
#[derive(Debug, PartialEq)]
enum Decision {
    None,
    Accept,
    Cancel,
    Select(String, [bool; 3]),
    Reject(String, [bool; 3]),
}
fn decide(
    presses: &[Press],
    selected: bool,
    modifiers_allowed: bool,
    action: KeyAction,
) -> Decision {
    if presses
        .iter()
        .any(|p| p.kind == Kind::Key(Ok(KeyName::Esc)))
    {
        return Decision::Cancel;
    }
    if let Some(press) = presses.iter().find(|p| matches!(p.kind, Kind::Key(_))) {
        let Kind::Key(key) = &press.kind else {
            unreachable!()
        };
        let key = match key {
            Ok(key) => *key,
            Err(reason) => return Decision::Reject(reason.clone(), press.modifiers),
        };
        if matches!(key, KeyName::Enter | KeyName::NumpadEnter)
            && press.modifiers == [false; 3]
            && selected
        {
            return Decision::Accept;
        }
        let [ctrl, shift, alt] = press.modifiers;
        let text = Chord::new(ctrl, shift, alt, key).display_name();
        return match crate::keymap::parse_chord_for_action(action, &text) {
            Ok(_) => Decision::Select(text, press.modifiers),
            Err(error) => Decision::Reject(
                controls::key_input_error_message(&error).into(),
                press.modifiers,
            ),
        };
    }
    if modifiers_allowed {
        if let Some(press) = presses.last() {
            let Kind::Modifier(kind) = press.kind else {
                unreachable!()
            };
            let text = if press.modifiers.iter().filter(|v| **v).count() > 1 {
                ["Ctrl", "Shift", "Alt"]
                    .into_iter()
                    .zip(press.modifiers)
                    .filter_map(|(name, on)| on.then_some(name))
                    .collect::<Vec<_>>()
                    .join("+")
            } else {
                kind.settings_name().into()
            };
            return Decision::Select(text, press.modifiers);
        }
    }
    Decision::None
}
fn bits(modifiers: egui::Modifiers) -> [bool; 3] {
    [modifiers.ctrl, modifiers.shift, modifiers.alt]
}
fn egui_presses(
    events: &[egui::Event],
    final_modifiers: egui::Modifiers,
    held: &mut [bool; 3],
    modifiers_allowed: bool,
) -> Vec<Press> {
    let mut presses = Vec::new();
    let mut previous = *held;
    let mut changed = |now: [bool; 3], presses: &mut Vec<Press>| {
        for (index, kind) in [ModKind::Ctrl, ModKind::Shift, ModKind::Alt]
            .into_iter()
            .enumerate()
        {
            if modifiers_allowed && now[index] && !previous[index] {
                presses.push(Press {
                    kind: Kind::Modifier(kind),
                    modifiers: now,
                });
            }
        }
        previous = now;
    };
    for event in events {
        match event {
            egui::Event::ModifiersChanged(modifiers) => changed(bits(*modifiers), &mut presses),
            // Sided modifier Key events duplicate the modifier-state/native-edge inputs.
            egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } if !matches!(
                key,
                egui::Key::ShiftLeft
                    | egui::Key::ShiftRight
                    | egui::Key::ControlLeft
                    | egui::Key::ControlRight
                    | egui::Key::AltLeft
                    | egui::Key::AltRight
            ) =>
            {
                presses.push(Press {
                    kind: Kind::Key(
                        KeyName::from_egui(*key)
                            .ok_or_else(|| format!("このキーは割り当て対象外です: {key:?}")),
                    ),
                    modifiers: bits(*modifiers),
                })
            }
            _ => {}
        }
    }
    changed(bits(final_modifiers), &mut presses);
    *held = bits(final_modifiers);
    presses
}
#[cfg(windows)]
fn modifier(edge: &crate::key_input::KeyEdge) -> Option<ModKind> {
    Some(match edge.virtual_key {
        0x11 if edge.extended => ModKind::RightCtrl,
        0x10 if edge.scan_code == 0x36 => ModKind::RightShift,
        0x12 if edge.extended => ModKind::RightAlt,
        0x11 | 0xA2 => ModKind::Ctrl,
        0x10 | 0xA0 => ModKind::Shift,
        0x12 | 0xA4 => ModKind::Alt,
        0xA3 => ModKind::RightCtrl,
        0xA1 => ModKind::RightShift,
        0xA5 => ModKind::RightAlt,
        _ => return None,
    })
}
#[cfg(windows)]
fn native_presses(edges: &[crate::key_input::KeyEdge]) -> Vec<Press> {
    edges
        .iter()
        .filter(|e| e.pressed && !e.repeat)
        .map(|edge| Press {
            kind: modifier(edge).map(Kind::Modifier).unwrap_or_else(|| {
                Kind::Key(
                    KeyName::from_win32(edge.virtual_key, edge.scan_code, edge.extended)
                        .ok_or_else(|| {
                            format!(
                                "このキーは割り当て対象外です: VK=0x{:02X}, scan=0x{:02X}",
                                edge.virtual_key, edge.scan_code
                            )
                        }),
                )
            }),
            modifiers: [edge.ctrl, edge.shift, edge.alt],
        })
        .collect()
}
fn presses(ctx: &egui::Context, k: &mut KeyPick) -> Vec<Press> {
    #[cfg(windows)]
    if crate::key_input::is_frame_active(ctx.viewport_id()) {
        let mut edges = Vec::new();
        crate::key_input::consume_key_down(ctx.viewport_id(), false, |edge| {
            edges.push(edge);
            false
        });
        let mut native = native_presses(&edges);
        // Only ordinary egui presses can supplement a native modifier-only frame.
        // Current-frame events are consumed below and never retained for a later frame.
        let egui = ctx.input(|i| egui_presses(&i.events, i.modifiers, &mut k.egui_held, false));
        if !native.iter().any(|p| matches!(p.kind, Kind::Key(_))) {
            native.extend(egui);
        }
        return native;
    }
    ctx.input(|i| egui_presses(&i.events, i.modifiers, &mut k.egui_held, true))
}
pub(super) fn capture(ctx: &egui::Context, k: &mut KeyPick) -> windows::Command {
    let presses = presses(ctx, k);
    let modifiers_allowed = k.purpose == KeyPurpose::Inspect
        || k.action.binding_policy() == crate::keymap::BindingPolicy::SingleModifier;
    let result = decide(
        &presses,
        !k.key_text().is_empty(),
        modifiers_allowed,
        k.action,
    );
    if result == Decision::Cancel && !crate::keyboard_input::app_escape_allowed(ctx) {
        return windows::Command::Popup;
    }
    #[cfg(windows)]
    if crate::key_input::is_frame_active(ctx.viewport_id()) {
        let consume_modifiers =
            modifiers_allowed && !presses.iter().any(|p| matches!(p.kind, Kind::Key(_)));
        crate::key_input::consume_key_down(ctx.viewport_id(), false, |edge| {
            modifier(&edge).is_none() || consume_modifiers
        });
    }
    ctx.input_mut(|i| {
        i.events
            .retain(|event| !matches!(event, egui::Event::Key { pressed: true, .. }))
    });
    match result {
        Decision::None => windows::Command::None,
        Decision::Accept => windows::Command::Accept,
        Decision::Cancel => windows::Command::Cancel,
        Decision::Select(text, modifiers) => {
            k.modifiers = modifiers;
            k.select(text);
            windows::Command::None
        }
        Decision::Reject(reason, modifiers) => {
            k.modifiers = modifiers;
            k.reject(reason);
            windows::Command::None
        }
    }
}
#[cfg(test)]
mod tests;
