//! Pitch-preserving time stretching for video playback speed.
//!
//! This wrapper keeps the `signalsmith-stretch` API out of the pump loop and
//! owns the original audio needed at the 1.0x boundary.

use std::collections::VecDeque;

use crate::video::clock::{MAX_PLAYBACK_SPEED, clamp_playback_speed};

const CHANNELS: usize = 2;
const BYPASS_EPSILON: f64 = 1.0e-6;
const WARM_HISTORY_SECS: f64 = 0.150;
const WARM_OUTPUT_SECS: f64 = 0.120;
const SEAM_FADE_SECS: f64 = 0.005;
const MIN_UNITY_CATCH_UP_FRAMES: usize = 2048;

#[derive(Debug)]
pub(crate) struct StretchedAudio {
    pub samples: Vec<f32>,
    pub source_secs_per_output_sec: f64,
    /// Source time of the first output, relative to the current input block.
    pub source_offset_secs: f64,
}

#[derive(Clone, Copy)]
enum StretchMode {
    Unity {
        unheard_frames: usize,
    },
    Stretching {
        speed: f64,
        discard_remaining: usize,
        // Count generated output frames, including the initial discard.
        settle_remaining: usize,
    },
}

pub(crate) struct TimeStretcher {
    inner: signalsmith_stretch::Stretch,
    sample_rate: u32,
    output_frame_remainder: f64,
    mode: StretchMode,
    history: VecDeque<[f32; CHANNELS]>,
    history_frames: usize,
    fade_from: Vec<[f32; CHANNELS]>,
    faded_frames: usize,
}

impl TimeStretcher {
    pub fn new(sample_rate: u32) -> Self {
        let inner = signalsmith_stretch::Stretch::preset_default(CHANNELS as u32, sample_rate);
        // The warm-up needs block + interval, 120 ms of output at maximum speed,
        // and the largest unheard source interval, with room for frame rounding.
        let history_frames = ((WARM_HISTORY_SECS + WARM_OUTPUT_SECS * MAX_PLAYBACK_SPEED)
            * sample_rate as f64
            + inner.input_latency() as f64
            + inner.output_latency() as f64 * MAX_PLAYBACK_SPEED)
            .ceil() as usize
            + MAX_PLAYBACK_SPEED.ceil() as usize
            + 1;
        Self {
            inner,
            sample_rate,
            output_frame_remainder: 0.0,
            mode: StretchMode::Unity { unheard_frames: 0 },
            history: VecDeque::with_capacity(history_frames),
            history_frames,
            fade_from: Vec::new(),
            faded_frames: 0,
        }
    }

    pub fn reset(&mut self) {
        self.inner.reset();
        self.output_frame_remainder = 0.0;
        self.mode = StretchMode::Unity { unheard_frames: 0 };
        self.history.clear();
        self.fade_from.clear();
        self.faded_frames = 0;
    }

    pub(crate) fn input_delay_output_secs(&self) -> f64 {
        match self.mode {
            StretchMode::Unity { .. } => 0.0,
            StretchMode::Stretching { speed, .. } => {
                self.inner.input_latency() as f64 / self.sample_rate as f64 / speed
            }
        }
    }

    fn fade_frames(&self) -> usize {
        ((SEAM_FADE_SECS * self.sample_rate as f64).round() as usize).max(1)
    }

    fn remember(&mut self, input: &[f32]) {
        for frame in input.chunks_exact(CHANNELS) {
            if self.history.len() == self.history_frames {
                self.history.pop_front();
            }
            self.history.push_back([frame[0], frame[1]]);
        }
    }

    fn unheard_samples(&self, frames: usize) -> Vec<f32> {
        debug_assert!(frames <= self.history.len());
        self.history
            .iter()
            .skip(self.history.len() - frames)
            .flatten()
            .copied()
            .collect()
    }

    fn stretch_frames(&mut self, input: &[f32], speed: f64) -> Vec<f32> {
        let exact_frames = (input.len() / CHANNELS) as f64 / speed + self.output_frame_remainder;
        // Avoid losing an integral frame to accumulated floating-point error.
        let output_frames = (exact_frames + 1.0e-9).floor() as usize;
        self.output_frame_remainder = (exact_frames - output_frames as f64).max(0.0);
        let mut output = vec![0.0; output_frames * CHANNELS];
        self.inner.process(input, &mut output);
        output
    }

