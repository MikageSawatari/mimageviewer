use super::*;
use std::cell::RefCell;
use std::sync::mpsc;

fn fixture_job(dir: &Path, name: &str) -> VideoUpscaleJob {
    ffmpeg::init().unwrap();
    let fixture_dir = if name == "valid-variable-timing-mpeg2.ts" || name.starts_with("mjpeg-") {
        "testdata/video-upscale"
    } else {
        "testdata/mpeg-keyframe-seek"
    };
    let source = dir.join(name);
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(fixture_dir)
            .join(name),
        &source,
    )
    .unwrap();
    let mut job = super::super::tests::test_job(None);
    job.info = probe_video_info(&source).unwrap();
    job.source_path = source.clone();
    job.output_path = derived_video_path_for(&source);
    job.sidecar_path = derived_sidecar_path_for(&source);
    job.options.quality = VideoUpscaleQuality::Q5;
    job
}

const DAMAGED_MJPEG_FRAMES: [usize; 7] = [7, 11, 12, 13, 19, 20, 29];

fn mjpeg_expected_frames(clean: &Path) -> Vec<ffmpeg::frame::Video> {
    let mut frames = full_decode(clean);
    assert_eq!(frames.len(), 30);
    for index in DAMAGED_MJPEG_FRAMES {
        frames[index] = reference_video_frame(&frames[index - 1]).unwrap();
    }
    frames
}

#[test]
fn mjpeg_replacement_is_limited_to_builtin_progressive_after_first_frame() {
    use ffmpeg::ffi::AVCodecID::*;
    assert!(is_builtin_mjpeg_decoder(AV_CODEC_ID_MJPEG, b"mjpeg"));
    for (id, name) in [
        (AV_CODEC_ID_H264, b"h264".as_slice()),
        (AV_CODEC_ID_MPEG2VIDEO, b"mpeg2video".as_slice()),
        (AV_CODEC_ID_MJPEGB, b"mjpegb".as_slice()),
        (AV_CODEC_ID_MJPEG, b"mjpeg_cuvid".as_slice()),
    ] {
        assert!(!is_builtin_mjpeg_decoder(id, name));
    }
    for layout in [
        MjpegFrameLayout::Unclassified {
            container_height: 480,
        },
        MjpegFrameLayout::Progressive,
        MjpegFrameLayout::NotEligible,
    ] {
        for previous in [false, true] {
            assert_eq!(
                can_replace_mjpeg_packet(layout, previous, ffmpeg::Error::InvalidData),
                layout == MjpegFrameLayout::Progressive && previous
            );
        }
    }
    assert!(!can_replace_mjpeg_packet(
        MjpegFrameLayout::Progressive,
        true,
        ffmpeg::Error::Eof
    ));
    assert!(!can_replace_mjpeg_packet(
        MjpegFrameLayout::Progressive,
        true,
        ffmpeg::Error::Other {
            errno: FFMPEG_EAGAIN
        }
    ));
}

fn jpeg_sof_header(marker: u8, height: u16) -> Vec<u8> {
    let [high, low] = height.to_be_bytes();
    vec![
        0xff, 0xd8, 0xff, marker, 0, 11, 8, high, low, 2, 128, 1, 1, 0x11, 0,
    ]
}

#[test]
fn mjpeg_sof_height_classifies_progressive_half_height_and_unknown() {
    for marker in [0xc0, 0xc1, 0xc2, 0xc3, 0xf7] {
        for (height, expected) in [
            (480, MjpegFrameLayout::Progressive),
            (360, MjpegFrameLayout::Progressive),
            (359, MjpegFrameLayout::NotEligible),
            (240, MjpegFrameLayout::NotEligible),
            (0, MjpegFrameLayout::NotEligible),
        ] {
            let packet = jpeg_sof_header(marker, height);
            assert_eq!(jpeg_first_sof_height(&packet), Some(height));
            let mut layout = MjpegFrameLayout::new(true, 480);
            layout.observe_packet(&packet);
            assert_eq!(layout, expected);
        }
    }
    for (builtin, height) in [(false, 480), (true, 0), (true, -1)] {
        let mut layout = MjpegFrameLayout::new(builtin, height);
        layout.observe_packet(&jpeg_sof_header(0xc0, 480));
        assert_eq!(layout, MjpegFrameLayout::NotEligible);
    }
    let mut layout = MjpegFrameLayout::new(true, i32::MAX);
    layout.observe_packet(&jpeg_sof_header(0xc0, u16::MAX));
    assert_eq!(layout, MjpegFrameLayout::NotEligible);
}

#[test]
fn mjpeg_sof_reader_skips_app_payload_and_stops_before_entropy() {
    let fake = jpeg_sof_header(0xc0, 240);
    let actual = jpeg_sof_header(0xc0, 480);
    let mut packet = vec![0xff, 0xd8, 0xff, 0xe1];
    packet.extend_from_slice(&u16::try_from(fake.len() + 2).unwrap().to_be_bytes());
    packet.extend_from_slice(&fake);
    packet.extend_from_slice(&actual[2..]);
    assert_eq!(jpeg_first_sof_height(&packet), Some(480));
    let mut entropy = vec![0xff, 0xd8, 0xff, 0xda, 0, 2];
    entropy.extend_from_slice(&actual[2..]);
    assert_eq!(jpeg_first_sof_height(&entropy), None);
    let mut fill = actual.clone();
    fill.insert(2, 0xff);
    assert_eq!(jpeg_first_sof_height(&fill), Some(480));
}

#[test]
fn mjpeg_sof_missing_truncated_or_malformed_header_disables_replacement() {
    let packet = jpeg_sof_header(0xc0, 480);
    for length in 0..packet.len() {
        assert_eq!(
            jpeg_first_sof_height(&packet[..length]),
            None,
            "length={length}"
        );
        let mut layout = MjpegFrameLayout::new(true, 480);
        layout.observe_packet(&packet[..length]);
        assert_eq!(layout, MjpegFrameLayout::NotEligible);
    }
    for invalid in [
        vec![0xff, 0xd8, 0xff, 0xd9],
        vec![0xff, 0xd8, 0xff, 0xe1, 0, 1],
        vec![0xff, 0xd8, 0xff, 0x00],
    ] {
        assert_eq!(jpeg_first_sof_height(&invalid), None);
    }
    let mut no_components = packet;
    no_components[11] = 0;
    assert_eq!(jpeg_first_sof_height(&no_components), None);
}

#[test]
fn mjpeg_sof_layout_decision_is_not_replaced_by_later_fields_or_packets() {
    for (first, expected) in [
        (jpeg_sof_header(0xc0, 480), MjpegFrameLayout::Progressive),
        (jpeg_sof_header(0xc0, 240), MjpegFrameLayout::NotEligible),
        (vec![], MjpegFrameLayout::NotEligible),
    ] {
        let mut layout = MjpegFrameLayout::new(true, 480);
        layout.observe_packet(&first);
        for later in [jpeg_sof_header(0xc0, 240), jpeg_sof_header(0xc0, 480)] {
            layout.observe_packet(&later);
            assert_eq!(layout, expected);
        }
    }
    let mut packet = jpeg_sof_header(0xc0, 240);
    packet.extend_from_slice(&jpeg_sof_header(0xc0, 480));
    assert_eq!(jpeg_first_sof_height(&packet), Some(240));
}

#[test]
fn mjpeg_two_field_frames_decode_at_container_height_without_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let job = fixture_job(dir.path(), "mjpeg-interlaced-clean.avi");
    let mut source = SequentialVideoInput::open(&job.source_path).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut frames = 0;
    while let Some(frame) = source.next_frame(&cancel).unwrap() {
        assert_eq!((frame.width(), frame.height()), (640, 480));
        assert_ne!(
            frame.data(0)[0],
            frame.data(0)[frame.stride(0)],
            "both fields must be decoded into alternate lines"
        );
        assert_eq!(source.mjpeg_layout, MjpegFrameLayout::NotEligible);
        assert!(source.previous_frame.is_none());
        frames += 1;
    }
    assert_eq!(frames, 6);
    assert_eq!(source.replaced_frames, 0);
}

#[test]
fn mjpeg_second_field_invalid_data_fails_without_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let job = fixture_job(dir.path(), "mjpeg-interlaced-damaged.avi");
    let mut source = SequentialVideoInput::open(&job.source_path).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    for _ in 0..2 {
        let frame = source.next_frame(&cancel).unwrap().unwrap();
        assert_eq!(frame.height(), 480);
    }
    let error = source
        .next_frame(&cancel)
        .err()
        .expect("second field must fail instead of being filled");
    assert!(
        error.contains("動画パケットのデコード投入に失敗しました"),
        "{error}"
    );
    assert_eq!(source.mjpeg_layout, MjpegFrameLayout::NotEligible);
    assert_eq!(source.replaced_frames, 0);
}

#[test]
fn mjpeg_damaged_packets_repeat_previous_pixels_and_keep_packet_count() {
    let dir = tempfile::tempdir().unwrap();
    let clean = fixture_job(dir.path(), "mjpeg-clean.avi");
    let damaged = fixture_job(dir.path(), "mjpeg-damaged.avi");
    let expected = mjpeg_expected_frames(&clean.source_path);
    let mut source = SequentialVideoInput::open(&damaged.source_path).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let mut actual = Vec::new();
    while let Some(frame) = source.next_frame(&cancel).unwrap() {
        actual.push(frame_sha256(&frame).unwrap());
    }
    let mut input = ffmpeg::format::input(&damaged.source_path).unwrap();
    let packets = input
        .packets()
        .filter(|packet| {
            packet.as_ref().unwrap().0.parameters().medium() == ffmpeg::media::Type::Video
        })
        .count();
    assert_eq!(packets, 30);
    assert_eq!(
        actual,
        expected
            .iter()
            .map(|frame| frame_sha256(frame).unwrap())
            .collect::<Vec<_>>()
    );
    assert_eq!(source.replaced_frames, 7);
    for index in DAMAGED_MJPEG_FRAMES {
        assert_eq!(actual[index], actual[index - 1]);
    }
}

#[test]
fn mjpeg_frame_reference_keeps_buffer_without_copying_pixels() {
    ffmpeg::init().unwrap();
    let frame = synthetic_frame(3);
    let reference = reference_video_frame(&frame).unwrap();
    unsafe {
        assert_eq!((*frame.as_ptr()).data[0], (*reference.as_ptr()).data[0]);
    }
    let hash = frame_sha256(&frame).unwrap();
    drop(frame);
    assert_eq!(frame_sha256(&reference).unwrap(), hash);
}

#[test]
fn mjpeg_first_damaged_packet_still_fails_with_detail() {
    let dir = tempfile::tempdir().unwrap();
    let job = fixture_job(dir.path(), "mjpeg-clean.avi");
    let mut bytes = fs::read(&job.source_path).unwrap();
    let offset = bytes
        .windows(10)
        .position(|bytes| &bytes[..4] == b"00dc" && bytes[8..10] == [0xff, 0xd8])
        .unwrap()
        + 8;
    bytes[offset..offset + 600].fill(0);
    fs::write(&job.source_path, bytes).unwrap();
    let mut source = SequentialVideoInput::open(&job.source_path).unwrap();
    let error = source
        .next_frame(&Arc::new(AtomicBool::new(false)))
        .err()
        .unwrap();
    assert!(
        error.contains("動画パケットのデコード投入に失敗しました"),
        "{error}"
    );
    assert_eq!(source.replaced_frames, 0);
}

