//! Pump-owned stem substitution, upstream of speed changes and the limiter.

use super::stem_source::{StemBlock, StemBlockSource};
use crate::stem::opus::{INITIAL_PADDING, OPUS_RATE, OpusReader, PACKET_FRAMES};
use crate::stem::{StemData, StemError, ffmpeg_error};
use ffmpeg_the_third as ffmpeg;
use music_core::stem::Stereo;
use std::sync::Arc;

const PREROLL_PACKETS: usize = 8;
const PREROLL_FRAMES: usize = PREROLL_PACKETS * PACKET_FRAMES;
const MIX_BATCH: usize = 1024;
// Seek trimming rounds up by one output sample (plus floating-point error).
// Compare against the original anchor every time so the tolerated error cannot accumulate.
const CONTINUITY_TOLERANCE_SAMPLES: f64 = 1.5;
// Input quantum independent of the raw frame partition. At most one quantum
// of extra mixed input is queued, in addition to swr filter history.
const RESAMPLE_BATCH: usize = 64;

#[derive(Clone, Copy)]
struct Ramp {
    start: f32,
    target: f32,
    elapsed: usize,
    length: usize,
}
impl Ramp {
    fn at(value: f32) -> Self {
        Self {
            start: value,
            target: value,
            elapsed: 0,
            length: 0,
        }
    }
    fn value(self) -> f32 {
        if self.elapsed >= self.length {
            self.target
        } else {
            self.start + (self.target - self.start) * (self.elapsed as f32 / self.length as f32)
        }
    }
    fn retarget(&mut self, target: f32, length: usize) {
        if target != self.target {
            *self = Self {
                start: self.value(),
                target,
                elapsed: 0,
                length,
            };
        }
    }
    fn advance(&mut self) -> f32 {
        self.elapsed = (self.elapsed + 1).min(self.length);
        self.value()
    }
    fn remaining(self) -> usize {
        self.length - self.elapsed
    }
}

struct PacketReader {
    data: Arc<StemData>,
    readers: Vec<OpusReader>,
    packets: Vec<[Stereo; PACKET_FRAMES]>,
    next_packet: usize,
    position: i64,
}
impl PacketReader {
    fn new(data: Arc<StemData>) -> Result<Self, StemError> {
        if !matches!(data.parts.len(), 2 | 4) {
            return Err(StemError::other("invalid stem part count"));
        }
        let readers = (0..data.parts.len())
            .map(|i| OpusReader::new(Arc::clone(&data), i))
            .collect::<Result<Vec<_>, _>>()?;
        let packets = vec![[[0.0; 2]; PACKET_FRAMES]; readers.len()];
        Ok(Self {
            data,
            readers,
            packets,
            next_packet: 0,
            position: 0,
        })
    }
    fn seek(&mut self, position: i64, preroll: usize) -> Result<(), StemError> {
        self.position = position;
        let frame = position.max(0).min(self.data.frames_48k as i64) as usize;
        let first = ((frame + INITIAL_PADDING) / PACKET_FRAMES).saturating_sub(preroll);
        for reader in &mut self.readers {
            reader.seek(first)?;
        }
        self.next_packet = first;
        Ok(())
    }
    fn mix(&mut self, output: &mut [Stereo], gains: &mut [Ramp; 4]) -> Result<(), StemError> {
        for sample in output {
            let weights = std::array::from_fn::<_, 4, _>(|i| gains[i].advance());
            *sample = [0.0; 2];
            if self.position >= 0 && self.position < self.data.frames_48k as i64 {
                let padded = self.position as usize + INITIAL_PADDING;
                let packet = padded / PACKET_FRAMES;
                while self.next_packet <= packet {
                    for (reader, pcm) in self.readers.iter_mut().zip(&mut self.packets) {
                        if !reader.next(pcm)? {
                            return Err(StemError::other("truncated stem packets"));
                        }
                    }
                    self.next_packet += 1;
                }
                let offset = padded % PACKET_FRAMES;
                for (pcm, gain) in self.packets.iter().zip(weights) {
                    sample[0] += pcm[offset][0] * gain;
                    sample[1] += pcm[offset][1] * gain;
                }
            }
            self.position = self.position.saturating_add(1);
        }
        Ok(())
    }
}

