//! Output-local diagnostics only. No scheduling, visibility or retry decisions.
//! Checkpoints stop collecting after the one startup report.

use std::time::{Duration, Instant};

use super::native_presenter::NativePresentOutcome;

// The stage is also the typed reason when startup is waiting or times out.
macro_rules! stages {
    ($($stage:ident => $label:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug)]
        pub(super) enum StartupStage { $($stage),+ }
        impl StartupStage {
            const ALL: &'static [Self] = &[$(Self::$stage),+];
            fn label(self) -> &'static str {
                match self { $(Self::$stage => $label),+ }
            }
        }
    };
}

stages! {
    Vst3Setup => "vst3_setup",
    VideoGrade => "video_grade",
    PanoramaPose => "panorama_pose",
    VideoZoom => "video_zoom",
    OverlaySetup => "overlay_setup",
    InitialOverlay => "initial_overlay",
    InitialPrime => "initial_prime",
    PumpReady => "pump_target_ready",
    PumpCommit => "pump_target_commit",
    WindowPublished => "wait_window_published",
    PumpRetire => "pump_target_retire",
    SourceSetup => "source_setup",
    VramTrace => "initial_vram_trace",
    AdapterIdentity => "adapter_identity",
    LoopPrelude => "loop_prelude",
    Commands => "commands",
    InputAndOverlay => "input_and_overlay",
    Receive => "receive",
    Select => "select_candidate",
    ScalePresent => "desired_scale_present",
    Present => "present",
    WaitFrame => "wait_frame",
    WaitClock => "wait_clock",
    WaitPaused => "wait_paused",
    WaitHidden => "hidden_hold",
    WaitPresentFailure => "wait_after_present_failure",
}

#[derive(Clone, Copy)]
pub(super) enum StartupMilestone {
    FirstLoop,
    FirstReceive,
    FirstCandidate,
    FirstPresentCall,
}

impl StartupMilestone {
    const ALL: [Self; 4] = [
        Self::FirstLoop,
        Self::FirstReceive,
        Self::FirstCandidate,
        Self::FirstPresentCall,
    ];
    fn label(self) -> &'static str {
        match self {
            Self::FirstLoop => "first_loop_ms",
            Self::FirstReceive => "first_receive_ms",
            Self::FirstCandidate => "first_candidate_ms",
            Self::FirstPresentCall => "first_present_call_ms",
        }
    }
}

#[derive(Clone, Copy)]
enum StartupResult {
    FirstPresent,
    Timeout,
    Stopped,
}

impl StartupResult {
    fn label(self) -> &'static str {
        match self {
            Self::FirstPresent => "first_present",
            Self::Timeout => "timeout",
            Self::Stopped => "stopped",
        }
    }
}

struct Measurement {
    started: Instant,
    stage_started: Instant,
    stage: StartupStage,
    durations: [Duration; StartupStage::ALL.len()],
    milestones: [Option<Duration>; StartupMilestone::ALL.len()],
}

impl Measurement {
    fn mark(&mut self, milestone: StartupMilestone, now: Instant) {
        self.milestones[milestone as usize]
            .get_or_insert(now.saturating_duration_since(self.started));
    }

    fn settle(&mut self, now: Instant) {
        self.durations[self.stage as usize] += now.saturating_duration_since(self.stage_started);
        self.stage_started = now;
    }

