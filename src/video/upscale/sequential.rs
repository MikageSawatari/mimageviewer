//! One decoder owns the entire source. Only output encoders have segment lifetimes.
use super::super::manifest::DecoderThreads;
use super::*;
use sha2::{Digest, Sha256};
use std::io::Read;

// Kept at 1 for the 1.984 MJPEG frame fill: data written before the fill
// always stops before the first undecodable packet, so it stays a valid
// prefix of the new decode (section 12.6).
// Same-size RGBA conversion is unchanged; segments with different-sized frames
// previously failed, so completed segments remain a valid prefix (section 13.7).
const PROCESSING_VERSION: u32 = 1;
pub(super) type FrameUpscaler<'a> =
    dyn Fn(&DynamicImage, &Arc<AtomicBool>) -> Result<egui::ColorImage, String> + 'a;

pub(super) struct SequentialVideoInput {
    input: ffmpeg::format::context::Input,
    decoder: ffmpeg::decoder::Video,
    stream_index: usize,
    draining: bool,
    mjpeg_layout: MjpegFrameLayout,
    previous_frame: Option<ffmpeg::frame::Video>,
    replaced_frames: u64,
}

impl SequentialVideoInput {
    pub(super) fn open(path: &Path) -> Result<Self, String> {
        let input = ffmpeg::format::input(path).map_err(|e| format!("動画を開けません: {e}"))?;
        let stream = input
            .streams()
            .best(ffmpeg::media::Type::Video)
            .ok_or("動画ストリームが見つかりません")?;
        let stream_index = stream.index();
        let mut context = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
            .map_err(|e| format!("動画パラメータを読めません: {e}"))?;
        // Preserve packet timestamps in stream units. The same automatic decoder
        // setup is used both for new frames and for the resume prefix.
        unsafe {
            let raw = &mut *context.as_mut_ptr();
            raw.pkt_timebase = stream.time_base().into();
            raw.thread_count = 0;
            raw.thread_type = ffmpeg::ffi::FF_THREAD_FRAME | ffmpeg::ffi::FF_THREAD_SLICE;
        }
        let decoder = context
            .decoder()
            .video()
            .map_err(|e| format!("動画デコーダを開けません: {e}"))?;
        let mjpeg_layout = unsafe {
            let raw = &*decoder.as_ptr();
            let builtin_mjpeg = !raw.codec.is_null()
                && is_builtin_mjpeg_decoder(
                    raw.codec_id,
                    std::ffi::CStr::from_ptr((*raw.codec).name).to_bytes(),
                );
            // Capture before send_packet can change the decoder dimensions.
            let container_height = if raw.coded_height == 0 {
                raw.height
            } else {
                raw.coded_height
            };
            MjpegFrameLayout::new(builtin_mjpeg, container_height)
        };
        Ok(Self {
            input,
            decoder,
            stream_index,
            draining: false,
            mjpeg_layout,
            previous_frame: None,
            replaced_frames: 0,
        })
    }

    pub(super) fn compatibility(&self, fingerprint: String) -> DecodeCompatibility {
        unsafe {
            let raw = &*self.decoder.as_ptr();
            DecodeCompatibility {
                ffmpeg_fingerprint: fingerprint,
                decoder_name: std::ffi::CStr::from_ptr((*raw.codec).name)
                    .to_string_lossy()
                    .into_owned(),
                requested_threads: Some(DecoderThreads {
                    count: 0,
                    kind: ffmpeg::ffi::FF_THREAD_FRAME | ffmpeg::ffi::FF_THREAD_SLICE,
                }),
                resolved_threads: Some(DecoderThreads {
                    count: raw.thread_count,
                    kind: raw.active_thread_type,
                }),
                // Some decoders keep count=0 and choose internally. Do not
                // interpret that as a resolved count of one.
                logical_cpu_count: Some(ffmpeg::ffi::av_cpu_count()),
                processing_version: PROCESSING_VERSION,
            }
        }
    }

