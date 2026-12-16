use super::*;
use crate::depth_export::{DepthExportEvent, DepthExportProcessOwner};
use crate::loop_anim::model::{AspectRatio, LoopAnimSource, SourceBasis};
use image::AnimationDecoder;
use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
};

fn recipe(source: &Path, format: ExportFormat) -> LoopAnimRecipe {
    let mut doc = LoopAnimDoc::new(
        LoopAnimSource {
            source: crate::image_combine::CombineSourceRef::File {
                path: source.to_owned(),
            },
            composition_identity: None,
            annotation_space: None,
        },
        SourceBasis {
            composed_size: [64, 48],
            composed_hash: 7,
        },
        [64, 48],
        [20, 30, 40],
    );
    doc.period_s = 1.;
    let mut export = LoopAnimExportOptions::for_document(&doc, format, AspectRatio::Source);
    export.fps = 24;
    export.repeats = if format == ExportFormat::Mp4 { 2 } else { 1 };
    LoopAnimRecipe { v: 1, doc, export }
}

fn frame(size: [u32; 2], step: u32) -> image::RgbaImage {
    image::RgbaImage::from_pixel(
        size[0],
        size[1],
        image::Rgba([step as u8 * 3, 80, 120, 255]),
    )
}

fn published(outcome: LoopAnimExportOutcome) -> (PathBuf, RecipeSave, Option<u64>) {
    match outcome {
        LoopAnimExportOutcome::Published {
            path,
            recipe,
            bytes,
        } => (path, recipe, bytes),
        other => panic!("expected publication: {other:?}"),
    }
}

#[test]
fn loop_anim_export_published_rename_records_recipe_under_actual_path_and_bytes() {
    let temp = tempfile::tempdir().unwrap();
    let recipe = recipe(&temp.path().join("source.png"), ExportFormat::Gif);
    let output = temp.path().join("out.gif");
    std::fs::write(&output, b"existing").unwrap();
    let size = recipe.export.canvas_size(&recipe.doc);
    let progress = Mutex::new(Vec::new());
    let (path, saved, bytes) = published(encode_and_save(
        temp.path(),
        &output,
        &recipe,
        OverwritePolicy::Rename,
        &AtomicBool::new(false),
        |step, _| Ok(frame(size, step)),
        &|completed, total| progress.lock().unwrap().push((completed, total)),
        &|| {},
    ));
    assert_ne!(path, output);
    assert_eq!(std::fs::read(&output).unwrap(), b"existing");
    assert!(matches!(saved, RecipeSave::Saved { effects } if effects.loop_anim_index_stale()));
    assert_eq!(bytes, Some(std::fs::metadata(&path).unwrap().len()));
    assert_eq!(
        store::read_recipe(temp.path(), &path).unwrap(),
        Some(recipe.clone())
    );
    assert!(store::read_recipe(temp.path(), &output).unwrap().is_none());
    let frames = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).unwrap(),
    ))
    .unwrap()
    .into_frames()
    .collect_frames()
    .unwrap();
    let total = timing::frame_count(recipe.doc.period_s, recipe.export.effective_fps());
    assert_eq!(frames.len(), total as usize);
    assert_eq!(progress.lock().unwrap().first(), Some(&(0, total)));
    assert_eq!(progress.lock().unwrap().last(), Some(&(total, total)));
    for (step, decoded) in frames.iter().enumerate() {
        assert_eq!(
            decoded.delay().numer_denom_ms(),
            (recipe.export.gif_delay_cs * 10, 1)
        );
        assert_eq!(decoded.buffer(), &frame(size, step as u32));
    }
}

#[test]
fn loop_anim_export_skip_preserves_existing_file_and_recipe_without_rendering() {
    let temp = tempfile::tempdir().unwrap();
    let mut recipe = recipe(&temp.path().join("source.png"), ExportFormat::Gif);
    let original = recipe.clone();
    let output = temp.path().join("out.gif");
    std::fs::write(&output, b"existing").unwrap();
    store::save_recipe(temp.path(), &output, &recipe).unwrap();
    recipe.doc.underlay = [100, 120, 140];
    let outcome = encode_and_save(
        temp.path(),
        &output,
        &recipe,
        OverwritePolicy::Skip,
        &AtomicBool::new(false),
        |_, _| panic!("skip must not render"),
        &|_, _| panic!("skip has no progress"),
        &|| panic!("skip never publishes"),
    );
    assert!(matches!(outcome, LoopAnimExportOutcome::Skipped { path } if path == output));
    assert_eq!(std::fs::read(&output).unwrap(), b"existing");
    assert_eq!(
        store::read_recipe(temp.path(), &output).unwrap(),
        Some(original)
    );
}

