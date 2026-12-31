//! One owner for the decode order: builtin -> WIC -> Susie -> embedded picture.
//! `chain` alone checks cancellation between steps and holds the memory permit of
//! an editor picture. Callers only choose whether Susie runs and pass their flags.
use crate::avif_decoder::Workload;
pub use crate::editor_file::EmbeddedPreview;
use crate::editor_file::{self, Error as EditorError};
use crate::stats::DecodeSource;
use std::io::{self, BufReader, Cursor, Read, Seek};
use std::path::Path;

/// A read-only handle whose identity is already established by the caller.
/// The chain owns the fallback byte snapshot.
pub struct OpenedFile {
    file: std::fs::File,
    input_cap: u64,
}
impl OpenedFile {
    pub fn new(file: std::fs::File, input_cap: u64) -> Self {
        Self { file, input_cap }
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
    pub(crate) fn bytes(&self, cancel: Option<&AtomicBool>) -> io::Result<Vec<u8>> {
        if cancelled(cancel) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let mut file = &self.file;
        if file.metadata()?.len() > self.input_cap {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "encoded source exceeds input cap",
            ));
        }
        file.rewind()?;
        read_bytes(
            &mut file,
            Some(usize::try_from(self.input_cap).unwrap_or(usize::MAX)),
            cancel,
        )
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

