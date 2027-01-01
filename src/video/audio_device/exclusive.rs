//! Format negotiation and conversion shared by the native renderer and fake tests.
use super::*;
use connection::OpenError;
fn scoped_result<G, T, E: std::fmt::Display>(
    guard: G,
    body: impl FnOnce() -> Result<T, OpenError<E>>,
) -> Result<T, OpenError> {
    let result = body().map_err(|error| error.map_reason(|reason| reason.to_string()));
    drop(guard);
    result
}
fn support_result(code: i32) -> Result<bool, i32> {
    match code {
        0 => Ok(true),
        1 => Ok(false),
        code if code == 0x88890008u32 as i32 => Ok(false),
        code => Err(code),
    }
}
fn try_choose_format<E>(
    mut probe: impl FnMut(Candidate) -> Result<bool, E>,
) -> Result<Option<Candidate>, E> {
    let mut error = None;
    let chosen = choose_format(|candidate| {
        if error.is_some() {
            return false;
        }
        match probe(candidate) {
            Ok(supported) => supported,
            Err(e) => {
                error = Some(e);
                false
            }
        }
    });
    match error {
        Some(error) => Err(error),
        None => Ok(chosen),
    }
}
fn active_device(state: u32) -> bool {
    state == 1
}
struct PhysicalStart {
    request_id: u64,
    stream_id: u64,
    started: bool,
}
impl PhysicalStart {
    fn new(request_id: u64, stream_id: u64) -> Self {
        Self {
            request_id,
            stream_id,
            started: false,
        }
    }
    fn record(&mut self, fields: &[(&str, mimageviewer_safe_log::SafeValue)]) {
        self.started = true;
        super::event("stream_open", self.request_id, fields);
    }
}
impl Drop for PhysicalStart {
    fn drop(&mut self) {
        if self.started {
            super::physical_end_event(
                "stream_end",
                self.request_id,
                self.stream_id,
                &[("backend", crate::perf_value!("WasapiExclusive"))],
            );
        }
    }
}

