//! Message translation shared by the overlay WndProc and native-free Driver tests.
//! A handled down never finishes selection/cancellation. Its matching up is
//! consumed by the overlay before the queued reducer event may destroy it.
use super::{
    board_state::{Event, RequestId},
    capture_pixels::CapturePoint,
};

pub(super) const LEFT_DOWN: u32 = 0x0201;
pub(super) const LEFT_UP: u32 = 0x0202;
pub(super) const MOUSE_MOVE: u32 = 0x0200;
pub(super) const RIGHT_DOWN: u32 = 0x0204;
pub(super) const RIGHT_UP: u32 = 0x0205;
pub(super) const KEY_DOWN: u32 = 0x0100;
const SYS_KEY_DOWN: u32 = 0x0104;
const CANCEL_MODE: u32 = 0x001f;
const CLOSE: u32 = 0x0010;
const DISPLAY_CHANGE: u32 = 0x007e;
const DPI_CHANGED: u32 = 0x02e0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Fact {
    Down { output: usize, point: CapturePoint },
    Move { point: CapturePoint },
    Up { point: CapturePoint },
    Cancel,
    DisplayChanged,
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PointerMessage {
    LeftDown,
    Move,
    LeftUp,
    RightDown,
    RightUp,
}

/// Native input ownership, independent of the reducer's selection session.
/// Draining also accepts newly delivered DOWNs: a queued disposal may not
/// destroy a window that has meanwhile accepted another physical press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputLifetime {
    Selecting(u8),
    Draining(u8),
}
impl Default for InputLifetime {
    fn default() -> Self {
        Self::Selecting(0)
    }
}
impl InputLifetime {
    pub fn selecting(self) -> bool {
        matches!(self, Self::Selecting(_))
    }
    pub fn held(self) -> bool {
        self.buttons() != 0
    }
    fn buttons(self) -> u8 {
        match self {
            Self::Selecting(buttons) | Self::Draining(buttons) => buttons,
        }
    }
    fn with_buttons(self, buttons: u8) -> Self {
        match self {
            Self::Selecting(_) => Self::Selecting(buttons),
            Self::Draining(_) => Self::Draining(buttons),
        }
    }
    pub fn retire(self) -> Self {
        Self::Draining(self.buttons())
    }
    pub fn disposable(self) -> bool {
        self == Self::Draining(0)
    }
    /// USER32 transferred capture away from this window. Native routing is no
    /// longer ours; terminate that ownership without recapture or replay.
    /// This is not a reducer UP/confirmation event.
    pub fn capture_lost(self) -> Self {
        self.with_buttons(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PointerStep {
    pub lifetime: InputLifetime,
    pub acquire: bool,
    pub release: bool,
    pub dispatch: bool,
    pub completed: bool,
}

pub(super) fn pointer_message(message: u32) -> Option<PointerMessage> {
    Some(match message {
        LEFT_DOWN => PointerMessage::LeftDown,
        MOUSE_MOVE => PointerMessage::Move,
        LEFT_UP => PointerMessage::LeftUp,
        RIGHT_DOWN => PointerMessage::RightDown,
        RIGHT_UP => PointerMessage::RightUp,
        _ => return None,
    })
}

pub(super) fn control_message(message: u32, wparam: usize) -> Option<Fact> {
    match message {
        KEY_DOWN | SYS_KEY_DOWN if wparam == 27 => Some(Fact::Cancel),
        CANCEL_MODE | CLOSE => Some(Fact::Cancel),
        DISPLAY_CHANGE | DPI_CHANGED => Some(Fact::DisplayChanged),
        _ => None,
    }
}

impl PointerMessage {
    /// This is the WndProc's common native ownership transition, also used by
    /// recording hosts. Logical cancellation never consumes an owned UP.
    pub fn step(self, lifetime: InputLifetime) -> PointerStep {
        let (button, down) = match self {
            Self::LeftDown => (1, true),
            Self::LeftUp => (1, false),
            Self::RightDown => (2, true),
            Self::RightUp => (2, false),
            Self::Move => {
                return PointerStep {
                    lifetime,
                    acquire: false,
                    release: false,
                    dispatch: lifetime.selecting(),
                    completed: false,
                };
            }
        };
        let owned = lifetime.buttons() & button != 0;
        let buttons = if down {
            lifetime.buttons() | button
        } else {
            lifetime.buttons() & !button
        };
        let next = lifetime.with_buttons(buttons);
        PointerStep {
            lifetime: next,
            acquire: down,
            release: !down && buttons == 0,
            dispatch: lifetime.selecting() && (down || owned),
            completed: !lifetime.selecting() && owned && buttons == 0,
        }
    }

    pub fn needs_point(self) -> bool {
        matches!(self, Self::LeftDown | Self::Move | Self::LeftUp)
    }

    pub fn fact(self, output: usize, point: CapturePoint) -> Option<Fact> {
        match self {
            Self::LeftDown => Some(Fact::Down { output, point }),
            Self::Move => Some(Fact::Move { point }),
            Self::LeftUp => Some(Fact::Up { point }),
            Self::RightDown => None,
            Self::RightUp => Some(Fact::Cancel),
        }
    }
}

pub(super) fn event(request: RequestId, fact: Fact) -> Event {
    match fact {
        Fact::Down { output, point } => Event::CaptureDown {
            request,
            output,
            point,
        },
        Fact::Move { point } => Event::CaptureMove { request, point },
        Fact::Up { point } => Event::CaptureUp { request, point },
        Fact::Cancel | Fact::DisplayChanged => Event::CaptureCancel(request),
        Fact::Failed(error) => Event::CaptureFailed { request, error },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_downs_are_handled_without_finishing_and_ups_produce_terminal_facts() {
        let point = CapturePoint { x: -10, y: 20 };
        assert_eq!(pointer_message(RIGHT_DOWN).unwrap().fact(0, point), None);
        assert_eq!(
            pointer_message(RIGHT_UP).unwrap().fact(0, point),
            Some(Fact::Cancel)
        );
        assert_eq!(
            pointer_message(LEFT_DOWN).unwrap().fact(2, point),
            Some(Fact::Down { output: 2, point })
        );
        assert_eq!(
            pointer_message(LEFT_UP).unwrap().fact(2, point),
            Some(Fact::Up { point })
        );
        assert_eq!(pointer_message(0), None);
    }

    #[test]
    #[cfg(windows)]
    fn pointer_message_constants_match_the_wndproc_user32_messages() {
        use windows::Win32::UI::WindowsAndMessaging::{
            WM_CANCELMODE, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN,
            WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN,
        };
        assert_eq!(
            [LEFT_DOWN, LEFT_UP, MOUSE_MOVE, RIGHT_DOWN, RIGHT_UP],
            [
                WM_LBUTTONDOWN,
                WM_LBUTTONUP,
                WM_MOUSEMOVE,
                WM_RBUTTONDOWN,
                WM_RBUTTONUP
            ]
        );
        assert_eq!(
            [
                KEY_DOWN,
                SYS_KEY_DOWN,
                CANCEL_MODE,
                CLOSE,
                DISPLAY_CHANGE,
                DPI_CHANGED
            ],
            [
                WM_KEYDOWN,
                WM_SYSKEYDOWN,
                WM_CANCELMODE,
                WM_CLOSE,
                WM_DISPLAYCHANGE,
                WM_DPICHANGED
            ]
        );
    }

    #[test]
    fn retired_left_and_right_presses_keep_native_ownership_until_up() {
        for (down, up) in [
            (PointerMessage::LeftDown, PointerMessage::LeftUp),
            (PointerMessage::RightDown, PointerMessage::RightUp),
        ] {
            let press = down.step(InputLifetime::default());
            assert!(press.acquire && press.dispatch && press.lifetime.held());
            let retired = press.lifetime.retire();
            assert!(!retired.disposable());
            let release = up.step(retired);
            assert!(release.release && release.completed && release.lifetime.disposable());
            assert!(
                !release.dispatch,
                "a retired UP cannot confirm or cancel another selection"
            );
        }
    }

    #[test]
    fn draining_button_chords_and_new_down_before_disposal_extend_the_same_owner() {
        let left = PointerMessage::LeftDown.step(InputLifetime::default());
        let right = PointerMessage::RightDown.step(left.lifetime.retire());
        assert!(right.acquire && !right.dispatch);
        let left_up = PointerMessage::LeftUp.step(right.lifetime);
        assert!(!left_up.release && !left_up.completed);
        let right_up = PointerMessage::RightUp.step(left_up.lifetime);
        assert!(right_up.completed && right_up.lifetime.disposable());
        let new_down = PointerMessage::RightDown.step(right_up.lifetime);
        assert!(!new_down.lifetime.disposable() && !new_down.dispatch);
        assert!(PointerMessage::RightUp.step(new_down.lifetime).completed);
    }
}