    fn emit(&self, result: StartupResult, now: Instant, outcome: Option<&NativePresentOutcome>) {
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let stage_ms: serde_json::Map<String, serde_json::Value> = StartupStage::ALL
            .iter()
            .map(|stage| {
                (
                    stage.label().to_string(),
                    serde_json::Value::from(ms(self.durations[*stage as usize])),
                )
            })
            .collect();
        let mut fields = vec![
            ("result", serde_json::Value::from(result.label())),
            ("reason", serde_json::Value::from(self.stage.label())),
            (
                "elapsed_ms",
                serde_json::Value::from(ms(now.saturating_duration_since(self.started))),
            ),
            ("stage_ms", serde_json::Value::Object(stage_ms)),
        ];
        for milestone in StartupMilestone::ALL {
            fields.push((
                milestone.label(),
                self.milestones[milestone as usize]
                    .map(|d| serde_json::Value::from(ms(d)))
                    .unwrap_or(serde_json::Value::Null),
            ));
        }
        fields.push((
            "present_metrics",
            outcome
                .map(|outcome| {
                    serde_json::json!({
                        "keyed_mutex_acquire_ms": outcome.keyed_mutex_acquire_ms,
                        "open_shared_ms": outcome.open_shared_ms,
                        "fence_wait_ms": outcome.fence_wait_ms,
                        "copy_call_ms": outcome.copy_call_ms,
                        "copy_ms": outcome.copy_ms,
                        "present_waitable_ms": outcome.present_waitable_ms,
                        "present_call_ms": outcome.present_call_ms,
                        "present_ms": outcome.present_ms,
                    })
                })
                .unwrap_or(serde_json::Value::Null),
        ));
        // One compact line, with the same named fields as the perf event.
        let details: serde_json::Map<String, serde_json::Value> = fields
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect();
        crate::logger::log(format!(
            "[native-video] startup timeline {}",
            serde_json::Value::Object(details)
        ));
        crate::perf::event("native_presenter", "startup_timeline", None, 0, &fields);
    }
}

pub(super) struct NativeStartupTimeline {
    pending: Option<Measurement>,
}

impl NativeStartupTimeline {
    pub(super) fn new(started: Instant, video: bool) -> Self {
        Self {
            pending: video.then_some(Measurement {
                started,
                stage_started: started,
                stage: StartupStage::Vst3Setup,
                durations: [Duration::ZERO; StartupStage::ALL.len()],
                milestones: [None; StartupMilestone::ALL.len()],
            }),
        }
    }

    #[cfg(test)]
    pub(super) fn is_pending_for_test(&self) -> bool {
        self.pending.is_some()
    }

    // No Instant::now(), allocations or logging once the report has been emitted.
    pub(super) fn enter(&mut self, stage: StartupStage) {
        let Some(measurement) = self.pending.as_mut() else {
            return;
        };
        let now = Instant::now();
        measurement.settle(now);
        if now.saturating_duration_since(measurement.started) >= Duration::from_secs(5) {
            self.finish(StartupResult::Timeout, now, None);
        } else {
            measurement.stage = stage;
        }
    }

    // Check a long-running stage without changing it or controlling its wait.
    // The publish wait calls this on its existing 10ms receive timeouts.
    pub(super) fn checkpoint(&mut self) {
        if self.pending.is_none() {
            return;
        }
        let now = Instant::now();
        if let Some(measurement) = self.checkpoint_at(now) {
            measurement.emit(StartupResult::Timeout, now, None);
        }
    }

    // Return the single completed report so deadline accounting can be tested
    // with a supplied clock, without emitting logger/perf output from tests.
    fn checkpoint_at(&mut self, now: Instant) -> Option<Measurement> {
        let measurement = self.pending.as_ref()?;
        if now.saturating_duration_since(measurement.started) < Duration::from_secs(5) {
            return None;
        }
        let mut measurement = self.pending.take()?;
        measurement.settle(now);
        Some(measurement)
    }

    pub(super) fn mark(&mut self, milestone: StartupMilestone) {
        if let Some(measurement) = self.pending.as_mut()
            && measurement.milestones[milestone as usize].is_none()
        {
            measurement.mark(milestone, Instant::now());
        }
    }

    pub(super) fn mark_at(&mut self, milestone: StartupMilestone, now: Instant) {
        if let Some(measurement) = self.pending.as_mut() {
            measurement.mark(milestone, now);
        }
    }

    pub(super) fn present_attempt_started(&self) -> Option<Instant> {
        self.pending.as_ref().map(|_| Instant::now())
    }

    // Helpers can present a Hidden frame before the normal queue path. Returning
    // their existing outcome lets this output observe that success, too.
    pub(super) fn observe_present(
        &mut self,
        started: Option<Instant>,
        outcome: Option<&NativePresentOutcome>,
    ) {
        if let Some(outcome) = outcome {
            if let Some(started) = started {
                self.mark_at(StartupMilestone::FirstPresentCall, started);
            }
            self.presented(outcome);
        }
    }

