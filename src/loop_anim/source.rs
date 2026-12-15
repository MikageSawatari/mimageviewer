//! Stage A uses original pixels. Saved-edit materialization belongs to stage C.
use super::model::{LoopAnimSource, SourceBasis};
use crate::canonical_image_loader::{
    AnimationPolicy, CanonicalDecodeOptions, CanonicalImageDecode, CanonicalImageSource,
    CanonicalStaticAnimation, RawDecodeRuntime, RawStage,
};
use crate::image_combine::CombineSourceRef;
use sha2::{Digest, Sha256};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub(crate) struct PreparedSource {
    pub image: egui::ColorImage,
    pub mask_image: Arc<local_adjust_core::RgbaImageBuf>,
    pub basis: SourceBasis,
}

pub(crate) struct SourceJob {
    pub rx: mpsc::Receiver<Result<PreparedSource, String>>,
    cancel: Arc<AtomicBool>,
    _lease: Arc<crate::app::LocalAiActivityLease>,
}

impl SourceJob {
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub(crate) fn discard_if_finished(&self) -> bool {
        !matches!(self.rx.try_recv(), Err(mpsc::TryRecvError::Empty))
    }

    #[cfg(test)]
    pub(crate) fn controlled(
        rx: mpsc::Receiver<Result<PreparedSource, String>>,
        cancel: Arc<AtomicBool>,
        lease: Arc<crate::app::LocalAiActivityLease>,
    ) -> Self {
        Self {
            rx,
            cancel,
            _lease: lease,
        }
    }
}

impl Drop for SourceJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn spawn(
    source: LoopAnimSource,
    long_edge: u32,
    raw: crate::raw::RawDecodeContext,
    passwords: crate::pdf_passwords::PdfPasswordSnapshot,
    ctx: egui::Context,
    input_seq: u64,
    lease: Arc<crate::app::LocalAiActivityLease>,
) -> Result<SourceJob, String> {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    let worker_lease = lease.clone();
    std::thread::Builder::new()
        .name("loop-anim-source".into())
        .spawn(move || {
            let started = std::time::Instant::now();
            let result = prepare(&source, long_edge, &raw, passwords, &worker_cancel);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "loop_anim",
                    "open",
                    None,
                    input_seq,
                    &[
                        (
                            "ms",
                            serde_json::json!(started.elapsed().as_secs_f64() * 1000.0),
                        ),
                        ("ok", serde_json::json!(result.is_ok())),
                        (
                            "cancelled",
                            serde_json::json!(worker_cancel.load(Ordering::Relaxed)),
                        ),
                    ],
                );
            }
            // Always publish a terminal, including cancellation. The tail must
            // retain its receiver/lease until preparation has actually stopped.
            drop(worker_lease);
            let _ = tx.send(result);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        })
        .map_err(|e| format!("画像の準備を開始できません: {e}"))?;
    Ok(SourceJob {
        rx,
        cancel,
        _lease: lease,
    })
}

fn prepare(
    source: &LoopAnimSource,
    long_edge: u32,
    raw: &crate::raw::RawDecodeContext,
    passwords: crate::pdf_passwords::PdfPasswordSnapshot,
    cancel: &Arc<AtomicBool>,
) -> Result<PreparedSource, String> {
    let check = || {
        if cancel.load(Ordering::Relaxed) {
            Err("キャンセルしました".to_owned())
        } else {
            Ok(())
        }
    };
    check()?;
    let canonical_source = match &source.source {
        CombineSourceRef::File { path } => Some(CanonicalImageSource::File {
            path,
            verified_bytes: None,
        }),
        CombineSourceRef::ZipEntry {
            zip_path,
            entry_name,
        } => Some(CanonicalImageSource::ArchiveEntry {
            archive_path: zip_path,
            entry_name,
        }),
        CombineSourceRef::PdfPage { .. } => None,
    };
    let (rgba, composed_size) = if let Some(input) = canonical_source {
        let options = CanonicalDecodeOptions::fullscreen_cancellable(
            AnimationPolicy::FirstFrameOnly,
            cancel,
            RawStage::Full,
        )
        .with_avif_workload(crate::avif_decoder::Workload::Background)
        .with_raw_runtime(RawDecodeRuntime {
            executor: &raw.executor,
            brightness: raw.brightness,
            priority: crate::raw::RawPriority::High,
            on_submitted: None,
        });
        match crate::canonical_image_loader::decode_canonical_image(input, options)
            .map_err(|e| e.to_string())?
        {
            CanonicalImageDecode::Static(decoded) => {
                if decoded.animation != CanonicalStaticAnimation::Still {
                    return Err("アニメーション画像は素材にできません".into());
                }
                let size = [decoded.source_dims[0] as u32, decoded.source_dims[1] as u32];
                (decoded.image.to_rgba8(), size)
            }
            CanonicalImageDecode::Animated { .. } => {
                return Err("アニメーション画像は素材にできません".into());
            }
            CanonicalImageDecode::RawPreview { .. } => {
                return Err("RAW の元画像を読み込めません".into());
            }
        }
    } else {
        let CombineSourceRef::PdfPage { pdf_path, page_num } = &source.source else {
            unreachable!()
        };
        let resolved = passwords.resolve();
        let image = crate::books::decode_composite_source_for_materialization_with_priority(
            &crate::books::CompositeSource::PdfPage {
                pdf_path: pdf_path.clone(),
                page_num: *page_num,
                password: resolved
                    .get(&crate::path_key::normalize(pdf_path))
                    .cloned()
                    .flatten(),
            },
            long_edge,
            cancel.clone(),
            Some(raw),
            crate::pdf_loader::JobPriority::HighNormal,
        )?;
        let size = [image.size[0] as u32, image.size[1] as u32];
        (
            image::RgbaImage::from_raw(
                size[0],
                size[1],
                crate::save_with_metadata::color_image_to_rgba(&image),
            )
            .ok_or("画像の寸法が無効です")?,
            size,
        )
    };
    check()?;
    let prepared = prepare_pixels(rgba, composed_size, long_edge)?;
    check()?;
    Ok(prepared)
}