/// swr sees just one packed stereo stream. Its excess output is kept across
/// calls, so every call consumes exactly the requested number of output frames.
struct RateConverter {
    context: ffmpeg::software::resampling::Context,
    input: Vec<Stereo>,
    converted: Vec<Stereo>,
    consumed: usize,
}
impl RateConverter {
    fn context(rate: u32) -> Result<ffmpeg::software::resampling::Context, StemError> {
        let packed = ffmpeg::format::sample::Sample::F32(ffmpeg::format::sample::Type::Packed);
        ffmpeg::software::resampling::Context::get2(
            packed,
            ffmpeg::ChannelLayout::STEREO,
            OPUS_RATE,
            packed,
            ffmpeg::ChannelLayout::STEREO,
            rate,
        )
        .map_err(ffmpeg_error)
    }
    fn new(rate: u32) -> Result<Self, StemError> {
        Ok(Self {
            context: Self::context(rate)?,
            input: Vec::new(),
            converted: Vec::new(),
            consumed: 0,
        })
    }
    fn reset(&mut self, rate: u32) -> Result<(), StemError> {
        self.context = Self::context(rate)?;
        self.converted.clear();
        self.consumed = 0;
        Ok(())
    }
    fn render(
        &mut self,
        reader: &mut PacketReader,
        gains: &mut [Ramp; 4],
        output: &mut [Stereo],
    ) -> Result<(), StemError> {
        let mut written = 0;
        while written < output.len() {
            let available = self.converted.len() - self.consumed;
            if available != 0 {
                let take = available.min(output.len() - written);
                output[written..written + take]
                    .copy_from_slice(&self.converted[self.consumed..self.consumed + take]);
                self.consumed += take;
                written += take;
                continue;
            }
            // Fixed small input batches make the filter history and any
            // surplus identical at every output position, regardless of how
            // the caller partitions raw frames. Never resample an entire part.
            let count = RESAMPLE_BATCH;
            self.input.resize(count, [0.0; 2]);
            reader.mix(&mut self.input, gains)?;
            let capacity = unsafe {
                ffmpeg::ffi::swr_get_out_samples(self.context.as_mut_ptr(), count as i32)
            };
            if capacity < 0 {
                return Err(ffmpeg_error(ffmpeg::Error::from(capacity)));
            }
            self.converted.resize(capacity.max(1) as usize, [0.0; 2]);
            let input = [self.input.as_ptr().cast::<u8>()];
            let dest = [self.converted.as_mut_ptr().cast::<u8>()];
            // Packed f32 stereo, both arrays have one plane and their buffers
            // remain alive for the entire synchronous swr_convert call.
            let produced = unsafe {
                ffmpeg::ffi::swr_convert(
                    self.context.as_mut_ptr(),
                    dest.as_ptr(),
                    capacity.max(1),
                    input.as_ptr(),
                    count as i32,
                )
            };
            if produced < 0 {
                return Err(ffmpeg_error(ffmpeg::Error::from(produced)));
            }
            self.converted.truncate(produced as usize);
            self.consumed = 0;
        }
        Ok(())
    }
}

fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

struct Reading {
    reader: PacketReader,
    converter: Option<RateConverter>,
    anchor_48k: i64,
    output_frames: u64,
    /// Playback time of the anchor. NaN asks for a fresh position.
    anchor_pts: f64,
}
impl Reading {
    fn new(data: Arc<StemData>) -> Result<Self, StemError> {
        Ok(Self {
            reader: PacketReader::new(data)?,
            converter: None,
            anchor_48k: 0,
            output_frames: 0,
            anchor_pts: f64::NAN,
        })
    }
    fn reposition(
        &mut self,
        pts: f64,
        rate: u32,
        gains: &[Ramp; 4],
        scratch: &mut Vec<Stereo>,
    ) -> Result<(), StemError> {
        let target = ((pts - self.reader.data.origin_secs) * OPUS_RATE as f64).round() as i64;
        self.anchor_48k = target;
        self.output_frames = 0;
        self.anchor_pts = pts;
        if rate == OPUS_RATE {
            self.converter = None;
            return self.reader.seek(target, PREROLL_PACKETS);
        }
        // The warmup interval has an integral number of input AND output
        // frames, so discarding it lands exactly on the requested 48 kHz sample.
        let quantum = OPUS_RATE as usize / gcd(OPUS_RATE as usize, rate as usize);
        let warmup = PREROLL_FRAMES.div_ceil(quantum) * quantum;
        self.reader.seek(target.saturating_sub(warmup as i64), 0)?;
        let mut converter = match self.converter.take() {
            Some(mut converter) => {
                converter.reset(rate)?;
                converter
            }
            None => RateConverter::new(rate)?,
        };
        let mut remaining = warmup * rate as usize / OPUS_RATE as usize;
        let mut steady = gains.map(|gain| Ramp::at(gain.value()));
        while remaining != 0 {
            let count = remaining.min(MIX_BATCH);
            scratch.resize(count, [0.0; 2]);
            converter.render(&mut self.reader, &mut steady, scratch)?;
            remaining -= count;
        }
        self.converter = Some(converter);
        Ok(())
    }
    fn render(
        &mut self,
        rate: u32,
        gains: &mut [Ramp; 4],
        output: &mut [Stereo],
    ) -> Result<(), StemError> {
        if let Some(converter) = &mut self.converter {
            converter.render(&mut self.reader, gains, output)?;
        } else {
            self.reader.mix(output, gains)?;
        }
        // A resampling filter can ring across the real endpoints; the cache
        // contract is silence outside the unpadded interval, even at other rates.
        let end = self.reader.data.frames_48k as i128 * i128::from(rate);
        for (i, sample) in output.iter_mut().enumerate() {
            let position = i128::from(self.anchor_48k) * i128::from(rate)
                + (i128::from(self.output_frames) + i as i128) * i128::from(OPUS_RATE);
            if position < 0 || position >= end {
                *sample = [0.0; 2];
            }
        }
        self.output_frames += output.len() as u64;
        Ok(())
    }
}