    pub(super) fn next_frame(
        &mut self,
        cancel: &Arc<AtomicBool>,
    ) -> Result<Option<ffmpeg::frame::Video>, String> {
        loop {
            check_cancel(cancel)?;
            let mut frame = ffmpeg::frame::Video::empty();
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => {
                    if self.mjpeg_layout == MjpegFrameLayout::Progressive {
                        self.previous_frame = Some(reference_video_frame(&frame)?);
                    } else {
                        self.previous_frame = None;
                    }
                    return Ok(Some(frame));
                }
                Err(ffmpeg::Error::Eof) => return Ok(None),
                Err(ffmpeg::Error::Other { errno }) if errno == FFMPEG_EAGAIN && !self.draining => {
                }
                Err(e) => return Err(format!("動画フレームのデコードに失敗しました: {e}")),
            }
            loop {
                check_cancel(cancel)?;
                let mut packet = ffmpeg::Packet::empty();
                match packet.read(&mut self.input) {
                    Ok(()) => {
                        if packet.stream() != self.stream_index {
                            continue;
                        }
                        // No seek and no rescale to decoder.time_base().
                        self.mjpeg_layout
                            .observe_packet(packet.data().unwrap_or_default());
                        if let Err(e) = self.decoder.send_packet(&packet) {
                            if can_replace_mjpeg_packet(
                                self.mjpeg_layout,
                                self.previous_frame.is_some(),
                                e,
                            ) {
                                let repeated = reference_video_frame(
                                    self.previous_frame.as_ref().expect("previous MJPEG frame"),
                                )?;
                                self.replaced_frames += 1;
                                if self.replaced_frames <= 5 || self.replaced_frames % 100 == 0 {
                                    crate::logger::log(format!(
                                        "[VideoUpscale] replaced InvalidData MJPEG packet with previous frame: count={}",
                                        self.replaced_frames
                                    ));
                                }
                                return Ok(Some(repeated));
                            }
                            return Err(format!("動画パケットのデコード投入に失敗しました: {e}"));
                        }
                    }
                    Err(ffmpeg::Error::Eof) => {
                        self.decoder
                            .send_eof()
                            .map_err(|e| format!("デコーダのflushに失敗しました: {e}"))?;
                        self.draining = true;
                    }
                    Err(e) => return Err(format!("動画パケットの読み込みに失敗しました: {e}")),
                }
                break;
            }
        }
    }
}

fn is_builtin_mjpeg_decoder(codec_id: ffmpeg::ffi::AVCodecID, name: &[u8]) -> bool {
    codec_id == ffmpeg::ffi::AVCodecID::AV_CODEC_ID_MJPEG && name == b"mjpeg"
}

/// MJPEG's output AVFrame flags cannot identify fields: mjpegdec unrefs the
/// picture after setting them. Decide once from the first JPEG SOF instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MjpegFrameLayout {
    Unclassified { container_height: u32 },
    Progressive,
    NotEligible,
}

impl MjpegFrameLayout {
    fn new(builtin_mjpeg: bool, container_height: i32) -> Self {
        if builtin_mjpeg && container_height > 0 {
            Self::Unclassified {
                container_height: container_height as u32,
            }
        } else {
            Self::NotEligible
        }
    }

    fn observe_packet(&mut self, packet: &[u8]) {
        let Self::Unclassified { container_height } = *self else {
            return;
        };
        *self = match jpeg_first_sof_height(packet) {
            Some(height)
                if height > 0 && u64::from(height) * 4 >= u64::from(container_height) * 3 =>
            {
                Self::Progressive
            }
            _ => Self::NotEligible,
        };
    }
}

/// Walk length-delimited JPEG headers only. Never search entropy-coded pixels
/// (or APP payloads) for bytes that merely look like SOF markers.
fn jpeg_first_sof_height(packet: &[u8]) -> Option<u16> {
    if !packet.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut offset = 2;
    loop {
        if *packet.get(offset)? != 0xff {
            return None;
        }
        while *packet.get(offset)? == 0xff {
            offset += 1;
        }
        let marker = *packet.get(offset)?;
        offset += 1;
        match marker {
            0x00 | 0xd8 | 0xd9 | 0xda => return None,
            0x01 | 0xd0..=0xd7 => continue, // Standalone markers have no length.
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes([
            *packet.get(offset)?,
            *packet.get(offset + 1)?,
        ]));
        if length < 2 {
            return None;
        }
        let segment = packet.get(offset..offset.checked_add(length)?)?;
        // SOF0/1/2/3 and SOF48: the SOF cases decoded by bundled mjpegdec.
        if matches!(marker, 0xc0..=0xc3 | 0xf7) {
            if segment.len() < 8
                || segment[7] == 0
                || segment.len() < 8 + 3 * usize::from(segment[7])
            {
                return None;
            }
            return Some(u16::from_be_bytes([segment[3], segment[4]]));
        }
        offset += length;
    }
}

fn can_replace_mjpeg_packet(
    layout: MjpegFrameLayout,
    has_previous: bool,
    error: ffmpeg::Error,
) -> bool {
    layout == MjpegFrameLayout::Progressive && has_previous && error == ffmpeg::Error::InvalidData
}

