//! Pure ownership of releases for buttons pressed on the notice. The hook
//! supplies only message IDs; pointer location and notice visibility are irrelevant.
pub(crate) const LEFT: u8 = 1;
pub(crate) const RIGHT: u8 = 2;
pub(crate) const MIDDLE: u8 = 4;

/// GetAsyncKeyState reports physical buttons; notice messages own logical ones.
pub(crate) fn logical_buttons_from_physical(physical: u8, swapped: bool) -> u8 {
    if swapped {
        (physical & !(LEFT | RIGHT)) | ((physical & LEFT) << 1) | ((physical & RIGHT) >> 1)
    } else {
        physical
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Presses {
    #[default]
    Idle,
    BeforeRelease(u8),
    AfterRelease(u8),
}
impl Presses {
    pub(crate) fn buttons(self) -> u8 {
        match self {
            Self::Idle => 0,
            Self::BeforeRelease(bits) | Self::AfterRelease(bits) => bits,
        }
    }
    fn retain(self, bits: u8) -> Self {
        if bits == 0 {
            Self::Idle
        } else {
            match self {
                Self::BeforeRelease(_) => Self::BeforeRelease(bits),
                Self::AfterRelease(_) => Self::AfterRelease(bits),
                Self::Idle => Self::Idle,
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Input {
    NoticeDown(u32),
    NoticeUp(u32),
    Hook(u32),
    /// Logical-button high-bit snapshot, sampled and converted outside the hook.
    Reconcile {
        down: u8,
    },
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Decision {
    pub presses: Presses,
    pub swallow: bool,
    pub hide: bool,
    pub install: bool,
    pub uninstall: bool,
}

pub(crate) fn transition(presses: Presses, input: Input) -> Decision {
    let mut result = Decision {
        presses,
        swallow: false,
        hide: false,
        install: false,
        uninstall: false,
    };
    match input {
        Input::NoticeDown(message) => {
            let bit = match message {
                0x0201 => LEFT,   // WM_LBUTTONDOWN
                0x0204 => RIGHT,  // WM_RBUTTONDOWN
                0x0207 => MIDDLE, // WM_MBUTTONDOWN
                _ => return result,
            };
            result.presses = match presses {
                Presses::Idle => {
                    result.install = true;
                    Presses::BeforeRelease(bit)
                }
                Presses::BeforeRelease(bits) => Presses::BeforeRelease(bits | bit),
                Presses::AfterRelease(bits) => Presses::AfterRelease(bits | bit),
            };
        }
        Input::Hook(message) | Input::NoticeUp(message) => {
            let (bit, up) = match message {
                0x0202 => (LEFT, true),   // WM_LBUTTONUP
                0x0205 => (RIGHT, true),  // WM_RBUTTONUP
                0x0208 => (MIDDLE, true), // WM_MBUTTONUP
                // Only the hook sees repeated DOWN as proof of a missing UP.
                0x0201 if matches!(input, Input::Hook(_)) => (LEFT, false),
                0x0204 if matches!(input, Input::Hook(_)) => (RIGHT, false),
                0x0207 if matches!(input, Input::Hook(_)) => (MIDDLE, false),
                _ => return result,
            };
            let (bits, first) = match presses {
                Presses::Idle => return result,
                Presses::BeforeRelease(bits) => (bits, true),
                Presses::AfterRelease(bits) => (bits, false),
            };
            if bits & bit == 0 {
                return result;
            }
            result.swallow = up;
            result.hide = up && first;
            result.uninstall = bits & !bit == 0;
            result.presses = if result.uninstall {
                Presses::Idle
            } else {
                if up {
                    Presses::AfterRelease(bits & !bit)
                } else {
                    presses.retain(bits & !bit)
                }
            };
        }
        Input::Reconcile { down } => {
            let bits = presses.buttons();
            result.hide = matches!(presses, Presses::BeforeRelease(_)) && bits & !down != 0;
            result.presses = if result.hide && bits & down != 0 {
                Presses::AfterRelease(bits & down)
            } else {
                presses.retain(bits & down)
            };
            // Includes an empty set still awaiting a failed/delayed cleanup post.
            result.uninstall = bits & down == 0;
        }
        Input::Stop => {
            result.presses = Presses::Idle;
            // Also retires a hook awaiting its posted empty-set cleanup.
            result.uninstall = true;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_up_hides_and_unhooks_each_owned_button() {
        for (down, up) in [(0x0201, 0x0202), (0x0204, 0x0205), (0x0207, 0x0208)] {
            let pressed = transition(Presses::Idle, Input::NoticeDown(down)).presses;
            let released = transition(pressed, Input::NoticeUp(up));
            assert_eq!(released, transition(pressed, Input::Hook(up)));
            assert_eq!(released.presses, Presses::Idle);
            assert!(released.hide && released.uninstall && released.swallow);
            assert!(!released.install);
        }
    }

    #[test]
    fn duplicate_notice_and_hook_releases_and_idle_releases_are_noops() {
        fn assert_noop(state: Presses, input: Input) {
            assert_eq!(
                transition(state, input),
                Decision {
                    presses: state,
                    swallow: false,
                    hide: false,
                    install: false,
                    uninstall: false,
                }
            );
        }
        for (down, up) in [(0x0201, 0x0202), (0x0204, 0x0205), (0x0207, 0x0208)] {
            for (first, duplicate) in [
                (Input::NoticeUp(up), Input::Hook(up)),
                (Input::Hook(up), Input::NoticeUp(up)),
            ] {
                let pressed = transition(Presses::Idle, Input::NoticeDown(down)).presses;
                for state in [pressed, Presses::BeforeRelease(LEFT | RIGHT | MIDDLE)] {
                    let released = transition(state, first);
                    assert!(released.hide);
                    assert_noop(released.presses, duplicate);
                    assert_noop(released.presses, first);
                }
            }
            assert_noop(Presses::Idle, Input::NoticeUp(up));
            assert_noop(Presses::Idle, Input::Hook(up));
        }
    }

    #[test]
    fn reconciliation_hides_only_first_missing_release() {
        let pressed = transition(Presses::Idle, Input::NoticeDown(0x0201)).presses;
        let released = transition(pressed, Input::Reconcile { down: 0 });
        assert_eq!(released.presses, Presses::Idle);
        assert!(released.hide && released.uninstall && !released.swallow);
        assert!(!transition(Presses::Idle, Input::Reconcile { down: 0 }).hide);

        let both = Presses::BeforeRelease(LEFT | RIGHT);
        let held = transition(both, Input::Reconcile { down: LEFT | RIGHT });
        assert_eq!(held.presses, both);
        assert!(!held.hide && !held.uninstall);
        let first = transition(both, Input::Reconcile { down: RIGHT });
        assert_eq!(first.presses, Presses::AfterRelease(RIGHT));
        assert!(first.hide && !first.uninstall);
        let still_held = transition(first.presses, Input::Reconcile { down: RIGHT });
        assert_eq!(still_held.presses, first.presses);
        assert!(!still_held.hide);
        let last = transition(still_held.presses, Input::Reconcile { down: 0 });
        assert_eq!(last.presses, Presses::Idle);
        assert!(last.uninstall && !last.hide);
    }

    #[test]
    fn notice_up_hides_once_and_preserves_other_owned_buttons() {
        let right = transition(Presses::Idle, Input::NoticeDown(0x0204)).presses;
        let both = transition(right, Input::NoticeDown(0x0201)).presses;
        let first = transition(both, Input::NoticeUp(0x0202));
        assert!(first.hide && !first.uninstall);
        assert_eq!(first.presses, Presses::AfterRelease(RIGHT));
        let last = transition(first.presses, Input::NoticeUp(0x0205));
        assert!(!last.hide && last.uninstall);
        assert_eq!(last.presses, Presses::Idle);
    }

    #[test]
    fn swapped_button_reconciliation_keeps_held_logical_buttons_and_releases_them() {
        for (physical, expected_swapped) in [
            (0, 0),
            (LEFT, RIGHT),
            (RIGHT, LEFT),
            (LEFT | RIGHT, LEFT | RIGHT),
            (MIDDLE, MIDDLE),
            (LEFT | MIDDLE, RIGHT | MIDDLE),
            (RIGHT | MIDDLE, LEFT | MIDDLE),
            (LEFT | RIGHT | MIDDLE, LEFT | RIGHT | MIDDLE),
        ] {
            assert_eq!(logical_buttons_from_physical(physical, false), physical);
            assert_eq!(
                logical_buttons_from_physical(physical, true),
                expected_swapped
            );
        }
        for swapped in [false, true] {
            for (message, physical) in [
                (0x0201, if swapped { RIGHT } else { LEFT }),
                (0x0204, if swapped { LEFT } else { RIGHT }),
                (0x0207, MIDDLE),
            ] {
                let accepted = transition(Presses::Idle, Input::NoticeDown(message)).presses;
                for state in [accepted, Presses::AfterRelease(accepted.buttons())] {
                    let held = transition(
                        state,
                        Input::Reconcile {
                            down: logical_buttons_from_physical(physical, swapped),
                        },
                    );
                    assert_eq!(
                        held.presses, state,
                        "swapped={swapped}, message={message:#x}"
                    );
                    assert!(!held.uninstall && !held.swallow && !held.hide);
                    let released = transition(
                        held.presses,
                        Input::Reconcile {
                            down: logical_buttons_from_physical(0, swapped),
                        },
                    );
                    assert_eq!(released.presses, Presses::Idle);
                    assert!(released.uninstall && !released.swallow);
                    assert_eq!(released.hide, matches!(state, Presses::BeforeRelease(_)));
                }
            }
        }
    }

    #[test]
    fn notice_down_installs_once_and_only_owned_releases_are_swallowed() {
        for (down, up) in [(0x0201, 0x0202), (0x0204, 0x0205), (0x0207, 0x0208)] {
            let down = transition(Presses::Idle, Input::NoticeDown(down));
            assert!(down.install);
            assert!(!down.hide && !down.swallow && !down.uninstall);
            for message in [
                0x0100, 0x0200, 0x020a, 0x0201, 0x0204, 0x0207, 0x0202, 0x0205, 0x0208, 0x020b,
                0x020c,
            ] {
                // Owned DOWN is tested separately: it passes but removes ownership.
                if message == up || message + 1 == up {
                    continue;
                }
                let pass = transition(down.presses, Input::Hook(message));
                assert_eq!(pass.presses, down.presses);
                assert!(!pass.swallow && !pass.hide && !pass.install && !pass.uninstall);
            }
            let up = transition(down.presses, Input::Hook(up));
            assert_eq!(up.presses, Presses::Idle);
            assert!(up.swallow && up.hide && up.uninstall);
            assert!(!up.install);
        }
    }

    #[test]
    fn first_release_hides_but_other_held_buttons_survive_expiry_and_outside_release() {
        let right = transition(Presses::Idle, Input::NoticeDown(0x0204));
        let both = transition(right.presses, Input::NoticeDown(0x0201));
        assert!(!both.install);
        let left_up = transition(both.presses, Input::Hook(0x0202));
        assert!(left_up.swallow && left_up.hide && !left_up.uninstall);
        // Neither hiding nor expiry changes presses. Location is not an input.
        let right_up = transition(left_up.presses, Input::Hook(0x0205));
        assert!(right_up.swallow && !right_up.hide && right_up.uninstall);
        assert_eq!(right_up.presses, Presses::Idle);
        let stale = transition(right_up.presses, Input::Hook(0x0205));
        assert!(!stale.swallow && !stale.hide && !stale.uninstall);
    }

    #[test]
    fn all_owned_releases_remove_hook_only_after_last_button() {
        let state = Presses::BeforeRelease(LEFT | RIGHT | MIDDLE);
        let left = transition(state, Input::Hook(0x0202));
        assert!(left.swallow && left.hide && !left.uninstall);
        let right = transition(left.presses, Input::Hook(0x0205));
        assert!(right.swallow && !right.hide && !right.uninstall);
        let middle = transition(right.presses, Input::Hook(0x0208));
        assert!(middle.swallow && !middle.hide && middle.uninstall);
        assert_eq!(middle.presses, Presses::Idle);
    }

    #[test]
    fn teardown_always_requests_hook_removal_including_pending_cleanup() {
        for state in [
            Presses::Idle,
            Presses::BeforeRelease(LEFT),
            Presses::AfterRelease(RIGHT),
        ] {
            let stopped = transition(state, Input::Stop);
            assert_eq!(stopped.presses, Presses::Idle);
            assert!(stopped.uninstall);
            assert!(!stopped.hide && !stopped.swallow && !stopped.install);
        }
    }

    #[test]
    fn reconciliation_removes_missing_releases_and_unhooks_only_when_empty() {
        assert!(transition(Presses::Idle, Input::Reconcile { down: 0 }).uninstall);
        for state in [
            Presses::BeforeRelease(LEFT | RIGHT),
            Presses::AfterRelease(LEFT | RIGHT),
        ] {
            let unchanged = transition(
                state,
                Input::Reconcile {
                    down: LEFT | RIGHT | MIDDLE,
                },
            );
            assert_eq!(unchanged.presses, state);
            assert!(!unchanged.uninstall);
            let one = transition(state, Input::Reconcile { down: RIGHT });
            assert_eq!(one.presses.buttons(), RIGHT);
            assert!(!one.uninstall && !one.swallow);
            assert_eq!(one.hide, matches!(state, Presses::BeforeRelease(_)));
            let empty = transition(one.presses, Input::Reconcile { down: 0 });
            assert_eq!(empty.presses, Presses::Idle);
            assert!(empty.uninstall && !empty.hide && !empty.swallow);
        }
    }

    #[test]
    fn repeated_owned_down_passes_and_removes_only_that_button() {
        for (bit, down) in [(LEFT, 0x0201), (RIGHT, 0x0204), (MIDDLE, 0x0207)] {
            for state in [Presses::BeforeRelease(bit), Presses::AfterRelease(bit)] {
                let repeat = transition(state, Input::Hook(down));
                assert_eq!(repeat.presses, Presses::Idle);
                assert!(repeat.uninstall && !repeat.swallow && !repeat.hide);
            }
        }
        let repeat = transition(Presses::BeforeRelease(LEFT | RIGHT), Input::Hook(0x0201));
        assert_eq!(repeat.presses, Presses::BeforeRelease(RIGHT));
        assert!(!repeat.uninstall && !repeat.swallow && !repeat.hide);
        let right_up = transition(repeat.presses, Input::Hook(0x0205));
        assert!(right_up.uninstall && right_up.swallow && right_up.hide);
    }
}