#[test]
fn loop_anim_export_recipe_failure_keeps_published_file() {
    let temp = tempfile::tempdir().unwrap();
    let recipe = recipe(&temp.path().join("source.png"), ExportFormat::Gif);
    let blocked_data = temp.path().join("data-is-file");
    std::fs::write(&blocked_data, b"do not replace").unwrap();
    let output = temp.path().join("out.gif");
    let size = recipe.export.canvas_size(&recipe.doc);
    let (path, saved, bytes) = published(encode_and_save(
        &blocked_data,
        &output,
        &recipe,
        OverwritePolicy::Replace,
        &AtomicBool::new(false),
        |step, _| Ok(frame(size, step)),
        &|_, _| {},
        &|| {},
    ));
    assert_eq!(path, output);
    assert!(matches!(saved, RecipeSave::Failed { reason } if !reason.is_empty()));
    assert!(bytes.is_some_and(|bytes| bytes > 0));
    assert_eq!(std::fs::read(&blocked_data).unwrap(), b"do not replace");
    assert!(
        image::codecs::gif::GifDecoder::new(std::io::BufReader::new(
            std::fs::File::open(output).unwrap()
        ))
        .is_ok()
    );
}

#[test]
fn loop_anim_export_cancel_before_publication_preserves_existing_output_and_recipe() {
    let temp = tempfile::tempdir().unwrap();
    let recipe = recipe(&temp.path().join("source.png"), ExportFormat::Gif);
    let output = temp.path().join("out.gif");
    std::fs::write(&output, b"existing").unwrap();
    store::save_recipe(temp.path(), &output, &recipe).unwrap();
    let cancel = AtomicBool::new(false);
    let size = recipe.export.canvas_size(&recipe.doc);
    let outcome = encode_and_save(
        temp.path(),
        &output,
        &recipe,
        OverwritePolicy::Replace,
        &cancel,
        |step, _| Ok(frame(size, step)),
        &|_, _| {},
        &|| cancel.store(true, Ordering::Release),
    );
    assert!(matches!(outcome, LoopAnimExportOutcome::Cancelled));
    assert_eq!(std::fs::read(&output).unwrap(), b"existing");
    assert_eq!(
        store::read_recipe(temp.path(), &output).unwrap(),
        Some(recipe)
    );
    assert_eq!(
        std::fs::read_dir(temp.path())
            .unwrap()
            .filter(|entry| entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("partial"))
            .count(),
        0
    );
}

#[test]
fn loop_anim_export_already_published_result_survives_later_cancellation() {
    let temp = tempfile::tempdir().unwrap();
    let recipe = recipe(&temp.path().join("source.png"), ExportFormat::Gif);
    let output = temp.path().join("out.gif");
    std::fs::write(&output, b"published").unwrap();
    let cancel = AtomicBool::new(true);
    assert!(check_cancel(&cancel).is_err());
    let (path, saved, _) = published(save_published_recipe(temp.path(), output.clone(), &recipe));
    assert_eq!(path, output);
    assert!(matches!(saved, RecipeSave::Saved { effects } if effects.loop_anim_index_stale()));
    assert_eq!(
        store::read_recipe(temp.path(), &output).unwrap(),
        Some(recipe)
    );
}

fn wait_terminal(
    job: &DepthExportJob<LoopAnimExportOutcome>,
) -> (Vec<(u32, u32)>, LoopAnimExportOutcome) {
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    let mut progress = Vec::new();
    loop {
        match job.try_recv() {
            Ok(DepthExportEvent::Progress { completed, total }) => {
                progress.push((completed, total))
            }
            Ok(DepthExportEvent::Finished(Ok(outcome))) => return (progress, outcome),
            Ok(_) => panic!("loop export must deliver one typed outcome"),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                panic!("lost typed terminal result")
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                assert!(Instant::now() < deadline, "export timed out");
                std::thread::yield_now();
            }
        }
    }
}

