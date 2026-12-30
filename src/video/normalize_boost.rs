//! Fixed-delay dynamic-range boost, shared by local playback and Remote.
use std::collections::VecDeque;

use super::normalize_gain::BoostSource;

pub(crate) const BOOST_DELAY_SECS: f64 = 0.010;
pub(crate) const MIN_BOOST_DURATION_SECS: f64 = 60.0;

fn linear(db: f64) -> f64 {
    10_f64.powf(db / 20.0)
}

/// Python round(value, 1) uses nearest-even on the exact binary input.
pub(crate) fn rounded_range(value: f64) -> f64 {
    let lower = (value * 10.0).floor();
    let residual = value.mul_add(10.0, -(lower + 0.5));
    let upper = residual > 0.0 || (residual == 0.0 && lower % 2.0 != 0.0);
    (lower + if upper { 1.0 } else { 0.0 }) / 10.0
}

pub(crate) fn available_boost_db(lra_lu: f64) -> f64 {
    (rounded_range(lra_lu) - 5.0).clamp(0.0, 16.0)
}

pub(crate) fn boost_db(amount: f64, share: f64) -> f64 {
    amount * share
}

pub(crate) fn boost_share(level: u32) -> f64 {
    level.min(100) as f64 / 100.0
}

fn available(source: BoostSource) -> Option<(f64, f64)> {
    match source {
        BoostSource::Measured {
            range,
            true_peak_db,
        } if range.audio_duration_secs >= MIN_BOOST_DURATION_SECS
            && range.lra_lu.is_finite()
            && true_peak_db.is_finite() =>
        {
            Some((available_boost_db(range.lra_lu), true_peak_db as f64))
        }
        _ => None,
    }
}

#[derive(Default)]
struct Ramp {
    value: f64,
    target: f64,
    remaining: usize,
    step: f64,
}
impl Ramp {
    fn snap(&mut self, value: f64) {
        *self = Self {
            value,
            target: value,
            ..Self::default()
        };
    }
    fn target(&mut self, value: f64, frames: usize) {
        if self.target != value {
            self.target = value;
            self.remaining = frames.max(1);
            self.step = (value - self.value) / self.remaining as f64;
        }
    }
    fn next(&mut self) -> f64 {
        if self.remaining != 0 {
            self.remaining -= 1;
            self.value += self.step;
            if self.remaining == 0 {
                self.value = self.target;
            }
        }
        self.value
    }
}

#[derive(Clone, Copy)]
struct DryFrame {
    samples: [f32; 2],
    base_db: f64,
}
#[derive(Clone, Copy)]
struct LimitedFrame {
    samples: [f64; 2],
    ceiling: f64,
}
impl LimitedFrame {
    fn peak_ratio(self) -> f64 {
        self.samples[0].abs().max(self.samples[1].abs()) / self.ceiling
    }
}

/// At input n, return frame n-look and the peak over [n-look, n).
/// The monotonic queue stores only maxima candidates; both queues have fixed capacity.
struct PeakWindow {
    look: usize,
    frames: VecDeque<LimitedFrame>,
    maxima: VecDeque<(u64, f64)>,
    index: u64,
}
impl PeakWindow {
    fn new(look: usize) -> Self {
        Self {
            look,
            frames: VecDeque::with_capacity(look),
            maxima: VecDeque::with_capacity(look),
            index: 0,
        }
    }
    fn clear(&mut self) {
        self.frames.clear();
        self.maxima.clear();
        self.index = 0;
    }
    fn advance(&mut self, frame: LimitedFrame) -> Option<(LimitedFrame, f64)> {
        let ratio = frame.peak_ratio();
        if self.look == 0 {
            return Some((frame, ratio));
        }
        let output = if self.frames.len() == self.look {
            let old = self.frames.pop_front().unwrap();
            let (index, peak) = *self.maxima.front().unwrap();
            if index == self.index - self.look as u64 {
                self.maxima.pop_front();
            }
            Some((old, peak))
        } else {
            None
        };
        while self.maxima.back().is_some_and(|&(_, peak)| peak <= ratio) {
            self.maxima.pop_back();
        }
        self.maxima.push_back((self.index, ratio));
        self.frames.push_back(frame);
        self.index += 1;
        output
    }
}

