//! Frozen auto-upscale request shared by playback preparation and export.
use super::worker::{FlipbookFrameSpec, LoadedFrame, decode_frame_image, finish_frame_image};
use crate::ai::upscale::AiProcessSizeLimit;
use crate::books::{BookAiMaterials, BookAiSnapshot};
use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub(crate) struct FlipbookAi {
    // BookAiRunner is Send, not Sync. Export's existing decode callback is Sync;
    // this lock permits borrowing the closed runner there. Both AI producers
    // still use exactly one decoder so input/workspace allocation is serial.
    runner: Mutex<BookAiSnapshot>,
    limit: AiProcessSizeLimit,
    _activity: crate::LocalAiActivityLease,
    runtime_init: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
}

fn auto_params() -> crate::adjustment::AdjustParams {
    crate::adjustment::AdjustParams {
        upscale_model: Some("auto".into()),
        ..Default::default()
    }
}

impl FlipbookAi {
    fn new(
        materials: BookAiMaterials,
        runtime_init: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
        activity: crate::LocalAiActivityLease,
    ) -> Self {
        let limit = materials.policy.upscale_limit;
        // This only closes over frozen materials and the runtime owner. Runtime
        // waiting, source classification and inference happen on the worker.
        let runner = crate::books::book_ai_snapshot(materials, runtime_init.clone(), auto_params());
        Self {
            runner: Mutex::new(runner),
            limit,
            _activity: activity,
            runtime_init,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_runner_for_test(
        limit: AiProcessSizeLimit,
        runner: BookAiSnapshot,
        activity: crate::LocalAiActivityLease,
    ) -> Self {
        Self {
            runner: Mutex::new(runner),
            limit,
            _activity: activity,
            runtime_init: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("fake runner"),
        }
    }

    #[cfg(test)]
    pub(crate) fn ai_use_tracker_for_test(&self) -> Arc<crate::ai::idle_release::AiUseTracker> {
        self.runtime_init.trt_worker_lifecycle().ai_use_tracker()
    }

    /// Playback keeps its per-frame leases; only an export holds this job scope.
    pub(crate) fn hold_export_job(&self) -> crate::ai::idle_release::AiJobHold {
        self.runtime_init
            .trt_worker_lifecycle()
            .ai_use_tracker()
            .hold()
    }
}

impl crate::app::App {
    /// Pure capture, independent of fullscreen's AI toggle and page edits.
    pub(crate) fn flipbook_ai_snapshot(&self) -> FlipbookAi {
        FlipbookAi::new(
            self.flipbook_ai_materials(),
            self.ai_runtime_init.clone(),
            self.local_ai_activity_lease(),
        )
    }

    pub(crate) fn flipbook_ai_materials(&self) -> BookAiMaterials {
        let mut materials = self.book_ai_materials();
        materials.policy.transparent_bg_mode = u8::from(self.fs_transparent_bg_mode == 1);
        materials
    }
}

#[derive(Debug)]
pub(crate) enum AiFrameError {
    Decode(String),
    Ai(String),
}

impl std::fmt::Display for AiFrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decode(message) | Self::Ai(message) => f.write_str(message),
        }
    }
}

pub(crate) struct AiLoadedFrame {
    pub(crate) frame: LoadedFrame,
    pub(crate) used_upscale: bool,
}

/// PDF rasterization must leave room for the strict `< limit` selection gate.
fn pdf_long_edge_hint(display_long: u32, limit: AiProcessSizeLimit) -> u32 {
    display_long
        .min(
            limit
                .long_edge_px
                .max(limit.short_edge_px)
                .saturating_sub(1),
        )
        .max(1)
}

/// Fit both PDF axes strictly below their normalized long/short size limits.
/// Files and archive entries never pass through this PDF-only sizing policy.
fn pdf_ai_input_dims(size: [u32; 2], limit: AiProcessSizeLimit) -> [u32; 2] {
    let size = [size[0].max(1), size[1].max(1)];
    let max_long = limit
        .long_edge_px
        .max(limit.short_edge_px)
        .saturating_sub(1)
        .max(1);
    let max_short = limit
        .long_edge_px
        .min(limit.short_edge_px)
        .saturating_sub(1)
        .max(1);
    let scale = (max_long as f64 / size[0].max(size[1]) as f64)
        .min(max_short as f64 / size[0].min(size[1]) as f64)
        .min(1.0);
    [
        (size[0] as f64 * scale).floor().max(1.0) as u32,
        (size[1] as f64 * scale).floor().max(1.0) as u32,
    ]
}

