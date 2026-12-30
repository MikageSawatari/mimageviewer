use std::path::Path;
use std::sync::atomic::AtomicBool;

use ffmpeg::format::sample::{Sample, Type};
use ffmpeg::software::resampling::Context;
use ffmpeg::util::frame::audio::Audio;
use ffmpeg_the_third as ffmpeg;
use music_core::stem::{RATE, Stereo};

use crate::audio_decode::{discard_unselected_streams, open_audio_stream_decoder};
use crate::video::audio_resample_timeline::AudioResampleTimeline;
use crate::video::decoder::{
    FastDownmixToStereo, audio_frame_timestamp, normalize_audio_input_layout,
};
use crate::video::media_timeline::MediaTimeline;

use super::{StemError, check_cancel, ffmpeg_error};

const MAX_FRAMES: usize = 2 * 60 * 60 * RATE;
pub(super) const PACKED: Sample = Sample::F32(Type::Packed);

fn allocate_stereo_frame(samples: usize, rate: u32) -> Result<Audio, StemError> {
    let mut frame = Audio::empty();
    frame.set_format(PACKED);
    frame.set_samples(samples);
    frame.set_ch_layout(ffmpeg::ChannelLayout::STEREO);
    frame.set_rate(rate);
    let status = unsafe { ffmpeg::ffi::av_frame_get_buffer(frame.as_mut_ptr(), 0) };
    if status < 0 {
        return Err(ffmpeg_error(ffmpeg::Error::from(status)));
    }
    Ok(frame)
}

pub(super) fn stereo_frame(samples: &[Stereo], rate: u32) -> Result<Audio, StemError> {
    let mut frame = allocate_stereo_frame(samples.len(), rate)?;
    for (dst, src) in frame.plane_mut::<(f32, f32)>(0).iter_mut().zip(samples) {
        *dst = (src[0], src[1]);
    }
    Ok(frame)
}

// Both offline resamplers use explicit capacity, including the filter delay.
pub(super) fn convert(
    resampler: &mut Context,
    input: Option<&Audio>,
    in_rate: u32,
    out_rate: u32,
) -> Result<Vec<Stereo>, StemError> {
    let delay =
        unsafe { ffmpeg::ffi::swr_get_delay(resampler.as_ptr() as *mut _, i64::from(out_rate)) }
            .max(0) as usize;
    let count = input.map_or(0, |frame| frame.samples());
    let capacity = (count * out_rate as usize).div_ceil(in_rate as usize) + delay + 32;
    let mut output = allocate_stereo_frame(capacity, out_rate)?;
    match input {
        Some(frame) => {
            resampler.run(frame, &mut output).map_err(ffmpeg_error)?;
        }
        None => {
            resampler.flush(&mut output).map_err(ffmpeg_error)?;
        }
    }
    if output.samples() == 0 {
        return Ok(Vec::new());
    }
    Ok(output
        .plane::<(f32, f32)>(0)
        .iter()
        .map(|&(l, r)| [l, r])
        .collect())
}

struct Extractor {
    media: MediaTimeline,
    timeline: AudioResampleTimeline,
    resampler: Context,
    downmix: Option<FastDownmixToStereo>,
    rate: u32,
    quantum: f64,
    origin: Option<f64>,
    written: usize,
    /// The next samples start a separately timed segment, which is placed by its timestamp.
    place: bool,
    /// Packets and frames playback skips too; the next timestamp leaves silence in their place.
    skipped: usize,
}

impl Extractor {
    fn new(
        media: MediaTimeline,
        rate: u32,
        format: Sample,
        layout: ffmpeg::ChannelLayout<'static>,
        quantum: f64,
    ) -> Result<Self, StemError> {
        if rate == 0 || !quantum.is_finite() || quantum <= 0.0 {
            return Err(StemError::other("invalid audio rate or time base"));
        }
        // Playback mixes surround with its own coefficients only when the device runs at the
        // source rate; otherwise swresample's (about 4 dB louder) apply. The parts are kept once
        // for every device, so follow what a 48 kHz device plays.
        let downmix = FastDownmixToStereo::new(format, &layout, rate, super::opus::OPUS_RATE);
        let (format, layout) = if downmix.is_some() {
            (PACKED, ffmpeg::ChannelLayout::STEREO)
        } else {
            (format, layout)
        };
        let resampler = Context::get2(
            format,
            layout,
            rate,
            PACKED,
            ffmpeg::ChannelLayout::STEREO,
            RATE as u32,
        )
        .map_err(ffmpeg_error)?;
        Ok(Self {
            media,
            timeline: AudioResampleTimeline::default(),
            resampler,
            downmix,
            rate,
            quantum,
            origin: None,
            written: 0,
            place: true,
            skipped: 0,
        })
    }

