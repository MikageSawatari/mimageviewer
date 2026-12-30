use super::*;
use crate::settings::VideoDeinterlaceMode;
use crate::video::engine::actor::state_code;
use crate::video::engine::{EngineEvent, state::DecoderEvent};
use crate::video::{EngineEventSender, VideoUiWake};
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

const FIXTURES: [(&str, bool); 5] = [
    ("h264_pyramid.mp4", true),
    ("h264_vfr.mp4", true),
    ("h264_no_reorder_info.mp4", false),
    ("hevc_one_layer.mp4", true),
    ("hevc_five_layers.mp4", false),
];

struct Fixture {
    params: ffmpeg_the_third::codec::Parameters,
    packets: Vec<ffmpeg_the_third::Packet>,
    tb: ffmpeg_the_third::Rational,
    timeline: MediaTimeline,
}

impl Fixture {
    fn open(name: &str) -> Self {
        ffmpeg_the_third::init().unwrap();
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/video-nonref-skip")
            .join(name);
        let mut input = ffmpeg_the_third::format::input(&path).unwrap();
        let timeline = MediaTimeline::from_input(&input);
        let stream = input
            .streams()
            .best(ffmpeg_the_third::media::Type::Video)
            .unwrap();
        let index = stream.index();
        let params = clone_codec_parameters(&stream.parameters()).unwrap();
        let tb = stream.time_base();
        let packets = input
            .packets()
            .map(Result::unwrap)
            .filter_map(|(stream, packet)| (stream.index() == index).then_some(packet))
            .collect();
        Self {
            params,
            packets,
            tb,
            timeline,
        }
    }

    fn pts(&self, pts: i64) -> f64 {
        self.timeline.raw_to_media_secs(
            pts as f64 * f64::from(self.tb.numerator()) / f64::from(self.tb.denominator()),
        )
    }
}

#[test]
fn nonref_fixture_codec_admission() {
    use crate::video::nonref_skip::{extradata, supports_nonref_skip};
    for (name, expected) in FIXTURES {
        let f = Fixture::open(name);
        let id = f.params.id();
        let data = extradata(&f.params);
        assert_eq!(supports_nonref_skip(id, data), expected, "{name}");
        assert!(!supports_nonref_skip(id, &[]));
        assert!(!supports_nonref_skip(id, &[0, 0, 0, 1, 0x67]));
        assert!(!supports_nonref_skip(id, &data[..5]));
        assert!(!supports_nonref_skip(id, &data[..data.len() - 1]));
    }
    let fixture = Fixture::open("hevc_one_layer.mp4");
    let mut data = extradata(&fixture.params).to_vec();
    data[21] &= !(7 << 3);
    assert!(!supports_nonref_skip(fixture.params.id(), &data));
}

#[derive(Clone, Copy, Debug)]
enum Seek {
    Precise(f64),
    Step(f64, i32),
}

#[derive(Debug, PartialEq)]
struct Sequence {
    // Keep all timestamps and the first six displayed pictures.
    pts: Vec<f64>,
    pixels: Vec<Vec<u8>>,
    unresolved: bool,
}

