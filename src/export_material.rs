//! Worker-only preparation shared by materialized-image consumers.
//! The caller retains the accepted edit snapshot and the materializer across reloads.
use crate::export_batch::BatchExportItem;
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

pub(crate) type PdfAnalyzer = Box<
    dyn FnMut(
            &Path,
            u32,
            Option<&str>,
            Arc<AtomicBool>,
        ) -> Result<crate::pdf_loader::PdfPageContentType, String>
        + Send,
>;

#[derive(Debug)]
pub(crate) struct PreparedMaterial {
    pub pixels: crate::books::BookCompositeResult,
    pub decode_ms: f64,
    pub compose_ms: f64,
}

/// One operation's model leases span preview, reloads, and final materialization.
pub(crate) struct ExportMaterializer {
    raw: Option<crate::raw::RawDecodeContext>,
    ai_colorize_leases: crate::books::AiColorizeExportLeases,
}
impl ExportMaterializer {
    pub(crate) fn new(raw: Option<crate::raw::RawDecodeContext>) -> Self {
        Self {
            raw,
            ai_colorize_leases: Default::default(),
        }
    }
    pub(crate) fn load(
        &mut self,
        item: &BatchExportItem,
        cancel: &Arc<AtomicBool>,
    ) -> Result<PreparedMaterial, String> {
        self.load_checked(item, cancel, false)
    }
    pub(crate) fn load_still(
        &mut self,
        item: &BatchExportItem,
        cancel: &Arc<AtomicBool>,
    ) -> Result<PreparedMaterial, String> {
        self.load_checked(item, cancel, true)
    }
    fn load_checked(
        &mut self,
        item: &BatchExportItem,
        cancel: &Arc<AtomicBool>,
        still: bool,
    ) -> Result<PreparedMaterial, String> {
        check_cancel(cancel)?;
        if let Some(check) = &item.composition_check {
            if !check.permits()? {
                return Err(crate::book_composition::COMPOSITION_OUTPUT_HIDDEN_NOTICE.into());
            }
        }
        let start = Instant::now();
        let decode = if still {
            crate::books::decode_composite_source_for_materialization_still
        } else {
            crate::books::decode_composite_source_for_materialization
        };
        let pixels = decode(&item.source, 4096, cancel.clone(), self.raw.as_ref())
            .map_err(|message| source_load_error(&item.source, message))?;
        let decode_ms = start.elapsed().as_secs_f64() * 1000.0;
        let start = Instant::now();
        let pixels = self.compose_decoded(pixels, item, cancel)?;
        check_cancel(cancel)?;
        let compose_ms = start.elapsed().as_secs_f64() * 1000.0;
        Ok(PreparedMaterial {
            pixels,
            decode_ms,
            compose_ms,
        })
    }

    /// Batch output keeps its metadata-aware decoder, but shares this operation's
    /// lease owner with normal materialization. Called only on the worker.
    pub(crate) fn compose_decoded(
        &mut self,
        pixels: eframe::egui::ColorImage,
        item: &BatchExportItem,
        cancel: &Arc<AtomicBool>,
    ) -> Result<crate::books::BookCompositeResult, String> {
        check_cancel(cancel)?;
        let resolved = item
            .edits
            .ai_colorize
            .as_ref()
            .map(|snapshot| self.ai_colorize_leases.retain_snapshot(snapshot, cancel))
            .transpose()?;
        crate::books::compose_book_page_for_materialization_with_colorize(
            pixels,
            &item.edits,
            resolved.as_ref(),
            cancel.clone(),
        )
    }
}

pub(crate) fn pdf_analyzer() -> PdfAnalyzer {
    Box::new(|path, page, password, cancel| {
        crate::pdf_loader::analyze_page_content_type(path, page, password, Some(cancel))
            .map(|analysis| analysis.content_type)
            .map_err(|error| format!("PDF ページを解析できません: {error}"))
    })
}

/// Complete annotation coordinates before loading, and mutate the snapshot only
/// before acceptance. Reloads use `ExportMaterializer::load` on that same snapshot.
pub(crate) fn prepare_export_material<T>(
    item: &mut BatchExportItem,
    cancel: &Arc<AtomicBool>,
    analyze_pdf: &mut PdfAnalyzer,
    load: &mut (impl FnMut(&BatchExportItem, &Arc<AtomicBool>) -> Result<T, String> + ?Sized),
) -> Result<T, String> {
    prepare_pdf_annotation_space(item, cancel, analyze_pdf)?;
    load(item, cancel)
}

pub(crate) fn prepare_pdf_annotation_space(
    item: &mut BatchExportItem,
    cancel: &Arc<AtomicBool>,
    analyze_pdf: &mut PdfAnalyzer,
) -> Result<(), String> {
    if item.edits.comic.is_none() || item.edits.comic_source_dims.is_some() {
        return Ok(());
    }
    let crate::books::CompositeSource::PdfPage {
        pdf_path,
        page_num,
        password,
    } = &item.source
    else {
        return Ok(());
    };
    check_cancel(cancel)?;
    let content_type = (analyze_pdf)(pdf_path, *page_num, password.as_deref(), cancel.clone())
        .map_err(|message| source_load_error(&item.source, message))?;
    check_cancel(cancel)?;
    item.edits.comic_source_dims = crate::pdf_loader::canonical_pdf_raster_dims(content_type)
        .map(|[width, height]| [width as usize, height as usize]);
    if item.edits.comic_source_dims.is_none() {
        return Err("注釈の位置を再現できません。一覧から結合し直してください".into());
    }
    Ok(())
}

