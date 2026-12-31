//! Accepted history jobs outlive placement cancellation. Only the prepare FIFO
//! performs I/O; neither App nor the board thread waits for Shell or the disk.
use mimageviewer_capture_file::CaptureTimestamp;
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    Default,
    Explicit(PathBuf),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Config {
    Disabled,
    Enabled(Destination),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Paste,
    Capture,
}
impl Kind {
    fn suffix(self) -> &'static str {
        match self {
            Self::Paste => "paste",
            Self::Capture => "capture",
        }
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Request {
    pub destination: Destination,
    pub timestamp: CaptureTimestamp,
    pub kind: Kind,
}
impl Request {
    pub fn capture(config: &Config, timestamp: CaptureTimestamp, kind: Kind) -> Option<Self> {
        match config {
            Config::Disabled => None,
            Config::Enabled(destination) => Some(Self {
                destination: destination.clone(),
                timestamp,
                kind,
            }),
        }
    }
}
pub(super) struct Job {
    pub request: Request,
    pub pixels: Arc<image::RgbaImage>,
}

fn resolution() -> &'static Arc<crate::clipboard_capture::DestinationResolution> {
    static DEFAULT: OnceLock<Arc<crate::clipboard_capture::DestinationResolution>> =
        OnceLock::new();
    DEFAULT.get_or_init(Default::default)
}
pub(crate) fn default_destination() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(path) = crate::capture::output_dir_override_for_test() {
        return Some(path.join("付箋"));
    }
    resolution().resolved()
}
pub(crate) fn start_default_destination_resolution(ctx: &eframe::egui::Context) {
    #[cfg(test)]
    if crate::capture::output_dir_override_for_test().is_some() {
        return;
    }
    let ctx = ctx.clone();
    resolution().start(
        || crate::capture::default_output_dir().join("付箋"),
        move || ctx.request_repaint(),
    );
}

#[cfg(test)]
#[test]
fn default_destination_fixture_guard_does_not_change_global_resolution() {
    resolution().assert_state_unchanged_for_test(|| {
        let previous = crate::capture::output_dir_override_for_test();
        {
            let _guard =
                crate::capture::override_output_dir_for_test(PathBuf::from("fixture-capture"));
            start_default_destination_resolution(&eframe::egui::Context::default());
            assert_eq!(
                default_destination(),
                Some(PathBuf::from("fixture-capture").join("付箋"))
            );
        }
        assert_eq!(crate::capture::output_dir_override_for_test(), previous);
    });
}
fn destination(spec: &Destination) -> Result<PathBuf, String> {
    match spec {
        Destination::Explicit(path) => Ok(path.clone()),
        Destination::Default => {
            resolution().start(|| crate::capture::default_output_dir().join("付箋"), || {});
            resolution()
                .wait(|| true)
                .expect("accepted history is not cancelled")
        }
    }
}

