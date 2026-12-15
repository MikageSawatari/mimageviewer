//! Ordered CPU decoding and encoding, inside the process-owned export worker.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use super::ai::FlipbookAi;
use super::export_model::{ExportFormat, ExportPlan, FlipbookOverwrite};
use super::worker::{FlipbookFrameSpec, load_rotated_frame};
use crate::depth_export::{DepthExportJob, DepthExportWorkers, ExportFailure};
use crate::pdf_passwords::PdfPasswordSnapshot;
use crate::video::mvexport::{
    EncoderPreference, PartialOutput, VideoOnlyMp4Options, VideoOnlyMp4Writer,
};

const DECODE_WINDOW: u32 = 8;
const MAX_DECODERS: usize = 4;

pub(crate) struct ExportRequest {
    pub(crate) specs: Arc<[FlipbookFrameSpec]>,
    pub(crate) plan: ExportPlan,
    pub(crate) directory: PathBuf,
    pub(crate) template: String,
    pub(crate) overwrite: FlipbookOverwrite,
    pub(crate) margin: [u8; 3],
    pub(crate) raw: Option<crate::raw::RawDecodeContext>,
    pub(crate) pdf_passwords: PdfPasswordSnapshot,
    /// The snapshot owns the activity lease until all decoding and encoding ends.
    pub(crate) ai: Option<FlipbookAi>,
}

pub(crate) fn start(
    workers: &DepthExportWorkers,
    ctx: egui::Context,
    request: ExportRequest,
) -> Result<DepthExportJob, String> {
    workers.spawn_publishing(ctx, egui::ViewportId::ROOT, move |cancel, progress| {
        let start = Instant::now();
        let (format, size, steps) = (request.plan.format, request.plan.size, request.plan.steps);
        let result = (|| {
            check_cancel(cancel)?;
            create_output_directory(&request.directory)?;
            let stem = request_stem(&request)?;
            let output = request
                .directory
                .join(format!("{stem}.{}", request.plan.format.extension()));
            protect_output(
                &output,
                request.overwrite,
                request.specs.iter().flat_map(|spec| {
                    [
                        crate::export_batch::source_path(&spec.source),
                        spec.export.visible_source_path.as_path(),
                    ]
                }),
            )?;
            if request.overwrite == FlipbookOverwrite::Skip && output.exists() {
                return Ok((output, true));
            }
            // Resolve the frozen passwords once, before the scoped page fan-out.
            let passwords = request.pdf_passwords.resolve();
            let load = |step, child_cancel: &Arc<AtomicBool>| {
                let index = request.plan.frame_index(step);
                let spec = request
                    .specs
                    .get(index)
                    .ok_or_else(|| "書き出すコマが見つかりません".to_owned())?;
                let long_edge = request.plan.size[0].max(request.plan.size[1]).min(4096);
                let decoded = if let Some(ai) = request.ai.as_ref() {
                    super::ai::load_rotated_frame(
                        spec,
                        &passwords,
                        long_edge,
                        request.raw.as_ref(),
                        child_cancel,
                        ai,
                        |size| size,
                    )
                    .map(|loaded| loaded.frame)
                    .map_err(|error| match error {
                        super::ai::AiFrameError::Decode(error) => {
                            format!("{} を読み込めませんでした: {error}", spec.display_name)
                        }
                        super::ai::AiFrameError::Ai(error) => {
                            format!("{} の AI 拡大に失敗しました: {error}", spec.display_name)
                        }
                    })
                } else {
                    load_rotated_frame(
                        spec,
                        &passwords,
                        long_edge,
                        request.raw.as_ref(),
                        child_cancel,
                        |size| size,
                    )
                    .map_err(|error| {
                        format!("{} を読み込めませんでした: {error}", spec.display_name)
                    })
                }?;
                Ok(fit_canvas(decoded.rgba, request.plan.size, request.margin))
            };
            let decoder_workers = if request.ai.is_some() {
                1
            } else {
                decoder_count()
            };
            encode_with_workers(
                &output,
                &request.plan,
                request.overwrite,
                cancel,
                decoder_workers,
                load,
                progress,
                &|| {},
            )
        })();
        let bytes = result.as_ref().ok().and_then(|(output, skipped)| {
            (!*skipped)
                .then(|| std::fs::metadata(output).ok().map(|file| file.len()))
                .flatten()
        });
        crate::perf::event(
            "flipbook",
            "export",
            None,
            0,
            &[
                ("format", format.label().into()),
                ("size", serde_json::json!(size)),
                ("L", steps.into()),
                ("ms", (start.elapsed().as_secs_f64() * 1000.0).into()),
                ("bytes", serde_json::json!(bytes)),
                (
                    "output",
                    serde_json::json!(result.as_ref().ok().map(|(path, _)| path)),
                ),
                (
                    "skipped",
                    result.as_ref().is_ok_and(|(_, skipped)| *skipped).into(),
                ),
                ("success", result.is_ok().into()),
                (
                    "cancelled",
                    matches!(result, Err(ExportFailure::Cancelled)).into(),
                ),
            ],
        );
        result
    })
}

