use ffmpeg::software::resampling::Context;
use ffmpeg::util::frame::audio::Audio;
use ffmpeg_the_third as ffmpeg;
use music_core::stem::{RATE, Stereo};

use super::extract::{PACKED, convert, stereo_frame};
use super::{StemData, StemError, ffmpeg_error};
use std::sync::Arc;

pub(crate) const OPUS_RATE: u32 = 48_000;
pub(crate) const PACKET_FRAMES: usize = 960;
pub(crate) const INITIAL_PADDING: usize = 312;

#[derive(Debug, Clone)]
pub(crate) struct OpusPart {
    pub(crate) packet_lengths: Vec<u16>,
    pub(crate) data: Vec<u8>,
    offsets: Vec<usize>,
}

impl OpusPart {
    pub(crate) fn from_packets(packet_lengths: Vec<u16>, data: Vec<u8>) -> Result<Self, StemError> {
        let mut offsets = Vec::with_capacity(packet_lengths.len() + 1);
        offsets.push(0usize);
        for &len in &packet_lengths {
            if len == 0 {
                return Err(StemError::other("empty Opus packet"));
            }
            offsets.push(
                offsets
                    .last()
                    .unwrap()
                    .checked_add(len as usize)
                    .ok_or_else(|| StemError::other("Opus size overflow"))?,
            );
        }
        if offsets.last().copied() != Some(data.len()) {
            return Err(StemError::other("Opus size mismatch"));
        }
        Ok(Self {
            packet_lengths,
            data,
            offsets,
        })
    }
}

pub(crate) struct OpusEncoder {
    resampler: Context,
    encoder: ffmpeg::codec::encoder::audio::Encoder,
    pending: Vec<Stereo>,
    input_frames: usize,
    resampled_frames: usize,
    sent_packets: usize,
    part: OpusPart,
}

impl OpusEncoder {
    pub(crate) fn new() -> Result<Self, StemError> {
        crate::audio_decode::ensure_ffmpeg_init();
        let codec = ffmpeg::codec::encoder::find_by_name("libopus")
            .ok_or(StemError::other("libopus encoder missing"))?;
        let mut encoder = ffmpeg::codec::context::Context::new_with_codec(codec)
            .encoder()
            .audio()
            .map_err(ffmpeg_error)?;
        encoder.set_rate(OPUS_RATE as i32);
        encoder.set_format(PACKED);
        encoder.set_bit_rate(160_000);
        encoder.set_time_base((1, OPUS_RATE as i32));
        encoder.set_ch_layout(ffmpeg::ChannelLayout::STEREO);
        // Set the private options explicitly and check every return code.
        for (name, value) in [
            (c"application", c"audio"),
            (c"vbr", c"constrained"),
            (c"frame_duration", c"20"),
        ] {
            let result = unsafe {
                ffmpeg::ffi::av_opt_set(
                    (*encoder.as_mut_ptr()).priv_data,
                    name.as_ptr(),
                    value.as_ptr(),
                    0,
                )
            };
            if result < 0 {
                return Err(ffmpeg_error(ffmpeg::Error::from(result)));
            }
        }
        let encoder = encoder.open_as(codec).map_err(ffmpeg_error)?;
        if encoder.frame_size() as usize != PACKET_FRAMES
            || unsafe { (*encoder.as_ptr()).initial_padding } != INITIAL_PADDING as i32
        {
            return Err(StemError::other("unexpected Opus frame size or padding"));
        }
        let resampler = Context::get2(
            PACKED,
            ffmpeg::ChannelLayout::STEREO,
            RATE as u32,
            PACKED,
            ffmpeg::ChannelLayout::STEREO,
            OPUS_RATE,
        )
        .map_err(ffmpeg_error)?;
        Ok(Self {
            resampler,
            encoder,
            pending: Vec::with_capacity(PACKET_FRAMES),
            input_frames: 0,
            resampled_frames: 0,
            sent_packets: 0,
            part: OpusPart {
                packet_lengths: Vec::new(),
                data: Vec::new(),
                offsets: Vec::new(),
            },
        })
    }

    pub(crate) fn push(&mut self, samples: &[Stereo]) -> Result<(), StemError> {
        if samples.is_empty() {
            return Ok(());
        }
        self.input_frames += samples.len();
        let frame = stereo_frame(samples, RATE as u32)?;
        let data = convert(&mut self.resampler, Some(&frame), RATE as u32, OPUS_RATE)?;
        self.accept_resampled(&data)
    }

    fn target_frames(&self) -> usize {
        (self.input_frames * 160).div_ceil(147)
    }

    fn accept_resampled(&mut self, data: &[Stereo]) -> Result<(), StemError> {
        let count = data.len().min(self.target_frames() - self.resampled_frames);
        self.resampled_frames += count;
        self.accept_pcm(&data[..count])
    }

