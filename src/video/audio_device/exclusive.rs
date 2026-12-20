//! Format negotiation and conversion shared by the native renderer and fake tests.
use super::*;
fn scoped_result<G, T, E: std::fmt::Display>(
    guard: G,
    body: impl FnOnce() -> Result<T, E>,
) -> Result<T, String> {
    let result = body().map_err(|error| error.to_string());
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
fn stream_end_if_started(started: bool, emit: impl FnOnce()) {
    if started {
        emit();
    }
}
fn render_bytes(samples: &[f32], converter: &mut Converter, encoding: Encoding, out: &mut [u8]) {
    if samples.iter().all(|sample| *sample == 0.0) {
        out.fill(0);
    } else {
        converter.write(samples, encoding, out);
    }
}
fn render_to_device<T, E>(
    render: impl FnOnce(&mut [f32]),
    samples: &mut [f32],
    device: impl FnOnce(&[f32]) -> Result<T, E>,
) -> Result<T, E> {
    // Finish source locks and clock updates before acquiring the device buffer.
    render(samples);
    device(samples)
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

/// The same loop drives WASAPI and deterministic fake devices. `now` is Instant-based in
/// production; injecting it lets tests advance device time without sleeping.
pub(in crate::video) fn render_loop<E>(
    frames: u32,
    full_timeout: Duration,
    mut padding: impl FnMut() -> Result<u32, E>,
    mut write: impl FnMut(u32) -> Result<(), E>,
    start: impl FnOnce() -> Result<(), E>,
    mut arm: impl FnMut() -> Result<(), E>,
    mut wait: impl FnMut() -> Result<Wake, E>,
    mut now: impl FnMut() -> Instant,
    stalled: impl Fn() -> E,
) -> Result<(), E> {
    write(frames)?;
    arm()?; // A timer failure here is an open failure, before Start/Ready.
    start()?;
    let mut last_write = now();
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
            let _: Result<(), ()> = render_to_device(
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
        stream_end_if_started(false, || panic!("no matching stream_open"));
        let mut ends = 0;
        stream_end_if_started(true, || ends += 1);
        assert_eq!(ends, 1);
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
        let result = scoped_result(Guard(&events), || Err::<(), _>(Error(&events)));
        assert_eq!(result, Err("failure".into()));
        events.borrow_mut().push("lost");
        assert_eq!(
            *events.borrow(),
            vec!["format", "error drop", "uninitialize", "lost"]
        );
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
            render_loop(
                1764,
                Duration::from_millis(220),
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
                    Ok(())
                },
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
    fn polled_full_buffer_skips_render_times_out_and_resets_after_write() {
        use std::cell::Cell;
        for (steps, refill, expect_lost) in
            [(22, false, false), (23, false, true), (40, true, false)]
        {
            let start = Instant::now();
            let step = Cell::new(0);
            let writes = Cell::new(0);
            let result = render_loop(
                1764,
                Duration::from_millis(220),
                || {
                    Ok::<_, &str>(if refill && step.get() == 20 {
                        1323
                    } else {
                        1764
                    })
                },
                |frames| {
                    assert_eq!(frames, if writes.get() == 0 { 1764 } else { 441 });
                    writes.set(writes.get() + 1);
                    Ok(())
                },
                || {
                    assert_eq!(writes.get(), 1);
                    Ok(())
                },
                || Ok(()),
                || {
                    step.set(step.get() + 1);
                    Ok(if step.get() > steps {
                        Wake::Stop
                    } else {
                        Wake::Audio
                    })
                },
                || start + Duration::from_millis(step.get() * 10),
                || "full timeout",
            );
            assert_eq!(result.is_err(), expect_lost);
            assert_eq!(writes.get(), if refill { 2 } else { 1 });
        }
    }

    #[test]
    fn polled_timer_errors_before_start_and_after_start_are_propagated() {
        use std::cell::Cell;
        for fail_arm in [1, 2] {
            let arms = Cell::new(0);
            let started = Cell::new(false);
            let result = render_loop(
                100,
                Duration::from_millis(220),
                || Ok::<_, &str>(100),
                |_| Ok(()),
                || {
                    started.set(true);
                    Ok(())
                },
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
                || "full timeout",
            );
            assert_eq!(result, Err("timer"));
            assert_eq!(started.get(), fail_arm == 2);
        }
    }

    #[test]
    fn polled_padding_and_device_write_failures_exit_without_retry() {
        use std::cell::Cell;
        for fail in ["padding", "write"] {
            let writes = Cell::new(0);
            let started = Cell::new(false);
            let result = render_loop(
                100,
                Duration::from_millis(220),
                || {
                    if fail == "padding" {
                        Err("device lost")
                    } else {
                        Ok(0)
                    }
                },
                |_| {
                    writes.set(writes.get() + 1);
                    if started.get() {
                        Err("device lost")
                    } else {
                        Ok(())
                    }
                },
                || {
                    started.set(true);
                    Ok(())
                },
                || Ok(()),
                || Ok(Wake::Audio),
                Instant::now,
                || "full timeout",
            );
            assert_eq!(result, Err("device lost"));
            assert_eq!(writes.get(), if fail == "padding" { 1 } else { 2 });
        }
    }
}
