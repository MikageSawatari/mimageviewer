//! Read-only composite extraction. Every reader is positioned at the start on entry.
mod clip;
#[cfg(feature = "dev-tools")]
pub mod inspect;
mod psd;
mod zip_based;

use crate::avif_decoder::Workload;
use image::{DynamicImage, ImageDecoder};
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::{
    Condvar, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

pub const MAX_OUTPUT_BYTES: u64 = 512 * 1024 * 1024;
const MAX_PNG_EDGE: u32 = 32768;
const LARGE_PIXELS: u64 = 32_000_000;
const LARGE_INPUT_BYTES: u64 = 64 * 1024 * 1024;
const BACKGROUND_PERMITS: usize = 2;

#[derive(Debug)]
pub enum Error {
    Read(io::Error),
    NotFormat,
    NoComposite,
    UnsupportedMode,
    TooLarge,
    Corrupt,
    Cancelled,
    // Internal signal: rerun CMYK conversion without the rejected ICC.
    IccTransform,
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "editor decode: {:?}", self)
    }
}
impl std::error::Error for Error {}
impl Error {
    pub(crate) fn stage(&self) -> &'static str {
        match self {
            Self::Read(_) => "read",
            Self::NotFormat => "format",
            Self::NoComposite => "composite",
            Self::UnsupportedMode => "mode",
            Self::TooLarge => "limits",
            Self::Corrupt => "corrupt",
            Self::Cancelled => "cancelled",
            Self::IccTransform => "icc",
        }
    }
}
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        if error.kind() == io::ErrorKind::UnexpectedEof
            || matches!(
                error.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::InvalidInput
            )
        {
            Self::Corrupt
        } else {
            Self::Read(error)
        }
    }
}
impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Corrupt
    }
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy)]
pub struct Limits {
    output_bytes: u64,
}
impl Limits {
    pub fn new(budget: Option<u64>) -> Self {
        Self {
            output_bytes: budget.unwrap_or(MAX_OUTPUT_BYTES).min(MAX_OUTPUT_BYTES),
        }
    }
    fn size(self, dims: [u32; 2], edge: u32) -> Result<usize> {
        let [w, h] = dims;
        if w == 0 || h == 0 {
            return Err(Error::Corrupt);
        }
        let bytes = u64::from(w)
            .checked_mul(u64::from(h))
            .and_then(|n| n.checked_mul(4))
            .ok_or(Error::TooLarge)?;
        if w > edge || h > edge || bytes > self.output_bytes.min(MAX_OUTPUT_BYTES) {
            return Err(Error::TooLarge);
        }
        usize::try_from(bytes).map_err(|_| Error::TooLarge)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmbeddedPreview {
    pub original: Option<[u32; 2]>,
}
pub struct Raster {
    pub image: DynamicImage,
    pub preview: Option<EmbeddedPreview>,
}
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    pub dimensions: [u32; 2],
}

pub fn plan(
    reader: &mut (impl Read + Seek),
    ext: &str,
    limits: Limits,
    workload: Workload,
    cancel: Option<&AtomicBool>,
) -> Result<Plan> {
    checkpoint(cancel)?;
    reader.rewind()?;
    let dimensions = match ext.to_ascii_lowercase().as_str() {
        "psd" | "psb" => psd::plan(reader, limits, cancel)?,
        "clip" => clip::plan(reader, limits, &mut Ticket::new(workload, cancel))?,
        "kra" | "ora" => zip_based::plan(reader, limits, cancel)?,
        _ => return Err(Error::NotFormat),
    };
    Ok(Plan { dimensions })
}
pub(crate) fn decode(
    reader: &mut (impl Read + Seek),
    ext: &str,
    limits: Limits,
    ticket: &mut Ticket<'_>,
) -> Result<Raster> {
    checkpoint(ticket.cancel)?;
    reader.rewind()?;
    match ext.to_ascii_lowercase().as_str() {
        "psd" | "psb" => psd::decode(reader, limits, ticket),
        "clip" => clip::decode(reader, limits, ticket),
        "kra" | "ora" => zip_based::decode(reader, limits, ticket),
        _ => Err(Error::NotFormat),
    }
}
pub(crate) fn embedded_preview(
    reader: &mut (impl Read + Seek),
    ext: &str,
    limits: Limits,
    ticket: &mut Ticket<'_>,
) -> Result<Raster> {
    checkpoint(ticket.cancel)?;
    reader.rewind()?;
    match ext.to_ascii_lowercase().as_str() {
        "psd" | "psb" => psd::preview(reader, limits, ticket),
        "kra" | "ora" => {
            zip_based::preview(reader, ext.eq_ignore_ascii_case("kra"), limits, ticket)
        }
        _ => Err(Error::NoComposite),
    }
}
fn checkpoint(cancel: Option<&AtomicBool>) -> Result<()> {
    if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
struct Gate {
    count: Mutex<usize>,
    ready: Condvar,
}
static GATE: Gate = Gate {
    count: Mutex::new(0),
    ready: Condvar::new(),
};
pub(crate) struct Permit<'a>(&'a Gate);
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut count = self.0.count.lock().unwrap_or_else(|e| e.into_inner());
        *count -= 1;
        #[cfg(test)]
        TEST_HELD.with(|n| n.set(n.get() - 1));
        self.0.ready.notify_one();
    }
}
impl Gate {
    fn acquire(
        &self,
        dims: [u32; 2],
        input_bytes: u64,
        workload: Workload,
        cancel: Option<&AtomicBool>,
    ) -> Result<Option<Permit<'_>>> {
        checkpoint(cancel)?;
        let threshold = LARGE_INPUT_BYTES;
        #[cfg(test)]
        let threshold = TEST_INPUT_THRESHOLD.with(|slot| slot.get().unwrap_or(threshold));
        if !matches!(workload, Workload::Background)
            || (u64::from(dims[0]) * u64::from(dims[1]) <= LARGE_PIXELS && input_bytes <= threshold)
        {
            return Ok(None);
        }
        let mut count = self.count.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            checkpoint(cancel)?;
            if *count < BACKGROUND_PERMITS {
                *count += 1;
                #[cfg(test)]
                {
                    TEST_ACQUISITIONS.with(|count| count.set(count.get() + 1));
                    TEST_HELD.with(|n| n.set(n.get() + 1));
                }
                return Ok(Some(Permit(self)));
            }
            count = self
                .ready
                .wait_timeout(count, Duration::from_millis(20))
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}
#[cfg(test)]
thread_local! {
    static TEST_HELD:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
    static TEST_INPUT_THRESHOLD:std::cell::Cell<Option<u64>>=const{std::cell::Cell::new(None)};
    static TEST_ACQUISITIONS:std::cell::Cell<usize>=const{std::cell::Cell::new(0)};
}
pub(crate) struct Ticket<'a> {
    workload: Workload,
    pub(crate) cancel: Option<&'a AtomicBool>,
    held: Option<Permit<'static>>,
}
impl<'a> Ticket<'a> {
    pub(crate) fn new(workload: Workload, cancel: Option<&'a AtomicBool>) -> Self {
        Self {
            workload,
            cancel,
            held: None,
        }
    }
    pub(crate) fn ensure(&mut self, dims: [u32; 2], input_bytes: u64) -> Result<()> {
        if self.held.is_none() {
            self.held = GATE.acquire(dims, input_bytes, self.workload, self.cancel)?;
        }
        Ok(())
    }
}
#[cfg(test)]
pub(crate) fn test_acquisitions() -> usize {
    TEST_ACQUISITIONS.with(|n| n.get())
}
#[cfg(test)]
pub(crate) fn test_held() -> usize {
    TEST_HELD.with(|n| n.get())
}
fn read_chunks(r: &mut impl Read, bytes: &mut [u8], cancel: Option<&AtomicBool>) -> Result<()> {
    for chunk in bytes.chunks_mut(64 * 1024) {
        checkpoint(cancel)?;
        r.read_exact(chunk)?;
    }
    checkpoint(cancel)
}
fn buffer(size: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| Error::TooLarge)?;
    bytes.resize(size, 0);
    Ok(bytes)
}
fn read_array<const N: usize>(r: &mut impl Read) -> Result<[u8; N]> {
    let mut bytes = [0; N];
    r.read_exact(&mut bytes)?;
    Ok(bytes)
}
fn be16(r: &mut impl Read) -> Result<u16> {
    Ok(u16::from_be_bytes(read_array(r)?))
}
fn be32(r: &mut impl Read) -> Result<u32> {
    Ok(u32::from_be_bytes(read_array(r)?))
}
fn be64(r: &mut impl Read) -> Result<u64> {
    Ok(u64::from_be_bytes(read_array(r)?))
}
fn end_at(start: u64, size: u64, bound: u64) -> Result<u64> {
    start
        .checked_add(size)
        .filter(|end| *end <= bound)
        .ok_or(Error::Corrupt)
}
fn skip(r: &mut (impl Read + Seek), size: u64, bound: u64) -> Result<u64> {
    let end = end_at(r.stream_position()?, size, bound)?;
    r.seek(SeekFrom::Start(end))?;
    Ok(end)
}
fn file_len(r: &mut (impl Read + Seek)) -> Result<u64> {
    let n = r.seek(SeekFrom::End(0))?;
    r.rewind()?;
    Ok(n)
}
fn png_dims(bytes: &[u8], limits: Limits) -> Result<[u32; 2]> {
    let mut r = Cursor::new(bytes);
    if read_array::<8>(&mut r)? != *b"\x89PNG\r\n\x1a\n"
        || be32(&mut r)? != 13
        || read_array::<4>(&mut r)? != *b"IHDR"
    {
        return Err(Error::Corrupt);
    }
    let dims = [be32(&mut r)?, be32(&mut r)?];
    limits.size(dims, MAX_PNG_EDGE)?;
    Ok(dims)
}
fn image_error(error: image::ImageError) -> Error {
    match error {
        image::ImageError::Limits(_) => Error::TooLarge,
        _ => Error::Corrupt,
    }
}
fn png_admitted(bytes: &[u8], limits: Limits, cancel: Option<&AtomicBool>) -> Result<DynamicImage> {
    let mut image_limits = image::Limits::default();
    image_limits.max_image_width = Some(MAX_PNG_EDGE);
    image_limits.max_image_height = Some(MAX_PNG_EDGE);
    image_limits.max_alloc = Some(limits.output_bytes);
    let dims = png_dims(bytes, limits)?;
    image_limits
        .check_dimensions(dims[0], dims[1])
        .map_err(image_error)?;
    // image's PNG decoder expands 16-bit samples to an entire u16 raster.
    // Strip them within png instead so the caller's RGBA8 budget stays valid.
    let (raw, channels) = if bytes.get(24) == Some(&16) {
        let map_error = |e| match e {
            ::png::DecodingError::LimitsExceeded => Error::TooLarge,
            _ => Error::Corrupt,
        };
        let mut decoder = ::png::Decoder::new_with_limits(
            Cursor::new(bytes),
            ::png::Limits {
                bytes: limits.output_bytes as usize,
            },
        );
        decoder
            .set_transformations(::png::Transformations::EXPAND | ::png::Transformations::STRIP_16);
        decoder.set_ignore_text_chunk(true);
        let mut reader = decoder.read_info().map_err(map_error)?;
        let (color, depth) = reader.output_color_type();
        if depth != ::png::BitDepth::Eight {
            return Err(Error::Corrupt);
        }
        let n = reader.output_buffer_size().ok_or(Error::TooLarge)?;
        image_limits.reserve(n as u64).map_err(image_error)?;
        let mut raw = buffer(n)?;
        let frame = reader.next_frame(&mut raw).map_err(map_error)?;
        if [frame.width, frame.height] != dims || frame.buffer_size() != n {
            return Err(Error::Corrupt);
        }
        (raw, color.samples())
    } else {
        let decoder =
            image::codecs::png::PngDecoder::with_limits(Cursor::new(bytes), image_limits.clone())
                .map_err(image_error)?;
        if decoder.dimensions() != (dims[0], dims[1]) {
            return Err(Error::Corrupt);
        }
        let n = decoder.total_bytes();
        image_limits.reserve(n).map_err(image_error)?;
        let channels = match decoder.color_type() {
            image::ColorType::L8 => 1,
            image::ColorType::La8 => 2,
            image::ColorType::Rgb8 => 3,
            image::ColorType::Rgba8 => 4,
            _ => return Err(Error::UnsupportedMode),
        };
        let mut raw = buffer(usize::try_from(n).map_err(|_| Error::TooLarge)?)?;
        decoder.read_image(&mut raw).map_err(image_error)?;
        (raw, channels)
    };
    checkpoint(cancel)?;
    let size = limits.size(dims, MAX_PNG_EDGE)?;
    if !(1..=4).contains(&channels) || raw.len() != size / 4 * channels {
        return Err(Error::Corrupt);
    }
    let output = if channels == 4 {
        raw
    } else {
        let mut output = buffer(size)?;
        for (p, s) in output.chunks_exact_mut(4).zip(raw.chunks_exact(channels)) {
            match s {
                [v] => p.copy_from_slice(&[*v, *v, *v, 255]),
                [v, a] => p.copy_from_slice(&[*v, *v, *v, *a]),
                [r, g, b] => p.copy_from_slice(&[*r, *g, *b, 255]),
                _ => return Err(Error::Corrupt),
            }
        }
        output
    };
    Ok(DynamicImage::ImageRgba8(
        image::RgbaImage::from_raw(dims[0], dims[1], output).ok_or(Error::Corrupt)?,
    ))
}

#[cfg(test)]
pub(crate) mod tests;
