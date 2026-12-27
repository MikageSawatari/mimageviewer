//! §1.1354: packet-only target selection, on a private auxiliary input.
use super::{
    keyframe_seek::{PacketReader, SeekOutcome},
    media_timeline::MediaTimeline,
};
use ffmpeg_the_third as ffmpeg;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

const MAX_BYTES: u64 = 128 * 1024 * 1024;
// Same comparison tolerance as decoder's VIDEO_PREROLL_TRIM_TOLERANCE_SECS.
const EPS: f64 = 0.0005;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Field {
    Frame,
    Top,
    Bottom,
}

#[derive(Clone, Copy)]
struct PacketInfo {
    pts: Option<f64>,
    key: bool,
    discard: bool,
    visible: bool,
    field: Field,
}

/// No I/O and no codec dependency: one decode-order packet at a time.
struct Counter {
    base: f64,
    direction: i32,
    count: usize,
    head: bool,
    first_key: Option<f64>,
    times: Vec<f64>,
    field: Option<Field>,
    seen: Vec<f64>,
}

impl Counter {
    fn new(base: f64, direction: i32, count: usize, head: bool) -> Self {
        Self {
            base,
            direction,
            count,
            head,
            first_key: None,
            times: Vec::new(),
            field: None,
            seen: Vec::new(),
        }
    }

    fn push(&mut self, packet: PacketInfo) -> Result<bool, &'static str> {
        // Before the first key nothing belongs to a decodable window, even at head.
        if self.first_key.is_none() {
            if !packet.key {
                return Ok(false);
            }
            self.first_key = Some(
                packet
                    .pts
                    .filter(|p| p.is_finite())
                    .ok_or("key missing PTS")?,
            );
        }
        if packet.pts.is_some_and(|pts| pts < self.first_key.unwrap()) {
            return Ok(false);
        }
        let second_field = match (self.field.take(), packet.field) {
            (Some(Field::Top), Field::Bottom) | (Some(Field::Bottom), Field::Top) => true,
            (_, Field::Frame) => false,
            (_, field) => {
                self.field = Some(field);
                false
            }
        };
        if packet.discard || !packet.visible || second_field {
            return Ok(false);
        }
        let pts = packet.pts.filter(|p| p.is_finite()).ok_or("missing PTS")?;
        match self.seen.binary_search_by(|p| p.total_cmp(&pts)) {
            Ok(_) => return Ok(false),
            Err(index) => self.seen.insert(index, pts),
        }
        let in_direction = if self.direction < 0 {
            pts < self.base - EPS
        } else {
            pts > self.base + EPS
        };
        if in_direction {
            let index = self
                .times
                .binary_search_by(|p| p.total_cmp(&pts))
                .unwrap_err();
            self.times.insert(index, pts);
        }
        let threshold = if self.direction < 0 {
            Some(self.base)
        } else {
            self.times.get(self.count - 1).copied()
        };
        // Re-evaluate all distinct displayed pictures when the Nth candidate moves down.
        Ok(threshold.is_some_and(|threshold| {
            self.seen.len() - self.seen.partition_point(|pts| *pts < threshold) >= 17
        }))
    }

    fn finish(&self, eof: bool) -> Option<f64> {
        self.first_key?;
        if self.direction < 0 {
            if self.times.len() >= self.count {
                Some(self.times[self.times.len() - self.count])
            } else if self.head && eof {
                Some(self.times.first().copied().unwrap_or(self.base))
            } else if self.head {
                self.times.first().copied().or(Some(self.base))
            } else {
                None
            }
        } else {
            self.times
                .get(self.count - 1)
                .copied()
                .or_else(|| eof.then(|| self.times.last().copied().unwrap_or(self.base)))
        }
    }
}

