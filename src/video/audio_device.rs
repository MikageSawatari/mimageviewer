//! Process-owned physical output FIFO. Callers revoke their source before enqueueing release.
use crossbeam_channel::{Receiver, Sender, unbounded};
use std::collections::HashMap;
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

pub(crate) mod connection;
pub(crate) mod exclusive;
pub(crate) mod ledger;
mod plugin_loading;
mod running_rate;
mod selection;
#[cfg(all(test, windows))]
pub(crate) use plugin_loading::intercept_plugin_addition_for_test;
pub use plugin_loading::*;
pub use running_rate::published_output;
#[cfg(test)]
pub(crate) use running_rate::with_running_rate_for_test;
pub use running_rate::{
    RunningOutput, RunningRateSettings, initialize_running_rate, running_output,
    running_sample_rate,
};
pub(crate) use running_rate::{offered_exclusive_rate, resolve_with};
#[cfg(test)]
pub(crate) use selection::open_selected_fake_for_test;
pub use selection::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    SharedCpal,
    WasapiExclusive,
    AsioDirect,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleEncoding {
    Float32,
    Pcm {
        container_bits: u16,
        valid_bits: u16,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedFormat {
    pub fallback_notice: Option<String>,
    pub mix_sample_rate: Option<u32>,
    pub channels: u16,
    pub encoding: SampleEncoding,
    pub sample_rate: u32,
    pub backend: BackendKind,
    pub endpoint_id: String,
    pub label: String,
    pub generation: u64,
    pub device_buffer_duration: Duration,
}
impl OpenedFormat {
    pub(super) fn shared(sample_rate: u32, endpoint_id: String, label: String) -> Self {
        Self {
            fallback_notice: None,
            mix_sample_rate: None,
            channels: 2,
            encoding: SampleEncoding::Float32,
            sample_rate,
            backend: BackendKind::SharedCpal,
            endpoint_id,
            label,
            generation: 1,
            device_buffer_duration: Duration::ZERO,
        }
    }
}

pub(super) trait PhysicalOutput: Send {
    fn wait_for_silence(&self) -> &'static str {
        "skipped"
    }
}
impl PhysicalOutput for cpal::Stream {}
pub(super) type PhysicalStream = Box<dyn PhysicalOutput>;
pub(super) trait OutputBackend: Send {
    fn open(self: Box<Self>) -> Result<(PhysicalStream, OpenedFormat), String>;
}
pub(super) struct SharedCpal<F>(pub F);
impl<F> OutputBackend for SharedCpal<F>
where
    F: FnOnce() -> Result<(PhysicalStream, OpenedFormat), String> + Send,
{
    fn open(self: Box<Self>) -> Result<(PhysicalStream, OpenedFormat), String> {
        (self.0)()
    }
}
pub(super) type OpenJob = Box<dyn OutputBackend>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputFailure {
    Unavailable(String),
    NoTrack,
    Open(String),
    Timeout,
    ServiceStopped,
    SetupFailed,
    DecodeEnded,
    DeviceLost(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputState {
    NotRequested,
    Pending,
    Ready {
        sample_rate: u32,
        format: OpenedFormat,
    },
    NoAudio(OutputFailure),
    Lost(OutputFailure),
    Closed,
}

struct Inner {
    state: OutputState,
    job: Option<OpenJob>,
    ended: Option<Sender<()>>,
}

pub struct AudioOutputRequest {
    pub(super) selection: OutputSelection,
    service: Arc<AudioDeviceService>,
    pub(super) audio_inactive: Arc<Mutex<Option<super::EngineEvent>>>,
    pub(super) endpoint: OnceLock<String>,
    notify: bool,
    created: Instant,
    notice: Mutex<Option<String>>,
    pub(super) has_video: OnceLock<bool>,
    id: u64,
    inner: Mutex<Inner>,
    changed: Condvar,
    lane_end: Receiver<()>,
    revoke: Mutex<Option<Box<dyn Fn() + Send>>>,
    wake: super::EngineEventSender,
}

impl AudioOutputRequest {
    #[cfg(test)]
    pub(super) fn selected_joinable_for_test(
        wake: super::EngineEventSender,
        selection: OutputSelection,
    ) -> (Arc<Self>, std::thread::JoinHandle<()>) {
        let service = AudioDeviceService::spawn();
        let worker = service.worker_for_test.lock().unwrap().take().unwrap();
        (
            Self::with_selection(wake, false, service, selection),
            worker,
        )
    }
    #[cfg(test)]
    pub(super) fn isolated_for_test(wake: super::EngineEventSender) -> Arc<Self> {
        Self::with_service(wake, false, AudioDeviceService::spawn())
    }
    #[cfg(test)]
    pub(super) fn replace_backend_for_test(&self, job: OpenJob) {
        let mut inner = self.inner.lock().unwrap();
        assert!(matches!(inner.state, OutputState::NotRequested));
        inner.job = Some(job);
    }
    #[cfg(test)]
    pub(super) fn new(wake: super::EngineEventSender, notify: bool) -> Arc<Self> {
        Self::with_service(wake, notify, Arc::clone(service()))
    }
    pub(super) fn new_selected(
        wake: super::EngineEventSender,
        notify: bool,
        selection: OutputSelection,
    ) -> Arc<Self> {
        Self::with_selection(wake, notify, Arc::clone(service()), selection)
    }
    #[cfg(test)]
    fn with_service(
        wake: super::EngineEventSender,
        notify: bool,
        service: Arc<AudioDeviceService>,
    ) -> Arc<Self> {
        Self::with_selection(wake, notify, service, OutputSelection::default())
    }
    fn with_selection(
        wake: super::EngineEventSender,
        notify: bool,
        service: Arc<AudioDeviceService>,
        selection: OutputSelection,
    ) -> Arc<Self> {
        let (tx, rx) = unbounded();
        let request = Arc::new(Self {
            selection,
            service,
            audio_inactive: Arc::new(Mutex::new(None)),
            endpoint: OnceLock::new(),
            notify,
            created: Instant::now(),
            notice: Mutex::new(None),
            has_video: OnceLock::new(),
            id: super::audio_diagnostics::AudioDiagnostics::allocate_stream_id(),
            inner: Mutex::new(Inner {
                state: OutputState::NotRequested,
                job: None,
                ended: Some(tx),
            }),
            changed: Condvar::new(),
            lane_end: rx,
            revoke: Mutex::new(None),
            wake,
        });
        event("device_request", request.id, &[("phase", "created".into())]);
        request
    }

    pub(super) fn id(&self) -> u64 {
        self.id
    }
    pub(super) fn take_notice(&self) -> Option<String> {
        let notice = self.notice.lock().unwrap().take()?;
        let endpoint = self
            .endpoint
            .get()
            .cloned()
            .or_else(|| self.selection.device_id.clone());
        self.service
            .notices
            .lock()
            .unwrap()
            .insert((endpoint, notice.clone()))
            .then_some(notice)
    }

    #[cfg(test)]
    pub(super) fn set_ready_format_for_test(&self, format: OpenedFormat) {
        self.inner.lock().unwrap().state = OutputState::Ready {
            sample_rate: format.sample_rate,
            format,
        };
    }

    pub fn state(&self) -> OutputState {
        self.inner.lock().unwrap().state.clone()
    }
    /// Copy only the live device latency; do not clone endpoint labels on every tick.
    pub(super) fn ready_device_buffer_duration(&self) -> Duration {
        match &self.inner.lock().unwrap().state {
            OutputState::Ready { format, .. } => format.device_buffer_duration,
            _ => Duration::ZERO,
        }
    }
    pub(super) fn event_sender(&self) -> &super::EngineEventSender {
        &self.wake
    }
    pub fn ready(&self) -> bool {
        matches!(self.state(), OutputState::Ready { .. })
    }
    pub(super) fn if_ready(&self, update: impl FnOnce()) {
        // Lock order: request.inner precedes AudioBuffer/coordinator/selection.
        // Buffer-held clock updates must not call this or state()/ready().
        let inner = self.inner.lock().unwrap();
        if matches!(inner.state, OutputState::Ready { .. }) {
            update();
        }
    }
    pub fn ended(&self) -> bool {
        matches!(
            self.state(),
            OutputState::NoAudio(_) | OutputState::Lost(_) | OutputState::Closed
        )
    }
    pub(super) fn lane_end(&self) -> Receiver<()> {
        self.lane_end.clone()
    }

    pub(super) fn arm(self: &Arc<Self>, job: OpenJob, revoke: Box<dyn Fn() + Send>) {
        *self.revoke.lock().unwrap() = Some(revoke);
        let mut inner = self.inner.lock().unwrap();
        if matches!(inner.state, OutputState::Pending) {
            drop(inner);
            self.enqueue(job);
        } else if matches!(inner.state, OutputState::NotRequested) {
            inner.job = Some(job);
        } else {
            if let Some(revoke) = self.revoke.lock().unwrap().as_ref() {
                revoke();
            }
        }
    }

    fn enqueue(self: &Arc<Self>, job: OpenJob) {
        event("device_request", self.id, &[]);
        if self
            .service
            .tx
            .send(Command::Open(Arc::clone(self), job, Instant::now()))
            .is_err()
        {
            self.finish(OutputState::NoAudio(OutputFailure::ServiceStopped));
        }
    }

    pub(super) fn begin(self: &Arc<Self>, has_track: bool) -> OutputState {
        let mut inner = self.inner.lock().unwrap();
        if matches!(inner.state, OutputState::NotRequested) {
            if !has_track {
                drop(inner);
                self.finish(OutputState::NoAudio(OutputFailure::NoTrack));
                return self.state();
            }
            inner.state = OutputState::Pending;
            let job = inner.job.take();
            self.changed.notify_all();
            drop(inner);
            if let Some(job) = job {
                self.enqueue(job);
            }
        } else {
            drop(inner);
        }
        self.wait()
    }

    fn wait(&self) -> OutputState {
        self.wait_for(Duration::from_secs(5))
    }

    // Input probing has no device deadline. The demux completion path must end an
    // unrequested source too; player close also wakes this lifecycle wait.
    pub(super) fn wait_for_begin(&self) -> OutputState {
        let mut inner = self.inner.lock().unwrap();
        while matches!(inner.state, OutputState::NotRequested) {
            inner = self.changed.wait(inner).unwrap();
        }
        drop(inner);
        self.wait()
    }

    fn wait_for(&self, timeout: Duration) -> OutputState {
        let mut inner = self.inner.lock().unwrap();
        let deadline = Instant::now() + timeout;
        while matches!(
            inner.state,
            OutputState::NotRequested | OutputState::Pending
        ) {
            let now = Instant::now();
            if now >= deadline {
                drop(inner);
                self.finish(OutputState::NoAudio(OutputFailure::Timeout));
                return self.state();
            }
            inner = self.changed.wait_timeout(inner, deadline - now).unwrap().0;
        }
        inner.state.clone()
    }

    pub(super) fn fail_initial(&self, reason: OutputFailure) {
        self.finish(OutputState::NoAudio(reason));
    }
    pub(super) fn lost(&self, reason: OutputFailure) {
        self.finish(OutputState::Lost(reason));
    }
    pub(super) fn close(&self) {
        self.finish(OutputState::Closed);
    }

    fn finish(&self, mut next: OutputState) -> bool {
        let mut inner = self.inner.lock().unwrap();
        if matches!(inner.state, OutputState::Pending) {
            if let OutputState::Lost(reason) = next {
                next = OutputState::NoAudio(reason);
            }
        }
        let allowed = match (&inner.state, &next) {
            (OutputState::Closed, _) => false,
            (_, OutputState::Closed) => true,
            (OutputState::NotRequested | OutputState::Pending, OutputState::NoAudio(_)) => true,
            (OutputState::Pending, OutputState::Ready { .. }) => true,
            (OutputState::Ready { .. }, OutputState::Lost(_)) => true,
            _ => false,
        };
        if !allowed {
            return false;
        }
        let notice = match &next {
            OutputState::Ready { format, .. } => format.fallback_notice.clone(),
            OutputState::NoAudio(OutputFailure::Unavailable(reason)) => Some(reason.clone()),
            OutputState::NoAudio(
                OutputFailure::Open(reason) | OutputFailure::DeviceLost(reason),
            ) => Some(format!("音声を出力できません ({reason})")),
            OutputState::NoAudio(OutputFailure::Timeout | OutputFailure::ServiceStopped) => {
                Some("音声を出力できません".to_owned())
            }
            OutputState::Lost(OutputFailure::DeviceLost(reason)) => Some(format!(
                "音声の出力機器が使えなくなりました ({reason})。次に開くメディアから開き直します"
            )),
            OutputState::Lost(OutputFailure::ServiceStopped) => {
                Some("音声を出力できません。mIV を再起動してください".to_owned())
            }
            _ => None,
        };
        let initial_failure = match &next {
            OutputState::NoAudio(reason) => Some(format!("{reason:?}")),
            _ => None,
        };
        let lost_reason = match &next {
            OutputState::Lost(reason) => Some(format!("{reason:?}")),
            _ => None,
        };
        let revoke_started = Instant::now();
        let ended = !matches!(next, OutputState::Ready { .. });
        // Decide from the terminal transition, before replacing the state. The
        // device owner must never acquire request.inner while draining a source.
        let wait_for_silence = !matches!(
            &next,
            OutputState::Lost(OutputFailure::DeviceLost(_) | OutputFailure::ServiceStopped)
        );
        inner.state = next;
        if ended {
            if let Some(revoke) = self.revoke.lock().unwrap().as_ref() {
                revoke();
            }
            inner.ended.take();
            inner.job.take();
            // Serialize terminal transitions with their FIFO releases, so a
            // concurrent close cannot overtake a DeviceLost release with a wait.
            let _ =
                self.service
                    .tx
                    .send(Command::Release(self.id, revoke_started, wait_for_silence));
        }
        self.changed.notify_all();
        drop(inner);
        if let Some(notice) = notice {
            crate::logger::log(&notice);
            if self.notify {
                *self.notice.lock().unwrap() = Some(notice);
            }
        }

        if let Some(reason) = initial_failure {
            event(
                "output_ready",
                self.id,
                &[
                    ("outcome", "no_audio".into()),
                    ("reason", reason.into()),
                    ("ms", (self.created.elapsed().as_millis() as u64).into()),
                ],
            );
        }
        if let Some(reason) = lost_reason {
            event("device_lost", self.id, &[("reason", reason.into())]);
        }
        self.wake.wake_ui();
        true
    }
}

enum Command {
    Enumerate(
        Sender<Result<Vec<OutputDeviceInfo>, String>>,
        Box<dyn FnOnce() -> Result<Vec<OutputDeviceInfo>, String> + Send>,
    ),
    ResolveRunningRate(Box<dyn FnOnce() -> running_rate::RunningOutput + Send>),
    Open(Arc<AudioOutputRequest>, OpenJob, Instant),
    Release(u64, Instant, bool),
    WarmUp(OpenJob, Duration),
}
pub struct AudioDeviceService {
    #[cfg(test)]
    worker_for_test: Mutex<Option<std::thread::JoinHandle<()>>>,
    // Production shares one service; isolated tests own their own notice history.
    notices: Mutex<std::collections::HashSet<(Option<String>, String)>>,
    tx: Sender<Command>,
    rate: Arc<running_rate::RatePublication>,
    resolution_sent: OnceLock<()>,
}

fn service() -> &'static Arc<AudioDeviceService> {
    static SERVICE: OnceLock<Arc<AudioDeviceService>> = OnceLock::new();
    SERVICE.get_or_init(AudioDeviceService::spawn)
}
impl AudioDeviceService {
    fn enumerate(
        &self,
        job: Box<dyn FnOnce() -> Result<Vec<OutputDeviceInfo>, String> + Send>,
    ) -> Receiver<Result<Vec<OutputDeviceInfo>, String>> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        if self.tx.send(Command::Enumerate(tx.clone(), job)).is_err() {
            let _ = tx.send(Err("音声の出力機器を取得できません".into()));
        }
        rx
    }
    fn resolve_rate(&self, resolve: Box<dyn FnOnce() -> running_rate::RunningOutput + Send>) {
        self.resolution_sent.get_or_init(|| {
            if self.tx.send(Command::ResolveRunningRate(resolve)).is_err() {
                self.rate.publish(Default::default());
                crate::logger::log("audio rate service unavailable; using 48000 Hz");
            }
        });
    }
    fn spawn() -> Arc<Self> {
        let (tx, rx) = unbounded();
        let rate = Arc::new(running_rate::RatePublication::default());
        let worker_rate = Arc::clone(&rate);
        let spawned = std::thread::Builder::new()
            .name("audio-device".into())
            .spawn(move || {
                running_rate::enter_device_thread(Arc::clone(&worker_rate));
                let mut streams: HashMap<u64, (PhysicalStream, Weak<AudioOutputRequest>)> =
                    HashMap::new();
                let mut warmup: Option<(PhysicalStream, Instant)> = None;
                // On unwind, publish loss before dropping the physical streams.
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<(), ()> {
                        loop {
                            if warmup
                                .as_ref()
                                .is_some_and(|(_, until)| Instant::now() >= *until)
                            {
                                warmup = None;
                            }
                            let timeout = warmup
                                .as_ref()
                                .map(|(_, until)| until.saturating_duration_since(Instant::now()))
                                .unwrap_or(Duration::from_secs(3600));
                            let command = match rx.recv_timeout(timeout) {
                                Ok(command) => command,
                                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                                Err(_) => break,
                            };
                            match command {
                                Command::Enumerate(reply, enumerate) => {
                                    let started = Instant::now();
                                    let _ = reply.send(enumerate());
                                    event(
                                        "enumerate",
                                        0,
                                        &[("ms", (started.elapsed().as_millis() as u64).into())],
                                    );
                                }
                                Command::ResolveRunningRate(resolve) => {
                                    if worker_rate.value.get().is_some() {
                                        continue;
                                    }
                                    let started = Instant::now();
                                    let output = std::panic::catch_unwind(
                                        std::panic::AssertUnwindSafe(resolve),
                                    )
                                    .unwrap_or_default();
                                    event(
                                        "resolve_running_rate",
                                        0,
                                        &[
                                            ("sample_rate", output.sample_rate.into()),
                                            ("ms", (started.elapsed().as_millis() as u64).into()),
                                        ],
                                    );
                                    worker_rate.publish(output);
                                }
                                Command::WarmUp(job, keep_alive) => match job.open() {
                                    Ok((stream, _)) => {
                                        warmup = Some((stream, Instant::now() + keep_alive))
                                    }
                                    Err(reason) => {
                                        crate::logger::log(format!("audio warm-up: {reason}"))
                                    }
                                },
                                Command::Release(id, revoked_at, wait_for_silence) => {
                                    // Take first: a later Lost -> Closed release must
                                    // neither drain nor record the same stream twice.
                                    if let Some((stream, _)) = streams.remove(&id) {
                                        let drain_started = Instant::now();
                                        let drain_outcome = if wait_for_silence {
                                            stream.wait_for_silence()
                                        } else {
                                            "skipped"
                                        };
                                        let drain_ms = drain_started.elapsed().as_millis() as u64;
                                        if drain_outcome == "timeout" {
                                            crate::logger::log(format!(
                                                "audio output silence drain timed out (request {id})"
                                            ));
                                        }
                                        let drop_started = Instant::now();
                                        drop(stream);
                                        let drop_ms = drop_started.elapsed().as_millis() as u64;
                                        event(
                                            "output_revoke",
                                            id,
                                            &[
                                                ("ms", (revoked_at.elapsed().as_millis() as u64).into()),
                                                ("drain_ms", drain_ms.into()),
                                                ("drain_outcome", drain_outcome.into()),
                                                ("drop_ms", drop_ms.into()),
                                            ],
                                        );
                                    }
                                }
                                Command::Open(request, job, queued_at) => {
                                    if !matches!(request.state(), OutputState::Pending) {
                                        continue;
                                    }
                                    let started = Instant::now();
                                    event(
                                        "device_request",
                                        request.id,
                                        &[(
                                            "queue_ms",
                                            (queued_at.elapsed().as_millis() as u64).into(),
                                        )],
                                    );
                                    let opened = match std::panic::catch_unwind(
                                        std::panic::AssertUnwindSafe(|| job.open()),
                                    ) {
                                        Ok(opened) => opened,
                                        Err(_) => {
                                            request.fail_initial(OutputFailure::ServiceStopped);
                                            return Err(());
                                        }
                                    };
                                    match opened {
                                        Ok((stream, format)) => {
                                            event(
                                                "device_format",
                                                request.id,
                                                &[
                                                    (
                                                        "backend",
                                                        format!("{:?}", format.backend).into(),
                                                    ),
                                                    ("sample_rate", format.sample_rate.into()),
                                                    (
                                                        "encoding",
                                                        format!("{:?}", format.encoding).into(),
                                                    ),
                                                    ("endpoint", format.endpoint_id.clone().into()),
                                                    (
                                                        "fallback",
                                                        format
                                                            .fallback_notice
                                                            .clone()
                                                            .unwrap_or_default()
                                                            .into(),
                                                    ),
                                                ],
                                            );
                                            if request.finish(OutputState::Ready {
                                                sample_rate: format.sample_rate,
                                                format,
                                            }) {
                                                streams.insert(
                                                    request.id,
                                                    (stream, Arc::downgrade(&request)),
                                                );
                                                event(
                                                    "output_ready",
                                                    request.id,
                                                    &[(
                                                        "ms",
                                                        (request.created.elapsed().as_millis()
                                                            as u64)
                                                            .into(),
                                                    )],
                                                );
                                            }
                                        }
                                        Err(reason) => {
                                            request.finish(OutputState::NoAudio(
                                                OutputFailure::Open(reason),
                                            ));
                                        }
                                    }
                                    event(
                                        "device_open",
                                        request.id,
                                        &[("ms", (started.elapsed().as_millis() as u64).into())],
                                    );
                                }
                            }
                        }
                        Ok(())
                    }));
                worker_rate.publish(Default::default());
                if !matches!(result, Ok(Ok(()))) {
                    for command in rx.try_iter() {
                        if let Command::Open(request, _, _) = command {
                            request.fail_initial(OutputFailure::ServiceStopped);
                        }
                    }
                    for (_, request) in streams.values() {
                        if let Some(request) = request.upgrade() {
                            request.lost(OutputFailure::ServiceStopped);
                        }
                    }
                }
            });
        if spawned.is_err() {
            rate.publish(Default::default());
            crate::logger::log("audio-device thread unavailable; using 48000 Hz");
        }
        Arc::new(Self {
            #[cfg(test)]
            worker_for_test: Mutex::new(spawned.ok()),
            notices: Mutex::new(Default::default()),
            tx,
            rate,
            resolution_sent: OnceLock::new(),
        })
    }
}

