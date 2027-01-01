//! Worker-local item timing. Only outcome totals are retained, never item paths.

use mimageviewer_safe_log::SafeText;
use std::time::{Duration, Instant};

enum ItemPhase {
    Waiting { previous_done: Option<Instant> },
    Processing { wait: Option<Duration> },
}

#[derive(Default)]
struct OutcomeTiming {
    outcome: &'static str,
    items: u64,
    process: Duration,
    wait: Duration,
    wait_max: Duration,
}

pub(crate) struct JobItemTiming {
    cat: &'static str,
    log_prefix: &'static str,
    started: Instant,
    phase: ItemPhase,
    outcomes: Vec<OutcomeTiming>,
}

impl JobItemTiming {
    pub(crate) fn new(cat: &'static str, log_prefix: &'static str, now: Instant) -> Self {
        Self {
            cat,
            log_prefix,
            started: now,
            phase: ItemPhase::Waiting {
                previous_done: None,
            },
            outcomes: Vec::new(),
        }
    }

    /// Call immediately after recv returns an item, excluding Finish commands.
    pub(crate) fn received(&mut self, now: Instant) -> Instant {
        let ItemPhase::Waiting { previous_done } = self.phase else {
            unreachable!("received before the previous item was done");
        };
        self.phase = ItemPhase::Processing {
            wait: previous_done.map(|done| now.duration_since(done)),
        };
        now
    }

    /// Call after ItemDone's send attempt, including its repaint request.
    pub(crate) fn done(&mut self, outcome: &'static str, received_at: Instant, now: Instant) {
        let ItemPhase::Processing { wait } = self.phase else {
            unreachable!("done without receiving an item");
        };
        let process = now.duration_since(received_at);
        self.phase = ItemPhase::Waiting {
            previous_done: Some(now),
        };
        let index = self
            .outcomes
            .iter()
            .position(|entry| entry.outcome == outcome)
            .unwrap_or_else(|| {
                self.outcomes.push(OutcomeTiming {
                    outcome,
                    ..Default::default()
                });
                self.outcomes.len() - 1
            });
        let entry = &mut self.outcomes[index];
        entry.items += 1;
        entry.process += process;
        if let Some(wait) = wait {
            entry.wait += wait;
            entry.wait_max = entry.wait_max.max(wait);
        }

        // Avoid JSON values and the per-event Vec entirely when perf is disabled.
        if crate::perf::is_enabled() {
            let mut values = crate::perf_fields!("outcome": outcome, "process_ms": process.as_secs_f64() * 1000.0);
            if let Some(wait) = wait {
                values.insert("wait_ms", crate::perf_value!(wait.as_secs_f64() * 1000.0));
            }
            crate::perf_event!(self.cat, "item", values);
        }
    }

    pub(crate) fn summary_line(&self, now: Instant) -> Option<SafeText> {
        if self.outcomes.is_empty() {
            return None;
        }
        let mut items = 0;
        let mut process = Duration::ZERO;
        let mut wait = Duration::ZERO;
        let mut wait_max = Duration::ZERO;
        for entry in &self.outcomes {
            items += entry.items;
            process += entry.process;
            wait += entry.wait;
            wait_max = wait_max.max(entry.wait_max);
        }
        let mut line = crate::safe_format!(
            "{}: timing items={items} wall_ms={} process_ms={} wait_ms={} wait_max_ms={}",
            self.log_prefix,
            rounded_ms(now.duration_since(self.started)),
            rounded_ms(process),
            rounded_ms(wait),
            rounded_ms(wait_max),
        );
        for entry in &self.outcomes {
            line.push(&crate::safe_format!(
                " | {} n={} process_ms={} wait_ms={}",
                entry.outcome,
                entry.items,
                rounded_ms(entry.process),
                rounded_ms(entry.wait),
            ));
        }
        Some(line)
    }

    /// Drop is the single output path, also covering early returns and breaks.
    pub(crate) fn finish(self) {
        drop(self);
    }
}

fn rounded_ms(duration: Duration) -> u128 {
    (duration.as_nanos() + 500_000) / 1_000_000
}