struct Limiters {
    slow: PeakWindow,
    fast: PeakWindow,
    slow_db: f64,
    attack: f64,
    release: f64,
    fast_release: f64,
    fast_gain: f64,
    average: Vec<f64>,
    average_index: usize,
    average_sum: f64,
}
impl Limiters {
    fn new(rate: u32, look: usize) -> Self {
        let rate = rate as f64;
        let width = look.max(1);
        Self {
            slow: PeakWindow::new(look),
            fast: PeakWindow::new(look),
            slow_db: 0.0,
            attack: 1.0 - (-1.0 / (0.05 * rate)).exp(),
            release: 1.0 - (-1.0 / (3.0 * rate)).exp(),
            fast_release: (-1.0 / (0.15 * rate)).exp(),
            fast_gain: 1.0,
            average: vec![1.0; width],
            average_index: 0,
            average_sum: width as f64,
        }
    }
    fn clear(&mut self) {
        self.slow.clear();
        self.fast.clear();
        self.slow_db = 0.0;
        self.fast_gain = 1.0;
        self.average.fill(1.0);
        self.average_index = 0;
        self.average_sum = self.average.len() as f64;
    }
    fn process(&mut self, frame: DryFrame, extra_db: f64, peak_db: f64) -> [f32; 2] {
        let ceiling = linear((peak_db + frame.base_db).min(-1.0) - 0.3 * extra_db);
        let gain = linear(extra_db);
        let input = LimitedFrame {
            samples: frame.samples.map(|s| s as f64 * gain),
            ceiling,
        };
        let Some((mut slow, peak)) = self.slow.advance(input) else {
            return [0.0; 2];
        };
        let need = 20.0 * peak.max(1.0).log10();
        let coefficient = if need > self.slow_db {
            self.attack
        } else {
            self.release
        };
        self.slow_db += (need - self.slow_db) * coefficient;
        let gain = linear(-self.slow_db);
        slow.samples = slow.samples.map(|s| s * gain);
        let Some((fast, peak)) = self.fast.advance(slow) else {
            return [0.0; 2];
        };
        let want = 1.0 / peak.max(1.0);
        self.fast_gain = if want < self.fast_gain {
            want
        } else {
            want + (self.fast_gain - want) * self.fast_release
        };
        self.average_sum += self.fast_gain - self.average[self.average_index];
        self.average[self.average_index] = self.fast_gain;
        self.average_index = (self.average_index + 1) % self.average.len();
        let gain = self.average_sum / self.average.len() as f64;
        fast.samples
            .map(|s| (s * gain).clamp(-fast.ceiling, fast.ceiling) as f32)
    }
}

/// Metadata of the last real post-stretch input; the EOS zero block follows it.
#[derive(Clone, Copy)]
pub(crate) struct BoostBlock {
    pub serial: u64,
    pub stream: usize,
    pub pts: f64,
    pub source_rate: f64,
    pub source: BoostSource,
    pub level: u32,
}

pub(crate) struct NormalizeBoost {
    rate: u32,
    delay: usize,
    identity: Option<(u64, usize)>,
    history: VecDeque<DryFrame>,
    limiters: Limiters,
    amount: Ramp,
    share: Ramp,
    mix: Ramp,
    peak: f64,
    waiting_range: bool,
    last_block: Option<(BoostBlock, f64)>,
}

impl NormalizeBoost {
    pub fn new(rate: u32) -> Self {
        let look = (rate / 200) as usize;
        let delay = 2 * look;
        Self {
            rate,
            delay,
            identity: None,
            history: VecDeque::with_capacity(delay),
            limiters: Limiters::new(rate, look),
            amount: Ramp::default(),
            share: Ramp::default(),
            mix: Ramp::default(),
            peak: 0.0,
            waiting_range: false,
            last_block: None,
        }
    }
    pub fn latency_frames(&self) -> usize {
        self.delay
    }
    pub fn latency_secs(&self) -> f64 {
        self.delay as f64 / self.rate as f64
    }

    fn update_targets(&mut self, block: BoostBlock) {
        let measured = available(block.source);
        let amount = measured.map_or(0.0, |(amount, _)| amount);
        let share = boost_share(block.level);
        let enabled = share > 0.0 && amount > 0.0;
        let identity = (block.serial, block.stream);
        let short = (0.3 * self.rate as f64).round() as usize;
        let long = 4 * self.rate as usize;
        if self.identity != Some(identity) {
            self.identity = Some(identity);
            self.history.clear();
            self.limiters.clear();
            self.last_block = None;
            self.mix.snap(if enabled { 1.0 } else { 0.0 });
            self.amount.snap(if enabled { amount } else { 0.0 });
            self.share.snap(if enabled { share } else { 0.0 });
            self.peak = if enabled { measured.unwrap().1 } else { 0.0 };
        } else if enabled {
            let (_, peak) = measured.unwrap();
            self.peak = peak;
            if self.mix.value == 0.0 {
                self.amount
                    .snap(if self.waiting_range { 0.0 } else { amount });
                self.amount.target(amount, long);
                self.share.snap(share);
                self.limiters.clear();
                let extra = boost_db(self.amount.value, self.share.value);
                for frame in self.history.iter().copied() {
                    self.limiters.process(frame, extra, self.peak);
                }
            } else {
                self.amount.target(amount, long);
                self.share.target(share, short);
            }
            self.mix.target(1.0, short);
        } else {
            // Freeze both amount and share, including any unfinished ramps.
            self.amount.snap(self.amount.value);
            self.share.snap(self.share.value);
            self.mix.target(0.0, short);
        }
        self.waiting_range = matches!(block.source, BoostSource::Missing) && share > 0.0;
    }

