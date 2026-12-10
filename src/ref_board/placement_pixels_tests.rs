//! App capture -> the production preparation worker -> unflattened RGBA.
//! The oracle captures the existing edited-copy pages and uses the Ctrl+E compositor.
use super::*;
use crate::bake_stage::BakeStage;
use crate::edited_clipboard_copy::{EditedClipboardPage, EditedClipboardPages};
use crate::export_dialog::{ExportComposite, ExportPageComposite};
use crate::grid_item::GridItem;
use crate::ref_board::board_state::{
    AcceptedPlacement, Monitor, PlacePosition, PlaceRequest, PlaceSource, RequestId,
};
use crate::ref_board::model::WorkspaceId;
use eframe::egui;
use std::sync::atomic::AtomicUsize;
use std::time::Duration;

const SOURCE_SIZE: [usize; 2] = [32, 24];

#[derive(Clone, Copy, Debug)]
enum PixelsCase {
    OpaqueUpscale,
    PartialAlphaUpscale,
    PartialAlphaDenoiseOnly,
}

impl PixelsCase {
    fn transparent(self) -> bool {
        !matches!(self, Self::OpaqueUpscale)
    }

    fn upscale(self) -> bool {
        !matches!(self, Self::PartialAlphaDenoiseOnly)
    }
}

// Always stop/join the real worker before the App fixture releases its data-dir
// override (including assertion unwinding). Never attach to the user's databases.
struct Worker(PrepareWorker);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.shutdown_and_join();
    }
}

fn placement(id: u64) -> AcceptedPlacement {
    AcceptedPlacement {
        workspace: WorkspaceId(1),
        request: PlaceRequest {
            origin: None,
            id: RequestId(id),
            source: PlaceSource::Main,
            position: PlacePosition::CursorMonitor(Monitor {
                device: "pixel-test".into(),
                work_rect: [0, 0, 1200, 900],
                dpi: 96,
            }),
        },
    }
}

fn displayed_page(idx: usize) -> crate::displayed_image_transform::DisplayedImageTransform {
    use crate::displayed_image_transform::*;
    DisplayedImageTransform::resolve(DisplayedImageTransformInput {
        mirror_x: false,
        page_idx: idx,
        viewport_rect: egui::Rect::from_min_size(
            egui::pos2(idx as f32 * 400.0, 0.0),
            egui::vec2(400.0, 600.0),
        ),
        source_size: egui::vec2(32.0, 24.0),
        texture_size: egui::vec2(32.0, 24.0),
        rotation: crate::rotation_db::Rotation::Cw90,
        free_rotation_rad: 0.0,
        content_bbox: None,
        fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
            crate::settings::FullscreenFitMode::Page,
        ),
        fit_scale_limits: FullscreenFitScaleLimits::default(),
        pixels_per_point: 1.0,
        placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
        pixel_fit: RectPixelFit::Texels,
    })
    .unwrap()
}

fn export_page(page: EditedClipboardPage) -> ExportPageComposite {
    ExportPageComposite {
        source: page.source,
        edits: page.edits,
        pdf_render_long_edge: 4096,
        predicted_size: SOURCE_SIZE,
        has_conceal_mask: false,
    }
}