fn request_stem(request: &ExportRequest) -> Result<String, ExportFailure> {
    let first = request
        .specs
        .first()
        .ok_or_else(|| "書き出すコマが見つかりません".to_owned())?;
    let datetime = if request.template.contains("<date>") || request.template.contains("<time>") {
        let modified = std::fs::metadata(crate::export_batch::source_path(&first.source))
            .and_then(|metadata| metadata.modified())
            .map_err(|error| format!("元の更新日時を取得できません: {error}"))?;
        Some(crate::export_batch::local_datetime(modified)?)
    } else {
        None
    };
    Ok(first.export.item_stem(&request.template, datetime.as_ref()))
}

fn create_output_directory(directory: &Path) -> Result<(), ExportFailure> {
    std::fs::create_dir_all(directory).map_err(|error| {
        format!(
            "保存先フォルダを作成できません: {}: {error}",
            directory.display()
        )
    })?;
    Ok(())
}

fn protect_output<'a>(
    output: &Path,
    overwrite: FlipbookOverwrite,
    sources: impl IntoIterator<Item = &'a Path>,
) -> Result<(), ExportFailure> {
    if overwrite == FlipbookOverwrite::Replace {
        crate::export_batch::protect_source_output(sources, output)?;
    }
    Ok(())
}

fn decoder_count() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(MAX_DECODERS)
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), ExportFailure> {
    if cancel.load(Ordering::Relaxed) {
        Err(ExportFailure::Cancelled)
    } else {
        Ok(())
    }
}