    /// The ramp's actual per-frame dB values accompany the already normalized samples.
    pub fn process(&mut self, samples: &mut [f32], base_db: &[f32], block: BoostBlock, real: bool) {
        if samples.is_empty() {
            return;
        }
        self.update_targets(block);
        for (index, frame) in samples.chunks_exact_mut(2).enumerate() {
            let db = base_db[index.min(base_db.len() - 1)] as f64;
            let input = DryFrame {
                samples: [frame[0], frame[1]],
                base_db: db,
            };
            let dry = if self.delay == 0 {
                input.samples
            } else {
                let dry = if self.history.len() == self.delay {
                    self.history.pop_front().unwrap().samples
                } else {
                    [0.0; 2]
                };
                self.history.push_back(input);
                dry
            };
            let old_mix = self.mix.value;
            let mix = self.mix.next();
            if mix == 0.0 {
                if old_mix != 0.0 {
                    self.limiters.clear();
                    self.amount.snap(0.0);
                    self.share.snap(0.0);
                    self.peak = 0.0;
                }
                frame.copy_from_slice(&dry);
            } else {
                let extra = boost_db(self.amount.next(), self.share.next());
                let wet = self.limiters.process(input, extra, self.peak);
                if mix == 1.0 {
                    frame.copy_from_slice(&wet);
                } else {
                    for channel in 0..2 {
                        frame[channel] =
                            (dry[channel] as f64 * (1.0 - mix) + wet[channel] as f64 * mix) as f32;
                    }
                }
            }
        }
        if real {
            let mut end = block;
            end.pts += samples.len() as f64 / 2.0 / self.rate as f64 * block.source_rate;
            self.last_block = Some((end, *base_db.last().unwrap() as f64));
        }
    }

    /// Consume the one EOS zero block for the current generation.
    pub fn take_tail(&mut self, serial: u64) -> Option<(BoostBlock, f32)> {
        self.take_current_tail()
            .filter(|(block, _)| block.serial == serial)
    }

    pub fn tail_pending(&self) -> bool {
        self.last_block.is_some()
    }