    fn warm_up(&mut self, speed: f64) {
        let warm_frames = ((WARM_OUTPUT_SECS * self.sample_rate as f64 * speed).round() as usize)
            .min(self.history.len());
        let seek_frames = self.history.len() - warm_frames;
        let seek_limit = (WARM_HISTORY_SECS * self.sample_rate as f64).round() as usize;
        let seek_input: Vec<f32> = self
            .history
            .iter()
            .skip(seek_frames.saturating_sub(seek_limit))
            .take(seek_frames.min(seek_limit))
            .flatten()
            .copied()
            .collect();
        let warm_input: Vec<f32> = self
            .history
            .iter()
            .skip(seek_frames)
            .take(warm_frames)
            .flatten()
            .copied()
            .collect();
        self.inner.reset();
        self.output_frame_remainder = 0.0;
        self.inner.seek(seek_input, speed);
        if !warm_input.is_empty() {
            let _ = self.stretch_frames(&warm_input, speed);
        }
        // The warm-up was already heard and must not affect audible frame accounting.
        self.output_frame_remainder = 0.0;
        self.fade_from.clear();
        self.faded_frames = 0;
    }

    fn process_unity(&mut self, input: &[f32]) -> StretchedAudio {
        let (unheard_frames, mix_stretched_tail) = match self.mode {
            StretchMode::Unity { unheard_frames } => (unheard_frames, false),
            StretchMode::Stretching {
                speed,
                discard_remaining,
                settle_remaining,
            } => {
                debug_assert_eq!(discard_remaining, 0);
                debug_assert_eq!(settle_remaining, 0);
                debug_assert_eq!(self.faded_frames, self.fade_frames());
                let unheard_frames = self.inner.input_latency() as f64
                    + (self.inner.output_latency() as f64 + self.output_frame_remainder) * speed;
                // Start at the first whole source frame after the stretched
                // output. Rounding up the lag could repeat a fractional frame.
                let unheard_frames = (unheard_frames + 1.0e-9).floor() as usize;
                debug_assert!(unheard_frames <= self.history.len());
                (unheard_frames, true)
            }
        };
        let input_frames = input.len() / CHANNELS;
        let catch_up = unheard_frames.min(MIN_UNITY_CATCH_UP_FRAMES.max(input_frames * 2));
        let mut output = if unheard_frames == 0 {
            input.to_vec()
        } else {
            let mut output = self.unheard_samples(unheard_frames);
            output.extend_from_slice(input);
            output.truncate((input_frames + catch_up) * CHANNELS);
            output
        };
        if mix_stretched_tail {
            let frames = self
                .fade_frames()
                .min(unheard_frames)
                .min(output.len() / CHANNELS);
            if frames > 0 {
                let mut tail = vec![0.0; frames * CHANNELS];
                self.inner.flush(&mut tail);
                for (index, (dst, src)) in output
                    .chunks_exact_mut(CHANNELS)
                    .zip(tail.chunks_exact(CHANNELS))
                    .enumerate()
                {
                    let weight = (index as f32 + 0.5) / frames as f32;
                    for channel in 0..CHANNELS {
                        dst[channel] = src[channel] * (1.0 - weight) + dst[channel] * weight;
                    }
                }
            }
        }
        self.mode = StretchMode::Unity {
            unheard_frames: unheard_frames - catch_up,
        };
        StretchedAudio {
            samples: output,
            source_secs_per_output_sec: 1.0,
            source_offset_secs: if unheard_frames == 0 {
                0.0
            } else {
                -(unheard_frames as f64) / self.sample_rate as f64
            },
        }
    }