impl Drop for JobItemTiming {
    fn drop(&mut self) {
        if let Some(line) = self.summary_line(Instant::now()) {
            crate::logger::write(line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_item_has_no_wait() {
        let start = Instant::now();
        let mut timing = JobItemTiming::new("auto_tag", "auto_tag_job", start);
        let received = timing.received(start + Duration::from_millis(100));
        assert_eq!(received, start + Duration::from_millis(100));
        assert!(matches!(timing.phase, ItemPhase::Processing { wait: None }));
        timing.done("Created", received, start + Duration::from_millis(130));
        assert_eq!(timing.outcomes[0].process, Duration::from_millis(30));
        assert_eq!(timing.outcomes[0].wait, Duration::ZERO);
        assert_eq!(timing.outcomes[0].wait_max, Duration::ZERO);
    }

    #[test]
    fn separates_wait_from_processing() {
        let start = Instant::now();
        let mut timing = JobItemTiming::new("caption", "caption_job", start);
        let first = timing.received(start + Duration::from_millis(100));
        timing.done("Created", first, start + Duration::from_millis(130));
        let second = timing.received(start + Duration::from_millis(180));
        timing.done("Created", second, start + Duration::from_millis(190));
        assert_eq!(timing.outcomes[0].items, 2);
        assert_eq!(timing.outcomes[0].process, Duration::from_millis(40));
        assert_eq!(timing.outcomes[0].wait, Duration::from_millis(50));
    }

    #[test]
    fn aggregates_outcomes_and_wait_maximum() {
        let start = Instant::now();
        let mut timing = JobItemTiming::new("transcript", "transcript_job", start);
        for (outcome, received_ms, done_ms) in [
            ("Created", 10, 20),
            ("AlreadyCreated", 25, 27),
            ("Created", 47, 57),
            ("AlreadyCreated", 87, 89),
        ] {
            let received = timing.received(start + Duration::from_millis(received_ms));
            timing.done(outcome, received, start + Duration::from_millis(done_ms));
        }
        let created = &timing.outcomes[0];
        assert_eq!(created.items, 2);
        assert_eq!(created.process, Duration::from_millis(20));
        assert_eq!(created.wait, Duration::from_millis(20));
        assert_eq!(created.wait_max, Duration::from_millis(20));
        let skipped = &timing.outcomes[1];
        assert_eq!(skipped.items, 2);
        assert_eq!(skipped.process, Duration::from_millis(4));
        assert_eq!(skipped.wait, Duration::from_millis(35));
        assert_eq!(skipped.wait_max, Duration::from_millis(30));
        assert!(
            timing
                .summary_line(start + Duration::from_millis(100))
                .unwrap()
                .as_str()
                .contains("items=4 wall_ms=100 process_ms=24 wait_ms=55 wait_max_ms=30")
        );
    }

    #[test]
    fn no_completed_items_has_no_summary() {
        let start = Instant::now();
        let mut timing = JobItemTiming::new("auto_tag", "auto_tag_job", start);
        assert_eq!(timing.summary_line(start), None);
        timing.received(start + Duration::from_millis(5));
        assert_eq!(timing.summary_line(start + Duration::from_millis(10)), None);
    }

    #[test]
    fn summary_format_preserves_first_seen_outcome_order() {
        let start = Instant::now();
        let mut timing = JobItemTiming::new("auto_tag", "auto_tag_job", start);
        let first = timing.received(start + Duration::from_millis(10));
        timing.done("Missing", first, start + Duration::from_millis(12));
        let second = timing.received(start + Duration::from_millis(16));
        timing.done("Created", second, start + Duration::from_millis(25));
        let third = timing.received(start + Duration::from_millis(30));
        timing.done("Missing", third, start + Duration::from_millis(33));
        let expected = concat!(
            "auto_tag_job: timing items=3 wall_ms=40 process_ms=14 wait_ms=9 wait_max_ms=5",
            " | Missing n=2 process_ms=5 wait_ms=5",
            " | Created n=1 process_ms=9 wait_ms=4",
        );
        assert_eq!(
            timing
                .summary_line(start + Duration::from_millis(40))
                .map(SafeText::into_string),
            Some(expected.to_owned())
        );
    }

    #[test]
    fn summary_rounds_after_adding_submillisecond_durations() {
        let start = Instant::now();
        let mut timing = JobItemTiming::new("auto_tag", "auto_tag_job", start);
        for (outcome, received_us, done_us) in [
            ("Created", 0, 400),
            ("Created", 800, 1200),
            ("AlreadyCreated", 1700, 2100),
        ] {
            let received = timing.received(start + Duration::from_micros(received_us));
            timing.done(outcome, received, start + Duration::from_micros(done_us));
        }
        let expected = concat!(
            "auto_tag_job: timing items=3 wall_ms=3 process_ms=1 wait_ms=1 wait_max_ms=1",
            " | Created n=2 process_ms=1 wait_ms=0",
            " | AlreadyCreated n=1 process_ms=0 wait_ms=1",
        );
        assert_eq!(
            timing
                .summary_line(start + Duration::from_micros(2500))
                .map(SafeText::into_string),
            Some(expected.to_owned())
        );
    }

    #[test]
    fn retained_entries_depend_on_outcome_kinds_not_item_count() {
        let start = Instant::now();
        let mut timing = JobItemTiming::new("auto_tag", "auto_tag_job", start);
        for _ in 0..220_000 {
            let received = timing.received(start);
            timing.done("AlreadyCreated", received, start);
        }
        assert_eq!(timing.outcomes.len(), 1);
        assert_eq!(timing.outcomes[0].items, 220_000);
    }
}