    pub(super) fn presented(&mut self, outcome: &NativePresentOutcome) {
        if self.pending.is_none() {
            return;
        }
        let now = Instant::now();
        if let Some((measurement, result)) = self.take_presented_at(now) {
            measurement.emit(result, now, Some(outcome));
        }
    }

    // The caller supplies the visibility boundary: a hidden initial prime calls
    // presented only after Published, while keeping its original GPU metrics.
    fn take_presented_at(&mut self, now: Instant) -> Option<(Measurement, StartupResult)> {
        let mut measurement = self.pending.take()?;
        let result = if now.saturating_duration_since(measurement.started) >= Duration::from_secs(5)
        {
            StartupResult::Timeout
        } else {
            StartupResult::FirstPresent
        };
        measurement.settle(now);
        Some((measurement, result))
    }

    fn finish(
        &mut self,
        result: StartupResult,
        now: Instant,
        outcome: Option<&NativePresentOutcome>,
    ) {
        if let Some(mut measurement) = self.pending.take() {
            measurement.settle(now);
            measurement.emit(result, now, outcome);
        }
    }
}

impl NativeStartupTimeline {
    // Drop and CPU-only stop regressions share the same terminal bookkeeping.
    fn finish_stopped_with(
        &mut self,
        now: Instant,
        emit: impl FnOnce(&Measurement, StartupResult, Instant),
    ) {
        if let Some(mut measurement) = self.pending.take() {
            let result =
                if now.saturating_duration_since(measurement.started) >= Duration::from_secs(5) {
                    StartupResult::Timeout
                } else {
                    StartupResult::Stopped
                };
            measurement.settle(now);
            emit(&measurement, result, now);
        }
    }

    #[cfg(test)]
    pub(super) fn finish_stopped_for_test(&mut self, emit: impl FnOnce(&str, &str)) {
        self.finish_stopped_with(Instant::now(), |measurement, result, _| {
            emit(result.label(), measurement.stage.label());
        });
    }
}

