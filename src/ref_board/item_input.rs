//! Native message decoding only. Gesture, hit testing and acceptance stay in
//! BoardState; even partial wheel input stores no view or gesture state here.
use super::{
    board_state::{Command, ItemKey, Modifiers, PointerButton},
    geometry::Point,
    model::ItemId,
};

// Win32 wire values kept portable so the production adapter can be tested
// without opening a window or importing USER32.
pub(crate) const KEY_DOWN: u32 = 0x0100;
pub(crate) const MOUSE_MOVE: u32 = 0x0200;
pub(crate) const LEFT_DOWN: u32 = 0x0201;
pub(crate) const LEFT_UP: u32 = 0x0202;
pub(crate) const LEFT_DOUBLE_CLICK: u32 = 0x0203;
pub(crate) const RIGHT_UP: u32 = 0x0205;
pub(crate) const MIDDLE_DOWN: u32 = 0x0207;
pub(crate) const MOUSE_WHEEL: u32 = 0x020a;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Message {
    pub id: u32,
    pub wparam: usize,
    /// Screen coordinates, converted by the native adapter for client messages.
    pub point: Point,
    pub modifiers: Modifiers,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct InputState {
    // Keep zoom and opacity packet remainders independent. Lifetime is exactly
    // the native item's WindowData; never shared across windows or gestures.
    wheel_delta: [i32; 2],
}

pub(crate) fn client_coordinates(message: u32) -> bool {
    matches!(
        message,
        MOUSE_MOVE | LEFT_DOWN | LEFT_UP | LEFT_DOUBLE_CLICK | RIGHT_UP | MIDDLE_DOWN
    )
}

pub(crate) fn signed_coordinates(lparam: isize) -> (i32, i32) {
    (i32::from(lparam as i16), i32::from((lparam >> 16) as i16))
}

pub(crate) fn mouse_modifiers(wparam: usize) -> Modifiers {
    Modifiers {
        ctrl: wparam & 0x0008 != 0,
        shift: wparam & 0x0004 != 0,
    }
}

/// WM_MOUSEACTIVATE carries the originating mouse message in HIWORD(lParam).
/// Suppress only right/middle/X presses that could raise an HWND behind the
/// reducer's back. Keep default activation for left, pen/touch and other input.
pub(crate) fn mouse_press_skips_activation(lparam: isize) -> bool {
    matches!(
        ((lparam as usize >> 16) & 0xffff) as u32,
        0x0204 | 0x0206 | MIDDLE_DOWN | 0x0209 | 0x020b | 0x020d
    )
}

impl InputState {
    /// Native Ctrl+V is a discrete paste request. Consume Windows key repeats
    /// without producing another command or notice; other input keeps its
    /// existing repeat behavior.
    pub(crate) fn commands_with_lparam(
        &mut self,
        item: ItemId,
        message: Message,
        lparam: isize,
    ) -> Option<Vec<Command>> {
        if message.id == KEY_DOWN
            && message.wparam == 0x56
            && message.modifiers.ctrl
            && lparam & (1_isize << 30) != 0
        {
            return Some(Vec::new());
        }
        self.commands(item, message)
    }

    /// None leaves unrelated native messages to DefWindowProc. Some(empty)
    /// consumes a high-resolution wheel packet until a whole notch is present.
    pub(crate) fn commands(&mut self, item: ItemId, message: Message) -> Option<Vec<Command>> {
        let Message {
            id,
            wparam,
            point,
            modifiers,
        } = message;
        Some(match id {
            LEFT_DOWN | LEFT_DOUBLE_CLICK => vec![Command::PointerDown {
                item,
                point,
                button: PointerButton::Left,
                modifiers,
                double_click: id == LEFT_DOUBLE_CLICK,
            }],
            MIDDLE_DOWN => vec![Command::PointerDown {
                item,
                point,
                button: PointerButton::Middle,
                modifiers,
                double_click: false,
            }],
            MOUSE_MOVE => vec![Command::PointerMove { point }],
            LEFT_UP => vec![Command::PointerUp],
            RIGHT_UP => vec![Command::ItemMenu { item, point }],
            MOUSE_WHEEL => {
                let ctrl = mouse_modifiers(wparam).ctrl;
                let remainder = &mut self.wheel_delta[usize::from(ctrl)];
                *remainder += i32::from((wparam >> 16) as i16);
                let notches = *remainder / 120;
                *remainder %= 120;
                if notches == 0 {
                    Vec::new()
                } else {
                    vec![Command::Wheel {
                        item,
                        notches,
                        point,
                        ctrl,
                    }]
                }
            }
            KEY_DOWN => {
                let key = match wparam {
                    0x25 => ItemKey::Left,
                    0x26 => ItemKey::Up,
                    0x27 => ItemKey::Right,
                    0x28 => ItemKey::Down,
                    0x31 => ItemKey::One,
                    0x32 => ItemKey::Two,
                    0x33 => ItemKey::Three,
                    0x34 => ItemKey::Four,
                    0x43 => ItemKey::C,
                    0x56 if modifiers.ctrl => ItemKey::V,
                    0x2e => ItemKey::Delete,
                    0x0d => ItemKey::Enter,
                    0x1b => ItemKey::Escape,
                    // VK_PROCESSKEY and unrelated keys remain with the OS/IME.
                    _ => return None,
                };
                vec![Command::Key {
                    item,
                    key,
                    modifiers,
                }]
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: u32, wparam: usize) -> Message {
        Message {
            id,
            wparam,
            point: Point {
                x: -140.0,
                y: 260.0,
            },
            modifiers: Modifiers {
                ctrl: false,
                shift: true,
            },
        }
    }

    #[test]
    fn mouse_activate_skips_only_right_middle_and_x_presses() {
        for (message, skips) in [
            (LEFT_DOWN, false),
            (LEFT_DOUBLE_CLICK, false),
            (0x0204, true),
            (0x0206, true), // right down/double
            (MIDDLE_DOWN, true),
            (0x0209, true), // middle down/double
            (0x020b, true),
            (0x020d, true), // X down/double
            (LEFT_UP, false),
            (RIGHT_UP, false),
            (0x0208, false), // middle up
            (0x020c, false), // X up
            (MOUSE_MOVE, false),
            (0x0246, false), // WM_POINTERDOWN: pen/touch keeps default activation
            (0, false),
        ] {
            for hit in [0, 1, 2, 0xffff] {
                let lparam = ((message as isize) << 16) | hit;
                assert_eq!(
                    mouse_press_skips_activation(lparam),
                    skips,
                    "message={message:x}, hit={hit:x}"
                );
            }
        }
    }

    #[test]
    fn pointer_messages_preserve_points_and_leave_raising_to_reducer() {
        let item = ItemId(7);
        let mut state = InputState::default();
        for id in [LEFT_DOWN, LEFT_DOUBLE_CLICK] {
            let input = message(id, 0);
            assert_eq!(
                state.commands(item, input),
                Some(vec![Command::PointerDown {
                    item,
                    point: input.point,
                    button: PointerButton::Left,
                    modifiers: input.modifiers,
                    double_click: id == LEFT_DOUBLE_CLICK,
                }])
            );
        }
        let input = message(MIDDLE_DOWN, 0);
        assert_eq!(
            state.commands(item, input),
            Some(vec![Command::PointerDown {
                item,
                point: input.point,
                button: PointerButton::Middle,
                modifiers: input.modifiers,
                double_click: false,
            }])
        );
        assert_eq!(
            state.commands(item, message(MOUSE_MOVE, 0)),
            Some(vec![Command::PointerMove { point: input.point }])
        );
        assert_eq!(
            state.commands(item, message(LEFT_UP, 0)),
            Some(vec![Command::PointerUp])
        );
        // Middle-click is a discrete reset, with no owned pointer gesture.
        assert_eq!(state.commands(item, message(0x0208, 0)), None);
        assert_eq!(
            state.commands(item, message(RIGHT_UP, 0)),
            Some(vec![Command::ItemMenu {
                item,
                point: input.point
            }])
        );
    }

    #[test]
    fn fixed_keys_forward_modifiers_and_paste_but_leave_ime_to_os() {
        let item = ItemId(1);
        let mut state = InputState::default();
        for (vk, key) in [
            (0x25, ItemKey::Left),
            (0x26, ItemKey::Up),
            (0x27, ItemKey::Right),
            (0x28, ItemKey::Down),
            (0x31, ItemKey::One),
            (0x32, ItemKey::Two),
            (0x33, ItemKey::Three),
            (0x34, ItemKey::Four),
            (0x43, ItemKey::C),
            (0x2e, ItemKey::Delete),
            (0x0d, ItemKey::Enter),
            (0x1b, ItemKey::Escape),
        ] {
            for ctrl in [false, true] {
                let mut input = message(KEY_DOWN, vk);
                input.modifiers.ctrl = ctrl;
                assert_eq!(
                    state.commands(item, input),
                    Some(vec![Command::Key {
                        item,
                        key,
                        modifiers: input.modifiers,
                    }])
                );
            }
        }
        let mut paste = message(KEY_DOWN, 0x56);
        paste.modifiers.ctrl = true;
        assert_eq!(
            state.commands(item, paste),
            Some(vec![Command::Key {
                item,
                key: ItemKey::V,
                modifiers: paste.modifiers
            }])
        );
        for vk in [0x56, 0xe5, 0x41] {
            assert_eq!(state.commands(item, message(KEY_DOWN, vk)), None);
        }
    }

    #[test]
    fn paste_native_repeat_is_consumed_without_a_command() {
        let item = ItemId(1);
        let mut state = InputState::default();
        for shift in [false, true] {
            let mut input = message(KEY_DOWN, 0x56);
            input.modifiers = Modifiers { ctrl: true, shift };
            // The low word is the repeat count; bit 30 identifies a key that
            // was already down before this message.
            assert_eq!(
                state.commands_with_lparam(item, input, 1),
                Some(vec![Command::Key {
                    item,
                    key: ItemKey::V,
                    modifiers: input.modifiers,
                }])
            );
            for lparam in [(1_isize << 30) | 1, (1_isize << 30) | 4] {
                assert_eq!(
                    state.commands_with_lparam(item, input, lparam),
                    Some(vec![])
                );
            }
            // A fresh physical press remains available after the repeat.
            assert_eq!(
                state.commands_with_lparam(item, input, 1),
                state.commands(item, input)
            );
        }
    }

    #[test]
    fn paste_native_repeat_filter_preserves_other_keys_and_messages() {
        let item = ItemId(1);
        let mut state = InputState::default();
        for ctrl in [false, true] {
            for vk in [
                0x25, 0x26, 0x27, 0x28, 0x31, 0x32, 0x33, 0x34, 0x43, 0x2e, 0x0d, 0x1b, 0xe5, 0x41,
            ] {
                let mut input = message(KEY_DOWN, vk);
                input.modifiers.ctrl = ctrl;
                assert_eq!(
                    state.commands_with_lparam(item, input, (1_isize << 30) | 1),
                    state.commands(item, input)
                );
            }
        }
        // V without Ctrl remains an OS/IME input, including its repeats.
        for lparam in [1, (1_isize << 30) | 1] {
            assert_eq!(
                state.commands_with_lparam(item, message(KEY_DOWN, 0x56), lparam),
                None
            );
        }
        let mut input = message(RIGHT_UP, 0x56);
        input.modifiers.ctrl = true;
        assert_eq!(
            state.commands_with_lparam(item, input, 1_isize << 30),
            state.commands(item, input)
        );
    }

    fn wheel(delta: i16, ctrl: bool) -> Message {
        message(
            MOUSE_WHEEL,
            ((delta as u16 as usize) << 16) | if ctrl { 8 } else { 0 },
        )
    }

    #[test]
    fn wheel_retains_signed_high_resolution_packets_per_modifier_series() {
        let item = ItemId(3);
        let mut state = InputState::default();
        assert_eq!(state.commands(item, wheel(60, false)), Some(vec![]));
        assert_eq!(state.commands(item, wheel(-60, true)), Some(vec![]));
        for (delta, ctrl, notches) in [
            (60, false, 1),
            (-60, true, -1),
            (240, false, 2),
            (-240, false, -2),
        ] {
            let input = wheel(delta, ctrl);
            assert_eq!(
                state.commands(item, input),
                Some(vec![Command::Wheel {
                    item,
                    notches,
                    point: input.point,
                    ctrl,
                }])
            );
        }
        assert_eq!(state.commands(item, wheel(90, false)), Some(vec![]));
        assert_eq!(state.commands(item, wheel(-90, false)), Some(vec![]));
        // A new HWND starts with no unfinished packets from the old one.
        assert_eq!(state.commands(item, wheel(60, false)), Some(vec![]));
        let mut new_window = InputState::default();
        assert_eq!(new_window.commands(item, wheel(60, false)), Some(vec![]));
        let input = wheel(60, false);
        assert_eq!(
            state.commands(item, input),
            Some(vec![Command::Wheel {
                item,
                notches: 1,
                point: input.point,
                ctrl: false,
            }])
        );
    }

    #[test]
    fn coordinate_decoding_sign_extends_both_words() {
        let packed = (u32::from(-321_i16 as u16) << 16) | u32::from(-123_i16 as u16);
        assert_eq!(signed_coordinates(packed as isize), (-123, -321));
        assert!(client_coordinates(LEFT_DOUBLE_CLICK));
        assert!(client_coordinates(MOUSE_MOVE));
        assert!(!client_coordinates(MOUSE_WHEEL));
        assert!(!client_coordinates(KEY_DOWN));
        assert_eq!(
            mouse_modifiers(0x000c),
            Modifiers {
                ctrl: true,
                shift: true
            }
        );
    }
}
