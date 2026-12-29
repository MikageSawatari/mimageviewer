//! Ctrl+E export dialog support.
//!
//! The UI side snapshots source identity, edit state, and selected presets.
//! This module decodes and composes the source, encodes images, and writes files
//! on a worker so heavy CPU/I/O work never blocks egui.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

use eframe::egui;

use crate::conceal::{ConcealPreset, ExportFallbackFormat};
use crate::save_with_metadata::{SaveError, SaveOptions, SrcFormat, save_image_with_metadata};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFormat {
    Jpeg95,
    Png,
    Webp,
}

impl ExportFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg95 => "JPEG 95",
            Self::Png => "PNG",
            Self::Webp => "WebP",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg95 => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
        }
    }

    pub fn to_src_format(self) -> SrcFormat {
        match self {
            Self::Jpeg95 => SrcFormat::Jpeg,
            Self::Png => SrcFormat::Png,
            Self::Webp => SrcFormat::Webp,
        }
    }

    pub fn from_source(src_format: &SrcFormat, fallback: ExportFallbackFormat) -> Self {
        match src_format {
            SrcFormat::Jpeg => Self::Jpeg95,
            SrcFormat::Png => Self::Png,
            SrcFormat::Webp => Self::Webp,
            SrcFormat::Other(_) => match fallback {
                ExportFallbackFormat::Jpeg95 => Self::Jpeg95,
                ExportFallbackFormat::Png => Self::Png,
            },
        }
    }

    pub fn fallback_format(self) -> Option<ExportFallbackFormat> {
        match self {
            Self::Jpeg95 => Some(ExportFallbackFormat::Jpeg95),
            Self::Png => Some(ExportFallbackFormat::Png),
            Self::Webp => None,
        }
    }
}