#[test]
fn loop_anim_export_single_channel_carries_progress_then_saved_recipe_effects() {
    let temp = tempfile::tempdir().unwrap();
    let data = temp.path().to_owned();
    let recipe = recipe(&data.join("source.png"), ExportFormat::Gif);
    let total = encoding_plan(&recipe.doc, &recipe.export).steps;
    let mut process = DepthExportProcessOwner::default();
    let job = process
        .client()
        .spawn_typed(
            egui::Context::default(),
            egui::ViewportId::ROOT,
            move |cancel, progress| {
                let size = recipe.export.canvas_size(&recipe.doc);
                Ok(encode_and_save(
                    &data,
                    &data.join("out.gif"),
                    &recipe,
                    OverwritePolicy::Replace,
                    cancel,
                    |step, _| Ok(frame(size, step)),
                    progress,
                    &|| {},
                ))
            },
        )
        .unwrap();
    let (progress, outcome) = wait_terminal(&job);
    assert_eq!(
        progress,
        (0..=total).map(|step| (step, total)).collect::<Vec<_>>()
    );
    assert!(
        matches!(outcome, LoopAnimExportOutcome::Published { recipe: RecipeSave::Saved { effects }, .. } if effects.loop_anim_index_stale())
    );
    process.shutdown_and_join();
    assert!(matches!(
        job.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
}

#[test]
fn loop_anim_export_plan_repeats_whole_cycles_without_duplicate_frame_copies() {
    let temp = tempfile::tempdir().unwrap();
    let recipe = recipe(&temp.path().join("source.png"), ExportFormat::Mp4);
    let plan = encoding_plan(&recipe.doc, &recipe.export);
    assert_eq!(plan.steps, 48);
    assert_eq!(plan.copies, 1);
    assert_eq!(plan.out_fps, 24);
    assert_eq!(plan.size, [64, 48]);
}

#[test]
fn loop_anim_export_plan_preserves_all_advertised_fps_and_gif_delays() {
    let temp = tempfile::tempdir().unwrap();
    let mut recipe = recipe(&temp.path().join("source.png"), ExportFormat::Mp4);
    recipe.doc.period_s = 2.5;
    for fps in super::super::model::limits::MP4_FPS {
        recipe.export.fps = fps;
        recipe.export.repeats = 3;
        recipe.validate().unwrap();
        let plan = encoding_plan(&recipe.doc, &recipe.export);
        assert_eq!(plan.out_fps, fps);
        assert_eq!(plan.steps, ((2.5_f64 * f64::from(fps)).round() as u32) * 3);
        assert_eq!(plan.copies, 1);
    }
    recipe.export =
        LoopAnimExportOptions::for_document(&recipe.doc, ExportFormat::Gif, AspectRatio::Source);
    for delay in super::super::model::limits::GIF_DELAYS {
        recipe.export.gif_delay_cs = delay;
        recipe.validate().unwrap();
        let plan = encoding_plan(&recipe.doc, &recipe.export);
        assert_eq!(plan.gif_delay_ticks, delay);
        assert_eq!(plan.steps, (250_f64 / f64::from(delay)).round() as u32);
        assert_eq!(plan.copies, 1);
    }
}

#[test]
fn loop_anim_export_replace_atomically_overwrites_file_and_upserts_only_its_recipe() {
    let temp = tempfile::tempdir().unwrap();
    let mut recipe = recipe(&temp.path().join("source.png"), ExportFormat::Gif);
    let output = temp.path().join("out.gif");
    std::fs::write(&output, b"previous output").unwrap();
    store::save_recipe(temp.path(), &output, &recipe).unwrap();
    recipe.doc.period_s = 2.;
    let size = recipe.export.canvas_size(&recipe.doc);
    let (actual, saved, _) = published(encode_and_save(
        temp.path(),
        &output,
        &recipe,
        OverwritePolicy::Replace,
        &AtomicBool::new(false),
        |step, _| Ok(frame(size, step)),
        &|_, _| {},
        &|| {},
    ));
    assert_eq!(actual, output);
    assert_ne!(std::fs::read(&output).unwrap(), b"previous output");
    assert!(matches!(saved, RecipeSave::Saved { .. }));
    assert_eq!(
        store::read_recipe(temp.path(), &output).unwrap(),
        Some(recipe)
    );
    let conn = rusqlite::Connection::open(temp.path().join("loop_animation.db")).unwrap();
    assert_eq!(
        conn.query_row("SELECT count(*) FROM loop_anim_recipes", [], |r| r
            .get::<_, u32>(0))
            .unwrap(),
        1
    );
}

#[test]
fn loop_anim_export_render_failure_does_not_publish_or_save_recipe() {
    let temp = tempfile::tempdir().unwrap();
    let recipe = recipe(&temp.path().join("source.png"), ExportFormat::Gif);
    let output = temp.path().join("out.gif");
    std::fs::write(&output, b"existing").unwrap();
    let outcome = encode_and_save(
        temp.path(),
        &output,
        &recipe,
        OverwritePolicy::Replace,
        &AtomicBool::new(false),
        |_, _| Err("readback failed".into()),
        &|_, _| {},
        &|| panic!("failure must not publish"),
    );
    assert!(
        matches!(outcome, LoopAnimExportOutcome::Failed(ExportFailure::Failed(reason)) if reason == "readback failed")
    );
    assert_eq!(std::fs::read(&output).unwrap(), b"existing");
    assert!(store::read_recipe(temp.path(), &output).unwrap().is_none());
}

#[test]
fn loop_anim_export_replace_rejects_source_alias_and_accepts_uppercase_output_extension() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source.gif");
    std::fs::write(&source, b"source must survive").unwrap();
    let recipe = recipe(&source, ExportFormat::Gif);
    assert!(
        prepare_output(
            &source,
            &recipe.export,
            &recipe.doc,
            OverwritePolicy::Replace
        )
        .is_err()
    );
    let output = temp.path().join("output.GIF");
    assert_eq!(
        prepare_output(
            &output,
            &recipe.export,
            &recipe.doc,
            OverwritePolicy::Replace
        )
        .unwrap(),
        output
    );
    assert_eq!(std::fs::read(source).unwrap(), b"source must survive");
}

mod gpu_tests {
    use super::*;
    use crate::anim_export_ui::{Destination, Naming, SourceNaming};
    use crate::egui037_stage4_gpu_tests::OffscreenGpu;
    use crate::loop_anim::model::{CameraMotion, NormalizedRect};

    fn fixture(
        source: &Path,
        format: ExportFormat,
    ) -> (OffscreenGpu, Arc<LoopAnimGpuSet>, LoopAnimRecipe) {
        let gpu = OffscreenGpu::new();
        let pixels = image::RgbaImage::from_fn(64, 48, |x, y| {
            image::Rgba([x as u8 * 3, y as u8 * 4, 120, 255])
        });
        pixels.save(source).unwrap();
        let mut recipe = recipe(source, format);
        recipe.doc.camera = Some(
            CameraMotion {
                start: NormalizedRect {
                    min: [0., 0.],
                    max: [0.8, 0.8],
                },
                middle: NormalizedRect {
                    min: [0.2, 0.2],
                    max: [1., 1.],
                },
            }
            .into(),
        );
        recipe.export =
            LoopAnimExportOptions::for_document(&recipe.doc, format, AspectRatio::Source);
        recipe.export.fps = 24;
        recipe.export.repeats = if format == ExportFormat::Mp4 { 2 } else { 1 };
        let image = egui::ColorImage::from_rgba_unmultiplied([64, 48], pixels.as_raw());
        let resources = Arc::new(LoopAnimGpuSet::new(&gpu.device, &gpu.queue, &image).unwrap());
        (gpu, resources, recipe)
    }

    #[test]
    fn loop_anim_export_gpu_renderer_repeats_frozen_cycle_and_camera_crop() {
        let temp = tempfile::tempdir().unwrap();
        let (gpu, resources, recipe) = fixture(&temp.path().join("source.png"), ExportFormat::Mp4);
        let renderer = LoopAnimExportRenderer::new(
            gpu.device,
            gpu.queue,
            resources,
            Arc::new(recipe.doc),
            &recipe.export,
        )
        .unwrap();
        let first = renderer.render(0).unwrap();
        assert_eq!(first, renderer.render(renderer.cycle).unwrap());
        assert_eq!(
            renderer.render(1).unwrap(),
            renderer.render(renderer.cycle + 1).unwrap()
        );
        assert_ne!(first, renderer.render(renderer.cycle / 2).unwrap());
    }

    fn run(format: ExportFormat) {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.png");
        let (gpu, resources, recipe) = fixture(&source, format);
        recipe.validate().unwrap();
        let plan = encoding_plan(&recipe.doc, &recipe.export);
        let active = Arc::new(AtomicUsize::new(0));
        let lease = Arc::new(crate::app::LocalAiActivityLease::new(active.clone()));
        let mut process = DepthExportProcessOwner::default();
        let job = start(
            &process.client(),
            egui::Context::default(),
            LoopAnimExportRequest {
                doc: Arc::new(recipe.doc.clone()),
                gpu: resources,
                options: recipe.export.clone(),
                naming: Naming {
                    destination: Destination::Folder {
                        path: temp.path().to_owned(),
                    },
                    template: "out".into(),
                    overwrite: OverwritePolicy::Replace,
                },
                source: SourceNaming::from_path(source),
                replace_origin: None,
                data_dir: temp.path().to_owned(),
                device: gpu.device,
                queue: gpu.queue,
            },
            lease,
        )
        .unwrap();
        let (progress, outcome) = wait_terminal(&job);
        let (path, saved, bytes) = published(outcome);
        process.shutdown_and_join();
        assert_eq!(active.load(Ordering::Acquire), 0);
        assert_eq!(progress.last(), Some(&(plan.steps, plan.steps)));
        assert!(bytes.is_some_and(|bytes| bytes > 0));
        assert!(matches!(saved, RecipeSave::Saved { effects } if effects.loop_anim_index_stale()));
        assert_eq!(
            store::read_recipe(temp.path(), &path).unwrap(),
            Some(recipe)
        );
        match format {
            ExportFormat::Gif => {
                let frames = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(
                    std::fs::File::open(path).unwrap(),
                ))
                .unwrap()
                .into_frames()
                .collect_frames()
                .unwrap();
                assert_eq!(frames.len(), plan.steps as usize);
                for frame in frames {
                    assert_eq!(frame.buffer().dimensions(), (plan.size[0], plan.size[1]));
                    assert_eq!(
                        frame.delay().numer_denom_ms(),
                        (plan.gif_delay_ticks * 10, 1)
                    );
                }
            }
            ExportFormat::Mp4 => {
                use ffmpeg_the_third as ffmpeg;
                let mut input = ffmpeg::format::input(&path).unwrap();
                assert_eq!(input.streams().len(), 1);
                let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
                assert_eq!(stream.avg_frame_rate(), ffmpeg::Rational(24, 1));
                let time_base = f64::from(stream.time_base());
                let index = stream.index();
                let mut decoder =
                    ffmpeg::codec::context::Context::from_parameters(stream.parameters())
                        .unwrap()
                        .decoder()
                        .video()
                        .unwrap();
                assert_eq!(
                    (decoder.width(), decoder.height()),
                    (plan.size[0], plan.size[1])
                );
                let mut timestamps = Vec::new();
                let mut drain = |decoder: &mut ffmpeg::decoder::Video| {
                    let mut frame = ffmpeg::util::frame::video::Video::empty();
                    while decoder.receive_frame(&mut frame).is_ok() {
                        timestamps.push(frame.timestamp().unwrap());
                    }
                };
                for packet in input.packets() {
                    let (stream, packet) = packet.unwrap();
                    if stream.index() == index {
                        decoder.send_packet(&packet).unwrap();
                        drain(&mut decoder);
                    }
                }
                decoder.send_eof().unwrap();
                drain(&mut decoder);
                assert_eq!(timestamps.len(), plan.steps as usize);
                for (frame, pts) in timestamps.into_iter().enumerate() {
                    assert!((pts as f64 * time_base - frame as f64 / 24.).abs() < 0.0001);
                }
            }
        }
    }

    #[test]
    fn loop_anim_export_gpu_gif_worker_roundtrip_saves_recipe_and_releases_lease() {
        run(ExportFormat::Gif);
    }
    #[test]
    fn loop_anim_export_gpu_mp4_worker_roundtrip_saves_recipe_and_releases_lease() {
        run(ExportFormat::Mp4);
    }
}
