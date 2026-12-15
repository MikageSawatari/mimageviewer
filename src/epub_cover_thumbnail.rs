//! Worker-only cover generation for unconverted EPUB book tiles.
use crate::{
    catalog::{
        AudioArtCached, AudioArtCatalogScope, AudioArtSourceStamp, CacheEntry, CatalogAdmission,
        EmbeddedArtKind,
    },
    thumb_loader::{CacheDecision, LoadSourcePolicy, ThumbLoadOrigin},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

pub(crate) struct EpubCoverThumbnailOptions {
    pub thumb_px: u32,
    pub thumb_quality: f32,
    pub cache_dir: PathBuf,
    pub cache_decision: CacheDecision,
    pub io_sem: Arc<crate::io_semaphore::GlobalIoSemaphore>,
}
pub(crate) struct EpubCoverThumbnailPixels {
    pub image: egui::ColorImage,
    pub source_dims: (u32, u32),
    pub origin: ThumbLoadOrigin,
}
#[derive(Debug)]
pub(crate) enum EpubCoverThumbnailError {
    Failed(String),
    Canceled,
}
use EpubCoverThumbnailError::{Canceled, Failed};

fn stamp(path: &Path) -> Result<AudioArtSourceStamp, EpubCoverThumbnailError> {
    let metadata = std::fs::metadata(path).map_err(|e| Failed(e.to_string()))?;
    if !metadata.is_file() {
        return Err(Failed("EPUB source is not a file".into()));
    }
    let state = crate::epub_cache::source_state(&metadata);
    Ok(AudioArtSourceStamp {
        // This namespace uses FILETIME ticks, never whole seconds.
        mtime_secs: i64::try_from(state.mtime_ticks).map_err(|e| Failed(e.to_string()))?,
        file_size: i64::try_from(state.size).map_err(|e| Failed(e.to_string()))?,
    })
}
fn cache_event(path: &Path, result: &str) {
    crate::perf::event(
        "epub_cover",
        "cache",
        Some(&path.to_string_lossy()),
        0,
        &[("result", serde_json::json!(result))],
    );
}

pub(crate) fn generate_with_options(
    path: &Path,
    options: &EpubCoverThumbnailOptions,
    policy: LoadSourcePolicy,
    admission: CatalogAdmission,
    display_px: u32,
    should_cancel: &impl Fn() -> bool,
) -> Result<Option<EpubCoverThumbnailPixels>, EpubCoverThumbnailError> {
    generate_using(
        path,
        options,
        policy,
        admission,
        display_px,
        should_cancel,
        &|| stamp(path),
        &|| {
            crate::epub_convert::extract_cover_at(path, should_cancel, Duration::from_secs(10))
                .map(|result| match result {
                    crate::epub_convert::EpubCoverResult::Found(cover) => Some(cover.bytes),
                    crate::epub_convert::EpubCoverResult::None(_) => None,
                })
                .map_err(|e| match e {
                    crate::epub_convert::EpubConvertError::Cancelled => Canceled,
                    other => Failed(format!("EPUB cover extraction: {other:?}")),
                })
        },
    )
}

// Injection keeps cache/state/permit tests independent of a worker installation.
fn generate_using(
    path: &Path,
    options: &EpubCoverThumbnailOptions,
    policy: LoadSourcePolicy,
    admission: CatalogAdmission,
    display_px: u32,
    should_cancel: &impl Fn() -> bool,
    read_stamp: &impl Fn() -> Result<AudioArtSourceStamp, EpubCoverThumbnailError>,
    extract: &impl Fn() -> Result<Option<Vec<u8>>, EpubCoverThumbnailError>,
) -> Result<Option<EpubCoverThumbnailPixels>, EpubCoverThumbnailError> {
    let started = Instant::now();
    let check = || {
        if should_cancel() {
            Err(Canceled)
        } else {
            Ok(())
        }
    };
    check()?;
    let original = read_stamp()?;
    let unchanged = || {
        check()?;
        if read_stamp()? != original {
            Err(Failed("EPUB source changed during cover generation".into()))
        } else {
            Ok(())
        }
    };
    let parent = path
        .parent()
        .ok_or_else(|| Failed("EPUB has no parent".into()))?;
    let scope = AudioArtCatalogScope::new(parent);
    let key = scope.key_for_kind(path, EmbeddedArtKind::EpubCoverV1);
    let access = crate::catalog::CatalogAccess::for_cache_dir(&options.cache_dir);
    let lookup_admission =
        if policy == LoadSourcePolicy::CacheOnly && !access.is_admitted(admission) {
            access
                .wait_read_admission_with(should_cancel)
                .ok_or(Canceled)?
        } else {
            admission
        };
    let report_cache_error = |error: &rusqlite::Error, proof: CatalogAdmission| {
        if access.is_admitted(proof) {
            crate::logger::log(format!("EPUB cover catalog: {error}"));
            access.record_cache_error(error.to_string());
        }
    };
    if policy.allows_cache() {
        match crate::catalog::lookup_audio_art(
            &options.cache_dir,
            &scope,
            &key,
            original,
            lookup_admission,
        ) {
            Ok(AudioArtCached::Pixels(entry)) => {
                if let Some(image) = crate::catalog::decode_thumb_to_color_image(&entry.jpeg_data) {
                    unchanged()?;
                    cache_event(path, "hit");
                    return Ok(Some(EpubCoverThumbnailPixels {
                        source_dims: entry.source_dims.unwrap_or((
                            image.resolution()[0] as u32,
                            image.resolution()[1] as u32,
                        )),
                        image,
                        origin: ThumbLoadOrigin::FinalCache,
                    }));
                }
                crate::logger::log(format!(
                    "EPUB cover cache image could not be decoded: {path:?}"
                ));
            }
            Ok(AudioArtCached::NoArt) if access.is_admitted(lookup_admission) => {
                unchanged()?;
                cache_event(path, "absence");
                return Ok(None);
            }
            Ok(AudioArtCached::Miss | AudioArtCached::NoArt) => {}
            Err(e) => report_cache_error(&e, lookup_admission),
        }
    }
    cache_event(path, "miss");
    if !policy.allows_source() {
        return Err(Failed("EPUB cover cache miss".into()));
    }
    let cancel = AtomicBool::new(false);
    let _permit = options
        .io_sem
        .acquire_cancellable_until(crate::io_semaphore::IoPriority::Normal, &cancel, || {
            if should_cancel() {
                Duration::ZERO
            } else {
                Duration::MAX
            }
        })
        .ok_or(Canceled)?;
    check()?;
    let target = display_px.max(options.thumb_px).max(1);
    check()?;
    let decoded = match extract()? {
        None => None,
        Some(bytes) => {
            match crate::embedded_picture::decode_picture_checked(&bytes, target, &mut || {
                if should_cancel() {
                    Err(crate::audio_album_art::Error::Canceled)
                } else {
                    Ok(())
                }
            }) {
                Ok(image) => image,
                Err(crate::audio_album_art::Error::Canceled) => return Err(Canceled),
                Err(error) => {
                    crate::logger::log(format!("EPUB cover rejected: {path:?}: {error:?}"));
                    None
                }
            }
        }
    };
    unchanged()?;
    let should_save = options.cache_decision.should_cache(
        path,
        original.file_size,
        started.elapsed().as_secs_f64() * 1000.0,
        0.0,
    );
    let result = if let Some((image, dims)) = decoded {
        let display =
            crate::thumb_loader::resize_to_display_color_image(&image, display_px, Some(dims));
        if should_save {
            let encoded = crate::catalog::encode_thumb_webp_with_source_dims(
                &image,
                options.thumb_px,
                options.thumb_quality,
                dims,
            );
            unchanged()?;
            if let Some((bytes, _, _)) = encoded {
                let entry = CacheEntry {
                    auto_material: crate::cover_auto_material::AutoMaterial::NotAutomatic,
                    cover: crate::cover_identity::CoverIdentity::Unrotatable,
                    mtime: original.mtime_secs,
                    file_size: original.file_size,
                    jpeg_data: bytes,
                    source_dims: Some(dims),
                    layout_dims: None,
                    folder_provenance: None,
                    selection_proof: None,
                };
                if let Err(e) = crate::catalog::save_audio_art_pixels_with_cancel_check(
                    &options.cache_dir,
                    &scope,
                    &key,
                    &entry,
                    admission,
                    should_cancel,
                ) {
                    report_cache_error(&e, admission);
                }
            } else {
                crate::logger::log(format!("EPUB cover WebP encoding failed: {path:?}"));
            }
        }
        Some(EpubCoverThumbnailPixels {
            image: display,
            source_dims: dims,
            origin: ThumbLoadOrigin::FinalCache,
        })
    } else {
        if should_save {
            unchanged()?;
            if let Err(e) = crate::catalog::save_audio_art_absence_with_cancel_check(
                &options.cache_dir,
                &scope,
                &key,
                original,
                admission,
                should_cancel,
            ) {
                report_cache_error(&e, admission);
            }
        }
        None
    };
    unchanged()?;
    Ok(result)
}

#[cfg(test)]
mod tests;