/// Decode -> PDF input fit -> auto AI -> caller sizing -> saved rotation.
/// `source_size` is the AI output before sizing/rotation, also used by export
/// when its long-edge setting requests the original source dimensions.
pub(crate) fn load_rotated_frame(
    spec: &FlipbookFrameSpec,
    passwords: &HashMap<String, Option<String>>,
    long_edge_hint: u32,
    raw: Option<&crate::raw::RawDecodeContext>,
    cancel: &Arc<AtomicBool>,
    ai: &FlipbookAi,
    size_before_rotation: impl FnOnce([u32; 2]) -> [u32; 2],
) -> Result<AiLoadedFrame, AiFrameError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(AiFrameError::Decode("キャンセルしました".into()));
    }
    let pdf = matches!(spec.source, crate::books::CompositeSource::PdfPage { .. });
    let hint = if pdf {
        pdf_long_edge_hint(long_edge_hint, ai.limit)
    } else {
        long_edge_hint
    };
    let mut image =
        decode_frame_image(spec, passwords, hint, raw, cancel).map_err(AiFrameError::Decode)?;
    if pdf {
        let size = [image.resolution()[0] as u32, image.resolution()[1] as u32];
        let dims = pdf_ai_input_dims(size, ai.limit);
        if size != dims {
            let rgba = image::RgbaImage::from_raw(
                size[0],
                size[1],
                crate::save_with_metadata::color_image_to_rgba(&image),
            )
            .ok_or_else(|| AiFrameError::Decode("画像の寸法が無効です".into()))?;
            // Release the decoded pixels before allocating their replacement.
            drop(image);
            let rgba = crate::fast_resize::resize_rgba8_exact(
                &rgba,
                dims[0],
                dims[1],
                crate::fast_resize::Quality::Lanczos3,
            );
            image = egui::ColorImage::from_rgba_unmultiplied(
                [dims[0] as usize, dims[1] as usize],
                rgba.as_raw(),
            );
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(AiFrameError::Ai("キャンセルしました".into()));
    }
    let output = {
        let runner = ai
            .runner
            .lock()
            .map_err(|_| AiFrameError::Ai("AI 処理を継続できません".into()))?;
        (runner.run)(&image, cancel).map_err(AiFrameError::Ai)?
    };
    drop(image);
    if cancel.load(Ordering::Relaxed) {
        return Err(AiFrameError::Ai("キャンセルしました".into()));
    }
    let frame = finish_frame_image(output.image, spec.rotation, cancel, size_before_rotation)
        .map_err(AiFrameError::Ai)?;
    Ok(AiLoadedFrame {
        frame,
        used_upscale: output.used_upscale,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::upscale::should_process_rect;
    use crate::rotation_db::Rotation;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn flipbook_ai_auto_request_has_no_page_edits_or_other_ai_stages() {
        let params = auto_params();
        assert_eq!(params.upscale_model.as_deref(), Some("auto"));
        assert!(params.denoise_model.is_none());
        assert!(params.manga_upscale.is_none());
        let mut expected = crate::adjustment::AdjustParams::default();
        expected.upscale_model = Some("auto".into());
        assert_eq!(params, expected);
    }

    #[test]
    fn flipbook_ai_pdf_fit_is_strict_at_square_and_rectangular_boundaries() {
        for limit in [
            AiProcessSizeLimit::square(2048),
            AiProcessSizeLimit {
                long_edge_px: 4096,
                short_edge_px: 2048,
            },
            AiProcessSizeLimit {
                long_edge_px: 2048,
                short_edge_px: 4096,
            },
        ] {
            assert_eq!(
                pdf_long_edge_hint(8192, limit),
                limit.long_edge_px.max(limit.short_edge_px) - 1
            );
            assert_eq!(pdf_long_edge_hint(1024, limit), 1024);
            for input in [
                [2048, 2048],
                [4096, 2048],
                [2048, 4096],
                [8192, 6144],
                [6144, 8192],
                [1, 8192],
            ] {
                let dims = pdf_ai_input_dims(input, limit);
                assert!(
                    should_process_rect(dims[0], dims[1], limit),
                    "{input:?} -> {dims:?}, {limit:?}"
                );
                assert!(dims[0] <= input[0] && dims[1] <= input[1]);
            }
            assert_eq!(pdf_ai_input_dims([17, 11], limit), [17, 11]);
        }
        assert_eq!(
            pdf_ai_input_dims(
                [4096, 2048],
                AiProcessSizeLimit {
                    long_edge_px: 4096,
                    short_edge_px: 2048
                }
            ),
            [4094, 2047]
        );
    }

    #[test]
    fn flipbook_ai_pdf_fit_is_admitted_by_real_final_model_selection() {
        for limit in [
            AiProcessSizeLimit::square(2048),
            AiProcessSizeLimit {
                long_edge_px: 4096,
                short_edge_px: 2048,
            },
        ] {
            for input in [[4096, 2048], [2048, 4096]] {
                let dims = pdf_ai_input_dims(input, limit);
                let image = egui::ColorImage::filled(
                    [dims[0] as usize, dims[1] as usize],
                    egui::Color32::WHITE,
                );
                let snapshot = Arc::new(crate::mangajanai_addon::Snapshot {
                    generation: 0,
                    state: crate::mangajanai_addon::InstallationState::Missing,
                });
                let selected = crate::ai::final_pipeline::select_final_ai_models(
                    &image,
                    &auto_params(),
                    crate::settings::AiFeatureMode::HighQuality,
                    limit,
                    limit,
                    limit,
                    None,
                    snapshot,
                    crate::ai::upscale_slots::AdmittedUpscaleSelection::builtin(
                        auto_params().upscale_request(),
                    ),
                )
                .expect("strictly fitted PDF is admitted");
                assert!(selected.upscale.is_some());
                assert!(selected.denoise.is_none());
                assert!(!selected.info.upscale_size_limited);
            }
        }
    }

    #[test]
    fn flipbook_ai_shared_loader_fits_pdf_before_runner_and_rotates_after() {
        let count = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let observed = calls.clone();
        let limit = AiProcessSizeLimit {
            long_edge_px: 9,
            short_edge_px: 5,
        };
        let ai = FlipbookAi::with_runner_for_test(
            limit,
            BookAiSnapshot {
                run: Box::new(move |image, _| {
                    observed.fetch_add(1, Ordering::Relaxed);
                    assert_eq!(image.resolution(), [8, 4]);
                    assert!(should_process_rect(
                        image.resolution()[0] as u32,
                        image.resolution()[1] as u32,
                        limit
                    ));
                    Ok(crate::books::BookAiResult {
                        image: egui::ColorImage::filled([16, 8], egui::Color32::RED),
                        used_upscale: true,
                        info: Default::default(),
                    })
                }),
            },
            crate::LocalAiActivityLease::new(count.clone()),
        );
        crate::books::with_materialization_pdf_renderer_for_test(
            |priority| {
                assert_eq!(priority, crate::pdf_loader::JobPriority::HighNormal);
                Ok(egui::ColorImage::filled([10, 5], egui::Color32::WHITE))
            },
            || {
                let loaded = load_rotated_frame(
                    &FlipbookFrameSpec {
                        export: super::super::export_model::FrameExportMetadata {
                            visible_source_path: "fake-flipbook-ai.pdf".into(),
                            filename: "PDF".into(),
                            dirname: String::new(),
                            source_ext: "pdf".into(),
                        },
                        source: crate::books::CompositeSource::PdfPage {
                            pdf_path: "fake-flipbook-ai.pdf".into(),
                            page_num: 0,
                            password: None,
                        },
                        rotation: Rotation::Cw90,
                        display_name: "PDF".into(),
                        grid_position: None,
                    },
                    &HashMap::new(),
                    20,
                    None,
                    &Arc::new(AtomicBool::new(false)),
                    &ai,
                    |size| {
                        assert_eq!(size, [16, 8]);
                        [6, 3]
                    },
                )
                .unwrap();
                assert!(loaded.used_upscale);
                assert_eq!(loaded.frame.source_size, [16, 8]);
                assert_eq!(loaded.frame.rgba.dimensions(), (3, 6));
            },
        );
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert_eq!(count.load(Ordering::Relaxed), 1);
        drop(ai);
        assert_eq!(count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn flipbook_ai_files_and_zip_keep_native_input_even_above_limit() {
        use std::io::Write;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("source.png");
        image::RgbaImage::from_pixel(6, 4, image::Rgba([50, 80, 100, 255]))
            .save(&path)
            .unwrap();
        let archive = temp.path().join("source.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&archive).unwrap());
        zip.start_file("source.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&std::fs::read(&path).unwrap()).unwrap();
        zip.finish().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let ai = FlipbookAi::with_runner_for_test(
            AiProcessSizeLimit::square(3),
            BookAiSnapshot {
                run: Box::new(|image, _| {
                    assert_eq!(image.resolution(), [6, 4]);
                    Ok(crate::books::BookAiResult {
                        image: image.clone(),
                        used_upscale: false,
                        info: Default::default(),
                    })
                }),
            },
            crate::LocalAiActivityLease::new(count.clone()),
        );
        for source in [
            crate::books::CompositeSource::File { path },
            crate::books::CompositeSource::ZipEntry {
                zip_path: archive,
                entry_name: "source.png".into(),
            },
        ] {
            let loaded = load_rotated_frame(
                &FlipbookFrameSpec {
                    export: super::super::export_model::FrameExportMetadata::new(
                        &source,
                        crate::export_batch::source_path(&source).to_owned(),
                        "fixture".into(),
                        String::new(),
                    ),
                    source,
                    rotation: Rotation::Cw90,
                    display_name: "fixture".into(),
                    grid_position: None,
                },
                &HashMap::new(),
                2,
                None,
                &Arc::new(AtomicBool::new(false)),
                &ai,
                |size| size,
            )
            .unwrap();
            assert_eq!(loaded.frame.source_size, [6, 4]);
            assert_eq!(loaded.frame.rgba.dimensions(), (4, 6));
            assert!(!loaded.used_upscale);
        }
    }
}