fn prepare_pixels(
    rgba: image::RgbaImage,
    composed_size: [u32; 2],
    long_edge: u32,
) -> Result<PreparedSource, String> {
    let size = work_size([rgba.width(), rgba.height()], long_edge);
    let rgba = if size != [rgba.width(), rgba.height()] {
        crate::fast_resize::resize_rgba8_exact(
            &rgba,
            size[0],
            size[1],
            crate::fast_resize::Quality::Lanczos3,
        )
    } else {
        rgba
    };
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [size[0] as usize, size[1] as usize],
        rgba.as_raw(),
    );
    let basis = SourceBasis {
        composed_size,
        composed_hash: composed_hash(&image),
    };
    let mask_image = Arc::new(
        local_adjust_core::RgbaImageBuf::new(size[0] as usize, size[1] as usize, rgba.into_raw())
            .map_err(|e| e.to_string())?,
    );
    Ok(PreparedSource {
        image,
        mask_image,
        basis,
    })
}

/// Stable byte contract: width and height as u64 LE, then row-major premultiplied
/// RGBA8 pixels. Interpret the first eight SHA-256 bytes as u64 LE.
fn composed_hash(image: &egui::ColorImage) -> u64 {
    let mut hash = Sha256::new();
    for dimension in image.size {
        hash.update((dimension as u64).to_le_bytes());
    }
    hash.update(bytemuck::cast_slice::<_, u8>(&image.pixels));
    let digest = hash.finalize();
    u64::from_le_bytes(digest[..8].try_into().expect("SHA-256 has eight bytes"))
}

pub(crate) fn work_size(size: [u32; 2], long_edge: u32) -> [u32; 2] {
    let scale = (long_edge.max(1) as f64 / size[0].max(size[1]).max(1) as f64).min(1.0);
    size.map(|v| (v as f64 * scale).round().max(1.0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_resize_preserves_translucent_edges_and_matching_mask_pixels() {
        let make = |hidden| {
            image::RgbaImage::from_fn(8, 2, |x, _| {
                image::Rgba(match x {
                    0..=1 => [255, 255, 255, 255],
                    2..=3 => [255, 255, 255, 128],
                    _ => hidden,
                })
            })
        };
        let prepared = prepare_pixels(make([0, 0, 0, 0]), [8, 2], 4).unwrap();
        let garbage = prepare_pixels(make([255, 0, 255, 0]), [8, 2], 4).unwrap();
        assert_eq!(prepared.basis.composed_size, [8, 2]);
        assert_eq!(prepared.image.size, [4, 1]);
        assert_eq!(prepared.mask_image, garbage.mask_image);
        assert_eq!(prepared.image, garbage.image);
        let mut translucent = 0;
        for (mask, preview) in prepared
            .mask_image
            .pixels
            .chunks_exact(4)
            .zip(&prepared.image.pixels)
        {
            assert_eq!(
                *preview,
                egui::Color32::from_rgba_unmultiplied(mask[0], mask[1], mask[2], mask[3])
            );
            if mask[3] > 0 && mask[3] < 255 {
                translucent += 1;
                assert!(mask[..3].iter().all(|channel| *channel >= 250), "{mask:?}");
            }
        }
        assert!(translucent > 0);
        assert_eq!(prepared.basis.composed_hash, composed_hash(&prepared.image));
    }

    #[test]
    fn composed_hash_has_a_fixed_dimensions_then_pixels_byte_contract() {
        let rgba = image::RgbaImage::from_raw(2, 1, vec![255, 0, 0, 255, 0, 255, 0, 255]).unwrap();
        let prepared = prepare_pixels(rgba, [200, 100], 2).unwrap();
        // SHA-256: 9ec5ce24c0d328261ebb2733563f7a21745aa6ee7a78fe462b7eb05679359420.
        assert_eq!(prepared.basis.composed_hash, 0x2628_d3c0_24ce_c59e);
        assert_eq!(prepared.basis.composed_size, [200, 100]);
        let mut changed = prepared.image.clone();
        changed.size = [1, 2];
        assert_ne!(composed_hash(&changed), prepared.basis.composed_hash);
        changed.size = [2, 1];
        changed.pixels.swap(0, 1);
        assert_ne!(composed_hash(&changed), prepared.basis.composed_hash);
    }

    #[test]
    fn loop_anim_work_size_preserves_small_and_extreme_images() {
        assert_eq!(work_size([400, 200], 1280), [400, 200]);
        assert_eq!(work_size([4000, 2000], 1280), [1280, 640]);
        assert_eq!(work_size([1, 5000], 2560), [1, 2560]);
    }
    #[test]
    fn source_job_drop_cancels_without_waiting_for_a_worker() {
        let (_tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        drop(SourceJob {
            rx,
            cancel: cancel.clone(),
            _lease: Arc::new(crate::app::LocalAiActivityLease::new(Arc::new(
                std::sync::atomic::AtomicUsize::new(0),
            ))),
        });
        assert!(cancel.load(Ordering::Relaxed));
    }
}