fn packet_time_extent(path: &Path, medium: ffmpeg::media::Type) -> (f64, f64) {
    let mut input = ffmpeg::format::input(path).unwrap();
    let mut times = Vec::new();
    for packet in input.packets() {
        let (stream, packet) = packet.unwrap();
        if stream.parameters().medium() != medium {
            continue;
        }
        let tb = stream.time_base();
        let scale = tb.numerator() as f64 / tb.denominator() as f64;
        let pts = packet.pts().expect("fixture packet PTS") as f64 * scale;
        times.push((pts, packet.duration() as f64 * scale));
    }
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(times.len() > 1);
    let begin = times[0].0;
    // Packet duration=0 means unspecified, not a zero-length video frame.
    // For CFR video use the measured PTS cadence in that case. Audio durations
    // must remain present, and assert_output separately checks every video PTS.
    let cadence = (times.last().unwrap().0 - begin) / (times.len() - 1) as f64;
    let end = times
        .iter()
        .map(|&(pts, duration)| {
            let duration = if duration > 0.0 {
                duration
            } else {
                assert_eq!(medium, ffmpeg::media::Type::Video);
                cadence
            };
            assert!(duration > 0.0);
            pts + duration
        })
        .fold(f64::NEG_INFINITY, f64::max);
    (begin, end)
}

fn assert_mjpeg_audio_video_duration(job: &VideoUpscaleJob) {
    let output = final_part_path_for(&job.source_path);
    let before_video = packet_time_extent(&job.source_path, ffmpeg::media::Type::Video);
    let before_audio = packet_time_extent(&job.source_path, ffmpeg::media::Type::Audio);
    let after_video = packet_time_extent(&output, ffmpeg::media::Type::Video);
    let after_audio = packet_time_extent(&output, ffmpeg::media::Type::Audio);
    for (before, after) in [(before_video, after_video), (before_audio, after_audio)] {
        assert!(((after.1 - after.0) - (before.1 - before.0)).abs() <= 0.002);
    }
    assert!(((after_video.0 - after_audio.0) - (before_video.0 - before_audio.0)).abs() <= 0.002);
    assert!(((after_video.1 - after_audio.1) - (before_video.1 - before_audio.1)).abs() <= 0.002);
}

#[test]
fn mjpeg_damaged_roundtrip_resume_hashes_timing_and_notice_counts() {
    let started = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let clean = fixture_job(dir.path(), "mjpeg-clean.avi");
    let mut job = fixture_job(dir.path(), "mjpeg-damaged.avi");
    job.options.scale = VideoUpscaleScale::X4;
    let expected: Vec<_> = mjpeg_expected_frames(&clean.source_path)
        .iter()
        .map(|frame| image_hash(&rgba_image(frame)))
        .collect();
    let observed = RefCell::new(Vec::new());
    let upscale = |image: &DynamicImage, cancel: &Arc<AtomicBool>| {
        observed.borrow_mut().push(image_hash(image));
        nearest_upscale(image, cancel)
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    run_with(&job, 10, &upscale, &cancel, &notices).unwrap();
    assert_eq!(*observed.borrow(), expected);
    assert_eq!(
        &*notices.borrow(),
        &["読めないフレームが 7 枚あったため、直前のフレームで補いました"]
    );
    assert_output(&job, 30, None);
    assert_mjpeg_audio_video_duration(&job);
    let output_hashes: Vec<_> = full_decode(&final_part_path_for(&job.source_path))
        .iter()
        .map(|frame| frame_sha256(frame).unwrap())
        .collect();

    // A second run actually stops on the first frame after the committed segment.
    fs::remove_dir_all(work_dir_for(&job.source_path)).unwrap();
    observed.borrow_mut().clear();
    notices.borrow_mut().clear();
    let stop = |image: &DynamicImage, cancel: &Arc<AtomicBool>| {
        if observed.borrow().len() == 10 {
            return Err("fixture boundary stop".into());
        }
        observed.borrow_mut().push(image_hash(image));
        nearest_upscale(image, cancel)
    };
    assert!(
        run_with(&job, 10, &stop, &cancel, &notices)
            .err()
            .unwrap()
            .contains("fixture boundary stop")
    );
    assert_eq!(&*observed.borrow(), &expected[..10]);
    assert_eq!(
        &*notices.borrow(),
        &["読めないフレームが 1 枚あったため、直前のフレームで補いました"]
    );
    let manifest = JobManifest::load(&manifest_path_for(&job.source_path)).unwrap();
    assert_eq!(
        manifest
            .reusable_segments(&work_dir_for(&job.source_path))
            .unwrap()
            .frames,
        10
    );
    observed.borrow_mut().clear();
    notices.borrow_mut().clear();
    run_with(&job, 10, &upscale, &cancel, &notices).unwrap();
    assert_eq!(&*observed.borrow(), &expected[10..]);
    assert_eq!(
        &*notices.borrow(),
        &["読めないフレームが 7 枚あったため、直前のフレームで補いました"]
    );
    let resumed_hashes: Vec<_> = full_decode(&final_part_path_for(&job.source_path))
        .iter()
        .map(|frame| frame_sha256(frame).unwrap())
        .collect();
    assert_eq!(resumed_hashes, output_hashes);
    assert_output(&job, 30, None);
    assert_mjpeg_audio_video_duration(&job);
    notices.borrow_mut().clear();
    run_with(
        &job,
        10,
        &|_, _| panic!("complete retry invoked AI"),
        &cancel,
        &notices,
    )
    .unwrap();
    assert!(
        notices.borrow().is_empty(),
        "complete EOF reuse must not decode or notify again"
    );
    eprintln!(
        "upscale damaged MJPEG: {:.2}s",
        started.elapsed().as_secs_f64()
    );
}

/// Independent full demux/send/drain loop, using the same decoder setup but
/// neither the segmented driver's frame numbering nor its pull decoder loop.
fn full_decode(path: &Path) -> Vec<ffmpeg::frame::Video> {
    let SequentialVideoInput {
        mut input,
        mut decoder,
        stream_index,
        ..
    } = SequentialVideoInput::open(path).unwrap();
    let mut frames = Vec::new();
    let mut receive = |decoder: &mut ffmpeg::decoder::Video| {
        loop {
            let mut frame = ffmpeg::frame::Video::empty();
            match decoder.receive_frame(&mut frame) {
                Ok(()) => frames.push(frame),
                Err(ffmpeg::Error::Other { errno }) if errno == FFMPEG_EAGAIN => break,
                Err(ffmpeg::Error::Eof) => break,
                Err(e) => panic!("baseline decode: {e}"),
            }
        }
    };
    for packet in input.packets() {
        let (stream, packet) = packet.unwrap();
        if stream.index() != stream_index {
            continue;
        }
        decoder.send_packet(&packet).unwrap();
        receive(&mut decoder);
    }
    decoder.send_eof().unwrap();
    receive(&mut decoder);
    frames
}

fn rgba_image(frame: &ffmpeg::frame::Video) -> DynamicImage {
    rgba_image_at_size(frame, frame.width(), frame.height())
}

/// Independent oracle: a fresh scaler for each frame, without the production
/// converter's cached key or segment lifetime.
fn rgba_image_at_size(frame: &ffmpeg::frame::Video, width: u32, height: u32) -> DynamicImage {
    let mut scaler = ffmpeg::software::scaling::Context::get(
        frame.format(),
        frame.width(),
        frame.height(),
        ffmpeg::format::Pixel::RGBA,
        width,
        height,
        ffmpeg::software::scaling::flag::Flags::BILINEAR,
    )
    .unwrap();
    let mut rgba = ffmpeg::frame::Video::new(ffmpeg::format::Pixel::RGBA, width, height);
    scaler.run(frame, &mut rgba).unwrap();
    dynamic_image_from_rgba_frame(&rgba).unwrap()
}

fn image_hash(image: &DynamicImage) -> String {
    let mut hash = Sha256::new();
    hash.update(image.width().to_le_bytes());
    hash.update(image.height().to_le_bytes());
    hash.update(image.to_rgba8().as_raw());
    format!("{:x}", hash.finalize())
}

fn nearest_upscale(image: &DynamicImage, _: &Arc<AtomicBool>) -> Result<egui::ColorImage, String> {
    // Production AI returns 4x. The existing X2 output path downsamples it.
    // Repeat whole pixels and rows: the image crate's generic resize is slow in
    // unoptimized builds. The rest of a frame's time is the production downsample.
    let (width, height) = (image.width() as usize, image.height() as usize);
    let source =
        egui::ColorImage::from_rgba_unmultiplied([width, height], image.to_rgba8().as_raw());
    let mut pixels = Vec::with_capacity(width * height * 16);
    for row in source.pixels().chunks_exact(width) {
        let start = pixels.len();
        for &pixel in row {
            pixels.extend_from_slice(&[pixel; 4]);
        }
        for _ in 1..4 {
            pixels.extend_from_within(start..start + width * 4);
        }
    }
    Ok(egui::ColorImage::new([width * 4, height * 4], pixels))
}

#[test]
fn nearest_upscale_matches_image_crate_nearest() {
    let image = DynamicImage::ImageRgba8(image::RgbaImage::from_fn(7, 5, |x, y| {
        image::Rgba([(x * 31) as u8, (y * 47) as u8, (x * y * 5) as u8, 255])
    }));
    let expected = image
        .resize_exact(28, 20, image::imageops::FilterType::Nearest)
        .to_rgba8();
    let expected = egui::ColorImage::from_rgba_unmultiplied([28, 20], expected.as_raw());
    let actual = nearest_upscale(&image, &Arc::new(AtomicBool::new(false))).unwrap();
    assert_eq!(actual.resolution(), expected.resolution());
    assert_eq!(actual.pixels(), expected.pixels());
}

fn run_with(
    job: &VideoUpscaleJob,
    frames: u64,
    upscale: &FrameUpscaler<'_>,
    cancel: &Arc<AtomicBool>,
    notices: &RefCell<Vec<String>>,
) -> Result<FinalizeResult, String> {
    let mut source = SequentialVideoInput::open(&job.source_path)?;
    let decode = source.compatibility(ffmpeg_fingerprint(cancel)?);
    run_segmented_video_only(
        job,
        &final_part_path_for(&job.source_path),
        &mut source,
        decode,
        upscale,
        frames,
        cancel,
        &VideoUpscaleProgressShared::new(job.info.estimated_frames),
        &|notice| notices.borrow_mut().push(notice),
        &|_| {},
    )
}

#[derive(Clone, Copy)]
struct AudioPacketTimes {
    pts: Option<f64>,
    dts: Option<f64>,
}

fn audio_packet_times(path: &Path) -> Vec<Vec<AudioPacketTimes>> {
    let mut input = ffmpeg::format::input(path).unwrap();
    // The muxer copies audio streams in their original stream order.
    let indices: Vec<_> = input
        .streams()
        .filter(|stream| stream.parameters().medium() == ffmpeg::media::Type::Audio)
        .map(|stream| stream.index())
        .collect();
    let mut streams = vec![Vec::new(); indices.len()];
    for packet in input.packets() {
        let (stream, packet) = packet.unwrap();
        let Some(index) = indices.iter().position(|&index| index == stream.index()) else {
            continue;
        };
        let tb = stream.time_base();
        let seconds = |ticks: i64| ticks as f64 * tb.numerator() as f64 / tb.denominator() as f64;
        streams[index].push(AudioPacketTimes {
            pts: packet.pts().map(seconds),
            dts: packet.dts().map(seconds),
        });
    }
    streams
}

fn assert_mux_timestamp_offsets(
    video_origin_seconds: f64,
    source_audio: &[Vec<AudioPacketTimes>],
    output_audio: &[Vec<AudioPacketTimes>],
) {
    assert_eq!(output_audio.len(), source_audio.len(), "audio stream count");
    if source_audio.is_empty() {
        assert_eq!(
            video_origin_seconds, 0.0,
            "video-only output must start at zero"
        );
        return;
    }
    for (stream_index, (source, output)) in source_audio.iter().zip(output_audio).enumerate() {
        assert!(
            !source.is_empty(),
            "audio stream {stream_index} has no packets"
        );
        assert_eq!(
            output.len(),
            source.len(),
            "audio stream {stream_index} packet count"
        );
        for (packet_index, (source, output)) in source.iter().zip(output).enumerate() {
            for (kind, before, after) in [
                ("PTS", source.pts, output.pts),
                ("DTS", source.dts, output.dts),
            ] {
                match (before, after) {
                    (Some(before), Some(after)) => {
                        // CFR video starts at zero before final muxing. Audio
                        // retains source timestamps, with only the same muxer
                        // offset allowed for every PTS/DTS of every stream.
                        let offset = after - before;
                        assert!(
                            (offset - video_origin_seconds).abs() <= 0.002,
                            "audio {kind} offset at stream {stream_index} packet {packet_index}: {offset} != video offset {video_origin_seconds}"
                        );
                    }
                    (None, None) => {}
                    _ => panic!(
                        "audio {kind} presence changed at stream {stream_index} packet {packet_index}"
                    ),
                }
            }
        }
    }
}

fn assert_output(job: &VideoUpscaleJob, expected_count: usize, expected_ids: Option<&[u32]>) {
    let output = final_part_path_for(&job.source_path);
    let frames = full_decode(&output);
    assert_eq!(frames.len(), expected_count);
    let input = ffmpeg::format::input(&output).unwrap();
    let tb = input
        .streams()
        .best(ffmpeg::media::Type::Video)
        .unwrap()
        .time_base();
    // Check relative CFR cadence here, and independently verify the shared
    // audio/video offset below (including AAC's negative priming timestamps).
    let origin = frames
        .first()
        .expect("output video frame")
        .pts()
        .expect("first output PTS");
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(
            (frame.width(), frame.height()),
            job.info.output_size(job.options.scale),
            "output dimensions at frame {index}"
        );
        let pts = frame.pts().expect("output PTS") - origin;
        let actual = pts as f64 * tb.numerator() as f64 / tb.denominator() as f64;
        let expected = index as f64 * job.info.fps_den as f64 / job.info.fps_num as f64;
        assert!(
            (actual - expected).abs() <= 0.002,
            "frame {index}: {actual} != {expected}"
        );
        if let Some(ids) = expected_ids {
            let image = rgba_image(frame).to_rgba8();
            crate::video::keyframe_seek_test_support::assert_frame_id(
                image.as_raw(),
                image.width(),
                image.height(),
                ids[index],
                "upscale output order",
            );
        }
    }
    let video_origin_seconds = origin as f64 * tb.numerator() as f64 / tb.denominator() as f64;
    assert_mux_timestamp_offsets(
        video_origin_seconds,
        &audio_packet_times(&job.source_path),
        &audio_packet_times(&output),
    );
}