const PART_PREFIX: &str = ".miv-ref-board-history-";
const PNG_CHUNK_BYTES: usize = 64 * 1024;
#[derive(Default)]
pub(super) struct Timings {
    pub write: Duration,
    pub png: Duration,
    pub publish: Duration,
}
struct TimedWrite<'a, W> {
    output: &'a mut W,
    elapsed: &'a mut Duration,
}
fn clock() -> Option<Instant> {
    super::board_perf::enabled().then(Instant::now)
}
fn elapsed(start: Option<Instant>) -> Duration {
    start.map(|t| t.elapsed()).unwrap_or_default()
}
impl<W: Write> Write for TimedWrite<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let start = clock();
        let result = self.output.write(bytes);
        *self.elapsed += elapsed(start);
        result
    }
    fn flush(&mut self) -> io::Result<()> {
        let start = clock();
        let result = self.output.flush();
        *self.elapsed += elapsed(start);
        result
    }
}
/// Streaming RGBA avoids both a PNG-sized Vec and an RGB raster copy. Finish
/// both stream and outer writer: IEND/flush errors must reach the caller.
pub(super) fn encode(
    output: &mut (impl Write + ?Sized),
    pixels: &image::RgbaImage,
) -> Result<(), String> {
    let mut encoder = png::Encoder::new(output, pixels.width(), pixels.height());
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    // Use streaming DEFLATE level 1: the ultra-fast backend's finish path in
    // fdeflate 0.3.7 unwraps a write error. Disk failures must remain Results.
    encoder.set_deflate_compression(png::DeflateCompression::Level(1));
    let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
    {
        let mut stream = writer
            .stream_writer_with_size(PNG_CHUNK_BYTES)
            .map_err(|e| e.to_string())?;
        stream
            .write_all(pixels.as_raw())
            .map_err(|e| e.to_string())?;
        stream.finish().map_err(|e| e.to_string())?;
    }
    writer.finish().map_err(|e| e.to_string())
}
fn filename(request: &Request, collision: u64) -> String {
    let stem = format!("{}-{}", request.timestamp.stamp, request.kind.suffix());
    if collision == 1 {
        format!("{stem}.png")
    } else {
        format!("{stem}-{collision}.png")
    }
}
pub(super) fn publish(
    mut part: tempfile::NamedTempFile,
    directory: &Path,
    request: &Request,
) -> Result<PathBuf, String> {
    let mut collision = 1_u64;
    loop {
        let path = directory.join(filename(request, collision));
        match part.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
                part = error.file;
                collision = collision
                    .checked_add(1)
                    .ok_or("history filename exhausted")?;
            }
            Err(error) => return Err(error.error.to_string()),
        }
    }
}
fn save_in(job: &Job, root: &Path, timings: &mut Timings) -> Result<PathBuf, String> {
    save_with(
        job,
        root,
        timings,
        |file, pixels| encode(file, pixels),
        publish,
    )
}
/// The two actual I/O boundaries are replaceable for finish/publication failures.
pub(super) fn save_with(
    job: &Job,
    root: &Path,
    timings: &mut Timings,
    encode: impl FnOnce(&mut dyn Write, &image::RgbaImage) -> Result<(), String>,
    publish: impl FnOnce(tempfile::NamedTempFile, &Path, &Request) -> Result<PathBuf, String>,
) -> Result<PathBuf, String> {
    let directory = root.join(&job.request.timestamp.month);
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let mut part = tempfile::Builder::new()
        .prefix(PART_PREFIX)
        .suffix(".part")
        .tempfile_in(&directory)
        .map_err(|e| e.to_string())?;
    let started = clock();
    let result = {
        let mut output = TimedWrite {
            output: &mut part,
            elapsed: &mut timings.write,
        };
        encode(&mut output, &job.pixels).and_then(|()| output.flush().map_err(|e| e.to_string()))
    };
    timings.png = elapsed(started);
    result?;
    let started = clock();
    let result = publish(part, &directory, &job.request);
    timings.publish = elapsed(started);
    result
}
pub(super) fn save(job: Job) -> Result<PathBuf, String> {
    let span = super::board_perf::Span::new(super::board_perf::Kind::HistorySave);
    let mut timings = Timings::default();
    let result =
        destination(&job.request.destination).and_then(|root| save_in(&job, &root, &mut timings));
    span.finish(|| {
        vec![
            (
                "pixels",
                crate::perf_value!(
                    (u64::from(job.pixels.width()) * u64::from(job.pixels.height()))
                ),
            ),
            (
                "encode_ms",
                crate::perf_value!(
                    (timings.png.saturating_sub(timings.write).as_secs_f64() * 1000.0)
                ),
            ),
            (
                "write_ms",
                crate::perf_value!((timings.write.as_secs_f64() * 1000.0)),
            ),
            (
                "publish_ms",
                crate::perf_value!((timings.publish.as_secs_f64() * 1000.0)),
            ),
            (
                "result",
                crate::perf_value!(if result.is_ok() {
                    crate::safe_format!("ok")
                } else {
                    crate::safe_format!("error")
                }),
            ),
        ]
    });
    result
}

#[cfg(test)]
#[path = "image_history_tests.rs"]
mod tests;
