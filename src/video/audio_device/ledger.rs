//! The audio-device thread owns every physical output in this list.
use super::feed::Feed;
use super::*;

const STANDBY_DURATION: Duration = Duration::from_secs(3);
const MODE_CHANGE_SILENCE: Duration = Duration::from_millis(1100);

pub(in crate::video) struct Timing {
    pub(super) standby: Duration,
    pub(super) mode_change: Duration,
    pub(super) now: Box<dyn Fn() -> Instant + Send + Sync>,
    pub(super) wait: Box<dyn Fn(Duration) + Send + Sync>,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            standby: STANDBY_DURATION,
            mode_change: MODE_CHANGE_SILENCE,
            now: Box::new(Instant::now),
            wait: Box::new(std::thread::sleep),
        }
    }
}

#[cfg(test)]
#[derive(Clone)]
pub(in crate::video) struct ManualTime {
    now: Arc<Mutex<Instant>>,
    pub(super) waits: Arc<Mutex<Vec<Duration>>>,
    pub(super) wait_gate: Arc<Mutex<Option<(Sender<()>, Receiver<()>)>>>,
}
#[cfg(test)]
impl ManualTime {
    pub(in crate::video) fn new() -> Self {
        Self {
            now: Arc::new(Mutex::new(Instant::now())),
            waits: Arc::new(Mutex::new(Vec::new())),
            wait_gate: Arc::new(Mutex::new(None)),
        }
    }
    pub(in crate::video) fn advance(&self, duration: Duration) {
        *self.now.lock().unwrap() += duration;
    }
    pub(in crate::video) fn timing(&self, standby: Duration, mode_change: Duration) -> Timing {
        let clock = self.clone();
        let waiting = self.clone();
        Timing {
            standby,
            mode_change,
            now: Box::new(move || *clock.now.lock().unwrap()),
            wait: Box::new(move |duration| {
                waiting.waits.lock().unwrap().push(duration);
                if let Some((entered, resume)) = waiting.wait_gate.lock().unwrap().take() {
                    entered.send(()).unwrap();
                    resume.recv_timeout(Duration::from_secs(2)).unwrap();
                }
                waiting.advance(duration);
            }),
        }
    }
}