#[test]
fn sequential_output_timestamps_allow_shared_mux_offset() {
    let source = vec![vec![
        AudioPacketTimes {
            pts: Some(-0.021333),
            dts: Some(-0.021333),
        },
        AudioPacketTimes {
            pts: Some(0.0),
            dts: Some(0.0),
        },
    ]];
    let output = vec![vec![
        AudioPacketTimes {
            pts: Some(0.0),
            dts: Some(0.0),
        },
        AudioPacketTimes {
            pts: Some(0.021),
            dts: Some(0.021),
        },
    ]];
    assert_mux_timestamp_offsets(0.021, &source, &output);
    assert_mux_timestamp_offsets(0.0, &[], &[]);
}

#[test]
#[should_panic(expected = "audio PTS offset")]
fn sequential_output_timestamps_reject_video_only_offset() {
    let audio = vec![vec![AudioPacketTimes {
        pts: Some(0.0),
        dts: Some(0.0),
    }]];
    assert_mux_timestamp_offsets(0.021, &audio, &audio);
}

#[test]
#[should_panic(expected = "audio DTS offset")]
fn sequential_output_timestamps_reject_audio_dts_drift() {
    let source = vec![vec![AudioPacketTimes {
        pts: Some(-0.021333),
        dts: Some(-0.021333),
    }]];
    let output = vec![vec![AudioPacketTimes {
        pts: Some(0.0),
        dts: Some(0.05),
    }]];
    assert_mux_timestamp_offsets(0.021, &source, &output);
}

#[test]
#[should_panic(expected = "audio PTS offset")]
fn sequential_output_timestamps_reject_later_audio_packet_drift() {
    let source = vec![vec![
        AudioPacketTimes {
            pts: Some(0.0),
            dts: Some(0.0),
        },
        AudioPacketTimes {
            pts: Some(0.02),
            dts: Some(0.02),
        },
    ]];
    let output = vec![vec![
        AudioPacketTimes {
            pts: Some(0.021),
            dts: Some(0.021),
        },
        AudioPacketTimes {
            pts: Some(0.07),
            dts: Some(0.041),
        },
    ]];
    assert_mux_timestamp_offsets(0.021, &source, &output);
}

#[test]
#[should_panic(expected = "video-only output must start at zero")]
fn sequential_output_timestamps_reject_nonzero_video_origin_without_audio() {
    assert_mux_timestamp_offsets(0.021, &[], &[]);
}

fn material_roundtrip(name: &str) {
    let start = Instant::now();
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), name);
    let oracle = full_decode(&job.source_path);
    let expected: Vec<_> = oracle
        .iter()
        .map(|frame| image_hash(&rgba_image(frame)))
        .collect();
    let ids = if name != "valid-variable-timing-mpeg2.ts" {
        let fixture = crate::video::keyframe_seek_test_support::Fixture::load(name);
        let ids: Vec<_> = fixture.frames.iter().map(|f| f.frame_id).collect();
        assert_eq!(ids.len(), oracle.len());
        for (frame, &id) in oracle.iter().zip(&ids) {
            let rgba = rgba_image(frame).to_rgba8();
            crate::video::keyframe_seek_test_support::assert_frame_id(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                id,
                "baseline display order",
            );
        }
        Some(ids)
    } else {
        assert_eq!(oracle.len(), 48);
        // This is the reported over-estimate defect: 72 planned vs 48 decoded.
        assert!(job.info.estimated_frames.unwrap() > oracle.len() as u64);
        None
    };
    let observed = RefCell::new(Vec::new());
    let upscale = |image: &DynamicImage, cancel: &Arc<AtomicBool>| {
        observed.borrow_mut().push(image_hash(image));
        nearest_upscale(image, cancel)
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    let n = segment_frames_for_fps(job.info.fps_num, job.info.fps_den);
    run_with(&job, n, &upscale, &cancel, &notices).unwrap();
    assert_eq!(*observed.borrow(), expected);
    assert!(notices.borrow().is_empty());
    let path = manifest_path_for(&job.source_path);
    let mut manifest = JobManifest::load(&path).unwrap();
    let prefix = manifest
        .reusable_segments(&work_dir_for(&job.source_path))
        .unwrap();
    assert!(prefix.complete);
    assert_eq!(prefix.frames, oracle.len() as u64);
    for segment in &manifest.segments {
        assert_eq!(
            segment.first_frame_sha256.as_ref().unwrap(),
            &frame_sha256(&oracle[segment.output_frame_start as usize]).unwrap()
        );
    }
    assert_output(&job, oracle.len(), ids.as_deref());
    // Keep exactly the first Done segment and resume a new decoder from zero.
    // For the short primary fixture use its full segment without EOF: reaching
    // EOF after the skipped prefix must mark the same entry, not create zero.
    let reused = manifest.segments[0].output_frame_count as usize;
    manifest.segments.truncate(1);
    manifest.segments[0].eof = Some(false);
    manifest.save_atomic(&path).unwrap();
    observed.borrow_mut().clear();
    run_with(&job, n, &upscale, &cancel, &notices).unwrap();
    assert_eq!(&*observed.borrow(), &expected[reused..]);
    assert_output(&job, oracle.len(), ids.as_deref());
    // Complete reuse must not even ask the decoder for a frame.
    let mut manifest = JobManifest::load(&path).unwrap();
    encode_sequential_frames(
        &job,
        &mut manifest,
        &path,
        &work_dir_for(&job.source_path),
        n,
        &mut || panic!("completed video was decoded again"),
        &|_, _| panic!("completed video invoked AI"),
        &cancel,
        &VideoUpscaleProgressShared::new(None),
        &mut SourceFrameObservations::default(),
        &|_| {},
    )
    .unwrap();
    run_with(
        &job,
        n,
        &|_, _| panic!("complete retry invoked AI"),
        &cancel,
        &notices,
    )
    .unwrap();
    assert_output(&job, oracle.len(), ids.as_deref());
    eprintln!("upscale {name}: {:.2}s", start.elapsed().as_secs_f64());
}

macro_rules! material_test {
    ($name:ident, $fixture:literal) => {
        #[test]
        fn $name() {
            material_roundtrip($fixture);
        }
    };
}
material_test!(
    sequential_variable_timing_mpeg2_48_frames,
    "valid-variable-timing-mpeg2.ts"
);
material_test!(sequential_mid_gop_ts, "mid-gop.ts");
material_test!(sequential_mid_gop_ps, "mid-gop.mpg");
material_test!(sequential_hevc_open, "hevc-open.ts");
material_test!(sequential_mpeg2_large, "mpeg2-large.ts");
material_test!(sequential_mpeg2_missing_pts, "mpeg2-missing-pts.mpg");
material_test!(sequential_long_gop, "long-gop.ts");
material_test!(sequential_control_mp4, "control.mp4");
material_test!(sequential_h264_small, "h264-small.ts");
material_test!(sequential_pts_delayed, "pts-delayed.ts");
material_test!(sequential_short_key_gap, "short-key-gap.ts");

fn synthetic_setup(dir: &Path, n: u64) -> (VideoUpscaleJob, JobManifest) {
    ffmpeg::init().unwrap();
    let mut job = super::super::tests::test_job(None);
    job.info.width = 64;
    job.info.height = 64;
    job.options.quality = VideoUpscaleQuality::Q5;
    job.source_path = dir.join("synthetic.mkv");
    job.output_path = dir.join("synthetic.miv.mkv");
    job.sidecar_path = dir.join("synthetic.miv.json");
    fs::write(&job.source_path, b"synthetic owner").unwrap();
    fs::create_dir_all(segments_dir_for(&work_dir_for(&job.source_path))).unwrap();
    let mut manifest = create_initial_manifest(&job).unwrap();
    ensure_plan(
        &job,
        &mut manifest,
        &work_dir_for(&job.source_path),
        test_decode_compatibility(),
        n,
        false,
        &|_| {},
    )
    .unwrap();
    (job, manifest)
}

fn synthetic_frame(index: u64) -> ffmpeg::frame::Video {
    let image = RgbaImage::from_pixel(64, 64, image::Rgba([index as u8 * 15, 64, 96, 255]));
    let mut frame = rgba_image_to_frame(&image).unwrap();
    frame.set_pts(Some(index as i64));
    frame
}