#[cfg(test)]
type CapturedEvent = (String, u64);
#[cfg(test)]
std::thread_local! {
    static CAPTURED_EVENTS: std::cell::RefCell<Option<Vec<CapturedEvent>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(test)]
fn capture_events_for_test<T>(run: impl FnOnce() -> T) -> (T, Vec<CapturedEvent>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            CAPTURED_EVENTS.with(|events| *events.borrow_mut() = None);
        }
    }
    CAPTURED_EVENTS.with(|events| {
        assert!(events.borrow_mut().replace(Vec::new()).is_none());
    });
    let _reset = Reset;
    let result = run();
    let events = CAPTURED_EVENTS.with(|events| events.borrow_mut().take().unwrap());
    (result, events)
}

fn event(name: &str, id: u64, fields: &[(&str, serde_json::Value)]) {
    #[cfg(test)]
    if CAPTURED_EVENTS.with(|events| {
        if let Some(events) = events.borrow_mut().as_mut() {
            events.push((name.to_owned(), id));
            true
        } else {
            false
        }
    }) {
        return;
    }
    if crate::perf::is_enabled() {
        let mut fields = fields.to_vec();
        fields.push(("request_id", id.into()));
        crate::perf::event("audio_out", name, None, 0, &fields);
    }
}

pub(super) fn warm_up(job: OpenJob) {
    let _ = service()
        .tx
        .send(Command::WarmUp(job, Duration::from_millis(150)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> Arc<AudioOutputRequest> {
        let (tx, _) = unbounded();
        AudioOutputRequest::new(
            crate::video::EngineEventSender::new(
                tx,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            true,
        )
    }

    fn format() -> OpenedFormat {
        OpenedFormat::shared(44_100, "endpoint".into(), "device".into())
    }
    fn pending(request: &AudioOutputRequest) {
        request.inner.lock().unwrap().state = OutputState::Pending;
    }

    #[test]
    fn ready_device_buffer_duration_returns_only_the_live_format_duration() {
        let request = request();
        assert_eq!(request.ready_device_buffer_duration(), Duration::ZERO);
        pending(&request);
        assert_eq!(request.ready_device_buffer_duration(), Duration::ZERO);
        let mut exclusive = format();
        exclusive.backend = BackendKind::WasapiExclusive;
        exclusive.device_buffer_duration = Duration::from_millis(40);
        request.set_ready_format_for_test(exclusive);
        assert_eq!(
            request.ready_device_buffer_duration(),
            Duration::from_millis(40)
        );
        request.set_ready_format_for_test(format());
        assert_eq!(request.ready_device_buffer_duration(), Duration::ZERO);
        request.lost(OutputFailure::DeviceLost("removed".into()));
        assert_eq!(request.ready_device_buffer_duration(), Duration::ZERO);
        request.close();
        assert_eq!(request.ready_device_buffer_duration(), Duration::ZERO);
    }

    #[test]
    fn no_track_never_opens_backend() {
        let request = request();
        request.arm(
            Box::new(SharedCpal(
                || -> Result<(PhysicalStream, OpenedFormat), String> { panic!("must not open") },
            )),
            Box::new(|| {}),
        );
        assert_eq!(
            request.begin(false),
            OutputState::NoAudio(OutputFailure::NoTrack)
        );
        assert!(request.lane_end().recv().is_err());
    }

    #[test]
    fn first_result_is_final_and_closed_cannot_be_reopened() {
        let request = request();
        pending(&request);
        assert!(request.finish(OutputState::NoAudio(OutputFailure::Timeout)));
        assert!(!request.finish(OutputState::Ready {
            sample_rate: 44_100,
            format: format()
        }));
        request.close();
        assert!(!request.finish(OutputState::NoAudio(OutputFailure::ServiceStopped)));
        assert_eq!(request.state(), OutputState::Closed);
    }

    #[test]
    fn timeout_revokes_source_and_broadcasts_to_every_waiter() {
        let request = request();
        let revoked = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mark = Arc::clone(&revoked);
        *request.revoke.lock().unwrap() = Some(Box::new(move || {
            mark.store(true, Ordering::Release);
        }));
        let first = request.lane_end();
        let second = request.lane_end();
        pending(&request);
        assert_eq!(
            request.wait_for(Duration::ZERO),
            OutputState::NoAudio(OutputFailure::Timeout)
        );
        assert!(revoked.load(Ordering::Acquire));
        assert!(first.recv().is_err());
        assert!(second.recv().is_err());
    }

    #[test]
    fn unrequested_result_wait_times_out_without_begin() {
        let request = request();
        assert_eq!(
            request.wait_for(Duration::ZERO),
            OutputState::NoAudio(OutputFailure::Timeout)
        );
        assert!(request.lane_end().recv().is_err());
        assert_eq!(
            request.begin(true),
            OutputState::NoAudio(OutputFailure::Timeout)
        );
    }

    #[test]
    fn pump_wait_before_begin_observes_initial_failure_and_close() {
        for close in [false, true] {
            let request = request();
            let (entered, started) = crossbeam_channel::bounded(0);
            let (finished, result) = crossbeam_channel::bounded(1);
            let waiter = {
                let request = Arc::clone(&request);
                std::thread::spawn(move || {
                    entered.send(()).unwrap();
                    finished.send(request.wait_for_begin()).unwrap();
                })
            };
            started.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(request.state(), OutputState::NotRequested);
            if close {
                request.close();
            } else {
                request.fail_initial(OutputFailure::DecodeEnded);
            }
            assert_eq!(
                result.recv_timeout(Duration::from_secs(3)).unwrap(),
                if close {
                    OutputState::Closed
                } else {
                    OutputState::NoAudio(OutputFailure::DecodeEnded)
                }
            );
            waiter.join().unwrap();
        }
    }

    #[test]
    fn pump_wait_before_begin_observes_ready() {
        let request = request();
        let (events, _) = unbounded();
        request.arm(
            Box::new(SharedCpal(move || {
                Ok((Box::new(FakeStream(events)) as PhysicalStream, format()))
            })),
            Box::new(|| {}),
        );
        let (entered, started) = crossbeam_channel::bounded(0);
        let (finished, result) = crossbeam_channel::bounded(1);
        let waiter = {
            let request = Arc::clone(&request);
            std::thread::spawn(move || {
                entered.send(()).unwrap();
                finished.send(request.wait_for_begin()).unwrap();
            })
        };
        started.recv_timeout(Duration::from_secs(3)).unwrap();
        let ready = request.begin(true);
        assert!(matches!(ready, OutputState::Ready { .. }));
        assert_eq!(result.recv_timeout(Duration::from_secs(3)).unwrap(), ready);
        waiter.join().unwrap();
        request.close();
    }

    #[test]
    fn ready_loss_is_terminal_and_does_not_revoke_sibling() {
        let first = request();
        let sibling = request();
        for request in [&first, &sibling] {
            pending(request);
            request.finish(OutputState::Ready {
                sample_rate: 44_100,
                format: format(),
            });
        }
        first.lost(OutputFailure::DeviceLost("removed".into()));
        assert!(first.ended());
        assert!(sibling.ready());
        assert!(!first.finish(OutputState::Ready {
            sample_rate: 44_100,
            format: format()
        }));
        first.close();
        sibling.close();
    }

    #[test]
    fn start_error_before_ready_becomes_no_audio() {
        let request = request();
        pending(&request);
        request.lost(OutputFailure::DeviceLost("start failed".into()));
        assert!(matches!(
            request.state(),
            OutputState::NoAudio(OutputFailure::DeviceLost(_))
        ));
    }

    struct FakeStream(Sender<&'static str>);
    impl PhysicalOutput for FakeStream {}
    impl Drop for FakeStream {
        fn drop(&mut self) {
            let _ = self.0.send("drop");
        }
    }
    struct FakeBackend {
        events: Sender<&'static str>,
        entered: Sender<()>,
        unblock: Receiver<()>,
    }
    impl OutputBackend for FakeBackend {
        fn open(self: Box<Self>) -> Result<(PhysicalStream, OpenedFormat), String> {
            self.events.send("open").unwrap();
            self.entered.send(()).unwrap();
            self.unblock.recv().unwrap();
            Ok((Box::new(FakeStream(self.events.clone())), format()))
        }
    }

    #[test]
    fn closed_while_opening_drops_late_stream_before_next_open() {
        let first = request();
        let second = request();
        let (events, recorded) = unbounded();
        let (entered, did_enter) = unbounded();
        let (unblock, blocked) = unbounded();
        first.arm(
            Box::new(FakeBackend {
                events: events.clone(),
                entered,
                unblock: blocked,
            }),
            Box::new(|| {}),
        );
        let waiter = {
            let first = Arc::clone(&first);
            std::thread::spawn(move || first.begin(true))
        };
        did_enter.recv_timeout(Duration::from_secs(2)).unwrap();
        first.close();
        let skipped = request();
        pending(&skipped);
        skipped.enqueue(Box::new(SharedCpal(
            || -> Result<(PhysicalStream, OpenedFormat), String> { panic!("superseded B opened") },
        )));
        skipped.close();
        let next_events = events.clone();
        second.arm(
            Box::new(SharedCpal(move || {
                next_events.send("next open").unwrap();
                Ok((
                    Box::new(FakeStream(next_events)) as PhysicalStream,
                    format(),
                ))
            })),
            Box::new(|| {}),
        );
        let next = {
            let second = Arc::clone(&second);
            std::thread::spawn(move || second.begin(true))
        };
        unblock.send(()).unwrap();
        assert_eq!(waiter.join().unwrap(), OutputState::Closed);
        assert_eq!(skipped.state(), OutputState::Closed);
        assert!(matches!(next.join().unwrap(), OutputState::Ready { .. }));
        assert_eq!(recorded.recv().unwrap(), "open");
        assert_eq!(recorded.recv().unwrap(), "drop");
        assert_eq!(recorded.recv().unwrap(), "next open");
        second.close();
    }

    #[test]
    fn release_is_processed_before_following_open() {
        let first = request();
        let second = request();
        let (events, received) = unbounded();
        let first_events = events.clone();
        first.arm(
            Box::new(SharedCpal(move || {
                Ok((
                    Box::new(FakeStream(first_events)) as PhysicalStream,
                    format(),
                ))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(first.begin(true), OutputState::Ready { .. }));
        first.close();
        second.arm(
            Box::new(SharedCpal(move || {
                events.send("open second").unwrap();
                Ok((Box::new(FakeStream(events)) as PhysicalStream, format()))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(second.begin(true), OutputState::Ready { .. }));
        assert_eq!(received.recv().unwrap(), "drop");
        assert_eq!(received.recv().unwrap(), "open second");
        second.close();
    }

    // A fake render lane keeps progressing independently of the device FIFO.
    // Only Release calls this wait; Drop itself never waits.
    struct DrainingStream {
        events: Sender<&'static str>,
        silence: Receiver<()>,
        wait_event: &'static str,
        drop_event: &'static str,
    }
    impl PhysicalOutput for DrainingStream {
        fn wait_for_silence(&self) -> &'static str {
            self.events.send(self.wait_event).unwrap();
            self.silence.recv_timeout(Duration::from_secs(3)).unwrap();
            "drained"
        }
    }
    impl Drop for DrainingStream {
        fn drop(&mut self) {
            let _ = self.events.send(self.drop_event);
        }
    }
    fn on_service(service: &Arc<AudioDeviceService>) -> Arc<AudioOutputRequest> {
        let (tx, _) = unbounded();
        AudioOutputRequest::with_service(
            crate::video::EngineEventSender::new(
                tx,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            false,
            Arc::clone(service),
        )
    }
    fn arm_draining(
        request: &Arc<AudioOutputRequest>,
        events: Sender<&'static str>,
        silence: Receiver<()>,
        wait_event: &'static str,
        drop_event: &'static str,
    ) {
        request.arm(
            Box::new(SharedCpal(move || {
                Ok((
                    Box::new(DrainingStream {
                        events,
                        silence,
                        wait_event,
                        drop_event,
                    }) as PhysicalStream,
                    format(),
                ))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(request.begin(true), OutputState::Ready { .. }));
    }
    fn next_event(events: &Receiver<&'static str>) -> &'static str {
        events.recv_timeout(Duration::from_secs(2)).unwrap()
    }
    fn flush_service(service: &AudioDeviceService) {
        service
            .enumerate(Box::new(|| Ok(Vec::new())))
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
    }

    #[test]
    fn release_drains_before_drop_and_before_next_fifo_open() {
        let service = AudioDeviceService::spawn();
        let worker = service.worker_for_test.lock().unwrap().take().unwrap();
        let first = on_service(&service);
        let second = on_service(&service);
        let (events, recorded) = unbounded();
        let (silence, ready) = unbounded();
        arm_draining(&first, events.clone(), ready, "wait first", "drop first");
        first.close();
        assert_eq!(next_event(&recorded), "wait first");
        // Enqueue directly so this thread can keep controlling the render lane.
        pending(&second);
        second.enqueue(Box::new(SharedCpal(move || {
            events.send("open second").unwrap();
            Ok((Box::new(FakeStream(events)) as PhysicalStream, format()))
        })));
        assert!(recorded.try_recv().is_err());
        silence.send(()).unwrap();
        assert_eq!(next_event(&recorded), "drop first");
        assert_eq!(next_event(&recorded), "open second");
        assert!(matches!(second.wait(), OutputState::Ready { .. }));
        second.close();
        flush_service(&service);
        drop(first);
        drop(second);
        drop(service);
        worker.join().unwrap();
    }

    #[test]
    fn decode_ended_before_close_still_drains_exactly_once() {
        let service = AudioDeviceService::spawn();
        let worker = service.worker_for_test.lock().unwrap().take().unwrap();
        let request = on_service(&service);
        let (events, recorded) = unbounded();
        let (silence, ready) = unbounded();
        arm_draining(&request, events, ready, "wait", "drop");
        request.lost(OutputFailure::DecodeEnded);
        assert_eq!(next_event(&recorded), "wait");
        request.close();
        silence.send(()).unwrap();
        assert_eq!(next_event(&recorded), "drop");
        flush_service(&service);
        assert!(recorded.try_recv().is_err());
        drop(request);
        drop(service);
        worker.join().unwrap();
    }

    #[test]
    fn physical_loss_and_service_stop_skip_drain_even_with_later_close() {
        for failure in [
            OutputFailure::DeviceLost("removed".into()),
            OutputFailure::ServiceStopped,
        ] {
            let service = AudioDeviceService::spawn();
            let worker = service.worker_for_test.lock().unwrap().take().unwrap();
            let request = on_service(&service);
            let (events, recorded) = unbounded();
            let (_silence, ready) = unbounded();
            arm_draining(&request, events, ready, "unexpected wait", "drop");
            request.lost(failure);
            request.close();
            assert_eq!(next_event(&recorded), "drop");
            flush_service(&service);
            assert!(recorded.try_recv().is_err());
            drop(request);
            drop(service);
            worker.join().unwrap();
        }
    }

    #[test]
    fn queued_releases_reuse_silence_progress_and_leave_live_sibling_alone() {
        let service = AudioDeviceService::spawn();
        let worker = service.worker_for_test.lock().unwrap().take().unwrap();
        let first = on_service(&service);
        let second = on_service(&service);
        let sibling = on_service(&service);
        let (events, recorded) = unbounded();
        let (first_silence, first_ready) = unbounded();
        let (second_silence, second_ready) = unbounded();
        let (sibling_silence, sibling_ready) = unbounded();
        arm_draining(
            &first,
            events.clone(),
            first_ready,
            "wait first",
            "drop first",
        );
        arm_draining(
            &second,
            events.clone(),
            second_ready,
            "wait second",
            "drop second",
        );
        arm_draining(
            &sibling,
            events,
            sibling_ready,
            "wait sibling",
            "drop sibling",
        );
        first.close();
        assert_eq!(next_event(&recorded), "wait first");
        second.close();
        // The second render lane reaches silence while the FIFO waits on first.
        // Its subsequent Release needs no further render progress or new budget.
        second_silence.send(()).unwrap();
        first_silence.send(()).unwrap();
        assert_eq!(next_event(&recorded), "drop first");
        assert_eq!(next_event(&recorded), "wait second");
        assert_eq!(next_event(&recorded), "drop second");
        flush_service(&service);
        assert!(sibling.ready());
        assert!(recorded.try_recv().is_err());
        sibling_silence.send(()).unwrap();
        sibling.close();
        assert_eq!(next_event(&recorded), "wait sibling");
        assert_eq!(next_event(&recorded), "drop sibling");
        flush_service(&service);
        drop(first);
        drop(second);
        drop(sibling);
        drop(service);
        worker.join().unwrap();
    }

    #[test]
    fn warmup_duration_does_not_block_following_open() {
        let isolated = AudioDeviceService::spawn();
        let (tx, _) = unbounded();
        let following = AudioOutputRequest::with_service(
            crate::video::EngineEventSender::new(
                tx,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            false,
            Arc::clone(&isolated),
        );
        pending(&following);
        let (events, received) = unbounded();
        let next = Arc::clone(&following);
        isolated
            .tx
            .send(Command::WarmUp(
                Box::new(SharedCpal(move || {
                    let first_events = events.clone();
                    next.enqueue(Box::new(SharedCpal(move || {
                        first_events.send("following open").unwrap();
                        Ok((
                            Box::new(FakeStream(first_events)) as PhysicalStream,
                            format(),
                        ))
                    })));
                    Ok((Box::new(FakeStream(events)) as PhysicalStream, format()))
                })),
                Duration::from_secs(60),
            ))
            .unwrap();
        assert!(matches!(following.wait(), OutputState::Ready { .. }));
        assert_eq!(received.recv().unwrap(), "following open");
        following.close();
    }

    #[test]
    fn queued_closed_request_does_not_execute_its_backend() {
        let request = request();
        pending(&request);
        request.close();
        request.enqueue(Box::new(SharedCpal(
            || -> Result<(PhysicalStream, OpenedFormat), String> {
                panic!("closed request opened")
            },
        )));
        assert_eq!(request.wait(), OutputState::Closed);
        let following = AudioOutputRequest::with_service(
            request.wake.clone(),
            false,
            Arc::clone(&request.service),
        );
        let (events, _) = unbounded();
        following.arm(
            Box::new(SharedCpal(move || {
                Ok((Box::new(FakeStream(events)) as PhysicalStream, format()))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(following.begin(true), OutputState::Ready { .. }));
        following.close();
    }

    #[test]
    fn backend_panic_finishes_pending_and_revokes_already_open_sources() {
        let isolated = AudioDeviceService::spawn();
        let (events, _) = unbounded();
        let wake = crate::video::EngineEventSender::new(
            events,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let live = AudioOutputRequest::with_service(wake.clone(), false, Arc::clone(&isolated));
        let (drops, _) = unbounded();
        live.arm(
            Box::new(SharedCpal(move || {
                Ok((Box::new(FakeStream(drops)) as PhysicalStream, format()))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(live.begin(true), OutputState::Ready { .. }));
        let failed = AudioOutputRequest::with_service(wake, false, isolated);
        failed.arm(
            Box::new(SharedCpal(
                || -> Result<(PhysicalStream, OpenedFormat), String> {
                    panic!("injected backend panic")
                },
            )),
            Box::new(|| {}),
        );
        assert_eq!(
            failed.begin(true),
            OutputState::NoAudio(OutputFailure::ServiceStopped)
        );
        assert!(
            live.lane_end()
                .recv_timeout(Duration::from_secs(2))
                .is_err()
        );
        assert_eq!(
            live.state(),
            OutputState::Lost(OutputFailure::ServiceStopped)
        );
        live.close();
        failed.close();
    }

    #[test]
    fn lost_source_cannot_republish_queue_accounting_or_change_sibling() {
        let first = request();
        let second = request();
        let a = Arc::new(crate::video::clock::AvClock::new(
            1.0,
            Arc::new(std::sync::atomic::AtomicU64::new(0)),
        ));
        let b = Arc::new(crate::video::clock::AvClock::new(
            1.0,
            Arc::new(std::sync::atomic::AtomicU64::new(0)),
        ));
        for (request, clock) in [(&first, &a), (&second, &b)] {
            pending(request);
            request.finish(OutputState::Ready {
                sample_rate: 44_100,
                format: format(),
            });
            assert!(clock.audio_output_request.set(Arc::clone(request)).is_ok());
            clock.add_audio_tx_queued_secs_for_epoch(0.25, clock.audio_tx_accounting_epoch());
        }
        first.lost(OutputFailure::DeviceLost("removed".into()));
        a.reset_audio_bookkeeping_only();
        a.add_audio_tx_queued_secs_for_epoch(0.5, a.audio_tx_accounting_epoch());
        assert_eq!(a.audio_tx_queued_secs(), 0.0);
        assert_eq!(b.audio_tx_queued_secs(), 0.25);
        first.close();
        second.close();
    }
}
