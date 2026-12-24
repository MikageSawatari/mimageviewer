//! Ordered RGBA production, encoding and atomic publication; no viewer/session types.
use crate::depth_export::ExportFailure;
use crate::export_batch::OverwritePolicy;
use crate::video::mvexport::{
    EncoderPreference, PartialOutput, VideoOnlyMp4Options, VideoOnlyMp4Writer,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;

pub(crate) const DECODE_WINDOW: u32 = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ExportFormat {
    #[default]
    Mp4,
    Gif,
}

impl ExportFormat {
    pub(crate) const ALL: [Self; 2] = [Self::Mp4, Self::Gif];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Gif => "GIF",
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Gif => "gif",
        }
    }
}

/// Timing and dimensions already decided by the caller. One producer step can
/// emit several equal MP4 frames; GIF uses a fixed centisecond delay per step.
pub(crate) struct FrameEncodingPlan {
    pub format: ExportFormat,
    pub size: [u32; 2],
    pub steps: u32,
    pub out_fps: u32,
    pub copies: u32,
    pub bitrate: u32,
    pub gif_delay_ticks: u32,
}

pub(crate) fn check_cancel(cancel: &AtomicBool) -> Result<(), ExportFailure> {
    if cancel.load(Ordering::Relaxed) {
        Err(ExportFailure::Cancelled)
    } else {
        Ok(())
    }
}

/// The queue, results and currently encoded image together cover at most eight
/// steps. Admission advances only after `consume` has handed a step to the encoder.
/// Dropping the sender and cancelling children precedes the scope's join on every exit.
pub(crate) fn ordered_decode<T: Send>(
    steps: u32,
    workers: usize,
    cancel: &AtomicBool,
    load: impl Fn(u32, &Arc<AtomicBool>) -> Result<T, String> + Sync,
    mut consume: impl FnMut(u32, T) -> Result<(), ExportFailure>,
) -> Result<(), ExportFailure> {
    let child_cancel = Arc::new(AtomicBool::new(false));
    let (jobs, pending) = mpsc::channel::<u32>();
    let pending = Mutex::new(pending);
    let (finished, results) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..workers.max(1) {
            let pending = &pending;
            let load = &load;
            let child_events = finished.clone();
            let decode_cancel = child_cancel.clone();
            let child = std::thread::Builder::new()
                .name("flipbook-export-decode".into())
                .spawn_scoped(scope, move || {
                    loop {
                        if decode_cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let Ok(step) = pending.lock().unwrap().recv() else {
                            break;
                        };
                        if decode_cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            load(step, &decode_cancel)
                        }))
                        .unwrap_or_else(|_| Err("画像の読み込みが異常終了しました".to_owned()));
                        if decode_cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        if child_events.send((step, result)).is_err() {
                            break;
                        }
                    }
                });
            if let Err(error) = child {
                child_cancel.store(true, Ordering::Relaxed);
                drop(jobs);
                return Err(ExportFailure::Failed(format!(
                    "画像の読み込みを開始できません: {error}"
                )));
            }
        }
        drop(finished);
        let result = (|| {
            let mut next = 0;
            let mut admitted = 0;
            let mut ready = BTreeMap::new();
            while next < steps {
                check_cancel(cancel)?;
                while admitted < steps && admitted < next.saturating_add(DECODE_WINDOW) {
                    jobs.send(admitted).map_err(|_| {
                        ExportFailure::Failed("画像の読み込みが終了しました".into())
                    })?;
                    admitted += 1;
                }
                if let Some(image) = ready.remove(&next) {
                    check_cancel(cancel)?;
                    consume(next, image)?;
                    next += 1;
                    continue;
                }
                match results.recv_timeout(Duration::from_millis(20)) {
                    Ok((step, Ok(image))) => {
                        ready.insert(step, image);
                    }
                    Ok((_, Err(error))) => {
                        check_cancel(cancel)?;
                        return Err(ExportFailure::Failed(error));
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(ExportFailure::Failed("画像の読み込みが終了しました".into()));
                    }
                }
            }
            Ok(())
        })();
        child_cancel.store(true, Ordering::Relaxed);
        drop(jobs);
        // scope joins all decoding children before the export owner sees a result.
        result
    })
}

