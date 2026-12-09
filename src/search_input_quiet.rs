//! A search-input quiet period, independent of the field and its search worker.
//! The caller owns the optional reservation and supplies a monotonic clock.

use std::time::Duration;

pub const SEARCH_INPUT_QUIET_MS: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchInputQuietReservation {
    Waiting { deadline: Duration },
    Composing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchInputQuietPoll {
    Wait(Duration),
    Composing,
    Ready,
}

impl SearchInputQuietReservation {
    pub fn arm(now: Duration) -> Self {
        Self::Waiting {
            deadline: now + Duration::from_millis(SEARCH_INPUT_QUIET_MS),
        }
    }

    /// Poll every pass and re-request repaint after the returned remaining time.
    /// Composition end restarts the full wait even when the text did not change.
    pub fn poll(&mut self, now: Duration, composing: bool) -> SearchInputQuietPoll {
        if composing {
            *self = Self::Composing;
            return SearchInputQuietPoll::Composing;
        }
        if matches!(self, Self::Composing) {
            *self = Self::arm(now);
        }
        let Self::Waiting { deadline } = *self else {
            unreachable!();
        };
        if now < deadline {
            SearchInputQuietPoll::Wait(deadline - now)
        } else {
            SearchInputQuietPoll::Ready
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn search_input_quiet_rearm_extends_deadline() {
        let mut reservation = SearchInputQuietReservation::arm(ms(0));
        assert_eq!(
            reservation.poll(ms(100), false),
            SearchInputQuietPoll::Wait(ms(200))
        );
        reservation = SearchInputQuietReservation::arm(ms(250));
        assert_eq!(
            reservation.poll(ms(300), false),
            SearchInputQuietPoll::Wait(ms(250))
        );
        assert_eq!(
            reservation.poll(ms(550), false),
            SearchInputQuietPoll::Ready
        );
    }

    #[test]
    fn search_input_quiet_composition_blocks_past_deadline() {
        let mut reservation = SearchInputQuietReservation::arm(ms(0));
        assert_eq!(
            reservation.poll(ms(100), true),
            SearchInputQuietPoll::Composing
        );
        assert_eq!(
            reservation.poll(ms(1000), true),
            SearchInputQuietPoll::Composing
        );
    }

    #[test]
    fn search_input_quiet_composition_end_waits_full_period() {
        let mut reservation = SearchInputQuietReservation::arm(ms(0));
        reservation.poll(ms(1000), true);
        assert_eq!(
            reservation.poll(ms(1500), false),
            SearchInputQuietPoll::Wait(ms(300))
        );
        assert_eq!(
            reservation.poll(ms(1799), false),
            SearchInputQuietPoll::Wait(ms(1))
        );
        assert_eq!(
            reservation.poll(ms(1800), false),
            SearchInputQuietPoll::Ready
        );
    }

    #[test]
    fn search_input_quiet_discard_does_not_fire() {
        let mut reservation = Some(SearchInputQuietReservation::arm(ms(0)));
        assert!(reservation.take().is_some());
        assert_eq!(reservation.as_mut().map(|r| r.poll(ms(1000), false)), None);
    }
}
