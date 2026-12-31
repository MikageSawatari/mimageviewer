use super::*;
use crate::video::audio_diagnostics::AudioDiagnostics;
use ledger::ManualTime;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const STANDBY: Duration = Duration::from_millis(300);
const MODE_WAIT: Duration = Duration::from_millis(110);
const STEP: Duration = Duration::from_millis(10);

struct Device {
    id: u64,
    opened_request_id: u64,
    kind: BackendKind,
    endpoint: String,
    feed: Weak<feed::Feed>,
    stops: AtomicUsize,
    before_drop: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}
impl Device {
    fn render(&self) -> (Vec<f32>, Option<Arc<AudioDiagnostics>>) {
        let mut samples = vec![f32::NAN; 32];
        let token = self.feed.upgrade().unwrap().render(&mut samples);
        (samples, token)
    }
    fn expect_audio(&self, value: f32) {
        assert!(self.render().0.iter().all(|sample| *sample == value));
    }
    fn lost(&self) {
        self.feed.upgrade().unwrap().lost("removed".into(), 1);
    }
    fn stops(&self) -> usize {
        self.stops.load(Ordering::SeqCst)
    }
}
struct Stream(Arc<Device>);
impl PhysicalOutput for Stream {}
impl Drop for Stream {
    fn drop(&mut self) {
        let before_drop = self.0.before_drop.lock().unwrap().take();
        if let Some(before_drop) = before_drop {
            before_drop();
        }
        self.0.stops.fetch_add(1, Ordering::SeqCst);
        if self.0.id != 0 {
            physical_end_event(
                "stream_end",
                self.0.opened_request_id,
                self.0.id,
                &[("backend", crate::perf_value!(format!("{:?}", self.0.kind)))],
            );
        }
    }
}
#[derive(Default)]
struct Hardware {
    attempts: Mutex<Vec<(BackendKind, String, u32)>>,
    devices: Mutex<Vec<Arc<Device>>>,
    failed_devices: Mutex<Vec<Arc<Device>>>,
}
struct Harness {
    time: ManualTime,
    service: Arc<AudioDeviceService>,
    hardware: Arc<Hardware>,
    rate: u32,
}
struct Options {
    label: String,
    mix: Option<u32>,
    fail_exclusive: bool,
    exclusive_attempts: Vec<ExclusiveAttempt>,
    fail_shared: bool,
    gate: Option<(Sender<()>, Receiver<()>)>,
    reopen_gate: Option<(Sender<()>, Receiver<()>)>,
    source_gate: Option<(Sender<()>, Receiver<()>)>,
    before_select: Option<Box<dyn FnOnce() + Send>>,
    encoding: SampleEncoding,
    default: bool,
}
#[derive(Clone, Copy)]
enum ExclusiveAttempt {
    Ready,
    NotStarted,
    Failed,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            label: "fake".into(),
            mix: Some(48_000),
            fail_exclusive: false,
            exclusive_attempts: Vec::new(),
            fail_shared: false,
            gate: None,
            reopen_gate: None,
            source_gate: None,
            before_select: None,
            encoding: SampleEncoding::Float32,
            default: false,
        }
    }
}
struct Player {
    request: Arc<AudioOutputRequest>,
    source: Weak<Mutex<crate::video::audio::AudioBuffer>>,
    diagnostics: Weak<AudioDiagnostics>,
    revokes: Arc<AtomicUsize>,
    markers: Arc<Mutex<Vec<(f64, bool)>>>,
}
impl Player {
    fn begin(&self) -> OpenedFormat {
        match self.request.begin(true) {
            OutputState::Ready { format, .. } => format,
            other => panic!("expected Ready, got {other:?}"),
        }
    }
    fn close(&self) {
        self.request.close();
    }
    // Enqueue in a deterministic order without waiting behind the gated device owner.
    fn enqueue(&self) {
        let job = {
            let mut inner = self.request.inner.lock().unwrap();
            assert_eq!(inner.state, OutputState::NotRequested);
            inner.state = OutputState::Pending;
            self.request.changed.notify_all();
            inner.job.take().unwrap()
        };
        self.request.enqueue(job);
    }
    fn wait_ready(&self) -> OpenedFormat {
        match self.request.wait() {
            OutputState::Ready { format, .. } => format,
            other => panic!("expected Ready, got {other:?}"),
        }
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.close();
    }
}
impl Harness {
    fn new() -> Self {
        Self::at_rate(96_000)
    }
    fn at_rate(rate: u32) -> Self {
        Self::with_standby(rate, STANDBY)
    }
    fn with_standby(rate: u32, standby: Duration) -> Self {
        let time = ManualTime::new();
        let service = AudioDeviceService::spawn_with_timing(time.timing(standby, MODE_WAIT));
        service.resolve_rate(Box::new(move || RunningOutput {
            sample_rate: rate,
            endpoint: None,
        }));
        Self {
            time,
            service,
            hardware: Arc::new(Hardware::default()),
            rate,
        }
    }
    fn arm(&self, endpoint: &str, exclusive: bool, value: f32) -> Player {
        self.arm_with(endpoint, exclusive, value, Options::default())
    }
    fn arm_with(&self, endpoint: &str, exclusive: bool, value: f32, options: Options) -> Player {
        let (wake, _) = unbounded();
        let selection = OutputSelection {
            mode: if exclusive {
                crate::settings::AudioOutputMode::WasapiExclusive
            } else {
                crate::settings::AudioOutputMode::Shared
            },
            device_id: (!options.default).then(|| endpoint.to_owned()),
            label: options.label.clone(),
        };
        let request = AudioOutputRequest::with_selection(
            crate::video::EngineEventSender::new(
                wake,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            true,
            self.service.clone(),
            selection.clone(),
        );
        let source = Arc::new(Mutex::new(crate::video::audio::AudioBuffer::empty(
            self.rate,
        )));
        let diag = Arc::new(AudioDiagnostics::new(Instant::now()));
        diag.publish_request_id(request.id());
        let weak_source = Arc::downgrade(&source);
        let weak_diag = Arc::downgrade(&diag);
        let revokes = Arc::new(AtomicUsize::new(0));
        let markers = Arc::new(Mutex::new(Vec::new()));
        let revoke_count = revokes.clone();
        let records = markers.clone();
        let render_source = source.clone();
        let hardware = self.hardware.clone();
        let endpoint = endpoint.to_owned();
        request.arm(
            Box::new(ConnectionJob(
                move |ledger: &mut ledger::Ledger, request: &Arc<AudioOutputRequest>| {
                    let (id, ()) =
                        selection.resolve_device(|| Some(endpoint.clone()), |_| Some(()))?;
                    let _ = request.endpoint.set(id.clone());
                    if let Some(before_select) = options.before_select {
                        before_select();
                    }
                    let mut source_gate = options.source_gate;
                    let mut exclusive_attempts = options.exclusive_attempts.into_iter();
                    let mut gates = [options.gate, options.reopen_gate].into_iter();
                    let ready = Arc::new(AtomicBool::new(false));
                    let result = open(
                        ledger,
                        request,
                        &selection,
                        Target {
                            endpoint: id,
                            label: options.label.clone(),
                            rate: running_sample_rate(),
                            mix_sample_rate: options.mix,
                        },
                        &render_source,
                        |_| {
                            if let Some((entered, resume)) = source_gate.take() {
                                entered.send(()).unwrap();
                                resume.recv_timeout(Duration::from_secs(2)).unwrap();
                            }
                            records
                                .lock()
                                .unwrap()
                                .push(render_source.lock().unwrap().candidate_marker());
                            let render_source = render_source.clone();
                            let ready = ready.clone();
                            feed::Source::new(request, diag.clone(), move |out| {
                                let revoked = render_source.lock().unwrap().candidate_marker().1;
                                out.fill(if revoked || !ready.load(Ordering::Acquire) {
                                    0.0
                                } else {
                                    value
                                });
                            })
                        },
                        |kind, target, feed, id| {
                            // Model the WASAPI exclusion rule at the physical open boundary.
                            assert!(
                                !hardware
                                    .devices
                                    .lock()
                                    .unwrap()
                                    .iter()
                                    .chain(hardware.failed_devices.lock().unwrap().iter())
                                    .any(|device| {
                                        device.endpoint == target.endpoint
                                            && device.stops() == 0
                                            && (kind == BackendKind::WasapiExclusive
                                                || device.kind == BackendKind::WasapiExclusive)
                                    }),
                                "incompatible physical output still open"
                            );
                            hardware.attempts.lock().unwrap().push((
                                kind,
                                target.endpoint.clone(),
                                target.rate,
                            ));
                            let gate = gates.next().flatten();
                            let exclusive_attempt = if kind == BackendKind::WasapiExclusive {
                                exclusive_attempts
                                    .next()
                                    .unwrap_or(if options.fail_exclusive {
                                        ExclusiveAttempt::NotStarted
                                    } else {
                                        ExclusiveAttempt::Ready
                                    })
                            } else {
                                ExclusiveAttempt::Ready
                            };
                            if matches!(exclusive_attempt, ExclusiveAttempt::NotStarted) {
                                use std::cell::Cell;
                                let device = Arc::new(Device {
                                    id,
                                    opened_request_id: request.id(),
                                    kind,
                                    endpoint: target.endpoint.clone(),
                                    feed: Arc::downgrade(&feed),
                                    stops: AtomicUsize::new(0),
                                    before_drop: Mutex::new(None),
                                });
                                hardware.failed_devices.lock().unwrap().push(device.clone());
                                let stream = Stream(device);
                                let origin = Instant::now();
                                let elapsed = Cell::new(Duration::ZERO);
                                let full_timeout = Duration::from_millis(220);
                                let deadline = exclusive::startup_deadline(
                                    full_timeout,
                                    Duration::from_millis(80),
                                );
                                let failure = exclusive::render_loop(
                                    100,
                                    full_timeout,
                                    deadline,
                                    || Ok(100),
                                    |frames| {
                                        let mut samples = vec![f32::NAN; frames as usize * 2];
                                        feed::Feed::written(feed.render(&mut samples), frames);
                                        assert!(samples.iter().all(|sample| *sample == 0.0));
                                        Ok(())
                                    },
                                    || {
                                        event(
                                            "stream_open",
                                            request.id(),
                                            &[("stream_id", crate::perf_value!(id))],
                                        );
                                        Ok(origin)
                                    },
                                    |_| panic!("stalled device cannot become ready"),
                                    || Ok(()),
                                    || {
                                        if elapsed.get().is_zero() {
                                            if let Some((entered, resume)) = &gate {
                                                entered.send(()).unwrap();
                                                resume
                                                    .recv_timeout(Duration::from_secs(2))
                                                    .unwrap();
                                            }
                                        }
                                        elapsed.set(elapsed.get() + Duration::from_millis(10));
                                        assert!(elapsed.get() <= deadline);
                                        Ok(exclusive::Wake::Audio)
                                    },
                                    || origin + elapsed.get(),
                                    |_| OpenError::NotStarted("injected physical failure".into()),
                                    || panic!("startup uses its own deadline"),
                                );
                                drop(feed.end());
                                drop(stream);
                                return Err(failure.unwrap_err());
                            }
                            if let Some((entered, resume)) = &gate {
                                entered.send(()).unwrap();
                                resume.recv_timeout(Duration::from_secs(2)).unwrap();
                            }
                            if matches!(exclusive_attempt, ExclusiveAttempt::Failed) {
                                return Err(OpenError::Failed("injected other failure".into()));
                            }
                            if kind == BackendKind::SharedCpal && options.fail_shared {
                                return Err("injected physical failure".into());
                            }
                            let device = Arc::new(Device {
                                id,
                                opened_request_id: request.id(),
                                kind,
                                endpoint: target.endpoint.clone(),
                                feed: Arc::downgrade(&feed),
                                stops: AtomicUsize::new(0),
                                before_drop: Mutex::new(None),
                            });
                            hardware.devices.lock().unwrap().push(device.clone());
                            event(
                                "stream_open",
                                request.id(),
                                &[("stream_id", crate::perf_value!(id))],
                            );
                            let mut format = OpenedFormat::shared(
                                target.rate,
                                target.endpoint.clone(),
                                target.label.clone(),
                            );
                            format.backend = kind;
                            if kind == BackendKind::WasapiExclusive {
                                format.encoding = options.encoding;
                                format.device_buffer_duration =
                                    Duration::from_secs_f64(3528.0 / target.rate as f64);
                            }
                            Ok((Box::new(Stream(device)) as PhysicalStream, format))
                        },
                    );
                    if result.is_ok() {
                        ready.store(true, Ordering::Release);
                    }
                    result
                },
            )),
            Box::new(move || {
                crate::video::audio::revoke_candidate_buffer(&source);
                revoke_count.fetch_add(1, Ordering::SeqCst);
            }),
        );
        Player {
            request,
            source: weak_source,
            diagnostics: weak_diag,
            revokes,
            markers,
        }
    }
    fn barrier(&self) {
        self.service
            .enumerate(Box::new(|| Ok(Vec::new())))
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
    }
    fn advance(&self, duration: Duration) {
        self.time.advance(duration);
        self.barrier();
    }
    fn devices(&self) -> Vec<Arc<Device>> {
        self.hardware.devices.lock().unwrap().clone()
    }
    fn attempts(&self) -> Vec<(BackendKind, String, u32)> {
        self.hardware.attempts.lock().unwrap().clone()
    }
    fn waits(&self) -> Vec<Duration> {
        self.time.waits.lock().unwrap().clone()
    }
}
fn gate() -> ((Sender<()>, Receiver<()>), Receiver<()>, Sender<()>) {
    let (entered, at_gate) = crossbeam_channel::bounded(1);
    let (resume, blocked) = crossbeam_channel::bounded(1);
    ((entered, blocked), at_gate, resume)
}

#[test]
fn same_endpoint_reuses_and_expiry_stops_once() {
    for exclusive in [false, true] {
        let h = Harness::new();
        let a = h.arm("a", exclusive, 0.25);
        a.begin();
        let device = h.devices()[0].clone();
        device.expect_audio(0.25);
        a.close();
        h.barrier();
        device.expect_audio(0.0);
        assert_eq!(device.stops(), 0);
        let b = h.arm("a", exclusive, 0.5);
        b.begin();
        assert_eq!(h.devices().len(), 1);
        assert_eq!(device.stops(), 0);
        device.expect_audio(0.5);
        b.close();
        h.barrier();
        for _ in 0..29 {
            h.advance(STEP);
            assert_eq!(device.stops(), 0);
            device.expect_audio(0.0);
        }
        h.advance(STEP);
        assert_eq!(device.stops(), 1);
        let c = h.arm("a", exclusive, 0.75);
        c.begin();
        assert_eq!(h.devices().len(), 2);
        h.devices()[1].expect_audio(0.75);
    }
}
#[test]
fn different_endpoint_and_changed_default_open_without_waiting() {
    for exclusive in [false, true] {
        for default in [false, true] {
            let h = Harness::new();
            let a = h.arm_with(
                "a",
                exclusive,
                0.25,
                Options {
                    default,
                    ..Default::default()
                },
            );
            a.begin();
            a.close();
            h.barrier();
            let b = h.arm_with(
                "b",
                exclusive,
                0.5,
                Options {
                    default,
                    ..Default::default()
                },
            );
            b.begin();
            let devices = h.devices();
            assert_eq!(devices.len(), 2);
            assert_eq!(devices[0].endpoint, "a");
            assert_eq!(devices[1].endpoint, "b");
            assert!(h.waits().is_empty());
            devices[0].expect_audio(0.0);
            devices[1].expect_audio(0.5);
            h.advance(STANDBY);
            assert_eq!(devices[0].stops(), 1);
            assert_eq!(devices[1].stops(), 0);
        }
    }
}
#[test]
fn conflicting_mode_waits_until_silence_deadline_only_if_needed() {
    for exclusive in [false, true] {
        for elapsed in [STEP, MODE_WAIT] {
            let h = Harness::new();
            let a = h.arm("a", exclusive, 0.25);
            a.begin();
            a.close();
            h.barrier();
            h.advance(elapsed);
            let dev = h.devices()[0].clone();
            assert_eq!(dev.stops(), 0);
            dev.expect_audio(0.0);
            let b = h.arm("a", !exclusive, 0.5);
            let format = if elapsed < MODE_WAIT {
                let (gate, entered, resume) = gate();
                *h.time.wait_gate.lock().unwrap() = Some(gate);
                b.enqueue();
                entered.recv_timeout(Duration::from_secs(2)).unwrap();
                assert_eq!(dev.stops(), 0);
                dev.expect_audio(0.0);
                resume.send(()).unwrap();
                b.wait_ready()
            } else {
                b.begin()
            };
            assert_eq!(format.backend == BackendKind::WasapiExclusive, !exclusive);
            assert_eq!(dev.stops(), 1);
            assert_eq!(h.devices().len(), 2);
            assert_eq!(
                h.waits(),
                if elapsed == MODE_WAIT {
                    vec![]
                } else {
                    vec![MODE_WAIT - elapsed]
                }
            );
        }
    }
}
#[test]
fn newest_of_two_conflicting_standbys_sets_one_wait() {
    let h = Harness::new();
    let a = h.arm("a", false, 0.25);
    let b = h.arm("a", false, 0.5);
    a.begin();
    b.begin();
    a.close();
    h.barrier();
    h.advance(STEP);
    b.close();
    h.barrier();
    h.advance(STEP);
    let c = h.arm("a", true, 0.75);
    let (gate, entered, resume) = gate();
    *h.time.wait_gate.lock().unwrap() = Some(gate);
    c.enqueue();
    entered.recv_timeout(Duration::from_secs(2)).unwrap();
    for device in h.devices() {
        assert_eq!(device.stops(), 0);
        device.expect_audio(0.0);
    }
    resume.send(()).unwrap();
    c.wait_ready();
    assert_eq!(h.waits(), vec![MODE_WAIT - STEP]);
    assert_eq!(
        h.devices().iter().map(|d| d.stops()).collect::<Vec<_>>(),
        vec![1, 1, 0]
    );
}
#[test]
fn closing_during_mode_wait_does_not_drop_standby_or_open() {
    let h = Harness::new();
    let a = h.arm("a", true, 0.25);
    a.begin();
    a.close();
    h.barrier();
    let (gate, entered, resume) = gate();
    *h.time.wait_gate.lock().unwrap() = Some(gate);
    let b = h.arm("a", false, 0.5);
    b.enqueue();
    entered.recv_timeout(Duration::from_secs(2)).unwrap();
    b.close();
    resume.send(()).unwrap();
    h.barrier();
    assert_eq!(h.devices().len(), 1);
    assert_eq!(h.devices()[0].stops(), 0);
    h.devices()[0].expect_audio(0.0);
}
#[test]
fn exclusive_fallback_reuses_reason_and_rebuilds_display_fields() {
    let h = Harness::new();
    let a = h.arm_with(
        "a",
        true,
        0.25,
        Options {
            fail_exclusive: true,
            label: "old".into(),
            ..Default::default()
        },
    );
    let original = a.begin();
    assert_eq!(original.backend, BackendKind::SharedCpal);
    assert!(
        original
            .fallback_notice
            .as_ref()
            .unwrap()
            .contains("injected physical failure")
    );
    assert_eq!(*a.markers.lock().unwrap(), vec![(0.0, false); 3]);
    a.close();
    h.barrier();
    let b = h.arm_with(
        "a",
        true,
        0.5,
        Options {
            label: "new".into(),
            mix: Some(44_100),
            ..Default::default()
        },
    );
    let next = b.begin();
    assert_eq!(next.label, "new");
    assert_eq!(next.mix_sample_rate, Some(44_100));
    assert!(
        next.fallback_notice
            .as_ref()
            .unwrap()
            .contains("new を排他で使えない")
    );
    assert!(
        next.fallback_notice
            .as_ref()
            .unwrap()
            .contains("injected physical failure")
    );
    assert_eq!(h.attempts().len(), 3);
    assert!(h.waits().is_empty());
    assert_eq!(h.devices().len(), 1);
    h.devices()[0].expect_audio(0.5);
    b.close();
    h.barrier();
    let c = h.arm("a", false, 0.75);
    assert!(c.begin().fallback_notice.is_none());
    assert_eq!(h.devices().len(), 1);
}
#[test]
fn production_connection_counts_shared_siblings_and_refuses_existing_exclusive() {
    let h = Harness::new();
    let a = h.arm("a", false, 0.25);
    a.begin();
    let b = h.arm("a", true, 0.5);
    assert!(b.begin().fallback_notice.unwrap().contains("ほかの画面"));
    b.close();
    h.barrier();
    let c = h.arm("a", true, 0.75);
    assert_eq!(c.begin().backend, BackendKind::SharedCpal);
    assert_eq!(h.devices().len(), 2);
    h.devices()[0].expect_audio(0.25);
    h.devices()[1].expect_audio(0.75);
    a.close();
    c.close();
    h.barrier();
    let d = h.arm("a", true, 0.9);
    assert_eq!(d.begin().backend, BackendKind::WasapiExclusive);
    for exclusive in [false, true] {
        let denied = h.arm("a", exclusive, 0.1);
        assert!(matches!(
            denied.request.begin(true),
            OutputState::NoAudio(OutputFailure::Unavailable(_))
        ));
        assert!(d.request.ready());
    }
    assert_eq!(h.devices().len(), 3);
    h.devices()[2].expect_audio(0.9);
}
#[test]
fn shared_fallback_from_exclusive_failure_survives_sibling_use() {
    let h = Harness::new();
    let a = h.arm_with(
        "a",
        true,
        0.25,
        Options {
            fail_exclusive: true,
            ..Default::default()
        },
    );
    a.begin();
    let b = h.arm("a", false, 0.5);
    b.begin();
    a.close();
    h.barrier();
    let c = h.arm("a", true, 0.75);
    assert!(c.begin().fallback_notice.unwrap().contains("ほかの画面"));
    assert_eq!(h.devices().len(), 2);
    b.close();
    c.close();
    h.barrier();
    let d = h.arm("a", true, 0.9);
    assert!(
        d.begin()
            .fallback_notice
            .unwrap()
            .contains("injected physical failure")
    );
    assert_eq!(h.devices().len(), 2);
    h.devices()[0].expect_audio(0.9);
}
#[test]
fn physical_loss_and_close_both_orders_and_standby_loss_and_reused_loss() {
    for exclusive in [false, true] {
        for close_first in [false, true] {
            let h = Harness::new();
            let a = h.arm("a", exclusive, 0.25);
            a.begin();
            let dev = h.devices()[0].clone();
            let feed = dev.feed.upgrade().unwrap();
            let b = h.arm("b", exclusive, 0.5);
            b.begin();
            if close_first {
                a.close();
                h.barrier();
            }
            feed.lost("removed".into(), 1);
            feed.lost("duplicate".into(), 1);
            if !close_first {
                assert!(
                    matches!(a.request.state(), OutputState::Lost(OutputFailure::DeviceLost(ref why)) if why == "removed")
                );
                a.close();
            }
            h.barrier();
            assert!(feed.ended());
            assert_eq!(a.revokes.load(Ordering::SeqCst), 1);
            assert_eq!(dev.stops(), 1);
            assert!(b.request.ready());
            h.devices()[1].expect_audio(0.5);
            let c = h.arm("a", exclusive, 0.75);
            c.begin();
            assert_eq!(h.devices().len(), 3);
        }
        let h = Harness::new();
        let a = h.arm("a", exclusive, 0.25);
        a.begin();
        a.close();
        h.barrier();
        let dev = h.devices()[0].clone();
        let b = h.arm("a", exclusive, 0.5);
        b.begin();
        dev.lost();
        h.barrier();
        assert!(matches!(
            b.request.state(),
            OutputState::Lost(OutputFailure::DeviceLost(_))
        ));
        assert_eq!(b.revokes.load(Ordering::SeqCst), 1);
        assert_eq!(a.request.state(), OutputState::Closed);
        assert_eq!(dev.stops(), 1);
    }
}
#[test]
fn late_open_after_close_or_timeout_becomes_standby_and_drops_at_original_deadline() {
    for exclusive in [false, true] {
        for timeout in [false, true] {
            let h = Harness::new();
            let (gate, entered, resume) = gate();
            let a = h.arm_with(
                "a",
                exclusive,
                0.25,
                Options {
                    gate: Some(gate),
                    ..Default::default()
                },
            );
            a.enqueue();
            entered.recv_timeout(Duration::from_secs(2)).unwrap();
            if timeout {
                assert_eq!(
                    a.request.wait_for(Duration::ZERO),
                    OutputState::NoAudio(OutputFailure::Timeout)
                );
            } else {
                a.close();
            }
            h.time.advance(STEP);
            a.close();
            resume.send(()).unwrap();
            h.barrier();
            let dev = h.devices()[0].clone();
            dev.expect_audio(0.0);
            assert_eq!(dev.stops(), 0);
            h.advance(STANDBY - STEP);
            assert_eq!(dev.stops(), 1);
            assert!(a.source.upgrade().is_none());
        }
    }
}
#[test]
fn queued_open_before_release_reuses_even_when_first_open_is_in_flight() {
    for exclusive in [false, true] {
        for opening in [false, true] {
            let h = Harness::new();
            let (open_gate, entered, resume) = gate();
            let a = h.arm_with(
                "a",
                exclusive,
                0.25,
                Options {
                    gate: opening.then_some(open_gate),
                    ..Default::default()
                },
            );
            if opening {
                a.enqueue();
                entered.recv_timeout(Duration::from_secs(2)).unwrap();
            } else {
                a.begin();
            }
            // For a running A, block an unrelated command while queuing B and then A's Release.
            let blocker = if !opening {
                let (gate, entered, resume) = gate();
                let (tx, rx) = gate;
                let _queued = h.service.enumerate(Box::new(move || {
                    tx.send(()).unwrap();
                    rx.recv_timeout(Duration::from_secs(2)).unwrap();
                    Ok(Vec::new())
                }));
                entered.recv_timeout(Duration::from_secs(2)).unwrap();
                Some(resume)
            } else {
                None
            };
            let b = h.arm("a", exclusive, 0.5);
            b.enqueue();
            a.close();
            if let Some(blocker) = blocker {
                blocker.send(()).unwrap();
            } else {
                resume.send(()).unwrap();
            }
            b.wait_ready();
            h.barrier();
            assert_eq!(h.devices().len(), 1);
            let dev = h.devices()[0].clone();
            dev.expect_audio(0.5);
            assert_eq!(dev.stops(), 0);
            assert!(b.request.ready());
            // The stale release is also harmless after another FIFO turn.
            h.service.tx.send(Command::Release).unwrap();
            h.barrier();
            dev.expect_audio(0.5);
        }
    }
}
#[test]
fn standby_expiring_during_another_open_is_not_reused() {
    for exclusive in [false, true] {
        let h = Harness::new();
        let a = h.arm("a", exclusive, 0.25);
        a.begin();
        a.close();
        h.barrier();
        let (gate, entered, resume) = gate();
        let b = h.arm_with(
            "b",
            exclusive,
            0.5,
            Options {
                gate: Some(gate),
                ..Default::default()
            },
        );
        b.enqueue();
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        h.time.advance(STANDBY);
        let c = h.arm("a", exclusive, 0.75);
        c.enqueue();
        resume.send(()).unwrap();
        c.wait_ready();
        h.barrier();
        assert_eq!(h.devices().len(), 3);
        assert_eq!(h.devices()[0].stops(), 1);
    }
}
#[test]
fn written_token_and_source_resources_stay_with_old_player() {
    let h = Harness::new();
    let a = h.arm("a", true, 0.25);
    a.begin();
    let dev = h.devices()[0].clone();
    let (_, token) = dev.render();
    a.close();
    h.barrier();
    assert!(a.source.upgrade().is_none());
    assert!(a.diagnostics.upgrade().is_some());
    let b = h.arm("a", true, 0.5);
    b.begin();
    assert_eq!(h.devices().len(), 1);
    let diag = a.diagnostics.upgrade().unwrap();
    feed::Feed::written(token, 17);
    assert_eq!(
        diag.exclusive_written_frames_total.load(Ordering::Relaxed),
        17
    );
    drop(diag);
    assert!(a.diagnostics.upgrade().is_none());
    assert_eq!(
        b.diagnostics
            .upgrade()
            .unwrap()
            .exclusive_written_frames_total
            .load(Ordering::Relaxed),
        0
    );
    dev.expect_audio(0.5);
}
#[test]
fn first_decode_end_or_timeout_sets_standby_deadline_even_before_release() {
    for exclusive in [false, true] {
        for timeout in [false, true] {
            let h = Harness::new();
            let a = h.arm("a", exclusive, 0.25);
            if timeout {
                let (gate, entered, resume) = gate();
                let b = h.arm_with(
                    "a",
                    exclusive,
                    0.5,
                    Options {
                        gate: Some(gate),
                        ..Default::default()
                    },
                );
                b.enqueue();
                entered.recv_timeout(Duration::from_secs(2)).unwrap();
                b.request.wait_for(Duration::ZERO);
                h.time.advance(STEP);
                b.close();
                resume.send(()).unwrap();
                h.barrier();
                h.advance(STANDBY - STEP);
                assert_eq!(h.devices()[0].stops(), 1);
            } else {
                a.begin();
                let (gate, entered, resume) = gate();
                let (tx, rx) = gate;
                let _queued = h.service.enumerate(Box::new(move || {
                    tx.send(()).unwrap();
                    rx.recv_timeout(Duration::from_secs(2)).unwrap();
                    Ok(Vec::new())
                }));
                entered.recv_timeout(Duration::from_secs(2)).unwrap();
                a.request.lost(OutputFailure::DecodeEnded);
                h.time.advance(STEP);
                a.close();
                resume.send(()).unwrap();
                h.barrier();
                h.devices()[0].expect_audio(0.0);
                h.advance(STANDBY - STEP);
                assert_eq!(h.devices()[0].stops(), 1);
            }
        }
    }
}
#[test]
fn failed_exclusive_open_after_close_or_timeout_does_not_try_shared() {
    for timeout in [false, true] {
        let h = Harness::new();
        let captured = event_capture(&h);
        let (gate, entered, resume) = gate();
        let a = h.arm_with(
            "a",
            true,
            0.25,
            Options {
                fail_exclusive: true,
                gate: Some(gate),
                ..Default::default()
            },
        );
        a.enqueue();
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        if timeout {
            assert_eq!(
                a.request.wait_for(Duration::ZERO),
                OutputState::NoAudio(OutputFailure::Timeout)
            );
        } else {
            a.close();
        }
        resume.send(()).unwrap();
        h.barrier();
        assert_eq!(h.attempts().len(), 1);
        assert!(h.devices().is_empty());
        let events = captured.lock().unwrap();
        assert!(request_events(&events, "exclusive_reopen", a.request.id()).is_empty());
        let failures = request_events(&events, "exclusive_open_failed", a.request.id());
        assert_eq!(failures.len(), 1);
        assert_eq!(
            failures[0]
                .field("reason")
                .and_then(serde_json::Value::as_str),
            crate::perf_value!("injected physical failure".to_owned())
                .as_value()
                .as_str()
        );
    }
}

#[test]
fn exclusive_reopen_outcomes_and_fallback_reason() {
    use BackendKind::{SharedCpal, WasapiExclusive};
    use ExclusiveAttempt::*;
    for (script, attempts, outcome, reason) in [
        (vec![Ready], vec![WasapiExclusive], None, None),
        (
            vec![NotStarted, Ready],
            vec![WasapiExclusive, WasapiExclusive],
            Some("ready"),
            None,
        ),
        (
            vec![NotStarted, NotStarted],
            vec![WasapiExclusive, WasapiExclusive, SharedCpal],
            Some("not_started"),
            Some("injected physical failure"),
        ),
        (
            vec![Failed],
            vec![WasapiExclusive, SharedCpal],
            None,
            Some("injected other failure"),
        ),
        (
            vec![NotStarted, Failed],
            vec![WasapiExclusive, WasapiExclusive, SharedCpal],
            Some("failed"),
            Some("injected other failure"),
        ),
    ] {
        let h = Harness::new();
        let captured = event_capture(&h);
        let player = h.arm_with(
            "a",
            true,
            0.25,
            Options {
                exclusive_attempts: script,
                ..Default::default()
            },
        );
        let format = player.begin();
        h.barrier();
        assert_eq!(format.backend, *attempts.last().unwrap());
        let expected_notice =
            reason.map(|reason| format!("fake を排他で使えないため、共有で再生します ({reason})"));
        assert_eq!(format.fallback_notice, expected_notice);
        assert_eq!(player.request.take_notice(), expected_notice);
        assert_eq!(
            h.attempts()
                .iter()
                .map(|attempt| attempt.0)
                .collect::<Vec<_>>(),
            attempts
        );
        assert_eq!(
            *player.markers.lock().unwrap(),
            vec![(0.0, false); attempts.len()]
        );
        assert!(h.waits().is_empty());
        player.close();
        h.barrier();
        h.advance(STANDBY);
        let events = captured.lock().unwrap();
        let reopened = request_events(&events, "exclusive_reopen", player.request.id());
        assert_eq!(reopened.len(), outcome.is_some() as usize);
        if let Some(outcome) = outcome {
            assert_eq!(
                reopened[0]
                    .field("outcome")
                    .and_then(serde_json::Value::as_str),
                Some(outcome)
            );
        }
        let failures = request_events(&events, "exclusive_open_failed", player.request.id());
        assert_eq!(failures.len(), reason.is_some() as usize);
        if let Some(reason) = reason {
            assert_eq!(
                failures[0]
                    .field("failure_kind")
                    .and_then(serde_json::Value::as_str),
                Some(if reason == "injected physical failure" {
                    "not_started"
                } else {
                    "failed"
                })
            );
            assert_eq!(
                failures[0]
                    .field("reason")
                    .and_then(serde_json::Value::as_str),
                crate::perf_value!(reason.to_owned()).as_value().as_str()
            );
        }
        if outcome == Some("ready") {
            let failed = h.hardware.failed_devices.lock().unwrap();
            let device = h.devices()[0].clone();
            assert_eq!(failed.len(), 1);
            assert_ne!(failed[0].id, device.id);
            assert_eq!(failed[0].stops(), 1);
            assert_eq!(device.stops(), 1);
            let physical: Vec<_> = events
                .iter()
                .filter(|event| matches!(event.name.as_str(), "stream_open" | "stream_end"))
                .map(|event| (event.name.as_str(), event_id(event, "stream_id").unwrap()))
                .collect();
            assert_eq!(
                physical,
                vec![
                    ("stream_open", failed[0].id),
                    ("stream_end", failed[0].id),
                    ("stream_open", device.id),
                    ("stream_end", device.id)
                ]
            );
        }
    }
}

#[test]
fn close_during_exclusive_reopen_reuses_success_or_skips_shared_on_failure() {
    for second in [
        ExclusiveAttempt::Ready,
        ExclusiveAttempt::NotStarted,
        ExclusiveAttempt::Failed,
    ] {
        let h = Harness::new();
        let (gate, entered, resume) = gate();
        let player = h.arm_with(
            "a",
            true,
            0.25,
            Options {
                exclusive_attempts: vec![ExclusiveAttempt::NotStarted, second],
                reopen_gate: Some(gate),
                ..Default::default()
            },
        );
        player.enqueue();
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        player.close();
        resume.send(()).unwrap();
        h.barrier();
        assert_eq!(h.attempts().len(), 2);
        if matches!(second, ExclusiveAttempt::Ready) {
            let device = h.devices()[0].clone();
            device.expect_audio(0.0);
            assert_eq!(device.stops(), 0);
            let next = h.arm("a", true, 0.5);
            assert_eq!(next.begin().backend, BackendKind::WasapiExclusive);
            assert_eq!(h.attempts().len(), 2);
            assert_eq!(h.devices().len(), 1);
            device.expect_audio(0.5);
        } else {
            assert!(h.devices().is_empty());
        }
    }
}

#[test]
fn exclusive_reopen_waits_for_other_mode_once_and_each_request_can_reopen() {
    let h = Harness::new();
    let shared = h.arm("a", false, 0.25);
    shared.begin();
    shared.close();
    h.barrier();
    for expected_attempts in [3, 5] {
        let player = h.arm_with(
            "a",
            true,
            0.5,
            Options {
                exclusive_attempts: vec![ExclusiveAttempt::NotStarted, ExclusiveAttempt::Ready],
                ..Default::default()
            },
        );
        let format = player.begin();
        assert_eq!(format.backend, BackendKind::WasapiExclusive);
        assert!(format.fallback_notice.is_none());
        assert_eq!(h.attempts().len(), expected_attempts);
        assert_eq!(h.waits(), vec![MODE_WAIT]);
        player.close();
        h.barrier();
        h.advance(STANDBY);
    }
}
#[test]
fn exclusive_fallback_failure_and_success_keep_rate_endpoint_and_reset_candidate() {
    for fail_shared in [false, true] {
        let h = Harness::new();
        let a = h.arm_with(
            "fixed",
            true,
            0.25,
            Options {
                fail_exclusive: true,
                fail_shared,
                ..Default::default()
            },
        );
        let state = a.request.begin(true);
        if fail_shared {
            assert!(matches!(
                state,
                OutputState::NoAudio(OutputFailure::Open(_))
            ));
        } else {
            assert!(
                matches!(state, OutputState::Ready {format, ..} if format.backend == BackendKind::SharedCpal)
            );
        }
        assert_eq!(
            h.attempts(),
            vec![
                (BackendKind::WasapiExclusive, "fixed".into(), 96_000),
                (BackendKind::WasapiExclusive, "fixed".into(), 96_000),
                (BackendKind::SharedCpal, "fixed".into(), 96_000)
            ]
        );
        assert_eq!(*a.markers.lock().unwrap(), vec![(0.0, false); 3]);
    }
}
#[test]
fn reused_format_preserves_rate_encoding_and_eof_buffer_duration() {
    for rate in [44_100, 96_000] {
        for encoding in [
            SampleEncoding::Float32,
            SampleEncoding::Pcm {
                container_bits: 32,
                valid_bits: 24,
            },
        ] {
            let h = Harness::at_rate(rate);
            let a = h.arm_with(
                "a",
                true,
                0.25,
                Options {
                    encoding,
                    ..Default::default()
                },
            );
            let first = a.begin();
            a.close();
            h.barrier();
            let b = h.arm("a", true, 0.5);
            let reused = b.begin();
            assert_eq!(first.encoding, encoding);
            assert_eq!(reused.encoding, encoding);
            assert_eq!(reused.sample_rate, rate);
            assert_eq!(
                b.request.ready_device_buffer_duration(),
                Duration::from_secs_f64(3528.0 / rate as f64)
            );
            assert_eq!(h.devices().len(), 1);
            let clock = crate::video::clock::AvClock::new(
                1.0,
                Arc::new(std::sync::atomic::AtomicU64::new(0)),
            );
            assert!(clock.audio_output_request.set(b.request.clone()).is_ok());
            assert_eq!(
                crate::video::eof_drain_quiet_duration(&clock),
                crate::video::EOF_DRAIN_QUIET_DURATION + reused.device_buffer_duration
            );
        }
    }
}
#[test]
fn abnormal_service_exit_revokes_in_use_and_drops_standby() {
    let h = Harness::new();
    let a = h.arm("a", false, 0.25);
    let b = h.arm("b", true, 0.5);
    a.begin();
    b.begin();
    a.close();
    h.barrier();
    let (wake, _) = unbounded();
    let failed = AudioOutputRequest::with_service(
        crate::video::EngineEventSender::new(wake, Arc::new(crate::video::VideoUiWake::default())),
        false,
        h.service.clone(),
    );
    failed.arm(
        Box::new(ConnectionJob(
            |_: &mut ledger::Ledger, _: &Arc<AudioOutputRequest>| panic!("backend panic"),
        )),
        Box::new(|| {}),
    );
    assert_eq!(
        failed.begin(true),
        OutputState::NoAudio(OutputFailure::ServiceStopped)
    );
    let worker = h.service.worker_for_test.lock().unwrap().take().unwrap();
    worker.join().unwrap();
    assert_eq!(
        b.request.state(),
        OutputState::Lost(OutputFailure::ServiceStopped)
    );
    assert_eq!(b.revokes.load(Ordering::SeqCst), 1);
    assert_eq!(
        h.devices().iter().map(|d| d.stops()).collect::<Vec<_>>(),
        vec![1, 1]
    );
}

#[test]
fn newest_compatible_shared_standby_is_selected() {
    let h = Harness::new();
    let a = h.arm("a", false, 0.25);
    let b = h.arm("a", false, 0.5);
    a.begin();
    b.begin();
    a.close();
    h.barrier();
    h.advance(STEP);
    b.close();
    h.barrier();
    let c = h.arm("a", false, 0.75);
    c.begin();
    assert_eq!(h.devices().len(), 2);
    h.devices()[0].expect_audio(0.0);
    h.devices()[1].expect_audio(0.75);
    assert_ne!(h.devices()[0].id, h.devices()[1].id);
    assert_eq!(h.devices()[1].kind, BackendKind::SharedCpal);
}
#[test]
fn loss_during_reuse_refuses_attachment_and_opens_new_stream() {
    for exclusive in [false, true] {
        let h = Harness::new();
        let captured = event_capture(&h);
        let a = h.arm("a", exclusive, 0.25);
        a.begin();
        a.close();
        h.barrier();
        let dev = h.devices()[0].clone();
        let old_feed = dev.feed.upgrade().unwrap();
        let (gate, entered, resume) = gate();
        let b = h.arm_with(
            "a",
            exclusive,
            0.5,
            Options {
                source_gate: Some(gate),
                ..Default::default()
            },
        );
        b.enqueue();
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        old_feed.lost("standby removed".into(), 1);
        resume.send(()).unwrap();
        b.wait_ready();
        h.barrier();
        assert!(old_feed.ended());
        assert!(a.request.take_notice().is_none());
        assert!(b.request.take_notice().is_none());
        assert_eq!(dev.stops(), 1);
        assert_eq!(h.devices().len(), 2);
        h.devices()[1].expect_audio(0.5);
        b.close();
        h.barrier();
        let events = captured.lock().unwrap();
        let ends = request_events(&events, "output_source_end", b.request.id());
        assert_eq!(ends.len(), 1);
        assert_eq!(event_id(ends[0], "stream_id"), Some(h.devices()[1].id));
    }
}
#[test]
fn loss_after_close_before_cleanup_never_revives_feed() {
    for exclusive in [false, true] {
        let h = Harness::new();
        let a = h.arm("a", exclusive, 0.25);
        a.begin();
        let dev = h.devices()[0].clone();
        let feed = dev.feed.upgrade().unwrap();
        let (gate, entered, resume) = gate();
        let (tx, rx) = gate;
        let _queued = h.service.enumerate(Box::new(move || {
            tx.send(()).unwrap();
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
            Ok(Vec::new())
        }));
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        a.close();
        let mut samples = [1.0; 2];
        assert!(feed.render(&mut samples).is_some());
        assert_eq!(samples, [0.0; 2]);
        feed.lost("removed".into(), 1);
        resume.send(()).unwrap();
        h.barrier();
        assert!(feed.ended());
        assert_eq!(dev.stops(), 1);
        assert!(a.request.take_notice().is_none());
        assert_eq!(a.revokes.load(Ordering::SeqCst), 1);
    }
}
#[test]
fn warmup_is_counted_as_shared_but_never_reused() {
    let h = Harness::new();
    let hardware = h.hardware.clone();
    h.service
        .tx
        .send(Command::WarmUp(
            Box::new(move |ledger| {
                assert!(!ledger.exclusive_open("a"));
                let feed = Arc::new(feed::Feed::silent());
                let device = Arc::new(Device {
                    id: 0,
                    opened_request_id: 0,
                    kind: BackendKind::SharedCpal,
                    endpoint: "a".into(),
                    feed: Arc::downgrade(&feed),
                    stops: AtomicUsize::new(0),
                    before_drop: Mutex::new(None),
                });
                hardware.devices.lock().unwrap().push(device.clone());
                Ok((
                    Box::new(Stream(device)) as PhysicalStream,
                    OpenedFormat::shared(96_000, "a".into(), "warmup".into()),
                ))
            }),
            STEP,
        ))
        .unwrap();
    h.barrier();
    let a = h.arm("a", true, 0.25);
    assert!(a.begin().fallback_notice.unwrap().contains("ほかの画面"));
    assert_eq!(h.devices().len(), 2);
    h.devices()[1].expect_audio(0.25);
    h.advance(STEP);
    assert_eq!(h.devices()[0].stops(), 1);
    assert_eq!(h.devices()[1].stops(), 0);
}
#[test]
fn standby_deadline_wakes_fifo_without_command() {
    let service = AudioDeviceService::spawn_with_timing(ledger::Timing {
        standby: Duration::from_millis(25),
        ..Default::default()
    });
    let (wake, _) = unbounded();
    let request = AudioOutputRequest::with_service(
        crate::video::EngineEventSender::new(wake, Arc::new(crate::video::VideoUiWake::default())),
        false,
        service,
    );
    let (dropped, stopped) = crossbeam_channel::bounded(1);
    struct DropSignal(Sender<()>);
    impl PhysicalOutput for DropSignal {}
    impl Drop for DropSignal {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let source = Arc::new(Mutex::new(crate::video::audio::AudioBuffer::empty(44_100)));
    let render_source = source.clone();
    request.arm(
        Box::new(ConnectionJob(
            move |ledger: &mut ledger::Ledger, request: &Arc<AudioOutputRequest>| {
                open(
                    ledger,
                    request,
                    &request.selection,
                    Target {
                        endpoint: "fake".into(),
                        label: "fake".into(),
                        rate: 44_100,
                        mix_sample_rate: None,
                    },
                    &render_source,
                    |_| {
                        feed::Source::new(
                            request,
                            Arc::new(AudioDiagnostics::new(Instant::now())),
                            |out| out.fill(0.0),
                        )
                    },
                    |_, target, _, _| {
                        Ok((
                            Box::new(DropSignal(dropped.clone())) as PhysicalStream,
                            OpenedFormat::shared(
                                target.rate,
                                target.endpoint.clone(),
                                target.label.clone(),
                            ),
                        ))
                    },
                )
            },
        )),
        Box::new(move || {
            crate::video::audio::revoke_candidate_buffer(&source);
        }),
    );
    assert!(matches!(request.begin(true), OutputState::Ready { .. }));
    request.close();
    stopped.recv_timeout(Duration::from_secs(2)).unwrap();
}

#[test]
fn shared_standby_releases_player_source_and_request_and_service() {
    let h = Harness::new();
    let worker = h.service.worker_for_test.lock().unwrap().take().unwrap();
    let weak_service = Arc::downgrade(&h.service);
    let a = h.arm("a", false, 0.25);
    a.begin();
    let dev = h.devices()[0].clone();
    dev.expect_audio(0.25);
    a.close();
    h.barrier();
    assert!(a.source.upgrade().is_none());
    assert!(a.diagnostics.upgrade().is_none());
    let weak_request = Arc::downgrade(&a.request);
    drop(a);
    assert!(weak_request.upgrade().is_none());
    dev.expect_audio(0.0);
    assert_eq!(dev.stops(), 0);
    drop(h);
    worker.join().unwrap();
    assert!(weak_service.upgrade().is_none());
    assert_eq!(dev.stops(), 1);
}

#[test]
fn exclusive_render_exit_retires_before_slow_teardown_and_next_open() {
    for (panic_exit, standby) in [(false, false), (true, false), (false, true), (true, true)] {
        let h = Harness::new();
        let a = h.arm("a", true, 0.25);
        a.begin();
        if standby {
            a.close();
            h.barrier();
        }
        let old = h.devices()[0].clone();
        let old_feed = old.feed.upgrade().unwrap();
        let (retired_tx, retired_rx) = crossbeam_channel::bounded(1);
        let (resume_tx, resume_rx) = crossbeam_channel::bounded(1);
        let (cleanup_tx, cleanup_rx) = crossbeam_channel::bounded(1);
        let (dropping_tx, dropping_rx) = crossbeam_channel::bounded(1);
        *old.before_drop.lock().unwrap() = Some(Box::new(move || {
            dropping_tx.send(()).unwrap();
            cleanup_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }));
        let renderer = std::thread::spawn(move || {
            let mut retired = None;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                exclusive::retire_after_render(
                    || {
                        let origin = Instant::now();
                        let step = std::cell::Cell::new(0);
                        let full_timeout = Duration::from_millis(220);
                        exclusive::render_loop(
                            100,
                            full_timeout,
                            exclusive::startup_deadline(full_timeout, Duration::from_millis(80)),
                            || Ok(0),
                            |frames| {
                                let mut samples = vec![0.0; frames as usize * 2];
                                feed::Feed::written(old_feed.render(&mut samples), frames);
                                Ok(())
                            },
                            || Ok(origin),
                            |_| {},
                            || Ok(()),
                            || {
                                step.set(step.get() + 1);
                                // Finish startup before injecting the render failure.
                                if step.get() <= 2 {
                                    return Ok(exclusive::Wake::Audio);
                                }
                                if panic_exit {
                                    panic!("render panic");
                                }
                                Err("render failed")
                            },
                            || origin + Duration::from_millis(step.get() * 10),
                            |_| "unexpected startup timeout",
                            || "unexpected full timeout",
                        )
                    },
                    || retired = Some(old_feed.end()),
                )
            }));
            assert!(result.is_err() || result.unwrap().is_err());
            retired_tx.send(()).unwrap();
            resume_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            retired
                .unwrap()
                .notify_lost("old renderer failed".into(), 2);
            cleanup_tx.send(()).unwrap();
        });
        retired_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(old.feed.upgrade().unwrap().ended());
        let b = h.arm("a", true, 0.5);
        b.enqueue();
        // The FIFO must remove/join the old physical output, not attach B to it.
        dropping_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(h.attempts().len(), 1);
        assert_eq!(b.request.state(), OutputState::Pending);
        if !standby {
            assert!(a.request.ready());
        }
        resume_tx.send(()).unwrap();
        b.wait_ready();
        renderer.join().unwrap();
        h.barrier();
        assert_eq!(old.stops(), 1);
        assert_eq!(h.devices().len(), 2);
        h.devices()[1].expect_audio(0.5);
        assert!(b.request.ready());
        assert_eq!(b.revokes.load(Ordering::SeqCst), 0);
        assert!(b.request.take_notice().is_none());
        if standby {
            assert_eq!(a.request.state(), OutputState::Closed);
        } else {
            assert!(
                matches!(a.request.state(), OutputState::Lost(OutputFailure::DeviceLost(ref error)) if error == "old renderer failed")
            );
            assert_eq!(a.revokes.load(Ordering::SeqCst), 1);
        }
    }
}