// Retire the feed before the render scope releases its device resources, including
// when the renderer unwinds. The caller owns the detached source until teardown ends.
pub(super) fn retire_after_render<T, E>(
    render: impl FnOnce() -> Result<T, E>,
    retire: impl FnOnce(),
) -> Result<T, E> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(render));
    retire();
    match result {
        Ok(result) => result,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

// The reply sender belongs to the opening attempt until the device consumes a whole
// buffer after its first consumption.
// Once used, subsequent render failures belong to the output-loss callback.
struct OpenReply(Option<Sender<Result<OpenedFormat, OpenError>>>);
impl OpenReply {
    fn ready(&mut self, format: OpenedFormat) {
        let reply = self.0.take().expect("exclusive Ready sent twice");
        let _ = reply.send(Ok(format));
    }
    fn failed(self, error: OpenError, lost: impl FnOnce(String)) {
        if let Some(reply) = self.0 {
            let _ = reply.send(Err(error));
        } else {
            lost(error.into_reason());
        }
    }
}
fn render_bytes(samples: &[f32], converter: &mut Converter, encoding: Encoding, out: &mut [u8]) {
    if samples.iter().all(|sample| *sample == 0.0) {
        out.fill(0);
    } else {
        converter.write(samples, encoding, out);
    }
}
fn render_to_device<T, E, R>(
    render: impl FnOnce(&mut [f32]) -> R,
    samples: &mut [f32],
    device: impl FnOnce(&[f32]) -> Result<T, E>,
) -> Result<(T, R), E> {
    // Finish source locks and clock updates before acquiring the device buffer.
    let rendered = render(samples);
    device(samples).map(|result| (result, rendered))
}
fn optional_mmcss<T, E>(result: Result<T, E>, failed: impl FnOnce(E)) -> Option<T> {
    match result {
        Ok(guard) => Some(guard),
        Err(error) => {
            failed(error);
            None
        }
    }
}
#[cfg(windows)]
mod native;
#[cfg(windows)]
// The production callers of the query are `cfg(not(test))`; tests use fakes.
#[cfg_attr(test, allow(unused_imports))]
pub(in crate::video) use native::{device_info, open};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Float,
    Int32,
    Int24In32,
    Int24,
    Int16,
}
impl Encoding {
    pub fn bytes(self) -> usize {
        match self {
            Self::Float | Self::Int32 | Self::Int24In32 => 4,
            Self::Int24 => 3,
            Self::Int16 => 2,
        }
    }
    pub fn sample_encoding(self) -> SampleEncoding {
        match self {
            Self::Float => SampleEncoding::Float32,
            _ => SampleEncoding::Pcm {
                container_bits: (self.bytes() * 8) as u16,
                valid_bits: match self {
                    Self::Int24In32 => 24,
                    _ => (self.bytes() * 8) as u16,
                },
            },
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub encoding: Encoding,
    pub extensible: bool,
}
pub fn choose_format(mut supported: impl FnMut(Candidate) -> bool) -> Option<Candidate> {
    for encoding in [
        Encoding::Float,
        Encoding::Int32,
        Encoding::Int24In32,
        Encoding::Int24,
        Encoding::Int16,
    ] {
        let ext = Candidate {
            encoding,
            extensible: true,
        };
        if supported(ext) {
            return Some(ext);
        }
        if matches!(
            encoding,
            Encoding::Int32 | Encoding::Int24 | Encoding::Int16
        ) {
            let plain = Candidate {
                encoding,
                extensible: false,
            };
            if supported(plain) {
                return Some(plain);
            }
        }
    }
    None
}
/// Initialize exactly once: timer-driven exclusive uses distinct buffer and period values.
fn initialize_polled<E>(
    period: i64,
    initialize: impl FnOnce(i64, i64) -> Result<(), E>,
) -> Result<(), E> {
    initialize(period.saturating_mul(4), period)
}

pub enum Wake {
    Audio,
    Stop,
}

const START_TIMEOUT_REASON: &str = "audio device did not start";

/// Measured from `Start`: one pause up to the stall limit still leaves room for a whole
/// buffer after the ignored first consumption.
pub(in crate::video) fn startup_deadline(
    full_timeout: Duration,
    buffer_duration: Duration,
) -> Duration {
    full_timeout + buffer_duration * 2
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::video) struct StartupProgress {
    first_consumption: Option<Duration>,
    first_frames: u64,
    elapsed: Duration,
    consumed_frames: u64,
    longest_gap: Duration,
}

/// The same loop drives WASAPI and deterministic fake devices. `now` is Instant-based in
/// production; injecting it lets tests advance device time without sleeping.
pub(in crate::video) fn render_loop<E>(
    frames: u32,
    full_timeout: Duration,
    startup_deadline: Duration,
    mut padding: impl FnMut() -> Result<u32, E>,
    mut write: impl FnMut(u32) -> Result<(), E>,
    start: impl FnOnce() -> Result<Instant, E>,
    started: impl FnOnce(StartupProgress),
    mut arm: impl FnMut() -> Result<(), E>,
    mut wait: impl FnMut() -> Result<Wake, E>,
    mut now: impl FnMut() -> Instant,
    startup_timeout: impl FnOnce(StartupProgress) -> E,
    stalled: impl Fn() -> E,
) -> Result<(), E> {
    write(frames)?;
    arm()?; // A timer failure here is an open failure, before Start/Ready.
    let start_time = start()?;
    let mut progress = StartupProgress {
        first_consumption: None,
        first_frames: 0,
        elapsed: Duration::ZERO,
        consumed_frames: 0,
        longest_gap: Duration::ZERO,
    };
    let mut last_consumption = Duration::ZERO;
    // The first positive observation may reflect an immediate driver handoff.
    // Subsequent consumption must reach a whole buffer within the original deadline.
    let mut last_write = loop {
        match wait()? {
            Wake::Stop => return Ok(()),
            Wake::Audio => {
                let available = frames.saturating_sub(padding()?);
                progress.elapsed = now().saturating_duration_since(start_time);
                // A late poll measures the trailing gap only up to the deadline.
                progress.longest_gap = progress.longest_gap.max(
                    progress
                        .elapsed
                        .min(startup_deadline)
                        .saturating_sub(last_consumption),
                );
                if available > 0 {
                    if progress.first_consumption.is_none() {
                        progress.first_consumption = Some(progress.elapsed);
                        progress.first_frames = u64::from(available);
                    }
                    progress.consumed_frames += u64::from(available);
                    last_consumption = progress.elapsed;
                }
                let complete =
                    progress.consumed_frames - progress.first_frames >= u64::from(frames);
                if progress.elapsed > startup_deadline
                    || (!complete && progress.elapsed >= startup_deadline)
                {
                    return Err(startup_timeout(progress));
                }
                if available > 0 {
                    write(available)?;
                    if complete {
                        let last_write = now();
                        started(progress);
                        arm()?;
                        break last_write;
                    }
                }
                arm()?;
            }
        }
    };
    loop {
        match wait()? {
            Wake::Stop => return Ok(()),
            Wake::Audio => {
                let available = frames.saturating_sub(padding()?);
                if available > 0 {
                    write(available)?;
                    last_write = now();
                } else if now().saturating_duration_since(last_write) > full_timeout {
                    return Err(stalled());
                }
                arm()?;
            }
        }
    }
}
pub struct Converter(u32);
impl Default for Converter {
    fn default() -> Self {
        Self(0x6d49_5634)
    }
}
impl Converter {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f64 / (u32::MAX as f64 + 1.0)
    }
    pub fn write(&mut self, samples: &[f32], encoding: Encoding, out: &mut [u8]) {
        assert_eq!(out.len(), samples.len() * encoding.bytes());
        for (sample, bytes) in samples.iter().zip(out.chunks_exact_mut(encoding.bytes())) {
            let sample = if sample.is_nan() {
                0.0
            } else {
                sample.clamp(-1.0, 1.0) as f64
            };
            match encoding {
                Encoding::Float => bytes.copy_from_slice(&(sample as f32).to_le_bytes()),
                Encoding::Int16 => {
                    let dither = self.uniform() - self.uniform();
                    bytes.copy_from_slice(
                        &((sample * 32768.0 + dither).round().clamp(-32768.0, 32767.0) as i16)
                            .to_le_bytes(),
                    );
                }
                Encoding::Int32 => bytes.copy_from_slice(
                    &((sample * 2147483648.0)
                        .round()
                        .clamp(i32::MIN as f64, i32::MAX as f64) as i32)
                        .to_le_bytes(),
                ),
                Encoding::Int24 | Encoding::Int24In32 => {
                    let value = (sample * 8388608.0).round().clamp(-8388608.0, 8388607.0) as i32;
                    if encoding == Encoding::Int24 {
                        bytes.copy_from_slice(&value.to_le_bytes()[..3]);
                    } else {
                        bytes.copy_from_slice(&(value << 8).to_le_bytes());
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn format_probe_distinguishes_exact_support_unsupported_and_fatal_errors() {
        assert_eq!(support_result(0), Ok(true));
        assert_eq!(support_result(1), Ok(false));
        assert_eq!(support_result(0x88890008u32 as i32), Ok(false));
        let mut calls = 0;
        assert_eq!(
            try_choose_format(|_| {
                calls += 1;
                Err::<bool, _>(0x88890004u32 as i32)
            }),
            Err(0x88890004u32 as i32)
        );
        assert_eq!(calls, 1);
        let mut calls = 0;
        assert!(
            try_choose_format::<()>(|_| {
                calls += 1;
                Ok(calls == 3)
            })
            .unwrap()
            .is_some()
        );
        assert_eq!(calls, 3);
    }
    #[test]
    fn render_to_device_silence_is_zero_and_preserves_dither_seed() {
        let mut converter = Converter::default();
        let seed = converter.0;
        let mut samples = [0.5; 16];
        let mut bytes = [255; 32];
        for _ in 0..4 {
            render_to_device(
                |out| out.fill(0.0),
                &mut samples,
                |samples| {
                    render_bytes(samples, &mut converter, Encoding::Int16, &mut bytes);
                    Ok::<_, ()>(())
                },
            )
            .unwrap();
            assert_eq!(bytes, [0; 32]);
            assert_eq!(converter.0, seed);
        }
        render_to_device(
            |out| out.fill(0.25),
            &mut samples,
            |samples| {
                render_bytes(samples, &mut converter, Encoding::Int16, &mut bytes);
                Ok::<_, ()>(())
            },
        )
        .unwrap();
        assert_ne!(converter.0, seed);
        assert_ne!(bytes, [0; 32]);
    }
    #[test]
    fn render_precedes_device_acquisition_and_panic_never_acquires() {
        use std::cell::{Cell, RefCell};
        let events = RefCell::new(Vec::new());
        let mut samples = [0.0; 2];
        let mut converter = Converter::default();
        render_to_device(
            |out| {
                events.borrow_mut().push("render");
                out.fill(0.25);
            },
            &mut samples,
            |samples| {
                events.borrow_mut().push("GetBuffer");
                assert_eq!(samples, &[0.25; 2]);
                render_bytes(samples, &mut converter, Encoding::Int16, &mut [0; 4]);
                events.borrow_mut().push("convert");
                events.borrow_mut().push("ReleaseBuffer");
                Ok::<_, ()>(())
            },
        )
        .unwrap();
        assert_eq!(
            *events.borrow(),
            vec!["render", "GetBuffer", "convert", "ReleaseBuffer"]
        );
        let acquired = Cell::new(false);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: Result<((), ()), ()> = render_to_device(
                |_| panic!("render failed"),
                &mut samples,
                |_| {
                    acquired.set(true);
                    Ok(())
                },
            );
        }));
        assert!(result.is_err());
        assert!(!acquired.get());
    }
    #[test]
    fn only_active_endpoint_can_supply_exclusive_default_rate() {
        assert!(active_device(1));
        for state in [0, 2, 4, 8] {
            assert!(!active_device(state));
        }
    }
    #[test]
    fn unopened_stream_has_no_end_event() {
        let (_, events) = super::super::capture_events_for_test(|| {
            drop(PhysicalStart::new(1, 1));
        });
        assert!(events.is_empty());
    }
    #[test]
    fn error_is_formatted_and_dropped_before_scope_and_loss_notification() {
        use std::cell::RefCell;
        let events = RefCell::new(Vec::new());
        struct Guard<'a>(&'a RefCell<Vec<&'static str>>);
        impl Drop for Guard<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().push("uninitialize");
            }
        }
        struct Error<'a>(&'a RefCell<Vec<&'static str>>);
        impl std::fmt::Display for Error<'_> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.borrow_mut().push("format");
                write!(f, "failure")
            }
        }
        impl Drop for Error<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().push("error drop");
            }
        }
        for not_started in [false, true] {
            events.borrow_mut().clear();
            let result = scoped_result(Guard(&events), || {
                if not_started {
                    return Err(OpenError::NotStarted(Error(&events)));
                }
                // An ordinary API failure converted by `?` must not reopen the device.
                Err::<(), _>(Error(&events))?;
                Ok(())
            });
            match result.unwrap_err() {
                OpenError::NotStarted(reason) if not_started => assert_eq!(reason, "failure"),
                OpenError::Failed(reason) if !not_started => assert_eq!(reason, "failure"),
                other => panic!("wrong failure kind: {other:?}"),
            }
            events.borrow_mut().push("lost");
            assert_eq!(
                *events.borrow(),
                vec!["format", "error drop", "uninitialize", "lost"]
            );
        }
    }
    #[test]
    fn mmcss_failure_logs_once_and_keeps_registration_optional() {
        let failures = std::cell::RefCell::new(Vec::new());
        assert_eq!(
            optional_mmcss(Ok::<_, &str>(7), |_| panic!("registration succeeded")),
            Some(7)
        );
        assert_eq!(
            optional_mmcss::<u32, _>(Err("denied"), |error| failures.borrow_mut().push(error)),
            None
        );
        assert_eq!(*failures.borrow(), vec!["denied"]);
    }
    #[test]
    fn format_order_and_plain_pcm_fallback() {
        let mut tried = Vec::new();
        let result = choose_format(|c| {
            tried.push(c);
            c.encoding == Encoding::Int24 && !c.extensible
        })
        .unwrap();
        assert_eq!(
            result,
            Candidate {
                encoding: Encoding::Int24,
                extensible: false
            }
        );
        assert_eq!(
            tried.iter().map(|c| c.encoding).collect::<Vec<_>>(),
            vec![
                Encoding::Float,
                Encoding::Int32,
                Encoding::Int32,
                Encoding::Int24In32,
                Encoding::Int24,
                Encoding::Int24
            ]
        );
        assert!(choose_format(|_| false).is_none());
    }
    #[test]
    fn every_supported_candidate_is_selected_in_exact_order() {
        let mut all = Vec::new();
        assert!(
            choose_format(|candidate| {
                all.push(candidate);
                false
            })
            .is_none()
        );
        assert_eq!(all.len(), 8);
        for (index, expected) in all.iter().copied().enumerate() {
            let mut tried = Vec::new();
            assert_eq!(
                choose_format(|candidate| {
                    tried.push(candidate);
                    candidate == expected
                }),
                Some(expected)
            );
            assert_eq!(tried, all[..=index]);
        }
        assert_eq!(choose_format(|_| true).unwrap().encoding, Encoding::Float);
    }
    #[test]
    fn packed_left_aligned_and_clamped_pcm_values() {
        let input = [-2.0, 0.0, 2.0];
        let mut converter = Converter::default();
        let mut bytes = [0; 9];
        converter.write(&input, Encoding::Int24, &mut bytes);
        assert_eq!(bytes, [0, 0, 128, 0, 0, 0, 255, 255, 127]);
        let mut bytes = [0; 12];
        converter.write(&input, Encoding::Int24In32, &mut bytes);
        assert_eq!(bytes, [0, 0, 0, 128, 0, 0, 0, 0, 0, 255, 255, 127]);
        converter.write(&input, Encoding::Int32, &mut bytes);
        assert_eq!(bytes, [0, 0, 0, 128, 0, 0, 0, 0, 255, 255, 255, 127]);
    }
    #[test]
    fn int16_dither_is_reproducible_and_other_formats_do_not_advance_seed() {
        let input = vec![0.0; 1024];
        let mut a = vec![0; 2048];
        let mut b = a.clone();
        Converter::default().write(&input, Encoding::Int16, &mut a);
        Converter::default().write(&input, Encoding::Int16, &mut b);
        assert_eq!(a, b);
        assert!(a.iter().any(|b| *b != 0));
        let mut c = Converter::default();
        let seed = c.0;
        for encoding in [
            Encoding::Float,
            Encoding::Int32,
            Encoding::Int24In32,
            Encoding::Int24,
        ] {
            c.write(&[0.5], encoding, &mut vec![0; encoding.bytes()]);
            assert_eq!(c.0, seed);
        }
    }
    #[test]
    fn seeded_int16_matches_values_and_float_clamps_infinities() {
        let mut bytes = [0; 16];
        Converter::default().write(
            &[-2.0, 0.0, 0.5, 2.0, 0.0, 0.0, 0.0, 0.0],
            Encoding::Int16,
            &mut bytes,
        );
        assert_eq!(
            bytes
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
            vec![-32768, 1, 16385, 32767, 0, 0, -1, 0]
        );
        let mut bytes = [0; 12];
        Converter::default().write(
            &[f32::NEG_INFINITY, f32::INFINITY, f32::NAN],
            Encoding::Float,
            &mut bytes,
        );
        assert_eq!(
            bytes
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>(),
            vec![-1.0, 1.0, 0.0]
        );
    }
    #[test]
    fn polled_initialize_uses_four_period_buffer_and_never_retries_not_aligned() {
        let calls = std::cell::RefCell::new(Vec::new());
        for result in [Ok(()), Err("NOT_ALIGNED"), Err("other")] {
            assert_eq!(
                initialize_polled(100_000, |buffer, period| {
                    calls.borrow_mut().push((buffer, period));
                    result
                }),
                result
            );
        }
        assert_eq!(*calls.borrow(), vec![(400_000, 100_000); 3]);
    }

    #[test]
    fn polled_device_refills_only_consumed_frames_with_jitter_and_never_empties() {
        use std::cell::Cell;
        for quantum in [512u32, 441] {
            let start = Instant::now();
            let elapsed = Cell::new(0u64);
            let queued = Cell::new(0u32);
            let consumed = Cell::new(0u64);
            let written = Cell::new(0u64);
            let wakes = Cell::new(0usize);
            let started = Cell::new(false);
            let write_lengths = std::cell::RefCell::new(std::collections::BTreeSet::new());
            let full_timeout = Duration::from_millis(220);
            render_loop(
                1764,
                full_timeout,
                startup_deadline(full_timeout, Duration::from_millis(40)),
                || Ok::<_, &str>(queued.get()),
                |frames| {
                    assert!(frames > 0);
                    if !started.get() {
                        assert_eq!(frames, 1764);
                    }
                    if started.get() {
                        write_lengths.borrow_mut().insert(frames);
                    }
                    queued.set(queued.get() + frames);
                    written.set(written.get() + frames as u64);
                    Ok(())
                },
                || {
                    assert_eq!(queued.get(), 1764);
                    started.set(true);
                    Ok(start)
                },
                |progress| assert!(progress.consumed_frames - progress.first_frames >= 1764),
                || Ok(()),
                || {
                    let n = wakes.get();
                    if n == 10_000 {
                        return Ok(Wake::Stop);
                    }
                    // Include 15..25ms wakes that consume multiple device quanta, within the 40ms buffer.
                    let ns = elapsed.get() + [3, 7, 20, 5, 25, 4, 6, 15, 5, 10][n % 10] * 1_000_000;
                    elapsed.set(ns);
                    let target = (ns * 44_100 / 1_000_000_000 / quantum as u64) * quantum as u64;
                    let take = (target - consumed.get()) as u32;
                    assert!(queued.get() > take, "device ran empty at wake {n}");
                    queued.set(queued.get() - take);
                    consumed.set(target);
                    wakes.set(n + 1);
                    Ok(Wake::Audio)
                },
                || start + Duration::from_nanos(elapsed.get()),
                |_| "startup timeout",
                || "full timeout",
            )
            .unwrap();
            // Exclude the initial prefill, which is still queued when stopped.
            assert_eq!(written.get() - 1764, consumed.get());
            assert!(write_lengths.borrow().contains(&quantum));
            assert!(
                write_lengths.borrow().contains(&(quantum * 2)),
                "lengths={:?}",
                write_lengths.borrow()
            );
            assert_eq!(elapsed.get(), 100_000_000_000);
            assert_eq!(queued.get(), 1764);
        }
    }

    #[test]
    fn startup_deadline_includes_two_device_buffers() {
        for (period_ms, buffer_ms, expected_ms) in
            [(10, 80, 380), (20, 80, 400), (10, 300, 820), (20, 300, 840)]
        {
            assert_eq!(
                startup_deadline(
                    Duration::from_millis(period_ms * 2 + 200),
                    Duration::from_millis(buffer_ms),
                ),
                Duration::from_millis(expected_ms)
            );
        }
    }

    fn fake_startup(
        period_ms: u64,
        schedule: &[(u64, u32)],
        started: impl FnOnce(StartupProgress),
        timeout: impl FnOnce(StartupProgress) -> &'static str,
    ) -> Result<(), &'static str> {
        use std::cell::Cell;
        let start = Instant::now();
        let step = Cell::new(0usize);
        let writes = Cell::new(0);
        let full_timeout = Duration::from_millis(period_ms * 2 + 200);
        // The fake 100-frame buffer represents 80 ms of audio.
        render_loop(
            100,
            full_timeout,
            startup_deadline(full_timeout, Duration::from_millis(80)),
            || Ok(100 - schedule[step.get() - 1].1),
            |frames| {
                if step.get() == 0 {
                    assert_eq!(frames, 100);
                } else {
                    assert_eq!(frames, schedule[step.get() - 1].1);
                    assert!(frames > 0);
                }
                writes.set(writes.get() + 1);
                Ok(())
            },
            || {
                assert_eq!(writes.get(), 1);
                Ok(start)
            },
            started,
            || Ok(()),
            || {
                if step.get() == schedule.len() {
                    return Ok(Wake::Stop);
                }
                step.set(step.get() + 1);
                Ok(Wake::Audio)
            },
            || start + Duration::from_millis(schedule[step.get() - 1].0),
            timeout,
            || "full timeout",
        )
    }

    #[test]
    fn polled_startup_prefill_does_not_count_as_consumption() {
        assert_eq!(
            fake_startup(
                10,
                &[(10, 0), (221, 0), (379, 0)],
                |_| panic!("prefill is not device consumption"),
                |_| panic!("deadline has not arrived"),
            ),
            Ok(())
        );
    }

    #[test]
    fn polled_startup_first_full_consumption_followed_by_stall_times_out() {
        for final_poll_ms in [380, 381] {
            let mut timed_out = None;
            assert_eq!(
                fake_startup(
                    10,
                    &[(5, 100), (225, 0), (226, 0), (379, 0), (final_poll_ms, 0)],
                    |_| panic!("initial full consumption does not establish startup"),
                    |progress| {
                        timed_out = Some(progress);
                        "startup timeout"
                    },
                ),
                Err("startup timeout")
            );
            assert_eq!(
                timed_out,
                Some(StartupProgress {
                    first_consumption: Some(Duration::from_millis(5)),
                    first_frames: 100,
                    elapsed: Duration::from_millis(final_poll_ms),
                    consumed_frames: 100,
                    longest_gap: Duration::from_millis(375),
                })
            );
        }
    }

    #[test]
    fn polled_startup_first_full_consumption_can_pause_past_stall_limit_then_resume() {
        for (period_ms, pause_ms) in [(10, 220), (20, 240), (10, 300)] {
            let first_ms = period_ms / 2;
            let resume_ms = first_ms + pause_ms;
            let mut ready = None;
            assert_eq!(
                fake_startup(
                    period_ms,
                    &[
                        (first_ms, 100),
                        (resume_ms - 1, 0),
                        (resume_ms, 25),
                        (resume_ms + 20, 25),
                        (resume_ms + 40, 25),
                        (resume_ms + 60, 25),
                    ],
                    |progress| ready = Some(progress),
                    |_| panic!("device started within startup deadline"),
                ),
                Ok(())
            );
            assert_eq!(
                ready,
                Some(StartupProgress {
                    first_consumption: Some(Duration::from_millis(first_ms)),
                    first_frames: 100,
                    elapsed: Duration::from_millis(resume_ms + 60),
                    consumed_frames: 200,
                    longest_gap: Duration::from_millis(pause_ms),
                })
            );
        }
    }

    #[test]
    fn polled_startup_accepts_delayed_first_consumption() {
        for (period_ms, delay_ms) in [(10, 220), (20, 240), (10, 300)] {
            let mut ready = None;
            assert_eq!(
                fake_startup(
                    period_ms,
                    &[
                        (delay_ms - 1, 0),
                        (delay_ms, 25),
                        (delay_ms + 20, 25),
                        (delay_ms + 40, 25),
                        (delay_ms + 60, 25),
                        (delay_ms + 80, 25),
                    ],
                    |progress| ready = Some(progress),
                    |_| panic!("device started within startup deadline"),
                ),
                Ok(())
            );
            assert_eq!(
                ready,
                Some(StartupProgress {
                    first_consumption: Some(Duration::from_millis(delay_ms)),
                    first_frames: 25,
                    elapsed: Duration::from_millis(delay_ms + 80),
                    consumed_frames: 125,
                    longest_gap: Duration::from_millis(delay_ms),
                })
            );
        }
    }

    #[test]
    fn polled_startup_waits_for_whole_buffer_after_initial_partial_consumption() {
        for (period_ms, pause_ms) in [(10, 220), (20, 240), (10, 300)] {
            let first_ms = period_ms / 2;
            let resume_ms = first_ms + pause_ms;
            let mut ready = None;
            assert_eq!(
                fake_startup(
                    period_ms,
                    &[
                        (first_ms, 10),
                        (resume_ms - 1, 0),
                        (resume_ms, 25),
                        (resume_ms + 20, 25),
                        (resume_ms + 40, 25),
                        (resume_ms + 60, 15),
                        (resume_ms + 65, 10),
                    ],
                    |progress| ready = Some(progress),
                    |_| panic!("device started within startup deadline"),
                ),
                Ok(())
            );
            assert_eq!(
                ready,
                Some(StartupProgress {
                    first_consumption: Some(Duration::from_millis(first_ms)),
                    first_frames: 10,
                    elapsed: Duration::from_millis(resume_ms + 65),
                    consumed_frames: 110,
                    longest_gap: Duration::from_millis(pause_ms),
                })
            );
        }
    }

    #[test]
    fn polled_startup_trickle_does_not_extend_deadline() {
        let schedule: Vec<_> = std::iter::once((10, 5))
            .chain((1..=9).map(|step| (step * 40, 5)))
            .chain(std::iter::once((380, 5)))
            .collect();
        let mut timed_out = None;
        assert_eq!(
            fake_startup(
                10,
                &schedule,
                |_| panic!("only half the device buffer was consumed"),
                |progress| {
                    timed_out = Some(progress);
                    "startup timeout"
                },
            ),
            Err("startup timeout")
        );
        assert_eq!(
            timed_out,
            Some(StartupProgress {
                first_consumption: Some(Duration::from_millis(10)),
                first_frames: 5,
                elapsed: Duration::from_millis(380),
                consumed_frames: 55,
                longest_gap: Duration::from_millis(40),
            })
        );
    }

    #[test]
    fn polled_startup_whole_buffer_observed_after_deadline_is_too_late() {
        assert_eq!(
            fake_startup(
                10,
                &[(378, 1), (379, 99), (381, 1)],
                |_| panic!("deadline already passed"),
                |progress| {
                    assert_eq!(
                        progress,
                        StartupProgress {
                            first_consumption: Some(Duration::from_millis(378)),
                            first_frames: 1,
                            elapsed: Duration::from_millis(381),
                            consumed_frames: 101,
                            longest_gap: Duration::from_millis(378),
                        }
                    );
                    "startup timeout"
                },
            ),
            Err("startup timeout")
        );
    }

    #[test]
    fn polled_startup_whole_buffer_at_deadline_is_ready() {
        let mut ready = None;
        assert_eq!(
            fake_startup(
                10,
                &[(378, 1), (379, 99), (380, 1)],
                |progress| ready = Some(progress),
                |_| panic!("device consumed a whole buffer at the deadline"),
            ),
            Ok(())
        );
        assert_eq!(
            ready,
            Some(StartupProgress {
                first_consumption: Some(Duration::from_millis(378)),
                first_frames: 1,
                elapsed: Duration::from_millis(380),
                consumed_frames: 101,
                longest_gap: Duration::from_millis(378),
            })
        );
    }

    #[cfg(windows)]
    #[test]
    fn exclusive_start_timeout_falls_back_to_shared_with_paired_physical_stream_events() {
        use std::cell::Cell;

        struct Shared;
        impl PhysicalOutput for Shared {}

        let (wake, _) = unbounded();
        let selection = OutputSelection {
            mode: crate::settings::AudioOutputMode::WasapiExclusive,
            device_id: Some("fixed".into()),
            label: "fixed".into(),
        };
        let (request, worker) = AudioOutputRequest::selected_joinable_for_test(
            crate::video::EngineEventSender::new(
                wake,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            selection.clone(),
        );
        let request_id = request.id();
        let source = Arc::new(Mutex::new(crate::video::audio::AudioBuffer::empty(44_100)));
        let render_source = source.clone();
        let (captured, events) = unbounded();
        request.arm(
            Box::new(ConnectionJob(
                move |ledger: &mut ledger::Ledger, request: &Arc<AudioOutputRequest>| {
                    let run = || {
                        connection::open(
                            ledger,
                            request,
                            &selection,
                            connection::Target {
                                endpoint: "fixed".into(),
                                label: "fixed".into(),
                                rate: 44_100,
                                mix_sample_rate: None,
                            },
                            &render_source,
                            |_| {
                                feed::Source::new(
                                    request,
                                    Arc::new(
                                        crate::video::audio_diagnostics::AudioDiagnostics::new(
                                            Instant::now(),
                                        ),
                                    ),
                                    |out| out.fill(0.0),
                                )
                            },
                            |kind, target, feed, stream_id| {
                                if kind == BackendKind::WasapiExclusive {
                                    let (tx, rx) = crossbeam_channel::bounded(1);
                                    let reply = OpenReply(Some(tx));
                                    let origin = Instant::now();
                                    let elapsed = Cell::new(Duration::ZERO);
                                    let full_timeout = Duration::from_millis(220);
                                    let deadline =
                                        startup_deadline(full_timeout, Duration::from_millis(80));
                                    // Use the native error and its conversion after COM teardown.
                                    let result = scoped_result((), || {
                                        let mut physical =
                                            PhysicalStart::new(request_id, stream_id);
                                        render_loop(
                                            100,
                                            full_timeout,
                                            deadline,
                                            || Ok(100),
                                            |_| Ok(()),
                                            || {
                                                physical.record(&[(
                                                    "stream_id",
                                                    crate::perf_value!(stream_id),
                                                )]);
                                                Ok(origin)
                                            },
                                            |_| panic!("device never consumed any frames"),
                                            || Ok(()),
                                            || {
                                                elapsed
                                                    .set(elapsed.get() + Duration::from_millis(10));
                                                assert!(elapsed.get() <= deadline);
                                                Ok(Wake::Audio)
                                            },
                                            || origin + elapsed.get(),
                                            |progress| {
                                                assert_eq!(progress.elapsed, deadline);
                                                assert_eq!(progress.first_consumption, None);
                                                assert_eq!(progress.first_frames, 0);
                                                assert_eq!(progress.consumed_frames, 0);
                                                assert_eq!(progress.longest_gap, deadline);
                                                native::start_timeout_error()
                                            },
                                            || panic!("device never became ready"),
                                        )
                                    });
                                    reply.failed(result.unwrap_err(), |error| feed.lost(error, 2));
                                    return Err(rx.recv().unwrap().unwrap_err());
                                }
                                Ok((
                                    Box::new(Shared) as PhysicalStream,
                                    OpenedFormat::shared(
                                        target.rate,
                                        target.endpoint.clone(),
                                        target.label.clone(),
                                    ),
                                ))
                            },
                        )
                    };
                    let ((result, recorded), logs) = crate::logger::capture_for_test(|| {
                        super::super::capture_events_for_test(run)
                    });
                    assert_eq!(
                        logs,
                        vec![format!(
                            "exclusive reopen: request_id={request_id}, outcome=not_started"
                        )]
                    );
                    captured.send(recorded).unwrap();
                    result
                },
            )),
            Box::new(move || {
                crate::video::audio::revoke_candidate_buffer(&source);
            }),
        );
        let state = request.begin(true);
        assert!(matches!(state, OutputState::Ready { format, .. }
            if format.backend == BackendKind::SharedCpal
                && format.endpoint_id == "fixed"
                && format.sample_rate == 44_100
                && format.fallback_notice == Some(format!("fixed を排他で使えないため、共有で再生します ({START_TIMEOUT_REASON} (0x88890004))"))));
        let recorded = events.recv_timeout(Duration::from_secs(1)).unwrap();
        let starts: Vec<_> = recorded
            .iter()
            .filter(|event| event.name == "stream_open")
            .collect();
        let ends: Vec<_> = recorded
            .iter()
            .filter(|event| event.name == "stream_end")
            .collect();
        assert_eq!(starts.len(), 2);
        assert_eq!(ends.len(), 2);
        assert_ne!(starts[0].field("stream_id"), starts[1].field("stream_id"));
        for (start, end) in starts.into_iter().zip(ends) {
            assert_eq!(start.field("stream_id"), end.field("stream_id"));
            assert_eq!(
                end.field("opened_request_id")
                    .and_then(serde_json::Value::as_u64),
                Some(request_id)
            );
            assert!(end.field("request_id").is_none());
        }
        assert_eq!(
            recorded
                .into_iter()
                .map(|event| {
                    let id = event
                        .field("request_id")
                        .or_else(|| event.field("opened_request_id"))
                        .and_then(serde_json::Value::as_u64)
                        .unwrap();
                    (event.name, id)
                })
                .collect::<Vec<_>>(),
            vec![
                ("stream_open".to_owned(), request_id),
                ("stream_end".to_owned(), request_id),
                ("stream_open".to_owned(), request_id),
                ("stream_end".to_owned(), request_id),
                ("exclusive_reopen".to_owned(), request_id),
                ("exclusive_open_failed".to_owned(), request_id),
            ]
        );
        request.close();
        drop(request);
        worker.join().unwrap();
    }

    #[test]
    fn exclusive_failure_after_ready_only_notifies_loss() {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut reply = OpenReply(Some(tx));
        let mut lost = Vec::new();
        let mut format = OpenedFormat::shared(44_100, "fake".into(), "fake".into());
        format.backend = BackendKind::WasapiExclusive;
        let result = fake_startup(
            10,
            &[(5, 100), (10, 100), (230, 0), (231, 0)],
            |_| reply.ready(format),
            |_| panic!("device already started"),
        );
        assert_eq!(result, Err("full timeout"));
        reply.failed(result.unwrap_err().into(), |error| lost.push(error));
        assert!(rx.recv().unwrap().is_ok());
        assert!(matches!(
            rx.try_recv(),
            Err(crossbeam_channel::TryRecvError::Disconnected)
        ));
        assert_eq!(lost, vec!["full timeout"]);
    }

    #[test]
    fn polled_full_buffer_skips_render_times_out_and_resets_after_write() {
        use std::cell::Cell;
        for period_ms in [10, 20] {
            let timeout_ms = period_ms * 2 + 200;
            let limit = timeout_ms / 10;
            for (steps, refill, expect_lost) in [
                (limit, false, false),
                (limit + 1, false, true),
                (2 * limit - 2, true, false),
            ] {
                let start = Instant::now();
                let step = Cell::new(0);
                let writes = Cell::new(0);
                let ready = Cell::new(false);
                let full_timeout = Duration::from_millis(timeout_ms);
                let result = render_loop(
                    1764,
                    full_timeout,
                    startup_deadline(full_timeout, Duration::from_millis(40)),
                    || {
                        Ok::<_, &str>(if step.get() <= 2 {
                            0
                        } else if refill && step.get() == limit + 1 {
                            1323
                        } else {
                            1764
                        })
                    },
                    |frames| {
                        assert_eq!(frames, if writes.get() < 3 { 1764 } else { 441 });
                        writes.set(writes.get() + 1);
                        Ok(())
                    },
                    || {
                        assert_eq!(writes.get(), 1);
                        Ok(start)
                    },
                    |_| ready.set(true),
                    || Ok(()),
                    || {
                        step.set(step.get() + 1);
                        Ok(if step.get() > steps + 2 {
                            Wake::Stop
                        } else {
                            Wake::Audio
                        })
                    },
                    || start + Duration::from_millis(step.get() * 10),
                    |_| "startup timeout",
                    || "full timeout",
                );
                assert!(ready.get());
                assert_eq!(
                    result,
                    if expect_lost {
                        Err("full timeout")
                    } else {
                        Ok(())
                    }
                );
                assert_eq!(writes.get(), if refill { 4 } else { 3 });
            }
        }
    }

    #[test]
    fn polled_timer_errors_before_start_and_after_start_are_propagated() {
        use std::cell::Cell;
        for fail_arm in [1, 2, 3, 4] {
            let arms = Cell::new(0);
            let started = Cell::new(false);
            let ready = Cell::new(false);
            let full_timeout = Duration::from_millis(220);
            let result = render_loop(
                100,
                full_timeout,
                startup_deadline(full_timeout, Duration::from_millis(80)),
                || Ok::<_, &str>(if arms.get() == 1 { 100 } else { 0 }),
                |_| Ok(()),
                || {
                    started.set(true);
                    Ok(Instant::now())
                },
                |_| ready.set(true),
                || {
                    arms.set(arms.get() + 1);
                    if arms.get() == fail_arm {
                        Err("timer")
                    } else {
                        Ok(())
                    }
                },
                || Ok(Wake::Audio),
                Instant::now,
                |_| "startup timeout",
                || "full timeout",
            );
            assert_eq!(result, Err("timer"));
            assert_eq!(started.get(), fail_arm >= 2);
            assert_eq!(ready.get(), fail_arm == 4);
        }
    }

    #[test]
    fn polled_padding_and_device_write_failures_exit_without_retry() {
        use std::cell::Cell;
        // 1-based call that fails (0 = never). Write 1 is the prefill, write 2 refills the
        // ignored first consumption, and only a successful write 3 completes startup.
        for (fail_write, fail_padding, expect_ready, expect_writes) in [
            (0, 1, false, 1),
            (0, 3, true, 3),
            (2, 0, false, 2),
            (3, 0, false, 3),
            (4, 0, true, 4),
        ] {
            let writes = Cell::new(0);
            let paddings = Cell::new(0);
            let ready = Cell::new(false);
            let full_timeout = Duration::from_millis(220);
            let result = render_loop(
                100,
                full_timeout,
                startup_deadline(full_timeout, Duration::from_millis(80)),
                || {
                    paddings.set(paddings.get() + 1);
                    if paddings.get() == fail_padding {
                        Err("device lost")
                    } else {
                        Ok(0)
                    }
                },
                |_| {
                    writes.set(writes.get() + 1);
                    if writes.get() == fail_write {
                        Err("device lost")
                    } else {
                        Ok(())
                    }
                },
                || Ok(Instant::now()),
                |_| ready.set(true),
                || Ok(()),
                || Ok(Wake::Audio),
                Instant::now,
                |_| "startup timeout",
                || "full timeout",
            );
            assert_eq!(result, Err("device lost"));
            assert_eq!(ready.get(), expect_ready);
            assert_eq!(writes.get(), expect_writes);
        }
    }
}