/// One instance per pump, at its fixed output rate. No ownership of the raw
/// queue, clocks or playback requests. The caller handles Lookup and errors.
pub(crate) struct StemMixer {
    rate: u32,
    context: Option<(usize, u64)>,
    reading: Option<Reading>,
    blend: Ramp,
    gains: [Ramp; 4],
    mixed: Vec<Stereo>,
    warmup: Vec<Stereo>,
}
impl StemMixer {
    pub fn new(rate: u32) -> Self {
        assert!(rate > 0);
        Self {
            rate,
            context: None,
            reading: None,
            blend: Ramp::at(0.0),
            gains: [Ramp::at(1.0); 4],
            mixed: Vec::new(),
            warmup: Vec::new(),
        }
    }

    pub fn process(
        &mut self,
        samples: &mut [f32],
        pts_secs: f64,
        stream_index: usize,
        seek_serial: u64,
        block: &StemBlock,
    ) -> Result<(), Arc<StemData>> {
        assert_eq!(samples.len() % 2, 0);
        if samples.is_empty() {
            return Ok(());
        }
        let context = (stream_index, seek_serial);
        let previous_context = self.context;
        let fresh_context = previous_context != Some(context);
        self.context = Some(context);
        let ready = match &block.source {
            StemBlockSource::Mix(data) => Some(data),
            StemBlockSource::Original => None,
        };
        if fresh_context {
            if let Some(reading) = self.reading.as_mut() {
                // A different serial forces a fresh decode even if the PTS is identical.
                reading.anchor_pts = f64::NAN;
            }
            if ready.is_none() || previous_context.is_none_or(|(stream, _)| stream != stream_index)
            {
                self.reading = None;
            }
            self.blend = Ramp::at(if ready.is_some() { 1.0 } else { 0.0 });
            self.gains = block.levels.gains.map(Ramp::at);
        }
        let target = if ready.is_some() { 1.0 } else { 0.0 };
        self.blend
            .retarget(target, (self.rate as usize * 20).div_ceil(1000));
        if self.blend.value() == 0.0 && self.blend.target == 0.0 {
            self.reading = None;
            return Ok(());
        }
        let count = samples.len() / 2;
        #[cfg(all(test, windows))]
        super::audio::effects_pump_test_point(super::audio::EffectsPumpTestPoint::StemMix);
        let result = self.prepare_mix(ready, pts_secs, count, block.levels.gains);
        if result.is_err() {
            let data = ready
                .cloned()
                .or_else(|| {
                    self.reading
                        .as_ref()
                        .map(|reading| reading.reader.data.clone())
                })
                .expect("active blend owns stem data");
            self.reading = None;
            self.blend = Ramp::at(0.0);
            return Err(data);
        }
        // No raw sample has been touched until the entire decoded replacement
        // is available. In particular a decode error leaves this block intact.
        for (raw, mixed) in samples.chunks_exact_mut(2).zip(&self.mixed) {
            let alpha = self.blend.advance();
            if alpha == 1.0 {
                raw.copy_from_slice(mixed);
            } else if alpha != 0.0 {
                for channel in 0..2 {
                    raw[channel] = raw[channel] * (1.0 - alpha) + mixed[channel] * alpha;
                }
            }
        }
        if self.blend.value() == 0.0 && self.blend.target == 0.0 {
            self.reading = None;
        }
        Ok(())
    }

    fn prepare_mix(
        &mut self,
        ready: Option<&Arc<StemData>>,
        pts: f64,
        count: usize,
        targets: [f32; 4],
    ) -> Result<(), StemError> {
        if !pts.is_finite() {
            return Err(StemError::other("invalid stem playback timestamp"));
        }
        if let Some(data) = ready {
            if self
                .reading
                .as_ref()
                .is_none_or(|reading| !Arc::ptr_eq(&reading.reader.data, data))
            {
                self.reading = Some(Reading::new(Arc::clone(data))?);
                self.gains = targets.map(Ramp::at);
            }
        }
        let reading = self
            .reading
            .as_mut()
            .ok_or_else(|| StemError::other("missing stem reader"))?;
        // Always from the anchor: small gaps must not add up unnoticed.
        let expected = reading.anchor_pts + reading.output_frames as f64 / self.rate as f64;
        if !((expected - pts).abs() < CONTINUITY_TOLERANCE_SAMPLES / self.rate as f64) {
            reading.reposition(pts, self.rate, &self.gains, &mut self.warmup)?;
        }
        for (gain, target) in self.gains.iter_mut().zip(targets) {
            gain.retarget(target, OPUS_RATE as usize / 100);
        }
        let render_count = if self.blend.target == 0.0 {
            count.min(self.blend.remaining())
        } else {
            count
        };
        self.mixed.resize(render_count, [0.0; 2]);
        reading.render(self.rate, &mut self.gains, &mut self.mixed)
    }
}

#[cfg(test)]
mod tests;