#[test]
fn candidate_expiring_during_cleanup_is_not_reused() {
    let h = Harness::new();
    let a = h.arm("a", false, 0.25);
    let b = h.arm("a", false, 0.5);
    a.begin();
    b.begin();
    a.close();
    h.barrier();
    h.advance(STEP);
    b.close();
    h.barrier();
    let devices = h.devices();
    let time = h.time.clone();
    *devices[0].before_drop.lock().unwrap() = Some(Box::new(move || time.advance(STEP)));
    let time = h.time.clone();
    let c = h.arm_with(
        "a",
        false,
        0.75,
        Options {
            before_select: Some(Box::new(move || time.advance(STANDBY - STEP))),
            ..Default::default()
        },
    );
    c.begin();
    h.barrier();
    assert_eq!(h.devices().len(), 3);
    assert_eq!(devices[0].stops(), 1);
    assert_eq!(devices[1].stops(), 1);
    h.devices()[2].expect_audio(0.75);
}

#[test]
fn reused_output_expires_from_second_close_not_first_close() {
    for exclusive in [false, true] {
        let standby = Duration::from_secs(3);
        let two_seconds = Duration::from_secs(2);
        let h = Harness::with_standby(96_000, standby);
        let a = h.arm("a", exclusive, 0.25);
        a.begin();
        a.close();
        h.barrier();
        let device = h.devices()[0].clone();
        h.advance(two_seconds);
        let b = h.arm("a", exclusive, 0.5);
        b.begin();
        assert_eq!(h.devices().len(), 1);
        h.advance(two_seconds);
        assert_eq!(device.stops(), 0);
        device.expect_audio(0.5);
        b.close();
        h.barrier();
        h.advance(standby - Duration::from_millis(1));
        assert_eq!(device.stops(), 0);
        device.expect_audio(0.0);
        h.advance(Duration::from_millis(1));
        assert_eq!(device.stops(), 1);
    }
}