#[cfg(test)]
mod composite_tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn raw_export_composite_decodes_full_libraw_pixels() {
        let path = PathBuf::from("vendor/raw-samples/1018.cr2");
        assert!(path.is_file(), "Run .\\scripts\\setup-raw-samples.ps1");
        let dims = crate::raw::raw_decoder::info(crate::raw::RawSource::Path(&path))
            .unwrap()
            .developed_dims;
        let raw = crate::raw::RawDecodeContext::new(
            Arc::new(crate::raw::RawDevelopExecutor::new(1).unwrap()),
            crate::raw::RawBrightness::None,
        );
        let composite = ExportComposite::Single(ExportPageComposite {
            source: crate::books::CompositeSource::File { path },
            edits: perf_identity_edits(),
            pdf_render_long_edge: 4096,
            source_size_before_ai: [dims[0] as usize, dims[1] as usize],
            predicted_size: [dims[0] as usize, dims[1] as usize],
            has_conceal_mask: false,
        });
        let decoded =
            decode_export_composite(&composite, &Arc::new(AtomicBool::new(false)), Some(&raw))
                .unwrap();
        let DecodedExportComposite::Single(page) = decoded else {
            panic!("expected one page")
        };
        assert_eq!(
            page.image.resolution(),
            [dims[0] as usize, dims[1] as usize]
        );
    }

    fn perf_identity_edits() -> crate::books::BakedEditSnapshot {
        crate::books::BakedEditSnapshot {
            ai_colorize: None,
            params: crate::adjustment::AdjustParams::default(),
            rotation: crate::rotation_db::Rotation::None,
            conceal: None,
            erase: None,
            local_adjust: None,
            comic: None,
            comic_source_dims: None,
            export_crop: None,
            crop_legacy_writeback: None,
            format: crate::capture::CaptureFormat::Png,
            jpeg_matte: crate::capture::JpegMatte::Black,
            stage: crate::bake_stage::BakeStage::DisplayAdjust,
            creative_lut: None,
            ai: None,
        }
    }

    #[test]
    fn ai_colorize_v6_ctrl_e_retains_both_spread_models_once_and_freezes_snapshots() {
        use crate::colorize::ColorizeMethod;
        use crate::export_material::ai_colorize_v6_tests as fixture;
        for right_method in [
            ColorizeMethod::Ai,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
        ] {
            let (sana, v6) = fixture::services();
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("source.png");
            fixture::write_source(&path);
            let left_method = if right_method == ColorizeMethod::Ai {
                ColorizeMethod::Ai
            } else {
                ColorizeMethod::LightV6Chroma
            };
            // Mixed Sana/V6 and same-model V6 spreads both retain each selected model once.
            let left_method = if right_method == ColorizeMethod::LightV6Chroma {
                ColorizeMethod::Ai
            } else {
                left_method
            };
            let mut expected = Vec::new();
            let mut page = |method| {
                let service = if method == ColorizeMethod::Ai {
                    &sana
                } else {
                    &v6
                };
                let (item, pixels) = fixture::item(&path, method, service);
                expected.push(pixels);
                ExportPageComposite {
                    source: item.source,
                    edits: item.edits,
                    pdf_render_long_edge: 4096,
                    source_size_before_ai: [32, 32],
                    predicted_size: [32, 32],
                    has_conceal_mask: false,
                }
            };
            let mut composite = ExportComposite::Spread {
                left: page(left_method),
                right: page(right_method),
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let mut leases = crate::books::AiColorizeExportLeases::default();
            for _ in 0..2 {
                composite
                    .retain_ai_colorize_exports(&mut leases, &cancel)
                    .unwrap();
            }
            assert_eq!(
                sana.export_lease_count_for_test(),
                usize::from(left_method == ColorizeMethod::Ai)
            );
            assert_eq!(
                v6.export_lease_count_for_test(),
                usize::from(right_method != ColorizeMethod::Ai)
            );
            let decoded = decode_export_composite(&composite, &cancel, None).unwrap();
            let borrowed = render_export_composite(&decoded, None, None, &cancel).unwrap();
            let owned = render_export_composite_owned(decoded, None, None, &cancel).unwrap();
            assert_eq!(borrowed.image, owned.image);
            for y in 0..32 {
                assert_eq!(
                    &owned.image.pixels()[y * 64..y * 64 + 32],
                    &expected[0].pixels()[y * 32..(y + 1) * 32]
                );
                assert_eq!(
                    &owned.image.pixels()[y * 64 + 32..(y + 1) * 64],
                    &expected[1].pixels()[y * 32..(y + 1) * 32]
                );
            }
            drop(leases);
            assert_eq!(sana.export_lease_count_for_test(), 0);
            assert_eq!(v6.export_lease_count_for_test(), 0);
        }
    }

    #[test]
    fn ai_colorize_v6_ctrl_e_operation_holds_mixed_leases_inside_render_until_terminal() {
        use crate::colorize::ColorizeMethod;
        use crate::export_material::ai_colorize_v6_tests as fixture;
        use std::sync::atomic::AtomicUsize;
        for terminal in ["success", "error", "cancel"] {
            let (sana, v6) = fixture::services();
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("source.png");
            fixture::write_source(&path);
            let calls = Arc::new(AtomicUsize::new(0));
            let page = |method, service| {
                let (mut item, _) = fixture::item(&path, method, service);
                let sana = Arc::clone(&sana);
                let v6 = Arc::clone(&v6);
                let calls = Arc::clone(&calls);
                item.edits.ai = Some(crate::books::BookAiSnapshot {
                    run: Box::new(move |image, cancel| {
                        assert_eq!(sana.export_lease_count_for_test(), 1);
                        assert_eq!(v6.export_lease_count_for_test(), 1);
                        calls.fetch_add(1, Ordering::Relaxed);
                        if terminal == "error" {
                            return Err("render fixture failure".into());
                        }
                        if terminal == "cancel" {
                            cancel.store(true, Ordering::Release);
                        }
                        Ok(crate::books::BookAiResult {
                            image: image.clone(),
                            used_upscale: false,
                            info: Default::default(),
                        })
                    }),
                });
                ExportPageComposite {
                    source: item.source,
                    edits: item.edits,
                    pdf_render_long_edge: 4096,
                    source_size_before_ai: [32, 32],
                    predicted_size: [32, 32],
                    has_conceal_mask: false,
                }
            };
            let request = ExportRequest {
                ai_runtime_init: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test(
                    "fake runner",
                ),
                source: ExportSource::RenderedSpread,
                original_format: SrcFormat::Png,
                output_format: ExportFormat::Png,
                output_dir: tmp.path().to_owned(),
                basename: "export".into(),
                scale: ExportScale::Full,
                composite: ExportComposite::Spread {
                    left: page(ColorizeMethod::Ai, &sana),
                    right: page(ColorizeMethod::LightV6Rgb, &v6),
                },
                entries: vec![ExportEntry {
                    label: "spread".into(),
                    suffix: "0".into(),
                    conceal_preset: None,
                    crop_override: None,
                }],
                include_metadata: false,
                local_ai_activity: None,
                raw: None,
            };
            let (tx, rx) = mpsc::channel();
            run_export(request, Arc::new(AtomicBool::new(false)), tx);
            let events: Vec<_> = rx.into_iter().collect();
            assert_eq!(
                calls.load(Ordering::Relaxed),
                if terminal == "success" { 2 } else { 1 }
            );
            match terminal {
                "success" => assert!(
                    events
                        .iter()
                        .any(|e| matches!(e, ExportEvent::Completed(_)))
                ),
                "error" => assert!(events.iter().any(|e| matches!(e, ExportEvent::Failed(_)))),
                _ => assert!(events.iter().any(|e| matches!(e, ExportEvent::Cancelled))),
            }
            assert_eq!(sana.export_lease_count_for_test(), 0);
            assert_eq!(v6.export_lease_count_for_test(), 0);
        }
    }

    #[test]
    fn ai_colorize_v6_ctrl_e_single_sana_retains_one_and_unused_v6_zero() {
        use crate::colorize::ColorizeMethod;
        use crate::export_material::ai_colorize_v6_tests as fixture;
        let (sana, v6) = fixture::services();
        let (item, expected) = fixture::item(Path::new("unused.png"), ColorizeMethod::Ai, &sana);
        let mut composite = ExportComposite::Single(ExportPageComposite {
            source: item.source,
            edits: item.edits,
            pdf_render_long_edge: 4096,
            source_size_before_ai: [32, 32],
            predicted_size: [32, 32],
            has_conceal_mask: false,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let mut leases = crate::books::AiColorizeExportLeases::default();
        composite
            .retain_ai_colorize_exports(&mut leases, &cancel)
            .unwrap();
        assert_eq!(sana.export_lease_count_for_test(), 1);
        assert_eq!(v6.export_lease_count_for_test(), 0);
        let ExportComposite::Single(page) = &composite else {
            unreachable!()
        };
        let rendered = render_export_composite_owned(
            DecodedExportComposite::Single(DecodedExportPage {
                edits: &page.edits,
                image: fixture::source(),
            }),
            None,
            None,
            &cancel,
        )
        .unwrap();
        assert_eq!(rendered.image, expected);
        drop(leases);
        assert_eq!(sana.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_ctrl_e_frozen_unavailable_cannot_submit_after_admission_opens() {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason};
        use crate::colorize::ColorizeMethod;
        use crate::export_material::ai_colorize_v6_tests as fixture;
        let (_, v6) = fixture::services();
        let (item, _) = fixture::item(Path::new("unused.png"), ColorizeMethod::LightV6Rgb, &v6);
        let mut composite = ExportComposite::Single(ExportPageComposite {
            source: item.source,
            edits: item.edits,
            pdf_render_long_edge: 4096,
            source_size_before_ai: [32, 32],
            predicted_size: [32, 32],
            has_conceal_mask: false,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        let mut leases = crate::books::AiColorizeExportLeases::default();
        v6.set_admission(Admission::Closed(ClosedReason::ModeRestricted));
        composite
            .retain_ai_colorize_exports(&mut leases, &cancel)
            .unwrap();
        v6.set_admission(Admission::Accepting("ai-colorize-test-models".into()));
        let ExportComposite::Single(page) = &composite else {
            unreachable!()
        };
        let rendered = render_export_composite_owned(
            DecodedExportComposite::Single(DecodedExportPage {
                edits: &page.edits,
                image: fixture::source(),
            }),
            None,
            None,
            &cancel,
        )
        .unwrap();
        assert_eq!(rendered.image, fixture::source());
        assert!(rendered.ai_results[0].ai_colorize_skipped);
        assert_eq!(v6.export_lease_count_for_test(), 0);
        assert_eq!(v6.pending_count(), 0);
    }

    fn lease_test_request(composite: ExportComposite, output_dir: &Path) -> ExportRequest {
        ExportRequest {
            ai_runtime_init: crate::ai::runtime::AiRuntimeInitOwner::failed_for_test("fake runner"),
            source: ExportSource::RenderedSpread,
            original_format: SrcFormat::Png,
            output_format: ExportFormat::Png,
            output_dir: output_dir.to_owned(),
            basename: "lease-test".into(),
            scale: ExportScale::Full,
            composite,
            entries: vec![ExportEntry {
                label: "spread".into(),
                suffix: "0".into(),
                conceal_preset: None,
                crop_override: None,
            }],
            include_metadata: false,
            local_ai_activity: None,
            raw: None,
        }
    }

    #[test]
    fn ai_colorize_v6_ctrl_e_cancel_and_decode_error_drop_both_leases() {
        use crate::colorize::ColorizeMethod;
        use crate::export_material::ai_colorize_v6_tests as fixture;
        use std::time::Duration;
        for cancelled in [false, true] {
            let (sana, v6) = fixture::services();
            let page = |method, service| {
                let (item, _) = fixture::item(Path::new("fixture.pdf"), method, service);
                ExportPageComposite {
                    source: crate::books::CompositeSource::PdfPage {
                        pdf_path: "fixture.pdf".into(),
                        page_num: 0,
                        password: None,
                    },
                    edits: item.edits,
                    pdf_render_long_edge: 4096,
                    source_size_before_ai: [32, 32],
                    predicted_size: [32, 32],
                    has_conceal_mask: false,
                }
            };
            let tmp = tempfile::tempdir().unwrap();
            let request = lease_test_request(
                ExportComposite::Spread {
                    left: page(ColorizeMethod::Ai, &sana),
                    right: page(ColorizeMethod::LightV6Rgb, &v6),
                },
                tmp.path(),
            );
            let cancel = Arc::new(AtomicBool::new(false));
            let worker_cancel = Arc::clone(&cancel);
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let (tx, rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                crate::books::with_materialization_pdf_renderer_for_test(
                    move |_| {
                        entered_tx.send(()).unwrap();
                        release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                        Err("decode fixture failure".into())
                    },
                    || run_export(request, worker_cancel, tx),
                );
            });
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(sana.export_lease_count_for_test(), 1);
            assert_eq!(v6.export_lease_count_for_test(), 1);
            cancel.store(cancelled, Ordering::Release);
            assert_eq!(sana.export_lease_count_for_test(), 1);
            assert_eq!(v6.export_lease_count_for_test(), 1);
            release_tx.send(()).unwrap();
            worker.join().unwrap();
            let events: Vec<_> = rx.into_iter().collect();
            if cancelled {
                assert!(
                    events
                        .iter()
                        .any(|event| matches!(event, ExportEvent::Cancelled))
                );
            } else {
                assert!(
                    events
                        .iter()
                        .any(|event| matches!(event, ExportEvent::Failed(_)))
                );
            }
            assert_eq!(sana.export_lease_count_for_test(), 0);
            assert_eq!(v6.export_lease_count_for_test(), 0);
        }
    }

    #[test]
    fn ai_colorize_v6_ctrl_e_disabled_pages_do_not_wait_or_retain() {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason};
        use crate::colorize::{ColorizeMethod, ColorizeMode};
        use crate::export_material::ai_colorize_v6_tests as fixture;
        use std::time::Duration;
        for (enabled_left, stage) in [
            (false, crate::bake_stage::BakeStage::DisplayAdjust),
            (true, crate::bake_stage::BakeStage::DisplayAdjust),
            (true, crate::bake_stage::BakeStage::Edits),
        ] {
            let expects_left = enabled_left && stage.includes_display_adjust();
            let (sana, v6) = fixture::services();
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join("source.png");
            fixture::write_source(&path);
            let make_page = |method, service, enabled: bool| {
                let (mut item, _) = fixture::item(&path, method, service);
                if !enabled {
                    item.edits.params.colorize.mode = ColorizeMode::Disabled;
                }
                item.edits.stage = stage;
                ExportPageComposite {
                    source: crate::books::CompositeSource::PdfPage {
                        pdf_path: "fixture.pdf".into(),
                        page_num: 0,
                        password: None,
                    },
                    edits: item.edits,
                    pdf_render_long_edge: 4096,
                    source_size_before_ai: [32, 32],
                    predicted_size: [32, 32],
                    has_conceal_mask: false,
                }
            };
            let request = lease_test_request(
                ExportComposite::Spread {
                    left: make_page(ColorizeMethod::Ai, &sana, enabled_left),
                    right: make_page(ColorizeMethod::LightV6Rgb, &v6, false),
                },
                tmp.path(),
            );
            v6.set_admission(Admission::Closed(ClosedReason::Checking));
            if !expects_left {
                sana.set_admission(Admission::Closed(ClosedReason::Checking));
            }
            let worker_sana = Arc::clone(&sana);
            let worker_v6 = Arc::clone(&v6);
            let (done_tx, done_rx) = mpsc::channel();
            let worker = std::thread::spawn(move || {
                let (tx, rx) = mpsc::channel();
                crate::books::with_materialization_pdf_renderer_for_test(
                    move |_| {
                        assert_eq!(
                            worker_sana.export_lease_count_for_test(),
                            usize::from(expects_left)
                        );
                        assert_eq!(worker_v6.export_lease_count_for_test(), 0);
                        Ok(fixture::source())
                    },
                    || run_export(request, Arc::new(AtomicBool::new(false)), tx),
                );
                done_tx.send(rx.into_iter().collect::<Vec<_>>()).unwrap();
            });
            let events = done_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("disabled source must not wait for Checking");
            worker.join().unwrap();
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, ExportEvent::Completed(_)))
            );
            assert_eq!(sana.export_lease_count_for_test(), 0);
            assert_eq!(v6.export_lease_count_for_test(), 0);
        }
    }

    #[test]
    fn ai_colorize_v6_ctrl_e_animated_webp_rejected_without_retaining_or_waiting() {
        use crate::ai::sana_colorize::service::{Admission, ClosedReason};
        use crate::colorize::ColorizeMethod;
        use crate::export_material::ai_colorize_v6_tests as fixture;
        let (sana, _) = fixture::services();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("animated.webp");
        std::fs::write(&path, b"RIFF\x0c\0\0\0WEBPANIM\0\0\0\0").unwrap();
        let (item, _) = fixture::item(&path, ColorizeMethod::Ai, &sana);
        sana.set_admission(Admission::Closed(ClosedReason::Checking));
        let mut request = lease_test_request(
            ExportComposite::Single(ExportPageComposite {
                source: item.source,
                edits: item.edits,
                pdf_render_long_edge: 4096,
                source_size_before_ai: [32, 32],
                predicted_size: [32, 32],
                has_conceal_mask: false,
            }),
            tmp.path(),
        );
        request.source = ExportSource::File { path };
        request.original_format = SrcFormat::Webp;
        let (tx, rx) = mpsc::channel();
        let worker =
            std::thread::spawn(move || run_export(request, Arc::new(AtomicBool::new(false)), tx));
        assert!(matches!(
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),
            ExportEvent::Failed(_)
        ));
        worker.join().unwrap();
        assert_eq!(sana.export_lease_count_for_test(), 0);
    }

    #[test]
    fn legacy_crop_prediction_uses_the_pre_ai_page_dimensions() {
        let mut edits = perf_identity_edits();
        edits.export_crop = Some(crate::export_crop::CropSettings {
            rect: crate::export_crop::CropRect {
                min_x: 2.0,
                min_y: 1.0,
                max_x: 6.0,
                max_y: 3.0,
            },
            aspect_mode: crate::export_crop::CropAspectMode::Free,
            source_size: None,
        });
        let page = ExportPageComposite {
            source: crate::books::CompositeSource::File {
                path: PathBuf::from("unused.png"),
            },
            edits,
            pdf_render_long_edge: 4096,
            source_size_before_ai: [8, 4],
            predicted_size: [16, 8],
            has_conceal_mask: false,
        };
        assert_eq!(page.render_size().unwrap(), [8, 4]);
        assert_eq!(page.edits.export_crop.unwrap().source_size, None);
    }

    #[test]
    fn owned_identity_export_preserves_the_decoded_pixel_buffer() {
        let page = ExportPageComposite {
            source: crate::books::CompositeSource::File {
                path: PathBuf::from("unused.png"),
            },
            edits: perf_identity_edits(),
            pdf_render_long_edge: 4096,
            source_size_before_ai: [2, 1],
            predicted_size: [2, 1],
            has_conceal_mask: false,
        };
        let image = egui::ColorImage::new([2, 1], vec![egui::Color32::RED, egui::Color32::BLUE]);
        let decoded_pixels = image.pixels().as_ptr();
        let decoded = DecodedExportComposite::Single(DecodedExportPage {
            edits: &page.edits,
            image,
        });
        let cancel = Arc::new(AtomicBool::new(false));

        let rendered = render_export_composite_owned(decoded, None, None, &cancel).unwrap();

        assert_eq!(rendered.pixels().as_ptr(), decoded_pixels);
        assert_eq!(
            rendered.pixels(),
            vec![egui::Color32::RED, egui::Color32::BLUE]
        );
    }

    /// 15126x5795 の単枚 `_0` PNG を、実際の Ctrl+E と同じ主要段に分けて測る。
    /// 大量メモリと時間を使うため通常テストからは外し、性能修正時に明示実行する。
    #[test]
    #[ignore = "90 MP Ctrl+E performance measurement"]
    fn export_single_90mp_stage_timings() {
        use image::ImageEncoder;
        use std::time::Instant;

        const WIDTH: usize = 15_126;
        const HEIGHT: usize = 5_795;
        let temp = tempfile::tempdir().unwrap();
        let source_path = temp.path().join("source-90mp.png");

        // 圧縮が極端に軽い単色にはせず、規則的な色変化で 90 MP の通常 PNG を作る。
        // source 作成時間は測定区間に含めない。
        let mut source_rgba = vec![0_u8; WIDTH * HEIGHT * 4];
        for (index, pixel) in source_rgba.chunks_exact_mut(4).enumerate() {
            let x = index % WIDTH;
            let y = index / WIDTH;
            pixel.copy_from_slice(&[
                ((x / 17 + y / 31) & 0xff) as u8,
                ((x / 47 + y / 13) & 0xff) as u8,
                ((x / 7 + y / 61) & 0xff) as u8,
                255,
            ]);
        }
        let source_file = std::fs::File::create(&source_path).unwrap();
        image::codecs::png::PngEncoder::new(source_file)
            .write_image(
                &source_rgba,
                WIDTH as u32,
                HEIGHT as u32,
                image::ColorType::Rgba8.into(),
            )
            .unwrap();
        drop(source_rgba);

        let composite = ExportComposite::Single(ExportPageComposite {
            source: crate::books::CompositeSource::File { path: source_path },
            edits: perf_identity_edits(),
            pdf_render_long_edge: 4096,
            source_size_before_ai: [WIDTH, HEIGHT],
            predicted_size: [WIDTH, HEIGHT],
            has_conceal_mask: false,
        });
        let cancel = Arc::new(AtomicBool::new(false));

        let started = Instant::now();
        let decoded = decode_export_composite(&composite, &cancel, None).unwrap();
        let decode = started.elapsed();

        let started = Instant::now();
        let composed = render_export_composite_owned(decoded, None, None, &cancel).unwrap();
        let compose = started.elapsed();

        let started = Instant::now();
        let scaled = scale_export_pixels(Cow::Owned(composed.image), ExportScale::Full)
            .unwrap()
            .into_owned();
        let scale = started.elapsed();

        let started = Instant::now();
        let rgba = crate::capture::color_image_to_rgba(&scaled);
        let rgba_conversion = started.elapsed();

        let started = Instant::now();
        let mut encoded = Vec::new();
        image::codecs::png::PngEncoder::new(&mut encoded)
            .write_image(
                &rgba,
                WIDTH as u32,
                HEIGHT as u32,
                image::ColorType::Rgba8.into(),
            )
            .unwrap();
        let encode = started.elapsed();

        let millis = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
        println!(
            "ctrl_e_90mp width={WIDTH} height={HEIGHT} pixels={} decode_ms={:.3} \
             compose_ms={:.3} scale_ms={:.3} rgba_ms={:.3} encode_ms={:.3} total_ms={:.3} \
             encoded_bytes={}",
            WIDTH * HEIGHT,
            millis(decode),
            millis(compose),
            millis(scale),
            millis(rgba_conversion),
            millis(encode),
            millis(decode + compose + scale + rgba_conversion + encode),
            encoded.len(),
        );
        assert_eq!(scaled.resolution(), [WIDTH, HEIGHT]);
    }

    #[test]
    fn sns_entry_plan_keeps_authoring_coordinates_for_the_worker() {
        let frames = vec![
            crate::export_crop::CropRect {
                min_x: 0.0,
                min_y: 0.0,
                max_x: 277.0,
                max_y: 400.0,
            },
            crate::export_crop::CropRect {
                min_x: 277.0,
                min_y: 0.0,
                max_x: 555.0,
                max_y: 400.0,
            },
            crate::export_crop::CropRect {
                min_x: 555.0,
                min_y: 0.0,
                max_x: 832.0,
                max_y: 400.0,
            },
        ];
        let entries = plan_export_entries(
            &frames,
            Some([832, 400]),
            &[true; 5],
            true,
            &[None, None, None, None],
        )
        .unwrap();

        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.label.as_str(), entry.suffix.as_str()))
                .collect::<Vec<_>>(),
            vec![("1 / 3", "1"), ("2 / 3", "2"), ("3 / 3", "3")]
        );
        assert_eq!(entries[1].crop_override, Some((frames[1], [832, 400])));
        assert!(entries.iter().all(|entry| entry.conceal_preset.is_none()));
    }

    #[test]
    fn normal_entry_plan_only_overrides_conceal_for_selected_presets() {
        let slots = [
            Some(ConcealPreset {
                name: "one".to_string(),
                ..Default::default()
            }),
            None,
            Some(ConcealPreset {
                name: "three".to_string(),
                ..Default::default()
            }),
            Some(ConcealPreset::default()),
        ];
        let entries =
            plan_export_entries(&[], None, &[true, true, true, false, true], true, &slots).unwrap();

        assert_eq!(
            entries
                .iter()
                .map(|entry| (entry.label.as_str(), entry.suffix.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("現在の設定", "0"),
                ("プリセット1: one", "1"),
                ("プリセット4", "4"),
            ]
        );
        assert!(entries[0].conceal_preset.is_none());
        assert!(
            entries[1..]
                .iter()
                .all(|entry| entry.conceal_preset.is_some())
        );
        assert!(entries.iter().all(|entry| entry.crop_override.is_none()));
    }

    #[test]
    fn sns_split_filename_numbers_follow_total_digits_and_reserve_every_target() {
        for total in [3, 9, 10, 12, 20] {
            let frames = vec![crate::export_crop::CropRect::full(10, 10); total];
            let entries = plan_export_entries(
                &frames,
                Some([10, 10]),
                &[true; 5],
                true,
                &[None, None, None, None],
            )
            .unwrap();
            let suffixes: Vec<&str> = entries.iter().map(|entry| entry.suffix.as_str()).collect();
            let expected: Vec<String> = (1..=total)
                .map(|n| {
                    if total < 10 {
                        n.to_string()
                    } else {
                        format!("{n:02}")
                    }
                })
                .collect();
            assert_eq!(suffixes, expected);
            for suffix in &suffixes {
                let temp = tempfile::tempdir().unwrap();
                assert_eq!(
                    resolve_session_basename(temp.path(), "split", "png", &suffixes).unwrap(),
                    "split"
                );
                let occupied = temp.path().join(format!("split_{suffix}.png"));
                assert_eq!(target_path(temp.path(), "split", suffix, "png"), occupied);
                std::fs::write(&occupied, b"occupied").unwrap();
                std::fs::write(
                    temp.path().join(format!("split_0001_{suffix}.png")),
                    b"occupied",
                )
                .unwrap();
                assert_eq!(
                    resolve_session_basename(temp.path(), "split", "png", &suffixes).unwrap(),
                    "split_0002"
                );
                assert_eq!(std::fs::read(occupied).unwrap(), b"occupied");
            }
        }
    }

    #[test]
    fn session_basename_keeps_a_free_name_and_reserves_every_suffix() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(
            resolve_session_basename(temp.path(), "sample", "png", &["0", "1"]).unwrap(),
            "sample"
        );
        std::fs::write(temp.path().join("sample_1.png"), b"occupied").unwrap();
        assert_eq!(
            resolve_session_basename(temp.path(), "sample", "png", &["0", "1"]).unwrap(),
            "sample_0001"
        );
    }

    #[test]
    fn long_edge_scale_downscales_without_upscaling() {
        assert_eq!(
            ExportScale::LongEdge(1000).scaled_size([4000, 2000]),
            [1000, 500]
        );
        assert_eq!(
            ExportScale::LongEdge(4096).scaled_size([1920, 1080]),
            [1920, 1080]
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum ExportScale {
    #[default]
    Full,
    Half,
    Quarter,
    /// 長辺を指定 px 以下に縮小する (アップスケールはしない)。
    LongEdge(u32),
}

impl ExportScale {
    /// 固定倍率の選択肢 (ダイアログのラジオで列挙する)。長辺 px 指定は別 UI で扱う。
    pub const FIXED: [Self; 3] = [Self::Full, Self::Half, Self::Quarter];
    /// 長辺 px 指定モードの既定値・範囲。
    pub const DEFAULT_LONG_EDGE: u32 = 2048;
    pub const LONG_EDGE_MIN: u32 = 256;
    pub const LONG_EDGE_MAX: u32 = 16384;

    pub fn label(self) -> String {
        match self {
            Self::Full => "そのまま".to_string(),
            Self::Half => "1/2 サイズ".to_string(),
            Self::Quarter => "1/4 サイズ".to_string(),
            Self::LongEdge(px) => format!("長辺 {px}px 以下"),
        }
    }

    /// crop / 合成済みサイズを入力に、出力ピクセルサイズを返す。
    /// `LongEdge(n)` は長辺が n を超えるときだけ縮小し、アップスケールはしない。
    pub fn scaled_size(self, size: [usize; 2]) -> [usize; 2] {
        let w = size[0].max(1);
        let h = size[1].max(1);
        match self {
            Self::Full => [w, h],
            Self::Half => Self::scaled_by_factor(w, h, 0.5),
            Self::Quarter => Self::scaled_by_factor(w, h, 0.25),
            Self::LongEdge(px) => {
                let target = px.max(1) as usize;
                let long = w.max(h);
                if long <= target {
                    [w, h]
                } else {
                    Self::scaled_by_factor(w, h, target as f32 / long as f32)
                }
            }
        }
    }

    fn scaled_by_factor(w: usize, h: usize, factor: f32) -> [usize; 2] {
        [
            ((w as f32 * factor).round() as usize).max(1),
            ((h as f32 * factor).round() as usize).max(1),
        ]
    }
}

#[derive(Clone, Debug)]
pub enum ExportSource {
    File {
        path: PathBuf,
    },
    ZipEntry {
        zip_path: PathBuf,
        entry_name: String,
    },
    PdfPage,
    RenderedSpread,
}

#[derive(Clone)]
pub struct ExportEntry {
    pub label: String,
    /// File-name number, including any zero padding decided by `plan_export_entries`.
    pub suffix: String,
    pub conceal_preset: Option<ConcealPreset>,
    /// SNS 分割の枠と、その枠を作成したときの合成画像サイズ。
    pub crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
}

pub struct ExportRequest {
    pub ai_runtime_init: Arc<crate::ai::runtime::AiRuntimeInitOwner>,
    pub source: ExportSource,
    pub original_format: SrcFormat,
    pub output_format: ExportFormat,
    pub output_dir: PathBuf,
    pub basename: String,
    pub composite: ExportComposite,
    pub scale: ExportScale,
    pub entries: Vec<ExportEntry>,
    pub include_metadata: bool,
    /// プリセット再合成が final AI を回している間、ローカル AI 利用中であることを
    /// remote 側の acquire barrier へ見せ続ける lease。AI を使わない export では `None`。
    /// lease は crate 内でしか作れないので、外から組み立てるときは常に `None`。
    pub local_ai_activity: Option<crate::app::LocalAiActivityLease>,
    pub raw: Option<crate::raw::RawDecodeContext>,
}

pub struct ExportPageComposite {
    /// worker がデコードする元ページ。
    pub source: crate::books::CompositeSource,
    /// 選択された焼き込み段までを再構成する編集スナップショット。
    pub edits: crate::books::BakedEditSnapshot,
    pub pdf_render_long_edge: u32,
    /// worker のデコード後・AI 前の予測寸法。旧形式 crop の基準補完に使う。
    pub source_size_before_ai: [usize; 2],
    /// 回転・切り取りを適用する前の合成予測寸法。
    pub predicted_size: [usize; 2],
    pub has_conceal_mask: bool,
}

impl ExportPageComposite {
    pub fn render_size(&self) -> Result<[usize; 2], String> {
        self.render_size_with_crop(None)
    }

    pub fn render_size_with_crop(
        &self,
        crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
    ) -> Result<[usize; 2], String> {
        crate::books::predicted_export_entry_size(
            self.predicted_size,
            self.source_size_before_ai,
            &self.edits,
            crop_override,
        )
    }
}

pub enum ExportComposite {
    PlaneView(crate::plane_view_wgpu::PlaneFrameRequest),
    Single(ExportPageComposite),
    Spread {
        left: ExportPageComposite,
        right: ExportPageComposite,
    },
}

impl ExportComposite {
    #[cfg(test)]
    fn retain_ai_colorize_exports(
        &mut self,
        leases: &mut crate::books::AiColorizeExportLeases,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        self.retain_ai_colorize_exports_for_entries(leases, cancel, &[])
    }

    fn retain_ai_colorize_exports_for_entries(
        &mut self,
        leases: &mut crate::books::AiColorizeExportLeases,
        cancel: &AtomicBool,
        entries: &[ExportEntry],
    ) -> Result<(), String> {
        let mut retain = |page: &mut ExportPageComposite| {
            let requires_composite = if entries.is_empty() {
                crate::books::export_entry_requires_composite(&page.edits, None, None)
            } else {
                entries.iter().any(|entry| {
                    crate::books::export_entry_requires_composite(
                        &page.edits,
                        entry.conceal_preset.as_ref(),
                        entry.crop_override,
                    )
                })
            };
            if requires_composite
                && crate::books::page_requests_ai_colorize(page.edits.stage, &page.edits.params)
                && let Some(snapshot) = &page.edits.ai_colorize
            {
                page.edits.ai_colorize = Some(leases.retain_snapshot(snapshot, cancel)?);
            }
            Ok(())
        };
        match self {
            Self::PlaneView(_) => Ok(()),
            Self::Single(page) => retain(page),
            Self::Spread { left, right } => {
                retain(left)?;
                retain(right)
            }
        }
    }

    pub(crate) fn output_size(&self, scale: ExportScale, fallback: [usize; 2]) -> [usize; 2] {
        match self {
            Self::PlaneView(request) => {
                let size = request
                    .with_choice(crate::plane_view_wgpu::PlaneOutputChoice::Export(scale))
                    .size;
                [size[0] as usize, size[1] as usize]
            }
            _ => scale.scaled_size(fallback),
        }
    }

    /// プリセット出力 (`_1`〜`_4`) を作れるか = 隠蔽マスクを持つページがあるか。
    pub fn has_conceal_mask(&self) -> bool {
        match self {
            Self::PlaneView(_) => false,
            Self::Single(page) => page.has_conceal_mask,
            Self::Spread { left, right } => left.has_conceal_mask || right.has_conceal_mask,
        }
    }

    pub(crate) fn has_ai_materials(&self) -> bool {
        match self {
            Self::PlaneView(_) => false,
            Self::Single(page) => page.edits.has_ai_materials(),
            Self::Spread { left, right } => {
                left.edits.has_ai_materials() || right.edits.has_ai_materials()
            }
        }
    }

    pub(crate) fn includes_ai_stage(&self) -> bool {
        match self {
            Self::PlaneView(_) => false,
            Self::Single(page) => page.edits.stage.includes_ai(),
            Self::Spread { left, right } => {
                left.edits.stage.includes_ai() || right.edits.stage.includes_ai()
            }
        }
    }

    pub fn render_size(&self) -> Result<[usize; 2], String> {
        self.render_size_with_crop(None)
    }

    pub fn render_size_with_crop(
        &self,
        crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
    ) -> Result<[usize; 2], String> {
        match self {
            Self::PlaneView(request) => Ok([request.size[0] as usize, request.size[1] as usize]),
            Self::Single(page) => page.render_size_with_crop(crop_override),
            Self::Spread { left, right } => {
                let [left_w, left_h] = left.render_size_with_crop(crop_override)?;
                let [right_w, right_h] = right.render_size_with_crop(crop_override)?;
                Ok([left_w + right_w, left_h.max(right_h)])
            }
        }
    }
}

pub struct ExportDialogState {
    pub source: ExportSource,
    pub source_label: String,
    pub original_format: SrcFormat,
    pub output_format: ExportFormat,
    pub scale: ExportScale,
    pub basename: String,
    pub output_dir_text: String,
    pub source_dir: PathBuf,
    pub include_metadata: bool,
    pub selection: [bool; 5],
    pub has_conceal_mask: bool,
    /// SNS 分割から開いたときの枠。空なら通常のエクスポート。
    pub sns_split_frames: Vec<crate::export_crop::CropRect>,
    pub sns_split_source_size: Option<[usize; 2]>,
    /// worker が元画像から選択段までを合成するための source と編集スナップショット。
    pub composite: ExportComposite,
    /// 元の永続化済み batch selection。state.selection の force-clear 後でも、
    /// settings 保存時にこの「ユーザーが本当に意図した値」を温存する
    /// (Codex review CONFIRMED)。
    pub original_selection: [bool; 5],
    /// 元の永続化済み include_metadata。format 切替で UI が一時的に false に倒した
    /// 場合に、原状を保つために保持する (Codex review CONFIRMED)。
    pub original_include_metadata: bool,
    /// ダイアログを開いた瞬間にフォーカスを 1 度だけ basename へ寄せるためのラッチ。
    /// 毎フレーム request_focus すると他フィールドへフォーカスが移れない
    /// (Codex review CONFIRMED)。
    pub initial_focus_done: bool,
    pub error: Option<String>,
}

impl ExportDialogState {
    pub fn reset_output_dir_to_source_dir(&mut self) {
        self.output_dir_text = self.source_dir.display().to_string();
    }

    pub fn render_size(&self) -> Result<[usize; 2], String> {
        let crop_override = self
            .sns_split_frames
            .first()
            .copied()
            .zip(self.sns_split_source_size);
        self.composite.render_size_with_crop(crop_override)
    }
}

/// 書き出すバリエーションを決める。
///
/// `_0` (現在の設定) は保存済みの隠蔽設定を使うので `conceal_preset` を持たない。
/// プリセット出力だけが現在の隠蔽設定を置き換えて同じ worker 合成を行う。
pub(crate) fn plan_export_entries(
    sns_split_frames: &[crate::export_crop::CropRect],
    sns_split_source_size: Option<[usize; 2]>,
    selection: &[bool; 5],
    has_conceal_mask: bool,
    preset_slots: &crate::conceal::ConcealPresetSlots,
) -> Result<Vec<ExportEntry>, String> {
    if !sns_split_frames.is_empty() {
        let source_size = sns_split_source_size
            .ok_or_else(|| "SNS 分割枠の基準サイズがありません".to_string())?;
        let total = sns_split_frames.len();
        let width = total.to_string().len();
        if total > usize::from(u8::MAX) {
            return Err("SNS 分割の枚数が多すぎます".to_string());
        }
        return Ok(sns_split_frames
            .iter()
            .copied()
            .enumerate()
            .map(|(index, crop)| ExportEntry {
                label: format!("{} / {total}", index + 1),
                suffix: format!("{:0width$}", index + 1),
                conceal_preset: None,
                crop_override: Some((crop, source_size)),
            })
            .collect());
    }

    let mut entries = Vec::new();
    if selection[0] {
        entries.push(ExportEntry {
            label: "現在の設定".to_string(),
            suffix: "0".to_string(),
            conceal_preset: None,
            crop_override: None,
        });
    }
    for (slot_idx, preset) in preset_slots.iter().enumerate() {
        if !selection[slot_idx + 1] || !has_conceal_mask {
            continue;
        }
        let Some(preset) = preset.clone() else {
            continue;
        };
        let label = if preset.name.trim().is_empty() {
            format!("プリセット{}", slot_idx + 1)
        } else {
            format!("プリセット{}: {}", slot_idx + 1, preset.name)
        };
        entries.push(ExportEntry {
            label,
            suffix: (slot_idx + 1).to_string(),
            conceal_preset: Some(preset),
            crop_override: None,
        });
    }
    Ok(entries)
}

#[derive(Clone, Debug)]
pub struct ExportSuccess {
    pub ai_results: Vec<crate::ai::upscale_selection::AiResultInfo>,
    pub label: String,
    pub path: PathBuf,
}

#[derive(Clone, Debug)]
pub struct ExportFailure {
    pub label: String,
    pub message: String,
}

#[derive(Clone, Debug)]
pub enum ExportEvent {
    Started {
        label: String,
    },
    /// Combine card completed; advances work without counting an output.
    Step {
        label: String,
    },
    Completed(ExportSuccess),
    Failed(ExportFailure),
    Skipped {
        label: String,
        path: PathBuf,
    },
    ThumbnailNotice {
        label: String,
        path: PathBuf,
        kinds: crate::save_with_metadata::ThumbnailNoticeKinds,
    },
    Cancelled,
    AllDone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportEnd {
    Done,
    Cancelled,
}

#[derive(Clone, Debug)]
pub struct ExportThumbnailNotice {
    pub label: String,
    pub path: PathBuf,
    pub kinds: crate::save_with_metadata::ThumbnailNoticeKinds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportOrigin {
    Single,
    Batch,
    Combine,
}

pub struct ExportPending {
    pub origin: ExportOrigin,
    pub cancel: Arc<AtomicBool>,
    pub rx: mpsc::Receiver<ExportEvent>,
    pub total: usize,
    pub done: usize,
    pub last_message: String,
    pub successes: Vec<ExportSuccess>,
    pub errors: Vec<ExportFailure>,
    pub skipped: Vec<ExportSuccess>,
    pub thumbnail_notices: Vec<ExportThumbnailNotice>,
    pub end: Option<ExportEnd>,
    pub cancel_requested: bool,
}

pub fn spawn_export_worker(request: ExportRequest) -> Result<ExportPending, String> {
    spawn_export_worker_with_activity(request, None, None)
}
pub(crate) fn spawn_export_worker_with_activity(
    request: ExportRequest,
    activity: Option<crate::idle_prepare::owner::IdleActivity>,
    hold: Option<crate::idle_prepare::owner::IdleHold>,
) -> Result<ExportPending, String> {
    let total = request.entries.len();
    if total == 0 {
        return Err("エクスポートする項目がありません".to_string());
    }
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    std::thread::Builder::new()
        .name("ctrl-e-export".into())
        .spawn(move || {
            let _activity = activity;
            if hold.as_ref().is_some_and(|hold| {
                !hold.wait_until_quiet(|| worker_cancel.load(Ordering::Acquire))
            }) {
                drop(hold);
                let _ = tx.send(ExportEvent::Cancelled);
                return;
            }
            let _hold = hold;
            run_export(request, worker_cancel, tx)
        })
        .map_err(|e| format!("エクスポート worker を開始できません: {e}"))?;
    Ok(ExportPending {
        origin: ExportOrigin::Single,
        cancel,
        rx,
        total,
        done: 0,
        last_message: "準備中".to_string(),
        successes: Vec::new(),
        errors: Vec::new(),
        skipped: Vec::new(),
        thumbnail_notices: Vec::new(),
        end: None,
        cancel_requested: false,
    })
}

pub fn resolve_session_basename(
    output_dir: &Path,
    requested_basename: &str,
    extension: &str,
    suffixes: &[&str],
) -> Result<String, String> {
    let base = crate::capture::basename_from_text(requested_basename);
    if suffixes.is_empty() {
        return Err("エクスポートする項目がありません".to_string());
    }
    if session_targets_available(output_dir, &base, extension, suffixes) {
        return Ok(base);
    }
    for seq in 1..=9999 {
        let candidate = format!("{base}_{seq:04}");
        if session_targets_available(output_dir, &candidate, extension, suffixes) {
            return Ok(candidate);
        }
    }
    Err(format!(
        "同名ファイルが多すぎます: {}",
        output_dir.display()
    ))
}

pub fn target_path(output_dir: &Path, basename: &str, suffix: &str, extension: &str) -> PathBuf {
    output_dir.join(format!("{basename}_{suffix}.{extension}"))
}

fn session_targets_available(
    output_dir: &Path,
    basename: &str,
    extension: &str,
    suffixes: &[&str],
) -> bool {
    suffixes
        .iter()
        .all(|suffix| !target_path(output_dir, basename, *suffix, extension).exists())
}

fn run_export(mut request: ExportRequest, cancel: Arc<AtomicBool>, tx: mpsc::Sender<ExportEvent>) {
    let _ai_hold = request
        .ai_runtime_init
        .trt_worker_lifecycle()
        .ai_use_tracker()
        .hold();
    // ローカル AI 利用中であることを worker 終端まで remote の acquire barrier へ見せる。
    let plane_view = matches!(&request.composite, ExportComposite::PlaneView(_));
    if let ExportComposite::PlaneView(frame) = &mut request.composite {
        *frame = frame.with_choice(crate::plane_view_wgpu::PlaneOutputChoice::Export(
            request.scale,
        ));
    }
    let _local_ai_activity = request.local_ai_activity;
    let output_src_format = request.output_format.to_src_format();
    // 元 WebP がアニメーション WebP かを検査するため、original が WebP のときは
    // 出力形式に関係なく source bytes を読み込む。出力 PNG/JPEG にしても黙って
    // 単一フレームを書き出してしまうのを防ぐ (Codex review CONFIRMED)。
    let needs_source_for_webp_check = request.original_format == SrcFormat::Webp;
    let needs_source_bytes = request.include_metadata || needs_source_for_webp_check;
    let source_bytes = match &request.source {
        ExportSource::ZipEntry {
            zip_path,
            entry_name,
        } if needs_source_bytes => {
            match crate::zip_loader::read_entry_bytes(zip_path, entry_name) {
                Ok(bytes) => Some(bytes),
                Err(err) => {
                    let msg = format!("ZIP エントリを読めません: {err}");
                    for entry in &request.entries {
                        let _ = tx.send(ExportEvent::Failed(ExportFailure {
                            label: entry.label.clone(),
                            message: msg.clone(),
                        }));
                    }
                    let _ = tx.send(ExportEvent::AllDone);
                    return;
                }
            }
        }
        ExportSource::File { path } if needs_source_for_webp_check => {
            // File source は通常 source_path 経由で渡すが、アニメーション WebP の
            // 検出だけは bytes が要るのでここで読む。
            // read 失敗時に silent skip すると、出力 PNG/JPEG では `save_with_metadata`
            // 側の animation check も走らずアニメ WebP が単一フレームで書き出されて
            // しまう (Codex review P3)。ZIP 側と同じく全エントリ失敗にする。
            match std::fs::read(path) {
                Ok(bytes) => Some(bytes),
                Err(err) => {
                    let msg = format!("アニメーション判定のため WebP を読めません: {err}");
                    for entry in &request.entries {
                        let _ = tx.send(ExportEvent::Failed(ExportFailure {
                            label: entry.label.clone(),
                            message: msg.clone(),
                        }));
                    }
                    let _ = tx.send(ExportEvent::AllDone);
                    return;
                }
            }
        }
        _ => None,
    };
    // 元 WebP がアニメーションなら、出力形式に関係なく全エントリを失敗にする。
    // ここに到達した時点で WebP 入力なら source_bytes は必ず Some であることが
    // 保証されている (read 失敗は上の File/ZIP 経路で全失敗 + return 済み)。
    if request.original_format == SrcFormat::Webp
        && let Some(bytes) = source_bytes.as_deref()
        && crate::save_with_metadata::webp_is_animated(bytes)
    {
        let msg = "アニメーション WebP は対象外です".to_string();
        for entry in &request.entries {
            let _ = tx.send(ExportEvent::Failed(ExportFailure {
                label: entry.label.clone(),
                message: msg.clone(),
            }));
        }
        let _ = tx.send(ExportEvent::AllDone);
        return;
    }
    let mut ai_colorize_leases = crate::books::AiColorizeExportLeases::default();
    if let Err(message) = request.composite.retain_ai_colorize_exports_for_entries(
        &mut ai_colorize_leases,
        &cancel,
        &request.entries,
    ) {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(ExportEvent::Cancelled);
        } else {
            for entry in &request.entries {
                let _ = tx.send(ExportEvent::Failed(ExportFailure {
                    label: entry.label.clone(),
                    message: message.clone(),
                }));
            }
            let _ = tx.send(ExportEvent::AllDone);
        }
        return;
    }
    let source_path = match &request.source {
        ExportSource::File { path } if needs_source_bytes && source_bytes.is_none() => {
            Some(path.as_path())
        }
        _ => None,
    };
    let include_metadata = request.include_metadata
        && request.original_format.supports_metadata_writeback()
        && request.original_format == output_src_format
        && (source_path.is_some() || source_bytes.is_some());
    let mut options = SaveOptions {
        jpeg_quality: 95,
        include_metadata,
        // source compositor の decode は通常ファイルも ZIP 内画像も EXIF Orientation を
        // canonical 向きへ適用する。メタデータ転記時は Orientation を 1 に正規化して
        // 外部ビューアでの二重回転を避ける。
        caller_applied_orientation: true,
        ..Default::default()
    };
    let page_has_hidden_edits = |page: &ExportPageComposite| {
        let edits = &page.edits;
        edits.erase.is_some()
            || edits.conceal.is_some()
            || edits.export_crop.is_some()
            || edits.comic.is_some()
            || edits.local_adjust.is_some()
    };
    let composite_has_hidden_edits = match &request.composite {
        ExportComposite::PlaneView(_) => false,
        ExportComposite::Single(page) => page_has_hidden_edits(page),
        ExportComposite::Spread { left, right } => {
            page_has_hidden_edits(left) || page_has_hidden_edits(right)
        }
    };
    let extension = request.output_format.extension();
    let decoded = match decode_export_composite(&request.composite, &cancel, request.raw.as_ref()) {
        Ok(decoded) => decoded,
        Err(ExportRenderError::Cancelled) => {
            let _ = tx.send(ExportEvent::Cancelled);
            return;
        }
        Err(ExportRenderError::Failed(message)) => {
            for entry in &request.entries {
                let _ = tx.send(ExportEvent::Failed(ExportFailure {
                    label: entry.label.clone(),
                    message: message.clone(),
                }));
            }
            let _ = tx.send(ExportEvent::AllDone);
            return;
        }
    };

    let entry_count = request.entries.len();
    let mut decoded = Some(decoded);
    for (entry_index, entry) in request.entries.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(ExportEvent::Cancelled);
            return;
        }
        let _ = tx.send(ExportEvent::Started {
            label: entry.label.clone(),
        });
        let path = target_path(
            &request.output_dir,
            &request.basename,
            &entry.suffix,
            extension,
        );
        // 複数バリエーションでは前の entry のために decode 結果を残す必要があるが、
        // 最後（通常は `_0` だけの最初の 1 件）は所有権をそのまま compositor へ渡せる。
        // 90 MP 級で約 350 MB になる ColorImage の無条件 clone を通常経路から外す。
        let render_result = if entry_index + 1 == entry_count {
            render_export_composite_owned(
                decoded
                    .take()
                    .expect("decoded composite must remain until the final export entry"),
                entry.conceal_preset.as_ref(),
                entry.crop_override,
                &cancel,
            )
        } else {
            render_export_composite(
                decoded
                    .as_ref()
                    .expect("decoded composite must remain before the final export entry"),
                entry.conceal_preset.as_ref(),
                entry.crop_override,
                &cancel,
            )
        };
        let pixels = match render_result {
            Ok(pixels) => pixels,
            // プリセット再合成は AI 推論を含み分単位になりうるので、合成の途中で
            // cancel が立ったら失敗ではなくキャンセルとして畳む。
            Err(ExportRenderError::Cancelled) => {
                let _ = tx.send(ExportEvent::Cancelled);
                return;
            }
            Err(ExportRenderError::Failed(message)) => {
                let _ = tx.send(ExportEvent::Failed(ExportFailure {
                    label: entry.label,
                    message,
                }));
                continue;
            }
        };
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(ExportEvent::Cancelled);
            return;
        }
        let ai_results = pixels.ai_results;
        let pixels = pixels.image;
        let pixels = match if plane_view {
            Ok(Cow::Owned(pixels))
        } else {
            scale_export_pixels(Cow::Owned(pixels), request.scale)
        } {
            Ok(pixels) => pixels,
            Err(message) => {
                let _ = tx.send(ExportEvent::Failed(ExportFailure {
                    label: entry.label,
                    message,
                }));
                continue;
            }
        };
        // 合成は CPU 重 (Mosaic/Blur で 4K だと数秒) なので、合成後 / encode 前にも
        // cancel を再チェックする。これでキャンセルが「encode 中の 1 ファイルだけは
        // 書き出されるが残りは抑止」ではなく、合成完了時点で確実に止まる
        // (Codex review CONFIRMED)。
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(ExportEvent::Cancelled);
            return;
        }
        options.thumbnail_notice_for_hidden_edits =
            composite_has_hidden_edits || entry.crop_override.is_some();
        match save_image_with_metadata(
            pixels.as_ref(),
            source_path,
            source_bytes.as_deref(),
            &path,
            output_src_format.clone(),
            &options,
        ) {
            Ok(kinds) => {
                let _ = tx.send(ExportEvent::Completed(ExportSuccess {
                    ai_results,
                    label: entry.label.clone(),
                    path: path.clone(),
                }));
                if !kinds.is_empty() {
                    let _ = tx.send(ExportEvent::ThumbnailNotice {
                        label: entry.label,
                        path: path.clone(),
                        kinds,
                    });
                    crate::logger::log(&format!(
                        "export thumbnail metadata: {}: {kinds:?}",
                        path.display(),
                    ));
                }
            }
            Err(SaveError::IoError(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                let _ = tx.send(ExportEvent::Failed(ExportFailure {
                    label: entry.label,
                    message: format!("同名ファイルが既にあります: {}", path.display()),
                }));
            }
            Err(err) => {
                let _ = tx.send(ExportEvent::Failed(ExportFailure {
                    label: entry.label,
                    message: err.to_string(),
                }));
            }
        }
    }
    let _ = tx.send(ExportEvent::AllDone);
}