    fn input_len(&self) -> u64 {
        match self {
            Self::Bytes { bytes, .. } => bytes.len() as u64,
            Self::Handle { file, .. } => file.file.metadata().map(|m| m.len()).unwrap_or(0),
            Self::Path(path) => std::fs::metadata(path).map(|m| m.len()).unwrap_or(0),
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
            Ok(bytes) => {
                owned = bytes;
                &owned
            }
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
            Source::Handle { file, .. } => match file.metadata_bytes(None) {
                Ok(bytes) => {
                    crate::thumb_loader::apply_exif_orientation_from_bytes(self.image, &bytes)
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
        budget: Option<u64>,
        ticket: &mut editor_file::Ticket<'_>,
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
    ) -> io::Result<Option<image::DynamicImage>>;
    fn susie(&self, source: Source<'_>, step: &SusieStep) -> io::Result<image::DynamicImage> {
        match source {
            Source::Path(path) => {
                crate::susie_loader::decode_file(path, step.priority, step.cancel.clone())
            }
            Source::Bytes { bytes, hint } => {
                crate::susie_loader::decode_bytes(hint, bytes, step.priority, step.cancel.clone())
            }
            Source::Handle { .. } => unreachable!("chain materializes verified handle"),
        }
    }
    fn preview(
        &self,
        source: Source<'_>,
        budget: Option<u64>,
        ticket: &mut editor_file::Ticket<'_>,
    ) -> Result<editor_file::Raster, EditorError> {
        editor_decode(source, budget, ticket, true)
    }
}
pub(crate) struct System;
impl Backend for System {
    fn editor(
        &self,
        source: Source<'_>,
        budget: Option<u64>,
        ticket: &mut editor_file::Ticket<'_>,
    ) -> Result<editor_file::Raster, EditorError> {
        editor_decode(source, budget, ticket, false)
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
                &file.bytes(None).map_err(|e| {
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
    ) -> io::Result<Option<image::DynamicImage>> {
        Ok(match (source, budget) {
            (Source::Handle { .. }, _) => unreachable!("chain materializes verified handle"),
            (Source::Path(path), Some(budget)) if source.is_editor() => {
                let bytes = read_bytes(
                    &mut std::fs::File::open(path)?,
                    Some(512 * 1024 * 1024),
                    cancel,
                )?;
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
        })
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
    budget: Option<u64>,
    ticket: &mut editor_file::Ticket<'_>,
    preview: bool,
) -> Result<editor_file::Raster, EditorError> {
    let start = std::time::Instant::now();
    let limits = editor_file::Limits::new(budget);
    let result = source.with_reader(|mut reader| {
        if preview {
            editor_file::embedded_preview(&mut reader, source.extension(), limits, ticket)
        } else {
            editor_file::decode(&mut reader, source.extension(), limits, ticket)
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
pub struct SusieStep {
    pub priority: bool,
    pub cancel: Option<Arc<AtomicBool>>,
}
#[derive(Debug)]
pub(crate) enum ChainError {
    Cancelled,
    Failed {
        primary: image::ImageError,
        susie: Option<io::Error>,
    },
}
impl ChainError {
    pub(crate) fn into_image_error(self) -> image::ImageError {
        match self {
            Self::Cancelled => cancel_error(),
            Self::Failed { primary, .. } => primary,
        }
    }
}
pub(crate) struct ChainOutput {
    pub decoded: Decoded,
    pub primary_failure: Option<image::ImageError>,
}
fn interrupted(e: &image::ImageError) -> bool {
    matches!(e,image::ImageError::IoError(e) if e.kind()==io::ErrorKind::Interrupted)
}
pub(crate) fn chain(
    source: Source<'_>,
    workload: Workload,
    budget: Option<u64>,
    cancel: Option<&AtomicBool>,
    susie: Option<SusieStep>,
    native: impl FnOnce() -> image::ImageResult<image::DynamicImage>,
    backend: &impl Backend,
) -> Result<ChainOutput, ChainError> {
    let editor = source.is_editor();
    let avif = source.is_avif();
    let check = || {
        if cancelled(cancel) {
            Err(ChainError::Cancelled)
        } else {
            Ok(())
        }
    };
    let success = |decoded| {
        Ok(ChainOutput {
            decoded,
            primary_failure: None,
        })
    };
    check()?;
    let mut ticket = editor_file::Ticket::new(workload, cancel);
    let primary = if editor {
        backend
            .editor(source, budget, &mut ticket)
            .map(editor_raster)
            .map_err(editor_image_error)
    } else if avif {
        backend
            .avif(source, workload, budget)
            .map(|image| Decoded {
                image,
                orientation: Orientation::Applied,
                decoder: DecodeSource::Libavif,
                preview: None,
            })
            .map_err(avif_image_error)
    } else {
        native().map(|image| Decoded::legacy(image, DecodeSource::Native))
    };
    check()?;
    let mut primary = match primary {
        Ok(decoded) => return success(decoded),
        Err(e) => e,
    };
    if editor && interrupted(&primary) {
        return Err(ChainError::Cancelled);
    }
    if budget.is_some()
        && !avif
        && !editor
        && !matches!(
            &primary,
            image::ImageError::Unsupported(_) | image::ImageError::IoError(_)
        )
    {
        return Err(ChainError::Failed {
            primary,
            susie: None,
        });
    }
    let mut susie_error = None;
    let input_len = if editor { source.input_len() } else { 0 };
    let over_cap = matches!(source,Source::Handle{file,..} if input_len>file.input_cap);
    if editor && !over_cap {
        ticket
            .ensure([0, 0], input_len)
            .map_err(|_| ChainError::Cancelled)?;
    }
    check()?;
    // Both fallback codecs borrow the same snapshot. Its lifetime ends before preview.
    {
        let snapshot = match source {
            Source::Handle { .. } if over_cap => None,
            Source::Handle { file, .. } => match file.bytes(cancel) {
                Ok(bytes) => Some(bytes),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                    return Err(ChainError::Cancelled);
                }
                Err(_) => None,
            },
            _ => None,
        };
        let fallback_source = match source {
            Source::Handle { hint, .. } => snapshot
                .as_deref()
                .map(|bytes| Source::Bytes { bytes, hint }),
            _ => Some(source),
        };
        if let Some(fallback_source) = fallback_source {
            check()?;
            let started = std::time::Instant::now();
            let wic = backend.wic(fallback_source, budget, cancel);
            record_backend("WIC", started, wic.as_ref().is_ok_and(Option::is_some));
            check()?;
            if matches!(&wic,Err(e) if editor && e.kind()==io::ErrorKind::Interrupted) {
                return Err(ChainError::Cancelled);
            }
            if let Ok(Some(image)) = wic {
                return success(Decoded {
                    image,
                    decoder: DecodeSource::Wic,
                    preview: None,
                    orientation: if budget.is_some() {
                        Orientation::Applied
                    } else {
                        Orientation::NeedsExif
                    },
                });
            }
            if let Some(step) = susie.as_ref() {
                // Other formats keep their rule: only the outer flag discards a result.
                if editor && cancelled(step.cancel.as_deref()) {
                    return Err(ChainError::Cancelled);
                }
                let started = std::time::Instant::now();
                let result = backend.susie(fallback_source, step);
                record_backend("Susie", started, result.is_ok());
                check()?;
                if editor && cancelled(step.cancel.as_deref()) {
                    return Err(ChainError::Cancelled);
                }
                match result {
                    Ok(image) => {
                        return Ok(ChainOutput {
                            decoded: Decoded::legacy(image, DecodeSource::Susie),
                            primary_failure: Some(primary),
                        });
                    }
                    Err(e) if editor && e.kind() == io::ErrorKind::Interrupted => {
                        return Err(ChainError::Cancelled);
                    }
                    Err(e) => susie_error = Some(e),
                }
            }
        }
    }
    check()?;
    if editor {
        if susie
            .as_ref()
            .is_some_and(|step| cancelled(step.cancel.as_deref()))
        {
            return Err(ChainError::Cancelled);
        }
        ticket.cancel = cancel.or(susie.as_ref().and_then(|step| step.cancel.as_deref()));
        let preview = backend.preview(source, budget, &mut ticket);
        check()?;
        if susie
            .as_ref()
            .is_some_and(|step| cancelled(step.cancel.as_deref()))
        {
            return Err(ChainError::Cancelled);
        }
        match preview.map_err(editor_image_error) {
            Ok(raster) => {
                return Ok(ChainOutput {
                    decoded: editor_raster(raster),
                    primary_failure: susie.as_ref().map(|_| primary),
                });
            }
            Err(e) if interrupted(&e) => return Err(ChainError::Cancelled),
            Err(e @ image::ImageError::Limits(_)) if susie.is_none() => primary = e,
            Err(_) => {}
        }
    }
    Err(ChainError::Failed {
        primary,
        susie: susie_error,
    })
}
/// The public custom-native entry point also executes the entire chain.
pub fn decode_with_native(
    source: Source<'_>,
    workload: Workload,
    budget: Option<u64>,
    cancel: Option<&AtomicBool>,
    susie: Option<SusieStep>,
    native: impl FnOnce() -> image::ImageResult<image::DynamicImage>,
) -> image::ImageResult<Decoded> {
    chain(source, workload, budget, cancel, susie, native, &System)
        .map(|out| out.decoded)
        .map_err(ChainError::into_image_error)
}
/// Susie-only extension fast path.
pub fn susie(
    source: Source<'_>,
    priority: bool,
    cancel: Option<Arc<AtomicBool>>,
) -> io::Result<Decoded> {
    let started = std::time::Instant::now();
    let result = System.susie(source, &SusieStep { priority, cancel });
    record_backend("Susie", started, result.is_ok());
    result.map(|image| Decoded::legacy(image, DecodeSource::Susie))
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
    decode_with_native(
        source,
        workload,
        None,
        cancel.map(Arc::as_ref),
        Some(SusieStep {
            priority,
            cancel: susie_cancel,
        }),
        || match source {
            Source::Path(path) => image::open(path),
            Source::Bytes { bytes, .. } => image::load_from_memory(bytes),
            Source::Handle { file, .. } => {
                image::load_from_memory(&file.bytes(cancel.map(Arc::as_ref))?)
            }
        },
    )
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
            _: Option<u64>,
            _: &mut editor_file::Ticket<'_>,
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
        ) -> io::Result<Option<image::DynamicImage>> {
            self.wic_calls.fetch_add(1, Ordering::Relaxed);
            Ok(None)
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
            let result = chain(
                Source::Bytes {
                    bytes: b"",
                    hint: "page.avif",
                },
                Workload::Background,
                None,
                Some(&cancel),
                None,
                || panic!("image crate must not handle AVIF"),
                &backend,
            );
            assert!(matches!(result, Err(ChainError::Cancelled)));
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
        let decoded = decode_with_native(source, Workload::Background, None, None, None, || {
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
        calls: RefCell<Vec<&'static str>>,
        cancel: &'a AtomicBool,
        cancel_at: Option<&'static str>,
        success_at: Option<&'static str>,
        large: bool,
        limit: bool,
        observed: RefCell<Vec<Vec<u8>>>,
        replace_path: Option<&'a Path>,
    }
    impl EditorBackend<'_> {
        fn step(&self, name: &'static str) -> bool {
            self.calls.borrow_mut().push(name);
            if self.cancel_at == Some(name) {
                self.cancel.store(true, Ordering::Relaxed);
            }
            self.success_at == Some(name)
        }
        fn raster() -> editor_file::Raster {
            editor_file::Raster {
                image: image::DynamicImage::new_rgba8(1, 1),
                preview: Some(EmbeddedPreview { original: None }),
            }
        }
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
            _: Option<u64>,
            ticket: &mut editor_file::Ticket<'_>,
        ) -> Result<editor_file::Raster, EditorError> {
            if self.large {
                ticket.ensure([8000, 8000], 0)?;
            }
            if self.step("editor") {
                Ok(Self::raster())
            } else if self.limit {
                Err(EditorError::TooLarge)
            } else {
                Err(EditorError::NoComposite)
            }
        }
        fn wic(
            &self,
            source: Source<'_>,
            _: Option<u64>,
            _: Option<&AtomicBool>,
        ) -> io::Result<Option<image::DynamicImage>> {
            if let Source::Bytes { bytes, .. } = source {
                self.observed.borrow_mut().push(bytes.to_vec());
            }
            if let Some(path) = self.replace_path {
                std::fs::write(path, b"changed").unwrap();
            }
            let hit = self.step("wic");
            if self.cancel_at == Some("wic-interrupted") {
                return Err(io::ErrorKind::Interrupted.into());
            }
            Ok(hit.then(|| Self::raster().image))
        }
        fn susie(&self, source: Source<'_>, _: &SusieStep) -> io::Result<image::DynamicImage> {
            if let Source::Bytes { bytes, .. } = source {
                self.observed.borrow_mut().push(bytes.to_vec());
            }
            if self.step("susie") {
                Ok(Self::raster().image)
            } else if self.cancel_at == Some("interrupted") {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Err(io::Error::other("miss"))
            }
        }
        fn preview(
            &self,
            _: Source<'_>,
            _: Option<u64>,
            ticket: &mut editor_file::Ticket<'_>,
        ) -> Result<editor_file::Raster, EditorError> {
            if self.large {
                ticket.ensure([8000, 8000], 0)?;
            }
            if self.step("preview") {
                Ok(Self::raster())
            } else {
                Err(EditorError::NoComposite)
            }
        }
    }
    fn fake(cancel: &AtomicBool) -> EditorBackend<'_> {
        EditorBackend {
            calls: RefCell::new(Vec::new()),
            cancel,
            cancel_at: None,
            success_at: None,
            large: false,
            limit: false,
            observed: RefCell::new(Vec::new()),
            replace_path: None,
        }
    }
    fn run(
        source: Source<'_>,
        workload: Workload,
        budget: Option<u64>,
        susie: bool,
        backend: &EditorBackend<'_>,
    ) -> Result<ChainOutput, ChainError> {
        chain(
            source,
            workload,
            budget,
            Some(backend.cancel),
            susie.then_some(SusieStep {
                priority: false,
                cancel: None,
            }),
            || panic!("editor dispatch"),
            backend,
        )
    }
    const TINY: Source<'static> = Source::Bytes {
        bytes: b"x",
        hint: "page.psd",
    };
    #[test]
    fn editor_chain_order_and_cancellation() {
        for budget in [None, Some(4)] {
            for susie in [false, true] {
                let steps = if susie {
                    vec!["editor", "wic", "susie", "preview"]
                } else {
                    vec!["editor", "wic", "preview"]
                };
                for (i, &step) in steps.iter().enumerate() {
                    for cancel_in_step in [false, true] {
                        let cancel = AtomicBool::new(false);
                        let mut backend = fake(&cancel);
                        backend.limit = budget.is_some();
                        if cancel_in_step {
                            backend.cancel_at = Some(step);
                        } else {
                            backend.success_at = Some(step);
                        }
                        let result = run(TINY, Workload::Background, budget, susie, &backend);
                        if cancel_in_step {
                            assert!(matches!(result, Err(ChainError::Cancelled)));
                        } else {
                            assert!(result.is_ok());
                        }
                        assert_eq!(&*backend.calls.borrow(), &steps[..=i]);
                    }
                }
                let cancel = AtomicBool::new(false);
                let mut backend = fake(&cancel);
                backend.limit = true;
                assert!(matches!(
                    run(TINY, Workload::Background, budget, susie, &backend),
                    Err(ChainError::Failed {
                        primary: image::ImageError::Limits(_),
                        ..
                    })
                ));
                assert_eq!(*backend.calls.borrow(), steps);
            }
        }
    }
    #[test]
    fn editor_chain_interrupted_susie_skips_preview() {
        let cancel = AtomicBool::new(false);
        let mut backend = fake(&cancel);
        backend.cancel_at = Some("interrupted");
        assert!(matches!(
            run(TINY, Workload::Background, None, true, &backend),
            Err(ChainError::Cancelled)
        ));
        assert_eq!(*backend.calls.borrow(), ["editor", "wic", "susie"]);
        assert!(!cancel.load(Ordering::Relaxed));
        let mut backend = fake(&cancel);
        backend.cancel_at = Some("wic-interrupted");
        assert!(matches!(
            run(TINY, Workload::Background, None, true, &backend),
            Err(ChainError::Cancelled)
        ));
        assert_eq!(*backend.calls.borrow(), ["editor", "wic"]);
    }
    #[test]
    fn editor_chain_single_permit_released() {
        for workload in [
            Workload::Background,
            Workload::FullscreenPrefetch,
            Workload::Display,
        ] {
            for (success_at, cancel_at) in [
                (Some("preview"), None),
                (None, None),
                (None, Some("preview")),
            ] {
                let cancel = AtomicBool::new(false);
                let mut backend = fake(&cancel);
                backend.large = true;
                backend.success_at = success_at;
                backend.cancel_at = cancel_at;
                let before = editor_file::test_acquisitions();
                let held = editor_file::test_held();
                let result = run(TINY, workload, None, true, &backend);
                assert_eq!(result.is_ok(), success_at.is_some());
                assert_eq!(
                    *backend.calls.borrow(),
                    ["editor", "wic", "susie", "preview"]
                );
                assert_eq!(
                    editor_file::test_acquisitions() - before,
                    usize::from(matches!(workload, Workload::Background))
                );
                assert_eq!(editor_file::test_held(), held);
            }
        }
    }
    #[test]
    fn editor_chain_preserves_non_editor_budget_and_order() {
        let cancel = AtomicBool::new(false);
        let source = Source::Bytes {
            bytes: b"x",
            hint: "page.png",
        };
        for budget in [None, Some(4)] {
            let mut backend = fake(&cancel);
            backend.success_at = Some("susie");
            let result = chain(
                source,
                Workload::Background,
                budget,
                Some(&cancel),
                Some(SusieStep {
                    priority: false,
                    cancel: None,
                }),
                || Err(editor_image_error(EditorError::TooLarge)),
                &backend,
            );
            if budget.is_some() {
                assert!(matches!(
                    result,
                    Err(ChainError::Failed {
                        primary: image::ImageError::Limits(_),
                        susie: None
                    })
                ));
                assert!(backend.calls.borrow().is_empty());
            } else {
                assert!(result.is_ok());
                assert_eq!(*backend.calls.borrow(), ["wic", "susie"]);
            }
        }
    }
    #[test]
    fn editor_chain_keeps_non_editor_interrupt_and_susie_flag_rules() {
        // An interrupted builtin read still reaches Susie, and a raised Susie flag
        // alone does not discard a finished picture. Both predate editor files.
        let cancel = AtomicBool::new(false);
        let mut backend = fake(&cancel);
        backend.success_at = Some("susie");
        let result = chain(
            Source::Bytes {
                bytes: b"x",
                hint: "page.png",
            },
            Workload::Background,
            None,
            Some(&cancel),
            Some(SusieStep {
                priority: false,
                cancel: Some(Arc::new(AtomicBool::new(true))),
            }),
            || Err(cancel_error()),
            &backend,
        );
        assert!(result.is_ok());
        assert_eq!(*backend.calls.borrow(), ["wic", "susie"]);
    }
    #[test]
    fn editor_chain_handle_snapshot_and_cap() {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let path = dir.path().join("page.psd");
        std::fs::write(&path, b"first").unwrap();
        let file = OpenedFile::new(std::fs::File::open(&path).unwrap(), 5);
        let source = Source::Handle {
            file: &file,
            hint: "page.psd",
        };
        let cancel = AtomicBool::new(false);
        let mut backend = fake(&cancel);
        backend.replace_path = Some(&path);
        backend.success_at = Some("preview");
        assert!(run(source, Workload::Background, None, true, &backend).is_ok());
        assert_eq!(
            *backend.observed.borrow(),
            [b"first".to_vec(), b"first".to_vec()]
        );
        assert_eq!(
            *backend.calls.borrow(),
            ["editor", "wic", "susie", "preview"]
        );
        assert!(file.bytes(None).is_err());
        assert!(read_bytes(&mut Cursor::new(b"changed"), Some(5), None).is_err());
        let backend = fake(&cancel);
        assert!(run(source, Workload::Background, None, true, &backend).is_err());
        assert_eq!(*backend.calls.borrow(), ["editor", "preview"]);
        assert!(backend.observed.borrow().is_empty());
    }
    #[test]
    fn editor_verified_handle_metadata_prefix_and_cancel() {
        let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap();
        let path = dir.path().join("metadata.psd");
        let data = vec![7; 1024 * 1024 + 1];
        std::fs::write(&path, &data).unwrap();
        let file = OpenedFile::new(std::fs::File::open(&path).unwrap(), u64::from(u32::MAX));
        assert_eq!(file.metadata_bytes(None).unwrap(), data[..1024 * 1024]);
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
            let out = decode_with_native(
                Source::Path(&path),
                Workload::Display,
                None,
                None,
                None,
                || panic!("editor dispatch"),
            )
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
        let decoded = decode_with_native(
            Source::Path(&path),
            Workload::Display,
            None,
            None,
            None,
            || panic!("editor dispatch"),
        )
        .unwrap();
        assert_eq!(decoded.orientation, Orientation::Applied);
        assert_eq!(decoded.image.into_rgba8().into_raw(), [12, 34, 56, 255]);
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            original_mtime
        );
        let file = OpenedFile::new(std::fs::File::open(&path).unwrap(), u64::from(u32::MAX));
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
        let decoded = decode_with_native(source, Workload::Display, None, None, None, || {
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
