//! Diagnostic policy only: never changes channel back-pressure or playback state.

use std::time::Duration;

use crate::video::engine::actor::state_code;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ConsumerState {
    pub engine: u8,
    pub playing: bool,
    pub seeking: bool,
}

impl ConsumerState {
    fn intentionally_stopped(self) -> bool {
        !self.playing
            && !self.seeking
            && matches!(self.engine, state_code::PAUSED | state_code::EOF)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Notice {
    Enter {
        state: ConsumerState,
    },
    Exit {
        state: ConsumerState,
        stopped_for: Duration,
    },
    Periodic,
}

#[derive(Clone, Copy)]
enum Phase {
    Active {
        last_report: Duration,
    },
    Stopped {
        state: ConsumerState,
        since: Duration,
        reported: bool,
    },
    Finished,
}

/// Elapsed time is supplied by the caller, so long pauses need no sleeping tests.
pub(super) struct SendWaitPolicy {
    interval: Duration,
    phase: Phase,
}

impl SendWaitPolicy {
    pub fn new(interval: Duration, state: ConsumerState) -> Self {
        Self {
            interval,
            phase: Self::phase_for(state, Duration::ZERO),
        }
    }

    fn phase_for(state: ConsumerState, now: Duration) -> Phase {
        if state.intentionally_stopped() {
            Phase::Stopped {
                state,
                since: now,
                reported: false,
            }
        } else {
            Phase::Active { last_report: now }
        }
    }

    pub fn poll(&mut self, elapsed: Duration, state: ConsumerState) -> Option<Notice> {
        match self.phase {
            Phase::Finished => None,
            Phase::Stopped {
                state: previous,
                since,
                reported,
            } if !state.intentionally_stopped() || previous != state => {
                self.phase = Self::phase_for(state, elapsed);
                reported.then_some(Notice::Exit {
                    state: previous,
                    stopped_for: elapsed.saturating_sub(since),
                })
            }
            Phase::Stopped {
                state,
                since,
                reported,
            } => {
                if !reported && elapsed.saturating_sub(since) >= self.interval {
                    self.phase = Phase::Stopped {
                        state,
                        since,
                        reported: true,
                    };
                    Some(Notice::Enter { state })
                } else {
                    None
                }
            }
            Phase::Active { .. } if state.intentionally_stopped() => {
                self.phase = Self::phase_for(state, elapsed);
                None
            }
            Phase::Active { last_report } => {
                if elapsed.saturating_sub(last_report) >= self.interval {
                    self.phase = Phase::Active {
                        last_report: elapsed,
                    };
                    Some(Notice::Periodic)
                } else {
                    None
                }
            }
        }
    }

    pub fn finish(&mut self, elapsed: Duration) -> Option<Notice> {
        let previous = std::mem::replace(&mut self.phase, Phase::Finished);
        match previous {
            Phase::Stopped {
                state,
                since,
                reported: true,
            } => Some(Notice::Exit {
                state,
                stopped_for: elapsed.saturating_sub(since),
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(engine: u8) -> ConsumerState {
        ConsumerState {
            engine,
            playing: engine == state_code::PLAYING,
            seeking: false,
        }
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn only_confirmed_pause_and_eof_suppress_periodic_diagnostics() {
        for engine in [
            state_code::IDLE,
            state_code::LOADING,
            state_code::BUFFERING,
            state_code::PLAYING,
            state_code::PAUSED,
            state_code::SEEKING,
            state_code::EOF,
            255,
        ] {
            for playing in [false, true] {
                for seeking in [false, true] {
                    let snapshot = ConsumerState {
                        engine,
                        playing,
                        seeking,
                    };
                    assert_eq!(
                        snapshot.intentionally_stopped(),
                        matches!(engine, state_code::PAUSED | state_code::EOF)
                            && !playing
                            && !seeking
                    );
                }
            }
        }
    }

    #[test]
    fn forty_minute_pause_emits_one_entry_and_one_total_summary() {
        let paused = state(state_code::PAUSED);
        let mut policy = SendWaitPolicy::new(ms(250), paused);
        assert_eq!(policy.poll(ms(249), paused), None);
        assert_eq!(
            policy.poll(ms(250), paused),
            Some(Notice::Enter { state: paused })
        );
        for elapsed in [500, 1_000, 500_000, 2_400_000] {
            assert_eq!(policy.poll(ms(elapsed), paused), None);
        }
        assert_eq!(
            policy.finish(ms(2_400_001)),
            Some(Notice::Exit {
                state: paused,
                stopped_for: ms(2_400_001),
            })
        );
        assert_eq!(policy.finish(ms(2_400_002)), None);
        assert_eq!(policy.poll(ms(2_400_003), paused), None);
    }

    #[test]
    fn short_stopped_wait_has_no_unpaired_exit() {
        let paused = state(state_code::PAUSED);
        for interval in [ms(250), ms(500)] {
            let mut policy = SendWaitPolicy::new(interval, paused);
            assert_eq!(policy.poll(ms(20), paused), None);
            assert_eq!(policy.finish(ms(21)), None);
        }
    }

    #[test]
    fn resume_restores_periodic_cadence_and_seek_is_diagnosed() {
        for interval in [ms(250), ms(500)] {
            let paused = state(state_code::PAUSED);
            for next in [
                state(state_code::PLAYING),
                state(state_code::BUFFERING),
                ConsumerState {
                    seeking: true,
                    ..paused
                },
            ] {
                let mut policy = SendWaitPolicy::new(interval, paused);
                assert_eq!(
                    policy.poll(interval, paused),
                    Some(Notice::Enter { state: paused })
                );
                assert!(matches!(
                    policy.poll(ms(10_000), next),
                    Some(Notice::Exit { .. })
                ));
                assert_eq!(policy.poll(ms(10_000) + interval - ms(1), next), None);
                assert_eq!(
                    policy.poll(ms(10_000) + interval, next),
                    Some(Notice::Periodic)
                );
                assert_eq!(
                    policy.poll(ms(10_000) + interval * 2, next),
                    Some(Notice::Periodic)
                );
                assert_eq!(policy.finish(ms(20_000)), None);
            }
        }
    }

    #[test]
    fn active_waits_keep_demux_and_audio_intervals() {
        let playing = state(state_code::PLAYING);
        for interval in [ms(250), ms(500)] {
            let mut policy = SendWaitPolicy::new(interval, playing);
            assert_eq!(policy.poll(interval - ms(1), playing), None);
            assert_eq!(policy.poll(interval, playing), Some(Notice::Periodic));
            assert_eq!(policy.poll(interval * 2 - ms(1), playing), None);
            assert_eq!(policy.poll(interval * 2, playing), Some(Notice::Periodic));
            assert_eq!(policy.finish(interval * 3), None);
        }
    }

    #[test]
    fn actual_clock_seek_override_prevents_suppressing_a_paused_seek() {
        use crate::video::clock::AvClock;
        use std::sync::{
            Arc,
            atomic::{AtomicU8, AtomicU64},
        };

        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        let engine_state = AtomicU8::new(state_code::PAUSED);
        assert!(
            super::super::send_wait_consumer_state(&clock, &engine_state).intentionally_stopped()
        );
        clock.request_seek_before_publish_for_test(2.0, || {
            assert!(!clock.peek_seek_request_pending());
            let snapshot = super::super::send_wait_consumer_state(&clock, &engine_state);
            assert!(snapshot.seeking);
            assert!(!snapshot.intentionally_stopped());
        });
        let snapshot = super::super::send_wait_consumer_state(&clock, &engine_state);
        assert!(!snapshot.intentionally_stopped());
    }

    #[test]
    fn playing_to_pause_to_eof_reports_each_stopped_segment_once() {
        let playing = state(state_code::PLAYING);
        let paused = state(state_code::PAUSED);
        let eof = state(state_code::EOF);
        let mut policy = SendWaitPolicy::new(ms(250), playing);
        assert_eq!(policy.poll(ms(250), playing), Some(Notice::Periodic));
        assert_eq!(policy.poll(ms(500), paused), None);
        assert_eq!(policy.poll(ms(749), paused), None);
        assert_eq!(
            policy.poll(ms(750), paused),
            Some(Notice::Enter { state: paused })
        );
        assert_eq!(
            policy.poll(ms(1_000), eof),
            Some(Notice::Exit {
                state: paused,
                stopped_for: ms(500)
            })
        );
        assert_eq!(
            policy.poll(ms(1_250), eof),
            Some(Notice::Enter { state: eof })
        );
        assert_eq!(
            policy.finish(ms(1_500)),
            Some(Notice::Exit {
                state: eof,
                stopped_for: ms(500)
            })
        );
    }
}
