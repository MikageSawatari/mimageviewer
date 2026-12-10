//! 動画の現在フレームを静止画出力用に抽出する one-shot helper。
//!
//! メイン再生デコーダとは独立した FFmpeg input を開き、指定 pts 近傍の 1 フレームを
//! RGBA8 に変換して返す。呼び出し側は必ず worker thread から呼ぶこと。

use std::path::Path;

#[derive(Debug)]
pub struct CapturedVideoFrame {
    pub target_secs: f64,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// `user_rotation` is a request-time snapshot; this worker never queries its DB.
pub fn capture_frame(
    path: &Path,
    target_secs: f64,
    user_rotation: crate::rotation_db::Rotation,
) -> Result<CapturedVideoFrame, String> {
    use ffmpeg::format::Pixel;
    use ffmpeg::media::Type as MediaType;
    use ffmpeg::software::scaling::{Context as ScaleContext, Flags as ScaleFlags};
    use ffmpeg::util::frame::video::Video;
    use ffmpeg_the_third as ffmpeg;

    if !target_secs.is_finite() {
        return Err("target secs is not finite".to_string());
    }
    let target_secs = target_secs.max(0.0);

    ffmpeg::init().map_err(|e| format!("ffmpeg init failed: {e}"))?;

    let mut input = ffmpeg::format::input(path)
        .map_err(|e| format!("open input failed: {}: {e}", path.display()))?;
    let timeline = crate::video::media_timeline::MediaTimeline::from_input(&input);
    let video_stream = input
        .streams()
        .best(MediaType::Video)
        .ok_or_else(|| "video stream not found".to_string())?;
    let stream_idx = video_stream.index();
    let time_base = video_stream.time_base();
    let tb_num = time_base.numerator() as f64;
    let tb_den = time_base.denominator() as f64;
    let orientation = crate::video::display_metadata::orientation_from_stream(&video_stream);
    let timestamp_epsilon_secs = timestamp_epsilon_secs(tb_num, tb_den);
    let params = video_stream.parameters();

    let codec_ctx = ffmpeg::codec::context::Context::from_parameters(params)
        .map_err(|e| format!("codec ctx failed: {e}"))?;
    let mut decoder = codec_ctx
        .decoder()
        .video()
        .map_err(|e| format!("decoder open failed: {e}"))?;
    let src_w = decoder.width();
    let src_h = decoder.height();
    if src_w == 0 || src_h == 0 {
        return Err("video frame size is zero".to_string());
    }
    // `decoder.format()` は HW accel attach 時に `Pixel::D3D11` を返し swscale
    // `av_assert0` → `abort()` を踏むので、scaler は **frame 取得後に lazy 構築**
    // する。HW frame は `prepare_frame_for_swscale` で SW download してから渡す。
    // (詳細は `src/video/swscale_helpers.rs`)

    let target_pts = timeline.media_to_av_time_base(target_secs);
    let mut reader = crate::video::keyframe_seek::PacketReader::default();
    reader
        .seek(&mut input, -1, target_pts, Some(stream_idx), || false)
        .map_err(|e| format!("seek failed: target={target_secs:.3}s: {e}"))?;
    decoder.flush();

    let mut got_frame: Option<(Video, f64)> = None;
    let mut before_frame: Option<(Video, f64)> = None;
    // Normal preroll can exceed 240 packets/frames for a long GOP. Finish only
    // after reaching the target or draining EOF; a read error is not an EOF.
    loop {
        let draining = match reader.next(&mut input) {
            Some(Ok((packet_stream_idx, packet))) => {
                if packet_stream_idx != stream_idx {
                    continue;
                }
                if decoder.send_packet(&packet).is_err() {
                    continue;
                }
                false
            }
            Some(Err(e)) => return Err(format!("read packet failed: {e}")),
            None => {
                decoder
                    .send_eof()
                    .map_err(|e| format!("screenshot decoder drain failed: {e}"))?;
                true
            }
        };
        let mut frame = Video::empty();
        while decoder.receive_frame(&mut frame).is_ok() {
            let Some(raw_pts) = crate::video::decoder::video_frame_timestamp(&frame) else {
                frame = Video::empty();
                continue;
            };
            let pts_secs = timeline.raw_to_media_secs(raw_pts as f64 * tb_num / tb_den);
            if (pts_secs - target_secs).abs() <= timestamp_epsilon_secs {
                got_frame = Some((frame, pts_secs));
                break;
            }
            if pts_secs < target_secs {
                before_frame = Some((frame, pts_secs));
            } else {
                let choose_after = before_frame
                    .as_ref()
                    .map(|(_, before_pts)| {
                        (pts_secs - target_secs).abs() <= (target_secs - *before_pts).abs()
                    })
                    .unwrap_or(true);
                got_frame = if choose_after {
                    Some((frame, pts_secs))
                } else {
                    before_frame.take()
                };
                break;
            }
            frame = Video::empty();
        }
        if got_frame.is_some() || draining {
            break;
        }
    }

    let (frame, decoded_pts_secs) = got_frame
        .or(before_frame)
        .ok_or_else(|| format!("frame not found near {target_secs:.3}s"))?;
    // HW (D3D11) frame は SW download してから scaler に渡す。
    let mut sw_holder: Option<Video> = None;
    let frame_for_scaler =
        crate::video::swscale_helpers::prepare_frame_for_swscale(&frame, &mut sw_holder)
            .map_err(|e| format!("screenshot: {e}"))?;
    let cur_src_fmt = frame_for_scaler.format();
    let mut scaler = ScaleContext::get(
        cur_src_fmt,
        src_w,
        src_h,
        Pixel::RGBA,
        src_w,
        src_h,
        ScaleFlags::BILINEAR,
    )
    .map_err(|e| format!("sws_scale init failed: {e}"))?;
    let mut rgba = Video::empty();
    scaler
        .run(frame_for_scaler, &mut rgba)
        .map_err(|e| format!("sws_scale failed: {e}"))?;
    let stride = rgba.stride(0);
    let needed = (src_w * 4) as usize;
    let plane = rgba.data(0);
    let buf = if stride == needed {
        plane[..needed * src_h as usize].to_vec()
    } else {
        let mut out = Vec::with_capacity(needed * src_h as usize);
        for row in 0..src_h as usize {
            let start = row * stride;
            out.extend_from_slice(&plane[start..start + needed]);
        }
        out
    };

    let (width, height, rgba) =
        orient_capture_rgba(src_w, src_h, &buf, orientation, user_rotation)?;

    Ok(CapturedVideoFrame {
        target_secs: decoded_pts_secs,
        width,
        height,
        rgba,
    })
}

/// Apply container orientation first, then the request-time persisted rotation.
/// Display-only mirroring never enters a pixel-producing capture request.
fn orient_capture_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    stream_orientation: crate::video::display_metadata::VideoOrientation,
    user_rotation: crate::rotation_db::Rotation,
) -> Result<(u32, u32, Vec<u8>), String> {
    let (width, height, rgba) =
        crate::video::display_metadata::orient_rgba(width, height, rgba, stream_orientation)?;
    if user_rotation.is_none() {
        return Ok((width, height, rgba));
    }
    let image = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| "invalid RGBA buffer for video capture rotation".to_string())?;
    let rotated =
        crate::capture::rotate_dynamic_image(image::DynamicImage::ImageRgba8(image), user_rotation)
            .into_rgba8();
    Ok((rotated.width(), rotated.height(), rotated.into_raw()))
}