/// 1 エントリぶんの描画で起きうる終わり方。cancel を失敗として報告しないために分ける。
#[derive(Debug)]
pub(crate) enum ExportRenderError {
    Cancelled,
    Failed(String),
}

impl From<String> for ExportRenderError {
    fn from(message: String) -> Self {
        Self::Failed(message)
    }
}

impl std::fmt::Display for ExportRenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled => f.write_str("書き出しをキャンセルしました"),
            Self::Failed(message) => f.write_str(message),
        }
    }
}

pub(crate) struct DecodedExportPage<'a> {
    edits: &'a crate::books::BakedEditSnapshot,
    image: egui::ColorImage,
}

/// decode 結果と、その結果を作ったページ要求を同じ variant に束ねる。
/// これにより Single / Spread の組み合わせ不一致を型で表現不能にする。
pub(crate) enum DecodedExportComposite<'a> {
    PlaneView(crate::plane_view_wgpu::PlaneFrameRequest),
    Single(DecodedExportPage<'a>),
    Spread {
        left: DecodedExportPage<'a>,
        right: DecodedExportPage<'a>,
    },
}

fn decode_export_page<'a>(
    page: &'a ExportPageComposite,
    cancel: &Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<DecodedExportPage<'a>, ExportRenderError> {
    decode_output_page(
        &page.source,
        &page.edits,
        page.pdf_render_long_edge,
        cancel,
        raw,
    )
}

