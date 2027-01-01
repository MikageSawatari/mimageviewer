//! Silent, software-only grid preview. Worker owns all demux/decode state;
//! the UI sees only one immutable display frame and never joins on drop.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use ffmpeg_the_third as ffmpeg;

use super::display_metadata::{VideoOrientation, fit_display_within, orient_rgba};
use super::keyframe_seek::{PacketReader, SeekOutcome};
use super::media_timeline::MediaTimeline;

const FRAME_INTERVAL: f64 = 1.0 / 30.0;
const MIN_PUBLICATION_INTERVAL: f64 = 1.0 / 60.0;
const CLOUD_ATTRIBUTES: u32 = 0x0040_0000 | 0x0004_0000 | 0x0000_1000;
static LIVE_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// Reserved before spawn, retained until the worker's resources have gone away.
pub(crate) struct PreviewPermit {
    counter: &'static AtomicUsize,
}
impl PreviewPermit {
    pub(crate) fn try_acquire() -> Option<Self> {
        Self::acquire(&LIVE_WORKERS)
    }
    fn acquire(counter: &'static AtomicUsize) -> Option<Self> {
        counter
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 2).then_some(n + 1)
            })
            .ok()
            .map(|_| Self { counter })
    }
}
impl Drop for PreviewPermit {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone)]
pub(crate) struct PreviewWake(egui::Context);
impl PreviewWake {
    pub(crate) fn new(ctx: &egui::Context) -> Self {
        Self(ctx.clone())
    }
    fn wake(&self) {
        self.0
            .request_repaint_after_for(Duration::from_millis(1), egui::ViewportId::ROOT);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PreviewOpenState {
    Opening,
    Ready { duration_secs: Option<f64> },
    Failed,
}

pub(crate) struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub media_secs: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PreviewStats {
    pub decoded_frames: u64,
    pub publications: u64,
    pub reanchors: u64,
    /// Worker CPU only; FFmpeg frame-thread CPU is not included.
    pub cpu_ms: f64,
}
struct Shared {
    open: PreviewOpenState,
    seq: u64,
    latest: Option<Arc<PreviewFrame>>,
    stats: PreviewStats,
}
impl Default for Shared {
    fn default() -> Self {
        Self {
            open: PreviewOpenState::Opening,
            seq: 0,
            latest: None,
            stats: PreviewStats::default(),
        }
    }
}

pub(crate) struct GridPreviewPlayer {
    shared: Arc<Mutex<Shared>>,
    stop_tx: Option<Sender<()>>,
    cancel: Arc<AtomicBool>,
}
/// Declared before decoder/input so unwinding also releases resources before
/// returning the permit and notifying the owner waiting for a slot.
struct WorkerExit {
    permit: Option<PreviewPermit>,
    wake: PreviewWake,
}
impl Drop for WorkerExit {
    fn drop(&mut self) {
        drop(self.permit.take());
        self.wake.wake();
    }
}
impl GridPreviewPlayer {
    #[cfg(test)]
    pub(crate) fn spawn(
        path: PathBuf,
        out_size: [u32; 2],
        wake: PreviewWake,
        permit: PreviewPermit,
    ) -> Self {
        Self::spawn_with_activity(path, out_size, wake, permit, None)
    }
    pub(crate) fn spawn_with_activity(
        path: PathBuf,
        out_size: [u32; 2],
        wake: PreviewWake,
        permit: PreviewPermit,
        activity: Option<crate::idle_prepare::owner::IdleActivity>,
    ) -> Self {
        Self::spawn_using(path, out_size, wake, permit, move |worker| {
            std::thread::Builder::new()
                .name("grid-video-preview".into())
                .spawn(move || {
                    let _activity = activity;
                    worker();
                })
                .map(|_| ())
        })
    }
    fn spawn_using(
        path: PathBuf,
        out_size: [u32; 2],
        wake: PreviewWake,
        permit: PreviewPermit,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
    ) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let cancel = Arc::new(AtomicBool::new(false));
        let (stop_tx, stop_rx) = bounded(0);
        let worker_shared = shared.clone();
        let worker_cancel = cancel.clone();
        let worker_wake = wake.clone();
        let result = spawn(Box::new(move || {
            // Construct the exit notifier only after spawn succeeds. Dropping
            // an unstarted closure returns its captured permit without waking
            // before the caller has published Failed.
            let _exit = WorkerExit {
                permit: Some(permit),
                wake: worker_wake,
            };
            if worker_cancel.load(Ordering::Acquire) {
                return;
            }
            let started = Instant::now();
            let source = open_local(
                &path,
                || worker_cancel.load(Ordering::Acquire),
                file_attributes,
                || FfmpegSource::open(&path, out_size),
            );
            if matches!(source, Err(OpenError::Cancelled)) {
                return;
            }
            let cloud = matches!(source, Err(OpenError::Cloud));
            if crate::perf::is_enabled() {
                perf(
                    &path,
                    "open",
                    &[
                        (
                            "ms",
                            crate::perf_value!((started.elapsed().as_secs_f64() * 1000.0)),
                        ),
                        ("ok", crate::perf_value!(source.is_ok())),
                        ("cloud", crate::perf_value!(cloud)),
                    ],
                );
            }
            let outcome = match source {
                Ok(mut source) => {
                    if worker_cancel.load(Ordering::Acquire) {
                        return;
                    }
                    worker_shared.lock().unwrap().open = PreviewOpenState::Ready {
                        duration_secs: source.duration,
                    };
                    let mut clock = WallClock {
                        origin: started,
                        stop: stop_rx,
                        cancel: worker_cancel.clone(),
                    };
                    play(&mut source, &mut clock, |event| match event {
                        Event::Decoded => {
                            worker_shared.lock().unwrap().stats.decoded_frames += 1;
                            0.0
                        }
                        Event::Reanchor => {
                            worker_shared.lock().unwrap().stats.reanchors += 1;
                            0.0
                        }
                        Event::Frame(frame) => {
                            let frame = Arc::new(frame);
                            let cpu_ms = if crate::perf::is_enabled() {
                                worker_cpu_ms()
                            } else {
                                0.0
                            };
                            let first;
                            let previous;
                            let published_at;
                            {
                                let mut shared = worker_shared.lock().unwrap();
                                first = shared.seq == 0;
                                shared.seq += 1;
                                previous = shared.latest.replace(frame);
                                published_at = started.elapsed().as_secs_f64();
                                shared.stats.publications += 1;
                                shared.stats.cpu_ms = cpu_ms;
                            }
                            drop(previous);
                            if first && crate::perf::is_enabled() {
                                perf(
                                    &path,
                                    "first_frame",
                                    &[(
                                        "ms",
                                        crate::perf_value!(
                                            (started.elapsed().as_secs_f64() * 1000.0)
                                        ),
                                    )],
                                );
                            }
                            _exit.wake.wake();
                            published_at
                        }
                    })
                }
                Err(OpenError::Cancelled) => return,
                Err(OpenError::Cloud) => Err("cloud placeholder skipped".into()),
                Err(OpenError::Other(error)) => Err(error),
            };
            if let Err(error) = outcome {
                crate::log!("grid preview: {}: {error}", path.display());
                worker_shared.lock().unwrap().open = PreviewOpenState::Failed;
                if crate::perf::is_enabled() {
                    perf(&path, "failed", &[("reason", crate::perf_value!("failed"))]);
                }
            }
            if crate::perf::is_enabled() {
                let cpu_ms = worker_cpu_ms();
                worker_shared.lock().unwrap().stats.cpu_ms = cpu_ms;
            }
        }));
        if let Err(error) = result {
            crate::log!("grid preview spawn failed: {error}");
            shared.lock().unwrap().open = PreviewOpenState::Failed;
            wake.wake();
        }
        Self {
            shared,
            stop_tx: Some(stop_tx),
            cancel,
        }
    }
    #[cfg(all(test, windows))]
    pub(crate) fn test_inert() -> Self {
        let (stop_tx, _) = bounded(0);
        Self {
            shared: Arc::new(Mutex::new(Shared::default())),
            stop_tx: Some(stop_tx),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
    pub(crate) fn snapshot(&self) -> (PreviewOpenState, u64, Option<Arc<PreviewFrame>>) {
        let state = self.shared.lock().unwrap();
        (state.open, state.seq, state.latest.clone())
    }
    pub(crate) fn stats(&self) -> PreviewStats {
        self.shared.lock().unwrap().stats
    }
}
impl Drop for GridPreviewPlayer {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        drop(self.stop_tx.take());
    }
}

fn perf(path: &Path, kind: &str, fields: &[(&str, mimageviewer_safe_log::SafeValue)]) {
    if crate::perf::is_enabled() {
        crate::perf_event!(
            "list_video_preview",
            kind,
            key = path,
            seq = 0,
            mimageviewer_safe_log::SafeFields::from_pairs(fields.iter().cloned())
        );
    }
}
#[derive(Debug)]
enum OpenError {
    Cancelled,
    Cloud,
    Other(String),
}
fn open_local<T>(
    path: &Path,
    cancelled: impl Fn() -> bool,
    attributes: impl FnOnce(&Path) -> Result<u32, String>,
    open: impl FnOnce() -> Result<T, String>,
) -> Result<T, OpenError> {
    if cancelled() {
        return Err(OpenError::Cancelled);
    }
    let attributes = attributes(path);
    if cancelled() {
        return Err(OpenError::Cancelled);
    }
    let attributes = attributes.map_err(OpenError::Other)?;
    if attributes & CLOUD_ATTRIBUTES != 0 {
        return Err(OpenError::Cloud);
    }
    open().map_err(OpenError::Other)
}
fn file_attributes(path: &Path) -> Result<u32, String> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{GetFileAttributesW, INVALID_FILE_ATTRIBUTES};
        use windows::core::PCWSTR;
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err("NUL in preview path".into());
        }
        wide.push(0);
        // SAFETY: the buffer is NUL-terminated and alive for the call. Query
        // attributes directly: metadata's CreateFileW fallback can recall an
        // online-only file with FILE_ATTRIBUTE_RECALL_ON_OPEN.
        let attributes = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
        if attributes == INVALID_FILE_ATTRIBUTES {
            Err(windows::core::Error::from_win32().to_string())
        } else {
            Ok(attributes)
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::metadata(path).map_err(|e| e.to_string())?;
        Ok(0)
    }
}
#[cfg(windows)]
fn worker_cpu_ms() -> f64 {
    use windows::Win32::{
        Foundation::FILETIME,
        System::Threading::{GetCurrentThread, GetThreadTimes},
    };
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: pseudo-handle denotes this worker, all output pointers are valid.
    if unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    }
    .is_err()
    {
        return 0.0;
    }
    let ticks = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
    (ticks(kernel) + ticks(user)) as f64 / 10_000.0
}
#[cfg(not(windows))]
fn worker_cpu_ms() -> f64 {
    0.0
}