    pub fn take_current_tail(&mut self) -> Option<(BoostBlock, f32)> {
        self.last_block.take().map(|(block, db)| (block, db as f32))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::video::normalize_types::NormalizeRange;

    pub(crate) const RATE: u32 = 48_000;
    pub(crate) const GOLDEN_70: &str =
        include_str!("../../testdata/normalize-boost/range-15.6-70.csv");
    pub(crate) const GOLDEN_100: &str =
        include_str!("../../testdata/normalize-boost/range-15.6-100.csv");
    pub(crate) const GOLDEN_24: &str =
        include_str!("../../testdata/normalize-boost/range-24-50.csv");

    pub(crate) fn input_frames() -> Vec<f32> {
        let mut state = 0x1377_u32;
        let mut samples = Vec::with_capacity(RATE as usize * 16);
        for i in 0..RATE * 8 {
            let level = if i == RATE * 5 {
                56
            } else if i < RATE * 2 {
                2
            } else if i < RATE * 5 {
                32
            } else {
                1
            };
            for _ in 0..2 {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                samples.push((((state >> 16) as i32 - 32768) * level) as f32 / 2097152.0);
            }
        }
        samples
    }

    pub(crate) fn measured(width: f64) -> BoostSource {
        BoostSource::Measured {
            range: NormalizeRange {
                lra_lu: width,
                audio_duration_secs: 120.0,
            },
            true_peak_db: -4.0,
        }
    }

    pub(crate) fn block(source: BoostSource, level: u32) -> BoostBlock {
        BoostBlock {
            serial: 0,
            stream: 0,
            pts: 0.0,
            source_rate: 1.0,
            source,
            level,
        }
    }

    pub(crate) fn compare_golden(output: &[f32], delay: usize, golden: &str) {
        for line in golden.lines() {
            let mut fields = line.split(',');
            let index: usize = fields.next().unwrap().parse().unwrap();
            for channel in 0..2 {
                let expected: f32 = fields.next().unwrap().parse().unwrap();
                let actual = output[(index + delay) * 2 + channel];
                assert!(
                    (actual - expected).abs() <= 2e-5,
                    "frame={index} channel={channel}: {actual} vs {expected}"
                );
            }
        }
    }

    pub(crate) fn reference_output(width: f64, level: u32) -> Vec<f32> {
        let mut boost = NormalizeBoost::new(RATE);
        let mut input = input_frames();
        let block = block(measured(width), level);
        for samples in input.chunks_mut(2048) {
            boost.process(samples, &[0.0], block, true);
        }
        let (tail, db) = boost.take_tail(0).unwrap();
        let mut zeros = vec![0.0; boost.latency_frames() * 2];
        boost.process(&mut zeros, &[db], tail, false);
        input.extend(zeros);
        assert!(boost.take_tail(0).is_none());
        input
    }

    #[test]
    fn norm_boost_1377_python_vectors() {
        for (width, level, golden) in [
            (15.6, 70, GOLDEN_70),
            (15.6, 100, GOLDEN_100),
            (24.0, 50, GOLDEN_24),
        ] {
            compare_golden(&reference_output(width, level), 480, golden);
        }
    }

    #[test]
    fn norm_boost_1377_rounding_boundaries_and_amount_limit() {
        for (value, expected) in [
            (5.05, 5.0),
            (5.15, 5.2),
            (5.25, 5.2),
            (5.75, 5.8),
            (15.6, 15.6),
            (21.05, 21.1),
        ] {
            assert_eq!(rounded_range(value), expected, "{value}");
        }
        assert_eq!(available(measured(24.0)).unwrap().0, 16.0);
        assert_eq!(available(measured(5.0)).unwrap().0, 0.0);
    }

    #[test]
    fn norm_popup_1377_display_uses_the_audio_gain_amount() {
        for width in [5.0, 5.1, 9.9, 10.0, 15.6, 24.0] {
            let (amount, _) = available(measured(width)).unwrap();
            assert_eq!(amount.to_bits(), available_boost_db(width).to_bits());
            for level in (0..=100).step_by(5) {
                let share = level as f64 / 100.0;
                assert_eq!(
                    boost_db(amount, share).to_bits(),
                    (amount * share).to_bits()
                );
            }
        }
    }

    #[test]
    fn norm_boost_1377_metadata_decimal_width_preserves_rounding_boundary() {
        for (text, expected) in [("5.050", 0.0), ("5.051", 0.1), ("5.150", 0.2)] {
            let width = crate::video::normalize_scanner::parse_lra(text).unwrap();
            assert!((available(measured(width)).unwrap().0 - expected).abs() < 1e-12);
        }
        assert_eq!(crate::video::normalize_scanner::parse_lra("NaN"), None);
    }

    #[test]
    fn norm_boost_1377_disabled_is_bit_exact_even_for_short_and_split_blocks() {
        let short = BoostSource::Measured {
            range: NormalizeRange {
                lra_lu: 20.0,
                audio_duration_secs: 59.999,
            },
            true_peak_db: -4.0,
        };
        for (source, level) in [
            (BoostSource::Off, 100),
            (BoostSource::Missing, 100),
            (measured(15.6), 0),
            (measured(5.0), 100),
            (short, 100),
        ] {
            for count in [3, 10, 30, 83] {
                let mut boost = NormalizeBoost::new(1000);
                let input: Vec<_> = (0..count * 2)
                    .map(|i| if i % 3 == 0 { -0.0 } else { i as f32 / 1000.0 })
                    .collect();
                let mut samples = input.clone();
                for chunk in samples.chunks_mut(10) {
                    boost.process(chunk, &[0.0], block(source, level), true);
                }
                let (end, db) = boost.take_tail(0).unwrap();
                let mut tail = vec![0.0; 20];
                boost.process(&mut tail, &[db], end, false);
                samples.extend(tail);
                assert!(samples[..20].iter().all(|s| s.to_bits() == 0));
                assert_eq!(
                    samples[20..]
                        .iter()
                        .map(|s| s.to_bits())
                        .collect::<Vec<_>>(),
                    input.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
                );
            }
        }
    }

    #[test]
    fn norm_boost_1377_fade_freezes_controls_and_restarts_cleanly() {
        let mut boost = NormalizeBoost::new(1000);
        let mut loud = vec![0.8; 2000];
        boost.process(&mut loud, &[0.0], block(measured(24.0), 100), true);
        assert!(boost.limiters.slow_db > 0.0);
        let peak = boost.peak;
        let amount = boost.amount.value;
        let share = boost.share.value;
        let mut quiet = vec![0.02; 300];
        boost.process(&mut quiet, &[-3.0], block(BoostSource::Off, 100), true);
        assert_eq!(
            (boost.peak, boost.amount.value, boost.share.value),
            (peak, amount, share)
        );
        assert!((boost.mix.value - 0.5).abs() < 1e-10);
        let mut interrupted = vec![0.02; 100];
        boost.process(&mut interrupted, &[0.0], block(measured(24.0), 100), true);
        assert!(boost.mix.value > 0.5);
        let mut dry = vec![0.02; 600];
        boost.process(&mut dry, &[0.0], block(measured(24.0), 0), true);
        assert_eq!(boost.mix.value, 0.0);
        assert_eq!(boost.limiters.slow_db, 0.0);
        assert_eq!(&dry[598..], &[0.02; 2]);
        let mut restart = vec![0.02; 1000];
        boost.process(&mut restart, &[0.0], block(measured(24.0), 5), true);
        assert_eq!(boost.share.value, 0.05);
        assert!(
            restart
                .iter()
                .all(|s| *s >= 0.02 - 1e-7 && *s <= 0.02 * linear(0.8) as f32 + 1e-6)
        );
    }

    #[test]
    fn norm_boost_1377_late_width_and_independent_share_ramps() {
        let mut boost = NormalizeBoost::new(1000);
        let mut first = vec![0.01; 100];
        boost.process(&mut first, &[0.0], block(BoostSource::Missing, 70), true);
        let mut part = vec![0.01; 2000];
        boost.process(&mut part, &[0.0], block(measured(15.6), 70), true);
        assert!((boost.amount.value - 2.65).abs() < 1e-9);
        let mut change = vec![0.01; 600];
        boost.process(&mut change, &[0.0], block(measured(15.6), 100), true);
        assert!((boost.amount.value - 10.6 * 1300.0 / 4000.0).abs() < 1e-9);
        assert_eq!(boost.share.value, 1.0);
    }

    #[test]
    fn norm_boost_1377_moving_ceiling_uses_each_delayed_frames_base_gain() {
        let mut boost = NormalizeBoost::new(1000);
        let mut samples = vec![0.8; 800];
        let base_db: Vec<f32> = (0..400)
            .map(|i| if i % 17 < 8 { -6.0 } else { 3.0 })
            .collect();
        boost.process(&mut samples, &base_db, block(measured(24.0), 100), true);
        for (frame, db) in samples.chunks_exact(2).skip(10).zip(&base_db) {
            let ceiling = linear((-4.0 + *db as f64).min(-1.0) - 0.3 * 16.0);
            assert!(
                frame
                    .iter()
                    .all(|sample| (*sample as f64).abs() <= ceiling + 1e-7)
            );
        }
        // Off clears the table entry. During the fade, the limiter must retain the
        // measured peak, while using the new base gain of each incoming frame.
        let mut faded = vec![0.8; 600];
        boost.process(&mut faded, &[-12.0], block(BoostSource::Off, 100), true);
        let ceiling = linear(-4.0 - 12.0 - 0.3 * 16.0);
        for (i, frame) in faded.chunks_exact(2).enumerate().skip(10) {
            let mix = 1.0 - (i + 1) as f64 / 300.0;
            let bound = 0.8 * (1.0 - mix) + ceiling * mix;
            assert!(frame.iter().all(|sample| *sample as f64 <= bound + 1e-7));
        }
    }

    #[test]
    fn norm_boost_1377_epoch_and_stream_clear_delay_and_state() {
        let mut boost = NormalizeBoost::new(1000);
        let mut loud = vec![0.8; 400];
        boost.process(&mut loud, &[0.0], block(measured(15.6), 100), true);
        let mut next = block(measured(15.6), 50);
        next.serial = 1;
        let mut silence = vec![0.0; 30];
        boost.process(&mut silence, &[0.0], next, true);
        assert!(silence.iter().all(|s| *s == 0.0));
        boost.process(&mut loud, &[0.0], next, true);
        next.stream = 2;
        boost.process(&mut [], &[], next, true);
        assert_eq!(boost.identity, Some((1, 0)));
        boost.process(&mut silence, &[0.0], next, true);
        assert!(silence.iter().all(|s| *s == 0.0));
        assert_eq!(boost.share.value, 0.5);
    }
}
