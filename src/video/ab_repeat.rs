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

impl AbRepeatState {
    /// Continuous playback is global; snapshots can precede this context's next poll.
    pub fn for_display(self, continuous: bool) -> Self {
        if continuous { Self::Off } else { self }
    }

    pub fn is_off(self) -> bool {
        matches!(self, Self::Off)
    }

    pub fn advance(self, pos: f64, duration: f64) -> AbRepeatAdvance {
        use AbRepeatAdvance::*;
        let duration = (duration.is_finite() && duration > 0.0).then_some(duration);
        let pos = if pos.is_finite() { pos.max(0.0) } else { 0.0 };
        let pos = duration.map_or(pos, |d| pos.min(d));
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
    fn continuous_display_masks_pending_and_active_before_context_poll() {
        for state in [
            AbRepeatState::Off,
            AbRepeatState::APending { a: 2.0 },
            AbRepeatState::Active { a: 2.0, b: 8.0 },
        ] {
            assert_eq!(state.for_display(true), AbRepeatState::Off);
            assert_eq!(state.for_display(false), state);
        }
    }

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
