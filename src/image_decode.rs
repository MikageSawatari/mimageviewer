//! Shared primary -> WIC boundary. AVIF selection lives here, including fakes.
//! Susie admission/priority remains with each existing caller.
use crate::avif_decoder::Workload;
pub use crate::editor_file::EmbeddedPreview;
use crate::editor_file::{self, Error as EditorError};
use crate::stats::DecodeSource;
use std::io::{self, BufReader, Cursor, Read, Seek};
use std::path::Path;

/// A read-only handle whose identity is already established by the caller.
/// Fallback decoders share one byte snapshot of the verified handle.
pub struct OpenedFile {
    file: std::fs::File,
    bytes: std::cell::OnceCell<io::Result<Vec<u8>>>,
}
impl OpenedFile {
    pub fn new(file: std::fs::File) -> Self {
        Self {
            file,
            bytes: std::cell::OnceCell::new(),
        }
    }
    pub(crate) fn metadata_bytes(&self, cancel: Option<&AtomicBool>) -> io::Result<Vec<u8>> {
        const METADATA_PREFIX_BYTES: u64 = 1024 * 1024;
        let mut file = &self.file;
        file.rewind()?;
        read_bytes(
            &mut file.take(METADATA_PREFIX_BYTES),
            Some(METADATA_PREFIX_BYTES as usize),
            cancel,
        )
    }
    pub(crate) fn bytes(&self, cancel: Option<&AtomicBool>) -> io::Result<&[u8]> {
        if cancelled(cancel) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.bytes
            .get_or_init(|| {
                let mut file = &self.file;
                file.rewind()?;
                read_bytes(&mut file, None, cancel)
            })
            .as_deref()
            .map_err(|e| io::Error::new(e.kind(), e.to_string()))
    }
}
fn read_bytes(
    reader: &mut impl Read,
    cap: Option<usize>,
    cancel: Option<&AtomicBool>,
) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut chunk = [0; 64 * 1024];
    loop {
        if cancelled(cancel) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = reader.read(&mut chunk)?;
        if cancelled(cancel) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if n == 0 {
            return Ok(bytes);
        }
        let required = bytes
            .len()
            .checked_add(n)
            .ok_or_else(|| io::Error::other("encoded source too large"))?;
        if cap.is_some_and(|max| required > max) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "encoded source exceeds input cap",
            ));
        }
        if required > bytes.capacity() {
            let target = required
                .max(bytes.capacity().saturating_mul(2))
                .min(cap.unwrap_or(usize::MAX));
            bytes
                .try_reserve_exact(target - bytes.len())
                .map_err(io::Error::other)?;
        }
        bytes.extend_from_slice(&chunk[..n]);
    }
}

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Copy)]
pub enum Source<'a> {
    Path(&'a Path),
    Bytes { bytes: &'a [u8], hint: &'a str },
    Handle { file: &'a OpenedFile, hint: &'a str },
}
impl Source<'_> {
    pub fn extension(&self) -> &str {
        let path = match self {
            Self::Path(path) => path,
            Self::Bytes { hint, .. } | Self::Handle { hint, .. } => Path::new(hint),
        };
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    }

    fn input_copy_len(&self, copy_path: bool) -> u64 {
        match self {
            Self::Bytes { bytes, .. } => bytes.len() as u64,
            Self::Handle { file, .. } => match file.bytes.get() {
                Some(Ok(bytes)) => bytes.len() as u64,
                _ => file.file.metadata().map(|m| m.len()).unwrap_or(u64::MAX),
            },
            Self::Path(path) if copy_path => {
                std::fs::metadata(path).map(|m| m.len()).unwrap_or(u64::MAX)
            }
            Self::Path(_) => 0,
        }
    }
    fn is_editor(&self) -> bool {
        crate::editor_format::is_editor_ext(self.extension())
    }
    fn with_reader<T>(
        &self,
        read: impl FnOnce(&mut dyn ReadSeek) -> Result<T, EditorError>,
    ) -> Result<T, EditorError> {
        match self {
            Self::Path(path) => read(&mut BufReader::new(
                std::fs::File::open(path).map_err(EditorError::Read)?,
            )),
            Self::Bytes { bytes, .. } => read(&mut Cursor::new(bytes)),
            Self::Handle { file, .. } => read(&mut BufReader::new(&file.file)),
        }
    }
    fn is_avif(&self) -> bool {
        self.extension().eq_ignore_ascii_case("avif")
            // Embedded artwork has no filename. Inspect its already-owned header
            // only when the caller has no extension; never reread a file here.
            || (self.extension().is_empty()
                && matches!(self, Self::Bytes { bytes, .. }
                    if libavif_sys::is_avif(bytes)))
    }
}
trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// A builtin metadata probe, when this source selects the native decoder.
/// Other formats retain each caller's existing header/EXIF rules.
pub fn builtin_dimensions(
    source: Source<'_>,
    workload: Workload,
    cancel: Option<&AtomicBool>,
) -> Option<image::ImageResult<(u32, u32)>> {
    if source.is_editor() {
        return Some(
            source
                .with_reader(|mut reader| {
                    editor_file::plan(
                        &mut reader,
                        source.extension(),
                        editor_file::Limits::new(None),
                        workload,
                        cancel,
                    )
                })
                .map(|p| (p.dimensions[0], p.dimensions[1]))
                .map_err(editor_image_error),
        );
    }
    if !source.is_avif() {
        return None;
    }
    let owned;
    let bytes = match source {
        Source::Path(path) => {
            owned = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(error) => {
                    return Some(Err(image::ImageError::IoError(error)));
                }
            };
            &owned
        }
        Source::Bytes { bytes, .. } => bytes,
        Source::Handle { file, .. } => match file.bytes(cancel) {
            Ok(bytes) => bytes,
            Err(e) => return Some(Err(e.into())),
        },
    };
    let result = libavif_sys::dimensions(bytes, libavif_sys::Limits::default(), workload.threads());
    if let Err(error) = &result {
        crate::logger::log(error.to_string());
    }
    Some(result.map_err(avif_image_error))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Orientation {
    #[default]
    NeedsExif,
    Applied,
}
pub struct Decoded {
    pub image: image::DynamicImage,
    pub orientation: Orientation,
    pub decoder: DecodeSource,
    pub preview: Option<EmbeddedPreview>,
}
impl Decoded {
    pub fn legacy(image: image::DynamicImage, decoder: DecodeSource) -> Self {
        Self {
            image,
            orientation: Orientation::NeedsExif,
            decoder,
            preview: None,
        }
    }
    pub fn oriented(self, source: Source<'_>) -> image::DynamicImage {
        if self.orientation == Orientation::Applied {
            return self.image;
        }
        match source {
            Source::Path(path) => crate::thumb_loader::apply_exif_orientation(self.image, path),
            Source::Bytes { bytes, .. } => {
                crate::thumb_loader::apply_exif_orientation_from_bytes(self.image, bytes)
            }
            Source::Handle { file, .. } => match file.bytes(None) {
                Ok(bytes) => {
                    crate::thumb_loader::apply_exif_orientation_from_bytes(self.image, bytes)
                }
                Err(_) => self.image,
            },
        }
    }
}