    fn accept_pcm(&mut self, mut data: &[Stereo]) -> Result<(), StemError> {
        while !data.is_empty() {
            let take = (PACKET_FRAMES - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.pending.len() == PACKET_FRAMES {
                let mut frame = stereo_frame(&self.pending, OPUS_RATE)?;
                frame.set_pts(Some((self.sent_packets * PACKET_FRAMES) as i64));
                self.encoder.send_frame(&frame).map_err(ffmpeg_error)?;
                self.sent_packets += 1;
                self.pending.clear();
                self.drain()?;
            }
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<(), StemError> {
        loop {
            let mut packet = ffmpeg::Packet::empty();
            match self.encoder.receive_packet(&mut packet) {
                Ok(()) => {
                    let data = packet.data().ok_or(StemError::other("empty Opus packet"))?;
                    if self.part.packet_lengths.len() < self.sent_packets {
                        let len = u16::try_from(data.len())
                            .map_err(|_| StemError::other("oversized Opus packet"))?;
                        self.part.packet_lengths.push(len);
                        self.part.data.extend_from_slice(data);
                    }
                }
                Err(ffmpeg::Error::Other { errno: 11 } | ffmpeg::Error::Eof) => return Ok(()),
                Err(error) => return Err(ffmpeg_error(error)),
            }
        }
    }

    pub(crate) fn finish(mut self) -> Result<(usize, OpusPart), StemError> {
        loop {
            let data = convert(&mut self.resampler, None, RATE as u32, OPUS_RATE)?;
            if data.is_empty() {
                break;
            }
            self.accept_resampled(&data)?;
        }
        let length = self.target_frames();
        let packets = (length + INITIAL_PADDING).div_ceil(PACKET_FRAMES);
        let zeros = [[0.0; 2]; PACKET_FRAMES];
        let mut padding = packets * PACKET_FRAMES - self.resampled_frames;
        while padding > 0 {
            let count = padding.min(PACKET_FRAMES);
            self.accept_pcm(&zeros[..count])?;
            padding -= count;
        }
        self.encoder.send_eof().map_err(ffmpeg_error)?;
        self.drain()?;
        if self.part.packet_lengths.len() != packets || self.sent_packets != packets {
            return Err(StemError::other("unexpected Opus packet count"));
        }
        // Kept in memory for as long as the song plays.
        self.part.packet_lengths.shrink_to_fit();
        self.part.data.shrink_to_fit();
        Ok((
            length,
            OpusPart::from_packets(self.part.packet_lengths, self.part.data)?,
        ))
    }
}

/// Decodes whole raw Opus packets, including the initial encoder padding.
/// The caller positions and mixes decoded audio.
pub(crate) struct OpusReader {
    data: Arc<StemData>,
    part_index: usize,
    decoder: ffmpeg::decoder::Audio,
    next: usize,
}

impl OpusReader {
    pub(crate) fn new(data: Arc<StemData>, part_index: usize) -> Result<Self, StemError> {
        if part_index >= data.parts.len() {
            return Err(StemError::other("Opus part index"));
        }
        crate::audio_decode::ensure_ffmpeg_init();
        let codec = ffmpeg::codec::decoder::find_by_name("opus")
            .ok_or_else(|| StemError::other("Opus decoder missing"))?;
        let mut ctx = ffmpeg::codec::context::Context::new_with_codec(codec);
        unsafe {
            let raw = ctx.as_mut_ptr();
            (*raw).sample_rate = OPUS_RATE as i32;
            ffmpeg::ffi::av_channel_layout_default(&mut (*raw).ch_layout, 2);
        }
        let decoder = ctx
            .decoder()
            .open_as(codec)
            .and_then(|opened| opened.audio())
            .map_err(ffmpeg_error)?;
        Ok(Self {
            data,
            part_index,
            decoder,
            next: 0,
        })
    }

    pub(crate) fn seek(&mut self, packet: usize) -> Result<(), StemError> {
        if packet >= self.data.parts[self.part_index].offsets.len() {
            return Err(StemError::other("Opus packet index"));
        }
        self.decoder.flush();
        self.next = packet;
        Ok(())
    }

    pub(crate) fn next(&mut self, output: &mut [Stereo; PACKET_FRAMES]) -> Result<bool, StemError> {
        let part = &self.data.parts[self.part_index];
        if self.next == part.packet_lengths.len() {
            return Ok(false);
        }
        let packet =
            ffmpeg::Packet::copy(&part.data[part.offsets[self.next]..part.offsets[self.next + 1]]);
        self.decoder.send_packet(&packet).map_err(ffmpeg_error)?;
        let mut frame = Audio::empty();
        self.decoder
            .receive_frame(&mut frame)
            .map_err(ffmpeg_error)?;
        if frame.samples() != PACKET_FRAMES
            || frame.format()
                != ffmpeg::format::sample::Sample::F32(ffmpeg::format::sample::Type::Planar)
            || frame.ch_layout().channels() != 2
        {
            return Err(StemError::other("unexpected Opus decoded frame"));
        }
        for (dst, (&left, &right)) in output
            .iter_mut()
            .zip(frame.plane::<f32>(0).iter().zip(frame.plane::<f32>(1)))
        {
            *dst = [left, right];
        }
        self.next += 1;
        Ok(true)
    }
}
