mod extract;
pub(crate) mod model;
pub(crate) mod opus;
pub(crate) mod store;
pub(crate) mod worker;

use music_core::stem::{Complex32, PLANE, RATE, Separator, Stereo, Stft};
use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use model::StemModel;
use opus::OpusPart;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StemMode {
    Vocals,
    Four,
}

impl StemMode {
    pub(crate) fn index(self) -> usize {
        usize::from(self == Self::Four)
    }
    pub(crate) fn part_names(self) -> &'static [&'static str] {
        match self {
            Self::Vocals => &["歌", "歌以外"],
            Self::Four => &["歌", "ドラム", "ベース", "その他"],
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Vocals => "歌だけ",
            Self::Four => "4 パート",
        }
    }

    fn predicted_parts(self) -> usize {
        match self {
            Self::Vocals => 1,
            Self::Four => 3,
        }
    }
}

#[derive(Debug)]
pub(crate) struct StemData {
    pub(crate) mode: StemMode,
    pub(crate) origin_secs: f64,
    pub(crate) frames_48k: usize,
    /// Vocals, drums, bass, other (Vocals mode: vocals, rest).
    pub(crate) parts: Vec<OpusPart>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum StemError {
    Cancelled,
    NoAudio,
    TooLong,
    GpuUnavailable,
    Model,
    Other(String),
}

impl StemError {
    pub(crate) fn other(message: &'static str) -> Self {
        Self::Other(message.into())
    }

    pub(crate) fn log_detail(&self) -> mimageviewer_safe_log::SafeText {
        match self {
            Self::Cancelled => crate::safe_format!("Cancelled"),
            Self::NoAudio => crate::safe_format!("NoAudio"),
            Self::TooLong => crate::safe_format!("TooLong"),
            Self::GpuUnavailable => crate::safe_format!("GpuUnavailable"),
            Self::Model => crate::safe_format!("Model"),
            Self::Other(detail) => crate::safe_format!("Other detail={detail}"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct StemProgress {
    pub(crate) processed_secs: f64,
    pub(crate) total_secs: Option<f64>,
}

impl StemProgress {
    #[cfg(test)]
    pub(crate) fn fraction(self) -> Option<f64> {
        self.total_secs
            .map(|total| (self.processed_secs / total).min(1.0))
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), StemError> {
    if cancel.load(Ordering::Acquire) {
        Err(StemError::Cancelled)
    } else {
        Ok(())
    }
}

pub(crate) fn ffmpeg_error(error: ffmpeg_the_third::Error) -> StemError {
    StemError::Other(format!("FFmpeg: {error}"))
}

fn log_error(error: &StemError) {
    if !matches!(error, StemError::Cancelled) {
        crate::log!("[stem] {}", error.log_detail());
    }
}

/// Synchronously reads the selected audio stream, separates and encodes it.
/// Progress is emitted frames in media order, and optional container duration,
/// both in seconds. The ratio is clamped to one.
pub(crate) fn separate_file(
    path: &Path,
    stream_index: usize,
    model: &mut (impl StemModel + ?Sized),
    cancel: &AtomicBool,
    mut progress: impl FnMut(StemProgress),
) -> Result<StemData, StemError> {
    let result = (|| {
        check_cancel(cancel)?;
        let mode = model.mode();
        let mut encoders = (0..=mode.predicted_parts())
            .map(|_| opus::OpusEncoder::new())
            .collect::<Result<Vec<_>, _>>()?;
        let origin_secs = separate_pcm(
            path,
            stream_index,
            model,
            cancel,
            &mut progress,
            |_| {},
            |parts| {
                for (encoder, samples) in encoders.iter_mut().zip(parts) {
                    check_cancel(cancel)?;
                    encoder.push(samples)?;
                }
                Ok(())
            },
        )?;
        let mut length = 0;
        let mut parts = Vec::with_capacity(encoders.len());
        for encoder in encoders {
            check_cancel(cancel)?;
            let (frames, part) = encoder.finish()?;
            if !parts.is_empty() && length != frames {
                return Err(StemError::other("part length mismatch"));
            }
            length = frames;
            parts.push(part);
        }
        check_cancel(cancel)?;
        Ok(StemData {
            mode,
            origin_secs,
            frames_48k: length,
            parts,
        })
    })();
    if let Err(error) = &result {
        log_error(error);
    }
    result
}

fn separate_pcm(
    path: &Path,
    stream_index: usize,
    model: &mut (impl StemModel + ?Sized),
    cancel: &AtomicBool,
    progress: &mut impl FnMut(StemProgress),
    mut chunk_time: impl FnMut(std::time::Duration),
    mut sink: impl FnMut(&[Vec<Stereo>]) -> Result<(), StemError>,
) -> Result<f64, StemError> {
    let count = model.mode().predicted_parts();
    let mut separator = Separator::new(count);
    let mut stft = Stft::default();
    let mut masks = vec![vec![Complex32::default(); 2 * PLANE]; count];
    let duration = Cell::new(None::<f64>);
    let mut written = 0;
    let mut process = |chunk: &[Stereo], parts: &mut [Vec<Stereo>]| {
        check_cancel(cancel)?;
        let start = std::time::Instant::now();
        let spectrum = stft.spectrum(chunk);
        model.masks(chunk, spectrum, &mut masks)?;
        check_cancel(cancel)?;
        for (mask, part) in masks.iter().zip(parts) {
            stft.sound(mask, model.drop_dc(), part);
            if part.iter().flatten().any(|s| !s.is_finite()) {
                return Err(StemError::Model);
            }
        }
        chunk_time(start.elapsed());
        Ok(())
    };
    let mut emit = |parts: &[Vec<Stereo>]| {
        check_cancel(cancel)?;
        sink(parts)?;
        written += parts[0].len();
        let done = written as f64 / RATE as f64;
        let total = duration.get();
        progress(StemProgress {
            processed_secs: done,
            total_secs: total,
        });
        Ok(())
    };
    let origin = extract::extract(
        path,
        stream_index,
        cancel,
        |value| duration.set(value),
        |samples| separator.push(samples, &mut process, &mut emit),
    )?;
    if !separator.finish(&mut process, &mut emit)? {
        return Err(StemError::NoAudio);
    }
    check_cancel(cancel)?;
    Ok(origin)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod test_support;