pub(crate) trait Backend {
    fn editor(
        &self,
        source: Source<'_>,
        workload: Workload,
        budget: Option<u64>,
        cancel: Option<&AtomicBool>,
    ) -> Result<editor_file::Raster, EditorError>;
    fn avif(
        &self,
        source: Source<'_>,
        workload: Workload,
        budget: Option<u64>,
    ) -> Result<image::DynamicImage, crate::avif_decoder::Error>;
    fn wic(
        &self,
        source: Source<'_>,
        budget: Option<u64>,
        cancel: Option<&AtomicBool>,
    ) -> Option<image::DynamicImage>;
}
pub(crate) struct System;
impl Backend for System {
    fn editor(
        &self,
        source: Source<'_>,
        workload: Workload,
        budget: Option<u64>,
        cancel: Option<&AtomicBool>,
    ) -> Result<editor_file::Raster, EditorError> {
        editor_decode(source, workload, budget, cancel, false)
    }

    fn avif(
        &self,
        source: Source<'_>,
        workload: Workload,
        budget: Option<u64>,
    ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
        match source {
            Source::Path(path) => {
                crate::avif_decoder::decode_path_bounded(path, workload, budget.unwrap_or(u64::MAX))
            }
            Source::Handle { file, .. } => crate::avif_decoder::decode_bytes_bounded(
                file.bytes(None).map_err(|e| {
                    crate::avif_decoder::Error::local(
                        crate::avif_decoder::Stage::Read,
                        e.to_string(),
                    )
                })?,
                workload,
                budget.unwrap_or(u64::MAX),
            ),
            Source::Bytes { bytes, .. } => crate::avif_decoder::decode_bytes_bounded(
                bytes,
                workload,
                budget.unwrap_or(u64::MAX),
            ),
        }
    }
    fn wic(
        &self,
        source: Source<'_>,
        budget: Option<u64>,
        cancel: Option<&AtomicBool>,
    ) -> Option<image::DynamicImage> {
        match (source, budget) {
            (Source::Handle { file, .. }, Some(budget)) => {
                crate::wic_decoder::decode_to_dynamic_image_from_bytes_bounded(
                    file.bytes(cancel).ok()?,
                    source.extension(),
                    budget,
                )
            }
            (Source::Handle { file, .. }, None) => {
                crate::wic_decoder::decode_to_dynamic_image_from_bytes(
                    file.bytes(cancel).ok()?,
                    source.extension(),
                )
            }
            (Source::Path(path), Some(budget)) if source.is_editor() => {
                let bytes = read_bytes(
                    &mut std::fs::File::open(path).ok()?,
                    Some(512 * 1024 * 1024),
                    cancel,
                )
                .ok()?;
                crate::wic_decoder::decode_to_dynamic_image_from_bytes_bounded(
                    &bytes,
                    source.extension(),
                    budget,
                )
            }
            (Source::Path(path), None) => crate::wic_decoder::decode_to_dynamic_image(path),
            (Source::Bytes { bytes, .. }, Some(budget)) => {
                crate::wic_decoder::decode_to_dynamic_image_from_bytes_bounded(
                    bytes,
                    source.extension(),
                    budget,
                )
            }
            (Source::Bytes { bytes, .. }, None) => {
                crate::wic_decoder::decode_to_dynamic_image_from_bytes(bytes, source.extension())
            }
            (Source::Path(path), Some(budget)) => std::fs::read(path).ok().and_then(|bytes| {
                crate::wic_decoder::decode_to_dynamic_image_from_bytes_bounded(
                    &bytes,
                    source.extension(),
                    budget,
                )
            }),
        }
    }
}