    fn emit(
        &mut self,
        samples: &[Stereo],
        cancel: &AtomicBool,
        sink: &mut impl FnMut(&[Stereo]) -> Result<(), StemError>,
    ) -> Result<(), StemError> {
        if samples.is_empty() {
            return Ok(());
        }
        let pts = self
            .media
            .raw_to_media_secs(self.timeline.output_pts().expect("accepted audio"));
        let origin = *self.origin.get_or_insert(pts);
        // Only the start of a segment is placed by time; the rest follows sample by sample.
        // Rounding every block again could insert and drop samples inside continuous audio.
        let mut target = self.written;
        let mut overlap = 0;
        if std::mem::take(&mut self.place) {
            let position = ((pts - origin) * RATE as f64).round().max(0.0);
            if position > MAX_FRAMES as f64 {
                return Err(StemError::TooLong);
            }
            // The target is absolute, so rounding cannot accumulate over many gaps. A flushed
            // segment may have ended a sample late; the new one then gives up that sample.
            target = position as usize;
            overlap = self.written.saturating_sub(target).min(samples.len());
        }
        if self.written.max(target) + samples.len() - overlap > MAX_FRAMES {
            return Err(StemError::TooLong);
        }
        let silence = [[0.0; 2]; 4096];
        while self.written < target {
            check_cancel(cancel)?;
            let count = (target - self.written).min(silence.len());
            sink(&silence[..count])?;
            self.written += count;
        }
        if overlap < samples.len() {
            sink(&samples[overlap..])?;
            self.written += samples.len() - overlap;
        }
        self.timeline.advance_output(samples.len(), RATE as u32);
        Ok(())
    }

    fn flush(
        &mut self,
        cancel: &AtomicBool,
        sink: &mut impl FnMut(&[Stereo]) -> Result<(), StemError>,
    ) -> Result<(), StemError> {
        if self.timeline.output_pts().is_none() {
            return Ok(());
        }
        loop {
            check_cancel(cancel)?;
            let data = convert(&mut self.resampler, None, self.rate, RATE as u32)?;
            if data.is_empty() {
                return Ok(());
            }
            self.emit(&data, cancel, sink)?;
        }
    }

    fn frame(
        &mut self,
        frame: &mut Audio,
        cancel: &AtomicBool,
        sink: &mut impl FnMut(&[Stereo]) -> Result<(), StemError>,
    ) -> Result<(), StemError> {
        check_cancel(cancel)?;
        if frame.samples() == 0 {
            return Ok(());
        }
        let raw = audio_frame_timestamp(frame).map(|pts| pts as f64 * self.quantum);
        let timing = self.timeline.input_timing(raw, self.quantum);
        if timing.discontinuity {
            self.flush(cancel, sink)?;
            let status = unsafe {
                let ctx = self.resampler.as_mut_ptr();
                ffmpeg::ffi::swr_close(ctx);
                ffmpeg::ffi::swr_init(ctx)
            };
            if status < 0 {
                return Err(ffmpeg_error(ffmpeg::Error::from(status)));
            }
            self.timeline = AudioResampleTimeline::default();
            self.place = true;
        }
        let count = frame.samples();
        let stereo;
        let input = if let Some(downmix) = &self.downmix {
            let Some(data) = downmix.run(frame) else {
                self.skipped += 1;
                return Ok(());
            };
            let pairs: Vec<_> = data.chunks_exact(2).map(|s| [s[0], s[1]]).collect();
            stereo = stereo_frame(&pairs, self.rate)?;
            &stereo
        } else {
            let (layout, substituted) = normalize_audio_input_layout(frame.ch_layout());
            if substituted {
                frame.set_ch_layout(layout);
            }
            frame
        };
        // A broadcast can change its layout or rate; playback drops such a frame as well.
        let Ok(data) = convert(&mut self.resampler, Some(input), self.rate, RATE as u32) else {
            self.skipped += 1;
            return Ok(());
        };
        self.timeline.accept_input(timing, count, self.rate);
        self.emit(&data, cancel, sink)
    }
}