/// Hold a buffer reference, never Video::clone()'s full pixel copy.
fn reference_video_frame(frame: &ffmpeg::frame::Video) -> Result<ffmpeg::frame::Video, String> {
    let mut reference = ffmpeg::frame::Video::empty();
    let result = unsafe { ffmpeg::ffi::av_frame_ref(reference.as_mut_ptr(), frame.as_ptr()) };
    if result < 0 {
        return Err(format!(
            "動画フレームの参照を保持できません: {}",
            ffmpeg::Error::from(result)
        ));
    }
    Ok(reference)
}

pub(super) fn check_cancel(cancel: &Arc<AtomicBool>) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("キャンセルされました".to_owned())
    } else {
        Ok(())
    }
}

fn pause_at_boundary(
    job: &VideoUpscaleJob,
    cancel: &Arc<AtomicBool>,
    pause_ai_hold: &dyn Fn(bool),
) -> Result<(), String> {
    check_cancel(cancel)?;
    if job.pause_requested() {
        pause_ai_hold(true);
        job.paused_idle.store(true, Ordering::Release);
        while job.pause_requested() && !cancel.load(Ordering::Relaxed) {
            // Only the worker waits, with no encoder or prepared AI route.
            thread::sleep(Duration::from_millis(25));
        }
        if !cancel.load(Ordering::Relaxed) {
            pause_ai_hold(false);
        }
        job.paused_idle.store(false, Ordering::Release);
    }
    check_cancel(cancel)
}

/// Hash tight native pixels, never the alignment padding or an RGBA conversion.
pub(super) fn frame_sha256(frame: &ffmpeg::frame::Video) -> Result<String, String> {
    unsafe {
        let raw = &*frame.as_ptr();
        let format: ffmpeg::ffi::AVPixelFormat = frame.format().into();
        let size = ffmpeg::ffi::av_image_get_buffer_size(format, raw.width, raw.height, 1);
        if size < 0 {
            return Err("cannot hash decoded pixel format".to_owned());
        }
        let mut pixels = vec![0_u8; size as usize];
        let copied = ffmpeg::ffi::av_image_copy_to_buffer(
            pixels.as_mut_ptr(),
            size,
            raw.data.as_ptr() as *const *const u8,
            raw.linesize.as_ptr(),
            format,
            raw.width,
            raw.height,
            1,
        );
        if copied < 0 {
            return Err("cannot copy decoded pixels for hash".to_owned());
        }
        let mut hash = Sha256::new();
        hash.update(raw.format.to_le_bytes());
        hash.update(raw.width.to_le_bytes());
        hash.update(raw.height.to_le_bytes());
        hash.update(&pixels[..copied as usize]);
        Ok(format!("{:x}", hash.finalize()))
    }
}

/// Resolve the actual loaded modules (tests can have DLLs on PATH), not a
/// potentially different copy under vendor/ or alongside the executable.
#[cfg(windows)]
fn loaded_dll_path(name: &str) -> Result<PathBuf, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    let name_utf16: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    let module = unsafe { GetModuleHandleW(windows::core::PCWSTR(name_utf16.as_ptr())) }
        .map_err(|e| format!("cannot locate loaded FFmpeg DLL {name}: {e}"))?;
    let mut path = vec![0_u16; 32768];
    let len = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    if len == 0 || len >= path.len() {
        return Err(format!("cannot locate loaded FFmpeg DLL {name}"));
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&path[..len])))
}

#[cfg(not(windows))]
fn loaded_dll_path(name: &str) -> Result<PathBuf, String> {
    Err(format!(
        "bundled FFmpeg DLL fingerprint requires Windows: {name}"
    ))
}

pub(super) fn ffmpeg_fingerprint(cancel: &Arc<AtomicBool>) -> Result<String, String> {
    crate::video::ffmpeg_loader::ensure_modules_loaded()?;
    let mut combined = Sha256::new();
    for name in [
        "avcodec-61.dll",
        "avformat-61.dll",
        "avutil-59.dll",
        "avfilter-10.dll",
        "swscale-8.dll",
        "swresample-5.dll",
    ] {
        let path = loaded_dll_path(name)?;
        let mut file =
            fs::File::open(&path).map_err(|e| format!("cannot hash {}: {e}", path.display()))?;
        let mut hash = Sha256::new();
        let mut buffer = [0_u8; 64 * 1024];
        loop {
            check_cancel(cancel)?;
            let len = file
                .read(&mut buffer)
                .map_err(|e| format!("cannot hash {}: {e}", path.display()))?;
            if len == 0 {
                break;
            }
            hash.update(&buffer[..len]);
        }
        combined.update(name.as_bytes());
        combined.update(hash.finalize());
    }
    Ok(format!("{:x}", combined.finalize()))
}