fn editor_image_error(error: EditorError) -> image::ImageError {
    match error {
        EditorError::Read(e) => e.into(),
        EditorError::Cancelled => cancel_error(),
        EditorError::TooLarge => image::ImageError::Limits(image::error::LimitError::from_kind(
            image::error::LimitErrorKind::InsufficientMemory,
        )),
        _ => image::ImageError::Decoding(image::error::DecodingError::new(
            image::error::ImageFormatHint::Unknown,
            error,
        )),
    }
}
fn editor_decode(
    source: Source<'_>,
    workload: Workload,
    budget: Option<u64>,
    cancel: Option<&AtomicBool>,
    preview: bool,
) -> Result<editor_file::Raster, EditorError> {
    let start = std::time::Instant::now();
    let limits = editor_file::Limits::new(budget);
    let result = source.with_reader(|mut reader| {
        if preview {
            editor_file::embedded_preview(&mut reader, source.extension(), limits, workload, cancel)
        } else {
            editor_file::decode(&mut reader, source.extension(), limits, workload, cancel)
        }
    });
    if crate::perf::is_enabled() {
        crate::perf::event(
            "decode",
            "backend",
            None,
            0,
            &[
                ("format", source.extension().to_ascii_lowercase().into()),
                (
                    "decoder",
                    if preview { "editor-preview" } else { "editor" }.into(),
                ),
                ("ms", (start.elapsed().as_secs_f64() * 1000.).into()),
                ("success", result.is_ok().into()),
                (
                    "stage",
                    result
                        .as_ref()
                        .err()
                        .map_or("complete", EditorError::stage)
                        .into(),
                ),
            ],
        );
    }
    result
}
fn editor_raster(raster: editor_file::Raster) -> Decoded {
    Decoded {
        image: raster.image,
        preview: raster.preview,
        orientation: Orientation::Applied,
        decoder: DecodeSource::Native,
    }
}
/// For callers that intentionally never run Susie. Every editor fallback has the same output budget.
pub(crate) fn preview_after_failure(
    source: Source<'_>,
    workload: Workload,
    budget: Option<u64>,
    cancel: Option<&AtomicBool>,
    error: image::ImageError,
) -> image::ImageResult<Decoded> {
    preview_after_failure_with(source, cancel, error, || {
        editor_decode(source, workload, budget, cancel, true)
    })
}
fn preview_after_failure_with(
    source: Source<'_>,
    cancel: Option<&AtomicBool>,
    error: image::ImageError,
    preview: impl FnOnce() -> Result<editor_file::Raster, EditorError>,
) -> image::ImageResult<Decoded> {
    if cancelled(cancel) {
        return Err(cancel_error());
    }
    if !source.is_editor()
        || matches!(&error,image::ImageError::IoError(e) if e.kind()==io::ErrorKind::Interrupted)
    {
        return Err(error);
    }
    let result = preview();
    if cancelled(cancel) {
        return Err(cancel_error());
    }
    result.map(editor_raster).map_err(|e| match e {
        EditorError::Cancelled => cancel_error(),
        EditorError::TooLarge => editor_image_error(e),
        _ => error,
    })
}