pub(super) fn extract(
    path: &Path,
    stream_index: usize,
    cancel: &AtomicBool,
    mut duration: impl FnMut(Option<f64>),
    mut sink: impl FnMut(&[Stereo]) -> Result<(), StemError>,
) -> Result<f64, StemError> {
    check_cancel(cancel)?;
    crate::audio_decode::ensure_ffmpeg_init();
    let mut input = ffmpeg::format::input(path).map_err(ffmpeg_error)?;
    let stream = input
        .stream(stream_index)
        .filter(|s| s.parameters().medium() == ffmpeg::media::Type::Audio)
        .ok_or(StemError::NoAudio)?;
    let tb = stream.time_base();
    let quantum = f64::from(tb.numerator()) / f64::from(tb.denominator());
    let seconds = input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE);
    duration((seconds > 0.0).then_some(seconds));
    let mut decoder = open_audio_stream_decoder(&input, stream_index)
        .map_err(|_| StemError::other("audio decoder open"))?;
    let (layout, changed) = normalize_audio_input_layout(decoder.ch_layout());
    if changed {
        decoder.set_ch_layout(layout.clone());
    }
    let mut extractor = Extractor::new(
        MediaTimeline::from_input(&input),
        decoder.rate(),
        decoder.format(),
        layout,
        quantum,
    )?;
    discard_unselected_streams(&mut input, stream_index);
    let mut frame = Audio::empty();
    loop {
        check_cancel(cancel)?;
        let mut packet = ffmpeg::Packet::empty();
        match packet.read(&mut input) {
            Ok(()) => {}
            Err(ffmpeg::Error::Eof) => break,
            Err(error) => return Err(ffmpeg_error(error)),
        }
        if packet.stream() != stream_index {
            continue;
        }
        if decoder.send_packet(&packet).is_err() {
            extractor.skipped += 1;
            continue;
        }
        while decoder.receive_frame(&mut frame).is_ok() {
            extractor.frame(&mut frame, cancel, &mut sink)?;
        }
    }
    decoder.send_eof().map_err(ffmpeg_error)?;
    while decoder.receive_frame(&mut frame).is_ok() {
        extractor.frame(&mut frame, cancel, &mut sink)?;
    }
    extractor.flush(cancel, &mut sink)?;
    if extractor.skipped > 0 {
        crate::logger::log(format!(
            "[stem] skipped {} audio packets or frames",
            extractor.skipped
        ));
    }
    check_cancel(cancel)?;
    extractor.origin.ok_or(StemError::NoAudio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stem_1406_negative_origin_and_repeated_fractional_gaps() {
        crate::audio_decode::ensure_ffmpeg_init();
        let mut extractor = Extractor::new(
            MediaTimeline::default(),
            48000,
            PACKED,
            ffmpeg::ChannelLayout::STEREO,
            1.0 / 48000.0,
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let mut output = Vec::new();
        let mut sink = |samples: &[Stereo]| {
            output.extend_from_slice(samples);
            Ok(())
        };
        let initial = -4801i64;
        let stride = 1081i64;
        for i in 0..32 {
            let value = if i % 2 == 0 { 0.2 } else { 0.4 };
            let mut frame = stereo_frame(&vec![[value; 2]; 1023], 48000).unwrap();
            frame.set_pts(Some(initial + i * stride));
            extractor.frame(&mut frame, &cancel, &mut sink).unwrap();
        }
        extractor.flush(&cancel, &mut sink).unwrap();
        assert!((extractor.origin.unwrap() - initial as f64 / 48000.0).abs() < 1e-12);
        for i in 1..32 {
            let target = (i as f64 * stride as f64 * RATE as f64 / 48000.0).round() as usize;
            let first = output[target - 2..target + 3]
                .iter()
                .position(|s| s[0].abs() > 0.01)
                .unwrap()
                + target
                - 2;
            assert!(
                first.abs_diff(target) <= 1,
                "segment {i}: first={first}, target={target}"
            );
        }
        let expected = ((31 * stride + 1023) as f64 * RATE as f64 / 48000.0).round() as usize;
        assert!(output.len().abs_diff(expected) <= 1);
    }
}
