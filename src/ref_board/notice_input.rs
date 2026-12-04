//! Pure ownership of releases for buttons pressed on the notice. The hook
//! supplies only message IDs; pointer location and notice visibility are irrelevant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Presses {
    #[default]
    Idle,
    BeforeRelease(u8),
    AfterRelease(u8),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Input {
    NoticeDown(u32),
    Hook(u32),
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
                0x0201 => 1, // WM_LBUTTONDOWN
                0x0204 => 2, // WM_RBUTTONDOWN
                0x0207 => 4, // WM_MBUTTONDOWN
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
        Input::Hook(message) => {
            let bit = match message {
                0x0202 => 1, // WM_LBUTTONUP
                0x0205 => 2, // WM_RBUTTONUP
                0x0208 => 4, // WM_MBUTTONUP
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
            result.swallow = true;
            result.hide = first;
            result.uninstall = bits & !bit == 0;
            result.presses = if result.uninstall {
                Presses::Idle
            } else {
                Presses::AfterRelease(bits & !bit)
            };
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_down_installs_once_and_only_owned_releases_are_swallowed() {
        for (down, up) in [(0x0201, 0x0202), (0x0204, 0x0205), (0x0207, 0x0208)] {
            let down = transition(Presses::Idle, Input::NoticeDown(down));
            assert!(down.install);
            assert!(!down.hide && !down.swallow && !down.uninstall);
            for message in [
                0x0200, 0x020a, 0x0201, 0x0204, 0x0207, 0x0202, 0x0205, 0x0208,
            ] {
                if message == up {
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
}