// Preserve the existing sidecar contract: corruption/limits allow embedded art,
// while a source read failure remains a fatal I/O error. Fallbacks still run.
fn avif_image_error(error: crate::avif_decoder::Error) -> image::ImageError {
    use crate::avif_decoder::Stage;
    match error.stage {
        Stage::Read => image::ImageError::IoError(std::io::Error::other(error)),
        Stage::Dimensions | Stage::Budget => image::ImageError::Limits(
            image::error::LimitError::from_kind(image::error::LimitErrorKind::InsufficientMemory),
        ),
        Stage::Parse | Stage::Decode | Stage::Conversion => image::ImageError::Decoding(
            image::error::DecodingError::new(image::ImageFormat::Avif.into(), error),
        ),
    }
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}
fn cancel_error() -> image::ImageError {
    image::ImageError::IoError(std::io::Error::new(
        std::io::ErrorKind::Interrupted,
        "decode cancelled",
    ))
}
pub(crate) fn primary_with_backend(
    source: Source<'_>,
    workload: Workload,
    budget: Option<u64>,
    cancel: Option<&AtomicBool>,
    primary: impl FnOnce() -> image::ImageResult<image::DynamicImage>,
    backend: &impl Backend,
) -> image::ImageResult<Decoded> {
    if cancelled(cancel) {
        return Err(cancel_error());
    }
    let avif = source.is_avif();
    let primary = if avif {
        backend
            .avif(source, workload, budget)
            .map(|image| Decoded {
                image,
                orientation: Orientation::Applied,
                decoder: DecodeSource::Libavif,
                preview: None,
            })
            .map_err(avif_image_error)
    } else if source.is_editor() {
        backend
            .editor(source, workload, budget, cancel)
            .map(editor_raster)
            .map_err(editor_image_error)
    } else {
        primary().map(|image| Decoded::legacy(image, DecodeSource::Native))
    };
    if cancelled(cancel) {
        return Err(cancel_error());
    }
    let error = match primary {
        Ok(image) => return Ok(image),
        Err(e) => e,
    };
    // Bounded primary raster admission is terminal. Corrupt pixel errors were
    // terminal in now-playing too; only unsupported decoders can delegate.
    if source.is_editor()
        && matches!(&error,image::ImageError::IoError(e) if e.kind()==io::ErrorKind::Interrupted)
    {
        return Err(error);
    }
    if budget.is_some()
        && !avif
        && !source.is_editor()
        && !matches!(
            &error,
            image::ImageError::Unsupported(_) | image::ImageError::IoError(_)
        )
    {
        return Err(error);
    }
    let started = std::time::Instant::now();
    let wic = {
        let _permit = if source.is_editor() {
            editor_file::acquire_input(source.input_copy_len(budget.is_some()), workload, cancel)
                .map_err(editor_image_error)?
        } else {
            None
        };
        backend.wic(source, budget, cancel)
    };
    record_backend("WIC", started, wic.is_some());
    if cancelled(cancel) {
        return Err(cancel_error());
    }
    wic.map(|image| Decoded {
        image,
        decoder: DecodeSource::Wic,
        preview: None,
        orientation: if budget.is_some() {
            Orientation::Applied
        } else {
            Orientation::NeedsExif
        },
    })
    .ok_or(error)
}