pub(crate) fn encode_with_workers(
    output: &Path,
    plan: &FrameEncodingPlan,
    overwrite: OverwritePolicy,
    cancel: &AtomicBool,
    workers: usize,
    load: impl Fn(u32, &Arc<AtomicBool>) -> Result<image::RgbaImage, String> + Sync,
    progress: &dyn Fn(u32, u32),
    before_publish: &dyn Fn(),
) -> Result<(PathBuf, bool), ExportFailure> {
    check_cancel(cancel)?;
    if overwrite == OverwritePolicy::Skip && output.exists() {
        return Ok((output.to_owned(), true));
    }
    let total = plan.steps;
    progress(0, total);
    match plan.format {
        ExportFormat::Mp4 => {
            let mut writer = VideoOnlyMp4Writer::new(
                output,
                VideoOnlyMp4Options {
                    width: plan.size[0],
                    height: plan.size[1],
                    fps: plan.out_fps,
                    video_bitrate_bps: plan.bitrate,
                    encoder: EncoderPreference::Auto,
                    replace_existing: true,
                },
            )?;
            ordered_decode(plan.steps, workers, cancel, load, |step, rgba| {
                for _ in 0..plan.copies {
                    check_cancel(cancel)?;
                    writer.write_rgba(rgba.as_raw(), cancel)?;
                }
                progress(step + 1, total);
                Ok(())
            })?;
            before_publish();
            match overwrite {
                OverwritePolicy::Rename => Ok((
                    writer.finish_unique(
                        output.parent().unwrap(),
                        output.file_stem().unwrap().to_str().unwrap(),
                        plan.format.extension(),
                        cancel,
                    )?,
                    false,
                )),
                OverwritePolicy::Skip => Ok((output.to_owned(), !writer.finish_skip(cancel)?)),
                OverwritePolicy::Replace => {
                    writer.finish(cancel)?;
                    Ok((output.to_owned(), false))
                }
            }
        }
        ExportFormat::Gif => {
            let partial = PartialOutput::new(output)?;
            let file = std::fs::File::create(partial.path()).map_err(|e| e.to_string())?;
            let mut buffer = std::io::BufWriter::new(file);
            {
                let mut writer = image::codecs::gif::GifEncoder::new_with_speed(&mut buffer, 10);
                writer
                    .set_repeat(image::codecs::gif::Repeat::Infinite)
                    .map_err(|e| e.to_string())?;
                ordered_decode(plan.steps, workers, cancel, load, |step, rgba| {
                    check_cancel(cancel)?;
                    writer
                        .encode_frame(image::Frame::from_parts(
                            rgba,
                            0,
                            0,
                            image::Delay::from_numer_denom_ms(plan.gif_delay_ticks * 10, 1),
                        ))
                        .map_err(|e| e.to_string())?;
                    progress(step + 1, total);
                    Ok(())
                })?;
            }
            std::io::Write::flush(&mut buffer).map_err(|e| e.to_string())?;
            drop(buffer);
            check_cancel(cancel)?;
            before_publish();
            match overwrite {
                OverwritePolicy::Rename => Ok((
                    partial.commit_unique(
                        output.parent().unwrap(),
                        output.file_stem().unwrap().to_str().unwrap(),
                        plan.format.extension(),
                        cancel,
                    )?,
                    false,
                )),
                OverwritePolicy::Skip => {
                    Ok((output.to_owned(), !partial.commit_skip(output, cancel)?))
                }
                OverwritePolicy::Replace => {
                    partial.commit(output, true, cancel)?;
                    Ok((output.to_owned(), false))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::AnimationDecoder;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn anim_export_parallel_decode_returns_failure_when_first_frame_panics() {
        let result = ordered_decode(
            8,
            2,
            &AtomicBool::new(false),
            |step, _| -> Result<u32, String> {
                if step == 0 {
                    panic!("injected first-frame decode panic");
                }
                Ok(step)
            },
            |_, _| Ok(()),
        );
        assert!(matches!(result, Err(ExportFailure::Failed(reason))
            if reason == "画像の読み込みが異常終了しました"));
    }

    #[test]
    fn anim_export_generic_mp4_gif_keep_frames_timing_and_publication_policies() {
        for format in ExportFormat::ALL {
            for overwrite in [
                OverwritePolicy::Rename,
                OverwritePolicy::Skip,
                OverwritePolicy::Replace,
            ] {
                let directory = tempfile::tempdir().unwrap();
                let output = directory
                    .path()
                    .join(format!("animation.{}", format.extension()));
                std::fs::write(&output, b"original destination").unwrap();
                let plan = FrameEncodingPlan {
                    format,
                    size: [64, 48],
                    steps: 2,
                    out_fps: 24,
                    copies: 2,
                    bitrate: 500_000,
                    gif_delay_ticks: 3,
                };
                let calls = AtomicUsize::new(0);
                let progress = Mutex::new(Vec::new());
                let (published, skipped) = encode_with_workers(
                    &output,
                    &plan,
                    overwrite,
                    &AtomicBool::new(false),
                    if format == ExportFormat::Mp4 { 1 } else { 4 },
                    |step, _| {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Ok(image::RgbaImage::from_pixel(
                            64,
                            48,
                            image::Rgba([30 + step as u8 * 40, 90, 140, 255]),
                        ))
                    },
                    &|completed, total| progress.lock().unwrap().push((completed, total)),
                    &|| {},
                )
                .unwrap();
                assert_eq!(skipped, overwrite == OverwritePolicy::Skip);
                assert_eq!(calls.load(Ordering::SeqCst), if skipped { 0 } else { 2 });
                assert_eq!(
                    *progress.lock().unwrap(),
                    if skipped {
                        vec![]
                    } else {
                        vec![(0, 2), (1, 2), (2, 2)]
                    }
                );
                if skipped {
                    assert_eq!(published, output);
                    assert_eq!(std::fs::read(&output).unwrap(), b"original destination");
                    continue;
                }
                if overwrite == OverwritePolicy::Rename {
                    assert_ne!(published, output);
                    assert_eq!(std::fs::read(&output).unwrap(), b"original destination");
                } else {
                    assert_eq!(published, output);
                }
                assert_eq!(
                    std::fs::read_dir(directory.path()).unwrap().count(),
                    if overwrite == OverwritePolicy::Rename {
                        2
                    } else {
                        1
                    }
                );
                match format {
                    ExportFormat::Gif => {
                        let frames = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(
                            std::fs::File::open(&published).unwrap(),
                        ))
                        .unwrap()
                        .into_frames()
                        .collect_frames()
                        .unwrap();
                        assert_eq!(frames.len(), 2);
                        for (step, frame) in frames.iter().enumerate() {
                            assert_eq!(frame.delay().numer_denom_ms(), (30, 1));
                            assert_eq!(frame.buffer().dimensions(), (64, 48));
                            assert!(
                                frame
                                    .buffer()
                                    .pixels()
                                    .all(|pixel| pixel.0 == [30 + step as u8 * 40, 90, 140, 255])
                            );
                        }
                    }
                    ExportFormat::Mp4 => {
                        use ffmpeg_the_third as ffmpeg;
                        let input = ffmpeg::format::input(&published).unwrap();
                        assert_eq!(input.streams().count(), 1);
                        let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
                        assert_eq!(stream.parameters().id(), ffmpeg::codec::Id::H264);
                        assert_eq!(stream.frames(), 4);
                        let rate = stream.avg_frame_rate();
                        assert_eq!((rate.numerator(), rate.denominator()), (24, 1));
                        let decoder =
                            ffmpeg::codec::context::Context::from_parameters(stream.parameters())
                                .unwrap()
                                .decoder()
                                .video()
                                .unwrap();
                        assert_eq!([decoder.width(), decoder.height()], plan.size);
                    }
                }
            }
        }
    }
}
