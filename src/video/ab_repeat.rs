//! Transient, player-owned A-B repeat and the shared playback priority.

pub const AB_REPEAT_MIN_SPAN_SECS: f64 = 0.25;
pub const SAFE_LOOP_MIN_REMAINING_SECS: f64 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum AbRepeatState {
    #[default]
    Off,
    APending {
        a: f64,
    },
    Active {
        a: f64,
        b: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AbRepeatAdvance {
    SetA { a: f64 },
    Activated { a: f64, b: f64 },
    RejectedNearEnd,
    Cleared,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AbRepeatEdit {
    Pending { a: f64 },
    Active { a: f64, b: f64, seek_to_a: bool },
    Rejected(AbRepeatReject),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AbRepeatReject {
    NearEnd,
    StartNotBeforeEnd,
    EndNotAfterStart,
    TooShort,
}

fn normalized_position(pos: f64, duration: f64) -> (f64, Option<f64>) {
    let duration = (duration.is_finite() && duration > 0.0).then_some(duration);
    let pos = if pos.is_finite() { pos.max(0.0) } else { 0.0 };
    (duration.map_or(pos, |d| pos.min(d)), duration)
}

impl AbRepeatState {
    pub fn is_off(self) -> bool {
        matches!(self, Self::Off)
    }

    pub fn advance(self, pos: f64, duration: f64) -> AbRepeatAdvance {
        use AbRepeatAdvance::*;
        let (pos, duration) = normalized_position(pos, duration);
        let near_end = |a| duration.is_some_and(|d| d - a < SAFE_LOOP_MIN_REMAINING_SECS);
        match self {
            Self::Off => {
                if near_end(pos) {
                    RejectedNearEnd
                } else {
                    SetA { a: pos }
                }
            }
            Self::APending { a } => {
                let (a, b) = (a.min(pos), a.max(pos));
                if b - a < AB_REPEAT_MIN_SPAN_SECS {
                    Cleared
                } else if near_end(a) {
                    RejectedNearEnd
                } else {
                    Activated {
                        a,
                        b: duration.map_or(b, |d| b.min(d)),
                    }
                }
            }
            Self::Active { .. } => Cleared,
        }
    }

    pub fn set_start(self, pos: f64, duration: f64) -> AbRepeatEdit {
        use AbRepeatEdit::*;
        use AbRepeatReject::*;
        let (pos, duration) = normalized_position(pos, duration);
        if let Self::Active { b, .. } = self {
            if pos >= b {
                return Rejected(StartNotBeforeEnd);
            }
            if b - pos < AB_REPEAT_MIN_SPAN_SECS {
                return Rejected(TooShort);
            }
        }
        if duration.is_some_and(|d| d - pos < SAFE_LOOP_MIN_REMAINING_SECS) {
            return Rejected(NearEnd);
        }
        match self {
            Self::Active { b, .. } => Active {
                a: pos,
                b,
                seek_to_a: false,
            },
            _ => Pending { a: pos },
        }
    }

    pub fn set_end(self, pos: f64, duration: f64) -> AbRepeatEdit {
        use AbRepeatEdit::*;
        use AbRepeatReject::*;
        let (pos, duration) = normalized_position(pos, duration);
        let a = match self {
            Self::Off => 0.0,
            Self::APending { a } | Self::Active { a, .. } => {
                if pos <= a {
                    return Rejected(EndNotAfterStart);
                }
                a
            }
        };
        if pos - a < AB_REPEAT_MIN_SPAN_SECS {
            return Rejected(TooShort);
        }
        if duration.is_some_and(|d| d - a < SAFE_LOOP_MIN_REMAINING_SECS) {
            return Rejected(NearEnd);
        }
        Active {
            a,
            b: pos,
            seek_to_a: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectiveLoopPlayback {
    pub enabled: bool,
    pub ab_target: Option<f64>,
}

pub fn effective_loop_playback(
    continuous: bool,
    ab: AbRepeatState,
    mode: crate::settings::VideoLoopMode,
    has_ch: bool,
    has_bm: bool,
) -> EffectiveLoopPlayback {
    if continuous {
        return EffectiveLoopPlayback {
            enabled: false,
            ab_target: None,
        };
    }
    if let AbRepeatState::Active { a, .. } = ab {
        return EffectiveLoopPlayback {
            enabled: true,
            ab_target: Some(a),
        };
    }
    EffectiveLoopPlayback {
        enabled: !matches!(
            crate::settings::effective_loop_mode(mode, has_ch, has_bm),
            crate::settings::VideoLoopMode::Off
        ),
        ab_target: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ab_repeat_advance_transitions_and_swapped_endpoints() {
        assert_eq!(
            AbRepeatState::Off.advance(4.0, 30.0),
            AbRepeatAdvance::SetA { a: 4.0 }
        );
        let pending = AbRepeatState::APending { a: 4.0 };
        assert_eq!(
            pending.advance(8.0, 30.0),
            AbRepeatAdvance::Activated { a: 4.0, b: 8.0 }
        );
        assert_eq!(
            pending.advance(2.0, 30.0),
            AbRepeatAdvance::Activated { a: 2.0, b: 4.0 }
        );
        assert_eq!(pending.advance(4.24, 30.0), AbRepeatAdvance::Cleared);
        assert_eq!(
            pending.advance(4.25, 30.0),
            AbRepeatAdvance::Activated { a: 4.0, b: 4.25 }
        );
        assert_eq!(
            AbRepeatState::Active { a: 4.0, b: 8.0 }.advance(5.0, 30.0),
            AbRepeatAdvance::Cleared
        );
    }

    #[test]
    fn ab_repeat_advance_sanitizes_and_checks_duration_again() {
        for pos in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(
                AbRepeatState::Off.advance(pos, 30.0),
                AbRepeatAdvance::SetA { a: 0.0 }
            );
        }
        assert_eq!(
            AbRepeatState::Off.advance(29.01, 30.0),
            AbRepeatAdvance::RejectedNearEnd
        );
        assert_eq!(
            AbRepeatState::Off.advance(29.0, 30.0),
            AbRepeatAdvance::SetA { a: 29.0 }
        );
        for duration in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                AbRepeatState::Off.advance(30.0, duration),
                AbRepeatAdvance::SetA { a: 30.0 }
            );
        }
        assert_eq!(
            AbRepeatState::APending { a: 29.8 }.advance(29.5, 30.0),
            AbRepeatAdvance::RejectedNearEnd
        );
        assert_eq!(
            AbRepeatState::APending { a: 4.0 }.advance(90.0, 30.0),
            AbRepeatAdvance::Activated { a: 4.0, b: 30.0 }
        );
    }

    #[test]
    fn ab_repeat_effective_loop_priority() {
        use crate::settings::VideoLoopMode::*;
        for mode in [Off, Full, Chapter, Bookmark] {
            for has_ch in [false, true] {
                for has_bm in [false, true] {
                    for ab in [
                        AbRepeatState::Off,
                        AbRepeatState::APending { a: 2.0 },
                        AbRepeatState::Active { a: 2.0, b: 8.0 },
                    ] {
                        assert_eq!(
                            effective_loop_playback(true, ab, mode, has_ch, has_bm),
                            EffectiveLoopPlayback {
                                enabled: false,
                                ab_target: None
                            }
                        );
                        let actual = effective_loop_playback(false, ab, mode, has_ch, has_bm);
                        if matches!(ab, AbRepeatState::Active { .. }) {
                            assert_eq!(
                                actual,
                                EffectiveLoopPlayback {
                                    enabled: true,
                                    ab_target: Some(2.0)
                                }
                            );
                        } else {
                            assert_eq!(
                                actual,
                                EffectiveLoopPlayback {
                                    enabled: mode != Off,
                                    ab_target: None
                                }
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn ab_repeat_boundary_uses_existing_crossing_and_serial_rules() {
        use crate::settings::{BoundaryDecision::*, decide_boundary_action};
        for (prev, cur) in [(1.0, 8.0), (3.0, 8.0), (1.0, 20.0)] {
            assert_eq!(
                decide_boundary_action(prev, 0, cur, 0, 2.0, Some(8.0), 0.020),
                Loop { seek_to: 2.0 }
            );
        }
        assert_eq!(
            decide_boundary_action(9.0, 0, 10.0, 0, 2.0, Some(8.0), 0.020),
            Continue
        );
        assert_eq!(
            decide_boundary_action(3.0, 0, 8.0, 1, 2.0, Some(8.0), 0.020),
            BaselineUpdate
        );
        assert_eq!(
            decide_boundary_action(7.99, 0, 7.99, 0, 2.0, Some(8.0), 0.020),
            Continue
        );
    }
}

#[cfg(test)]
mod edit_tests {
    use super::{AbRepeatEdit::*, AbRepeatReject::*, *};

    #[test]
    fn ab_repeat_edit_transitions_and_exact_boundaries() {
        for state in [AbRepeatState::Off, AbRepeatState::APending { a: 2.0 }] {
            assert_eq!(state.set_start(29.0, 30.0), Pending { a: 29.0 });
            assert_eq!(state.set_start(29.01, 30.0), Rejected(NearEnd));
            assert_eq!(state.set_start(4.0, 30.0), Pending { a: 4.0 });
        }
        let active = AbRepeatState::Active { a: 2.0, b: 8.0 };
        assert_eq!(
            AbRepeatState::Active { a: 2.0, b: 30.0 }.set_start(29.0, 30.0),
            Active {
                a: 29.0,
                b: 30.0,
                seek_to_a: false
            }
        );
        assert_eq!(
            AbRepeatState::APending { a: 29.0 }.set_end(30.0, 30.0),
            Active {
                a: 29.0,
                b: 30.0,
                seek_to_a: true
            }
        );
        assert_eq!(
            active.set_start(7.75, 30.0),
            Active {
                a: 7.75,
                b: 8.0,
                seek_to_a: false
            }
        );
        assert_eq!(
            AbRepeatState::Off.set_end(0.25, 1.0),
            Active {
                a: 0.0,
                b: 0.25,
                seek_to_a: true
            }
        );
        for state in [AbRepeatState::APending { a: 2.0 }, active] {
            assert_eq!(
                state.set_end(2.25, 30.0),
                Active {
                    a: 2.0,
                    b: 2.25,
                    seek_to_a: true
                }
            );
            assert_eq!(
                state.set_end(90.0, 30.0),
                Active {
                    a: 2.0,
                    b: 30.0,
                    seek_to_a: true
                }
            );
        }
    }

    #[test]
    fn ab_repeat_edit_rejections_preserve_endpoints_and_order() {
        let active = AbRepeatState::Active { a: 2.0, b: 29.9 };
        assert_eq!(active.set_start(30.0, 30.0), Rejected(StartNotBeforeEnd));
        assert_eq!(active.set_start(29.8, 30.0), Rejected(TooShort));
        assert_eq!(active.set_start(29.5, 30.0), Rejected(NearEnd));
        for state in [
            AbRepeatState::APending { a: 29.5 },
            AbRepeatState::Active { a: 29.5, b: 30.0 },
        ] {
            assert_eq!(state.set_end(29.5, 30.0), Rejected(EndNotAfterStart));
            assert_eq!(state.set_end(20.0, 30.0), Rejected(EndNotAfterStart));
            assert_eq!(state.set_end(29.6, 30.0), Rejected(TooShort));
            assert_eq!(state.set_end(30.0, 30.0), Rejected(NearEnd));
        }
        assert_eq!(AbRepeatState::Off.set_end(0.0, 0.5), Rejected(TooShort));
        assert_eq!(AbRepeatState::Off.set_end(0.24, 0.5), Rejected(TooShort));
        assert_eq!(AbRepeatState::Off.set_end(0.25, 0.5), Rejected(NearEnd));
    }

    #[test]
    fn ab_repeat_edit_normalizes_nonfinite_negative_and_unknown_duration() {
        for pos in [f64::NAN, f64::INFINITY, -1.0] {
            for state in [AbRepeatState::Off, AbRepeatState::APending { a: 2.0 }] {
                assert_eq!(state.set_start(pos, 30.0), Pending { a: 0.0 });
            }
            assert_eq!(
                AbRepeatState::Active { a: 2.0, b: 8.0 }.set_start(pos, 30.0),
                Active {
                    a: 0.0,
                    b: 8.0,
                    seek_to_a: false
                }
            );
            assert_eq!(AbRepeatState::Off.set_end(pos, 30.0), Rejected(TooShort));
            for state in [
                AbRepeatState::APending { a: 2.0 },
                AbRepeatState::Active { a: 2.0, b: 8.0 },
            ] {
                assert_eq!(state.set_end(pos, 30.0), Rejected(EndNotAfterStart));
            }
        }
        for duration in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                AbRepeatState::Off.set_start(30.0, duration),
                Pending { a: 30.0 }
            );
            for state in [
                AbRepeatState::Off,
                AbRepeatState::APending { a: 0.0 },
                AbRepeatState::Active { a: 0.0, b: 8.0 },
            ] {
                assert_eq!(
                    state.set_end(30.0, duration),
                    Active {
                        a: 0.0,
                        b: 30.0,
                        seek_to_a: true
                    }
                );
            }
        }
    }
}