fn timestamp_epsilon_secs(tb_num: f64, tb_den: f64) -> f64 {
    if tb_num.is_finite() && tb_den.is_finite() && tb_num > 0.0 && tb_den > 0.0 {
        (tb_num / tb_den * 0.5).clamp(1.0e-9, 1.0e-6)
    } else {
        1.0e-6
    }
}

#[cfg(test)]
pub(crate) mod timeline_test_support {
    use std::path::{Path, PathBuf};

    /// Second item is the content's start on the media axis, not container start_time.
    pub(crate) const VIDEO_FIXTURES: &[(&str, f64)] = &[
        ("small-origin.ts", 0.0),
        ("large-origin.ts", 0.0),
        ("wrap-origin.ts", 0.0),
        ("interlaced-origin.ts", 0.0),
        ("late-audio-origin.ts", 0.0),
        ("large-origin.mpg", 0.0),
        ("positive-origin.mkv", 10.0),
    ];

    pub(crate) fn fixture(name: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/timeline-origin")
            .join(name);
        assert!(path.is_file(), "missing fixture {}", path.display());
        path
    }

    pub(crate) fn assert_colour(rgba: &[u8], width: u32, height: u32, second: usize) {
        const RGB: [[u8; 3]; 12] = [
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 255, 0],
            [255, 0, 255],
            [0, 255, 255],
            [255, 255, 255],
            [0, 0, 0],
            [255, 128, 0],
            [128, 0, 255],
            [0, 128, 128],
            [128, 128, 128],
        ];
        let offset = ((height / 2 * width + width / 2) * 4) as usize;
        let pixel = &rgba[offset..offset + 3];
        for (actual, expected) in pixel.iter().zip(RGB[second]) {
            assert!(
                actual.abs_diff(expected) <= 5,
                "second={second} RGB={pixel:?}, expected={:?}",
                RGB[second]
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::rotation_db::Rotation;
    use crate::video::display_metadata::VideoOrientation;

    fn asymmetric_pixels() -> Vec<u8> {
        (1..=6_u8)
            .flat_map(|id| [id, id + 40, id + 80, id + 120])
            .collect()
    }

    #[test]
    fn video_rotation_1039_capture_without_user_rotation_is_bit_identical() {
        let pixels = asymmetric_pixels();
        for degrees in [0, 90, 180, 270] {
            for reflected in [false, true] {
                let stream = VideoOrientation::new(degrees, reflected);
                let previous =
                    crate::video::display_metadata::orient_rgba(3, 2, &pixels, stream).unwrap();
                let capture =
                    super::orient_capture_rgba(3, 2, &pixels, stream, Rotation::None).unwrap();
                assert_eq!(capture, previous);
                if stream == VideoOrientation::IDENTITY {
                    assert_eq!(capture, (3, 2, pixels.clone()));
                }
            }
        }
    }

    #[test]
    fn video_rotation_1039_capture_quarter_turns_place_asymmetric_pixels_at_expected_coordinates() {
        let pixels = asymmetric_pixels();
        for (rotation, expected_width, expected_height, expected_ids) in [
            (Rotation::Cw90, 2, 3, [4, 1, 5, 2, 6, 3]),
            (Rotation::Cw180, 3, 2, [6, 5, 4, 3, 2, 1]),
            (Rotation::Cw270, 2, 3, [3, 6, 2, 5, 1, 4]),
        ] {
            let (width, height, rgba) =
                super::orient_capture_rgba(3, 2, &pixels, VideoOrientation::IDENTITY, rotation)
                    .unwrap();
            assert_eq!((width, height), (expected_width, expected_height));
            for (offset, id) in expected_ids.into_iter().enumerate() {
                assert_eq!(
                    &rgba[offset * 4..offset * 4 + 4],
                    &pixels[(id - 1) * 4..id * 4],
                    "rotation={rotation:?}, coordinate=({}, {})",
                    offset as u32 % width,
                    offset as u32 / width
                );
            }
        }
    }

    #[test]
    fn video_rotation_1039_capture_stream_then_user_matches_screen_without_display_mirror() {
        let pixels = asymmetric_pixels();
        for degrees in [0, 90, 180, 270] {
            for reflected in [false, true] {
                let stream = VideoOrientation::new(degrees, reflected);
                for rotation in [
                    Rotation::None,
                    Rotation::Cw90,
                    Rotation::Cw180,
                    Rotation::Cw270,
                ] {
                    let screen = crate::video::display_metadata::effective_display_orientation(
                        stream,
                        crate::video::display_metadata::user_rotation_orientation(rotation),
                        false,
                        false,
                    );
                    let expected =
                        crate::video::display_metadata::orient_rgba(3, 2, &pixels, screen).unwrap();
                    let capture =
                        super::orient_capture_rgba(3, 2, &pixels, stream, rotation).unwrap();
                    assert_eq!(capture, expected, "stream={stream:?}, user={rotation:?}");
                }
            }
        }
    }

    #[test]
    fn mpeg_keyframe_seek_screenshot_matches_frame_oracle_and_drains_eof() {
        use crate::video::keyframe_seek_test_support::{Fixture, WORKER_FIXTURES, assert_frame_id};
        for name in WORKER_FIXTURES {
            let fixture = Fixture::load(name);
            let mut targets = fixture.targets();
            if *name == "long-gop.ts" {
                // 60 fps, six-second GOP: over 240 video packets precede 5.4s.
                targets.push(5.4);
            }
            for target in targets {
                let expected = fixture.nearest(target);
                let image =
                    super::capture_frame(&fixture.path, target, crate::rotation_db::Rotation::None)
                        .unwrap_or_else(|e| panic!("{name} target={target}: {e}"));
                assert_frame_id(
                    &image.rgba,
                    image.width,
                    image.height,
                    expected.frame_id,
                    &format!("{name} screenshot target={target}"),
                );
                assert!(
                    (image.target_secs - expected.media_secs).abs() < 1.0e-6,
                    "{name} target={target}: actual={}, expected={}",
                    image.target_secs,
                    expected.media_secs,
                );
            }
        }
    }

    #[test]
    fn timeline_origin_screenshot_returns_requested_colour() {
        use super::timeline_test_support::{VIDEO_FIXTURES, assert_colour, fixture};
        for &(name, content_start) in VIDEO_FIXTURES {
            let path = fixture(name);
            for second in [0, 4, 11] {
                let target = content_start + second as f64 + 0.5;
                let image = super::capture_frame(&path, target, crate::rotation_db::Rotation::None)
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                assert!(
                    (image.target_secs - target).abs() < 0.08,
                    "{name}: {} != {target}",
                    image.target_secs
                );
                assert_colour(&image.rgba, image.width, image.height, second);
            }
        }
    }

    #[test]
    fn timestamp_epsilon_is_tiny_even_for_millisecond_timebase() {
        let eps = super::timestamp_epsilon_secs(1.0, 1000.0);
        assert!(eps <= 1.0e-6);
    }
}