/// Shared source decode for Ctrl+E and edited clipboard output. No display cache or resize.
pub(crate) fn decode_output_page<'a>(
    source: &crate::books::CompositeSource,
    edits: &'a crate::books::BakedEditSnapshot,
    pdf_render_long_edge: u32,
    cancel: &Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<DecodedExportPage<'a>, ExportRenderError> {
    let image = crate::books::decode_composite_source_for_materialization(
        source,
        pdf_render_long_edge,
        Arc::clone(cancel),
        raw,
    )
    .map_err(|message| {
        if cancel.load(Ordering::Relaxed) {
            ExportRenderError::Cancelled
        } else {
            ExportRenderError::Failed(message)
        }
    })?;
    Ok(DecodedExportPage { edits, image })
}

pub(crate) fn decode_export_composite<'a>(
    composite: &'a ExportComposite,
    cancel: &Arc<AtomicBool>,
    raw: Option<&crate::raw::RawDecodeContext>,
) -> Result<DecodedExportComposite<'a>, ExportRenderError> {
    match composite {
        ExportComposite::PlaneView(request) => {
            Ok(DecodedExportComposite::PlaneView(request.clone()))
        }
        ExportComposite::Single(page) => Ok(DecodedExportComposite::Single(decode_export_page(
            page, cancel, raw,
        )?)),
        ExportComposite::Spread { left, right } => Ok(DecodedExportComposite::Spread {
            left: decode_export_page(left, cancel, raw)?,
            right: decode_export_page(right, cancel, raw)?,
        }),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RenderedExportImage {
    pub(crate) image: egui::ColorImage,
    pub(crate) ai_results: Vec<crate::ai::upscale_selection::AiResultInfo>,
}
impl std::ops::Deref for RenderedExportImage {
    type Target = egui::ColorImage;
    fn deref(&self) -> &Self::Target {
        &self.image
    }
}
impl RenderedExportImage {
    fn plain(image: egui::ColorImage) -> Self {
        Self {
            image,
            ai_results: Vec::new(),
        }
    }
    fn spread(left: Self, right: Self) -> Result<Self, String> {
        let image = crate::capture::combine_spread_color_images(&left, &right)?;
        let mut ai_results = left.ai_results;
        ai_results.extend(right.ai_results);
        Ok(Self { image, ai_results })
    }
}
impl PartialEq<egui::ColorImage> for RenderedExportImage {
    fn eq(&self, other: &egui::ColorImage) -> bool {
        self.image == *other
    }
}
impl PartialEq<RenderedExportImage> for egui::ColorImage {
    fn eq(&self, other: &RenderedExportImage) -> bool {
        *self == other.image
    }
}

fn render_export_composite(
    decoded: &DecodedExportComposite<'_>,
    preset: Option<&ConcealPreset>,
    crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
    cancel: &Arc<AtomicBool>,
) -> Result<RenderedExportImage, ExportRenderError> {
    match decoded {
        DecodedExportComposite::PlaneView(request) => request
            .color_image()
            .map(RenderedExportImage::plain)
            .map_err(ExportRenderError::Failed),
        DecodedExportComposite::Single(decoded) => render_export_page(
            decoded.edits,
            decoded.image.clone(),
            preset,
            crop_override,
            cancel,
        ),
        DecodedExportComposite::Spread { left, right } => {
            let left = render_export_page(
                left.edits,
                left.image.clone(),
                preset,
                crop_override,
                cancel,
            )?;
            let right = render_export_page(
                right.edits,
                right.image.clone(),
                preset,
                crop_override,
                cancel,
            )?;
            Ok(RenderedExportImage::spread(left, right)?)
        }
    }
}

pub(crate) fn render_export_composite_owned(
    decoded: DecodedExportComposite<'_>,
    preset: Option<&ConcealPreset>,
    crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
    cancel: &Arc<AtomicBool>,
) -> Result<RenderedExportImage, ExportRenderError> {
    match decoded {
        DecodedExportComposite::PlaneView(request) => request
            .color_image()
            .map(RenderedExportImage::plain)
            .map_err(ExportRenderError::Failed),
        DecodedExportComposite::Single(decoded) => {
            render_export_page(decoded.edits, decoded.image, preset, crop_override, cancel)
        }
        DecodedExportComposite::Spread { left, right } => {
            let left = render_export_page(left.edits, left.image, preset, crop_override, cancel)?;
            let right =
                render_export_page(right.edits, right.image, preset, crop_override, cancel)?;
            Ok(RenderedExportImage::spread(left, right)?)
        }
    }
}

fn render_export_page(
    edits: &crate::books::BakedEditSnapshot,
    decoded: egui::ColorImage,
    preset: Option<&ConcealPreset>,
    crop_override: Option<(crate::export_crop::CropRect, [usize; 2])>,
    cancel: &Arc<AtomicBool>,
) -> Result<RenderedExportImage, ExportRenderError> {
    crate::books::compose_export_entry(decoded, edits, preset, crop_override, Arc::clone(cancel))
        .map(|result| RenderedExportImage {
            image: result.image,
            ai_results: vec![result.info],
        })
        .map_err(|message| {
            if cancel.load(Ordering::Relaxed) {
                ExportRenderError::Cancelled
            } else {
                ExportRenderError::Failed(message)
            }
        })
}

/// 書き出し直前の縮小段。Ctrl+E の単ページ / 見開きと、一括エクスポート・製本が通る
/// `books::write_composited_page` が同じ 1 段を共有する。
pub(crate) fn scale_export_pixels<'a>(
    pixels: Cow<'a, egui::ColorImage>,
    scale: ExportScale,
) -> Result<Cow<'a, egui::ColorImage>, String> {
    if scale == ExportScale::Full {
        return Ok(pixels);
    }
    let [w, h] = pixels.resolution();
    let [new_w, new_h] = scale.scaled_size([w, h]);
    if [new_w, new_h] == [w, h] {
        return Ok(pixels);
    }
    resize_export_pixels(
        pixels,
        [new_w, new_h],
        crate::fast_resize::Quality::Lanczos3,
    )
}