impl Drop for NativeStartupTimeline {
    fn drop(&mut self) {
        if self.pending.is_none() {
            return;
        }
        self.finish_stopped_with(Instant::now(), |measurement, result, now| {
            measurement.emit(result, now, None);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_prime_and_publish_wait_remain_separate_until_visible_completion_once() {
        let started = Instant::now();
        let mut timeline = NativeStartupTimeline::new(started, true);
        let measurement = timeline.pending.as_mut().unwrap();
        measurement.settle(started + Duration::from_millis(10));
        measurement.stage = StartupStage::InitialPrime;
        measurement.mark(
            StartupMilestone::FirstPresentCall,
            started + Duration::from_millis(30),
        );
        measurement.settle(started + Duration::from_millis(50));
        measurement.stage = StartupStage::PumpReady;
        measurement.settle(started + Duration::from_millis(55));
        measurement.stage = StartupStage::PumpCommit;
        measurement.settle(started + Duration::from_millis(60));
        measurement.stage = StartupStage::WindowPublished;
        assert!(timeline.pending.is_some());
        let (measurement, result) = timeline
            .take_presented_at(started + Duration::from_millis(160))
            .unwrap();
        assert_eq!(result.label(), "first_present");
        assert_eq!(measurement.stage.label(), "wait_window_published");
        assert_eq!(StartupStage::InitialPrime.label(), "initial_prime");
        assert_eq!(
            measurement.durations[StartupStage::InitialPrime as usize],
            Duration::from_millis(40)
        );
        assert_eq!(
            measurement.durations[StartupStage::WindowPublished as usize],
            Duration::from_millis(100)
        );
        assert_eq!(
            measurement.durations.iter().copied().sum::<Duration>(),
            Duration::from_millis(160)
        );
        assert_eq!(
            measurement.milestones[StartupMilestone::FirstPresentCall as usize],
            Some(Duration::from_millis(30))
        );
        assert!(
            timeline
                .take_presented_at(started + Duration::from_millis(170))
                .is_none()
        );
    }

    #[test]
    fn native_output_cancel_timeline_drop_terminal_keeps_reason_and_timeout() {
        for (elapsed, expected) in [
            (Duration::from_millis(4999), "stopped"),
            (Duration::from_secs(5), "timeout"),
        ] {
            let started = Instant::now();
            let mut timeline = NativeStartupTimeline::new(started, true);
            timeline.pending.as_mut().unwrap().stage = StartupStage::WindowPublished;
            let mut reports = Vec::new();
            timeline.finish_stopped_with(started + elapsed, |measurement, result, _| {
                reports.push((result.label(), measurement.stage.label()));
            });
            assert_eq!(reports, vec![(expected, "wait_window_published")]);
            assert!(timeline.pending.is_none());
            timeline.finish_stopped_with(started + elapsed, |_, _, _| {
                panic!("Drop must not emit a second terminal report")
            });
        }
    }

    #[test]
    fn checkpoint_preserves_publish_stage_and_reports_timeout_once_at_five_seconds() {
        let started = Instant::now();
        let mut timeline = NativeStartupTimeline::new(started, true);
        let measurement = timeline.pending.as_mut().unwrap();
        measurement.settle(started + Duration::from_secs(1));
        measurement.stage = StartupStage::WindowPublished;

        assert!(
            timeline
                .checkpoint_at(started + Duration::from_millis(4999))
                .is_none()
        );
        let measurement = timeline.pending.as_ref().unwrap();
        assert_eq!(measurement.stage.label(), "wait_window_published");
        assert_eq!(measurement.stage_started, started + Duration::from_secs(1));

        let report = timeline
            .checkpoint_at(started + Duration::from_secs(5))
            .unwrap();
        assert_eq!(report.stage.label(), "wait_window_published");
        assert_eq!(
            report.durations[StartupStage::WindowPublished as usize],
            Duration::from_secs(4)
        );
        assert_eq!(
            report.durations.iter().copied().sum::<Duration>(),
            Duration::from_secs(5)
        );
        assert!(timeline.pending.is_none());
        assert!(
            timeline
                .checkpoint_at(started + Duration::from_secs(6))
                .is_none()
        );
        timeline.checkpoint();
        assert!(
            NativeStartupTimeline::new(started, false)
                .checkpoint_at(started + Duration::from_secs(5))
                .is_none()
        );
    }

    #[test]
    fn stages_partition_startup_and_repeated_waits_accumulate() {
        let started = Instant::now();
        let mut timeline = NativeStartupTimeline::new(started, true);
        let measurement = timeline.pending.as_mut().unwrap();
        measurement.settle(started + Duration::from_millis(20));
        measurement.stage = StartupStage::WaitFrame;
        measurement.settle(started + Duration::from_millis(30));
        measurement.stage = StartupStage::Receive;
        measurement.settle(started + Duration::from_millis(32));
        measurement.stage = StartupStage::WaitFrame;
        measurement.settle(started + Duration::from_millis(40));
        assert_eq!(
            measurement.durations[StartupStage::Vst3Setup as usize],
            Duration::from_millis(20)
        );
        assert_eq!(
            measurement.durations[StartupStage::Receive as usize],
            Duration::from_millis(2)
        );
        assert_eq!(
            measurement.durations[StartupStage::WaitFrame as usize],
            Duration::from_millis(18)
        );
        assert_eq!(
            measurement.durations.iter().copied().sum::<Duration>(),
            Duration::from_millis(40)
        );
        // Do not emit diagnostic logs from this pure accounting test.
        timeline.pending.take();
    }

    #[test]
    fn milestones_keep_the_first_observation_and_disabled_timeline_stays_empty() {
        let started = Instant::now();
        let mut timeline = NativeStartupTimeline::new(started, true);
        timeline.mark_at(
            StartupMilestone::FirstReceive,
            started + Duration::from_millis(40),
        );
        timeline.mark_at(
            StartupMilestone::FirstReceive,
            started + Duration::from_millis(70),
        );
        assert_eq!(
            timeline.pending.as_ref().unwrap().milestones[StartupMilestone::FirstReceive as usize],
            Some(Duration::from_millis(40))
        );
        timeline.pending.take();
        timeline.enter(StartupStage::Present);
        timeline.mark(StartupMilestone::FirstCandidate);
        assert!(timeline.pending.is_none());
        assert!(NativeStartupTimeline::new(started, false).pending.is_none());
    }
}
