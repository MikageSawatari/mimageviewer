//! Automatic folder composites live entirely on the existing heavy-I/O worker.
use super::*;
use crate::catalog::{
    CompositeRotationSnapshot, CompositeSelectionProof, CompositeSlotRotation, CompositeSlotStamp,
    CompositeSourceDirectory, GridSelectionProof,
};
use crate::rotation_db::{Rotation, RotationDb};

#[cfg(test)]
thread_local! {
    static BEFORE_COMPOSE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const {
        std::cell::RefCell::new(None)
    };
    static CANCEL_BEFORE_SLOT: std::cell::RefCell<Option<(usize, Arc<AtomicBool>)>> = const {
        std::cell::RefCell::new(None)
    };
}

pub(super) struct FolderCompositeInput {
    pub source_directory: CompositeSourceDirectory,
    pub leading: Vec<std::path::PathBuf>,
}

#[derive(Clone)]
pub struct CompositeRaster {
    pub image: image::DynamicImage,
    pub source_dims: (u32, u32),
    pub slots: usize,
    pub failed: usize,
    pub raw_preview: usize,
    pub decode_ms: f64,
    pub compose_ms: f64,
}

pub(super) fn effective_books_root(req: &LoadRequest) -> std::path::PathBuf {
    req.books_root
        .clone()
        .unwrap_or_else(crate::books::default_books_root)
}