/// Shared resize implementation; legacy callers retain their Lanczos3 behavior.
pub(crate) fn resize_export_pixels<'a>(
    pixels: Cow<'a, egui::ColorImage>,
    target: [usize; 2],
    quality: crate::fast_resize::Quality,
) -> Result<Cow<'a, egui::ColorImage>, String> {
    let [w, h] = pixels.resolution();
    let [new_w, new_h] = target;
    if target == pixels.resolution() {
        return Ok(pixels);
    }
    let src_w = u32::try_from(w).map_err(|_| "エクスポート画像の幅が大きすぎます".to_string())?;
    let src_h = u32::try_from(h).map_err(|_| "エクスポート画像の高さが大きすぎます".to_string())?;
    let dst_w =
        u32::try_from(new_w).map_err(|_| "エクスポート画像の幅が大きすぎます".to_string())?;
    let dst_h =
        u32::try_from(new_h).map_err(|_| "エクスポート画像の高さが大きすぎます".to_string())?;
    let rgba = crate::capture::color_image_to_rgba(pixels.as_ref());
    let src = image::RgbaImage::from_raw(src_w, src_h, rgba)
        .ok_or_else(|| "エクスポート画像の RGBA バッファが不正です".to_string())?;
    let resized = crate::fast_resize::resize_rgba8_exact(&src, dst_w, dst_h, quality);
    Ok(Cow::Owned(egui::ColorImage::from_rgba_unmultiplied(
        [new_w, new_h],
        resized.as_raw(),
    )))
}