/// The queue, results and currently encoded image together cover at most eight
/// steps. Admission advances only after `consume` has handed a step to the encoder.
/// Dropping the sender and cancelling children precedes the scope's join on every exit.
fn ordered_decode<T: Send>(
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
        for _ in 0..workers.clamp(1, MAX_DECODERS) {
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
                        let result = load(step, &decode_cancel);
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

fn fit_canvas(rgba: image::RgbaImage, size: [u32; 2], margin: [u8; 3]) -> image::RgbaImage {
    let scale = (size[0] as f64 / rgba.width() as f64).min(size[1] as f64 / rgba.height() as f64);
    let width = ((rgba.width() as f64 * scale).round() as u32).clamp(1, size[0]);
    let height = ((rgba.height() as f64 * scale).round() as u32).clamp(1, size[1]);
    let image = if [width, height] == [rgba.width(), rgba.height()] {
        rgba
    } else {
        crate::fast_resize::resize_rgba8_exact(
            &rgba,
            width,
            height,
            crate::fast_resize::Quality::Lanczos3,
        )
    };
    let mut canvas = image::RgbaImage::from_pixel(
        size[0],
        size[1],
        image::Rgba([margin[0], margin[1], margin[2], 255]),
    );
    let offset = [(size[0] - width) / 2, (size[1] - height) / 2];
    for (x, y, pixel) in image.enumerate_pixels() {
        let alpha = u32::from(pixel[3]);
        let mut opaque = [0, 0, 0, 255];
        for channel in 0..3 {
            opaque[channel] = ((u32::from(pixel[channel]) * alpha
                + u32::from(margin[channel]) * (255 - alpha)
                + 127)
                / 255) as u8;
        }
        canvas.put_pixel(x + offset[0], y + offset[1], image::Rgba(opaque));
    }
    canvas
}

#[cfg(test)]
fn encode(
    output: &Path,
    plan: &ExportPlan,
    cancel: &AtomicBool,
    load: impl Fn(u32, &Arc<AtomicBool>) -> Result<image::RgbaImage, String> + Sync,
    progress: &dyn Fn(u32, u32),
) -> Result<(PathBuf, bool), ExportFailure> {
    encode_with_workers(
        output,
        plan,
        FlipbookOverwrite::Rename,
        cancel,
        decoder_count(),
        load,
        progress,
        &|| {},
    )
}

fn encode_with_workers(
    output: &Path,
    plan: &ExportPlan,
    overwrite: FlipbookOverwrite,
    cancel: &AtomicBool,
    workers: usize,
    load: impl Fn(u32, &Arc<AtomicBool>) -> Result<image::RgbaImage, String> + Sync,
    progress: &dyn Fn(u32, u32),
    before_publish: &dyn Fn(),
) -> Result<(PathBuf, bool), ExportFailure> {
    check_cancel(cancel)?;
    if overwrite == FlipbookOverwrite::Skip && output.exists() {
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
                FlipbookOverwrite::Rename => Ok((
                    writer.finish_unique(
                        output.parent().unwrap(),
                        output.file_stem().unwrap().to_str().unwrap(),
                        plan.format.extension(),
                        cancel,
                    )?,
                    false,
                )),
                FlipbookOverwrite::Skip => Ok((output.to_owned(), !writer.finish_skip(cancel)?)),
                FlipbookOverwrite::Replace => {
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
                            image::Delay::from_numer_denom_ms(plan.gif_delay_ticks(step) * 10, 1),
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
                FlipbookOverwrite::Rename => Ok((
                    partial.commit_unique(
                        output.parent().unwrap(),
                        output.file_stem().unwrap().to_str().unwrap(),
                        plan.format.extension(),
                        cancel,
                    )?,
                    false,
                )),
                FlipbookOverwrite::Skip => {
                    Ok((output.to_owned(), !partial.commit_skip(output, cancel)?))
                }
                FlipbookOverwrite::Replace => {
                    partial.commit(output, true, cancel)?;
                    Ok((output.to_owned(), false))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::export_model::{ExportOptions, ExportPlayback, SourceDimensions};
    use super::super::model::{FlipbookMode, FlipbookOrder};
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn plan(format: ExportFormat, fps: u32) -> ExportPlan {
        ExportPlan::new(
            ExportPlayback {
                count: 3,
                fps,
                mode: FlipbookMode::Once,
                order: FlipbookOrder::List,
                seed: 1,
                cycle: 0,
            },
            &ExportOptions {
                format,
                ..Default::default()
            },
            SourceDimensions {
                source_size: [128, 72],
                rotation: crate::rotation_db::Rotation::None,
                is_pdf: false,
            },
        )
    }

    fn pixels(size: [u32; 2], step: u32) -> image::RgbaImage {
        image::RgbaImage::from_pixel(
            size[0],
            size[1],
            image::Rgba([step as u8 * 50, 40, 120, 255]),
        )
    }

    fn ai_request(
        directory: &Path,
        format: ExportFormat,
        fail: bool,
        active: Arc<AtomicUsize>,
        calls: Arc<AtomicUsize>,
    ) -> ExportRequest {
        let source = directory.join("source.png");
        pixels([2, 1], 0).save(&source).unwrap();
        let mut plan = plan(format, 12);
        if format == ExportFormat::Gif {
            plan.size = [4, 4];
        }
        let runner_thread = Mutex::new(None);
        let runner_active = active.clone();
        let runner = crate::books::BookAiSnapshot {
            run: Box::new(move |image, _| {
                assert_eq!(runner_active.load(Ordering::SeqCst), 1);
                assert_eq!(
                    image.resolution(),
                    [2, 1],
                    "AI must see the unrotated source"
                );
                let thread = std::thread::current().id();
                let mut first = runner_thread.lock().unwrap();
                assert_eq!(*first.get_or_insert(thread), thread, "AI decode is serial");
                calls.fetch_add(1, Ordering::SeqCst);
                if fail {
                    return Err("fake AI failure".into());
                }
                let mut image = egui::ColorImage::new([4, 2], vec![egui::Color32::RED; 8]);
                for y in 0..2 {
                    for x in 2..4 {
                        image.pixels_mut()[y * 4 + x] = egui::Color32::GREEN;
                    }
                }
                Ok(crate::books::BookAiResult {
                    image,
                    info: Default::default(),
                    used_upscale: true,
                })
            }),
        };
        ExportRequest {
            specs: vec![
                FlipbookFrameSpec {
                    source: crate::books::CompositeSource::File { path: source },
                    rotation: crate::rotation_db::Rotation::Cw90,
                    display_name: "source.png".into(),
                    grid_position: None,
                    export: super::super::worker::FrameExportMetadata {
                        visible_source_path: directory.join("source.png"),
                        filename: "source".into(),
                        dirname: "source-dir".into(),
                        source_ext: "png".into(),
                    },
                };
                3
            ]
            .into(),
            plan,
            directory: directory.to_owned(),
            template: "result".into(),
            overwrite: FlipbookOverwrite::Rename,
            margin: [0; 3],
            raw: None,
            pdf_passwords: Default::default(),
            ai: Some(FlipbookAi::with_runner_for_test(
                crate::ai::upscale::AiProcessSizeLimit::square(2048),
                runner,
                crate::app::LocalAiActivityLease::new(active),
            )),
        }
    }

    fn wait_export(
        job: &DepthExportJob,
    ) -> Result<crate::depth_export::DepthExportSummary, String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match job.try_recv() {
                Ok(crate::depth_export::DepthExportEvent::Finished(result)) => return result,
                Ok(crate::depth_export::DepthExportEvent::Cancelled) => panic!("unexpected cancel"),
                Ok(_) | Err(mpsc::TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline);
                    std::thread::park_timeout(Duration::from_millis(1));
                }
                Err(error) => panic!("missing export terminal: {error}"),
            }
        }
    }

    fn publication_policy_cases(format: ExportFormat) {
        // Exercise the production request boundary and the process owner's summary.
        let directory = tempfile::tempdir().unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let request = ai_request(
            directory.path(),
            format,
            false,
            active.clone(),
            calls.clone(),
        );
        let original = directory
            .path()
            .join(format!("result.{}", format.extension()));
        std::fs::write(&original, b"original destination").unwrap();
        let mut owner = crate::depth_export::DepthExportProcessOwner::default();
        let job = start(&owner.client(), egui::Context::default(), request).unwrap();
        let summary = wait_export(&job).unwrap();
        assert_eq!(
            summary.output,
            directory
                .path()
                .join(format!("result_1.{}", format.extension()))
        );
        assert!(!summary.skipped);
        assert_eq!(
            summary.bytes,
            Some(std::fs::metadata(&summary.output).unwrap().len())
        );
        assert!(summary.bytes.unwrap() > 0);
        assert_eq!(std::fs::read(&original).unwrap(), b"original destination");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        owner.shutdown_and_join();

        // A deterministic publishing hook models another writer creating the
        // destination after the early Skip check and before the atomic commit.
        for case in 0..7 {
            let directory = tempfile::tempdir().unwrap();
            let source = directory.path().join("source.png");
            std::fs::write(&source, b"source").unwrap();
            let destination_directory = match case {
                4 => directory.path().join("new").join("nested"),
                5 => source.join("cannot-create"),
                6 => {
                    let child = directory.path().join("child");
                    std::fs::create_dir(&child).unwrap();
                    child.join("..")
                }
                _ => directory.path().to_owned(),
            };
            let output = destination_directory.join(format!("result.{}", format.extension()));
            let overwrite = match case {
                0 | 6 => FlipbookOverwrite::Replace,
                _ => FlipbookOverwrite::Skip,
            };
            if matches!(case, 0 | 1 | 6) {
                std::fs::write(&output, b"original destination").unwrap();
            }
            // The protected destination is deliberately the second source and
            // reaches the same file through a different path spelling.
            let protected = if case == 6 {
                Some(
                    directory
                        .path()
                        .join(format!("result.{}", format.extension())),
                )
            } else {
                None
            };
            let calls = Arc::new(AtomicUsize::new(0));
            let decoded = calls.clone();
            let owned_output = output.clone();
            let plan = plan(format, 12);
            let mut owner = crate::depth_export::DepthExportProcessOwner::default();
            let job = owner
                .client()
                .spawn_publishing(
                    egui::Context::default(),
                    egui::ViewportId::ROOT,
                    move |cancel, progress| {
                        create_output_directory(&destination_directory)?;
                        protect_output(
                            &owned_output,
                            overwrite,
                            std::iter::once(source.as_path()).chain(protected.as_deref()),
                        )?;
                        encode_with_workers(
                            &owned_output,
                            &plan,
                            overwrite,
                            cancel,
                            2,
                            |step, _| {
                                decoded.fetch_add(1, Ordering::SeqCst);
                                Ok(pixels(plan.size, step))
                            },
                            progress,
                            &|| {
                                if case == 2 {
                                    std::fs::write(&owned_output, b"race winner").unwrap();
                                }
                            },
                        )
                    },
                )
                .unwrap();
            let result = wait_export(&job);
            match case {
                5 => {
                    assert!(
                        matches!(result, Err(error) if error.contains("保存先フォルダを作成できません"))
                    );
                    assert_eq!(calls.load(Ordering::SeqCst), 0);
                    assert!(!output.exists());
                    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
                }
                6 => {
                    assert!(
                        matches!(result, Err(error) if error.contains("元ファイルは上書きしません"))
                    );
                    assert_eq!(calls.load(Ordering::SeqCst), 0);
                    assert_eq!(std::fs::read(&output).unwrap(), b"original destination");
                    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 3);
                }
                _ => {
                    let summary = result.unwrap();
                    assert_eq!(summary.output, output);
                    assert_eq!(summary.skipped, matches!(case, 1 | 2));
                    if summary.skipped {
                        assert!(summary.bytes.is_none());
                        let expected: &[u8] = if case == 1 {
                            b"original destination"
                        } else {
                            b"race winner"
                        };
                        assert_eq!(std::fs::read(&output).unwrap(), expected);
                    } else {
                        assert_eq!(
                            summary.bytes,
                            Some(std::fs::metadata(&output).unwrap().len())
                        );
                        assert!(summary.bytes.unwrap() > 0);
                        assert_ne!(std::fs::read(&output).unwrap(), b"original destination");
                    }
                    assert_eq!(calls.load(Ordering::SeqCst), if case == 1 { 0 } else { 3 });
                    assert_eq!(
                        std::fs::read_dir(output.parent().unwrap()).unwrap().count(),
                        if case == 4 { 1 } else { 2 }
                    );
                }
            }
            assert_eq!(
                std::fs::read(directory.path().join("source.png")).unwrap(),
                b"source"
            );
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn flipbook_export_gif_publication_policy_results_and_preflight() {
        publication_policy_cases(ExportFormat::Gif);
    }

    #[test]
    fn flipbook_export_mp4_publication_policy_results_and_preflight() {
        publication_policy_cases(ExportFormat::Mp4);
    }

    #[test]
    fn flipbook_export_date_time_uses_current_first_decoding_source_modification_time() {
        let directory = tempfile::tempdir().unwrap();
        let mut request = ai_request(
            directory.path(),
            ExportFormat::Gif,
            false,
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        request.template = "<filename>_<date>_<time>.<ext>".into();
        let original = directory.path().join("original.rar");
        std::fs::write(&original, b"original archive").unwrap();
        let modified = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        std::fs::File::options()
            .write(true)
            .open(&original)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        let decoding_source = directory.path().join("first-cache.png");
        std::fs::write(&decoding_source, b"cached source").unwrap();
        let decoding_modified =
            std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_650_000_000);
        std::fs::File::options()
            .write(true)
            .open(&decoding_source)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(decoding_modified))
            .unwrap();
        let specs = Arc::make_mut(&mut request.specs);
        specs[0].source = crate::books::CompositeSource::File {
            path: decoding_source,
        };
        specs[0].export.visible_source_path = original;
        specs[0].export.filename = "original-image".into();
        let datetime = crate::export_batch::local_datetime(decoding_modified).unwrap();
        assert_ne!(
            datetime,
            crate::export_batch::local_datetime(modified).unwrap()
        );
        assert_eq!(
            request_stem(&request).unwrap(),
            format!("original-image_{}_{}", datetime.0, datetime.1)
        );
        // A preparation pass can remove the old first frame. The worker reads
        // the surviving first spec's name and timestamp rather than freezing either.
        request.specs = request.specs[1..].to_vec().into();
        let source_modified =
            std::fs::metadata(crate::export_batch::source_path(&request.specs[0].source))
                .unwrap()
                .modified()
                .unwrap();
        let datetime = crate::export_batch::local_datetime(source_modified).unwrap();
        assert_eq!(
            request_stem(&request).unwrap(),
            format!("source_{}_{}", datetime.0, datetime.1)
        );
    }

    #[test]
    fn flipbook_export_ai_runner_precedes_rotation_and_canvas_and_releases_lease() {
        use image::AnimationDecoder;
        let directory = tempfile::tempdir().unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let request = ai_request(
            directory.path(),
            ExportFormat::Gif,
            false,
            active.clone(),
            calls.clone(),
        );
        let mut owner = crate::depth_export::DepthExportProcessOwner::default();
        let job = start(&owner.client(), egui::Context::default(), request).unwrap();
        let summary = wait_export(&job).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        let file = std::io::BufReader::new(std::fs::File::open(summary.output).unwrap());
        let frames = image::codecs::gif::GifDecoder::new(file)
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        assert_eq!(frames.len(), 3);
        for frame in frames {
            let image = frame.buffer();
            assert_eq!(image.dimensions(), (4, 4));
            for y in 0..4 {
                assert_eq!(image.get_pixel(0, y).0, [0, 0, 0, 255]);
                assert_eq!(image.get_pixel(3, y).0, [0, 0, 0, 255]);
                for x in 1..3 {
                    let color = if y < 2 {
                        [255, 0, 0, 255]
                    } else {
                        [0, 255, 0, 255]
                    };
                    assert_eq!(image.get_pixel(x, y).0, color);
                }
            }
        }
        owner.shutdown_and_join();
    }

    #[test]
    fn flipbook_export_ai_failure_removes_partial_and_preserves_destination() {
        for format in ExportFormat::ALL {
            for existing in [false, true] {
                let directory = tempfile::tempdir().unwrap();
                let active = Arc::new(AtomicUsize::new(0));
                let calls = Arc::new(AtomicUsize::new(0));
                let request = ai_request(
                    directory.path(),
                    format,
                    true,
                    active.clone(),
                    calls.clone(),
                );
                let output = request
                    .directory
                    .join(format!("result.{}", format.extension()));
                if existing {
                    std::fs::write(&output, b"original").unwrap();
                }
                let mut owner = crate::depth_export::DepthExportProcessOwner::default();
                let job = start(&owner.client(), egui::Context::default(), request).unwrap();
                assert!(
                    matches!(wait_export(&job), Err(error) if error.contains("fake AI failure"))
                );
                assert_eq!(active.load(Ordering::SeqCst), 0);
                assert!(calls.load(Ordering::SeqCst) >= 1);
                if existing {
                    assert_eq!(std::fs::read(&output).unwrap(), b"original");
                } else {
                    assert!(!output.exists());
                }
                assert_eq!(
                    std::fs::read_dir(directory.path()).unwrap().count(),
                    1 + usize::from(existing)
                );
                owner.shutdown_and_join();
            }
        }
    }

    #[test]
    fn flipbook_export_mp4_and_gif_progress_counts_steps() {
        for (format, fps) in [(ExportFormat::Mp4, 12), (ExportFormat::Gif, 40)] {
            let directory = tempfile::tempdir().unwrap();
            let output = directory
                .path()
                .join(format!("flipbook.{}", format.extension()));
            let plan = plan(format, fps);
            if format == ExportFormat::Mp4 {
                assert!(plan.copies >= 2, "exercise repeated output frames per step");
                assert_eq!(plan.out_fps, 24);
            }
            let progress = Mutex::new(Vec::new());
            encode(
                &output,
                &plan,
                &AtomicBool::new(false),
                |step, _| Ok(pixels(plan.size, step)),
                &|completed, total| progress.lock().unwrap().push((completed, total)),
            )
            .unwrap();
            assert_eq!(
                progress.into_inner().unwrap(),
                (0..=plan.steps)
                    .map(|completed| (completed, plan.steps))
                    .collect::<Vec<_>>(),
                "{} progress must count each completed step once",
                format.label()
            );
        }
    }

    #[test]
    fn flipbook_export_mp4_roundtrip_preserves_copies_size_and_duration() {
        use ffmpeg_the_third as ffmpeg;
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("flipbook.mp4");
        let plan = plan(ExportFormat::Mp4, 12);
        encode(
            &output,
            &plan,
            &AtomicBool::new(false),
            |step, _| Ok(pixels(plan.size, step)),
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
        let mut input = ffmpeg::format::input(&output).unwrap();
        assert_eq!(input.streams().count(), 1);
        assert!(input.streams().best(ffmpeg::media::Type::Audio).is_none());
        let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
        assert_eq!(stream.parameters().id(), ffmpeg::codec::Id::H264);
        assert_eq!(stream.frames(), i64::from(plan.total_frames()));
        assert_eq!(plan.total_frames(), 3 * 2);
        let duration = stream.duration() as f64 * f64::from(stream.time_base());
        assert!((duration - plan.duration_secs).abs() < 1.0 / f64::from(plan.out_fps));
        let rate = stream.avg_frame_rate();
        assert_eq!(
            (rate.numerator(), rate.denominator()),
            (plan.out_fps as i32, 1)
        );
        let index = stream.index();
        let mut decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
            .unwrap()
            .decoder()
            .video()
            .unwrap();
        assert_eq!([decoder.width(), decoder.height()], plan.size);
        let mut count = 0;
        let mut decoded = ffmpeg::util::frame::video::Video::empty();
        let mut drain = |decoder: &mut ffmpeg::codec::decoder::Video| loop {
            match decoder.receive_frame(&mut decoded) {
                Ok(()) => {
                    count += 1;
                    assert_eq!([decoded.width(), decoded.height()], plan.size);
                }
                Err(ffmpeg::Error::Other { errno: 11 } | ffmpeg::Error::Eof) => break,
                Err(error) => panic!("decode: {error}"),
            }
        };
        for packet in input.packets() {
            let (stream, packet) = packet.unwrap();
            assert_eq!(stream.index(), index);
            decoder.send_packet(&packet).unwrap();
            drain(&mut decoder);
        }
        decoder.send_eof().unwrap();
        drain(&mut decoder);
        assert_eq!(count, plan.total_frames());
    }

    #[test]
    fn flipbook_export_gif_roundtrip_preserves_uniform_delay_and_infinite_repeat() {
        use image::AnimationDecoder;
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("flipbook.gif");
        let plan = plan(ExportFormat::Gif, 40);
        encode(
            &output,
            &plan,
            &AtomicBool::new(false),
            |step, _| Ok(pixels(plan.size, step)),
            &|_, _| {},
        )
        .unwrap();
        let file = std::io::BufReader::new(std::fs::File::open(&output).unwrap());
        let frames = image::codecs::gif::GifDecoder::new(file)
            .unwrap()
            .into_frames()
            .collect_frames()
            .unwrap();
        assert_eq!(frames.len(), plan.steps as usize);
        assert_eq!(plan.gif_delay_ticks(0), 3, "40 fps rounds to 30 ms");
        for (step, frame) in frames.iter().enumerate() {
            assert_eq!(frame.buffer().dimensions(), (plan.size[0], plan.size[1]));
            assert_eq!(frame.delay().numer_denom_ms(), (30, 1));
            assert_eq!(plan.gif_delay_ticks(step as u32), plan.gif_delay_ticks(0));
        }
        let bytes = std::fs::read(&output).unwrap();
        // NETSCAPE loop extension: loop count zero means repeat forever.
        assert!(
            bytes
                .windows(16)
                .any(|value| value == b"NETSCAPE2.0\x03\x01\x00\x00\x00")
        );
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn flipbook_export_cancel_and_decode_failure_remove_partial_preserve_destination() {
        for format in [ExportFormat::Mp4, ExportFormat::Gif] {
            for cancel_during_encode in [false, true] {
                for existing in [false, true] {
                    let directory = tempfile::tempdir().unwrap();
                    let output = directory
                        .path()
                        .join(format!("flipbook.{}", format.extension()));
                    if existing {
                        std::fs::write(&output, b"original").unwrap();
                    }
                    let plan = plan(format, 12);
                    let cancel = AtomicBool::new(false);
                    let result = encode(
                        &output,
                        &plan,
                        &cancel,
                        |step, _| {
                            if !cancel_during_encode && step == 1 {
                                Err("frame disappeared".into())
                            } else {
                                Ok(pixels(plan.size, step))
                            }
                        },
                        &|completed, _| {
                            if cancel_during_encode && completed > 0 {
                                cancel.store(true, Ordering::Relaxed);
                            }
                        },
                    );
                    if cancel_during_encode {
                        assert!(matches!(result, Err(ExportFailure::Cancelled)));
                    } else {
                        assert!(matches!(result, Err(ExportFailure::Failed(_))));
                    }
                    if existing {
                        assert_eq!(std::fs::read(&output).unwrap(), b"original");
                    } else {
                        assert!(!output.exists());
                    }
                    assert_eq!(
                        std::fs::read_dir(directory.path()).unwrap().count(),
                        usize::from(existing)
                    );
                }
            }
        }
    }

    #[test]
    fn flipbook_export_worker_orders_results_and_blocks_ninth_step_at_slow_head() {
        let cancel = AtomicBool::new(false);
        let (started, observed) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let gate = Mutex::new(gate);
        let handle = std::thread::spawn(move || {
            let mut encoded = Vec::new();
            let handed = AtomicUsize::new(0);
            ordered_decode(
                24,
                4,
                &cancel,
                |step, _| {
                    assert!(
                        (step as usize) < handed.load(Ordering::SeqCst) + DECODE_WINDOW as usize
                    );
                    started.send(step).unwrap();
                    if step == 0 {
                        gate.lock().unwrap().recv().unwrap();
                    }
                    Ok(step)
                },
                |step, image| {
                    assert_eq!(step, image);
                    encoded.push(step);
                    handed.store(step as usize + 1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .unwrap();
            encoded
        });
        let mut starts = Vec::new();
        for _ in 0..DECODE_WINDOW {
            starts.push(observed.recv_timeout(Duration::from_secs(5)).unwrap());
        }
        starts.sort_unstable();
        assert_eq!(starts, (0..DECODE_WINDOW).collect::<Vec<_>>());
        assert!(matches!(
            observed.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ));
        release.send(()).unwrap();
        assert_eq!(handle.join().unwrap(), (0..24).collect::<Vec<_>>());
    }

    struct ActiveDecode<'a>(&'a AtomicUsize);
    impl Drop for ActiveDecode<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn flipbook_export_worker_terminal_waits_for_decoders_success_cancel_and_failure() {
        for outcome in 0..3 {
            let mut owner = crate::depth_export::DepthExportProcessOwner::default();
            let active = Arc::new(AtomicUsize::new(0));
            let observed_active = active.clone();
            let entered = Arc::new(AtomicUsize::new(0));
            let observed_entered = entered.clone();
            let directory = tempfile::tempdir().unwrap();
            let job = owner
                .client()
                .spawn(
                    egui::Context::default(),
                    egui::ViewportId::ROOT,
                    directory.path().join("unused.gif"),
                    move |cancel, _| {
                        ordered_decode(
                            16,
                            4,
                            cancel,
                            |step, child_cancel| {
                                observed_active.fetch_add(1, Ordering::SeqCst);
                                let _active = ActiveDecode(&observed_active);
                                observed_entered.fetch_add(1, Ordering::SeqCst);
                                if outcome == 2 {
                                    while observed_entered.load(Ordering::SeqCst) < 4 {
                                        std::thread::park_timeout(Duration::from_millis(1));
                                    }
                                }
                                if outcome == 1 || (outcome == 2 && step != 0) {
                                    while !child_cancel.load(Ordering::Relaxed) {
                                        std::thread::park_timeout(Duration::from_millis(1));
                                    }
                                }
                                if outcome == 2 && step == 0 {
                                    Err("decode failed".into())
                                } else {
                                    Ok(step)
                                }
                            },
                            |_, _| Ok(()),
                        )
                    },
                )
                .unwrap();
            if outcome == 1 {
                let deadline = Instant::now() + Duration::from_secs(5);
                while entered.load(Ordering::SeqCst) < 4 {
                    assert!(Instant::now() < deadline);
                    std::thread::park_timeout(Duration::from_millis(1));
                }
                job.cancel();
            }
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match job.try_recv() {
                    Ok(crate::depth_export::DepthExportEvent::Finished(result)) => {
                        assert_eq!(outcome == 0, result.is_ok());
                        break;
                    }
                    Ok(crate::depth_export::DepthExportEvent::Cancelled) => {
                        assert_eq!(outcome, 1);
                        break;
                    }
                    Ok(_) | Err(mpsc::TryRecvError::Empty) => {
                        assert!(Instant::now() < deadline);
                        std::thread::park_timeout(Duration::from_millis(1));
                    }
                    Err(error) => panic!("missing terminal event: {error}"),
                }
            }
            assert_eq!(active.load(Ordering::SeqCst), 0);
            owner.shutdown_and_join();
        }
    }

    #[test]
    fn flipbook_export_canvas_centers_and_composites_opaque_margin() {
        let rgba = image::RgbaImage::from_pixel(2, 1, image::Rgba([200, 40, 0, 128]));
        let canvas = fit_canvas(rgba, [4, 4], [20, 60, 100]);
        assert_eq!(canvas.dimensions(), (4, 4));
        assert_eq!(canvas.get_pixel(0, 0).0, [20, 60, 100, 255]);
        assert_eq!(canvas.get_pixel(0, 1).0, [110, 50, 50, 255]);
        assert!(canvas.pixels().all(|pixel| pixel[3] == 255));
    }
}