pub(super) fn sequential_plan_matches(
    plan: &SegmentPlan,
    job: &VideoUpscaleJob,
    decode: &DecodeCompatibility,
    frames: u64,
) -> bool {
    plan.validate_sequential().is_ok()
        && plan.decode.as_ref() == Some(decode)
        && plan.frames_per_segment == Some(frames)
        && plan.output_fps == Some(TimeBase::new(job.info.fps_num, job.info.fps_den))
}

fn reset_segment_files(work_dir: &Path) -> Result<(), String> {
    let dir = segments_dir_for(work_dir);
    // Do not follow a junction supplied in place of either owned directory.
    for path in [work_dir, dir.as_path()] {
        let metadata = fs::symlink_metadata(path)
            .map_err(|e| format!("cannot inspect segment directory: {e}"))?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err("segment directory is a reparse point".to_owned());
            }
        }
        if metadata.file_type().is_symlink() {
            return Err("segment directory is a link".to_owned());
        }
    }
    for entry in fs::read_dir(&dir).map_err(|e| format!("cannot list segment files: {e}"))? {
        let entry = entry.map_err(|e| format!("cannot list segment file: {e}"))?;
        let kind = entry
            .file_type()
            .map_err(|e| format!("cannot inspect segment file: {e}"))?;
        if kind.is_file() || kind.is_symlink() {
            fs::remove_file(entry.path()).map_err(|e| format!("cannot remove old segment: {e}"))?;
        }
    }
    Ok(())
}