fn synthetic_encode(
    job: &VideoUpscaleJob,
    manifest: &mut JobManifest,
    count: u64,
    n: u64,
) -> Result<(), String> {
    let mut index = 0;
    encode_sequential_frames(
        job,
        manifest,
        &manifest_path_for(&job.source_path),
        &work_dir_for(&job.source_path),
        n,
        &mut || {
            if index == count {
                return Ok(None);
            }
            let frame = synthetic_frame(index);
            index += 1;
            Ok(Some(frame))
        },
        &nearest_upscale,
        &Arc::new(AtomicBool::new(false)),
        &VideoUpscaleProgressShared::new(None),
        &mut SourceFrameObservations::default(),
        &|_| {},
    )
}

fn boundary(count: u64, counts: &[u64]) {
    let temp = tempfile::tempdir().unwrap();
    let (job, mut manifest) = synthetic_setup(temp.path(), 3);
    let result = synthetic_encode(&job, &mut manifest, count, 3);
    if count == 0 {
        assert!(result.is_err());
        assert!(manifest.segments.is_empty());
        assert_eq!(
            fs::read_dir(segments_dir_for(&work_dir_for(&job.source_path)))
                .unwrap()
                .count(),
            0
        );
        return;
    }
    result.unwrap();
    assert_eq!(
        manifest
            .segments
            .iter()
            .map(|s| s.output_frame_count)
            .collect::<Vec<_>>(),
        counts
    );
    assert!(manifest.segments.last().unwrap().eof.unwrap());
    assert!(
        manifest.segments[..manifest.segments.len() - 1]
            .iter()
            .all(|s| s.eof == Some(false))
    );
    assert!(manifest.plan_is_complete(&work_dir_for(&job.source_path)));
    concat_video_segments(
        &manifest,
        &work_dir_for(&job.source_path),
        &final_part_path_for(&job.source_path),
        &Arc::new(AtomicBool::new(false)),
    )
    .unwrap();
    assert_eq!(
        full_decode(&final_part_path_for(&job.source_path)).len(),
        count as usize
    );
}

#[test]
fn sequential_boundary_zero() {
    boundary(0, &[]);
}
#[test]
fn sequential_boundary_n_minus_one() {
    boundary(2, &[2]);
}
#[test]
fn sequential_boundary_n() {
    boundary(3, &[3]);
}
#[test]
fn sequential_boundary_n_plus_one() {
    boundary(4, &[3, 1]);
}
#[test]
fn sequential_boundary_two_n() {
    boundary(6, &[3, 3]);
}

#[test]
fn sequential_resume_unsorted_done_entries_marks_eof_by_index() {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    run_with(&job, 24, &nearest_upscale, &cancel, &notices).unwrap();
    let path = manifest_path_for(&job.source_path);
    let mut manifest = JobManifest::load(&path).unwrap();
    assert_eq!(manifest.segments.len(), 2);
    for entry in &mut manifest.segments {
        entry.eof = Some(false);
    }
    manifest.segments.reverse();
    manifest.save_atomic(&path).unwrap();
    let saved = JobManifest::load(&path).unwrap();
    assert_eq!(
        saved
            .segments
            .iter()
            .map(|entry| entry.index)
            .collect::<Vec<_>>(),
        [1, 0]
    );

    // The entire source is the reusable prefix. EOF arrives immediately after
    // skipping it, without committing a new entry that could sort the array.
    run_with(
        &job,
        24,
        &|_, _| panic!("complete prefix invoked AI"),
        &cancel,
        &notices,
    )
    .unwrap();
    let resumed = JobManifest::load(&path).unwrap();
    assert_eq!(resumed.segments.len(), 2);
    for entry in &resumed.segments {
        assert_eq!(entry.eof, Some(entry.index == 1));
    }
    assert!(resumed.plan_is_complete(&work_dir_for(&job.source_path)));
    assert_output(&job, 48, None);
}

#[test]
fn sequential_flush_can_cross_a_segment_boundary() {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    // MPEG-2's final delayed picture comes from send_eof, making a new segment.
    run_with(
        &job,
        47,
        &nearest_upscale,
        &Arc::new(AtomicBool::new(false)),
        &RefCell::new(Vec::new()),
    )
    .unwrap();
    let manifest = JobManifest::load(&manifest_path_for(&job.source_path)).unwrap();
    assert_eq!(
        manifest
            .segments
            .iter()
            .map(|s| s.output_frame_count)
            .collect::<Vec<_>>(),
        [47, 1]
    );
    assert_output(&job, 48, None);
}

#[test]
fn sequential_native_hash_ignores_row_padding() {
    ffmpeg::init().unwrap();
    let mut frame = ffmpeg::frame::Video::new(ffmpeg::format::Pixel::YUV420P, 66, 66);
    for plane in 0..3 {
        frame.data_mut(plane).fill(17);
    }
    let original = frame_sha256(&frame).unwrap();
    for plane in 0..3 {
        let width = if plane == 0 { 66 } else { 33 };
        let height = width;
        let stride = frame.stride(plane);
        for row in 0..height {
            frame.data_mut(plane)[row * stride + width..(row + 1) * stride].fill(123);
        }
    }
    assert_eq!(frame_sha256(&frame).unwrap(), original);
    frame.data_mut(1)[0] ^= 1;
    assert_ne!(frame_sha256(&frame).unwrap(), original);
}

fn done_entry(index: u32, start: u64, count: u64, eof: bool, work_dir: &Path) -> SegmentEntry {
    let path = PathBuf::from("segments").join(segment_file_name(index));
    fs::write(work_dir.join(&path), b"segment").unwrap();
    SegmentEntry {
        index,
        path,
        state: SegmentState::Done,
        output_frame_start: start,
        output_frame_count: count,
        output_total_pts_ticks: count as i64,
        output_time_base: TimeBase::new(1, 24),
        source_start_pts: 0,
        source_last_pts: 0,
        size: 7,
        mtime_unix_ms: 0,
        worker_id: None,
        worker_pid: None,
        worker_started_unix_ms: None,
        first_frame_sha256: Some(frame_sha256(&synthetic_frame(start)).unwrap()),
        eof: Some(eof),
    }
}

#[test]
fn sequential_completion_uses_only_valid_contiguous_prefix() {
    let temp = tempfile::tempdir().unwrap();
    let (job, mut manifest) = synthetic_setup(temp.path(), 3);
    let work_dir = work_dir_for(&job.source_path);
    manifest.segments = vec![
        done_entry(0, 0, 3, false, &work_dir),
        done_entry(1, 3, 3, false, &work_dir),
        done_entry(2, 6, 1, true, &work_dir),
    ];
    assert!(manifest.plan_is_complete(&work_dir));
    // Plan state and a deliberately bogus preflight total have no authority.
    manifest.progress.estimated_frames = 99999;
    manifest.plan.as_mut().unwrap().state = SegmentPlanState::Failed;
    assert_eq!(manifest.reusable_segments(&work_dir).unwrap().frames, 7);
    let valid = manifest.clone();
    for defect in 0..7 {
        let mut broken = valid.clone();
        match defect {
            0 => {
                broken.segments.remove(1);
            } // EOF behind a gap
            1 => broken.segments.push(broken.segments[1].clone()),
            2 => broken.segments[1].output_frame_start += 1,
            3 => broken.segments[1].output_frame_count = 0,
            4 => broken.segments[1].size += 1,
            5 => broken.segments[1].state = SegmentState::Failed,
            _ => broken.segments[1].path = PathBuf::from("../outside.mkv"),
        }
        let prefix = broken.reusable_segments(&work_dir).unwrap();
        assert_eq!(prefix.frames, 3, "defect {defect}");
        assert!(!prefix.complete, "defect {defect}");
        assert!(!broken.plan_is_complete(&work_dir));
        assert!(sorted_done_segments(&broken, &work_dir).is_err());
    }
    let mut early_eof = valid.clone();
    early_eof.segments[0].eof = Some(true);
    assert!(!early_eof.plan_is_complete(&work_dir));
    assert_eq!(early_eof.reusable_segments(&work_dir).unwrap().frames, 0);
    fs::remove_file(work_dir.join(&valid.segments[1].path)).unwrap();
    assert_eq!(valid.reusable_segments(&work_dir).unwrap().frames, 3);
}

#[test]
fn sequential_resets_old_plans_and_changed_decode_conditions_only() {
    for change in 0..14 {
        let temp = tempfile::tempdir().unwrap();
        let (job, mut manifest) = synthetic_setup(temp.path(), 3);
        let work_dir = work_dir_for(&job.source_path);
        let segment = done_entry(0, 0, 3, true, &work_dir);
        let old_segment_path = work_dir.join(&segment.path);
        manifest.segments.push(segment);
        manifest.progress.completed_frames = 3;
        manifest.progress.next_output_frame_index = 3;
        fs::write(&job.output_path, b"finished video").unwrap();
        fs::write(&job.sidecar_path, b"finished metadata").unwrap();
        fs::write(segment_part_path(&work_dir, 1), b"orphan part").unwrap();
        match change {
            0 => manifest.plan = None,
            1..=3 => {
                let plan = manifest.plan.as_mut().unwrap();
                plan.strategy = [
                    SegmentPlanStrategy::SourceKeyframeSnap,
                    SegmentPlanStrategy::TimeBased,
                    SegmentPlanStrategy::FrameBased,
                ][change - 1];
            }
            4 => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .ffmpeg_fingerprint = "same-api-version-different-DLL".to_owned()
            }
            5 => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .requested_threads
                    .as_mut()
                    .unwrap()
                    .count = 1
            }
            6 => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .logical_cpu_count = Some(8)
            }
            7 => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .resolved_threads
                    .as_mut()
                    .unwrap()
                    .kind = 2
            }
            8 => manifest.plan.as_mut().unwrap().frames_per_segment = Some(4),
            9 => manifest.plan.as_mut().unwrap().output_fps = Some(TimeBase::new(24000, 1001)),
            10 => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .requested_threads
                    .as_mut()
                    .unwrap()
                    .kind = 1
            }
            11 => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .resolved_threads
                    .as_mut()
                    .unwrap()
                    .count = 8
            }
            12 => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .decoder_name = "other-decoder".to_owned()
            }
            _ => {
                manifest
                    .plan
                    .as_mut()
                    .unwrap()
                    .decode
                    .as_mut()
                    .unwrap()
                    .processing_version += 1
            }
        }
        let notices = RefCell::new(Vec::new());
        ensure_plan(
            &job,
            &mut manifest,
            &work_dir,
            test_decode_compatibility(),
            3,
            true,
            &|msg| notices.borrow_mut().push(msg),
        )
        .unwrap();
        assert_eq!(notices.borrow().len(), 1);
        assert!(manifest.segments.is_empty());
        assert_eq!(manifest.progress.completed_frames, 0);
        assert_eq!(manifest.progress.next_output_frame_index, 0);
        assert!(!old_segment_path.exists());
        assert!(!segment_part_path(&work_dir, 1).exists());
        assert_eq!(fs::read(&job.source_path).unwrap(), b"synthetic owner");
        assert_eq!(fs::read(&job.output_path).unwrap(), b"finished video");
        assert_eq!(fs::read(&job.sidecar_path).unwrap(), b"finished metadata");
        assert!(sequential_plan_matches(
            manifest.plan.as_ref().unwrap(),
            &job,
            &test_decode_compatibility(),
            3
        ));
    }
}