trait PreviewSource {
    type Frame;
    fn next(
        &mut self,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<(Option<f64>, Self::Frame)>, String>;
    fn render(&mut self, frame: Self::Frame, time: f64) -> Result<PreviewFrame, String>;
    fn rewind(&mut self, cancelled: impl Fn() -> bool) -> Result<bool, String>;
    fn frame_duration(&self) -> f64;
}
trait PreviewClock {
    fn now(&self) -> f64;
    fn cancelled(&self) -> bool;
    /// Returns false when cancellation interrupts the deadline.
    fn wait_until(&mut self, deadline: f64) -> bool;
}
struct WallClock {
    origin: Instant,
    stop: Receiver<()>,
    cancel: Arc<AtomicBool>,
}
impl PreviewClock for WallClock {
    fn now(&self) -> f64 {
        self.origin.elapsed().as_secs_f64()
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    fn wait_until(&mut self, deadline: f64) -> bool {
        while !self.cancelled() {
            let remaining = deadline - self.now();
            if remaining <= 0.0 {
                return true;
            }
            // Bounded waits avoid Duration overflow for malformed huge PTS;
            // disconnection still wakes immediately, even for genuine long VFR gaps.
            if !matches!(
                self.stop
                    .recv_timeout(Duration::from_secs_f64(remaining.min(3600.0))),
                Err(crossbeam_channel::RecvTimeoutError::Timeout)
            ) {
                return false;
            }
        }
        false
    }
}
#[derive(Default)]
struct Pacing {
    previous: Option<f64>,
    last_publication: Option<Publication>,
    anchor: Option<(f64, f64)>,
    last_decoded_duration: f64,
    published: u64,
}
struct Publication {
    media_secs: f64,
    due: f64,
    wall: f64,
}
struct PublicationDeadline {
    due: f64,
    wait_until: f64,
    reanchor: bool,
}
impl Pacing {
    fn timestamp(&mut self, timestamp: Option<f64>, step: f64) -> (f64, bool) {
        let fallback = self.previous.map_or(0.0, |t| t + step);
        let valid = timestamp
            .filter(|t| t.is_finite() && *t >= 0.0 && self.previous.is_none_or(|p| *t >= p));
        let time = valid.unwrap_or(fallback);
        self.last_decoded_duration = self.previous.map_or(step, |previous| time - previous);
        self.previous = Some(time);
        (time, timestamp.is_some() && valid.is_none())
    }
    fn deadline(&mut self, time: f64, now: f64) -> Option<PublicationDeadline> {
        if self
            .last_publication
            .as_ref()
            .is_some_and(|last| time - last.media_secs + 1e-9 < FRAME_INTERVAL)
        {
            return None;
        }
        let planned = self.anchor.map(|(wall, media)| wall + (time - media));
        let reanchor = planned.is_some_and(|planned| now - planned >= 0.5);
        let due = if planned.is_none() || reanchor {
            self.anchor = Some((now, time));
            now
        } else {
            planned.unwrap()
        };
        // Carry only the media schedule forward. Timer lateness and the
        // real-wall safety floor must not permanently shift that schedule.
        let due = self
            .last_publication
            .as_ref()
            .map_or(due, |last| due.max(last.due + FRAME_INTERVAL));
        Some(PublicationDeadline {
            due,
            wait_until: self
                .last_publication
                .as_ref()
                .map_or(due, |last| due.max(last.wall + MIN_PUBLICATION_INTERVAL)),
            reanchor,
        })
    }
    fn published(&mut self, time: f64, due: f64, wall: f64) {
        self.last_publication = Some(Publication {
            media_secs: time,
            due,
            wall,
        });
        self.published += 1;
    }
}
enum Event {
    Decoded,
    Reanchor,
    Frame(PreviewFrame),
}
fn play<S: PreviewSource, C: PreviewClock>(
    source: &mut S,
    clock: &mut C,
    mut publish: impl FnMut(Event) -> f64,
) -> Result<(), String> {
    let mut pacing = Pacing::default();
    let mut warned = false;
    loop {
        if clock.cancelled() {
            return Ok(());
        }
        let Some((timestamp, frame)) = source.next(|| clock.cancelled())? else {
            if clock.cancelled() {
                return Ok(());
            }
            if pacing.published == 0 {
                return Err("no decoded preview frames".into());
            }
            if pacing.published == 1 {
                return Ok(());
            }
            // The retained public frame covers skipped tail frames as well.
            // The last decoded interval supplies the media end, independently
            // of publication thinning. Clamp only the complete retained duration.
            let last = pacing.last_publication.as_ref().unwrap();
            let remaining = (pacing.previous.unwrap() + pacing.last_decoded_duration
                - last.media_secs)
                .max(FRAME_INTERVAL);
            // Hold the displayed frame for its full remaining media duration,
            // measured from actual replacement, even if that replacement was late.
            if !clock.wait_until(last.wall + remaining) {
                return Ok(());
            }
            match source.rewind(|| clock.cancelled()) {
                Ok(true) => pacing = Pacing::default(),
                Ok(false) => return Ok(()),
                Err(error) => {
                    crate::log!("grid preview loop seek failed: {error}");
                    return Ok(());
                }
            }
            continue;
        };
        if clock.cancelled() {
            return Ok(());
        }
        publish(Event::Decoded);
        let (time, invalid) = pacing.timestamp(timestamp, source.frame_duration());
        if invalid && !warned {
            warned = true;
            crate::log!("grid preview: invalid/regressing timestamp replaced");
        }
        let Some(deadline) = pacing.deadline(time, clock.now()) else {
            continue;
        };
        if deadline.reanchor {
            publish(Event::Reanchor);
        }
        if !clock.wait_until(deadline.wait_until) {
            return Ok(());
        }
        let frame = source.render(frame, time)?;
        if clock.cancelled() {
            return Ok(());
        }
        // Actual publication time, including scale cost, caps the next frame.
        let published_at = publish(Event::Frame(frame));
        pacing.published(time, deadline.due, published_at);
    }
}

struct FfmpegSource {
    input: ffmpeg::format::context::Input,
    decoder: super::decoder::AuxVideoDecoder,
    reader: PacketReader,
    timeline: MediaTimeline,
    stream: usize,
    time_base: f64,
    duration: Option<f64>,
    step: f64,
    orientation: VideoOrientation,
    scaled: [u32; 2],
    scaler: Option<ffmpeg::software::scaling::Context>,
    scaler_input: Option<(ffmpeg::format::Pixel, u32, u32)>,
    draining: bool,
}
fn frame_duration(avg: ffmpeg::Rational, rate: ffmpeg::Rational) -> f64 {
    [avg, rate]
        .into_iter()
        .find_map(|r| {
            (r.numerator() > 0 && r.denominator() > 0)
                .then(|| f64::from(r.denominator()) / f64::from(r.numerator()))
        })
        .unwrap_or(FRAME_INTERVAL)
}
impl FfmpegSource {
    fn open(path: &Path, out_size: [u32; 2]) -> Result<Self, String> {
        Self::open_observed(path, out_size, |_| {})
    }
    fn open_observed(
        path: &Path,
        out_size: [u32; 2],
        mut opened: impl FnMut(ffmpeg::media::Type),
    ) -> Result<Self, String> {
        ffmpeg::init().map_err(|e| e.to_string())?;
        let input = ffmpeg::format::input(path).map_err(|e| e.to_string())?;
        let timeline = MediaTimeline::from_input(&input);
        let duration = input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE);
        let duration = (duration.is_finite() && duration > 0.0).then_some(duration);
        let video = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .ok_or("video stream not found")?;
        let stream = video.index();
        let tb = video.time_base();
        if tb.numerator() <= 0 || tb.denominator() <= 0 {
            return Err("invalid video time base".into());
        }
        let time_base = f64::from(tb.numerator()) / f64::from(tb.denominator());
        let step = frame_duration(video.avg_frame_rate(), video.rate());
        let orientation = super::display_metadata::orientation_from_stream(&video);
        let parameters = video.parameters();
        // Container SAR lives on AVStream for formats such as Y4M, even when
        // codecpar leaves it unspecified. Follow the container display ratio.
        // SAFETY: video borrows the live input and this is an immutable read.
        let stream_sar = unsafe { (*video.as_ptr()).sample_aspect_ratio };
        let sar = if stream_sar.num > 0 && stream_sar.den > 0 {
            ffmpeg::Rational(stream_sar.num, stream_sar.den)
        } else {
            parameters.sample_aspect_ratio()
        };
        let (sar_num, sar_den) = super::decoder::normalize_sar(sar.numerator(), sar.denominator());
        let params = super::decoder::clone_codec_parameters(&parameters)?;
        let mut decoder = super::decoder::open_aux_video_decoder_with_sw_threads(
            &params,
            params.id(),
            false,
            "grid-preview",
            Some(2),
        )?;
        opened(decoder.decoder_mut().medium());
        let (width, height) = fit_display_within(
            decoder.width(),
            decoder.height(),
            sar_num,
            sar_den,
            orientation,
            out_size[0].clamp(1, 640),
            out_size[1].clamp(1, 360),
        );
        let scaled = if orientation.swaps_axes() {
            [height, width]
        } else {
            [width, height]
        };
        Ok(Self {
            input,
            decoder,
            reader: PacketReader::default(),
            timeline,
            stream,
            time_base,
            duration,
            step,
            orientation,
            scaled,
            scaler: None,
            scaler_input: None,
            draining: false,
        })
    }
}
impl PreviewSource for FfmpegSource {
    type Frame = ffmpeg::util::frame::Video;
    fn next(
        &mut self,
        cancelled: impl Fn() -> bool,
    ) -> Result<Option<(Option<f64>, Self::Frame)>, String> {
        loop {
            if cancelled() {
                return Ok(None);
            }
            let mut frame = ffmpeg::util::frame::Video::empty();
            if self.decoder.decoder_mut().receive_frame(&mut frame).is_ok() {
                let time = super::decoder::video_frame_timestamp(&frame)
                    .map(|t| self.timeline.raw_to_media_secs(t as f64 * self.time_base));
                return Ok(Some((time, frame)));
            }
            if self.draining {
                return Ok(None);
            }
            let packet = self.reader.next(&mut self.input);
            if cancelled() {
                return Ok(None);
            }
            match packet {
                Some(Ok((stream, packet))) if stream == self.stream => {
                    // A failed packet is best-effort; draining at EOF still
                    // exposes delayed frame-thread output.
                    let _ = self.decoder.decoder_mut().send_packet(&packet);
                }
                Some(Ok(_)) => {} // Never open an audio/subtitle decoder.
                Some(Err(error)) => return Err(format!("read preview: {error}")),
                None => {
                    self.decoder
                        .decoder_mut()
                        .send_eof()
                        .map_err(|e| format!("drain preview: {e}"))?;
                    self.draining = true;
                }
            }
        }
    }
    fn render(&mut self, frame: Self::Frame, time: f64) -> Result<PreviewFrame, String> {
        let signature = (frame.format(), frame.width(), frame.height());
        if self.scaler_input != Some(signature) {
            self.scaler = Some(
                ffmpeg::software::scaling::Context::get(
                    signature.0,
                    signature.1,
                    signature.2,
                    ffmpeg::format::Pixel::RGBA,
                    self.scaled[0],
                    self.scaled[1],
                    ffmpeg::software::scaling::Flags::BILINEAR,
                )
                .map_err(|e| e.to_string())?,
            );
            self.scaler_input = Some(signature);
        }
        let mut rgba = ffmpeg::util::frame::Video::empty();
        self.scaler
            .as_mut()
            .unwrap()
            .run(&frame, &mut rgba)
            .map_err(|e| e.to_string())?;
        let stride = rgba.stride(0);
        let row_len = self.scaled[0] as usize * 4;
        let mut pixels = Vec::with_capacity(row_len * self.scaled[1] as usize);
        for row in 0..self.scaled[1] as usize {
            pixels.extend_from_slice(&rgba.data(0)[row * stride..row * stride + row_len]);
        }
        let (width, height, rgba) =
            orient_rgba(self.scaled[0], self.scaled[1], &pixels, self.orientation)?;
        Ok(PreviewFrame {
            width,
            height,
            rgba,
            media_secs: time,
        })
    }
    fn rewind(&mut self, cancelled: impl Fn() -> bool) -> Result<bool, String> {
        let result = self
            .reader
            .seek(
                &mut self.input,
                -1,
                self.timeline.media_to_av_time_base(0.0),
                Some(self.stream),
                cancelled,
            )
            .map_err(|e| e.to_string())?;
        if matches!(result, SeekOutcome::Aborted) {
            return Ok(false);
        }
        self.decoder.decoder_mut().flush();
        self.draining = false;
        Ok(true)
    }
    fn frame_duration(&self) -> f64 {
        self.step
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    struct FakeClock {
        now: Rc<Cell<f64>>,
        stop_at: Option<f64>,
        stopped: bool,
        wait_lateness: f64,
    }
    impl PreviewClock for FakeClock {
        fn now(&self) -> f64 {
            self.now.get()
        }
        fn cancelled(&self) -> bool {
            self.stopped
        }
        fn wait_until(&mut self, time: f64) -> bool {
            let now = self.now.get();
            let wake = if time > now {
                time + self.wait_lateness
            } else {
                now
            };
            if self.stop_at.is_some_and(|stop| wake >= stop) {
                self.stopped = true;
                return false;
            }
            self.now.set(wake);
            true
        }
    }
    struct FakeSource {
        frames: Vec<Option<f64>>,
        index: usize,
        step: f64,
        loops: usize,
        rewinds: usize,
        seek_error: bool,
        now: Rc<Cell<f64>>,
        stalls: Vec<(usize, f64)>,
    }
    impl PreviewSource for FakeSource {
        type Frame = ();
        fn next(&mut self, _: impl Fn() -> bool) -> Result<Option<(Option<f64>, ())>, String> {
            if let Some(&(_, delay)) = self.stalls.iter().find(|(index, _)| *index == self.index) {
                self.now.set(self.now.get() + delay);
            }
            let Some(&time) = self.frames.get(self.index) else {
                return Ok(None);
            };
            self.index += 1;
            Ok(Some((time, ())))
        }
        fn render(&mut self, _: (), time: f64) -> Result<PreviewFrame, String> {
            Ok(PreviewFrame {
                width: 1,
                height: 1,
                rgba: vec![0, 0, 0, 255],
                media_secs: time,
            })
        }
        fn rewind(&mut self, _: impl Fn() -> bool) -> Result<bool, String> {
            self.rewinds += 1;
            if self.seek_error {
                return Err("injected seek failure".into());
            }
            if self.loops == 0 {
                return Ok(false);
            }
            self.loops -= 1;
            self.index = 0;
            Ok(true)
        }
        fn frame_duration(&self) -> f64 {
            self.step
        }
    }
    fn fixture(times: Vec<Option<f64>>, step: f64) -> (FakeSource, FakeClock) {
        let now = Rc::new(Cell::new(0.0));
        (
            FakeSource {
                frames: times,
                index: 0,
                step,
                loops: 0,
                rewinds: 0,
                seek_error: false,
                now: now.clone(),
                stalls: vec![],
            },
            FakeClock {
                now,
                stop_at: None,
                stopped: false,
                wait_lateness: 0.0,
            },
        )
    }
    fn run(source: &mut FakeSource, clock: &mut FakeClock) -> (Vec<(f64, f64)>, u64, u64) {
        let mut frames = vec![];
        let mut decoded = 0;
        let mut reanchors = 0;
        let now = clock.now.clone();
        play(source, clock, |event| {
            match event {
                Event::Frame(frame) => frames.push((frame.media_secs, now.get())),
                Event::Decoded => decoded += 1,
                Event::Reanchor => reanchors += 1,
            };
            now.get()
        })
        .unwrap();
        (frames, decoded, reanchors)
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-8, "{a} != {b}");
    }
    fn assert_capped(frames: &[(f64, f64)]) {
        for pair in frames.windows(2) {
            assert!(pair[1].1 - pair[0].1 + 1e-9 >= 1.0 / 60.0);
            assert!(pair[1].0 - pair[0].0 + 1e-9 >= FRAME_INTERVAL);
        }
    }