fn source_load_error(source: &crate::books::CompositeSource, message: String) -> String {
    if matches!(
        source,
        crate::books::CompositeSource::PdfPage { password: None, .. }
    ) && (message.to_ascii_lowercase().contains("password") || message.contains("パスワード"))
    {
        "パスワードが必要です (一度 PDF を開いて入力してください)".to_string()
    } else {
        message
    }
}

fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("キャンセルしました".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod ai_colorize_v6_tests {
    use super::*;
    use crate::ai::sana_colorize::{
        AiColorizeResult,
        input::{AiColorizeInputKind, SanaInput},
        service::{SanaColorizeService, TicketState, test_ticket_for_kind_for_test},
    };
    use crate::colorize::{ColorizeMethod, ColorizeMode};
    use eframe::egui::{Color32, ColorImage};

    pub(crate) fn services() -> (Arc<SanaColorizeService>, Arc<SanaColorizeService>) {
        (
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::Sana).0,
            test_ticket_for_kind_for_test(TicketState::Waiting, AiColorizeInputKind::LightV6).0,
        )
    }

    pub(crate) fn source() -> ColorImage {
        ColorImage::filled([32, 32], Color32::from_gray(128))
    }

    pub(crate) fn item(
        path: &Path,
        method: ColorizeMethod,
        service: &Arc<SanaColorizeService>,
    ) -> (BatchExportItem, ColorImage) {
        let mut params = crate::adjustment::AdjustParams::default();
        params.colorize.method = method;
        params.colorize.mode = ColorizeMode::AllImages;
        params.colorize.ai_mix = 75;
        let edits = crate::books::BakedEditSnapshot {
            params,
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
            ai_colorize: Some(crate::books::BookAiColorizeSnapshot::preparing(Some(
                Arc::clone(service),
            ))),
        };
        let prediction = Arc::new(AiColorizeResult {
            w: 2,
            h: 2,
            rgb: vec![180, 70, 90, 90, 160, 110, 120, 80, 170, 180, 150, 90],
        });
        let input = SanaInput::from_edit_result_with_kind(&source(), method.ai_model().unwrap());
        service.seed_memory_for_test(
            service.key_for(&input, edits.params.colorize.ai_tags),
            Arc::clone(&prediction),
        );
        let expected = crate::ai::sana_colorize::compose::compose_ai(
            method.ai_compose().unwrap(),
            &source(),
            &prediction,
            edits.params.colorize.ai_mix,
        );
        (
            BatchExportItem::new(
                path.file_name().unwrap().to_string_lossy().into_owned(),
                String::new(),
                path,
                crate::books::CompositeSource::File {
                    path: path.to_owned(),
                },
                edits,
            ),
            expected,
        )
    }

    pub(crate) fn write_source(path: &Path) {
        image::RgbaImage::from_pixel(32, 32, image::Rgba([128, 128, 128, 255]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn ai_colorize_v6_materializer_reloads_retain_one_per_model_and_match_pixels() {
        let (sana, v6) = services();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("source.png");
        write_source(&path);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut materializer = ExportMaterializer::new(None);
        for method in [
            ColorizeMethod::Ai,
            ColorizeMethod::LightV6Chroma,
            ColorizeMethod::LightV6Rgb,
        ] {
            let service = if method == ColorizeMethod::Ai {
                &sana
            } else {
                &v6
            };
            let (item, expected) = item(&path, method, service);
            for _ in 0..2 {
                let actual = materializer.load(&item, &cancel).unwrap();
                assert_eq!(actual.pixels.image, expected);
                assert!(!actual.pixels.info.ai_colorize_skipped);
                assert_eq!(service.export_lease_count_for_test(), 1);
            }
            if method == ColorizeMethod::Ai {
                assert_eq!(v6.export_lease_count_for_test(), 0);
            }
        }
        assert_eq!(sana.export_lease_count_for_test(), 1);
        assert_eq!(v6.export_lease_count_for_test(), 1);
        drop(materializer);
        assert_eq!(sana.export_lease_count_for_test(), 0);
        assert_eq!(v6.export_lease_count_for_test(), 0);
    }

    #[test]
    fn ai_colorize_v6_materializer_cancel_and_decode_error_release_operation() {
        let (sana, v6) = services();
        for cancelled in [false, true] {
            let (item, _) = item(Path::new("missing.png"), ColorizeMethod::LightV6Rgb, &v6);
            let cancel = Arc::new(AtomicBool::new(false));
            let mut materializer = ExportMaterializer::new(None);
            materializer
                .compose_decoded(source(), &item, &cancel)
                .unwrap();
            assert_eq!(v6.export_lease_count_for_test(), 1);
            cancel.store(cancelled, Ordering::Release);
            assert!(materializer.load(&item, &cancel).is_err());
            assert_eq!(v6.export_lease_count_for_test(), 1);
            assert_eq!(sana.export_lease_count_for_test(), 0);
            drop(materializer);
            assert_eq!(v6.export_lease_count_for_test(), 0);
        }
    }
}