#[test]
fn shared_sibling_continues_when_other_shared_output_expires() {
    let h = Harness::new();
    let a = h.arm("a", false, 0.25);
    let b = h.arm("a", false, 0.5);
    a.begin();
    b.begin();
    let devices = h.devices();
    devices[1].expect_audio(0.5);
    a.close();
    h.barrier();
    devices[0].expect_audio(0.0);
    devices[1].expect_audio(0.5);
    h.advance(STANDBY);
    assert_eq!(devices[0].stops(), 1);
    assert_eq!(devices[1].stops(), 0);
    devices[1].expect_audio(0.5);
    assert!(b.request.ready());
    assert_eq!(b.revokes.load(Ordering::SeqCst), 0);
}

fn event_capture(h: &Harness) -> EventCapture {
    let capture = Arc::new(Mutex::new(Vec::new()));
    h.service
        .tx
        .send(Command::CaptureEvents(capture.clone()))
        .unwrap();
    h.barrier();
    capture
}
fn event_id(event: &CapturedEvent, name: &str) -> Option<u64> {
    event.field(name).and_then(serde_json::Value::as_u64)
}
fn request_events<'a>(
    events: &'a [CapturedEvent],
    name: &str,
    request: u64,
) -> Vec<&'a CapturedEvent> {
    events
        .iter()
        .filter(|event| event.name == name && event_id(event, "request_id") == Some(request))
        .collect()
}
#[test]
fn physical_and_request_ids_match_new_reused_and_fallback_outputs() {
    for (exclusive, fallback) in [(false, false), (true, false), (true, true)] {
        let h = Harness::new();
        let captured = event_capture(&h);
        let a = h.arm_with(
            "a",
            exclusive,
            0.25,
            Options {
                fail_exclusive: fallback,
                ..Default::default()
            },
        );
        let a_id = a.request.id();
        {
            let diag = a.diagnostics.upgrade().unwrap();
            assert_eq!(diag.request_id(), Some(a_id));
            assert_eq!(diag.stream_id(), None);
        }
        a.begin();
        let device = h.devices()[0].clone();
        assert_ne!(device.id, a_id);
        {
            let diag = a.diagnostics.upgrade().unwrap();
            assert_eq!(diag.stream_id(), Some(device.id));
            assert_eq!(diag.request_id(), Some(a_id));
        }
        a.close();
        h.barrier();
        let b = h.arm("a", exclusive, 0.5);
        let b_id = b.request.id();
        assert_eq!(b.diagnostics.upgrade().unwrap().stream_id(), None);
        b.begin();
        h.barrier();
        assert_eq!(h.devices().len(), 1);
        {
            let diag = b.diagnostics.upgrade().unwrap();
            assert_eq!(diag.stream_id(), Some(device.id));
            assert_eq!(diag.request_id(), Some(b_id));
        }
        b.close();
        h.barrier();
        h.advance(STANDBY);
        let events = captured.lock().unwrap();
        for (request, reused) in [(a_id, false), (b_id, true)] {
            for name in ["device_format", "output_ready"] {
                let records = request_events(&events, name, request);
                assert_eq!(records.len(), 1, "{name}: {events:?}");
                assert_eq!(event_id(records[0], "stream_id"), Some(device.id));
                assert_eq!(
                    records[0].field("reused"),
                    Some(&serde_json::Value::Bool(reused))
                );
            }
            let records = request_events(&events, "output_source_end", request);
            assert_eq!(records.len(), 1);
            assert_eq!(event_id(records[0], "stream_id"), Some(device.id));
        }
        let reused = request_events(&events, "output_standby_end", a_id);
        assert_eq!(reused.len(), 1);
        assert_eq!(event_id(reused[0], "stream_id"), Some(device.id));
        assert_eq!(event_id(reused[0], "previous_request_id"), Some(a_id));
        assert_eq!(event_id(reused[0], "next_request_id"), Some(b_id));
        assert_eq!(
            reused[0]
                .field("outcome")
                .and_then(serde_json::Value::as_str),
            Some("reused")
        );
        let expired = request_events(&events, "output_standby_end", b_id);
        assert_eq!(expired.len(), 1);
        assert_eq!(event_id(expired[0], "stream_id"), Some(device.id));
        assert_eq!(event_id(expired[0], "previous_request_id"), Some(b_id));
        assert_eq!(
            expired[0].field("next_request_id"),
            Some(&serde_json::Value::Null)
        );
        assert_eq!(
            expired[0]
                .field("outcome")
                .and_then(serde_json::Value::as_str),
            Some("expired")
        );
        let ends: Vec<_> = events
            .iter()
            .filter(|event| event.name == "stream_end")
            .collect();
        assert_eq!(ends.len(), if fallback { 3 } else { 1 });
        let end = ends.last().unwrap();
        assert_eq!(event_id(end, "stream_id"), Some(device.id));
        assert_eq!(event_id(end, "opened_request_id"), Some(a_id));
        assert!(end.field("request_id").is_none());
    }
}