    #[test]
    fn grid_preview_clock_caps_media_and_wall_after_stalls() {
        for delay in [0.0, 0.2, 0.3, 0.4, 0.6] {
            let (mut source, mut clock) =
                fixture((0..61).map(|i| Some(i as f64 / 60.0)).collect(), 1.0 / 60.0);
            source.stalls = vec![(4, delay)];
            let (frames, decoded, reanchors) = run(&mut source, &mut clock);
            assert_eq!(decoded, 61);
            assert_eq!(frames.len(), 31);
            assert_capped(&frames);
            assert_eq!(reanchors, u64::from(delay >= 0.5));
            close(frames[0].1, 0.0);
        }
    }
    #[test]
    fn grid_preview_timer_lateness_does_not_accumulate_at_30_fps() {
        for lateness in [0.008, 0.015] {
            let (mut source, mut clock) = fixture(
                (0..300).map(|i| Some(f64::from(i) / 30.0)).collect(),
                FRAME_INTERVAL,
            );
            clock.wait_lateness = lateness;
            clock.stop_at = Some(10.0);
            let (frames, decoded, reanchors) = run(&mut source, &mut clock);
            assert!(
                frames.len() >= 295,
                "lateness={lateness}: {} publications",
                frames.len()
            );
            assert_eq!(decoded, 300);
            assert_eq!(reanchors, 0, "lateness={lateness}");
            assert_capped(&frames);
            for &(media, wall) in frames.iter().skip(1) {
                assert!(wall < 10.0);
                close(wall - media, lateness);
            }
        }
    }
    #[test]
    fn grid_preview_short_read_stall_catches_up_then_follows_schedule() {
        let (mut source, mut clock) = fixture(
            (0..120).map(|i| Some(f64::from(i) / 30.0)).collect(),
            FRAME_INTERVAL,
        );
        source.stalls = vec![(30, 0.3)];
        let (frames, decoded, reanchors) = run(&mut source, &mut clock);
        assert_eq!(decoded, 120);
        assert_eq!(frames.len(), 120);
        assert_eq!(reanchors, 0);
        assert_capped(&frames);
        assert!(frames[30].1 - frames[30].0 > 0.25);
        // Catch-up is bounded by the wall floor, but that floor is not carried
        // into due: a permanently shifted 30fps schedule fails these checks.
        close(frames[31].1 - frames[30].1, 1.0 / 60.0);
        for &(media, wall) in &frames[60..] {
            close(wall, media);
        }
    }
    #[test]
    fn grid_preview_25_and_60_fps_keep_media_thinning_and_cadence() {
        for fps in [25, 60] {
            let (mut source, mut clock) = fixture(
                (0..fps * 10)
                    .map(|i| Some(f64::from(i) / f64::from(fps)))
                    .collect(),
                1.0 / f64::from(fps),
            );
            let (frames, decoded, reanchors) = run(&mut source, &mut clock);
            assert_eq!(decoded, (fps * 10) as u64);
            assert_eq!(frames.len(), if fps == 25 { 250 } else { 300 });
            assert_eq!(reanchors, 0);
            assert_capped(&frames);
            for &(media, wall) in &frames {
                close(wall, media);
            }
        }
    }
    #[test]
    fn grid_preview_eof_hold_uses_actual_wall_despite_timer_lateness() {
        let (mut source, mut clock) = fixture(
            (0..4).map(|i| Some(f64::from(i) / 30.0)).collect(),
            FRAME_INTERVAL,
        );
        clock.wait_lateness = 0.008;
        source.loops = 1;
        let (frames, _, reanchors) = run(&mut source, &mut clock);
        assert_eq!(frames.len(), 8);
        assert_eq!(reanchors, 0);
        close(frames[4].0, 0.0);
        // Starting the EOF hold at due would shorten the final frame by 8ms.
        close(frames[4].1, frames[3].1 + FRAME_INTERVAL + 0.008);
    }
    #[test]
    fn grid_preview_vfr_waits_full_gap_and_can_cancel_future_frame() {
        let (mut source, mut clock) = fixture(vec![Some(0.0), Some(2.0), Some(2.04)], 0.04);
        let (frames, _, reanchors) = run(&mut source, &mut clock);
        assert_eq!(reanchors, 0);
        close(frames[1].1, 2.0);
        close(frames[2].1, 2.04);
        let (mut source, mut clock) = fixture(vec![Some(0.0), Some(2.0)], 0.04);
        clock.stop_at = Some(1.0);
        assert_eq!(run(&mut source, &mut clock).0.len(), 1);
        assert_eq!(source.rewinds, 0);
    }
    #[test]
    fn grid_preview_vfr_skipped_tail_preserves_public_frame_duration() {
        let (mut source, mut clock) =
            fixture(vec![Some(0.0), Some(2.0), Some(2.01), Some(2.02)], 0.01);
        source.loops = 1;
        let (frames, decoded, _) = run(&mut source, &mut clock);
        assert_eq!(decoded, 8);
        // The two discarded tail frames remain covered by the frame at 2s.
        // The last decoded frame ends at 2.03s; retain the published
        // frame for at least 1/30s, rather than using its 2s public cadence.
        assert_eq!(frames.len(), 4);
        close(frames[2].0, 0.0);
        close(frames[2].1, 2.0 + FRAME_INTERVAL);
        close(clock.now(), 2.0 * (2.0 + FRAME_INTERVAL));
    }
    #[test]
    fn grid_preview_vfr_skipped_tail_extends_eof_beyond_minimum_interval() {
        let (mut source, mut clock) =
            fixture(vec![Some(0.0), Some(2.0), Some(2.01), Some(2.03)], 0.01);
        source.loops = 1;
        let (frames, decoded, _) = run(&mut source, &mut clock);
        assert_eq!(decoded, 8);
        assert_eq!(frames.len(), 4);
        close(frames[1].0, 2.0);
        close(frames[1].1, 2.0);
        // The final decoded frame lasts 20ms, and the skipped tail spans
        // another 30ms from the last publication. Both contribute to EOF.
        close(frames[2].0, 0.0);
        close(frames[2].1, 2.05);
        close(clock.now(), 4.1);
    }
    #[test]
    fn grid_preview_eof_cycle_uses_decoded_media_end_at_60_and_30_fps() {
        for fps in [60, 30] {
            let step = 1.0 / f64::from(fps);
            let (mut source, mut clock) =
                fixture((0..4).map(|i| Some(f64::from(i) * step)).collect(), step);
            source.loops = 1;
            let (frames, decoded, _) = run(&mut source, &mut clock);
            assert_eq!(decoded, 8);
            let per_loop = if fps == 60 { 2 } else { 4 };
            assert_eq!(frames.len(), per_loop * 2);
            close(frames[1].0, FRAME_INTERVAL);
            close(frames[per_loop].0, 0.0);
            close(frames[per_loop].1, 4.0 * step);
            close(clock.now(), 8.0 * step);
        }
    }
    #[test]
    fn grid_preview_publication_time_excludes_notification_delay() {
        let (mut source, mut clock) =
            fixture(vec![Some(0.0), Some(FRAME_INTERVAL)], FRAME_INTERVAL);
        let now = clock.now.clone();
        let mut walls = Vec::new();
        play(&mut source, &mut clock, |event| {
            let published_at = now.get();
            if let Event::Frame(_) = event {
                walls.push(published_at);
                // Only notification is slow: replacement was already visible.
                now.set(published_at + 0.4);
            }
            published_at
        })
        .unwrap();
        assert_eq!(walls.len(), 2);
        close(walls[0], 0.0);
        close(walls[1], 0.4);
    }
    #[test]
    fn grid_preview_loop_preserves_last_frame_and_resets_all_timing() {
        for times in [vec![Some(0.0), Some(2.0)], vec![None, None]] {
            let (mut source, mut clock) = fixture(times, 2.0);
            source.loops = 1;
            let (frames, _, _) = run(&mut source, &mut clock);
            assert_eq!(frames, vec![(0.0, 0.0), (2.0, 2.0), (0.0, 4.0), (2.0, 6.0)]);
            close(clock.now(), 8.0);
            assert_eq!(source.rewinds, 2);
        }
    }
    #[test]
    fn grid_preview_single_frame_never_seeks_and_seek_failure_keeps_last() {
        let (mut source, mut clock) = fixture(vec![Some(0.0)], 0.5);
        source.loops = 10;
        assert_eq!(run(&mut source, &mut clock).0.len(), 1);
        assert_eq!(source.rewinds, 0);
        let (mut source, mut clock) = fixture(vec![Some(0.0), Some(0.5)], 0.5);
        source.seek_error = true;
        let frames = run(&mut source, &mut clock).0;
        assert_eq!(frames.len(), 2);
        close(frames[1].0, 0.5);
        close(clock.now(), 1.0);
    }
    #[test]
    fn grid_preview_timestamp_fallback_is_finite_and_monotonic() {
        let r = ffmpeg::Rational;
        close(frame_duration(r(60, 1), r(24, 1)), 1.0 / 60.0);
        close(frame_duration(r(0, 0), r(24, 1)), 1.0 / 24.0);
        close(frame_duration(r(0, 1), r(-1, 1)), FRAME_INTERVAL);
        let (mut source, mut clock) = fixture(
            vec![None, None, Some(-1.0), Some(f64::NAN), Some(0.1), Some(2.0)],
            0.5,
        );
        let frames = run(&mut source, &mut clock).0;
        assert_eq!(
            frames.iter().map(|f| f.0).collect::<Vec<_>>(),
            vec![0.0, 0.5, 1.0, 1.5, 2.0]
        );
    }
    #[test]
    fn grid_preview_empty_fails_without_retry() {
        let (mut source, mut clock) = fixture(vec![], FRAME_INTERVAL);
        assert!(play(&mut source, &mut clock, |_| panic!("no frame expected")).is_err());
        assert_eq!(source.rewinds, 0);
    }
    #[test]
    fn grid_preview_cloud_attributes_and_attribute_errors_never_open() {
        for attribute in [0x0040_0000, 0x0004_0000, 0x0000_1000] {
            let result: Result<(), _> = open_local(
                Path::new("unused"),
                || false,
                |_| Ok(attribute),
                || panic!("cloud file must not open"),
            );
            assert!(matches!(result, Err(OpenError::Cloud)));
        }
        let result: Result<(), _> = open_local(
            Path::new("unused"),
            || false,
            |_| Err("attributes".into()),
            || panic!("no open after attribute failure"),
        );
        assert!(matches!(result, Err(OpenError::Other(_))));
        assert_eq!(
            open_local(Path::new("unused"), || false, |_| Ok(0), || Ok(42)).unwrap(),
            42
        );
    }
    #[test]
    fn grid_preview_cancel_before_and_during_attributes_never_opens() {
        let cancel = Cell::new(true);
        let result: Result<(), _> = open_local(
            Path::new("unused"),
            || cancel.get(),
            |_| panic!("already cancelled: do not query attributes"),
            || panic!("already cancelled: do not open"),
        );
        assert!(matches!(result, Err(OpenError::Cancelled)));
        cancel.set(false);
        let reads = Cell::new(0);
        let result: Result<(), _> = open_local(
            Path::new("unused"),
            || cancel.get(),
            |_| {
                reads.set(reads.get() + 1);
                cancel.set(true);
                Ok(0)
            },
            || panic!("cancelled during attributes: do not open"),
        );
        assert!(matches!(result, Err(OpenError::Cancelled)));
        assert_eq!(reads.get(), 1);
    }
    #[test]
    fn grid_preview_cancel_before_worker_start_is_normal_completion() {
        let (counter, permit) = local_permit();
        let ctx = egui::Context::default();
        let requests = Arc::new(AtomicUsize::new(0));
        let captured = requests.clone();
        ctx.set_repaint_observer(move |_| {
            assert_eq!(counter.load(Ordering::Acquire), 0);
            captured.fetch_add(1, Ordering::Relaxed);
        });
        let mut deferred = None;
        let player = GridPreviewPlayer::spawn_using(
            PathBuf::from("nonexistent-cancelled-preview"),
            [32, 32],
            PreviewWake::new(&ctx),
            permit,
            |worker| {
                deferred = Some(worker);
                Ok(())
            },
        );
        let shared = player.shared.clone();
        drop(player);
        deferred.unwrap()();
        assert_eq!(
            shared.lock().unwrap().open,
            PreviewOpenState::Opening,
            "cancelled open is not a Failed result"
        );
        assert_eq!(counter.load(Ordering::Acquire), 0);
        assert_eq!(requests.load(Ordering::Relaxed), 1);
    }
    fn local_permit() -> (&'static AtomicUsize, PreviewPermit) {
        let counter = Box::leak(Box::new(AtomicUsize::new(0)));
        let permit = PreviewPermit::acquire(counter).unwrap();
        (counter, permit)
    }
    #[test]
    fn grid_preview_permit_bounds_and_spawn_failure_returns_slot() {
        let (counter, first) = local_permit();
        let second = PreviewPermit::acquire(counter).unwrap();
        assert!(PreviewPermit::acquire(counter).is_none());
        drop(second);
        let ctx = egui::Context::default();
        let player = GridPreviewPlayer::spawn_using(
            PathBuf::from("unused"),
            [32, 32],
            PreviewWake::new(&ctx),
            first,
            |worker| {
                drop(worker);
                Err(std::io::Error::other("injected spawn failure"))
            },
        );
        assert_eq!(player.snapshot().0, PreviewOpenState::Failed);
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }
    #[test]
    fn grid_preview_wake_is_delayed_root_once_per_request() {
        let ctx = egui::Context::default();
        let requests = Arc::new(Mutex::new(vec![]));
        let captured = requests.clone();
        ctx.set_repaint_observer(move |info| {
            captured
                .lock()
                .unwrap()
                .push((info.viewport_id, info.delay))
        });
        let wake = PreviewWake::new(&ctx);
        wake.wake();
        assert_eq!(
            *requests.lock().unwrap(),
            vec![(egui::ViewportId::ROOT, Duration::from_millis(1))]
        );
        // No timer or self-rescheduling callback is installed by this wake.
    }
    #[test]
    fn grid_preview_real_worker_wakes_only_for_frame_and_exit() {
        let directory = tempfile::tempdir().unwrap();
        let generated = make_video(directory.path(), 1, (30, 1));
        for valid in [true, false] {
            let (counter, permit) = local_permit();
            let ctx = egui::Context::default();
            let requests = Arc::new(Mutex::new(Vec::new()));
            let captured = requests.clone();
            ctx.set_repaint_observer(move |info| {
                captured.lock().unwrap().push((
                    info.viewport_id,
                    info.delay,
                    counter.load(Ordering::Acquire),
                ));
            });
            let mut handle = None;
            let path = if valid {
                generated.clone()
            } else {
                directory.path().join("missing.mp4")
            };
            let player = GridPreviewPlayer::spawn_using(
                path,
                [32, 32],
                PreviewWake::new(&ctx),
                permit,
                |worker| {
                    handle = Some(std::thread::spawn(worker));
                    Ok(())
                },
            );
            handle.unwrap().join().unwrap();
            let root = egui::ViewportId::ROOT;
            let delay = Duration::from_millis(1);
            let expected = if valid {
                vec![(root, delay, 1), (root, delay, 0)]
            } else {
                vec![(root, delay, 0)]
            };
            assert_eq!(*requests.lock().unwrap(), expected);
            assert_eq!(counter.load(Ordering::Acquire), 0);
            assert_eq!(player.snapshot().1, u64::from(valid));
            if valid {
                assert!(matches!(
                    player.snapshot().0,
                    PreviewOpenState::Ready { .. }
                ));
            } else {
                assert_eq!(player.snapshot().0, PreviewOpenState::Failed);
            }
        }
    }
    #[test]
    fn grid_preview_drop_interrupts_long_wait_returns_permit_before_wake() {
        let (counter, permit) = local_permit();
        let (ready_tx, ready_rx) = bounded(1);
        let (done_tx, done_rx) = bounded(1);
        let ctx = egui::Context::default();
        ctx.set_repaint_observer(move |_| {
            assert_eq!(counter.load(Ordering::Acquire), 0);
            done_tx.send(()).unwrap();
        });
        let (stop_tx, stop) = bounded(0);
        let cancel = Arc::new(AtomicBool::new(false));
        let player = GridPreviewPlayer {
            shared: Arc::new(Mutex::new(Shared::default())),
            stop_tx: Some(stop_tx),
            cancel: cancel.clone(),
        };
        let exit = WorkerExit {
            permit: Some(permit),
            wake: PreviewWake::new(&ctx),
        };
        let worker = std::thread::spawn(move || {
            let _exit = exit;
            let mut clock = WallClock {
                origin: Instant::now(),
                stop,
                cancel,
            };
            ready_tx.send(()).unwrap();
            assert!(!clock.wait_until(3600.0));
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(player);
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }
    #[test]
    fn grid_preview_ffmpeg_drains_and_loops_at_media_zero() {
        // Existing tiny generated fixtures include frame-threaded delayed output
        // and TS/PS nonzero origins. No encoder/external process is needed.
        for name in ["control.mp4", "h264-small.ts", "mpeg2-missing-pts.mpg"] {
            let fixture = super::super::keyframe_seek_test_support::Fixture::load(name);
            let mut source = FfmpegSource::open(&fixture.path, [96, 64]).unwrap();
            assert!(!source.decoder.hw_decode_active());
            let mut times = vec![];
            while let Some((time, frame)) = source.next(|| false).unwrap() {
                let time = time.unwrap();
                let rendered = source.render(frame, time).unwrap();
                assert_eq!(
                    rendered.rgba.len(),
                    (rendered.width * rendered.height * 4) as usize
                );
                times.push(time);
            }
            assert_eq!(
                times.len(),
                fixture.frames.len(),
                "{name}: includes drained tail"
            );
            close(
                *times.last().unwrap(),
                fixture.frames.last().unwrap().media_secs,
            );
            assert!(source.rewind(|| false).unwrap());
            let (time, _) = source.next(|| false).unwrap().unwrap();
            close(time.unwrap(), fixture.frames[0].media_secs);
        }
    }
    fn make_video(directory: &Path, frames: usize, rate: (u32, u32)) -> PathBuf {
        // The Y4M container and raw YUV420 frames are small enough to write
        // directly. This exercises the real FFmpeg demux/decode path without
        // relying on an installed encoder or invoking an external process.
        let path = directory.join("generated.y4m");
        let mut bytes =
            format!("YUV4MPEG2 W8 H4 F{}:{} Ip A2:1 C420jpeg\n", rate.0, rate.1).into_bytes();
        for index in 0..frames {
            bytes.extend_from_slice(b"FRAME\n");
            bytes.extend(std::iter::repeat_n(16 + (index % 200) as u8, 32));
            bytes.extend(std::iter::repeat_n(128, 16));
        }
        std::fs::write(&path, bytes).unwrap();
        path
    }
    #[test]
    fn grid_preview_generated_video_decodes_all_frames_and_sar() {
        let directory = tempfile::tempdir().unwrap();
        for (count, rate) in [(1, (30, 1)), (2, (1, 2)), (61, (60, 1))] {
            let path = make_video(directory.path(), count, rate);
            let mut source = FfmpegSource::open(&path, [64, 64]).unwrap();
            close(source.step, f64::from(rate.1) / f64::from(rate.0));
            let mut seen = 0;
            while let Some((time, frame)) = source.next(|| false).unwrap() {
                close(time.unwrap(), seen as f64 * source.step);
                let frame = source.render(frame, time.unwrap()).unwrap();
                assert_eq!((frame.width, frame.height), (64, 16));
                seen += 1;
            }
            assert_eq!(seen, count);
        }
    }
    #[test]
    fn grid_preview_opens_only_video_and_legacy_wrapper_preserves_threads() {
        ffmpeg::init().unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tracks/single.mp4");
        let mut kinds = vec![];
        let source = FfmpegSource::open_observed(&path, [64, 64], |kind| kinds.push(kind)).unwrap();
        assert!(
            source
                .input
                .streams()
                .any(|s| s.parameters().medium() == ffmpeg::media::Type::Audio)
        );
        assert_eq!(kinds, vec![ffmpeg::media::Type::Video]);
        let stream = source.input.stream(source.stream).unwrap();
        let params = super::super::decoder::clone_codec_parameters(&stream.parameters()).unwrap();
        let baseline = ffmpeg::codec::context::Context::from_parameters(params.clone())
            .unwrap()
            .decoder()
            .video()
            .unwrap();
        let mut legacy = super::super::decoder::open_aux_video_decoder_with_fallback(
            &params,
            params.id(),
            false,
            "grid-preview-default-test",
        )
        .unwrap();
        // SAFETY: all contexts are open and exclusively owned by this test;
        // only their immutable threading configuration is inspected.
        let baseline_threads = unsafe {
            (
                (*baseline.as_ptr()).thread_count,
                (*baseline.as_ptr()).thread_type,
            )
        };
        let legacy_threads = unsafe {
            (
                (*legacy.decoder_mut().as_ptr()).thread_count,
                (*legacy.decoder_mut().as_ptr()).thread_type,
            )
        };
        assert_eq!(legacy_threads, baseline_threads);
    }
    #[test]
    fn grid_preview_worker_ready_sequence_and_failed_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let generated = make_video(directory.path(), 61, (60, 1));
        for valid in [true, false] {
            let (counter, permit) = local_permit();
            let ctx = egui::Context::default();
            let (notified_tx, notified_rx) = crossbeam_channel::unbounded();
            ctx.set_repaint_observer(move |_| {
                let _ = notified_tx.send(());
            });
            let path = if valid {
                generated.clone()
            } else {
                PathBuf::from("definitely-missing-grid-preview-worker.mp4")
            };
            let player = GridPreviewPlayer::spawn(path, [96, 64], PreviewWake::new(&ctx), permit);
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut previous = 0;
            loop {
                let (open, seq, frame) = player.snapshot();
                assert!(seq >= previous);
                previous = seq;
                if valid && seq >= 2 {
                    assert!(matches!(open, PreviewOpenState::Ready { .. }));
                    let frame = frame.unwrap();
                    assert!(frame.media_secs >= 0.0);
                    assert_eq!(frame.rgba.len(), (frame.width * frame.height * 4) as usize);
                    assert!(player.stats().decoded_frames >= seq);
                    assert!(player.stats().publications >= seq);
                    break;
                }
                if !valid && open == PreviewOpenState::Failed {
                    assert_eq!(seq, 0);
                    break;
                }
                notified_rx
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap();
            }
            drop(player);
            while counter.load(Ordering::Acquire) != 0 {
                notified_rx
                    .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    .unwrap();
            }
        }
    }
    #[test]
    fn grid_preview_orientation_and_sar_have_display_dimensions() {
        let orientation = VideoOrientation::ROTATE_CLOCKWISE_90;
        let (width, height) = fit_display_within(8, 4, 2, 1, orientation, 640, 360);
        assert_eq!((width, height), (90, 360));
        let pixels = vec![255; (height * width * 4) as usize];
        let (actual_w, actual_h, rgba) = orient_rgba(height, width, &pixels, orientation).unwrap();
        assert_eq!((actual_w, actual_h), (width, height));
        assert_eq!(rgba.len(), pixels.len());
    }
    #[test]
    fn grid_preview_open_failures_and_no_video() {
        assert!(
            FfmpegSource::open(Path::new("definitely-missing-grid-preview.mp4"), [32, 32]).is_err()
        );
        // A tiny PCM WAV: parsing succeeds, but no video decoder may be opened.
        let directory = tempfile::tempdir().unwrap();
        let wav = directory.path().join("audio.wav");
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&38u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8000u32.to_le_bytes());
        bytes.extend_from_slice(&16000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
        std::fs::write(&wav, bytes).unwrap();
        assert!(
            FfmpegSource::open(&wav, [32, 32])
                .err()
                .unwrap()
                .contains("video stream not found")
        );
    }
}