pub fn primary(
    source: Source<'_>,
    workload: Workload,
    budget: Option<u64>,
    cancel: Option<&AtomicBool>,
    primary: impl FnOnce() -> image::ImageResult<image::DynamicImage>,
) -> image::ImageResult<Decoded> {
    primary_with_backend(source, workload, budget, cancel, primary, &System)
}
pub fn susie(
    source: Source<'_>,
    priority: bool,
    cancel: Option<Arc<AtomicBool>>,
) -> std::io::Result<Decoded> {
    susie_with_context(
        source,
        priority,
        cancel.clone(),
        cancel.as_deref(),
        Workload::Background,
    )
}
pub(crate) fn susie_with_context(
    source: Source<'_>,
    priority: bool,
    cancel: Option<Arc<AtomicBool>>,
    outer_cancel: Option<&AtomicBool>,
    workload: Workload,
) -> io::Result<Decoded> {
    let cancel_flag = || cancelled(outer_cancel) || cancelled(cancel.as_deref());
    susie_then_preview(
        cancel_flag,
        || {
            let started = std::time::Instant::now();
            let flag = outer_cancel.or(cancel.as_deref());
            let _permit = if source.is_editor() {
                editor_file::acquire_input(source.input_copy_len(false), workload, flag)
                    .map_err(|_| io::Error::from(io::ErrorKind::Interrupted))?
            } else {
                None
            };
            let result = match source {
                Source::Path(path) => {
                    crate::susie_loader::decode_file(path, priority, cancel.clone())
                }
                Source::Handle { file, hint } => file.bytes(flag).and_then(|bytes| {
                    crate::susie_loader::decode_bytes(hint, bytes, priority, cancel.clone())
                }),
                Source::Bytes { bytes, hint } => {
                    crate::susie_loader::decode_bytes(hint, bytes, priority, cancel.clone())
                }
            };
            record_backend("Susie", started, result.is_ok());
            result
        },
        |error| {
            if !source.is_editor() {
                return Err(error);
            }
            editor_decode(
                source,
                workload,
                None,
                outer_cancel.or(cancel.as_deref()),
                true,
            )
            .map(editor_raster)
            .map_err(|e| {
                if matches!(e, EditorError::Cancelled) {
                    io::Error::from(io::ErrorKind::Interrupted)
                } else {
                    error
                }
            })
        },
    )
}
fn susie_then_preview(
    cancelled: impl Fn() -> bool,
    susie: impl FnOnce() -> io::Result<image::DynamicImage>,
    preview: impl FnOnce(io::Error) -> io::Result<Decoded>,
) -> io::Result<Decoded> {
    if cancelled() {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    let decoded = susie();
    if cancelled() {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    let result = decoded
        .map(|image| Decoded::legacy(image, DecodeSource::Susie))
        .or_else(|e| {
            if e.kind() == io::ErrorKind::Interrupted {
                Err(e)
            } else {
                preview(e)
            }
        });
    if cancelled() {
        return Err(io::Error::from(io::ErrorKind::Interrupted));
    }
    result
}
pub(crate) fn record_backend(decoder: &str, started: std::time::Instant, success: bool) {
    if crate::perf::is_enabled() {
        crate::perf::event(
            "decode",
            "backend",
            None,
            0,
            &[
                ("decoder", decoder.into()),
                ("ms", (started.elapsed().as_secs_f64() * 1000.0).into()),
                ("stage", if success { "complete" } else { "decode" }.into()),
                ("success", success.into()),
            ],
        );
    }
}

/// Ordinary full-raster callers; thumbnail JPEG DCT callers retain their fast path.
pub fn decode(
    source: Source<'_>,
    workload: Workload,
    priority: bool,
    cancel: Option<&Arc<AtomicBool>>,
) -> image::ImageResult<Decoded> {
    decode_with_susie_cancel(source, workload, priority, cancel, cancel.cloned())
}

/// The outer request can be cancelled while an admitted Susie IPC must finish.
/// Preserve the caller's existing distinction between those two cancellation scopes.
pub fn decode_with_susie_cancel(
    source: Source<'_>,
    workload: Workload,
    priority: bool,
    cancel: Option<&Arc<AtomicBool>>,
    susie_cancel: Option<Arc<AtomicBool>>,
) -> image::ImageResult<Decoded> {
    let result = primary(
        source,
        workload,
        None,
        cancel.map(Arc::as_ref),
        || match source {
            Source::Path(path) => image::open(path),
            Source::Bytes { bytes, .. } => image::load_from_memory(bytes),
            Source::Handle { file, .. } => {
                image::load_from_memory(file.bytes(cancel.map(Arc::as_ref))?)
            }
        },
    );
    after_primary(result, cancel.map(Arc::as_ref), || {
        susie_with_context(
            source,
            priority,
            susie_cancel,
            cancel.map(Arc::as_ref),
            workload,
        )
    })
}
fn after_primary(
    primary: image::ImageResult<Decoded>,
    cancel: Option<&AtomicBool>,
    susie: impl FnOnce() -> io::Result<Decoded>,
) -> image::ImageResult<Decoded> {
    primary.or_else(|primary|{
        if cancelled(cancel)||matches!(&primary,image::ImageError::IoError(e) if e.kind()==io::ErrorKind::Interrupted){return Err(cancel_error());}
        let result=susie().map_err(|_|primary);
        if cancelled(cancel) {
            return Err(cancel_error());
        }
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    struct CancelBackend<'a> {
        cancel: &'a AtomicBool,
        avif_calls: AtomicUsize,
        wic_calls: AtomicUsize,
    }
    impl Backend for CancelBackend<'_> {
        fn editor(
            &self,
            _: Source<'_>,
            _: Workload,
            _: Option<u64>,
            _: Option<&AtomicBool>,
        ) -> Result<editor_file::Raster, EditorError> {
            panic!("AVIF must not enter editor decoder")
        }

        fn avif(
            &self,
            _: Source<'_>,
            _: Workload,
            _: Option<u64>,
        ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
            self.avif_calls.fetch_add(1, Ordering::Relaxed);
            self.cancel.store(true, Ordering::Relaxed);
            Ok(image::DynamicImage::new_rgba8(1, 1))
        }
        fn wic(
            &self,
            _: Source<'_>,
            _: Option<u64>,
            _: Option<&AtomicBool>,
        ) -> Option<image::DynamicImage> {
            self.wic_calls.fetch_add(1, Ordering::Relaxed);
            None
        }
    }
    #[test]
    fn avif_cancellation_is_checked_before_and_after_the_native_call() {
        for initially_cancelled in [true, false] {
            let cancel = AtomicBool::new(initially_cancelled);
            let backend = CancelBackend {
                cancel: &cancel,
                avif_calls: AtomicUsize::new(0),
                wic_calls: AtomicUsize::new(0),
            };
            let result = primary_with_backend(
                Source::Bytes {
                    bytes: b"",
                    hint: "page.avif",
                },
                Workload::Background,
                None,
                Some(&cancel),
                || panic!("image crate must not handle AVIF"),
                &backend,
            );
            assert!(
                matches!(result, Err(image::ImageError::IoError(error)) if error.kind() == std::io::ErrorKind::Interrupted)
            );
            assert_eq!(
                backend.avif_calls.load(Ordering::Relaxed),
                usize::from(!initially_cancelled)
            );
            assert_eq!(backend.wic_calls.load(Ordering::Relaxed), 0);
        }
    }
}

#[cfg(all(test, windows))]
mod avif_regression_tests {
    use super::*;
    #[test]
    fn avif_sequence_without_hint_uses_builtin() {
        let bytes = std::fs::read(crate::avif_decoder::tests::fixture(
            "animated_first_quadrant",
        ))
        .unwrap();
        let source = Source::Bytes {
            bytes: &bytes,
            hint: "",
        };
        let decoded = primary(source, Workload::Background, None, None, || {
            panic!("image primary must not run")
        })
        .unwrap();
        assert_eq!(decoded.decoder, DecodeSource::Libavif);
        assert_eq!(decoded.orientation, Orientation::Applied);
        crate::avif_decoder::tests::assert_quadrants(&decoded.image, [0, 1, 2, 3]);
    }
    #[test]
    fn avif_stages_keep_corrupt_limit_and_io_contracts() {
        use crate::avif_decoder::{Error, Stage};
        for stage in [Stage::Parse, Stage::Decode, Stage::Conversion] {
            assert!(matches!(
                avif_image_error(Error::local(stage, "test")),
                image::ImageError::Decoding(_)
            ));
        }
        for stage in [Stage::Dimensions, Stage::Budget] {
            assert!(matches!(
                avif_image_error(Error::local(stage, "test")),
                image::ImageError::Limits(_)
            ));
        }
        assert!(matches!(
            avif_image_error(Error::local(Stage::Read, "test")),
            image::ImageError::IoError(_)
        ));
    }
}

#[cfg(test)]
mod editor_tests {
    use super::*;
    use std::cell::RefCell;
    struct EditorBackend<'a> {
        calls: &'a RefCell<Vec<&'static str>>,
        editor_ok: bool,
        wic_ok: bool,
        cancel: &'a AtomicBool,
        cancel_at: Option<&'static str>,
        limit: bool,
    }
    impl Backend for EditorBackend<'_> {
        fn avif(
            &self,
            _: Source<'_>,
            _: Workload,
            _: Option<u64>,
        ) -> Result<image::DynamicImage, crate::avif_decoder::Error> {
            panic!("wrong builtin")
        }
        fn editor(
            &self,
            _: Source<'_>,
            _: Workload,
            _: Option<u64>,
            _: Option<&AtomicBool>,
        ) -> Result<editor_file::Raster, EditorError> {
            self.calls.borrow_mut().push("editor");
            if self.cancel_at == Some("editor") {
                self.cancel.store(true, Ordering::Relaxed);
            }
            if self.limit {
                return Err(EditorError::TooLarge);
            }
            if self.editor_ok {
                Ok(editor_file::Raster {
                    image: image::DynamicImage::new_rgba8(1, 1),
                    preview: None,
                })
            } else {
                Err(EditorError::NoComposite)
            }
        }
        fn wic(
            &self,
            _: Source<'_>,
            _: Option<u64>,
            _: Option<&AtomicBool>,
        ) -> Option<image::DynamicImage> {
            self.calls.borrow_mut().push("wic");
            if self.cancel_at == Some("wic") {
                self.cancel.store(true, Ordering::Relaxed);
            }
            self.wic_ok.then(|| image::DynamicImage::new_rgba8(1, 1))
        }
    }
    #[test]
    fn editor_fallback_order_and_cancellation() {
        for (editor_ok, wic_ok, susie_ok, cancel_at, limit, expected) in [
            (true, false, false, None, false, vec!["editor"]),
            (false, true, false, None, false, vec!["editor", "wic"]),
            (
                false,
                false,
                true,
                None,
                false,
                vec!["editor", "wic", "susie"],
            ),
            (
                false,
                false,
                false,
                None,
                false,
                vec!["editor", "wic", "susie", "preview"],
            ),
            (false, false, false, Some("editor"), false, vec!["editor"]),
            (
                false,
                false,
                false,
                Some("wic"),
                false,
                vec!["editor", "wic"],
            ),
            (
                false,
                false,
                false,
                Some("susie"),
                false,
                vec!["editor", "wic", "susie"],
            ),
            (false, true, false, None, true, vec!["editor", "wic"]),
            (
                false,
                false,
                false,
                None,
                true,
                vec!["editor", "wic", "preview"],
            ),
        ] {
            let calls = RefCell::new(Vec::new());
            let cancel = AtomicBool::new(false);
            let backend = EditorBackend {
                calls: &calls,
                editor_ok,
                wic_ok,
                cancel: &cancel,
                cancel_at,
                limit,
            };
            let source = Source::Bytes {
                bytes: b"",
                hint: "page.psd",
            };
            let result = primary_with_backend(
                source,
                Workload::Background,
                limit.then_some(4),
                Some(&cancel),
                || panic!("image crate must not run"),
                &backend,
            );
            let result = if limit {
                result.or_else(|error| {
                    preview_after_failure_with(source, Some(&cancel), error, || {
                        calls.borrow_mut().push("preview");
                        Err(EditorError::NoComposite)
                    })
                })
            } else {
                after_primary(result, Some(&cancel), || {
                    susie_then_preview(
                        || cancelled(Some(&cancel)),
                        || {
                            calls.borrow_mut().push("susie");
                            if cancel_at == Some("susie") {
                                cancel.store(true, Ordering::Relaxed);
                            }
                            if susie_ok {
                                Ok(image::DynamicImage::new_rgba8(1, 1))
                            } else {
                                Err(io::Error::other("failed"))
                            }
                        },
                        |_| {
                            calls.borrow_mut().push("preview");
                            Ok(editor_raster(editor_file::Raster {
                                image: image::DynamicImage::new_rgba8(1, 1),
                                preview: Some(EmbeddedPreview { original: None }),
                            }))
                        },
                    )
                })
            };
            if limit && !wic_ok {
                assert!(matches!(result, Err(image::ImageError::Limits(_))));
            }
            assert_eq!(*calls.borrow(), expected);
        }
    }
    #[test]
    fn editor_budget_preview_after_limits() {
        let calls = RefCell::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let backend = EditorBackend {
            calls: &calls,
            editor_ok: false,
            wic_ok: false,
            cancel: &cancel,
            cancel_at: None,
            limit: true,
        };
        let source = Source::Bytes {
            bytes: b"",
            hint: "page.psd",
        };
        let result = primary_with_backend(
            source,
            Workload::Background,
            Some(4),
            Some(&cancel),
            || panic!("editor dispatch"),
            &backend,
        );
        let decoded = result
            .or_else(|error| {
                preview_after_failure_with(source, Some(&cancel), error, || {
                    calls.borrow_mut().push("preview");
                    Ok(editor_file::Raster {
                        image: image::DynamicImage::new_rgba8(1, 1),
                        preview: Some(EmbeddedPreview { original: None }),
                    })
                })
            })
            .unwrap();
        assert!(decoded.preview.is_some());
        assert_eq!(*calls.borrow(), ["editor", "wic", "preview"]);
        cancel.store(true, Ordering::Relaxed);
        assert!(
            matches!(preview_after_failure_with(source,Some(&cancel),editor_image_error(EditorError::TooLarge),||panic!("cancelled")),Err(image::ImageError::IoError(e)) if e.kind()==io::ErrorKind::Interrupted)
        );
    }
    #[test]
    fn editor_verified_handle_metadata_prefix_and_cancel() {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let path = dir.path().join("metadata.psd");
        let data = vec![7; 1024 * 1024 + 1];
        std::fs::write(&path, &data).unwrap();
        let file = OpenedFile::new(std::fs::File::open(&path).unwrap());
        assert_eq!(file.metadata_bytes(None).unwrap(), data[..1024 * 1024]);
        assert!(file.bytes.get().is_none());
        let cancel = AtomicBool::new(true);
        assert_eq!(
            file.bytes(Some(&cancel)).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(
            file.metadata_bytes(Some(&cancel)).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(file.bytes(None).unwrap(), data);
    }
    #[test]
    fn editor_verified_handle_and_source_preservation() {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        for (ext, bytes) in crate::editor_file::tests::fixture_cases() {
            let path = dir.path().join(format!("fixture.{ext}"));
            std::fs::write(&path, &bytes).unwrap();
            let before = std::fs::metadata(&path).unwrap().modified().unwrap();
            let out = primary(Source::Path(&path), Workload::Display, None, None, || {
                panic!("editor dispatch")
            })
            .unwrap();
            assert_eq!(out.image.into_rgba8().into_raw(), [12, 34, 56, 255]);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            assert_eq!(
                std::fs::metadata(&path).unwrap().modified().unwrap(),
                before
            );
        }
        let path = dir.path().join("original.psd");
        let bytes = crate::editor_file::tests::psd_fixture();
        std::fs::write(&path, &bytes).unwrap();
        let original_mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        let decoded = primary(Source::Path(&path), Workload::Display, None, None, || {
            panic!("editor dispatch")
        })
        .unwrap();
        assert_eq!(decoded.orientation, Orientation::Applied);
        assert_eq!(decoded.image.into_rgba8().into_raw(), [12, 34, 56, 255]);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            original_mtime
        );
        let file = OpenedFile::new(std::fs::File::open(&path).unwrap());
        let unrelated = dir.path().join("unrelated.psd");
        std::fs::write(&unrelated, b"not the verified file").unwrap();
        let source = Source::Handle {
            file: &file,
            hint: unrelated.to_str().unwrap(),
        };
        assert_eq!(
            builtin_dimensions(source, Workload::Display, None)
                .unwrap()
                .unwrap(),
            (1, 1)
        );
        let decoded = primary(source, Workload::Display, None, None, || {
            panic!("editor dispatch")
        })
        .unwrap();
        assert_eq!(decoded.image.into_rgba8().into_raw(), [12, 34, 56, 255]);
        assert_eq!(file.bytes(None).unwrap(), bytes);
        assert_eq!(std::fs::read(&unrelated).unwrap(), b"not the verified file");
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            original_mtime
        );
    }
}
