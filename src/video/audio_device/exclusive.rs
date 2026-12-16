//! Format negotiation and conversion shared by the native renderer and fake tests.
use super::*;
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
// The production callers of the two queries are `cfg(not(test))`; tests use fakes.
#[cfg_attr(test, allow(unused_imports))]
pub(in crate::video) use native::{default_device_rate, device_info, open};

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
pub(in crate::video) fn attempt<T>(
    reason: &mut Option<String>,
    open: impl FnOnce() -> Result<T, String>,
) -> Option<T> {
    match open() {
        Ok(stream) => Some(stream),
        Err(error) => {
            *reason = Some(error);
            None
        }
    }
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
pub fn aligned_period(frames: u32, rate: u32) -> i64 {
    ((frames as u64 * 10_000_000 + rate as u64 / 2) / rate as u64).max(1) as i64
}
pub fn initialize_aligned<C, E>(
    client: C,
    period: i64,
    rate: u32,
    mut initialize: impl FnMut(&C, i64) -> Result<(), E>,
    size: impl FnOnce(&C) -> Result<u32, E>,
    recreate: impl FnOnce() -> Result<C, E>,
    alignment_error: impl FnOnce(&E) -> bool,
) -> Result<(C, i64), E> {
    match initialize(&client, period) {
        Ok(()) => Ok((client, period)),
        Err(error) => {
            if !alignment_error(&error) {
                return Err(error);
            }
            let period = aligned_period(size(&client)?, rate);
            drop(client);
            let client = recreate()?;
            initialize(&client, period)?;
            Ok((client, period))
        }
    }
}
pub enum Wake {
    Audio,
    Stop,
}
pub fn render_loop<E>(
    mut write: impl FnMut() -> Result<(), E>,
    start: impl FnOnce() -> Result<(), E>,
    mut wait: impl FnMut() -> Result<Wake, E>,
) -> Result<(), E> {
    write()?;
    start()?;
    loop {
        match wait()? {
            Wake::Stop => return Ok(()),
            Wake::Audio => write()?,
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
    fn alignment_rounds_to_nonzero_device_period() {
        assert_eq!(aligned_period(480, 48_000), 100_000);
        assert_eq!(aligned_period(0, 48_000), 1);
    }
    #[test]
    fn alignment_drops_old_client_before_reactivation_and_never_retries_other_errors() {
        use std::cell::RefCell;
        let events = RefCell::new(Vec::new());
        struct Client<'a>(&'a RefCell<Vec<&'static str>>);
        impl Drop for Client<'_> {
            fn drop(&mut self) {
                self.0.borrow_mut().push("drop");
            }
        }
        let mut count = 0;
        let (client, period) = initialize_aligned(
            Client(&events),
            10,
            48_000,
            |_, _| {
                count += 1;
                events.borrow_mut().push("initialize");
                if count == 1 { Err(1) } else { Ok(()) }
            },
            |_| {
                events.borrow_mut().push("size");
                Ok(480)
            },
            || {
                events.borrow_mut().push("activate");
                Ok(Client(&events))
            },
            |e| *e == 1,
        )
        .unwrap();
        assert_eq!(period, 100_000);
        assert_eq!(
            *events.borrow(),
            vec!["initialize", "size", "drop", "activate", "initialize"]
        );
        drop(client);
        assert!(
            initialize_aligned(
                (),
                10,
                48_000,
                |_, _| Err(2),
                |_| panic!("not alignment"),
                || panic!("not retryable"),
                |e| *e == 1
            )
            .is_err()
        );
    }
    #[test]
    fn initial_write_precedes_start_and_stop_or_timeout_exits_without_an_audio_event() {
        let events = std::cell::RefCell::new(Vec::new());
        render_loop(
            || {
                events.borrow_mut().push("write");
                Ok::<_, ()>(())
            },
            || {
                events.borrow_mut().push("start");
                Ok(())
            },
            || Ok(Wake::Stop),
        )
        .unwrap();
        assert_eq!(*events.borrow(), vec!["write", "start"]);
        let result = render_loop(
            || Ok::<_, &str>(()),
            || Ok(()),
            || Err("device event timeout"),
        );
        assert_eq!(result, Err("device event timeout"));
    }
}