#[test]
fn sequential_corrupt_new_manifest_never_resets_or_deletes_data() {
    let temp = tempfile::tempdir().unwrap();
    let (job, mut manifest) = synthetic_setup(temp.path(), 3);
    let work_dir = work_dir_for(&job.source_path);
    manifest.segments.push(done_entry(0, 0, 3, true, &work_dir));
    let valid = serde_json::to_value(&manifest).unwrap();
    for missing in [
        "decode",
        "frames_per_segment",
        "output_fps",
        "ffmpeg_fingerprint",
        "decoder_name",
        "requested_threads",
        "resolved_threads",
        "logical_cpu_count",
        "processing_version",
        "count",
        "kind",
        "first_frame_sha256",
        "eof",
    ] {
        let mut value = valid.clone();
        match missing {
            "first_frame_sha256" | "eof" => {
                value["segments"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove(missing);
            }
            "decode" | "frames_per_segment" | "output_fps" => {
                value["plan"].as_object_mut().unwrap().remove(missing);
            }
            "count" | "kind" => {
                value["plan"]["decode"]["requested_threads"]
                    .as_object_mut()
                    .unwrap()
                    .remove(missing);
            }
            _ => {
                value["plan"]["decode"]
                    .as_object_mut()
                    .unwrap()
                    .remove(missing);
            }
        }
        let mut broken: JobManifest = serde_json::from_value(value).unwrap();
        assert!(
            ensure_plan(
                &job,
                &mut broken,
                &work_dir,
                test_decode_compatibility(),
                3,
                true,
                &|_| panic!("corrupt new manifest reset")
            )
            .is_err(),
            "{missing}"
        );
        assert_eq!(fs::read(segment_path(&work_dir, 0)).unwrap(), b"segment");
        assert_eq!(broken.segments.len(), 1);
    }
}

#[test]
fn sequential_reset_reprocesses_from_first_frame_and_preserves_source_and_finished_output() {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    run_with(&job, 24, &nearest_upscale, &cancel, &notices).unwrap();
    let segments = segments_dir_for(&work_dir_for(&job.source_path));
    fs::write(segments.join("memo.txt"), b"user").unwrap();
    fs::write(segments.join("000007.mkv.part.12345-2-7"), b"old").unwrap();
    let path = manifest_path_for(&job.source_path);
    let mut manifest = JobManifest::load(&path).unwrap();
    manifest
        .plan
        .as_mut()
        .unwrap()
        .decode
        .as_mut()
        .unwrap()
        .ffmpeg_fingerprint = "different DLL".to_owned();
    manifest.save_atomic(&path).unwrap();
    fs::write(&job.output_path, b"existing finished output").unwrap();
    fs::write(&job.sidecar_path, b"existing metadata").unwrap();
    let source_bytes = fs::read(&job.source_path).unwrap();
    let oracle: Vec<_> = full_decode(&job.source_path)
        .iter()
        .map(|f| image_hash(&rgba_image(f)))
        .collect();
    let seen = RefCell::new(Vec::new());
    run_with(
        &job,
        24,
        &|image, cancel| {
            seen.borrow_mut().push(image_hash(image));
            nearest_upscale(image, cancel)
        },
        &cancel,
        &notices,
    )
    .unwrap();
    assert_eq!(*seen.borrow(), oracle);
    assert_eq!(notices.borrow().len(), 1);
    assert_eq!(fs::read(&job.source_path).unwrap(), source_bytes);
    assert_eq!(
        fs::read(&job.output_path).unwrap(),
        b"existing finished output"
    );
    assert_eq!(fs::read(&job.sidecar_path).unwrap(), b"existing metadata");
    assert_output(&job, 48, None);
    assert_eq!(fs::read(segments.join("memo.txt")).unwrap(), b"user");
    assert!(!segments.join("000007.mkv.part.12345-2-7").exists());
}

#[test]
fn sequential_resume_hash_mismatch_keeps_all_intermediate_files() {
    let temp = tempfile::tempdir().unwrap();
    let (job, mut manifest) = synthetic_setup(temp.path(), 3);
    let work_dir = work_dir_for(&job.source_path);
    let mut entry = done_entry(0, 0, 3, false, &work_dir);
    entry.first_frame_sha256 = Some("tampered".to_owned());
    manifest.segments.push(entry);
    manifest.segments.push(done_entry(2, 6, 1, true, &work_dir));
    let original = manifest.clone();
    let result = synthetic_encode(&job, &mut manifest, 7, 3);
    assert!(result.unwrap_err().contains("hash mismatch"));
    assert_eq!(manifest, original);
    for index in [0, 2] {
        assert_eq!(
            fs::read(segment_path(&work_dir, index)).unwrap(),
            b"segment"
        );
    }
}

#[test]
fn sequential_resume_early_eof_keeps_all_intermediate_files() {
    let temp = tempfile::tempdir().unwrap();
    let (job, mut manifest) = synthetic_setup(temp.path(), 3);
    let work_dir = work_dir_for(&job.source_path);
    manifest
        .segments
        .push(done_entry(0, 0, 10, false, &work_dir));
    let original = manifest.clone();
    let result = synthetic_encode(&job, &mut manifest, 6, 3);
    assert!(result.unwrap_err().contains("reached EOF"));
    assert_eq!(manifest, original);
    assert_eq!(fs::read(segment_path(&work_dir, 0)).unwrap(), b"segment");
}

#[test]
fn sequential_restart_after_a_gap_replaces_tail_instead_of_counting_it() {
    let temp = tempfile::tempdir().unwrap();
    let (job, mut manifest) = synthetic_setup(temp.path(), 3);
    let work_dir = work_dir_for(&job.source_path);
    manifest
        .segments
        .push(done_entry(0, 0, 3, false, &work_dir));
    manifest.segments.push(done_entry(2, 6, 1, true, &work_dir));
    let progress = VideoUpscaleProgressShared::new(Some(1));
    let seen = RefCell::new(Vec::new());
    let mut index = 0;
    encode_sequential_frames(
        &job,
        &mut manifest,
        &manifest_path_for(&job.source_path),
        &work_dir,
        3,
        &mut || {
            if index == 7 {
                return Ok(None);
            }
            let frame = synthetic_frame(index);
            index += 1;
            Ok(Some(frame))
        },
        &|image, cancel| {
            seen.borrow_mut().push(image_hash(image));
            nearest_upscale(image, cancel)
        },
        &Arc::new(AtomicBool::new(false)),
        &progress,
        &mut SourceFrameObservations::default(),
        &|_| {},
    )
    .unwrap();
    assert_eq!(progress.rate_base_frames.load(Ordering::Relaxed), 3);
    assert_eq!(progress.frames_done.load(Ordering::Relaxed), 7);
    assert_eq!(seen.borrow().len(), 4);
    assert_eq!(
        manifest
            .segments
            .iter()
            .map(|s| s.output_frame_start)
            .collect::<Vec<_>>(),
        [0, 3, 6]
    );
    assert!(manifest.plan_is_complete(&work_dir));
}

fn wait_paused(job: &VideoUpscaleJob, cancel: &Arc<AtomicBool>) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !job.paused_idle.load(Ordering::Acquire) {
        if Instant::now() > deadline {
            cancel.store(true, Ordering::Relaxed);
            job.pause.store(false, Ordering::Relaxed);
            panic!("worker did not reach paused-idle boundary");
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(windows)]
fn assert_source_open(job: &VideoUpscaleJob) {
    assert!(
        fs::rename(&job.source_path, job.source_path.with_extension("moved")).is_err(),
        "paused decoder must retain its source handle"
    );
}

#[cfg(not(windows))]
fn assert_source_open(_: &VideoUpscaleJob) {}

fn assert_source_closed(job: &VideoUpscaleJob) {
    let moved = job.source_path.with_extension("moved");
    fs::rename(&job.source_path, &moved).expect("completion must release input and decoder");
    fs::rename(moved, &job.source_path).unwrap();
}

#[test]
fn sequential_pause_before_start_and_at_boundary_resumes_same_decoder() {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    let oracle: Vec<_> = full_decode(&job.source_path)
        .iter()
        .map(|f| image_hash(&rgba_image(f)))
        .collect();
    job.pause.store(true, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    let observed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (boundary_tx, boundary_rx) = mpsc::channel();
    let worker_job = job.clone();
    let worker_cancel = cancel.clone();
    let worker_observed = observed.clone();
    let worker = thread::spawn(move || {
        let upscale = |image: &DynamicImage, cancel: &Arc<AtomicBool>| {
            let mut observed = worker_observed.lock().unwrap();
            observed.push(image_hash(image));
            if observed.len() == 24 {
                worker_job.pause.store(true, Ordering::Relaxed);
                boundary_tx.send(()).unwrap();
            }
            drop(observed);
            nearest_upscale(image, cancel)
        };
        run_with(
            &worker_job,
            24,
            &upscale,
            &worker_cancel,
            &RefCell::new(Vec::new()),
        )
        .map(|_| ())
    });
    wait_paused(&job, &cancel);
    assert!(observed.lock().unwrap().is_empty());
    assert_source_open(&job);
    job.pause.store(false, Ordering::Relaxed);
    if boundary_rx.recv_timeout(Duration::from_secs(30)).is_err() {
        cancel.store(true, Ordering::Relaxed);
        job.pause.store(false, Ordering::Relaxed);
        panic!("worker did not encode first segment");
    }
    wait_paused(&job, &cancel);
    let manifest = JobManifest::load(&manifest_path_for(&job.source_path)).unwrap();
    assert_eq!(manifest.segments.len(), 1);
    assert_eq!(manifest.segments[0].output_frame_count, 24);
    assert!(!segment_part_path(&work_dir_for(&job.source_path), 0).exists());
    assert_source_open(&job);
    assert_eq!(observed.lock().unwrap().len(), 24);
    job.pause.store(false, Ordering::Relaxed);
    worker.join().unwrap().unwrap();
    assert_eq!(*observed.lock().unwrap(), oracle);
    assert_source_closed(&job);
    assert_output(&job, 48, None);
}

#[test]
fn sequential_cancel_while_paused_closes_source_before_completion() {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    job.pause.store(true, Ordering::Relaxed);
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_job = job.clone();
    let worker_cancel = cancel.clone();
    let worker = thread::spawn(move || {
        run_with(
            &worker_job,
            24,
            &|_, _| panic!("AI during pause"),
            &worker_cancel,
            &RefCell::new(Vec::new()),
        )
        .map(|_| ())
    });
    wait_paused(&job, &cancel);
    assert_source_open(&job);
    cancel.store(true, Ordering::Relaxed);
    assert!(worker.join().unwrap().is_err());
    assert!(!job.paused_idle.load(Ordering::Acquire));
    assert_source_closed(&job);
}

fn skip_pause(cancel_at_pause: bool) {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    let cancel = Arc::new(AtomicBool::new(false));
    run_with(
        &job,
        24,
        &nearest_upscale,
        &cancel,
        &RefCell::new(Vec::new()),
    )
    .unwrap();
    let path = manifest_path_for(&job.source_path);
    let mut manifest = JobManifest::load(&path).unwrap();
    manifest.segments.truncate(1);
    manifest.segments[0].eof = Some(false);
    manifest.save_atomic(&path).unwrap();
    let observed = Arc::new(std::sync::Mutex::new(Vec::new()));
    let progress = Arc::new(VideoUpscaleProgressShared::new(None));
    let worker_job = job.clone();
    let worker_cancel = cancel.clone();
    let worker_progress = progress.clone();
    let worker_observed = observed.clone();
    let worker = thread::spawn(move || {
        let mut source = SequentialVideoInput::open(&worker_job.source_path).unwrap();
        let mut count = 0;
        let result = encode_sequential_frames(
            &worker_job,
            &mut manifest,
            &path,
            &work_dir_for(&worker_job.source_path),
            24,
            &mut || {
                let frame = source.next_frame(&worker_cancel)?;
                if frame.is_some() {
                    count += 1;
                }
                if count == 24 {
                    worker_job.pause.store(true, Ordering::Relaxed);
                }
                Ok(frame)
            },
            &|image, cancel| {
                worker_observed.lock().unwrap().push(image_hash(image));
                nearest_upscale(image, cancel)
            },
            &worker_cancel,
            &worker_progress,
            &mut SourceFrameObservations::default(),
            &|_| {},
        );
        drop(source);
        (result, manifest)
    });
    wait_paused(&job, &cancel);
    assert_eq!(progress.frames_done.load(Ordering::Relaxed), 24);
    assert_eq!(progress.rate_base_frames.load(Ordering::Relaxed), 24);
    assert!(observed.lock().unwrap().is_empty());
    assert_source_open(&job);
    if cancel_at_pause {
        cancel.store(true, Ordering::Relaxed);
    } else {
        job.pause.store(false, Ordering::Relaxed);
    }
    let (result, manifest) = worker.join().unwrap();
    assert_source_closed(&job);
    if cancel_at_pause {
        assert!(result.is_err());
        assert!(observed.lock().unwrap().is_empty());
        assert_eq!(manifest.segments.len(), 1);
    } else {
        result.unwrap();
        let oracle = full_decode(&job.source_path);
        let expected: Vec<_> = oracle[24..]
            .iter()
            .map(|f| image_hash(&rgba_image(f)))
            .collect();
        assert_eq!(*observed.lock().unwrap(), expected);
        finalize_segments(
            &job,
            &manifest,
            &work_dir_for(&job.source_path),
            &final_part_path_for(&job.source_path),
            &cancel,
        )
        .unwrap();
        assert_output(&job, 48, None);
    }
}

#[test]
fn sequential_pause_during_resume_skip_does_not_invoke_ai() {
    skip_pause(false);
}

#[test]
fn sequential_cancel_during_resume_skip_closes_source() {
    skip_pause(true);
}

#[test]
fn sequential_cancel_in_the_middle_of_resume_skip_does_not_wait_for_boundary() {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    let cancel = Arc::new(AtomicBool::new(false));
    run_with(
        &job,
        24,
        &nearest_upscale,
        &cancel,
        &RefCell::new(Vec::new()),
    )
    .unwrap();
    let path = manifest_path_for(&job.source_path);
    let mut manifest = JobManifest::load(&path).unwrap();
    manifest.segments.truncate(1);
    manifest.segments[0].eof = Some(false);
    manifest.save_atomic(&path).unwrap();
    let mut source = SequentialVideoInput::open(&job.source_path).unwrap();
    let mut read = 0;
    let result = encode_sequential_frames(
        &job,
        &mut manifest,
        &path,
        &work_dir_for(&job.source_path),
        24,
        &mut || {
            let frame = source.next_frame(&cancel)?;
            read += 1;
            if read == 2 {
                cancel.store(true, Ordering::Relaxed);
            }
            Ok(frame)
        },
        &|_, _| panic!("resume skip invoked AI"),
        &cancel,
        &VideoUpscaleProgressShared::new(None),
        &mut SourceFrameObservations::default(),
        &|_| {},
    );
    drop(source);
    assert!(result.is_err());
    assert_eq!(read, 2);
    assert_source_closed(&job);
    assert_eq!(manifest.segments.len(), 1);
    assert_eq!(manifest.segments[0].eof, Some(false));
}

#[test]
fn sequential_cancel_during_encoding_is_checked_per_frame() {
    let temp = tempfile::tempdir().unwrap();
    let job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    let cancel = Arc::new(AtomicBool::new(false));
    let result = run_with(
        &job,
        24,
        &|_, cancel| {
            cancel.store(true, Ordering::Relaxed);
            Err("test cancellation".to_owned())
        },
        &cancel,
        &RefCell::new(Vec::new()),
    );
    assert!(result.is_err());
    assert_source_closed(&job);
    let manifest = JobManifest::load(&manifest_path_for(&job.source_path)).unwrap();
    assert!(manifest.segments.is_empty());
}

#[test]
fn sequential_mux_preserves_source_audio_stream_and_packets() {
    let temp = tempfile::tempdir().unwrap();
    let mut job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    // Create disposable PCM audio, then remux it with the short video through
    // the same bundled libraries. No external CLI or additional binary fixture.
    let wav_path = temp.path().join("tone.wav");
    let samples = 16000_u32 * 2;
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + samples * 2).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16_u32.to_le_bytes());
    wav.extend_from_slice(&1_u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1_u16.to_le_bytes()); // mono
    wav.extend_from_slice(&16000_u32.to_le_bytes());
    wav.extend_from_slice(&32000_u32.to_le_bytes());
    wav.extend_from_slice(&2_u16.to_le_bytes());
    wav.extend_from_slice(&16_u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(samples * 2).to_le_bytes());
    for index in 0..samples {
        let sample = if index % 80 < 40 { 1200_i16 } else { -1200_i16 };
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    fs::write(&wav_path, wav).unwrap();
    let combined_path = temp.path().join("with-audio.mkv");
    let mut video = ffmpeg::format::input(&job.source_path).unwrap();
    let mut audio = ffmpeg::format::input(&wav_path).unwrap();
    let mut output = ffmpeg::format::output_as(&combined_path, "matroska").unwrap();
    let mut maps = Vec::new();
    for (input, medium) in [
        (&video, ffmpeg::media::Type::Video),
        (&audio, ffmpeg::media::Type::Audio),
    ] {
        let stream = input.streams().best(medium).unwrap();
        let codec = ffmpeg::codec::encoder::find(stream.parameters().id()).unwrap();
        let mut out = output.add_stream(codec).unwrap();
        out.set_parameters(stream.parameters());
        out.set_time_base(stream.time_base());
        maps.push((stream.index(), out.index(), stream.time_base()));
        reset_codec_tag(out);
    }
    output.write_header().unwrap();
    for (input, (input_index, output_index, input_tb)) in
        [&mut video, &mut audio].into_iter().zip(maps)
    {
        let output_tb = output.stream(output_index).unwrap().time_base();
        for packet in input.packets() {
            let (stream, mut packet) = packet.unwrap();
            if stream.index() != input_index {
                continue;
            }
            packet.rescale_ts(input_tb, output_tb);
            packet.set_stream(output_index);
            packet.write_interleaved(&mut output).unwrap();
        }
    }
    output.write_trailer().unwrap();
    drop(output);
    job.source_path = combined_path;
    job.output_path = derived_video_path_for(&job.source_path);
    job.sidecar_path = derived_sidecar_path_for(&job.source_path);
    job.info = probe_video_info(&job.source_path).unwrap();
    let oracle: Vec<_> = full_decode(&job.source_path)
        .iter()
        .map(|f| image_hash(&rgba_image(f)))
        .collect();
    let observed = RefCell::new(Vec::new());
    let result = run_with(
        &job,
        24,
        &|image, cancel| {
            observed.borrow_mut().push(image_hash(image));
            nearest_upscale(image, cancel)
        },
        &Arc::new(AtomicBool::new(false)),
        &RefCell::new(Vec::new()),
    )
    .unwrap();
    assert_eq!(result.audio_sidecar_value, "copy");
    assert_eq!(*observed.borrow(), oracle);
    assert_output(&job, 48, None);
    let audio_packets = |path: &Path| {
        let mut input = ffmpeg::format::input(path).unwrap();
        let index = input
            .streams()
            .best(ffmpeg::media::Type::Audio)
            .unwrap()
            .index();
        input
            .packets()
            .filter_map(|packet| {
                let (stream, packet) = packet.unwrap();
                (stream.index() == index).then(|| packet.data().unwrap().to_vec())
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        audio_packets(&final_part_path_for(&job.source_path)),
        audio_packets(&job.source_path)
    );
}

// ---------------------------------------------------------------------------
// 旧 manifest の移行境界の回帰テスト (§1.984 再報告、設計 §11.4 案 A)。
// 同じ元動画の旧方式データは設定が変わっても一度だけ初期化する。
// 元動画の変更、新方式の設定違い、壊れた manifest は初期化しない。
// 旧形式の manifest は、新しい manifest から v5.13.0 で足した項目を取り除き、
// 計画の戦略を旧方式に書き換えて作る (v5.12.0 の JobManifest の JSON の形)。
// ---------------------------------------------------------------------------

const LEGACY_STRATEGIES: [Option<&str>; 4] = [
    Some("source_keyframe_snap"),
    Some("time_based"),
    Some("frame_based"),
    None,
];

fn rewrite_manifest_as_v5_12(job: &VideoUpscaleJob, strategy: Option<&str>) {
    let path = manifest_path_for(&job.source_path);
    let mut value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    if let Some(strategy) = strategy {
        // v5.12.0 completion required a non-empty plan matching the Done entries.
        let planned: Vec<_> = value["segments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|segment| {
                assert_eq!(segment["state"], "done");
                let start = segment["output_frame_start"].as_u64().unwrap();
                let count = segment["output_frame_count"].as_u64().unwrap();
                serde_json::json!({
                    "index": segment["index"],
                    "target_start_frame": start,
                    "target_end_frame_exclusive": start + count,
                    "target_start_pts": segment["source_start_pts"],
                    "target_end_pts": segment["source_last_pts"],
                    "seek_start_frame": start,
                    "seek_start_pts": segment["source_start_pts"],
                })
            })
            .collect();
        assert!(!planned.is_empty());
        let plan = value["plan"].as_object_mut().unwrap();
        plan.insert("strategy".to_owned(), serde_json::json!(strategy));
        plan.insert("state".to_owned(), serde_json::json!("complete"));
        plan.insert("segments".to_owned(), serde_json::json!(planned));
        for key in ["decode", "frames_per_segment", "output_fps"] {
            plan.remove(key);
        }
    } else {
        value.as_object_mut().unwrap().remove("plan");
    }
    for segment in value["segments"].as_array_mut().unwrap() {
        let segment = segment.as_object_mut().unwrap();
        segment.remove("first_frame_sha256");
        segment.remove("eof");
    }
    fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
    let reloaded = JobManifest::load(&path).unwrap();
    if strategy.is_some() {
        let plan = reloaded.plan.as_ref().unwrap();
        assert_ne!(plan.strategy, SegmentPlanStrategy::SequentialDecode);
        assert!(plan.decode.is_none());
        assert_eq!(plan.segments.len(), reloaded.segments.len());
    } else {
        assert!(reloaded.plan.is_none());
    }
}

/// 旧版で途中まで処理した (ここでは全セグメント Done、出力の公開前に失敗した) 作業フォルダを作る。
fn leave_v5_12_work_dir(dir: &Path, strategy: Option<&str>) -> VideoUpscaleJob {
    let mut job = fixture_job(dir, "valid-variable-timing-mpeg2.ts");
    job.options.scale = VideoUpscaleScale::X2;
    job.options.quality = VideoUpscaleQuality::Q1;
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    run_with(&job, 24, &nearest_upscale, &cancel, &notices).unwrap();
    let _ = fs::remove_file(final_part_path_for(&job.source_path));
    rewrite_manifest_as_v5_12(&job, strategy);
    job
}

fn run_counting(job: &VideoUpscaleJob) -> (Result<FinalizeResult, String>, usize, Vec<String>) {
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let result = run_with(
        job,
        24,
        &|image, cancel| {
            calls.fetch_add(1, Ordering::Relaxed);
            nearest_upscale(image, cancel)
        },
        &cancel,
        &notices,
    );
    (result, calls.load(Ordering::Relaxed), notices.into_inner())
}

/// Include orphan .part files and file names, so both deletion and rewriting
/// of any intermediate file are detected on rejected resumes.
fn intermediate_file_bytes(job: &VideoUpscaleJob) -> Vec<(PathBuf, Vec<u8>)> {
    let mut paths = vec![manifest_path_for(&job.source_path)];
    paths.extend(
        fs::read_dir(segments_dir_for(&work_dir_for(&job.source_path)))
            .unwrap()
            .map(|entry| entry.unwrap().path()),
    );
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let bytes = fs::read(&path).unwrap();
            (path, bytes)
        })
        .collect()
}

#[test]
fn sequential_legacy_manifest_same_settings_restarts_from_first_frame() {
    for strategy in LEGACY_STRATEGIES {
        let temp = tempfile::tempdir().unwrap();
        let job = leave_v5_12_work_dir(temp.path(), strategy);
        let (result, calls, notices) = run_counting(&job);
        result.unwrap();
        assert_eq!(calls, 48, "{strategy:?}");
        assert_eq!(
            notices,
            vec!["以前の途中データは使えないため最初から処理します".to_owned()]
        );
    }
}

#[test]
fn sequential_legacy_manifest_changed_settings_restarts_with_current_settings() {
    // 登録画面の既定 (4x / Q3)、倍率だけ、品質だけの変更。
    let cases = [
        (VideoUpscaleScale::X4, VideoUpscaleQuality::Q3),
        (VideoUpscaleScale::X4, VideoUpscaleQuality::Q1),
        (VideoUpscaleScale::X2, VideoUpscaleQuality::Q3),
    ];
    for strategy in LEGACY_STRATEGIES {
        for (scale, quality) in cases {
            let temp = tempfile::tempdir().unwrap();
            let mut job = leave_v5_12_work_dir(temp.path(), strategy);
            let path = manifest_path_for(&job.source_path);
            let mut old_manifest = JobManifest::load(&path).unwrap();
            old_manifest.progress.completed_frames = 999;
            old_manifest.progress.next_output_frame_index = 999;
            old_manifest.save_atomic(&path).unwrap();
            let work_dir = work_dir_for(&job.source_path);
            let stale_part = segment_part_path(&work_dir, 99);
            fs::write(&stale_part, b"old worker part").unwrap();
            fs::write(&job.output_path, b"existing finished output").unwrap();
            fs::write(&job.sidecar_path, b"existing metadata").unwrap();
            let source_bytes = fs::read(&job.source_path).unwrap();
            let oracle: Vec<_> = full_decode(&job.source_path)
                .iter()
                .map(|frame| image_hash(&rgba_image(frame)))
                .collect();
            assert_eq!(oracle.len(), 48);
            job.options.scale = scale;
            job.options.quality = quality;
            let cancel = Arc::new(AtomicBool::new(false));
            let progress = VideoUpscaleProgressShared::new(job.info.estimated_frames);
            progress.frames_done.store(999, Ordering::Relaxed);
            progress.rate_base_frames.store(999, Ordering::Relaxed);
            progress.elapsed_ms.store(999, Ordering::Relaxed);
            let observed = RefCell::new(Vec::new());
            let notices = RefCell::new(Vec::new());
            let mut source = SequentialVideoInput::open(&job.source_path).unwrap();
            let decode = source.compatibility(ffmpeg_fingerprint(&cancel).unwrap());
            run_segmented_video_only(
                &job,
                &final_part_path_for(&job.source_path),
                &mut source,
                decode,
                &|image, cancel| {
                    if observed.borrow().is_empty() {
                        let reset = JobManifest::load(&path).unwrap();
                        assert!(reset.segments.is_empty());
                        assert_eq!(reset.progress.completed_frames, 0);
                        assert_eq!(reset.progress.next_output_frame_index, 0);
                        assert_eq!(progress.frames_done.load(Ordering::Relaxed), 0);
                        assert_eq!(progress.rate_base_frames.load(Ordering::Relaxed), 0);
                        assert_eq!(progress.elapsed_ms.load(Ordering::Relaxed), 0);
                        assert!(!stale_part.exists());
                    }
                    observed.borrow_mut().push(image_hash(image));
                    nearest_upscale(image, cancel)
                },
                24,
                &cancel,
                &progress,
                &|notice| notices.borrow_mut().push(notice),
                &|_| {},
            )
            .unwrap();
            assert_eq!(
                *observed.borrow(),
                oracle,
                "{strategy:?} {scale:?} {quality:?}"
            );
            assert_eq!(
                notices.into_inner(),
                vec!["以前の途中データは使えないため最初から処理します".to_owned()]
            );
            let manifest = JobManifest::load(&path).unwrap();
            assert_eq!(manifest.options.scale, scale.factor());
            assert_eq!(manifest.options.quality_level, quality.level());
            assert_eq!(
                (manifest.output.width, manifest.output.height),
                job.info.output_size(scale)
            );
            assert_eq!(
                manifest.plan.as_ref().unwrap().strategy,
                SegmentPlanStrategy::SequentialDecode
            );
            assert_eq!(manifest.progress.completed_frames, 48);
            assert_eq!(manifest.progress.next_output_frame_index, 48);
            assert_eq!(progress.frames_done.load(Ordering::Relaxed), 48);
            assert_eq!(progress.rate_base_frames.load(Ordering::Relaxed), 0);
            assert!(!stale_part.exists());
            assert_eq!(fs::read(&job.source_path).unwrap(), source_bytes);
            assert_eq!(
                fs::read(&job.output_path).unwrap(),
                b"existing finished output"
            );
            assert_eq!(fs::read(&job.sidecar_path).unwrap(), b"existing metadata");
        }
    }
}

#[test]
fn sequential_legacy_manifest_stale_source_or_foreign_owner_preserves_data() {
    for strategy in LEGACY_STRATEGIES {
        let temp = tempfile::tempdir().unwrap();
        let original_job = leave_v5_12_work_dir(temp.path(), strategy);
        let source_bytes = fs::read(&original_job.source_path).unwrap();
        let work_dir = work_dir_for(&original_job.source_path);
        fs::write(segment_part_path(&work_dir, 99), b"old worker part").unwrap();
        let before = intermediate_file_bytes(&original_job);
        for change in ["size", "content", "extension"] {
            for settings_changed in [false, true] {
                let mut job = original_job.clone();
                fs::write(&job.source_path, &source_bytes).unwrap();
                let expected = match change {
                    "size" => {
                        let mut changed = source_bytes.clone();
                        changed.extend_from_slice(b"changed source");
                        fs::write(&job.source_path, changed).unwrap();
                        "stale source: size changed"
                    }
                    "content" => {
                        let mut changed = source_bytes.clone();
                        // Keep the demuxer header intact; only the final byte changes.
                        *changed.last_mut().unwrap() ^= 1;
                        fs::write(&job.source_path, changed).unwrap();
                        "stale source: head/tail content hash mismatch"
                    }
                    _ => {
                        let alternate = job.source_path.with_extension("mpg");
                        fs::write(&alternate, &source_bytes).unwrap();
                        job.source_path = alternate;
                        job.output_path = derived_video_path_for(&job.source_path);
                        job.sidecar_path = derived_sidecar_path_for(&job.source_path);
                        assert_eq!(work_dir_for(&job.source_path), work_dir);
                        "同じ名前の別の動画"
                    }
                };
                if settings_changed {
                    job.options.scale = VideoUpscaleScale::X4;
                    job.options.quality = VideoUpscaleQuality::Q3;
                }
                let (result, calls, notices) = run_counting(&job);
                let error = result.err().unwrap();
                assert!(
                    error.contains(expected),
                    "{strategy:?} {change} {settings_changed}: {error}"
                );
                assert!(!error.contains("前回の途中データと設定が違います"));
                assert_eq!(calls, 0);
                assert!(notices.is_empty());
                assert_eq!(intermediate_file_bytes(&job), before);
            }
        }
    }
}

#[test]
fn sequential_invalid_manifest_fails_without_resetting_data() {
    // Detailed missing-field coverage also lives in
    // sequential_corrupt_new_manifest_never_resets_or_deletes_data.
    let temp = tempfile::tempdir().unwrap();
    let mut job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    job.options.scale = VideoUpscaleScale::X2;
    job.options.quality = VideoUpscaleQuality::Q1;
    let work_dir = work_dir_for(&job.source_path);
    fs::create_dir_all(segments_dir_for(&work_dir)).unwrap();
    let mut manifest = create_initial_manifest(&job).unwrap();
    manifest.plan = Some(test_sequential_plan(&job));
    manifest.segments.push(done_entry(0, 0, 3, true, &work_dir));
    fs::write(segment_part_path(&work_dir, 99), b"old part").unwrap();
    let path = manifest_path_for(&job.source_path);
    for defect in ["unsupported_legacy", "unsupported_new", "corrupt_new"] {
        let mut invalid = manifest.clone();
        match defect {
            "unsupported_legacy" => {
                invalid.schema += 1;
                invalid.plan = None;
            }
            "unsupported_new" => invalid.schema += 1,
            _ => invalid.plan.as_mut().unwrap().decode = None,
        }
        invalid.save_atomic(&path).unwrap();
        let before = intermediate_file_bytes(&job);
        for settings_changed in [false, true] {
            job.options.scale = if settings_changed {
                VideoUpscaleScale::X4
            } else {
                VideoUpscaleScale::X2
            };
            let (result, calls, notices) = run_counting(&job);
            let error = result.err().unwrap();
            let expected = if defect.starts_with("unsupported") {
                "unsupported segment manifest schema"
            } else if settings_changed {
                "segment plan drift"
            } else {
                "invalid sequential segment manifest"
            };
            assert!(error.contains(expected), "{defect}: {error}");
            assert_eq!(calls, 0);
            assert!(notices.is_empty());
            assert_eq!(intermediate_file_bytes(&job), before);
        }
    }
}

#[test]
fn sequential_new_manifest_changed_settings_fails_before_decode_and_preserves_data() {
    // v5.13.0 で作った途中データでも同じ (設計 §9.7 の意図どおりの失敗)。
    let temp = tempfile::tempdir().unwrap();
    let mut job = fixture_job(temp.path(), "valid-variable-timing-mpeg2.ts");
    job.options.scale = VideoUpscaleScale::X2;
    job.options.quality = VideoUpscaleQuality::Q1;
    let cancel = Arc::new(AtomicBool::new(false));
    run_with(
        &job,
        24,
        &nearest_upscale,
        &cancel,
        &RefCell::new(Vec::new()),
    )
    .unwrap();
    let _ = fs::remove_file(final_part_path_for(&job.source_path));
    fs::write(
        segment_part_path(&work_dir_for(&job.source_path), 99),
        b"old part",
    )
    .unwrap();
    let before = intermediate_file_bytes(&job);
    for (scale, quality, expected) in [
        (
            VideoUpscaleScale::X4,
            VideoUpscaleQuality::Q3,
            "output dimensions changed",
        ),
        (
            VideoUpscaleScale::X4,
            VideoUpscaleQuality::Q1,
            "output dimensions changed",
        ),
        (
            VideoUpscaleScale::X2,
            VideoUpscaleQuality::Q3,
            "quality level changed",
        ),
    ] {
        job.options.scale = scale;
        job.options.quality = quality;
        let (result, calls, notices) = run_counting(&job);
        let error = result.err().unwrap();
        assert!(
            error.contains(&format!("segment plan drift: {expected}")),
            "{error}"
        );
        assert!(error.contains("前回の途中データと設定が違います。『この動画のアップスケールを削除』で途中データを消してから登録し直してください"));
        assert_eq!(calls, 0);
        assert!(notices.is_empty());
        assert_eq!(intermediate_file_bytes(&job), before);
    }
}

// Regression for the 5ch report ">>60" (RGBA変換に失敗しました: input changed).
// Every AI input must match an independent, per-frame BILINEAR conversion to
// the job size, including changes inside a segment and on its first frame.
fn assert_mid_stream_run(
    job: &VideoUpscaleJob,
    frames_per_segment: u64,
    expected_count: usize,
    resized_frames: usize,
) -> Vec<String> {
    let decoded = full_decode(&job.source_path);
    assert_eq!(decoded.len(), expected_count);
    assert_eq!(
        decoded
            .iter()
            .filter(|frame| frame.width() != job.info.width || frame.height() != job.info.height)
            .count(),
        resized_frames
    );
    let expected: Vec<_> = decoded
        .iter()
        .map(|frame| image_hash(&rgba_image_at_size(frame, job.info.width, job.info.height)))
        .collect();
    let observed = RefCell::new(Vec::new());
    let upscale = |image: &DynamicImage, cancel: &Arc<AtomicBool>| {
        assert_eq!(
            (image.width(), image.height()),
            (job.info.width, job.info.height)
        );
        observed.borrow_mut().push(image_hash(image));
        nearest_upscale(image, cancel)
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    run_with(job, frames_per_segment, &upscale, &cancel, &notices).unwrap();
    assert_eq!(*observed.borrow(), expected);
    assert_resize_notices(&notices.borrow(), resized_frames);
    assert_output(job, expected_count, None);
    expected
}

fn assert_resize_notices(notices: &[String], resized_frames: usize) {
    if resized_frames == 0 {
        assert!(notices.is_empty(), "{notices:?}");
    } else {
        assert_eq!(
            notices,
            &[format!(
                "大きさの違うフレームが {resized_frames} 枚あったため、動画の大きさに合わせて引き伸ばしました"
            )]
        );
    }
}

fn mid_stream_fixture(name: &str, frames_per_segment: u64, resized_frames: usize) {
    let dir = tempfile::tempdir().unwrap();
    let mut job = fixture_job(dir.path(), name);
    job.options.scale = VideoUpscaleScale::X4;
    let decoded: Vec<_> = full_decode(&job.source_path)
        .iter()
        .map(|frame| (frame.format(), frame.width(), frame.height()))
        .collect();
    assert_eq!(decoded.len(), 12, "{name}: {decoded:?}");
    assert_ne!(decoded[5], decoded[6], "{name}: {decoded:?}");
    assert_mid_stream_run(&job, frames_per_segment, 12, resized_frames);
}

#[test]
fn mid_stream_pixel_format_change_inside_segment() {
    mid_stream_fixture("mjpeg-format-change.avi", 10, 0);
}

#[test]
fn mid_stream_pixel_format_change_on_segment_boundary() {
    mid_stream_fixture("mjpeg-format-change.avi", 6, 0);
}

#[test]
fn mid_stream_size_change_inside_segment() {
    mid_stream_fixture("mjpeg-size-change.avi", 10, 6);
}

#[test]
fn mid_stream_size_change_on_segment_boundary() {
    mid_stream_fixture("mjpeg-size-change.avi", 6, 6);
}

/// Rewrite one field of packet 8 (1-based) SOF0 in a copy of the clean
/// fixture. The packet still decodes without InvalidData, but with a different
/// size or pixel format, as a damaged camera frame header could.
fn damaged_sof_roundtrip(resized_frames: usize, edit: impl Fn(&mut [u8])) {
    let dir = tempfile::tempdir().unwrap();
    let mut job = fixture_job(dir.path(), "mjpeg-clean.avi");
    job.options.scale = VideoUpscaleScale::X4;
    let mut bytes = fs::read(&job.source_path).unwrap();
    let packet = bytes
        .windows(10)
        .enumerate()
        .filter(|(_, w)| &w[..4] == b"00dc" && w[8..10] == [0xff, 0xd8])
        .map(|(i, _)| i + 8)
        .nth(7)
        .unwrap();
    let sof = packet
        + bytes[packet..]
            .windows(2)
            .position(|w| w == [0xff, 0xc0])
            .unwrap();
    edit(&mut bytes[sof + 2..]);
    fs::write(&job.source_path, bytes).unwrap();
    let decoded: Vec<_> = full_decode(&job.source_path)
        .iter()
        .map(|frame| (frame.format(), frame.width(), frame.height()))
        .collect();
    assert_eq!(decoded.len(), 30);
    assert_ne!(decoded[6], decoded[7], "{decoded:?}");
    assert_eq!(decoded[6], decoded[8], "{decoded:?}");
    assert_mid_stream_run(&job, 10, 30, resized_frames);
    assert_mjpeg_audio_video_duration(&job);
}

#[test]
fn mid_stream_damaged_sof_height() {
    // SOF0 segment: length(2) precision(1) height(2) width(2) ...
    damaged_sof_roundtrip(1, |sof| sof[3..5].copy_from_slice(&240_u16.to_be_bytes()));
}

#[test]
fn mid_stream_damaged_sof_sampling() {
    // First component sampling 0x22 (4:2:0) -> 0x21 (decoded as 4:2:2).
    damaged_sof_roundtrip(0, |sof| {
        assert_eq!(sof[9], 0x22);
        sof[9] = 0x21;
    });
}

#[test]
fn mid_stream_size_change_resume_hashes_and_notice_counts() {
    let dir = tempfile::tempdir().unwrap();
    let mut job = fixture_job(dir.path(), "mjpeg-size-change.avi");
    job.options.scale = VideoUpscaleScale::X4;
    let expected = assert_mid_stream_run(&job, 4, 12, 6);
    let path = manifest_path_for(&job.source_path);
    let completed = JobManifest::load(&path).unwrap();
    assert!(completed.plan_is_complete(&work_dir_for(&job.source_path)));
    assert_eq!(completed.segments.len(), 3);
    let observed = RefCell::new(Vec::new());
    let upscale = |image: &DynamicImage, cancel: &Arc<AtomicBool>| {
        assert_eq!(
            (image.width(), image.height()),
            (job.info.width, job.info.height)
        );
        observed.borrow_mut().push(image_hash(image));
        nearest_upscale(image, cancel)
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let notices = RefCell::new(Vec::new());
    // First keep just the first segment, as in material_roundtrip. Then keep
    // two: the skipped prefix itself contains two different-sized frames.
    for keep in [1, 2] {
        let mut manifest = JobManifest::load(&path).unwrap();
        let reused = manifest.segments[..keep]
            .iter()
            .map(|entry| entry.output_frame_count as usize)
            .sum::<usize>();
        manifest.segments.truncate(keep);
        manifest.segments[keep - 1].eof = Some(false);
        manifest.save_atomic(&path).unwrap();
        observed.borrow_mut().clear();
        notices.borrow_mut().clear();
        run_with(&job, 4, &upscale, &cancel, &notices).unwrap();
        assert_eq!(&*observed.borrow(), &expected[reused..]);
        assert_resize_notices(&notices.borrow(), 6);
        assert_output(&job, 12, None);
    }
    notices.borrow_mut().clear();
    run_with(
        &job,
        4,
        &|_, _| panic!("complete retry invoked AI"),
        &cancel,
        &notices,
    )
    .unwrap();
    assert!(
        notices.borrow().is_empty(),
        "complete EOF reuse must not decode or notify again"
    );
}

#[test]
fn mid_stream_size_change_and_unreadable_frame_notices() {
    let dir = tempfile::tempdir().unwrap();
    let mut job = fixture_job(dir.path(), "mjpeg-size-change.avi");
    job.options.scale = VideoUpscaleScale::X4;
    let mut oracle = full_decode(&job.source_path);
    assert_eq!(oracle.len(), 12);
    // Packet 9 is already in the smaller half; replacing it keeps six frames
    // of the different size, and exercises both notices in the same run.
    oracle[8] = reference_video_frame(&oracle[7]).unwrap();
    let expected: Vec<_> = oracle
        .iter()
        .map(|frame| image_hash(&rgba_image_at_size(frame, job.info.width, job.info.height)))
        .collect();
    let mut bytes = fs::read(&job.source_path).unwrap();
    let chunk = bytes
        .windows(10)
        .enumerate()
        .filter(|(_, w)| &w[..4] == b"00dc" && w[8..10] == [0xff, 0xd8])
        .map(|(i, _)| i)
        .nth(8)
        .unwrap();
    let size = u32::from_le_bytes(bytes[chunk + 4..chunk + 8].try_into().unwrap()) as usize;
    let start = chunk + 8;
    bytes[start..start + size.min(600)].fill(0);
    fs::write(&job.source_path, bytes).unwrap();
    let observed = RefCell::new(Vec::new());
    let upscale = |image: &DynamicImage, cancel: &Arc<AtomicBool>| {
        assert_eq!(
            (image.width(), image.height()),
            (job.info.width, job.info.height)
        );
        observed.borrow_mut().push(image_hash(image));
        nearest_upscale(image, cancel)
    };
    let notices = RefCell::new(Vec::new());
    run_with(
        &job,
        10,
        &upscale,
        &Arc::new(AtomicBool::new(false)),
        &notices,
    )
    .unwrap();
    assert_eq!(*observed.borrow(), expected);
    assert_eq!(
        &*notices.borrow(),
        &[
            "読めないフレームが 1 枚あったため、直前のフレームで補いました",
            "大きさの違うフレームが 6 枚あったため、動画の大きさに合わせて引き伸ばしました",
        ]
    );
    assert_output(&job, 12, None);
}

#[test]
fn ai_idle_release_video_pause_returns_use_and_resume_reacquires_without_gpu() {
    for cancelled in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let (job, _) = synthetic_setup(temp.path(), 3);
        job.pause.store(true, Ordering::Release);
        let cancel = Arc::new(AtomicBool::new(false));
        let tracker = Arc::new(crate::ai::idle_release::AiUseTracker::default());
        drop(tracker.begin());
        let worker_tracker = tracker.clone();
        let worker_job = job.clone();
        let worker_cancel = cancel.clone();
        let (paused, waiting) = std::sync::mpsc::channel();
        let worker = thread::spawn(move || {
            let scope = video_job_ai_hold(worker_tracker.clone());
            assert_eq!(worker_tracker.hold_count_for_test(), 1);
            assert!(!worker_tracker.consume_release_for_test());
            let result = pause_at_boundary(&worker_job, &worker_cancel, &|is_paused| {
                scope(is_paused);
                if is_paused {
                    paused.send(()).unwrap();
                }
            });
            assert_eq!(
                worker_tracker.hold_count_for_test(),
                usize::from(!cancelled)
            );
            result
        });
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(tracker.hold_count_for_test(), 0);
        tracker.request_early_release();
        assert!(tracker.consume_release_for_test());
        if cancelled {
            cancel.store(true, Ordering::Release);
        } else {
            job.pause.store(false, Ordering::Release);
        }
        assert_eq!(worker.join().unwrap().is_err(), cancelled);
        assert_eq!(tracker.hold_count_for_test(), 0);
        assert!(!job.paused_idle.load(Ordering::Acquire));
    }
}
