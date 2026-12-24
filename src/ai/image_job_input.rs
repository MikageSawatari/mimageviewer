//! Worker-only canonical pixels shared by caption and tagging jobs.
//! Keep alpha until each model's own preprocessing decides how to composite it.
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::app::book_cover::ResolvedBookCover;
use crate::canonical_image_loader::{
    AnimationPolicy, CanonicalDecodeOptions, CanonicalImageDecode, CanonicalImageSource,
    RawDecodeRuntime, RawStage, decode_canonical_image,
};
use crate::rotation_db::Rotation;

pub(crate) fn decode_options<'a>(
    raw: &'a crate::raw::RawDecodeContext,
    cancel: &'a Arc<AtomicBool>,
) -> CanonicalDecodeOptions<'a> {
    CanonicalDecodeOptions::fullscreen_cancellable(
        AnimationPolicy::FirstFrameOnly,
        cancel,
        RawStage::Full,
    )
    .with_avif_workload(crate::avif_decoder::Workload::Background)
    .with_raw_runtime(RawDecodeRuntime {
        executor: &raw.executor,
        brightness: raw.brightness,
        priority: crate::raw::RawPriority::Background,
        on_submitted: None,
    })
}

pub(crate) fn decode_image(
    path: &Path,
    angle: Rotation,
    raw: &crate::raw::RawDecodeContext,
    cancel: &Arc<AtomicBool>,
) -> Result<image::DynamicImage, String> {
    decode_source(
        CanonicalImageSource::File {
            path,
            verified_bytes: None,
        },
        angle,
        raw,
        cancel,
    )
}

fn decode_source(
    source: CanonicalImageSource<'_>,
    angle: Rotation,
    raw: &crate::raw::RawDecodeContext,
    cancel: &Arc<AtomicBool>,
) -> Result<image::DynamicImage, String> {
    match decode_canonical_image(source, decode_options(raw, cancel)) {
        Ok(CanonicalImageDecode::Static(decoded)) => {
            Ok(crate::capture::rotate_dynamic_image(decoded.image, angle))
        }
        Ok(_) => Err("first-frame decode did not return a static image".into()),
        Err(error) => Err(format!("{error:?}")),
    }
}

pub(crate) fn decode_cover(
    cover: &ResolvedBookCover,
    angle: Rotation,
    raw: &crate::raw::RawDecodeContext,
    cancel: &Arc<AtomicBool>,
) -> Result<image::DynamicImage, String> {
    use crate::thumb_loader::ReadLocation;
    match &cover.location {
        ReadLocation::File(path) => decode_image(path, angle, raw, cancel),
        ReadLocation::ArchiveEntry { archive, entry } => {
            let source = match cover.preloaded_bytes.as_deref() {
                Some(bytes) => CanonicalImageSource::File {
                    path: Path::new(entry),
                    verified_bytes: Some(bytes),
                },
                None => CanonicalImageSource::ArchiveEntry {
                    archive_path: archive,
                    entry_name: entry,
                },
            };
            decode_source(source, angle, raw, cancel)
        }
        ReadLocation::PdfPage { .. } => render_book_pdf(cover, cancel)
            .map(|image| crate::capture::rotate_dynamic_image(image, angle))
            .map_err(|error| error.to_string()),
        ReadLocation::Video(_) | ReadLocation::ChildCached | ReadLocation::Unreadable { .. } => {
            Err("unreadable book cover".into())
        }
    }
}

pub(crate) fn render_book_pdf(
    cover: &ResolvedBookCover,
    cancel: &Arc<AtomicBool>,
) -> std::io::Result<image::DynamicImage> {
    use crate::pdf_loader::{CancelWaitPolicy, JobPriority, PdfRenderValidity};
    let crate::thumb_loader::ReadLocation::PdfPage { pdf, page } = &cover.location else {
        unreachable!()
    };
    let rendered = match cover.epub_read.as_ref() {
        Some(read) => crate::pdf_loader::render_page_with_read_target(
            pdf,
            read,
            *page,
            1024,
            cover.pdf_password.as_deref(),
            Some(cancel.clone()),
            JobPriority::Normal,
            PdfRenderValidity::Unscoped,
            CancelWaitPolicy::AbortOnCancel,
        ),
        None => crate::pdf_loader::render_page(
            pdf,
            *page,
            1024,
            cover.pdf_password.as_deref(),
            Some(cancel.clone()),
            JobPriority::Normal,
            PdfRenderValidity::Unscoped,
            CancelWaitPolicy::AbortOnCancel,
        ),
    };
    rendered.map(|result| result.image)
}