struct Session {
    clock: Arc<AvClock>,
    cancel: Arc<AtomicBool>,
    dynamic: Arc<VideoDynamicState>,
    packets: Sender<VideoPacketMsg>,
    controls: Sender<VideoControlMsg>,
    frames: Receiver<VideoFrame>,
    events: Receiver<EngineEvent>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Session {
    fn new(fixture: &Fixture, disable: bool, mode: VideoDeinterlaceMode) -> Self {
        let params = fixture.params.clone();
        let codec_id = params.id();
        let opened = open_video_decoder_with_candidates(
            &params,
            codec_id,
            false,
            #[cfg(windows)]
            None,
        )
        .unwrap();
        let (width, height) = (opened.decoder.width(), opened.decoder.height());
        let tb = fixture.tb;
        let timeline = fixture.timeline;
        let (packets, pkt_rx) = crossbeam_channel::unbounded();
        let (controls, ctl_rx) = crossbeam_channel::unbounded();
        let (video_tx, frames) = crossbeam_channel::unbounded();
        let (event_tx, events) = crossbeam_channel::unbounded();
        let (_tap_controller, tap) = video_tap_channel();
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.set_playing(true);
        let cancel = Arc::new(AtomicBool::new(false));
        let dynamic = Arc::new(VideoDynamicState::default());
        dynamic
            .nonref_skip_disabled_for_test
            .store(disable, Ordering::Release);
        let worker_clock = Arc::clone(&clock);
        let worker_cancel = Arc::clone(&cancel);
        let worker_dynamic = Arc::clone(&dynamic);
        let worker = std::thread::spawn(move || {
            run_video_decode(
                #[cfg(windows)]
                None,
                opened.hw_format_probe,
                opened.decoder,
                opened.hw_device,
                params,
                codec_id,
                pkt_rx,
                ctl_rx,
                video_tx,
                tap,
                worker_clock,
                worker_cancel,
                Arc::new(AtomicU8::new(state_code::PLAYING)),
                EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default())),
                Arc::new(AtomicU64::new(0)),
                width,
                height,
                tb.numerator(),
                tb.denominator(),
                f64::from(tb.numerator()),
                f64::from(tb.denominator()),
                timeline,
                25,
                1,
                1,
                1,
                VideoOrientation::IDENTITY,
                false,
                Arc::new(crate::video::DeinterlaceControl::new(mode)),
                false,
                worker_dynamic,
            );
        });
        Self {
            clock,
            cancel,
            dynamic,
            packets,
            controls,
            frames,
            events,
            worker: Some(worker),
        }
    }

    fn decode(&self, fixture: &Fixture, seek: Seek, corrupt_pts: bool) -> (Sequence, u64) {
        self.decode_with(fixture, seek, false, |index, packet| {
            if corrupt_pts && index == 4 {
                assert!((fixture.pts(packet.pts().unwrap()) - 0.12).abs() < 1e-6);
                packet.set_pts(packet.dts());
            }
        })
    }

    fn decode_with(
        &self,
        fixture: &Fixture,
        seek: Seek,
        hold_override_until_following_frame: bool,
        mut edit_packet: impl FnMut(usize, &mut ffmpeg_the_third::Packet),
    ) -> (Sequence, u64) {
        let (trim_before_secs, frame_step) = match seek {
            Seek::Precise(target) => {
                self.clock.request_seek(target);
                (Some(target), None)
            }
            Seek::Step(base, direction) => {
                self.clock.request_frame_step_seek(0.0, base, direction);
                (
                    None,
                    Some(FrameStepDecodeSpec {
                        base_secs: base,
                        direction,
                    }),
                )
            }
        };
        let serial = self.clock.current_seek_serial();
        // Keep the real decoder output path unblocked without a wall-clock or GPU.
        if !hold_override_until_following_frame {
            self.clock.clear_seek_target_override(serial);
            self.clock.set_paused_position(100.0);
        }
        self.controls
            .send(VideoControlMsg::Flush {
                serial,
                trim_before_secs,
                frame_step,
            })
            .unwrap();
        for (index, packet) in fixture.packets.iter().enumerate() {
            let mut packet = packet.clone();
            edit_packet(index, &mut packet);
            self.packets
                .send(VideoPacketMsg::Packet { serial, packet })
                .unwrap();
        }
        self.packets.send(VideoPacketMsg::Eof { serial }).unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut sequence = Sequence {
            pts: Vec::new(),
            pixels: Vec::new(),
            unresolved: false,
        };
        let mut append = |frame: VideoFrame| {
            assert_eq!(frame.seek_serial, serial);
            sequence.pts.push(frame.pts_secs);
            if sequence.pixels.len() < 6 {
                sequence
                    .pixels
                    .push(frame.data.cpu_bgra().expect("expected CPU frame").to_vec());
            }
        };
        if hold_override_until_following_frame {
            // Keep the seek override until both the selected frame and its
            // successor are actually delivered. A decoder that drops while
            // seeking cannot make the second receive succeed.
            for _ in 0..2 {
                assert!(self.clock.is_seeking());
                append(
                    self.frames
                        .recv_timeout(Duration::from_secs(10))
                        .expect("missing frame before override clear"),
                );
            }
            self.clock.clear_seek_target_override(serial);
            self.clock.set_paused_position(100.0);
        }
        while !self.clock.video_decoded_eos(serial) {
            assert!(Instant::now() < deadline, "EOF timeout: {seek:?}");
            match self.frames.recv_timeout(Duration::from_millis(20)) {
                Ok(frame) => append(frame),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(error) => panic!("decoder disconnected: {error}"),
            }
        }
        for frame in self.frames.try_iter() {
            append(frame);
        }
        sequence.unresolved = self.events.try_iter().any(|event| matches!(event,
            EngineEvent::Decoder(DecoderEvent::FrameStepUnresolved { epoch, .. }) if epoch == serial));
        (
            sequence,
            self.dynamic
                .nonref_skip_requested_for_test
                .load(Ordering::Acquire),
        )
    }
}