pub(super) enum Owner {
    InUse(Arc<AudioOutputRequest>),
    Standby { request_id: u64, since: Instant },
    WarmUp { until: Instant },
}
pub(super) struct OpenOutput {
    _stream: PhysicalStream,
    pub(super) feed: Arc<Feed>,
    pub(super) format: OpenedFormat,
    pub(super) stream_id: u64,
    pub(super) exclusive_failure: Option<String>,
    pub(super) owner: Owner,
}
pub(in crate::video) struct Opened {
    pub(super) format: OpenedFormat,
    pub(super) stream_id: u64,
    pub(super) reused: bool,
}
pub(in crate::video) struct Ledger {
    pub(super) outputs: Vec<OpenOutput>,
    pub(super) timing: Arc<Timing>,
}
impl Ledger {
    pub(super) fn new(timing: Arc<Timing>) -> Self {
        Self {
            outputs: Vec::new(),
            timing,
        }
    }
    pub(super) fn now(&self) -> Instant {
        (self.timing.now)()
    }
    pub(super) fn timeout(&self) -> Duration {
        let now = self.now();
        self.outputs
            .iter()
            .filter_map(|output| match output.owner {
                Owner::InUse(_) => None,
                Owner::Standby { since, .. } => Some(since + self.timing.standby),
                Owner::WarmUp { until } => Some(until),
            })
            .min()
            .map(|until| until.saturating_duration_since(now))
            .unwrap_or(Duration::from_secs(3600))
    }
    pub(in crate::video) fn exclusive_open(&self, endpoint: &str) -> bool {
        self.outputs.iter().any(|output| {
            output.format.endpoint_id == endpoint
                && output.format.backend == BackendKind::WasapiExclusive
        })
    }
    pub(super) fn insert(
        &mut self,
        stream: PhysicalStream,
        feed: Arc<Feed>,
        format: OpenedFormat,
        stream_id: u64,
        exclusive_failure: Option<String>,
        request: &Arc<AudioOutputRequest>,
    ) -> Opened {
        let opened = Opened {
            format: format.clone(),
            stream_id,
            reused: false,
        };
        self.outputs.push(OpenOutput {
            _stream: stream,
            feed,
            format,
            stream_id,
            exclusive_failure,
            owner: Owner::InUse(request.clone()),
        });
        opened
    }
    pub(super) fn warm_up(
        &mut self,
        stream: PhysicalStream,
        format: OpenedFormat,
        keep_alive: Duration,
    ) {
        self.outputs
            .retain(|output| !matches!(output.owner, Owner::WarmUp { .. }));
        let until = self.now() + keep_alive;
        self.outputs.push(OpenOutput {
            _stream: stream,
            feed: Arc::new(Feed::silent()),
            format,
            stream_id: 0,
            exclusive_failure: None,
            owner: Owner::WarmUp { until },
        });
    }
    pub(super) fn clean(&mut self) {
        let now = self.now();
        let mut index = 0;
        while index < self.outputs.len() {
            let output = &mut self.outputs[index];
            if output.feed.ended() {
                match &output.owner {
                    Owner::InUse(request) => revoke_event(
                        request.id(),
                        "lost",
                        output.stream_id,
                        request
                            .ended_at()
                            .map(|since| now.saturating_duration_since(since)),
                    ),
                    Owner::Standby { .. } => standby_end(output, now, "ended", None),
                    Owner::WarmUp { .. } => {}
                }
                self.outputs.remove(index);
                continue;
            }
            if let Owner::InUse(request) = &output.owner {
                // Never hold the request lock while changing the feed.
                if let Some(since) = request.ended_at() {
                    let request_id = request.id();
                    if output.feed.silence() {
                        revoke_event(
                            request_id,
                            "standby",
                            output.stream_id,
                            Some(now.saturating_duration_since(since)),
                        );
                        output.owner = Owner::Standby { request_id, since };
                    } else {
                        revoke_event(
                            request_id,
                            "lost",
                            output.stream_id,
                            Some(now.saturating_duration_since(since)),
                        );
                        self.outputs.remove(index);
                        continue;
                    }
                }
            }
            match output.owner {
                Owner::Standby { since, .. } if now >= since + self.timing.standby => {
                    standby_end(output, now, "expired", None);
                    self.outputs.remove(index);
                }
                Owner::WarmUp { until } if now >= until => {
                    self.outputs.remove(index);
                }
                _ => index += 1,
            }
        }
    }
    pub(super) fn discard_standby(&mut self, index: usize, outcome: &str, next: Option<u64>) {
        standby_end(&self.outputs[index], self.now(), outcome, next);
        self.outputs.remove(index);
    }
    pub(super) fn notify_service_stopped(&self) {
        for output in &self.outputs {
            if let Owner::InUse(request) = &output.owner {
                request.lost(OutputFailure::ServiceStopped);
            }
        }
    }
}

fn revoke_event(request_id: u64, outcome: &str, stream_id: u64, elapsed: Option<Duration>) {
    event(
        "output_revoke",
        request_id,
        &[
            ("drain_outcome", crate::perf_value!(outcome)),
            ("stream_id", crate::perf_value!(stream_id)),
            (
                "ms",
                crate::perf_value!(elapsed.map(|duration| duration.as_millis() as u64)),
            ),
        ],
    );
}
pub(super) fn standby_end(output: &OpenOutput, now: Instant, outcome: &str, next: Option<u64>) {
    if let Owner::Standby { request_id, since } = output.owner {
        event(
            "output_standby_end",
            request_id,
            &[
                ("outcome", crate::perf_value!(outcome)),
                ("stream_id", crate::perf_value!(output.stream_id)),
                (
                    "standby_ms",
                    crate::perf_value!((now.saturating_duration_since(since).as_millis() as u64)),
                ),
                ("previous_request_id", crate::perf_value!(request_id)),
                ("next_request_id", crate::perf_value!(next)),
            ],
        );
    }
}
