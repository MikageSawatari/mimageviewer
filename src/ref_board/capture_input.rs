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

impl PointerMessage {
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
            WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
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
    }
}