#[test]
fn nonref_real_decoder_seek_and_forward_step_match_pixels_and_eof() {
    for (name, _) in FIXTURES.into_iter().filter(|(_, allowed)| *allowed) {
        let fixture = Fixture::open(name);
        let fast = Session::new(&fixture, false, VideoDeinterlaceMode::Off);
        let full = Session::new(&fixture, true, VideoDeinterlaceMode::Off);
        let last = fixture
            .packets
            .iter()
            .map(|p| fixture.pts(p.pts().unwrap()))
            .fold(0.0, f64::max);
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(name.into());
        player.info.as_mut().unwrap().duration_secs = last + 0.04;
        let targets = [
            0.0,
            0.04,
            0.06,
            1.04,
            1.0405,
            1.0406,
            1.32,
            2.6,
            last,
            last + 0.04,
            player.clamp_seek_target(2.43),
            player.clamp_loop_seek_target(2.61),
            player.clamp_exact_frame_target(2.8),
        ];
        for direction in [0, 1] {
            let mut observed_skip = false;
            let mut observed_fewer_decoded_frames = false;
            for target in targets {
                let seek = if direction == 0 {
                    Seek::Precise(target)
                } else {
                    Seek::Step(target, 1)
                };
                let (expected, count) = full.decode(&fixture, seek, false);
                assert_eq!(count, 0);
                let full_decoded = full
                    .dynamic
                    .nonref_decoded_frames_for_test
                    .load(Ordering::Acquire);
                let (actual, count) = fast.decode(&fixture, seek, false);
                let fast_decoded = fast
                    .dynamic
                    .nonref_decoded_frames_for_test
                    .load(Ordering::Acquire);
                assert_eq!(actual, expected, "{name}: {seek:?}");
                assert!(fast_decoded <= full_decoded, "{name}: {seek:?}");
                observed_skip |= count > 0;
                observed_fewer_decoded_frames |= fast_decoded < full_decoded;
            }
            assert!(
                observed_skip,
                "no eligible packets: {name}, direction {direction}"
            );
            assert!(
                observed_fewer_decoded_frames,
                "NONREF never reduced actual output: {name}, direction {direction}"
            );
        }
    }
}

#[test]
fn nonref_real_decoder_reverse_deinterlace_and_unsupported_are_full_decode() {
    for (name, eligible) in FIXTURES {
        let fixture = Fixture::open(name);
        let mode = if eligible {
            VideoDeinterlaceMode::On
        } else {
            VideoDeinterlaceMode::Off
        };
        let full = Session::new(&fixture, true, mode);
        let actual = Session::new(&fixture, false, mode);
        for seek in [Seek::Precise(2.4), Seek::Step(2.4, 1), Seek::Step(2.4, -1)] {
            let (expected, _) = full.decode(&fixture, seek, false);
            let (frames, count) = actual.decode(&fixture, seek, false);
            assert_eq!(count, 0, "{name}: {seek:?}");
            assert_eq!(frames, expected);
        }
        let full = Session::new(&fixture, true, VideoDeinterlaceMode::Off);
        let actual = Session::new(&fixture, false, VideoDeinterlaceMode::Off);
        let seek = Seek::Step(2.4, -1);
        let (expected, _) = full.decode(&fixture, seek, false);
        let (frames, count) = actual.decode(&fixture, seek, false);
        assert_eq!(count, 0);
        assert_eq!(frames, expected);
    }
}