pub(super) struct Pending {
    pub(super) rx: crossbeam_channel::Receiver<Option<f64>>,
    pub(super) cancel: Arc<AtomicBool>,
    pub(super) base: f64,
    pub(super) direction: i32,
    pub(super) count: usize,
    pub(super) serial: u64,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

// The parser is worker-local, never a decoder and never shared with playback.
struct FieldParser {
    parser: *mut ffmpeg::ffi::AVCodecParserContext,
    context: *mut ffmpeg::ffi::AVCodecContext,
}
impl FieldParser {
    fn new(parameters: &ffmpeg::codec::ParametersRef<'_>) -> Result<Self, &'static str> {
        unsafe {
            let id = (*parameters.as_ptr()).codec_id;
            let parser = ffmpeg::ffi::av_parser_init(id as i32);
            let context = ffmpeg::ffi::avcodec_alloc_context3(std::ptr::null());
            let result = Self { parser, context };
            if parser.is_null() || context.is_null() {
                return Err("H264 parser allocation");
            }
            if ffmpeg::ffi::avcodec_parameters_to_context(context, parameters.as_ptr()) < 0 {
                return Err("H264 parser parameters");
            }
            (*parser).flags |= ffmpeg::ffi::PARSER_FLAG_COMPLETE_FRAMES as i32;
            Ok(result)
        }
    }
    fn field(&mut self, packet: &ffmpeg::Packet) -> Result<Field, &'static str> {
        unsafe {
            let mut output = std::ptr::null_mut();
            let mut size = 0;
            let consumed = ffmpeg::ffi::av_parser_parse2(
                self.parser,
                self.context,
                &mut output,
                &mut size,
                packet.data().map_or(std::ptr::null(), |data| data.as_ptr()),
                packet.size() as i32,
                packet.pts().unwrap_or(ffmpeg::ffi::AV_NOPTS_VALUE),
                packet.dts().unwrap_or(ffmpeg::ffi::AV_NOPTS_VALUE),
                packet.position() as i64,
            );
            if consumed < 0 {
                return Err("H264 parser failed");
            }
            // AVPictureStructure's stable C values: unknown=0, top=1, bottom=2, frame=3.
            Ok(match (*self.parser).picture_structure as i32 {
                1 => Field::Top,
                2 => Field::Bottom,
                _ => Field::Frame,
            })
        }
    }
}

/// The wrapper's `Packet::flags` keeps only KEY and CORRUPT, so read the raw field.
fn is_discarded(packet: &ffmpeg::Packet) -> bool {
    use ffmpeg::codec::packet::Ref as _;
    unsafe { (*packet.as_ptr()).flags & ffmpeg::ffi::AV_PKT_FLAG_DISCARD != 0 }
}

fn vp8_visible(data: Option<&[u8]>) -> bool {
    data.and_then(|data| data.first())
        .is_some_and(|byte| byte & 0x10 != 0)
}
impl Drop for FieldParser {
    fn drop(&mut self) {
        unsafe {
            if !self.parser.is_null() {
                ffmpeg::ffi::av_parser_close(self.parser);
            }
            ffmpeg::ffi::avcodec_free_context(&mut self.context);
        }
    }
}

fn io_bytes(context: *const ffmpeg::ffi::AVFormatContext) -> u64 {
    // Called only synchronously on the worker owning this open input.
    unsafe {
        let pb = (*context).pb;
        if pb.is_null() {
            0
        } else {
            (*pb).bytes_read.max(0) as u64
        }
    }
}

pub(super) fn resolve(
    path: &Path,
    base: f64,
    direction: i32,
    count: usize,
    interval: f64,
    cancel: &AtomicBool,
) -> Option<f64> {
    resolve_with_budget(path, base, direction, count, interval, cancel, MAX_BYTES)
}

fn resolve_with_budget(
    path: &Path,
    base: f64,
    direction: i32,
    count: usize,
    interval: f64,
    cancel: &AtomicBool,
    max_bytes: u64,
) -> Option<f64> {
    let opened = Instant::now();
    let input = ffmpeg::format::input(path);
    let open_ms = opened.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let mut bytes = 0;
    let mut packets = 0u64;
    let result = (|| -> Result<f64, String> {
        let mut input = input.map_err(|e| format!("open: {e}"))?;
        let context = unsafe { input.as_ptr() };
        let result = (|| -> Result<f64, String> {
            let timeline = MediaTimeline::from_input(&input);
            let stream = super::decoder::select_video_stream(&input).ok_or("no video")?;
            let index = stream.index();
            let tb = f64::from(stream.time_base());
            let codec = stream.parameters().id();
            let mut reader = PacketReader::default();
            let mut width = count as f64 * interval * 1.5;
            loop {
                if cancel.load(Ordering::Acquire) {
                    return Err("cancelled".into());
                }
                if io_bytes(context) >= max_bytes {
                    return Err("read budget".into());
                }
                let start = if direction < 0 {
                    (base - width).max(0.0)
                } else {
                    base
                };
                // Absolute AVIO counter includes open/probe, verified seek, and
                // every previous window. The callback runs after EACH seek/read
                // inside PacketReader too, before its fallback/retry can run.
                let outcome = reader.seek(
                    &mut input,
                    -1,
                    timeline.media_to_av_time_base(start),
                    Some(index),
                    || cancel.load(Ordering::Acquire) || io_bytes(context) >= max_bytes,
                );
                let (verified_packets, mut held_packets) = reader.read_counts();
                packets += verified_packets;
                let outcome = outcome.map_err(|e| format!("seek: {e}"))?;
                if cancel.load(Ordering::Acquire) {
                    return Err("cancelled".into());
                }
                if io_bytes(context) >= max_bytes {
                    return Err("read budget".into());
                }
                if matches!(outcome, SeekOutcome::Aborted | SeekOutcome::Unverified) {
                    return Err("unverified seek".into());
                }
                let head = start == 0.0 || outcome == SeekOutcome::StartOfStream;
                let mut counter = Counter::new(base, direction, count, head);
                let mut parser = if codec == ffmpeg::codec::Id::H264 {
                    Some(FieldParser::new(
                        &input
                            .stream(index)
                            .ok_or("video stream disappeared")?
                            .parameters(),
                    )?)
                } else {
                    None
                };
                loop {
                    if cancel.load(Ordering::Acquire) {
                        return Err("cancelled".into());
                    }
                    if io_bytes(context) >= max_bytes {
                        return Err("read budget".into());
                    }
                    let next = reader.next(&mut input);
                    if held_packets > 0 {
                        held_packets -= 1;
                    } else if matches!(next, Some(Ok(_))) {
                        packets += 1;
                    }
                    if io_bytes(context) >= max_bytes {
                        return Err("read budget".into());
                    }
                    let Some(next) = next else {
                        if let Some(target) = counter.finish(true) {
                            return Ok(target);
                        }
                        if head {
                            return Err("no decodable key".into());
                        }
                        break;
                    };
                    let (stream, packet) = next.map_err(|e| format!("read: {e}"))?;
                    if cancel.load(Ordering::Acquire) {
                        return Err("cancelled".into());
                    }
                    if stream != index || (counter.first_key.is_none() && !packet.is_key()) {
                        continue;
                    }
                    let info = PacketInfo {
                        pts: packet
                            .pts()
                            .map(|p| timeline.raw_to_media_secs(p as f64 * tb)),
                        key: packet.is_key(),
                        discard: is_discarded(&packet),
                        visible: codec != ffmpeg::codec::Id::VP8 || vp8_visible(packet.data()),
                        field: match parser.as_mut() {
                            Some(parser) => parser.field(&packet)?,
                            None => Field::Frame,
                        },
                    };
                    if counter.push(info)? {
                        if let Some(target) = counter.finish(false) {
                            return Ok(target);
                        }
                        break;
                    }
                }
                width *= 2.0;
            }
        })();
        bytes = io_bytes(context);
        result
    })();
    if let Err(reason) = &result {
        crate::logger::log(format!("frame_jump: unresolved: {reason}"));
    }
    crate::perf::event(
        "video",
        "frame_jump",
        None,
        0,
        &[
            ("open_ms", open_ms.into()),
            (
                "count_ms",
                (started.elapsed().as_secs_f64() * 1000.0).into(),
            ),
            ("bytes_read", bytes.into()),
            ("packets", packets.into()),
            ("resolved", result.is_ok().into()),
        ],
    );
    result.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(pts: f64, _dts: f64) -> PacketInfo {
        PacketInfo {
            pts: Some(pts),
            key: true,
            discard: false,
            visible: true,
            field: Field::Frame,
        }
    }

    #[test]
    fn frame_jump_1354_packet_table() {
        struct Case {
            name: &'static str,
            base: f64,
            direction: i32,
            count: usize,
            head: bool,
            packets: Vec<PacketInfo>,
            expected: Option<f64>,
        }
        let mut discard = packet(1.0, 1.0);
        discard.discard = true;
        let mut hidden = packet(1.0, 1.0);
        hidden.visible = false;
        let mut top = packet(1.0, 1.0);
        top.field = Field::Top;
        let mut bottom = packet(1.5, 1.5);
        bottom.field = Field::Bottom;
        let mut preroll = packet(1.0, 1.0);
        preroll.key = false;
        let mut leading = packet(2.0, 3.0);
        leading.key = false;
        let mut after_discard_key = packet(2.0, 2.0);
        after_discard_key.key = false;
        let mut later_nonkey = packet(3.0, 3.0);
        later_nonkey.key = false;
        let cases = vec![
            Case {
                name: "discard key still anchors window",
                base: 0.0,
                direction: 1,
                count: 2,
                head: false,
                packets: vec![discard, after_discard_key, later_nonkey],
                expected: Some(3.0),
            },
            Case {
                name: "reverse reorder waits for DTS",
                base: 3.0,
                direction: -1,
                count: 2,
                head: true,
                packets: vec![
                    packet(0.0, -1.0),
                    packet(3.0, 0.0),
                    packet(1.0, 1.0),
                    packet(2.0, 2.0),
                    packet(4.0, 3.0),
                ],
                expected: Some(1.0),
            },
            Case {
                name: "reorder",
                base: 0.0,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![
                    packet(0.0, -1.0),
                    packet(3.0, 0.0),
                    packet(1.0, 1.0),
                    packet(2.0, 2.0),
                ],
                expected: Some(2.0),
            },
            Case {
                name: "vfr",
                base: 0.0,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![packet(0.01, 0.01), packet(0.19, 0.19), packet(0.2, 0.2)],
                expected: Some(0.19),
            },
            Case {
                name: "last 35ms",
                base: 9.965,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![
                    packet(9.975, 9.975),
                    packet(9.985, 9.985),
                    packet(9.995, 9.995),
                ],
                expected: Some(9.985),
            },
            Case {
                name: "head short",
                base: 2.0,
                direction: -1,
                count: 5,
                head: true,
                packets: vec![packet(0.0, 0.0), packet(1.0, 1.0), packet(2.0, 2.0)],
                expected: Some(0.0),
            },
            Case {
                name: "tail short",
                base: 0.0,
                direction: 1,
                count: 5,
                head: true,
                packets: vec![packet(1.0, 1.0), packet(2.0, 2.0)],
                expected: Some(2.0),
            },
            Case {
                name: "tail empty",
                base: 2.0,
                direction: 1,
                count: 5,
                head: true,
                packets: vec![packet(2.0, 2.0)],
                expected: Some(2.0),
            },
            Case {
                name: "discard",
                base: 0.0,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![discard, packet(2.0, 2.0), packet(3.0, 3.0)],
                expected: Some(3.0),
            },
            Case {
                name: "VP8 hidden",
                base: 0.0,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![hidden, packet(2.0, 2.0), packet(3.0, 3.0)],
                expected: Some(3.0),
            },
            Case {
                name: "duplicate",
                base: 0.0,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![packet(1.0, 0.0), packet(1.0, 1.0), packet(2.0, 2.0)],
                expected: Some(2.0),
            },
            Case {
                name: "field pair",
                base: 0.0,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![top, bottom, packet(2.0, 2.0)],
                expected: Some(2.0),
            },
            Case {
                name: "first key fence",
                base: 5.0,
                direction: -1,
                count: 3,
                head: false,
                packets: vec![
                    preroll,
                    packet(3.0, 2.0),
                    leading,
                    packet(4.0, 4.0),
                    packet(5.0, 5.0),
                ],
                expected: None,
            },
            Case {
                name: "must widen",
                base: 5.0,
                direction: -1,
                count: 5,
                head: false,
                packets: vec![packet(3.0, 3.0), packet(4.0, 4.0), packet(5.0, 5.0)],
                expected: None,
            },
            Case {
                name: "tolerance",
                base: 1.0,
                direction: 1,
                count: 2,
                head: true,
                packets: vec![packet(1.0004, 1.0004), packet(1.1, 1.1), packet(1.2, 1.2)],
                expected: Some(1.2),
            },
        ];
        for case in cases {
            let mut counter = Counter::new(case.base, case.direction, case.count, case.head);
            let mut eof = true;
            for packet in case.packets {
                if counter.push(packet).unwrap() {
                    eof = false;
                    break;
                }
            }
            assert_eq!(counter.finish(eof), case.expected, "{}", case.name);
        }
    }

    #[test]
    fn frame_jump_1354_discard_flag_is_read_from_the_raw_packet() {
        use ffmpeg::codec::packet::Mut as _;
        for (flags, expected) in [
            (0, false),
            (ffmpeg::ffi::AV_PKT_FLAG_KEY, false),
            (ffmpeg::ffi::AV_PKT_FLAG_DISCARD, true),
            (
                ffmpeg::ffi::AV_PKT_FLAG_KEY | ffmpeg::ffi::AV_PKT_FLAG_DISCARD,
                true,
            ),
        ] {
            let mut packet = ffmpeg::Packet::empty();
            unsafe { (*packet.as_mut_ptr()).flags = flags };
            assert_eq!(is_discarded(&packet), expected, "{flags}");
        }
    }

    #[test]
    fn frame_jump_1354_displayed_guard_and_missing_pts() {
        for direction in [-1, 1] {
            let mut counter = Counter::new(2.0, direction, 2, true);
            assert!(!counter.push(packet(0.0, 0.0)).unwrap());
            assert!(!counter.push(packet(1.0, 1.0)).unwrap());
            if direction > 0 {
                assert!(!counter.push(packet(3.0, 0.0)).unwrap());
            }
            // All 17 must be distinct displayed frames, regardless of DTS.
            for i in 0..16 {
                assert!(
                    !counter
                        .push(packet(
                            if direction < 0 { 3.0 } else { 4.0 } + i as f64,
                            -100.0
                        ))
                        .unwrap()
                );
            }
            assert!(
                counter
                    .push(packet(if direction < 0 { 19.0 } else { 20.0 }, -100.0))
                    .unwrap()
            );
            assert_eq!(
                counter.finish(false),
                Some(if direction < 0 { 0.0 } else { 4.0 })
            );
        }
        let mut counter = Counter::new(0.0, 1, 2, true);
        let mut missing = packet(1.0, 1.0);
        missing.pts = None;
        assert_eq!(counter.push(missing), Err("key missing PTS"));
        counter.push(packet(0.0, 0.0)).unwrap();
        assert_eq!(counter.push(missing), Err("missing PTS"));
        for (data, expected) in [
            (None, false),
            (Some(&[][..]), false),
            (Some(&[0x00][..]), false),
            (Some(&[0x10][..]), true),
            (Some(&[0xef][..]), false),
            (Some(&[0xff][..]), true),
        ] {
            assert_eq!(vp8_visible(data), expected);
        }
    }

    #[test]
    fn frame_jump_1354_guard_depth_and_moving_threshold() {
        for direction in [-1, 1] {
            let mut counter = Counter::new(0.0, direction, 2, true);
            counter.push(packet(-100.0, 0.0)).unwrap();
            for i in 0..16 {
                assert!(!counter.push(packet(100.0 + i as f64, 0.0)).unwrap());
            }
            // A late picture may still change the target after 16 future pictures.
            assert!(
                !counter
                    .push(packet(if direction < 0 { -2.0 } else { 1.0 }, 0.0))
                    .unwrap()
            );
            let done = counter
                .push(packet(if direction < 0 { -1.0 } else { 2.0 }, 0.0))
                .unwrap();
            if direction < 0 {
                assert!(!done);
                assert!(counter.push(packet(116.0, 0.0)).unwrap());
            } else {
                assert!(done);
            }
            assert_eq!(
                counter.finish(false),
                Some(if direction < 0 { -2.0 } else { 2.0 })
            );
        }
    }

    #[test]
    fn frame_jump_1354_only_displayed_distinct_pictures_advance_guard() {
        let mut counter = Counter::new(0.0, 1, 2, true);
        counter.push(packet(0.0, 0.0)).unwrap();
        counter.push(packet(1.0, 0.0)).unwrap();
        for i in 2..18 {
            let mut top = packet(i as f64, 0.0);
            top.field = Field::Top;
            assert!(!counter.push(top).unwrap());
            let mut bottom = packet(i as f64 + 0.25, 0.0);
            bottom.field = Field::Bottom;
            assert!(!counter.push(bottom).unwrap());
            assert!(!counter.push(packet(i as f64, 0.0)).unwrap());
            let mut discarded = packet(100.0 + i as f64, 0.0);
            discarded.discard = true;
            assert!(!counter.push(discarded).unwrap());
            discarded.discard = false;
            discarded.visible = false;
            assert!(!counter.push(discarded).unwrap());
        }
        assert!(counter.push(packet(18.0, 0.0)).unwrap());
    }

    #[test]
    fn frame_jump_1354_head_key_fence_ignores_orphan_and_missing_pts() {
        for head in [false, true] {
            let mut counter = Counter::new(5.0, -1, 3, head);
            let mut orphan = packet(1.0, 0.0);
            orphan.key = false;
            orphan.field = Field::Bottom;
            orphan.pts = None;
            assert!(!counter.push(orphan).unwrap());
            assert_eq!(counter.finish(true), None);
            let mut top = packet(3.0, 0.0);
            top.field = Field::Top;
            counter.push(top).unwrap();
            let mut bottom = packet(3.5, 0.0);
            bottom.field = Field::Bottom;
            counter.push(bottom).unwrap();
            counter.push(packet(4.0, 0.0)).unwrap();
            assert_eq!(counter.times, vec![3.0, 4.0]);
            assert_eq!(counter.finish(true), if head { Some(3.0) } else { None });
        }
    }

    #[test]
    fn frame_jump_1354_fixtures_match_sequential_decode_pts() {
        use crate::video::keyframe_seek_test_support::Fixture;
        let cancel = AtomicBool::new(false);
        for name in [
            "control.mp4",
            "h264-small.ts",
            "mpeg2-large.ts",
            "long-gop.ts",
            "mid-gop.ts",
        ] {
            let fixture = Fixture::load(name);
            for base_index in [0, fixture.frames.len() / 2, fixture.frames.len() - 2] {
                for count in [2, 5, 30] {
                    for direction in [-1, 1] {
                        let target_index = (base_index as i32 + direction * count as i32)
                            .clamp(0, fixture.frames.len() as i32 - 1)
                            as usize;
                        let actual = resolve(
                            &fixture.path,
                            fixture.frames[base_index].media_secs,
                            direction,
                            count,
                            1.0 / 30.0,
                            &cancel,
                        )
                        .expect(name);
                        assert!(
                            (actual - fixture.frames[target_index].media_secs).abs() < EPS,
                            "{name} base={base_index} direction={direction} count={count}: {actual}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn frame_jump_1354_budget_and_cancel_never_select_partial_window() {
        let fixture = crate::video::keyframe_seek_test_support::Fixture::load("long-gop.ts");
        let input = ffmpeg::format::input(&fixture.path).unwrap();
        let after_open = io_bytes(unsafe { input.as_ptr() });
        drop(input);
        for direction in [-1, 1] {
            // Probe is allowed, but the verified seek / subsequent windows
            // must share what remains. Never turn a partial scan into an edge.
            assert_eq!(
                resolve_with_budget(
                    &fixture.path,
                    10.0,
                    direction,
                    30,
                    1.0 / 60.0,
                    &AtomicBool::new(false),
                    after_open + 1
                ),
                None
            );
            assert_eq!(
                resolve_with_budget(
                    &fixture.path,
                    10.0,
                    direction,
                    30,
                    1.0 / 60.0,
                    &AtomicBool::new(false),
                    1
                ),
                None
            );
            assert_eq!(
                resolve(
                    &fixture.path,
                    10.0,
                    direction,
                    30,
                    1.0 / 60.0,
                    &AtomicBool::new(true)
                ),
                None
            );
        }
        let fixture =
            crate::video::keyframe_seek_test_support::Fixture::load("mpeg2-missing-pts.mpg");
        assert_eq!(
            resolve(
                &fixture.path,
                0.0,
                1,
                300,
                1.0 / 30.0,
                &AtomicBool::new(false)
            ),
            None
        );
    }
}
