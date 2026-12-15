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

/// One colorization export guard spans preview and final materialization.
pub(crate) struct ExportMaterializer {
    raw: Option<crate::raw::RawDecodeContext>,
    ai_colorize_lease: Option<crate::ai::sana_colorize::service::ExportLease>,
}
impl ExportMaterializer {
    pub(crate) fn new(raw: Option<crate::raw::RawDecodeContext>) -> Self {
        Self {
            raw,
            ai_colorize_lease: None,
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
        if self.ai_colorize_lease.is_none() {
            self.ai_colorize_lease = item
                .edits
                .ai_colorize
                .as_ref()
                .and_then(|snapshot| snapshot.export_lease());
        }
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
        let pixels = crate::books::compose_book_page_for_materialization(
            pixels,
            &item.edits,
            cancel.clone(),
        )?;
        check_cancel(cancel)?;
        let compose_ms = start.elapsed().as_secs_f64() * 1000.0;
        Ok(PreparedMaterial {
            pixels,
            decode_ms,
            compose_ms,
        })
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