#[test]
fn nonref_real_decoder_timestamp_mismatch_revokes_skip_until_reopen() {
    let fixture = Fixture::open("h264_pyramid.mp4");
    let fast = Session::new(&fixture, false, VideoDeinterlaceMode::Off);
    let full = Session::new(&fixture, true, VideoDeinterlaceMode::Off);
    // Decode the faulty timestamp normally before ever requesting NONREF.
    let (first, count) = fast.decode(&fixture, Seek::Precise(0.0), true);
    assert_eq!(count, 0);
    assert!(first.pts.contains(&0.12));
    assert_eq!(first, full.decode(&fixture, Seek::Precise(0.0), true).0);
    for seek in [Seek::Precise(0.1), Seek::Step(0.1, 1), Seek::Precise(2.6)] {
        let (actual, count) = fast.decode(&fixture, seek, true);
        assert_eq!(count, 0, "timestamp latch reset on seek: {seek:?}");
        assert_eq!(actual, full.decode(&fixture, seek, true).0);
    }
}

#[test]
fn nonref_real_decoder_configuration_change_revokes_skip() {
    use crate::video::nonref_skip::{attach_new_extradata_for_test, extradata};
    let fixture = Fixture::open("h264_pyramid.mp4");
    let fast = Session::new(&fixture, false, VideoDeinterlaceMode::Off);
    let full = Session::new(&fixture, true, VideoDeinterlaceMode::Off);
    // Add a duplicate SPS to make a different but valid configuration record.
    // The decoder gets exactly the same SPS contents, so it can still produce
    // the same pictures after accepting NEW_EXTRADATA.
    let mut changed = extradata(&fixture.params).to_vec();
    let sps_len = u16::from_be_bytes([changed[6], changed[7]]) as usize;
    let end = 8 + sps_len;
    let duplicate = changed[6..end].to_vec();
    changed.splice(end..end, duplicate);
    changed[5] += 1;
    let edit = |index: usize, packet: &mut ffmpeg_the_third::Packet| {
        if index == 10 {
            attach_new_extradata_for_test(packet, &changed);
        }
    };
    let seek = Seek::Precise(2.6);
    let (expected, _) = full.decode_with(&fixture, seek, false, edit);
    let (actual, count) = fast.decode_with(&fixture, seek, false, edit);
    assert_eq!(actual, expected);
    assert_eq!(
        count, 10,
        "the changed packet and every later packet must use DEFAULT"
    );
    let (actual, count) = fast.decode(&fixture, seek, false);
    assert_eq!(count, 0, "a seek must not restore admission");
    assert_eq!(actual, full.decode(&fixture, seek, false).0);
}

#[test]
fn nonref_real_decoder_detected_interlace_prevents_auto_skip() {
    let fixture = Fixture::open("h264_pyramid.mp4");
    let fast = Session::new(&fixture, false, VideoDeinterlaceMode::Auto);
    let full = Session::new(&fixture, true, VideoDeinterlaceMode::Auto);
    // Model an earlier decoded frame carrying the interlaced picture flag.
    fast.dynamic
        .interlace_detected
        .store(true, Ordering::Release);
    full.dynamic
        .interlace_detected
        .store(true, Ordering::Release);
    let seek = Seek::Precise(2.4);
    let (actual, count) = fast.decode(&fixture, seek, false);
    assert_eq!(count, 0);
    assert_eq!(actual, full.decode(&fixture, seek, false).0);
}

#[test]
fn forward_step_delivers_following_frame_before_override_clear_1390() {
    let fixture = Fixture::open("h264_pyramid.mp4");
    let session = Session::new(&fixture, true, VideoDeinterlaceMode::Off);
    let (sequence, _) = session.decode_with(&fixture, Seek::Step(2.4, 1), true, |_, _| {});
    assert!((sequence.pts[0] - 2.44).abs() < 0.0005);
    assert!((sequence.pts[1] - 2.48).abs() < 0.0005);
}