/// Absence means zero rotation. Access/query errors remain unverifiable; they
/// must never certify a stale composite as current.
fn rotation_reader() -> Result<Option<RotationDb>, String> {
    let path = RotationDb::db_path();
    match std::fs::metadata(&path) {
        Ok(_) => RotationDb::open_readonly_at(&path)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

pub(super) fn cached_grid_current(
    req: &LoadRequest,
    proof: &crate::catalog::FolderSelectionProof,
) -> (bool, f64, f64) {
    let Some(grid) = &proof.grid else {
        return (false, 0.0, 0.0);
    };
    if grid.effective_books_root != effective_books_root(req) {
        return (false, 0.0, 0.0);
    }
    let Some(composite) = &grid.composite else {
        return (true, 0.0, 0.0);
    };
    let started = std::time::Instant::now();
    // The existing winner metadata check already covers slot zero.
    let slots_valid = !composite.slots.is_empty()
        && composite.slots.len() <= 4
        && composite.slots.len() == composite.rotation.slots.len()
        && composite.slots[0].path == proof.winner.path
        && composite.slots[0].mtime == proof.winner.mtime
        && composite.slots[0].file_size == proof.winner.file_size
        && composite.slots.iter().skip(1).all(|slot| {
            std::fs::metadata(&slot.path).is_ok_and(|metadata| {
                crate::ui_helpers::mtime_secs(&metadata) == slot.mtime
                    && metadata.len() as i64 == slot.file_size
            })
        })
        && std::fs::metadata(&composite.source_directory.path).is_ok_and(|metadata| {
            crate::ui_helpers::mtime_secs(&metadata) == composite.source_directory.mtime
        });
    let slots_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = std::time::Instant::now();
    let rotations_valid = match rotation_reader() {
        Ok(db) => crate::catalog::composite_rotations_current(
            &composite.rotation,
            &req.books_root,
            |key| {
                crate::edit_source::read_caption_rotation(db.as_ref(), Some(key))
                    .ok()
                    .map(Rotation::degrees)
            },
        ),
        Err(error) => {
            crate::logger::log(format!("folder grid rotation proof unverifiable: {error}"));
            false
        }
    };
    (
        slots_valid && rotations_valid,
        slots_ms,
        started.elapsed().as_secs_f64() * 1000.0,
    )
}

/// One slot uses the same JPEG -> primary decoder -> Susie order as the single
/// path. RAW deliberately has only its embedded, already-oriented preview.
fn decode_slot(
    path: &Path,
    target: u32,
    priority: bool,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<(image::DynamicImage, (u32, u32)), String> {
    if crate::raw_format::is_raw_path(path) {
        let preview = crate::raw::raw_decoder::preview(crate::raw::RawSource::Path(path))
            .map_err(|e| e.to_string())?;
        let dims = (preview.image.width(), preview.image.height());
        return Ok((preview.image, dims));
    }
    let mut source_dims = None;
    let turbo = if is_jpeg_ext(path) {
        match decode_jpeg_turbo_scaled_from_path(path, target) {
            Ok((img, stats)) => {
                source_dims = Some((stats.src_w, stats.src_h));
                Some(crate::image_decode::Decoded::legacy(
                    img,
                    crate::stats::DecodeSource::Native,
                ))
            }
            Err(DctDecodeError::TerminalRejection(reason)) => return Err(reason.to_string()),
            Err(DctDecodeError::Fallback(_)) => None,
        }
    } else {
        None
    };
    let decoded = if let Some(decoded) = turbo {
        decoded
    } else {
        let source = crate::image_decode::Source::Path(path);
        crate::image_decode::primary(
            source,
            crate::avif_decoder::Workload::Background,
            None,
            cancel.map(Arc::as_ref),
            || {
                image::open(path).or_else(|_| {
                    let file = std::fs::File::open(path)?;
                    image::ImageReader::new(std::io::BufReader::new(file))
                        .with_guessed_format()
                        .map_err(image::ImageError::IoError)?
                        .decode()
                })
            },
        )
        .or_else(|error| {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(error);
            }
            crate::image_decode::susie(source, priority, cancel.cloned()).map_err(|_| error)
        })
        .map_err(|e| e.to_string())?
    };
    let orientation = if decoded.orientation == crate::image_decode::Orientation::Applied {
        1
    } else {
        read_exif_orientation(path)
    };
    let dims = source_dims.unwrap_or((decoded.image.width(), decoded.image.height()));
    let dims = if matches!(orientation, 5..=8) {
        (dims.1, dims.0)
    } else {
        dims
    };
    Ok((apply_orientation(decoded.image, orientation), dims))
}

fn rotate_slot(
    image: image::DynamicImage,
    dims: (u32, u32),
    angle: Rotation,
) -> (image::DynamicImage, (u32, u32)) {
    match angle {
        Rotation::None => (image, dims),
        Rotation::Cw90 => (image.rotate90(), (dims.1, dims.0)),
        Rotation::Cw180 => (image.rotate180(), dims),
        Rotation::Cw270 => (image.rotate270(), (dims.1, dims.0)),
    }
}

fn canvas_dims(first: (u32, u32), long_side: u32) -> (u32, u32) {
    let ratio = (f64::from(first.0) / f64::from(first.1.max(1))).clamp(0.5, 2.0);
    let long_side = long_side.max(8);
    if ratio >= 1.0 {
        (
            long_side,
            ((f64::from(long_side) / ratio).round() as u32).max(3),
        )
    } else {
        (
            ((f64::from(long_side) * ratio).round() as u32).max(3),
            long_side,
        )
    }
}

fn gutter(long_side: u32) -> u32 {
    ((f64::from(long_side) * 0.02).round() as u32).max(2)
}

/// Pixel geometry is independent of the cell's shape. Slots retain their
/// original index even when an earlier slot failed.
fn compose_slots(
    slots: &[Option<(image::DynamicImage, (u32, u32))>],
    target: u32,
) -> Option<(image::DynamicImage, (u32, u32))> {
    let first = slots.iter().flatten().next()?.1;
    let max_edge = slots
        .iter()
        .flatten()
        .map(|(_, (w, h))| (*w).max(*h))
        .max()?;
    // Solve gap = round(0.02 * (2 * max_edge + gap)), including
    // the minimum two-pixel gutter before computing the logical canvas.
    let logical_gap = ((f64::from(max_edge) * 2.0 / 49.0).round() as u32).max(2);
    let logical_edge = max_edge
        .saturating_mul(2)
        .saturating_add(logical_gap)
        .max(8);
    let source_dims = canvas_dims(first, logical_edge);
    let (width, height) = canvas_dims(first, target.min(logical_edge));
    let gap = gutter(width.max(height));
    let left = (width - gap) / 2;
    let top = (height - gap) / 2;
    let mut canvas = image::RgbaImage::new(width, height);
    for (idx, slot) in slots.iter().enumerate() {
        let Some((img, dims)) = slot else { continue };
        let (x, w) = if idx % 2 == 0 {
            (0, left)
        } else {
            (left + gap, width - left - gap)
        };
        let (y, h) = if idx / 2 == 0 {
            (0, top)
        } else {
            (top + gap, height - top - gap)
        };
        let resized = crate::fast_resize::resize_dynamic_fit_with_source_aspect(
            img,
            w,
            h,
            *dims,
            crate::fast_resize::Quality::Lanczos3,
        )
        .to_rgba8();
        image::imageops::overlay(
            &mut canvas,
            &resized,
            i64::from(x + (w - resized.width()) / 2),
            i64::from(y + (h - resized.height()) / 2),
        );
    }
    Some((image::DynamicImage::ImageRgba8(canvas), source_dims))
}

pub(super) fn compose(
    req: &LoadRequest,
    input: FolderCompositeInput,
    proof: &mut crate::catalog::FolderSelectionProof,
    target: u32,
    cancel: Option<&Arc<AtomicBool>>,
) -> Result<CompositeRaster, bool> {
    let Some(grid) = &mut proof.grid else {
        return Err(false);
    };
    let db = rotation_reader().map_err(|error| {
        crate::logger::log(format!("folder grid rotation read failed: {error}"));
        false
    })?;
    #[cfg(test)]
    BEFORE_COMPOSE.with(|hook| {
        let before_compose = hook.borrow_mut().take();
        if let Some(before_compose) = before_compose {
            before_compose();
        }
    });
    // The directory stamp belongs to the listing that supplied leading. Never
    // replace it with a later observation after selection or during decoding.
    let source_directory = input.source_directory;
    let mut stamps = Vec::new();
    let mut rotations = Vec::new();
    let mut slots = Vec::new();
    let mut raw_preview = 0;
    let started = std::time::Instant::now();
    for (idx, path) in input.leading.iter().enumerate() {
        #[cfg(test)]
        CANCEL_BEFORE_SLOT.with(|hook| {
            if hook.borrow().as_ref().is_some_and(|(slot, _)| *slot == idx) {
                let (_, cancel) = hook.borrow_mut().take().unwrap();
                cancel.store(true, Ordering::Relaxed);
            }
        });
        if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return Err(true);
        }
        let stamp = if idx == 0 {
            (proof.winner.mtime, proof.winner.file_size)
        } else {
            match std::fs::metadata(path) {
                Ok(meta) => (crate::ui_helpers::mtime_secs(&meta), meta.len() as i64),
                Err(error) => {
                    crate::logger::log(format!(
                        "folder grid slot stamp failed {}: {error}",
                        path.display()
                    ));
                    (0, 0)
                }
            }
        };
        stamps.push(CompositeSlotStamp {
            path: path.clone(),
            mtime: stamp.0,
            file_size: stamp.1,
        });
        let key = crate::edit_source::caption_rotation_key(
            &ReadLocation::File(path.clone()),
            Some(&grid.effective_books_root),
        );
        let angle = crate::edit_source::read_caption_rotation(db.as_ref(), key.as_deref())
            .map_err(|error| {
                crate::logger::log(format!("folder grid slot rotation failed: {error}"));
                false
            })?;
        rotations.push(CompositeSlotRotation {
            key,
            angle: angle.degrees(),
        });
        raw_preview += usize::from(crate::raw_format::is_raw_path(path));
        let slot = match decode_slot(
            path,
            (target.saturating_sub(gutter(target)) / 2).max(1),
            req.priority,
            cancel,
        ) {
            Ok((img, dims)) => Some(rotate_slot(img, dims, angle)),
            Err(error) => {
                crate::logger::log(format!(
                    "folder grid slot decode failed {}: {error}",
                    path.display()
                ));
                None
            }
        };
        slots.push(slot);
    }
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(true);
    }
    let decode_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = std::time::Instant::now();
    let (image, source_dims) = compose_slots(&slots, target).ok_or(false)?;
    grid.composite = Some(CompositeSelectionProof {
        source_directory,
        slots: stamps,
        rotation: CompositeRotationSnapshot {
            book_root_setting: req.books_root.clone(),
            slots: rotations,
        },
    });
    Ok(CompositeRaster {
        image,
        source_dims,
        slots: slots.len(),
        failed: slots.iter().filter(|s| s.is_none()).count(),
        raw_preview,
        decode_ms,
        compose_ms: started.elapsed().as_secs_f64() * 1000.0,
    })
}

pub(super) fn snapshot(
    proof: Option<&crate::catalog::FolderSelectionProof>,
) -> Option<CompositeRotationSnapshot> {
    proof?
        .grid
        .as_ref()?
        .composite
        .as_ref()
        .map(|composite| composite.rotation.clone())
}

pub(super) fn grid_proof(req: &LoadRequest) -> GridSelectionProof {
    GridSelectionProof {
        effective_books_root: effective_books_root(req),
        composite: None,
    }
}

#[cfg(test)]
#[path = "folder_grid_tests.rs"]
mod tests;
