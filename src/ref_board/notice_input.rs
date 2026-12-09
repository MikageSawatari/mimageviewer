//! Local notice input and deadline decisions. No global input interception.
use std::time::{Duration, Instant};

pub(crate) const LEFT: u8 = 1;
pub(crate) const RIGHT: u8 = 2;
pub(crate) const MIDDLE: u8 = 4;
pub(crate) const X1: u8 = 8;
pub(crate) const X2: u8 = 16;

/// GetAsyncKeyState reports physical buttons; notice messages use logical ones.
pub(crate) fn logical_buttons_from_physical(physical: u8, swapped: bool) -> u8 {
    if swapped {
        (physical & !(LEFT | RIGHT)) | ((physical & LEFT) << 1) | ((physical & RIGHT) >> 1)
    } else {
        physical
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ButtonDecision {
    pub recorded: u8,
    pub hide: bool,
}

/// Wire message IDs keep this decision native-free. UP dismisses even without
/// a matching DOWN; dismissing clears every record, not just the released bit.
pub(crate) fn button_message(recorded: u8, message: u32, wparam: usize) -> Option<ButtonDecision> {
    let (button, down) = match message {
        0x0201 => (LEFT, true),
        0x0202 => (LEFT, false),
        0x0204 => (RIGHT, true),
        0x0205 => (RIGHT, false),
        0x0207 => (MIDDLE, true),
        0x0208 => (MIDDLE, false),
        0x020b | 0x020c => {
            let button = match (wparam >> 16) & 0xffff {
                1 => X1,
                2 => X2,
                _ => return None,
            };
            (button, message == 0x020b)
        }
        _ => return None,
    };
    Some(ButtonDecision {
        recorded: if down { recorded | button } else { 0 },
        hide: !down,
    })
}

/// USER32 milliseconds, rounded up (including sub-ms remainders), minimum 1ms.
pub(crate) fn timer_millis(duration: Duration) -> u32 {
    duration
        .as_millis()
        .saturating_add(u128::from(duration.subsec_nanos() % 1_000_000 != 0))
        .clamp(1, u128::from(u32::MAX)) as u32
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimerAction {
    Hide,
    Rearm(u32),
    Recheck(u32),
}

pub(crate) fn timer_action(now: Instant, expires: Instant, recorded: u8, down: u8) -> TimerAction {
    if now < expires {
        TimerAction::Rearm(timer_millis(expires.duration_since(now)))
    } else if recorded & down != 0 {
        TimerAction::Recheck(100)
    } else {
        TimerAction::Hide
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_buttons_record_down_and_dismiss_on_immediate_up() {
        for (down, up, wparam, button) in [
            (0x0201, 0x0202, 0, LEFT),
            (0x0204, 0x0205, 0, RIGHT),
            (0x0207, 0x0208, 0, MIDDLE),
            (0x020b, 0x020c, 1 << 16, X1),
            (0x020b, 0x020c, 2 << 16, X2),
        ] {
            let pressed = button_message(0, down, wparam).unwrap();
            assert_eq!(
                pressed,
                ButtonDecision {
                    recorded: button,
                    hide: false
                }
            );
            assert_eq!(button_message(button, down, wparam), Some(pressed));
            let released = button_message(pressed.recorded, up, wparam).unwrap();
            assert_eq!(
                released,
                ButtonDecision {
                    recorded: 0,
                    hide: true
                }
            );
            // UP without a recorded DOWN also dismisses; other records clear on hide.
            assert_eq!(button_message(0, up, wparam), Some(released));
            assert_eq!(
                button_message(LEFT | RIGHT | X1, up, wparam),
                Some(released)
            );
        }
        let both = button_message(LEFT, 0x0204, 0).unwrap();
        assert_eq!(both.recorded, LEFT | RIGHT);
        assert!(!both.hide);
        for message in [0x0100, 0x0200, 0x0203, 0x020a, 0x020e] {
            assert_eq!(button_message(LEFT, message, 0), None);
        }
    }

    #[test]
    fn notice_timer_rearms_remaining_time_and_preserves_replacement_deadline() {
        let start = Instant::now();
        let expires = start + Duration::from_millis(2900);
        assert_eq!(
            timer_action(start + Duration::from_millis(2899), expires, 0, 0),
            TimerAction::Rearm(1)
        );
        assert_eq!(
            timer_action(expires - Duration::from_nanos(1), expires, LEFT, LEFT),
            TimerAction::Rearm(1)
        );
        assert_eq!(timer_millis(Duration::from_nanos(1_000_001)), 2);
        assert_eq!(timer_millis(Duration::ZERO), 1);
        // An old queued timer must use the replacement's remaining time.
        let replacement = start + Duration::from_secs(5);
        assert_eq!(
            timer_action(expires, replacement, LEFT, 0),
            TimerAction::Rearm(2100)
        );
    }

    #[test]
    fn notice_timer_rechecks_recorded_held_buttons_and_hides_after_release() {
        let expires = Instant::now();
        for button in [LEFT, RIGHT, MIDDLE, X1, X2] {
            assert_eq!(
                timer_action(expires, expires, button, button),
                TimerAction::Recheck(100)
            );
            assert_eq!(
                timer_action(expires + Duration::from_millis(100), expires, button, 0),
                TimerAction::Hide
            );
        }
        assert_eq!(
            timer_action(expires, expires, LEFT | RIGHT, RIGHT),
            TimerAction::Recheck(100)
        );
        assert_eq!(
            timer_action(expires, expires, LEFT, RIGHT),
            TimerAction::Hide
        );
        assert_eq!(
            timer_action(expires, expires, 0, LEFT | RIGHT | X1),
            TimerAction::Hide
        );
    }

    #[test]
    fn notice_timer_converts_swapped_buttons_and_preserves_middle_and_x() {
        let expires = Instant::now();
        for swapped in [false, true] {
            for (recorded, physical) in [
                (LEFT, if swapped { RIGHT } else { LEFT }),
                (RIGHT, if swapped { LEFT } else { RIGHT }),
                (MIDDLE, MIDDLE),
                (X1, X1),
                (X2, X2),
            ] {
                let down = logical_buttons_from_physical(physical, swapped);
                assert_eq!(down, recorded);
                assert_eq!(
                    timer_action(expires, expires, recorded, down),
                    TimerAction::Recheck(100)
                );
                assert_eq!(
                    timer_action(
                        expires,
                        expires,
                        recorded,
                        logical_buttons_from_physical(0, swapped)
                    ),
                    TimerAction::Hide
                );
            }
        }
        assert_eq!(
            logical_buttons_from_physical(LEFT | RIGHT | MIDDLE | X1 | X2, true),
            LEFT | RIGHT | MIDDLE | X1 | X2
        );
    }
}