    pub fn process(
        &mut self,
        input: &[f32],
        _source_duration_secs: f64,
        requested_speed: f64,
    ) -> StretchedAudio {
        // Read the latest request only after the preceding transition has settled.
        let speed = match self.mode {
            StretchMode::Unity { unheard_frames } if unheard_frames > 0 => 1.0,
            StretchMode::Stretching {
                speed,
                settle_remaining,
                ..
            } if settle_remaining > 0 => speed,
            _ => clamp_playback_speed(requested_speed),
        };
        if input.is_empty() {
            return StretchedAudio {
                samples: Vec::new(),
                source_secs_per_output_sec: speed,
                source_offset_secs: 0.0,
            };
        }

        if (speed - 1.0).abs() <= BYPASS_EPSILON {
            let output = self.process_unity(input);
            self.remember(input);
            return output;
        }

        let input_frames = input.len() / CHANNELS;
        if input_frames == 0 {
            return StretchedAudio {
                samples: Vec::new(),
                source_secs_per_output_sec: speed,
                source_offset_secs: 0.0,
            };
        }

        let process_t0 = std::time::Instant::now();
        let full_delay =
            self.inner.input_latency() as f64 + self.inner.output_latency() as f64 * speed;
        let (mut discard_remaining, mut settle_remaining) = match self.mode {
            StretchMode::Unity { unheard_frames } => {
                debug_assert_eq!(unheard_frames, 0);
                self.warm_up(speed);
                // Round the initial discard up so the first audible sample
                // cannot precede the source interval already heard.
                let discard = (full_delay / speed - 1.0e-9).ceil() as usize;
                (discard, discard + self.fade_frames())
            }
            StretchMode::Stretching {
                speed: previous_speed,
                discard_remaining,
                settle_remaining,
            } => {
                if previous_speed != speed {
                    debug_assert_eq!(settle_remaining, 0);
                    debug_assert_eq!(discard_remaining, 0);
                    // Preserve the source duration of the fractional output carry.
                    self.output_frame_remainder *= previous_speed / speed;
                    (0, self.inner.output_latency())
                } else {
                    (discard_remaining, settle_remaining)
                }
            }
        };
        // Retain the sub-frame source offset when output length is rounded, including
        // calls that produce no output yet. This avoids per-block PTS sawtooth.
        let mut source_offset_frames = -full_delay - self.output_frame_remainder * speed;
        let fade_frames = self.fade_frames();
        if self.fade_from.len() < fade_frames {
            self.fade_from.extend(
                input
                    .chunks_exact(CHANNELS)
                    .take(fade_frames - self.fade_from.len())
                    .map(|f| [f[0], f[1]]),
            );
        }
        let mut output = self.stretch_frames(input, speed);
        settle_remaining = settle_remaining.saturating_sub(output.len() / CHANNELS);
        let discarded = discard_remaining.min(output.len() / CHANNELS);
        output.drain(..discarded * CHANNELS);
        discard_remaining -= discarded;
        source_offset_frames += discarded as f64 * speed;
        for frame in output.chunks_exact_mut(CHANNELS) {
            if self.faded_frames >= self.fade_from.len() {
                break;
            }
            let weight = (self.faded_frames as f32 + 0.5) / fade_frames as f32;
            for channel in 0..CHANNELS {
                frame[channel] = self.fade_from[self.faded_frames][channel] * (1.0 - weight)
                    + frame[channel] * weight;
            }
            self.faded_frames += 1;
        }
        let output_frames = output.len() / CHANNELS;
        self.remember(input);
        self.mode = StretchMode::Stretching {
            speed,
            discard_remaining,
            settle_remaining,
        };
        let stretch_ms = process_t0.elapsed().as_secs_f64() * 1000.0;
        let output_latency_samples = self.inner.output_latency();

        if crate::perf::is_enabled() {
            crate::perf::event(
                "audio",
                "stretch",
                None,
                0,
                &[
                    ("speed", serde_json::Value::from(speed)),
                    ("input_frames", serde_json::Value::from(input_frames as i64)),
                    (
                        "output_frames",
                        serde_json::Value::from(output_frames as i64),
                    ),
                    (
                        "output_latency_samples",
                        serde_json::Value::from(output_latency_samples as i64),
                    ),
                    ("process_ms", serde_json::Value::from(stretch_ms)),
                ],
            );
        }

        // Use the active playback speed for per-chunk PTS rate. Deriving the
        // rate from rounded output length can turn tiny tail/seek chunks into
        // short 4x+ PTS bursts (e.g. 4 input frames at 3x -> 1 output frame).
        let source_secs_per_output_sec = speed;
        StretchedAudio {
            samples: output,
            source_secs_per_output_sec,
            source_offset_secs: source_offset_frames / self.sample_rate as f64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypass_keeps_input_length_and_source_rate() {
        let mut stretcher = TimeStretcher::new(48_000);
        let input = vec![0.0_f32; 960 * CHANNELS];
        let out = stretcher.process(&input, 0.020, 1.0);
        assert_eq!(out.samples.len(), input.len());
        assert!((out.source_secs_per_output_sec - 1.0).abs() < 1.0e-9);
    }

    #[test]
    fn double_speed_shortens_output() {
        let mut stretcher = TimeStretcher::new(48_000);
        let input = vec![0.0_f32; 12_000 * CHANNELS];
        let out = stretcher.process(&input, 0.250, 2.0);
        assert_eq!(out.samples.len(), (6000 - 4320) * CHANNELS);
        assert!((out.source_secs_per_output_sec - 2.0).abs() < 0.01);
        let out = stretcher.process(&input, 0.250, 2.0);
        assert_eq!(out.samples.len(), 6000 * CHANNELS);
    }

    #[test]
    fn tiny_high_speed_chunk_keeps_requested_source_rate() {
        let mut stretcher = TimeStretcher::new(48_000);
        let input = vec![0.0_f32; 4 * CHANNELS];
        let out = stretcher.process(&input, 4.0 / 48_000.0, 3.0);
        assert!(out.samples.is_empty());
        assert!((out.source_secs_per_output_sec - 3.0).abs() < 1.0e-9);
    }

    #[test]
    fn one_frame_high_speed_chunk_is_safe() {
        let mut stretcher = TimeStretcher::new(48_000);
        let input = vec![0.0_f32; CHANNELS];
        let out = stretcher.process(&input, 1.0 / 48_000.0, 3.0);
        assert!(out.samples.is_empty());
        assert!((out.source_secs_per_output_sec - 3.0).abs() < 1.0e-9);
    }

    fn noise(index: usize) -> f32 {
        let mut z = (index as u64).wrapping_mul(0x9E3779B97F4A7C15) ^ 0x5DEECE66D;
        z ^= z >> 30;
        z = z.wrapping_mul(0xBF58476D1CE4E5B9);
        z ^= z >> 27;
        z = z.wrapping_mul(0x94D049BB133111EB);
        z ^= z >> 31;
        ((z >> 40) as f32 / 8_388_608.0 - 1.0) * 0.3
    }

    fn noise_block(start: usize, frames: usize) -> Vec<f32> {
        (start..start + frames)
            .flat_map(|i| [noise(i), noise(i)])
            .collect()
    }

    // Check the actual reported source positions, including across empty outputs.
    fn check_positions(
        previous: &mut Option<(f64, f64)>,
        output: &StretchedAudio,
        input_start: usize,
        rate: u32,
    ) {
        let speed = output.source_secs_per_output_sec;
        let start = input_start as f64 + output.source_offset_secs * rate as f64;
        for i in 0..output.samples.len() / CHANNELS {
            let pos = start + i as f64 * speed;
            if let Some((last, previous_speed)) = *previous {
                let step = pos - last;
                assert!(
                    step >= -1e-6 && step <= speed.max(previous_speed) + 1.0 + 1e-6,
                    "source gap {step} at {pos}, rate {speed}, previous rate {previous_speed}"
                );
            }
            *previous = Some((pos, speed));
        }
    }

    #[test]
    fn speed_seam_1438_unity_is_bit_exact_and_catches_up_with_bounded_output() {
        for rate in [48_000, 44_100] {
            for speed in [0.25, 0.5, 0.75, 1.05, 1.25, 2.0, 3.0, 4.0] {
                let mut stretcher = TimeStretcher::new(rate);
                let block = 1024;
                let mut pos = 0;
                let mut total = 0;
                let mut previous = None;
                for _ in 0..64 {
                    let input = noise_block(pos, block);
                    let out = stretcher.process(&input, block as f64 / rate as f64, 1.0);
                    assert_eq!(out.source_offset_secs, 0.0);
                    assert_eq!(
                        out.samples.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        input.iter().map(|v| v.to_bits()).collect::<Vec<_>>()
                    );
                    check_positions(&mut previous, &out, pos, rate);
                    pos += block;
                    total += block;
                }
                let stretch_frames = 96 * block;
                let delay = stretcher.inner.input_latency() as f64
                    + stretcher.inner.output_latency() as f64 * speed;
                let discard = (delay / speed - 1.0e-9).ceil() as usize;
                let expected_stretched = (stretch_frames as f64 / speed).floor() as usize - discard;
                let before = total;
                for _ in 0..96 {
                    let out = stretcher.process(
                        &noise_block(pos, block),
                        block as f64 / rate as f64,
                        speed,
                    );
                    check_positions(&mut previous, &out, pos, rate);
                    pos += block;
                    total += out.samples.len() / CHANNELS;
                }
                assert_eq!(total - before, expected_stretched);
                let expected_pending =
                    (delay + (stretch_frames as f64 / speed).fract() * speed + 1.0e-9).floor()
                        as usize;
                let before = total;
                let mut remaining = expected_pending;
                let catch_up_limit = 2048_usize.max(block * 2);
                for i in 0..16 {
                    let input = noise_block(pos, block);
                    let out = stretcher.process(&input, block as f64 / rate as f64, 1.0);
                    assert_eq!(
                        out.samples.len() / CHANNELS,
                        block + remaining.min(catch_up_limit)
                    );
                    assert_eq!(out.source_offset_secs, -(remaining as f64) / rate as f64);
                    let first = pos - remaining;
                    for (j, frame) in out.samples.chunks_exact(CHANNELS).enumerate() {
                        if i > 0 || j >= stretcher.fade_frames() {
                            assert_eq!(frame[0].to_bits(), noise(first + j).to_bits());
                            assert_eq!(frame[1].to_bits(), noise(first + j).to_bits());
                        }
                    }
                    check_positions(&mut previous, &out, pos, rate);
                    remaining = remaining.saturating_sub(catch_up_limit);
                    pos += block;
                    total += out.samples.len() / CHANNELS;
                }
                assert_eq!(remaining, 0);
                assert_eq!(total - before, 16 * block + expected_pending);
                assert!((previous.unwrap().0 + 1.0 - pos as f64).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn speed_seam_1438_noise_has_no_silent_seams() {
        let rate = 48_000;
        let block = 1024;
        for speed in [0.5, 0.75, 1.05, 1.25, 2.0, 3.0] {
            let mut stretcher = TimeStretcher::new(rate);
            let mut output = Vec::new();
            for i in 0..240 {
                let s = if (60..160).contains(&i) { speed } else { 1.0 };
                let out = stretcher.process(
                    &noise_block(i * block, block),
                    block as f64 / rate as f64,
                    s,
                );
                output.extend(out.samples.chunks_exact(CHANNELS).map(|f| f[0]));
            }
            let mut rms: Vec<_> = output
                .chunks_exact(480)
                .map(|frames| (frames.iter().map(|v| v * v).sum::<f32>() / 480.0).sqrt())
                .collect();
            rms.sort_by(f32::total_cmp);
            assert!(
                rms[0] >= 0.5 * rms[rms.len() / 2],
                "speed {speed}: minimum RMS {}",
                rms[0]
            );
        }
    }

    #[test]
    fn speed_seam_1438_burst_positions_include_input_latency() {
        let rate = 48_000;
        let block = 1024;
        for speed in [0.5, 0.75, 1.25, 1.5, 2.0] {
            let mut stretcher = TimeStretcher::new(rate);
            let mut energy = vec![(0.0, 0.0); 110];
            for i in 0..500 {
                let pos = i * block;
                let input: Vec<f32> = (pos..pos + block)
                    .flat_map(|index| {
                        let p = index % 4800;
                        let v = if p < 480 {
                            let w = (std::f64::consts::PI * p as f64 / 480.0).sin().powi(2);
                            (w * (p as f64 * 2000.0 * std::f64::consts::TAU / rate as f64).sin()
                                * 0.8) as f32
                        } else {
                            0.0
                        };
                        [v, v]
                    })
                    .collect();
                let out = stretcher.process(
                    &input,
                    block as f64 / rate as f64,
                    if i < 40 { 1.0 } else { speed },
                );
                for (j, frame) in out.samples.chunks_exact(CHANNELS).enumerate() {
                    let p = pos as f64
                        + out.source_offset_secs * rate as f64
                        + j as f64 * out.source_secs_per_output_sec
                        - 240.0;
                    let burst = (p / 4800.0).round() as isize;
                    if (0..energy.len() as isize).contains(&burst) {
                        let weight = f64::from(frame[0]).powi(2);
                        energy[burst as usize].0 += weight * (p - burst as f64 * 4800.0);
                        energy[burst as usize].1 += weight;
                    }
                }
            }
            let centres: Vec<_> = energy[14..90]
                .iter()
                .filter(|x| x.1 > 0.0)
                .map(|(sum, weight)| sum / weight / 48.0)
                .collect();
            assert_eq!(centres.len(), 76);
            let mean_ms = centres.iter().sum::<f64>() / centres.len() as f64;
            assert!(
                mean_ms.abs() <= 3.0,
                "speed {speed}: mean position error {mean_ms} ms"
            );
        }
    }

    // Test-only accounting from returned frame counts and rates. Keep the
    // output latency frame by frame to calculate the source position independently
    // of the production settling counter and the unity catch-up calculation.
    struct SeamCheck {
        stretcher: TimeStretcher,
        pos: usize,
        heard_end: f64,
        generated_end: f64,
        delayed_rates: VecDeque<f64>,
        delayed_source_frames: f64,
        speed: f64,
        audible_until_settled: usize,
    }

    impl SeamCheck {
        fn new() -> Self {
            Self {
                stretcher: TimeStretcher::new(48_000),
                pos: 0,
                heard_end: 0.0,
                generated_end: 0.0,
                delayed_rates: VecDeque::new(),
                delayed_source_frames: 0.0,
                speed: 1.0,
                audible_until_settled: 0,
            }
        }

        fn settled(&self) -> bool {
            if self.speed == 1.0 {
                (self.pos as f64 - self.heard_end).abs() < 1e-6
            } else {
                self.audible_until_settled == 0
            }
        }

        fn push(
            &mut self,
            frames: usize,
            requested: f64,
            sample: impl Fn(usize) -> f32,
        ) -> StretchedAudio {
            let rate = self.stretcher.sample_rate;
            let input_latency = self.stretcher.inner.input_latency() as f64;
            let output_latency = self.stretcher.inner.output_latency();
            let fade = self.stretcher.fade_frames();
            let previous_speed = self.speed;
            let expected_speed = if self.settled() {
                requested
            } else {
                self.speed
            };
            let input: Vec<_> = (self.pos..self.pos + frames)
                .flat_map(|i| [sample(i); CHANNELS])
                .collect();
            let out = self
                .stretcher
                .process(&input, frames as f64 / rate as f64, requested);
            assert_eq!(out.source_secs_per_output_sec, expected_speed);
            self.speed = expected_speed;
            let count = out.samples.len() / CHANNELS;
            let reported_start = self.pos as f64 + out.source_offset_secs * rate as f64;
            let expected_delay = if self.speed == 1.0 {
                0.0
            } else {
                input_latency / rate as f64 / self.speed
            };
            assert_eq!(self.stretcher.input_delay_output_secs(), expected_delay);

            if self.speed == 1.0 {
                let expected_start = (self.heard_end - 1e-7).ceil();
                assert!((reported_start - expected_start).abs() < 1e-6);
                assert!((reported_start - self.heard_end).abs() <= 1.0 + 1e-6);
                let remaining = self.pos - expected_start as usize;
                let catch_up_limit = 2048_usize.max(frames * 2);
                assert_eq!(count, frames + remaining.min(catch_up_limit));
                let skip = if previous_speed == 1.0 { 0 } else { fade };
                for (i, frame) in out.samples.chunks_exact(CHANNELS).enumerate().skip(skip) {
                    let expected = sample(expected_start as usize + i).to_bits();
                    assert_eq!(frame[0].to_bits(), expected);
                    assert_eq!(frame[1].to_bits(), expected);
                }
                self.heard_end = reported_start + count as f64;
            } else {
                if previous_speed == 1.0 {
                    // Before audible output, the initial discard fills the delay.
                    let discard =
                        (input_latency / self.speed + output_latency as f64 - 1e-9).ceil() as usize;
                    self.generated_end = self.pos as f64 + discard as f64 * self.speed;
                    self.delayed_rates = std::iter::repeat_n(self.speed, output_latency).collect();
                    self.delayed_source_frames = output_latency as f64 * self.speed;
                    self.audible_until_settled = fade;
                } else if previous_speed != self.speed {
                    self.audible_until_settled = output_latency;
                }

                // Fractional source frames carried from earlier calls can round
                // the output count up, but no unheard unity input may be re-fed.
                let carry = (self.pos as f64 - self.generated_end).max(0.0);
                let limit = ((frames as f64 + carry) / self.speed + 1e-7).floor() as usize;
                assert!(
                    count <= limit,
                    "output {count}, limit {limit}, speed {}",
                    self.speed
                );
                if count > 0 {
                    let actual_start =
                        self.generated_end - input_latency - self.delayed_source_frames;
                    let gap = actual_start - self.heard_end;
                    assert!((-1e-6..=1.0 + 1e-6).contains(&gap), "source gap {gap}");
                    for _ in 0..count {
                        let played_rate = self.delayed_rates.pop_front().unwrap();
                        self.delayed_rates.push_back(self.speed);
                        self.delayed_source_frames += self.speed - played_rate;
                    }
                    self.generated_end += count as f64 * self.speed;
                    self.heard_end =
                        self.generated_end - input_latency - self.delayed_source_frames;
                    // During a non-unity transition the reported PTS uses the
                    // current nominal delay. When O frames have been emitted it
                    // must agree again with the independent source position.
                    if self.delayed_rates.iter().all(|&speed| speed == self.speed) {
                        let reported_end = reported_start + count as f64 * self.speed;
                        assert!((reported_end - self.heard_end).abs() <= 1e-5);
                    }
                }
                self.audible_until_settled = self.audible_until_settled.saturating_sub(count);
            }
            self.pos += frames;
            out
        }
    }

    #[test]
    fn speed_seam_1438_tiny_chunks_wait_during_discard_and_catch_up() {
        for block in [1, 4, 64] {
            let mut seam = SeamCheck::new();
            seam.push(32_768, 1.0, noise);
            seam.push(block, 3.0, noise);
            for speed in [0.5, 1.0, 0.5, 1.0] {
                let out = seam.push(block, speed, noise);
                assert!(out.samples.is_empty());
                assert_eq!(out.source_secs_per_output_sec, 3.0);
            }
            // The discard and fade finish at 3x despite requests to return to unity.
            for _ in 0..(13_312 / block + 1) {
                if seam.settled() {
                    break;
                }
                seam.push(block, 1.0, noise);
            }
            assert!(seam.settled());
            seam.push(block, 1.0, noise);
            for _ in 0..6 {
                if seam.settled() {
                    break;
                }
                let out = seam.push(block, 0.5, noise);
                assert_eq!(out.source_secs_per_output_sec, 1.0);
            }
            assert!(seam.settled());
            assert_eq!(seam.push(block, 0.5, noise).source_secs_per_output_sec, 0.5);
            // Return during the second discard, then let the latest request settle.
            for _ in 0..(8192 / block) {
                seam.push(block, 1.0, noise);
            }
            for _ in 0..16 {
                seam.push(block, 1.0, noise);
            }
            assert_eq!(seam.speed, 1.0);
            assert!(seam.settled());
            let pos = seam.pos;
            let out = seam.push(block, 1.0, noise);
            assert_eq!(out.source_offset_secs, 0.0);
            assert_eq!(out.samples, noise_block(pos, block));
        }
    }

    #[test]
    fn speed_seam_1438_quick_requests_wait_for_previous_transition() {
        for speeds in [
            vec![0.5, 3.0, 1.0],
            vec![0.5, 4.0, 1.0, 0.5],
            vec![2.0, 1.05, 1.0],
            vec![1.0, 1.25, 1.0, 0.75],
        ] {
            let mut seam = SeamCheck::new();
            for _ in 0..32 {
                seam.push(1024, speeds[0], noise);
            }
            assert!(seam.settled());
            // Exercise repeated requests during changes between stretches,
            // during unity catch-up and during subsequent discard/fade periods.
            let out = seam.push(1024, speeds[1], noise);
            assert_eq!(out.source_secs_per_output_sec, speeds[1]);
            for &speed in speeds.iter().cycle().skip(2).take(120) {
                seam.push(1024, speed, noise);
            }
            let last = *speeds.last().unwrap();
            for _ in 0..40 {
                seam.push(1024, last, noise);
            }
            assert_eq!(seam.speed, last);
            assert!(seam.settled());
        }
    }

    #[test]
    fn speed_seam_1438_drag_in_fine_steps_waits_and_preserves_positions() {
        // The catch-up duration changes which intermediate requests are
        // accepted. Keep the original block size and cover both crossings
        // with a size for which unity is reached on both sweeps.
        for (block, expected_crossings) in [(1920, 1), (2880, 2)] {
            let mut seam = SeamCheck::new();
            for _ in 0..32 {
                seam.push(block, 0.5, noise);
            }
            let mut unity_crossings = 0;
            for step in (10..=40).chain((10..40).rev()) {
                let previous_speed = seam.speed;
                let out = seam.push(block, step as f64 / 20.0, noise);
                if previous_speed != 1.0 && out.source_secs_per_output_sec == 1.0 {
                    unity_crossings += 1;
                }
            }
            assert_eq!(unity_crossings, expected_crossings);
            for _ in 0..40 {
                seam.push(block, 0.5, noise);
            }
            assert_eq!(seam.speed, 0.5);
            assert!(seam.settled());
        }
    }

    #[test]
    fn speed_seam_1438_unity_catch_up_accepts_latest_request_within_six_blocks() {
        let mut seam = SeamCheck::new();
        for _ in 0..32 {
            seam.push(1024, 3.0, noise);
        }
        let out = seam.push(1024, 1.0, noise);
        assert_eq!(out.source_secs_per_output_sec, 1.0);
        assert_eq!(
            out.samples.len() / CHANNELS,
            1024 + 2048_usize.max(1024 * 2)
        );
        for i in 1..=6 {
            let out = seam.push(1024, 0.5, noise);
            if i < 6 {
                assert_eq!(out.source_secs_per_output_sec, 1.0);
            } else {
                assert_eq!(out.source_secs_per_output_sec, 0.5);
            }
        }
    }

    #[test]
    fn speed_seam_1438_unity_catch_up_stays_within_420_ms_for_longer_blocks() {
        for block in [1024, 1152, 2048, 4096] {
            let mut seam = SeamCheck::new();
            for _ in 0..32 {
                seam.push(block, 3.0, noise);
            }
            assert!(seam.settled());
            let first = seam.push(block, 1.0, noise);
            assert_eq!(first.source_secs_per_output_sec, 1.0);
            let mut unity_frames = first.samples.len() / CHANNELS;
            for _ in 0..16 {
                let out = seam.push(block, 0.5, noise);
                if out.source_secs_per_output_sec == 0.5 {
                    break;
                }
                assert_eq!(out.source_secs_per_output_sec, 1.0);
                unity_frames += out.samples.len() / CHANNELS;
            }
            assert_eq!(seam.speed, 0.5);
            assert!(
                unity_frames <= 48_000 * 420 / 1000,
                "block {block}: {unity_frames} output frames at unity"
            );
            // Also check source-position continuity when the new stretch
            // finishes its initial discard and fade.
            for _ in 0..16 {
                if seam.settled() {
                    break;
                }
                let out = seam.push(block, 0.5, noise);
                assert_eq!(out.source_secs_per_output_sec, 0.5);
            }
            assert!(seam.settled());
        }
    }

    // The next request returns to unity only after O output frames of the
    // preceding speed have been generated. Measure that boundary from the
    // independent frame accounting, then repeat with a burst in the input.
    fn run_speed_seam(
        first: f64,
        last: f64,
        sample: impl Fn(usize) -> f32,
    ) -> (SeamCheck, Vec<f32>) {
        let mut seam = SeamCheck::new();
        let mut stretched_samples = Vec::new();
        for speed in std::iter::repeat_n(first, 32).chain(std::iter::once(last)) {
            let out = seam.push(1024, speed, &sample);
            stretched_samples.extend(out.samples.chunks_exact(CHANNELS).map(|frame| frame[0]));
        }
        for _ in 0..32 {
            if seam.settled() {
                break;
            }
            let out = seam.push(1024, 1.0, &sample);
            assert_eq!(out.source_secs_per_output_sec, last);
            stretched_samples.extend(out.samples.chunks_exact(CHANNELS).map(|frame| frame[0]));
        }
        assert!(seam.settled());
        (seam, stretched_samples)
    }

    #[test]
    fn speed_seam_1438_burst_before_or_after_return_point_is_not_repeated_or_lost() {
        let pulse_frames = 96;
        for (first, last) in [(0.5, 3.0), (2.0, 1.05)] {
            let (reference, _) = run_speed_seam(first, last, |_| 0.0);
            // Allow for the input window spread, the seam fade and the burst width.
            let margin = reference.stretcher.inner.input_latency()
                + reference.stretcher.fade_frames()
                + pulse_frames;
            for already_heard in [true, false] {
                let boundary = reference.heard_end.round() as usize;
                let marker = if already_heard {
                    boundary - margin
                } else {
                    boundary + margin
                };
                let sample = |i| {
                    if (marker..marker + pulse_frames).contains(&i) {
                        0.5_f32
                    } else {
                        0.0
                    }
                };
                let (mut seam, stretched_samples) = run_speed_seam(first, last, &sample);
                assert!(marker + pulse_frames <= seam.pos);
                if already_heard {
                    assert!(stretched_samples.iter().any(|v| v.abs() > 1e-4));
                }
                let mut returned_pulse_frames = 0;
                let mut returned_pulses = 0;
                let mut in_pulse = false;
                for index in 0..16 {
                    let out = seam.push(1024, 1.0, &sample);
                    let skip = if index == 0 {
                        seam.stretcher.fade_frames()
                    } else {
                        0
                    };
                    for frame in out.samples.chunks_exact(CHANNELS).skip(skip) {
                        assert_eq!(frame[0], frame[1]);
                        assert!(frame[0] == 0.0 || frame[0] == 0.5);
                        if frame[0] == 0.5 {
                            if !in_pulse {
                                returned_pulses += 1;
                            }
                            returned_pulse_frames += 1;
                        }
                        in_pulse = frame[0] == 0.5;
                    }
                }
                assert_eq!(
                    returned_pulse_frames,
                    if already_heard { 0 } else { pulse_frames }
                );
                assert_eq!(returned_pulses, if already_heard { 0 } else { 1 });
                assert!(seam.settled());
            }
        }
    }

    #[test]
    fn speed_seam_1438_fractional_output_carry_preserves_source_duration_on_speed_change() {
        let mut seam = SeamCheck::new();
        for _ in 0..8 {
            seam.push(1024, 0.6, noise);
        }
        assert!(seam.settled());
        seam.push(1, 4.0, noise);
        for _ in 0..32 {
            seam.push(1024, 1.0, noise);
        }
        assert_eq!(seam.speed, 1.0);
        assert!(seam.settled());
    }

    #[test]
    fn speed_seam_1438_reset_clears_previous_track_history() {
        let mut stretcher = TimeStretcher::new(44_100);
        let nonzero = vec![0.5; 32_768 * CHANNELS];
        stretcher.process(&nonzero, 32_768.0 / 44_100.0, 1.0);
        stretcher.process(&nonzero, 32_768.0 / 44_100.0, 2.0);
        // Begin another transition, then reset before its output settles.
        stretcher.process(&nonzero[..2], 1.0 / 44_100.0, 3.0);
        stretcher.reset();
        assert_eq!(stretcher.input_delay_output_secs(), 0.0);
        let zero = vec![0.0; 32_768 * CHANNELS];
        let out = stretcher.process(&zero, 32_768.0 / 44_100.0, 0.75);
        assert_eq!(out.source_secs_per_output_sec, 0.75);
        assert!(!out.samples.is_empty());
        assert!(out.samples.iter().all(|v| *v == 0.0));
        let out = stretcher.process(&zero, 32_768.0 / 44_100.0, 1.0);
        assert!(out.samples.iter().all(|v| *v == 0.0));
    }
}