pub(super) fn ensure_plan(
    job: &VideoUpscaleJob,
    manifest: &mut JobManifest,
    work_dir: &Path,
    decode: DecodeCompatibility,
    frames: u64,
    loaded: bool,
    notify: &dyn Fn(String),
) -> Result<(), String> {
    if frames == 0 || !decode.is_valid() {
        return Err("invalid sequential decode conditions".to_owned());
    }
    if let Some(plan) = &manifest.plan {
        if plan.strategy == SegmentPlanStrategy::SequentialDecode {
            plan.validate_sequential()?;
            // A malformed new manifest must never be mistaken for an old plan,
            // even if its compatibility conditions also differ.
            manifest.reusable_segments(work_dir)?;
            if sequential_plan_matches(plan, job, &decode, frames) {
                return Ok(());
            }
        }
    }
    if loaded {
        reset_segment_files(work_dir)?;
        let message = "以前の途中データは使えないため最初から処理します".to_owned();
        crate::logger::log(format!("[VideoUpscale] {message}"));
        notify(message);
    }
    manifest.segments.clear();
    manifest.progress.completed_frames = 0;
    manifest.progress.next_output_frame_index = 0;
    manifest.plan = Some(SegmentPlan {
        strategy: SegmentPlanStrategy::SequentialDecode,
        state: SegmentPlanState::Planning,
        scan_progress_pts: None,
        segments: Vec::new(),
        decode: Some(decode),
        frames_per_segment: Some(frames),
        output_fps: Some(TimeBase::new(job.info.fps_num, job.info.fps_den)),
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_segmented_video_only(
    job: &VideoUpscaleJob,
    final_part_path: &Path,
    source: &mut SequentialVideoInput,
    decode: DecodeCompatibility,
    upscale: &FrameUpscaler<'_>,
    frames_per_segment: u64,
    cancel: &Arc<AtomicBool>,
    progress: &VideoUpscaleProgressShared,
    notify: &dyn Fn(String),
    pause_ai_hold: &dyn Fn(bool),
) -> Result<FinalizeResult, String> {
    let mut source_frames = SourceFrameObservations::default();
    let result = (|| {
        // Repeat the run-entry check here as well: tests and internal callers
        // must not create directories or rewrite another source's manifest.
        check_work_dir_owner_for_start(&job.source_path)?;
        let work_dir = work_dir_for(&job.source_path);
        fs::create_dir_all(segments_dir_for(&work_dir))
            .map_err(|e| format!("segment作業フォルダを作成できません: {e}"))?;
        let manifest_path = manifest_path_for(&job.source_path);
        let loaded = manifest_path.exists();
        let mut manifest = if loaded {
            JobManifest::load(&manifest_path)
                .map_err(|e| format!("failed to load segment manifest: {e}"))?
        } else {
            create_initial_manifest(job)?
        };
        if !manifest.is_supported_schema() {
            return Err("unsupported segment manifest schema".to_owned());
        }
        if loaded {
            match validate_manifest_matches_job(&manifest, job) {
                Err(ManifestMismatch::SettingsMismatch(detail))
                    if manifest.plan.as_ref().is_none_or(|plan| {
                        plan.strategy != SegmentPlanStrategy::SequentialDecode
                    }) =>
                {
                    // Legacy data is discarded anyway (§9.5); failing here blocked
                    // the promised restart. Leave the reset/notice to ensure_plan.
                    crate::logger::log(format!(
                        "[VideoUpscale] restarting legacy manifest with current settings: {detail}"
                    ));
                    manifest = create_initial_manifest(job)?;
                }
                Err(error) => return Err(error.task_detail()),
                Ok(()) => {}
            }
        }
        ensure_plan(
            job,
            &mut manifest,
            &work_dir,
            decode,
            frames_per_segment,
            loaded,
            notify,
        )?;
        manifest
            .save_atomic(&manifest_path)
            .map_err(|e| format!("failed to save segment manifest: {e}"))?;
        encode_sequential_frames(
            job,
            &mut manifest,
            &manifest_path,
            &work_dir,
            frames_per_segment,
            &mut || source.next_frame(cancel),
            upscale,
            cancel,
            progress,
            &mut source_frames,
            pause_ai_hold,
        )?;
        finalize_segments(job, &manifest, &work_dir, final_part_path, cancel)
    })();
    crate::logger::log(format!(
        "[VideoUpscale] decode finished: replaced_frames={}",
        source.replaced_frames
    ));
    if source.replaced_frames > 0 {
        notify(format!(
            "読めないフレームが {} 枚あったため、直前のフレームで補いました",
            source.replaced_frames
        ));
    }
    if source_frames.resized_frames > 0 {
        let message = format!(
            "大きさの違うフレームが {} 枚あったため、動画の大きさに合わせて引き伸ばしました",
            source_frames.resized_frames
        );
        crate::logger::log(format!("[VideoUpscale] {message}"));
        notify(message);
    }
    result
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SourceFrameFormat {
    pixel: ffmpeg::format::Pixel,
    width: u32,
    height: u32,
}

impl SourceFrameFormat {
    fn of(frame: &ffmpeg::frame::Video) -> Self {
        Self {
            pixel: frame.format(),
            width: frame.width(),
            height: frame.height(),
        }
    }
}

impl std::fmt::Display for SourceFrameFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(descriptor) = self.pixel.descriptor() {
            write!(f, "{}", descriptor.name())?;
        } else {
            write!(f, "{:?}", self.pixel)?;
        }
        write!(f, " {}x{}", self.width, self.height)
    }
}

/// Per decode run, including the reusable prefix; independent of encoder lifetime.
#[derive(Default)]
struct SourceFrameObservations {
    previous: Option<SourceFrameFormat>,
    changes: u64,
    resized_frames: u64,
}

impl SourceFrameObservations {
    fn observe(&mut self, frame: &ffmpeg::frame::Video, index: u64, width: u32, height: u32) {
        let current = SourceFrameFormat::of(frame);
        if let Some(previous) = self.previous {
            if previous != current {
                self.changes += 1;
                if self.changes <= 5 || self.changes % 100 == 0 {
                    crate::logger::log(format!(
                        "[VideoUpscale] source frame changed at frame {index}: {previous} -> {current}"
                    ));
                }
            }
        }
        self.previous = Some(current);
        if current.width != width || current.height != height {
            self.resized_frames += 1;
        }
    }
}

/// Normalizes every source frame to the job's fixed AI input dimensions.
struct SourceRgbaConverter {
    input: SourceFrameFormat,
    width: u32,
    height: u32,
    scaler: ffmpeg::software::scaling::Context,
}

impl SourceRgbaConverter {
    fn new(
        frame: &ffmpeg::frame::Video,
        index: u64,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let input = SourceFrameFormat::of(frame);
        let scaler = Self::create_scaler(input, index, width, height)?;
        Ok(Self {
            input,
            width,
            height,
            scaler,
        })
    }

    fn create_scaler(
        input: SourceFrameFormat,
        index: u64,
        width: u32,
        height: u32,
    ) -> Result<ffmpeg::software::scaling::Context, String> {
        ffmpeg::software::scaling::Context::get(
            input.pixel,
            input.width,
            input.height,
            ffmpeg::format::Pixel::RGBA,
            width,
            height,
            ffmpeg::software::scaling::flag::Flags::BILINEAR,
        )
        .map_err(|e| {
            format!(
                "RGBA変換の初期化に失敗しました (frame {index}, {input} -> RGBA {width}x{height}): {e}"
            )
        })
    }

    fn convert(
        &mut self,
        frame: &ffmpeg::frame::Video,
        index: u64,
    ) -> Result<ffmpeg::frame::Video, String> {
        let input = SourceFrameFormat::of(frame);
        if self.input != input {
            self.scaler = Self::create_scaler(input, index, self.width, self.height)?;
            self.input = input;
        }
        let mut rgba =
            ffmpeg::frame::Video::new(ffmpeg::format::Pixel::RGBA, self.width, self.height);
        self.scaler.run(frame, &mut rgba).map_err(|e| {
            format!(
                "RGBA変換に失敗しました (frame {index}, {input} -> RGBA {}x{}): {e}",
                self.width, self.height
            )
        })?;
        Ok(rgba)
    }
}

#[allow(clippy::too_many_arguments)]
fn encode_sequential_frames(
    job: &VideoUpscaleJob,
    manifest: &mut JobManifest,
    manifest_path: &Path,
    work_dir: &Path,
    frames_per_segment: u64,
    next_frame: &mut dyn FnMut() -> Result<Option<ffmpeg::frame::Video>, String>,
    upscale: &FrameUpscaler<'_>,
    cancel: &Arc<AtomicBool>,
    progress: &VideoUpscaleProgressShared,
    source_frames: &mut SourceFrameObservations,
    pause_ai_hold: &dyn Fn(bool),
) -> Result<(), String> {
    let prefix = manifest.reusable_segments(&work_dir)?;
    let skip_frames = prefix.frames;
    let complete = prefix.complete;
    let reusable: Vec<_> = prefix.segments.into_iter().cloned().collect();
    progress.frames_done.store(skip_frames, Ordering::Relaxed);
    progress
        .rate_base_frames
        .store(skip_frames, Ordering::Relaxed);
    progress.elapsed_ms.store(0, Ordering::Relaxed);
    pause_at_boundary(job, cancel, pause_ai_hold)?;
    if complete {
        return Ok(());
    }

    let started = Instant::now();
    let mut frame_index = 0_u64;
    let mut skip_segment = 0;
    let mut segment_index = reusable.len() as u32;
    let mut encoder: Option<SegmentEncoder> = None;
    while let Some(frame) = next_frame()? {
        source_frames.observe(&frame, frame_index, job.info.width, job.info.height);
        check_cancel(cancel)?;
        if frame_index < skip_frames {
            let segment = &reusable[skip_segment];
            if frame_index == segment.output_frame_start
                && Some(frame_sha256(&frame)?) != segment.first_frame_sha256
            {
                return Err(format!(
                    "sequential resume frame hash mismatch at frame {frame_index}; 途中データは残しています。「この動画のアップスケールを削除」でやり直してください"
                ));
            }
            frame_index += 1;
            if frame_index == segment.output_frame_start + segment.output_frame_count {
                skip_segment += 1;
                pause_at_boundary(job, cancel, pause_ai_hold)?;
            }
            continue; // No AI, encoder, or RGBA conversion during prefix decode.
        }
        if encoder.is_none() {
            // Entries beyond the reusable prefix are superseded only when we
            // reach new work. A failed prefix check leaves all old data intact.
            manifest
                .segments
                .retain(|entry| entry.index < segment_index);
            encoder = Some(SegmentEncoder::open(
                job,
                &work_dir,
                segment_index,
                frame_index,
                &frame,
            )?);
        }
        let current = encoder.as_mut().expect("segment encoder exists");
        current.push(job, &frame, upscale, cancel)?;
        frame_index += 1;
        progress.frames_done.store(frame_index, Ordering::Relaxed);
        progress
            .elapsed_ms
            .store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
        if current.count == frames_per_segment {
            let entry = encoder.take().expect("full segment").finish(false)?;
            commit_segment(manifest, &manifest_path, entry)?;
            segment_index = segment_index
                .checked_add(1)
                .ok_or("too many video segments")?;
            pause_at_boundary(job, cancel, pause_ai_hold)?;
        }
    }
    check_cancel(cancel)?;
    if frame_index < skip_frames {
        return Err(format!(
            "sequential resume reached EOF after {frame_index} frames, expected {skip_frames}; 途中データは残しています。「この動画のアップスケールを削除」でやり直してください"
        ));
    }
    if frame_index == 0 {
        return Err("動画からフレームを復号できませんでした".to_owned());
    }
    if let Some(current) = encoder.take() {
        commit_segment(manifest, &manifest_path, current.finish(true)?)?;
    } else {
        // EOF exactly on a boundary: the next index follows either the
        // validated reusable prefix or the segment just committed. Manifest
        // storage order need not be index order, especially after resume.
        manifest
            .segments
            .retain(|entry| entry.index < segment_index);
        let last_index = segment_index
            .checked_sub(1)
            .ok_or("missing last sequential segment")?;
        let last = manifest
            .segments
            .iter_mut()
            .find(|entry| entry.index == last_index && entry.state == SegmentState::Done)
            .ok_or("missing last sequential segment")?;
        last.eof = Some(true);
    }
    manifest.plan.as_mut().expect("sequential plan").state = SegmentPlanState::Complete;
    manifest
        .save_atomic(&manifest_path)
        .map_err(|e| format!("failed to save EOF manifest: {e}"))?;
    Ok(())
}

fn commit_segment(
    manifest: &mut JobManifest,
    path: &Path,
    entry: SegmentEntry,
) -> Result<(), String> {
    manifest.progress.completed_frames = entry.output_frame_start + entry.output_frame_count;
    manifest.progress.next_output_frame_index = manifest.progress.completed_frames;
    upsert_segment_entry(manifest, entry);
    manifest
        .save_atomic(path)
        .map_err(|e| format!("failed to save segment manifest: {e}"))
}

struct SegmentEncoder {
    output: ffmpeg::format::context::Output,
    encoder: ffmpeg::encoder::Video,
    rgba_converter: SourceRgbaConverter,
    encode_scaler: ffmpeg::software::scaling::Context,
    stream_index: usize,
    encoder_time_base: ffmpeg::Rational,
    mux_time_base: ffmpeg::Rational,
    part_path: PathBuf,
    final_path: PathBuf,
    index: u32,
    start: u64,
    count: u64,
    first_hash: String,
    source_start_pts: i64,
    source_last_pts: i64,
}

impl SegmentEncoder {
    fn open(
        job: &VideoUpscaleJob,
        work_dir: &Path,
        index: u32,
        start: u64,
        frame: &ffmpeg::frame::Video,
    ) -> Result<Self, String> {
        let part_path = segment_part_path(work_dir, index);
        let final_path = segment_path(work_dir, index);
        let _ = fs::remove_file(&part_path);
        let (out_w, out_h) = job.info.output_size(job.options.scale);
        let encoder_format = job.options.quality.pixel_format();
        let rgba_converter =
            SourceRgbaConverter::new(frame, start, job.info.width, job.info.height)?;
        let encode_scaler = ffmpeg::software::scaling::Context::get(
            ffmpeg::format::Pixel::RGBA,
            out_w,
            out_h,
            encoder_format,
            out_w,
            out_h,
            ffmpeg::software::scaling::flag::Flags::BICUBIC,
        )
        .map_err(|e| format!("エンコード色変換の初期化に失敗しました: {e}"))?;
        let codec = ffmpeg::codec::encoder::find_by_name("libsvtav1")
            .ok_or("libsvtav1 encoder が FFmpeg build に見つかりません")?;
        let mut output = ffmpeg::format::output_as(&part_path, "matroska")
            .map_err(|e| format!("出力を作成できません: {e}"))?;
        let global_header = output
            .format()
            .flags()
            .contains(ffmpeg::format::flag::Flags::GLOBAL_HEADER);
        let encoder_time_base = ffmpeg::Rational(job.info.fps_den, job.info.fps_num);
        let stream_index;
        let encoder = {
            let mut stream = output
                .add_stream(codec)
                .map_err(|e| format!("出力ストリームの作成に失敗しました: {e}"))?;
            stream_index = stream.index();
            stream.set_time_base(encoder_time_base);
            let mut enc = ffmpeg::codec::context::Context::new_with_codec(codec)
                .encoder()
                .video()
                .map_err(|e| format!("AV1エンコーダの作成に失敗しました: {e}"))?;
            enc.set_width(out_w);
            enc.set_height(out_h);
            enc.set_format(encoder_format);
            enc.set_time_base(encoder_time_base);
            enc.set_frame_rate(Some((job.info.fps_num, job.info.fps_den)));
            enc.set_gop(gop_frames_for_fps(job.info.fps_num, job.info.fps_den));
            if global_header {
                enc.set_flags(ffmpeg::codec::flag::Flags::GLOBAL_HEADER);
            }
            let mut options = ffmpeg::Dictionary::new();
            options.set("crf", &job.options.quality.crf().to_string());
            options.set("preset", &job.options.quality.preset().to_string());
            options.set("film-grain", "0");
            let opened = enc
                .open_as_with(codec, options)
                .map_err(|e| format!("AV1エンコーダを開けません: {e}"))?;
            stream.copy_parameters_from_context(&opened);
            opened
        };
        output
            .write_header()
            .map_err(|e| format!("出力ヘッダの書き込みに失敗しました: {e}"))?;
        let mux_time_base = output
            .stream(stream_index)
            .ok_or("出力ストリームを取得できません")?
            .time_base();
        Ok(Self {
            output,
            encoder,
            rgba_converter,
            encode_scaler,
            stream_index,
            encoder_time_base,
            mux_time_base,
            part_path,
            final_path,
            index,
            start,
            count: 0,
            first_hash: frame_sha256(frame)?,
            source_start_pts: frame.pts().unwrap_or(0),
            source_last_pts: 0,
        })
    }

    fn push(
        &mut self,
        job: &VideoUpscaleJob,
        frame: &ffmpeg::frame::Video,
        upscale: &FrameUpscaler<'_>,
        cancel: &Arc<AtomicBool>,
    ) -> Result<(), String> {
        check_cancel(cancel)?;
        let rgba = self
            .rgba_converter
            .convert(frame, self.start + self.count)?;
        let input = dynamic_image_from_rgba_frame(&rgba)?;
        let upscaled = upscale(&input, cancel)?;
        check_cancel(cancel)?;
        let out = output_rgba_frame(upscaled, job.options.scale)?;
        let (width, height) = job.info.output_size(job.options.scale);
        if out.width() != width || out.height() != height {
            return Err("AI output dimensions differ from job".to_owned());
        }
        let mut yuv = ffmpeg::frame::Video::new(job.options.quality.pixel_format(), width, height);
        self.encode_scaler
            .run(&out, &mut yuv)
            .map_err(|e| format!("エンコード色変換に失敗しました: {e}"))?;
        yuv.set_pts(Some(self.count as i64));
        self.encoder
            .send_frame(&yuv)
            .map_err(|e| format!("エンコーダへのフレーム投入に失敗しました: {e}"))?;
        drain_encoder(
            &mut self.encoder,
            &mut self.output,
            self.stream_index,
            self.encoder_time_base,
            self.mux_time_base,
        )?;
        self.source_last_pts = frame.pts().unwrap_or(0);
        self.count += 1;
        Ok(())
    }

    fn finish(mut self, eof: bool) -> Result<SegmentEntry, String> {
        self.encoder
            .send_eof()
            .map_err(|e| format!("エンコーダのflushに失敗しました: {e}"))?;
        drain_encoder(
            &mut self.encoder,
            &mut self.output,
            self.stream_index,
            self.encoder_time_base,
            self.mux_time_base,
        )?;
        self.output
            .write_trailer()
            .map_err(|e| format!("出力trailerの書き込みに失敗しました: {e}"))?;
        let total_pts_ticks = rescale_ticks(
            self.count as i64,
            time_base_from_rational(self.encoder_time_base),
            time_base_from_rational(self.mux_time_base),
        );
        // Close the muxer/file before validation and publication (Windows).
        drop(self.encoder);
        drop(self.output);
        validate_segment_file(&self.part_path)?;
        fs::rename(&self.part_path, &self.final_path)
            .map_err(|e| format!("failed to publish segment file: {e}"))?;
        let metadata = fs::metadata(&self.final_path)
            .map_err(|e| format!("failed to read segment metadata: {e}"))?;
        Ok(SegmentEntry {
            index: self.index,
            path: PathBuf::from("segments").join(segment_file_name(self.index)),
            state: SegmentState::Done,
            output_frame_start: self.start,
            output_frame_count: self.count,
            output_total_pts_ticks: total_pts_ticks,
            output_time_base: time_base_from_rational(self.mux_time_base),
            source_start_pts: self.source_start_pts,
            source_last_pts: self.source_last_pts,
            size: metadata.len(),
            mtime_unix_ms: file_mtime_unix_ms(&metadata),
            worker_id: None,
            worker_pid: None,
            worker_started_unix_ms: None,
            first_frame_sha256: Some(self.first_hash),
            eof: Some(eof),
        })
    }
}

#[cfg(test)]
pub(super) fn test_decode_compatibility() -> DecodeCompatibility {
    DecodeCompatibility {
        ffmpeg_fingerprint: "test-dll-fingerprint".to_owned(),
        decoder_name: "mpeg2video".to_owned(),
        requested_threads: Some(DecoderThreads { count: 0, kind: 3 }),
        resolved_threads: Some(DecoderThreads { count: 16, kind: 1 }),
        logical_cpu_count: Some(16),
        processing_version: PROCESSING_VERSION,
    }
}

#[cfg(test)]
pub(super) fn test_sequential_plan(job: &VideoUpscaleJob) -> SegmentPlan {
    SegmentPlan {
        strategy: SegmentPlanStrategy::SequentialDecode,
        state: SegmentPlanState::Planning,
        scan_progress_pts: None,
        segments: Vec::new(),
        decode: Some(test_decode_compatibility()),
        frames_per_segment: Some(segment_frames_for_fps(job.info.fps_num, job.info.fps_den)),
        output_fps: Some(TimeBase::new(job.info.fps_num, job.info.fps_den)),
    }
}

#[cfg(test)]
#[path = "sequential_tests.rs"]
mod tests;