fn render_edited_copy_pages(pages: EditedClipboardPages) -> image::RgbaImage {
    let composite = match pages {
        EditedClipboardPages::Single(page) => ExportComposite::Single(export_page(*page)),
        EditedClipboardPages::Spread { left, right } => ExportComposite::Spread {
            left: export_page(*left),
            right: export_page(*right),
        },
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let decoded = crate::export_dialog::decode_export_composite(&composite, &cancel, None).unwrap();
    let expected =
        crate::export_dialog::render_export_composite_owned(decoded, None, None, &cancel).unwrap();
    image::RgbaImage::from_raw(
        expected.image.size[0] as u32,
        expected.image.size[1] as u32,
        crate::capture::color_image_to_rgba(&expected.image),
    )
    .unwrap()
}

fn run_pixels_case(case: PixelsCase) {
    // setup_app_for_test owns the global test data-dir lock, override and temporary
    // DBs; taking another TestDataDirGuard here would deadlock that same lock.
    let mut app = crate::app::setup_app_for_test();
    let models = app.tmp.path().join("fake-models");
    std::fs::create_dir_all(&models).unwrap();
    for filename in [
        "realesrgan_x4plus_anime_6b.onnx",
        "dejpg_realplksr_otf.onnx",
    ] {
        // The lifecycle fake never reads these files or starts an external worker.
        std::fs::write(models.join(filename), b"fake worker model").unwrap();
    }
    let pipeline = crate::ai::trt_worker_lifecycle::test_support::fake_pipeline();
    let infer_calls: Arc<AtomicUsize> = pipeline.infer_calls.clone();
    app.ai_model_manager = Arc::new(crate::ai::model_manager::ModelManager::at_for_test(models));
    app.ai_runtime_init = crate::ai::runtime::AiRuntimeInitOwner::ready_for_test(Arc::new(
        crate::ai::runtime::AiRuntime::empty_with_lifecycle_for_test(pipeline.owner),
    ));
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    app.settings.capture_format = crate::capture::CaptureFormat::Png;
    app.fs_transparent_bg_mode = 1;
    let paths: Vec<_> = (0..2)
        .map(|page| app.tmp.path().join(format!("page-{page}.png")))
        .collect();
    for (page, path) in paths.iter().enumerate() {
        image::RgbaImage::from_fn(32, 24, |x, y| {
            let alpha = if case.transparent() {
                [0, 128, 255][((x / 4 + y / 4) % 3) as usize]
            } else {
                255
            };
            image::Rgba([
                40 + x as u8 * 4,
                60 + y as u8 * 5,
                100 + page as u8 * 35,
                alpha,
            ])
        })
        .save(path)
        .unwrap();
    }
    let originals: Vec<_> = paths
        .iter()
        .map(|path| std::fs::read(path).unwrap())
        .collect();
    app.install_new_items(
        paths.iter().cloned().map(GridItem::Image).collect(),
        vec![Some((32, 24)); 2],
    );
    app.fullscreen_idx = Some(0);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.fullscreen_page_layout
        .begin(crate::displayed_image_transform::FullscreenPageLayoutKind::Spread);
    app.fullscreen_page_layout.push(displayed_page(0));
    app.fullscreen_page_layout.push(displayed_page(1));
    for idx in 0..2 {
        let key = app.page_path_key(idx).unwrap();
        let params = crate::adjustment::AdjustParams {
            brightness: 8.0,
            post_filter: crate::adjustment::PostFilter::Sepia,
            upscale_model: case.upscale().then(|| "realesrgan_anime6b".into()),
            denoise_model: (!case.upscale()).then(|| "denoise_realplksr".into()),
            ..Default::default()
        };
        app.adjustment_page_params.insert(idx, params);
        app.rotation_db
            .as_ref()
            .unwrap()
            .set_key(&key, crate::rotation_db::Rotation::Cw90)
            .unwrap();
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::Cw90);
        let crop = crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 4.0,
                min_y: 2.0,
                max_x: 28.0,
                max_y: 22.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: Some(SOURCE_SIZE),
        };
        app.export_crop_db
            .as_ref()
            .unwrap()
            .set(&key, crop)
            .unwrap();
        app.export_crop_page_settings.insert(idx, crop);
        app.export_crop_pages.insert(idx);
        app.export_crop_page_keys.insert(key);
    }
    // EditRenderer opens all saved-edit databases on its worker even when a table
    // is empty. Explicitly create any not present in the App fixture template.
    crate::adjustment_db::AdjustmentDb::open().unwrap();
    crate::rotation_db::RotationDb::open().unwrap();
    crate::mask_db::MaskDb::open().unwrap();
    crate::local_adjust_db::LocalAdjustDb::open().unwrap();
    crate::conceal_db::ConcealDb::open().unwrap();
    crate::comic_db::ComicDb::open().unwrap();
    crate::export_crop::CropDb::open().unwrap();

    let (tx, rx) = mpsc::channel();
    let worker = Worker(
        PrepareWorker::start(PreparationControl::default(), None, move |result| {
            tx.send(result).unwrap();
        })
        .unwrap(),
    );
    let mut request_id = 0;
    let mut single_stage_pixels = Vec::new();
    for stage in BakeStage::ALL {
        app.settings.bake_stage_clipboard = stage;
        // Use a deliberately different setting to catch accidental capture of the
        // external-tool stage by the new producer's shared snapshot helper.
        app.settings.bake_stage_external_tool = if stage == BakeStage::Edits {
            BakeStage::DisplayAdjust
        } else {
            BakeStage::Edits
        };
        for fullscreen in [false, true] {
            let material = app.prepare_ref_board_material(0, fullscreen).unwrap();
            let PlacementMaterial::Edited(edited) = &material else {
                panic!("App must capture the edited material path");
            };
            assert_eq!(
                matches!(&edited.source, MaterializeSource::MergedSpread { .. }),
                fullscreen
            );
            let pages = app.prepare_edited_clipboard_pages(0, fullscreen).unwrap();
            assert_eq!(
                matches!(&pages, EditedClipboardPages::Spread { .. }),
                fullscreen
            );
            let expected = render_edited_copy_pages(pages);
            let before = infer_calls.load(Ordering::Acquire);
            request_id += 1;
            worker
                .0
                .send(placement(request_id), material, 64 * 1024 * 1024);
            let prepared = rx.recv_timeout(Duration::from_secs(30)).unwrap();
            assert_eq!(prepared.placement.request.id, RequestId(request_id));
            let actual = prepared.result.as_ref().unwrap();
            assert_eq!(
                actual.as_ref(),
                &expected,
                "{case:?}, {stage:?}, fullscreen={fullscreen}"
            );
            let factor = if case.upscale() && stage.includes_ai() {
                4
            } else {
                1
            };
            assert_eq!(
                actual.dimensions(),
                (20 * factor * if fullscreen { 2 } else { 1 }, 24 * factor)
            );
            if stage.includes_ai() {
                assert!(
                    infer_calls.load(Ordering::Acquire) > before,
                    "the real worker must execute the fake AI stage"
                );
            } else {
                assert_eq!(infer_calls.load(Ordering::Acquire), before);
            }
            if case.transparent() && (!case.upscale() || !stage.includes_ai()) {
                assert!(
                    actual.pixels().any(|pixel| pixel[3] == 0),
                    "transparent pixels survive {case:?} / {stage:?}"
                );
                assert!(
                    actual.pixels().any(|pixel| pixel[3] == 128),
                    "partial alpha survives {case:?} / {stage:?}"
                );
            } else {
                assert!(actual.pixels().all(|pixel| pixel[3] == 255));
            }
            if !fullscreen {
                single_stage_pixels.push(actual.clone());
            }
            // Release the FIFO's acknowledgement before sending the next page.
            drop(prepared);
        }
    }
    if case.upscale() {
        assert_ne!(
            single_stage_pixels[0], single_stage_pixels[1],
            "AI changes dimensions"
        );
    }
    assert_ne!(
        single_stage_pixels[1], single_stage_pixels[2],
        "display-only sepia is applied at the selected stage"
    );
    drop(worker);
    for (path, original) in paths.iter().zip(originals) {
        assert_eq!(
            std::fs::read(path).unwrap(),
            original,
            "source files are unchanged"
        );
    }
}

#[test]
fn ref_board_placement_pixels_match_edited_copy_all_stages_single_and_spread_opaque() {
    run_pixels_case(PixelsCase::OpaqueUpscale);
}

#[test]
fn ref_board_placement_pixels_match_edited_copy_all_stages_single_and_spread_partial_alpha() {
    run_pixels_case(PixelsCase::PartialAlphaUpscale);
}

#[test]
fn ref_board_placement_pixels_match_edited_copy_all_stages_single_and_spread_denoise_only_keeps_alpha()
 {
    run_pixels_case(PixelsCase::PartialAlphaDenoiseOnly);
}
