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
const UNITY_CATCH_UP_FRAMES: usize = 2048;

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
        unheard_frames: f64,
    },
}

pub(crate) struct TimeStretcher {
    inner: signalsmith_stretch::Stretch,
    sample_rate: u32,
    output_frame_remainder: f64,
    mode: StretchMode,
    history: VecDeque<[f32; CHANNELS]>,
    history_frames: usize,
    // Output still in the stretcher's output latency, in output-frame order.
    // Adjacent runs at the same speed share one entry.
    recent_output: VecDeque<(usize, f64)>,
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
            recent_output: VecDeque::new(),
            fade_from: Vec::new(),
            faded_frames: 0,
        }
    }

    pub fn reset(&mut self) {
        self.inner.reset();
        self.output_frame_remainder = 0.0;
        self.mode = StretchMode::Unity { unheard_frames: 0 };
        self.history.clear();
        self.recent_output.clear();
        self.fade_from.clear();
        self.faded_frames = 0;
    }

    pub(crate) fn input_delay_output_secs(&self, speed: f64) -> f64 {
        if (speed - 1.0).abs() <= BYPASS_EPSILON {
            0.0
        } else {
            self.inner.input_latency() as f64 / self.sample_rate as f64 / speed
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
        self.remember_output(output_frames, speed);
        output
    }

    fn remember_output(&mut self, frames: usize, speed: f64) {
        if frames == 0 {
            return;
        }
        if let Some((last_frames, last_speed)) = self.recent_output.back_mut()
            && *last_speed == speed
        {
            *last_frames += frames;
        } else {
            self.recent_output.push_back((frames, speed));
        }
        let total: usize = self.recent_output.iter().map(|(frames, _)| *frames).sum();
        let mut excess = total.saturating_sub(self.inner.output_latency());
        while excess > 0 {
            let (frames, _) = self.recent_output.front_mut().unwrap();
            let cut = excess.min(*frames);
            *frames -= cut;
            excess -= cut;
            if *frames == 0 {
                self.recent_output.pop_front();
            }
        }
    }

    fn warm_up(&mut self, unheard_frames: usize, speed: f64) {
        let audible_history_frames = self.history.len() - unheard_frames;
        let warm_frames = ((WARM_OUTPUT_SECS * self.sample_rate as f64 * speed).round() as usize)
            .min(audible_history_frames);
        let seek_frames = audible_history_frames - warm_frames;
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
        self.recent_output.clear();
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
            StretchMode::Stretching { unheard_frames, .. } => (
                // Start at the first whole source frame after the stretched
                // output. Rounding up the lag could repeat a fractional frame.
                (unheard_frames + 1.0e-9).floor() as usize,
                self.faded_frames > 0,
            ),
        };
        let input_frames = input.len() / CHANNELS;
        let catch_up = unheard_frames.min(UNITY_CATCH_UP_FRAMES);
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
        speed: f64,
    ) -> StretchedAudio {
        let speed = clamp_playback_speed(speed);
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
        let (restart, unheard_frames, mut discard_remaining) = match self.mode {
            StretchMode::Unity { unheard_frames } => (true, unheard_frames as f64, 0),
            StretchMode::Stretching {
                speed: previous_speed,
                discard_remaining,
                unheard_frames,
            } => (
                self.faded_frames == 0 && previous_speed != speed,
                unheard_frames,
                discard_remaining,
            ),
        };
        let pending;
        let feed = if restart {
            let unheard = unheard_frames.round() as usize;
            self.warm_up(unheard, speed);
            // A fractional output frame must not put the first audible sample
            // before the source interval that has already been heard.
            discard_remaining = (full_delay / speed - 1.0e-9).ceil() as usize;
            let mut samples = self.unheard_samples(unheard);
            samples.extend_from_slice(input);
            pending = samples;
            pending.as_slice()
        } else {
            if let StretchMode::Stretching {
                speed: previous_speed,
                ..
            } = self.mode
                && previous_speed != speed
            {
                // Preserve the unprocessed source duration when changing the
                // unit of the fractional output frame.
                self.output_frame_remainder *= previous_speed / speed;
            }
            input
        };
        // Retain the sub-frame source offset when output length is rounded, including
        // calls that produce no output yet. This avoids per-block PTS sawtooth.
        let mut source_offset_frames = -full_delay - self.output_frame_remainder * speed;
        if restart {
            source_offset_frames -= unheard_frames.round();
        }
        let fade_frames = self.fade_frames();
        if self.fade_from.len() < fade_frames {
            self.fade_from.extend(
                feed.chunks_exact(CHANNELS)
                    .take(fade_frames - self.fade_from.len())
                    .map(|f| [f[0], f[1]]),
            );
        }
        let mut output = self.stretch_frames(feed, speed);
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
        let unheard_frames = if self.faded_frames == 0 {
            unheard_frames + input_frames as f64
        } else {
            // The output latency can contain frames produced at earlier speeds.
            // Count their actual source durations rather than using the latest speed.
            debug_assert_eq!(
                self.recent_output
                    .iter()
                    .map(|(frames, _)| *frames)
                    .sum::<usize>(),
                self.inner.output_latency(),
            );
            self.inner.input_latency() as f64
                + self
                    .recent_output
                    .iter()
                    .map(|(frames, speed)| *frames as f64 * speed)
                    .sum::<f64>()
                + self.output_frame_remainder * speed
        };
        self.remember(input);
        self.mode = StretchMode::Stretching {
            speed,
            discard_remaining,
            unheard_frames,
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

        // Use the requested playback speed for per-chunk PTS rate. Deriving the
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
                for i in 0..16 {
                    let input = noise_block(pos, block);
                    let out = stretcher.process(&input, block as f64 / rate as f64, 1.0);
                    assert_eq!(
                        out.samples.len() / CHANNELS,
                        block + remaining.min(UNITY_CATCH_UP_FRAMES)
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
                    remaining = remaining.saturating_sub(UNITY_CATCH_UP_FRAMES);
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

    #[test]
    fn speed_seam_1438_tiny_chunks_restart_during_discard_and_catch_up() {
        let rate = 48_000;
        for block in [1, 4, 64] {
            let mut stretcher = TimeStretcher::new(rate);
            let mut previous = None;
            let mut pos = 0;
            let mut previous_speed = 1.0;
            let mut emit = |stretcher: &mut TimeStretcher, frames: usize, speed: f64| {
                let out = stretcher.process(
                    &noise_block(pos, frames),
                    frames as f64 / rate as f64,
                    speed,
                );
                check_positions(&mut previous, &out, pos, rate);
                if speed == 1.0 {
                    assert!(out.samples.len() / CHANNELS <= frames + UNITY_CATCH_UP_FRAMES);
                    let first =
                        (pos as f64 + out.source_offset_secs * rate as f64).round() as usize;
                    let skip = if previous_speed == 1.0 {
                        0
                    } else {
                        stretcher.fade_frames()
                    };
                    for (i, frame) in out.samples.chunks_exact(CHANNELS).enumerate().skip(skip) {
                        assert_eq!(frame[0].to_bits(), noise(first + i).to_bits());
                        assert_eq!(frame[1].to_bits(), noise(first + i).to_bits());
                    }
                }
                previous_speed = speed;
                pos += frames;
                out
            };
            emit(&mut stretcher, 32_768, 1.0);
            for _ in 0..2 {
                assert!(emit(&mut stretcher, block, 3.0).samples.is_empty());
            }
            for _ in 0..2 {
                assert!(emit(&mut stretcher, block, 0.5).samples.is_empty());
            }
            let out = emit(&mut stretcher, block, 1.0);
            assert_eq!(out.samples.len() / CHANNELS, block * 5);
            assert_eq!(out.samples, noise_block(32_768, block * 5));
            // Long enough to start stretching, then resume stretching during unity catch-up.
            for _ in 0..(13_312 / block) {
                emit(&mut stretcher, block, 3.0);
            }
            for _ in 0..2 {
                emit(&mut stretcher, block, 1.0);
            }
            for _ in 0..2 {
                emit(&mut stretcher, block, 0.5);
            }
            for _ in 0..16 {
                emit(&mut stretcher, block, 1.0);
            }
            let final_output = emit(&mut stretcher, block, 1.0);
            assert_eq!(final_output.source_offset_secs, 0.0);
            assert_eq!(final_output.samples, noise_block(pos - block, block));
            assert!((previous.unwrap().0 + 1.0 - pos as f64).abs() < 1e-6);
        }
    }

    struct TestSpeedSeam {
        stretcher: TimeStretcher,
        input_end: usize,
        heard_end: f64,
        stretched_samples: Vec<f32>,
    }

    fn run_speed_seam(
        first_speed: f64,
        first_blocks: usize,
        last_speed: f64,
        last_blocks: usize,
        sample: impl Fn(usize) -> f32,
    ) -> TestSpeedSeam {
        let rate = 48_000;
        let block = 1024;
        let mut stretcher = TimeStretcher::new(rate);
        stretcher.reset();
        let input_latency = stretcher.inner.input_latency() as f64;
        let output_latency = stretcher.inner.output_latency();
        let initial_discard =
            (input_latency / first_speed + output_latency as f64 - 1e-9).ceil() as usize;
        let mut pos = 0;
        let mut individual_output_rates = Vec::new();
        let mut stretched_samples = Vec::new();
        let mut generated_source_frames = initial_discard as f64 * first_speed;
        for (speed, blocks) in [(first_speed, first_blocks), (last_speed, last_blocks)] {
            for _ in 0..blocks {
                let input: Vec<_> = (pos..pos + block)
                    .flat_map(|i| [sample(i); CHANNELS])
                    .collect();
                let output = stretcher.process(&input, block as f64 / rate as f64, speed);
                individual_output_rates
                    .extend(std::iter::repeat_n(speed, output.samples.len() / CHANNELS));
                stretched_samples
                    .extend(output.samples.chunks_exact(CHANNELS).map(|frame| frame[0]));
                generated_source_frames += (output.samples.len() / CHANNELS) as f64 * speed;
                pos += block;
            }
            // The initial discard must be complete before changing speed.
            assert!(individual_output_rates.len() >= output_latency);
        }
        // Independent frame-by-frame accounting from returned audio lengths. The
        // first audible run already exceeded the output latency, so discarded
        // output no longer contributes to the last O frames.
        assert!((-1e-8..last_speed + 1e-8).contains(&(pos as f64 - generated_source_frames)));
        let delayed_source_frames = individual_output_rates
            .iter()
            .rev()
            .take(output_latency)
            .sum::<f64>();
        TestSpeedSeam {
            stretcher,
            input_end: pos,
            heard_end: generated_source_frames - input_latency - delayed_source_frames,
            stretched_samples,
        }
    }

    #[test]
    fn speed_seam_1438_return_uses_output_rate_history_after_quick_speed_changes() {
        let rate = 48_000;
        let block = 1024;
        for (first, first_blocks, last, last_blocks) in [
            (0.5, 7, 3.0, 1),
            (0.5, 7, 3.0, 2),
            (0.5, 7, 3.0, 8),
            (0.5, 7, 4.0, 1),
            (0.5, 7, 4.0, 2),
            (0.5, 7, 4.0, 8),
            (2.0, 32, 1.05, 1),
            (0.5, 7, 0.95, 1),
        ] {
            let TestSpeedSeam {
                mut stretcher,
                input_end,
                heard_end,
                ..
            } = run_speed_seam(first, first_blocks, last, last_blocks, noise);
            let mut pos = input_end;
            let mut next = None;
            for index in 0..16 {
                let input = noise_block(pos, block);
                let out = stretcher.process(&input, block as f64 / rate as f64, 1.0);
                let start = pos as f64 + out.source_offset_secs * rate as f64;
                if let Some(next) = next {
                    assert!((start - next).abs() < 1e-6);
                } else {
                    assert!(
                        (start - heard_end).abs() <= 1.0 + 1e-8,
                        "{first} -> {last}, {last_blocks} blocks: {start} vs {heard_end}"
                    );
                }
                assert!(out.samples.len() / CHANNELS <= block + UNITY_CATCH_UP_FRAMES);
                let skip = if index == 0 {
                    stretcher.fade_frames()
                } else {
                    0
                };
                for (i, frame) in out.samples.chunks_exact(CHANNELS).enumerate().skip(skip) {
                    let expected = noise(start.round() as usize + i).to_bits();
                    assert_eq!(frame[0].to_bits(), expected);
                    assert_eq!(frame[1].to_bits(), expected);
                }
                next = Some(start + (out.samples.len() / CHANNELS) as f64);
                pos += block;
            }
            assert!((next.unwrap() - pos as f64).abs() < 1e-6);
            let input = noise_block(pos, block);
            let out = stretcher.process(&input, block as f64 / rate as f64, 1.0);
            assert_eq!(out.source_offset_secs, 0.0);
            assert_eq!(out.samples, input);
        }
    }

    #[test]
    fn speed_seam_1438_burst_before_or_after_return_point_is_not_repeated_or_lost() {
        let rate = 48_000;
        let block = 1024;
        let pulse_frames = 96;
        for (first, last) in [(0.5, 3.0), (2.0, 1.05)] {
            let reference = run_speed_seam(first, 32, last, 1, |_| 0.0);
            // Guard by the input window delay plus the seam fade and burst width,
            // so the burst lies well away from the transition and window spread.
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
                let TestSpeedSeam {
                    mut stretcher,
                    input_end,
                    stretched_samples,
                    ..
                } = run_speed_seam(first, 32, last, 1, &sample);
                assert!(marker + pulse_frames <= input_end);
                if already_heard {
                    assert!(stretched_samples.iter().any(|v| v.abs() > 1e-4));
                }
                let mut pos = input_end;
                let mut returned_pulse_frames = 0;
                let mut returned_pulses = 0;
                let mut in_pulse = false;
                for index in 0..16 {
                    let input: Vec<_> = (pos..pos + block)
                        .flat_map(|i| [sample(i); CHANNELS])
                        .collect();
                    let out = stretcher.process(&input, block as f64 / rate as f64, 1.0);
                    let skip = if index == 0 {
                        stretcher.fade_frames()
                    } else {
                        0
                    };
                    let audible = out.samples.chunks_exact(CHANNELS).skip(skip);
                    for frame in audible {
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
                    pos += block;
                }
                assert_eq!(
                    returned_pulse_frames,
                    if already_heard { 0 } else { pulse_frames }
                );
                assert_eq!(returned_pulses, if already_heard { 0 } else { 1 });
            }
        }
    }

    #[test]
    fn speed_seam_1438_constant_rate_output_history_matches_nominal_delay() {
        let rate = 48_000;
        for speed in [0.25, 0.5, 0.95, 1.05, 1.25, 3.0, 4.0] {
            let mut stretcher = TimeStretcher::new(rate);
            let output_latency = stretcher.inner.output_latency();
            let input_latency = stretcher.inner.input_latency();
            let mut pos = 0;
            for frames in [1024; 24].into_iter().chain([1, 4, 64]) {
                let out = stretcher.process(
                    &noise_block(pos, frames),
                    frames as f64 / rate as f64,
                    speed,
                );
                pos += frames;
                let total: usize = stretcher
                    .recent_output
                    .iter()
                    .map(|(frames, _)| *frames)
                    .sum();
                assert!(total <= output_latency);
                if !out.samples.is_empty() {
                    assert_eq!(total, output_latency);
                    let StretchMode::Stretching { unheard_frames, .. } = stretcher.mode else {
                        panic!("expected stretching mode");
                    };
                    let expected = input_latency as f64
                        + output_latency as f64 * speed
                        + stretcher.output_frame_remainder * speed;
                    assert!((unheard_frames - expected).abs() < 1e-8);
                }
            }
            assert_eq!(
                stretcher
                    .recent_output
                    .iter()
                    .map(|(frames, _)| *frames)
                    .sum::<usize>(),
                output_latency,
            );
            stretcher.reset();
            assert!(stretcher.recent_output.is_empty());
        }
    }

    #[test]
    fn speed_seam_1438_fractional_output_carry_preserves_source_duration_on_speed_change() {
        let rate = 48_000;
        let first_speed = 0.6;
        let last_speed = 4.0;
        let mut stretcher = TimeStretcher::new(rate);
        let input_latency = stretcher.inner.input_latency();
        let output_latency = stretcher.inner.output_latency();
        let discard =
            (input_latency as f64 / first_speed + output_latency as f64 - 1e-9).ceil() as usize;
        let first_frames = ((discard + 1) as f64 * first_speed).ceil() as usize;
        let first = stretcher.process(
            &noise_block(0, first_frames),
            first_frames as f64 / rate as f64,
            first_speed,
        );
        assert_eq!(first.samples.len() / CHANNELS, 1);
        let last = stretcher.process(&noise_block(first_frames, 1), 1.0 / rate as f64, last_speed);
        assert!(last.samples.is_empty());
        let pos = first_frames + 1;
        let heard_end = (discard + 1) as f64 * first_speed
            - input_latency as f64
            - output_latency as f64 * first_speed;
        let out = stretcher.process(&noise_block(pos, 1024), 1024.0 / rate as f64, 1.0);
        let start = pos as f64 + out.source_offset_secs * rate as f64;
        assert_eq!(start.round() as usize, heard_end.ceil() as usize);
        for (i, frame) in out
            .samples
            .chunks_exact(CHANNELS)
            .enumerate()
            .skip(stretcher.fade_frames())
        {
            let expected = noise(start.round() as usize + i).to_bits();
            assert_eq!(frame[0].to_bits(), expected);
            assert_eq!(frame[1].to_bits(), expected);
        }
    }

    #[test]
    fn speed_seam_1438_reset_clears_previous_track_history() {
        let mut stretcher = TimeStretcher::new(44_100);
        let nonzero = vec![0.5; 32_768 * CHANNELS];
        stretcher.process(&nonzero, 32_768.0 / 44_100.0, 1.0);
        stretcher.process(&nonzero, 32_768.0 / 44_100.0, 2.0);
        stretcher.reset();
        let zero = vec![0.0; 32_768 * CHANNELS];
        let out = stretcher.process(&zero, 32_768.0 / 44_100.0, 0.75);
        assert!(!out.samples.is_empty());
        assert!(out.samples.iter().all(|v| *v == 0.0));
        let out = stretcher.process(&zero, 32_768.0 / 44_100.0, 1.0);
        assert!(out.samples.iter().all(|v| *v == 0.0));
    }
}
