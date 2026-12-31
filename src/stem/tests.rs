use super::opus::{INITIAL_PADDING, OPUS_RATE, OpusReader, PACKET_FRAMES};
use super::test_support::FakeModel;
use super::*;
use ffmpeg_the_third as ffmpeg;

fn signal(len: usize, rate: u32) -> Vec<Stereo> {
    (0..len)
        .map(|i| {
            let t = i as f64 / f64::from(rate);
            let sample = |offset: f64| {
                (0.4 * (std::f64::consts::TAU * 311.0 * t + offset).sin()
                    + 0.2 * (std::f64::consts::TAU * 1913.0 * t + offset).sin()
                    + 0.1 * (std::f64::consts::TAU * 733.7 * t).sin()) as f32
            };
            [sample(0.0), sample(0.7)]
        })
        .collect()
}

fn wav(path: &Path, rate: u32, channels: u16, samples: &[i16]) {
    let mut body = b"WAVEfmt ".to_vec();
    body.extend_from_slice(&16u32.to_le_bytes());
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&channels.to_le_bytes());
    body.extend_from_slice(&rate.to_le_bytes());
    body.extend_from_slice(&(rate * u32::from(channels) * 2).to_le_bytes());
    body.extend_from_slice(&(channels * 2).to_le_bytes());
    body.extend_from_slice(&16u16.to_le_bytes());
    body.extend_from_slice(b"data");
    body.extend_from_slice(&(samples.len() as u32 * 2).to_le_bytes());
    for value in samples {
        body.extend_from_slice(&value.to_le_bytes());
    }
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
    bytes.extend(body);
    std::fs::write(path, bytes).unwrap();
}

fn extract_all(path: &Path, index: usize) -> Result<(f64, Vec<Stereo>), StemError> {
    let mut out = Vec::new();
    let origin = extract::extract(
        path,
        index,
        &AtomicBool::new(false),
        |_| {},
        |samples| {
            out.extend_from_slice(samples);
            Ok(())
        },
    )?;
    Ok((origin, out))
}

#[test]
fn stem_1406_extract_rates_mono_and_surround() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fixture.wav");
    for rate in [44_100, 48_000, 96_000] {
        for channels in [1, 2, 6] {
            let values: Vec<_> = (0..rate / 10)
                .flat_map(|_| (0..channels).map(|c| (2000 * (c + 1)) as i16))
                .collect();
            wav(&path, rate, channels, &values);
            let (origin, out) = extract_all(&path, 0).unwrap();
            assert_eq!(origin, 0.0);
            assert!(out.len().abs_diff(4410) <= 1);
            let center = out[out.len() / 2];
            assert!(center[0] > 0.0 && center[1] > 0.0);
            if channels == 1 {
                assert_eq!(center[0], center[1]);
            }
            if channels == 2 {
                assert!((center[0] - 2000.0 / 32768.0).abs() < 1e-4);
                assert!((center[1] - 4000.0 / 32768.0).abs() < 1e-4);
            }
            if channels == 6 {
                // Default 5.1: FL, FR, FC, LFE, BL, BR.
                // A 48 kHz source gets playback's own mix, any other rate swresample's.
                let gain = if rate == 48_000 { 0.6 } else { 1.0 };
                let left = gain * (2000.0 + 0.70710677 * (6000.0 + 10000.0)) / 32768.0;
                let right = gain * (4000.0 + 0.70710677 * (6000.0 + 12000.0)) / 32768.0;
                assert!((center[0] - left).abs() < 1e-4);
                assert!((center[1] - right).abs() < 1e-4);
            }
        }
    }
    assert!(matches!(extract_all(&path, 1), Err(StemError::NoAudio)));
    assert_eq!(
        extract::extract(
            &path,
            0,
            &AtomicBool::new(true),
            |_| {},
            |_| panic!("cancelled")
        ),
        Err(StemError::Cancelled)
    );
}

#[test]
fn stem_1406_extract_rejects_video_stream() {
    crate::audio_decode::ensure_ffmpeg_init();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("video-only.avi");
    let mut output = ffmpeg::format::output_as(&path, "avi").unwrap();
    let codec = ffmpeg::codec::encoder::find(ffmpeg::codec::Id::RAWVIDEO).unwrap();
    let index;
    {
        let mut stream = output.add_stream(codec).unwrap();
        index = stream.index();
        stream.set_time_base((1, 2));
        stream.set_rate((2, 1));
        stream.set_avg_frame_rate((2, 1));
        let mut parameters = stream.parameters_mut();
        unsafe {
            let p = &mut *parameters.as_mut_ptr();
            p.codec_type = ffmpeg::ffi::AVMediaType::AVMEDIA_TYPE_VIDEO;
            p.codec_id = ffmpeg::ffi::AVCodecID::AV_CODEC_ID_RAWVIDEO;
            p.format = ffmpeg::ffi::AVPixelFormat::AV_PIX_FMT_BGR24 as i32;
            p.width = 16;
            p.height = 16;
            p.framerate = ffmpeg::ffi::AVRational { num: 2, den: 1 };
            p.bits_per_coded_sample = 24;
        }
    }
    output.write_header().unwrap();
    let mut packet = ffmpeg::Packet::copy(&[0; 16 * 16 * 3]);
    packet.set_stream(index);
    packet.set_pts(Some(0));
    packet.set_dts(Some(0));
    packet.set_duration(1);
    packet.set_flags(ffmpeg::codec::packet::Flags::KEY);
    packet.write_interleaved(&mut output).unwrap();
    output.write_trailer().unwrap();
    drop(output);
    assert!(matches!(extract_all(&path, index), Err(StemError::NoAudio)));
}

// Matroska preserves millisecond packet times including positive start and gaps.
// The packets carry only two short PCM segments, even for the two-hour test.
fn gapped_fixture(path: &Path, second_ms: i64) {
    crate::audio_decode::ensure_ffmpeg_init();
    let mut output = ffmpeg::format::output_as(path, "matroska").unwrap();
    let codec = ffmpeg::codec::encoder::find(ffmpeg::codec::Id::PCM_S16LE).unwrap();
    let index;
    {
        let mut stream = output.add_stream(codec).unwrap();
        index = stream.index();
        stream.set_time_base((1, 48_000));
        let mut parameters = stream.parameters_mut();
        unsafe {
            let p = &mut *parameters.as_mut_ptr();
            p.codec_type = ffmpeg::ffi::AVMediaType::AVMEDIA_TYPE_AUDIO;
            p.codec_id = ffmpeg::ffi::AVCodecID::AV_CODEC_ID_PCM_S16LE;
            p.format = ffmpeg::ffi::AVSampleFormat::AV_SAMPLE_FMT_S16 as i32;
            p.sample_rate = 48_000;
            p.bits_per_coded_sample = 16;
            p.bits_per_raw_sample = 16;
            p.block_align = 4;
            p.bit_rate = 48_000 * 16 * 2;
            ffmpeg::ffi::av_channel_layout_default(&mut p.ch_layout, 2);
        }
    }
    output.write_header().unwrap();
    let tb = output.stream(index).unwrap().time_base();
    for (ms, value) in [(250, 4000i16), (second_ms, 12000i16)] {
        let data: Vec<_> = (0..4800 * 2).flat_map(|_| value.to_le_bytes()).collect();
        let mut packet = ffmpeg::Packet::copy(&data);
        packet.set_stream(index);
        packet.set_pts(Some(ms));
        packet.set_dts(Some(ms));
        packet.set_duration(100);
        packet.rescale_ts((1, 1000), tb);
        packet.set_flags(ffmpeg::codec::packet::Flags::KEY);
        packet.write_interleaved(&mut output).unwrap();
    }
    output.write_trailer().unwrap();
}

#[test]
fn stem_1406_extract_nonzero_start_gap_and_too_long() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gapped.mka");
    gapped_fixture(&path, 1351);
    let (origin, out) = extract_all(&path, 0).unwrap();
    assert!((origin - 0.250).abs() < 1e-6);
    let target = ((1.351 - origin) * RATE as f64).round() as usize;
    assert!(out[4411..target - 1].iter().all(|s| *s == [0.0; 2]));
    let first = out[4411..].iter().position(|s| s[0].abs() > 0.01).unwrap() + 4411;
    assert!(
        first.abs_diff(target) <= 1,
        "first={first}, target={target}"
    );
    assert!(out.len().abs_diff(target + 4410) <= 1);

    let long_path = dir.path().join("long.mka");
    gapped_fixture(&long_path, 7_201_000);
    let mut count = 0;
    let result = extract::extract(
        &long_path,
        0,
        &AtomicBool::new(false),
        |_| {},
        |samples| {
            count += samples.len();
            Ok(())
        },
    );
    assert_eq!(result, Err(StemError::TooLong));
    assert!(count < RATE);
}

#[test]
fn stem_1406_cancel_during_gap() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("gap.mka");
    gapped_fixture(&path, 3500);
    let cancel = AtomicBool::new(false);
    let mut count = 0;
    let result = extract::extract(
        &path,
        0,
        &cancel,
        |_| {},
        |samples| {
            count += samples.len();
            if samples.iter().all(|s| *s == [0.0; 2]) {
                cancel.store(true, Ordering::Release);
            }
            Ok(())
        },
    );
    assert_eq!(result, Err(StemError::Cancelled));
    assert!(count < RATE);
}

fn encode(samples: &[Stereo]) -> (usize, OpusPart) {
    crate::audio_decode::ensure_ffmpeg_init();
    let mut encoder = opus::OpusEncoder::new().unwrap();
    for batch in samples.chunks(1003) {
        encoder.push(batch).unwrap();
    }
    encoder.finish().unwrap()
}

fn decode(part: &OpusPart, first: usize) -> Vec<Stereo> {
    let mut reader = OpusReader::new(
        std::sync::Arc::new(StemData {
            mode: StemMode::Vocals,
            origin_secs: 0.0,
            frames_48k: part.packet_lengths.len() * PACKET_FRAMES - INITIAL_PADDING,
            parts: vec![part.clone()],
        }),
        0,
    )
    .unwrap();
    reader.seek(first).unwrap();
    let mut out = Vec::new();
    let mut packet = [[0.0; 2]; PACKET_FRAMES];
    while reader.next(&mut packet).unwrap() {
        out.extend_from_slice(&packet);
    }
    out
}

fn reference_48k(samples: &[Stereo]) -> Vec<Stereo> {
    let mut conv = ffmpeg::software::resampling::Context::get2(
        extract::PACKED,
        ffmpeg::ChannelLayout::STEREO,
        RATE as u32,
        extract::PACKED,
        ffmpeg::ChannelLayout::STEREO,
        OPUS_RATE,
    )
    .unwrap();
    let mut out = Vec::new();
    for batch in samples.chunks(1003) {
        let frame = extract::stereo_frame(batch, RATE as u32).unwrap();
        out.extend(extract::convert(&mut conv, Some(&frame), RATE as u32, OPUS_RATE).unwrap());
    }
    loop {
        let tail = extract::convert(&mut conv, None, RATE as u32, OPUS_RATE).unwrap();
        if tail.is_empty() {
            break;
        }
        out.extend(tail);
    }
    out.resize((samples.len() * 160).div_ceil(147), [0.0; 2]);
    out
}

fn relative_db(actual: &[Stereo], expected: &[Stereo]) -> f64 {
    assert_eq!(actual.len(), expected.len());
    let error: f64 = actual
        .iter()
        .flatten()
        .zip(expected.iter().flatten())
        .map(|(&a, &b)| f64::from(a - b).powi(2))
        .sum();
    let energy: f64 = expected
        .iter()
        .flatten()
        .map(|&b| f64::from(b).powi(2))
        .sum();
    10.0 * (error / energy).log10()
}

#[test]
fn stem_1406_opus_lengths_and_alignment() {
    // 595 and 596 samples end just before and just after a packet boundary, padding included.
    for n in [1, 595, 596, 959, 960, 961, 48_000] {
        let samples = signal(n, RATE as u32);
        let (length, part) = encode(&samples);
        assert_eq!(length, (n * 160).div_ceil(147));
        let count = (length + INITIAL_PADDING).div_ceil(PACKET_FRAMES);
        assert_eq!(part.packet_lengths.len(), count);
        let decoded = decode(&part, 0);
        assert_eq!(decoded.len(), count * PACKET_FRAMES);
    }
    let samples = signal(RATE * 2, RATE as u32);
    let reference = reference_48k(&samples);
    let (length, part) = encode(&samples);
    let decoded = decode(&part, 0);
    let aligned = &decoded[INITIAL_PADDING..INITIAL_PADDING + length];
    assert!(relative_db(aligned, &reference) < -15.0);
    // The same formula at 48 kHz: neither the resampler nor the encoder shifts the sound.
    let ideal = signal(length, OPUS_RATE);
    let inner = 100..length - 100;
    assert!(relative_db(&reference[inner.clone()], &ideal[inner.clone()]) < -60.0);
    assert!(relative_db(&aligned[inner.clone()], &ideal[inner]) < -15.0);
    // Normalize by both energies; compare identical interior windows.
    let best = (-8isize..=8)
        .max_by(|&a, &b| {
            let score = |lag: isize| {
                let a =
                    &aligned[(100 + lag) as usize..(length - 100).checked_add_signed(lag).unwrap()];
                let b = &reference[100..length - 100];
                let dot: f64 = a
                    .iter()
                    .flatten()
                    .zip(b.iter().flatten())
                    .map(|(&x, &y)| f64::from(x) * f64::from(y))
                    .sum();
                let ea: f64 = a.iter().flatten().map(|&x| f64::from(x).powi(2)).sum();
                let eb: f64 = b.iter().flatten().map(|&x| f64::from(x).powi(2)).sum();
                dot / (ea * eb).sqrt()
            };
            score(a).total_cmp(&score(b))
        })
        .unwrap();
    assert_eq!(best, 0);
}

#[test]
fn stem_1406_opus_bitrate_unclipped_and_seek() {
    let bass: Vec<_> = (0..RATE * 10)
        .map(|i| {
            let saw = (2.0 * (i as f64 * 55.0 / RATE as f64).fract() - 1.0) as f32;
            [saw * 0.7, saw * 0.7]
        })
        .collect();
    let (_, part) = encode(&bass);
    assert!(part.data.len() * 8 / 10 <= 170_000);
    let full = decode(&part, 0);
    let first = 45;
    let seek = decode(&part, first);
    let skip = 8 * PACKET_FRAMES;
    assert!(
        relative_db(
            &seek[skip..skip + PACKET_FRAMES],
            &full[first * PACKET_FRAMES + skip..first * PACKET_FRAMES + skip + PACKET_FRAMES]
        ) <= -40.0
    );

    let hot: Vec<_> = (0..RATE * 2)
        .map(|i| {
            let value = 1.3 * (std::f32::consts::TAU * 257.0 * i as f32 / RATE as f32).sin();
            [value, -value]
        })
        .collect();
    let (length, part) = encode(&hot);
    let out = decode(&part, 0);
    let peak = out[INITIAL_PADDING..INITIAL_PADDING + length]
        .iter()
        .flatten()
        .map(|s| s.abs())
        .fold(0.0, f32::max);
    assert!(peak > 1.2, "peak={peak}");
}

#[test]
fn stem_1406_prep_worker_reuses_fake_model_and_releases_activity() {
    use super::worker::{StemWorkRequest, StemWorker};
    use std::sync::{Arc, atomic::AtomicUsize};
    struct TrackedModel(FakeModel, std::sync::mpsc::Sender<StemMode>);
    impl StemModel for TrackedModel {
        fn mode(&self) -> StemMode {
            self.0.mode()
        }
        fn drop_dc(&self) -> bool {
            self.0.drop_dc()
        }
        fn masks(
            &mut self,
            chunk: &[Stereo],
            spectrum: &[Complex32],
            masks: &mut [Vec<Complex32>],
        ) -> Result<(), StemError> {
            self.0.masks(chunk, spectrum, masks)
        }
    }
    impl Drop for TrackedModel {
        fn drop(&mut self) {
            let _ = self.1.send(self.0.mode());
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    let pcm: Vec<_> = signal(RATE / 10, RATE as u32)
        .iter()
        .flatten()
        .map(|s| (s * 32768.0) as i16)
        .collect();
    wav(&path, RATE as u32, 2, &pcm);
    let loads = Arc::new(AtomicUsize::new(0));
    let active = Arc::new(AtomicUsize::new(0));
    let mut worker = StemWorker::default();
    let count = loads.clone();
    let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
    worker
        .spawn(
            Box::new(move |_, mode| {
                count.fetch_add(1, Ordering::AcqRel);
                Ok(Box::new(TrackedModel(FakeModel(mode), dropped_tx.clone())))
            }),
            std::time::Duration::from_secs(3),
            super::store::StemKey::capture,
        )
        .unwrap();
    for (expected_id, mode) in [
        (1, StemMode::Vocals),
        (2, StemMode::Vocals),
        (3, StemMode::Four),
    ] {
        let counter = active.clone();
        let job = worker
            .start(StemWorkRequest {
                source: path.clone(),
                stream: 0,
                mode,
                model_path: dir.path().join("fake.onnx"),
                version: "fixture".into(),
                wake: Arc::new(crate::video::VideoUiWake::default()),
                activity: Box::new(move || crate::app::LocalAiActivityLease::new(counter)),
            })
            .unwrap();
        let (id, result) = job
            .rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap();
        assert_eq!(id, expected_id);
        let (key, data) = result.unwrap();
        assert_eq!(key.model_version, "fixture");
        assert_eq!(data.mode, mode);
        assert_eq!(
            loads.load(Ordering::Acquire),
            if expected_id == 3 { 2 } else { 1 }
        );
        assert_eq!(active.load(Ordering::Acquire), 0);
    }
    assert_eq!(loads.load(Ordering::Acquire), 2);
    assert_eq!(
        dropped_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap(),
        StemMode::Vocals
    );
    assert_eq!(
        dropped_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap(),
        StemMode::Four
    );
}

#[test]
fn stem_1406_prep_cancel_after_activity_or_key_never_loads_model() {
    use super::worker::{StemWorkRequest, StemWorker};
    use std::sync::{Arc, atomic::AtomicUsize, mpsc};
    use std::time::Duration;

    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("source.wav");
    std::fs::write(&source, b"fixture").unwrap();
    for after_key in [false, true] {
        let loads = Arc::new(AtomicUsize::new(0));
        let captures = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let (reached_tx, reached_rx) = mpsc::channel();
        let (resume_tx, resume_rx) = mpsc::channel();
        let mut worker = StemWorker::default();
        let load_count = loads.clone();
        let capture_count = captures.clone();
        let key_reached = reached_tx.clone();
        let (key_resume, activity_resume) = if after_key {
            (Some(resume_rx), None)
        } else {
            (None, Some(resume_rx))
        };
        worker
            .spawn(
                Box::new(move |_, mode| {
                    load_count.fetch_add(1, Ordering::AcqRel);
                    Ok(Box::new(FakeModel(mode)))
                }),
                Duration::from_secs(60),
                move |source, stream, mode, version| {
                    capture_count.fetch_add(1, Ordering::AcqRel);
                    let key = super::store::StemKey::capture(source, stream, mode, version)?;
                    if let Some(resume) = &key_resume {
                        key_reached.send(()).unwrap();
                        resume.recv_timeout(Duration::from_secs(10)).unwrap();
                    }
                    Ok(key)
                },
            )
            .unwrap();
        let counter = active.clone();
        let job = worker
            .start(StemWorkRequest {
                source: source.clone(),
                stream: 0,
                mode: StemMode::Vocals,
                model_path: dir.path().join("fake.onnx"),
                version: "fixture".into(),
                wake: Arc::new(crate::video::VideoUiWake::default()),
                activity: Box::new(move || {
                    let lease = crate::app::LocalAiActivityLease::new(counter);
                    if let Some(resume) = activity_resume {
                        reached_tx.send(()).unwrap();
                        resume.recv_timeout(Duration::from_secs(10)).unwrap();
                    }
                    lease
                }),
            })
            .unwrap();
        reached_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(active.load(Ordering::Acquire), 1);
        job.cancel.store(true, Ordering::Release);
        resume_tx.send(()).unwrap();
        let (id, result) = job.rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(id, job.id);
        assert!(matches!(result, Err(StemError::Cancelled)));
        assert_eq!(loads.load(Ordering::Acquire), 0);
        assert_eq!(captures.load(Ordering::Acquire), usize::from(after_key));
        assert_eq!(active.load(Ordering::Acquire), 0);
    }
}

#[test]
fn stem_1406_separate_file_sum_and_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    let input = signal(RATE, RATE as u32);
    let pcm: Vec<_> = input
        .iter()
        .flatten()
        .map(|s| (s * 32768.0) as i16)
        .collect();
    wav(&path, RATE as u32, 2, &pcm);
    let (_, reference) = extract_all(&path, 0).unwrap();
    let reference = reference_48k(&reference);
    let cancel = AtomicBool::new(false);
    let data = separate_file(
        &path,
        0,
        &mut FakeModel(StemMode::Vocals),
        &cancel,
        |progress| {
            assert!(progress.fraction().unwrap() <= 1.0);
        },
    )
    .unwrap();
    assert_eq!(data.mode, StemMode::Vocals);
    assert_eq!(data.origin_secs, 0.0);
    assert_eq!(data.frames_48k, reference.len());
    assert_eq!(data.parts.len(), 2);
    let decoded: Vec<_> = data.parts.iter().map(|p| decode(p, 0)).collect();
    let sum: Vec<_> = decoded[0]
        .iter()
        .zip(&decoded[1])
        .skip(INITIAL_PADDING)
        .take(data.frames_48k)
        .map(|(a, b)| [a[0] + b[0], a[1] + b[1]])
        .collect();
    assert!(relative_db(&sum, &reference) < -15.0);
    let result = separate_file(&path, 0, &mut FakeModel(StemMode::Vocals), &cancel, |_| {
        cancel.store(true, Ordering::Release);
    });
    assert!(matches!(result, Err(StemError::Cancelled)));
}

#[test]
fn stem_1406_four_part_separate_file_order_and_sum() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("song.wav");
    let input = signal(RATE, RATE as u32);
    let pcm: Vec<_> = input
        .iter()
        .flatten()
        .map(|s| (s * 32768.0) as i16)
        .collect();
    wav(&path, RATE as u32, 2, &pcm);
    let (_, reference) = extract_all(&path, 0).unwrap();
    let reference = reference_48k(&reference);
    let data = separate_file(
        &path,
        0,
        &mut FakeModel(StemMode::Four),
        &AtomicBool::new(false),
        |_| {},
    )
    .unwrap();
    assert_eq!(data.mode, StemMode::Four);
    assert_eq!(data.origin_secs, 0.0);
    assert_eq!(data.frames_48k, reference.len());
    assert_eq!(data.parts.len(), 4);
    let mut sum = vec![[0.0; 2]; reference.len()];
    for (part, gain) in data.parts.iter().zip([0.4, 0.3, 0.2, 0.1]) {
        let decoded = decode(part, 0);
        let aligned = &decoded[INITIAL_PADDING..INITIAL_PADDING + data.frames_48k];
        let expected: Vec<_> = reference
            .iter()
            .map(|&[l, r]| [l * gain, r * gain])
            .collect();
        assert!(relative_db(aligned, &expected) < -15.0);
        for (total, sample) in sum.iter_mut().zip(aligned) {
            total[0] += sample[0];
            total[1] += sample[1];
        }
    }
    assert!(relative_db(&sum, &reference) < -15.0);
}

mod gpu_tests {
    use super::super::model::{FourPartModel, VocalModel};
    use super::*;
    use std::io::{BufWriter, Write};

    #[test]
    #[ignore]
    fn stem_1406_real_model_pcm_dump() {
        let [model_path, input_path, out_path] =
            ["MIV_STEM_MODEL", "MIV_STEM_INPUT", "MIV_STEM_OUT"]
                .map(|name| std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set")));
        let _lock = crate::data_dir::test_override_lock();
        let scratch = tempfile::tempdir().unwrap();
        crate::data_dir::set_test_override(Some(scratch.path().to_path_buf()));
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::data_dir::set_test_override(None);
            }
        }
        let _restore = Restore;
        let input_path = Path::new(&input_path);
        crate::audio_decode::ensure_ffmpeg_init();
        let input = ffmpeg::format::input(input_path).unwrap();
        let index = input
            .streams()
            .best(ffmpeg::media::Type::Audio)
            .unwrap()
            .index();
        drop(input);
        let mode = match std::env::var("MIV_STEM_MODE") {
            Ok(mode) if mode == "vocals" => StemMode::Vocals,
            Ok(mode) if mode == "four" => StemMode::Four,
            Err(std::env::VarError::NotPresent) => StemMode::Vocals,
            _ => panic!("MIV_STEM_MODE must be vocals or four"),
        };
        let model_path = Path::new(&model_path);
        let (mut model, names): (Box<dyn StemModel>, &[&str]) = match mode {
            StemMode::Vocals => (
                Box::new(VocalModel::load(model_path).unwrap()),
                &["vocals.f32", "rest.f32"],
            ),
            StemMode::Four => (
                Box::new(FourPartModel::load(model_path).unwrap()),
                &["vocals.f32", "drums.f32", "bass.f32", "rest.f32"],
            ),
        };
        let out_path = Path::new(&out_path);
        std::fs::create_dir_all(out_path).unwrap();
        let mut files: Vec<_> = names
            .iter()
            .map(|name| BufWriter::new(std::fs::File::create(out_path.join(name)).unwrap()))
            .collect();
        let mut times = Vec::new();
        let started = std::time::Instant::now();
        separate_pcm(
            input_path,
            index,
            model.as_mut(),
            &AtomicBool::new(false),
            &mut |_| {},
            |time| times.push(time.as_secs_f64()),
            |parts| {
                for (file, part) in files.iter_mut().zip(parts) {
                    for value in part.iter().flatten() {
                        file.write_all(&value.to_le_bytes())
                            .map_err(|_| StemError::other("PCM dump"))?;
                    }
                }
                Ok(())
            },
        )
        .unwrap();
        for file in &mut files {
            file.flush().unwrap();
        }
        times.sort_by(f64::total_cmp);
        let median = (times[times.len() / 2] + times[(times.len() - 1) / 2]) * 0.5;
        eprintln!(
            "stem chunks={} median={median:.3}s total={:.3}s",
            times.len(),
            started.elapsed().as_secs_f64()
        );
    }

    /// What one press of the button costs, except for writing the cache: one session, `MIV_STEM_ROUNDS` songs in a row.
    #[test]
    #[ignore = "sub-PC timing measurement"]
    fn stem_1406_real_model_file_timing() {
        let [model_path, input_path] = ["MIV_STEM_MODEL", "MIV_STEM_INPUT"]
            .map(|name| std::env::var_os(name).unwrap_or_else(|| panic!("{name} is not set")));
        let rounds: usize = std::env::var("MIV_STEM_ROUNDS").unwrap().parse().unwrap();
        let _lock = crate::data_dir::test_override_lock();
        let scratch = tempfile::tempdir().unwrap();
        crate::data_dir::set_test_override(Some(scratch.path().to_path_buf()));
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::data_dir::set_test_override(None);
            }
        }
        let _restore = Restore;
        crate::audio_decode::ensure_ffmpeg_init();
        fn run(model: &mut impl StemModel, input: &Path, rounds: usize) {
            for round in 1..=rounds {
                let started = std::time::Instant::now();
                let mut first = None;
                let data = separate_file(input, 0, model, &AtomicBool::new(false), |_| {
                    first.get_or_insert_with(|| started.elapsed().as_secs_f64());
                })
                .unwrap();
                eprintln!(
                    "stem round={round} total={:.3}s first={:.3}s song={:.1}s kept={}B",
                    started.elapsed().as_secs_f64(),
                    first.unwrap(),
                    data.frames_48k as f64 / 48_000.0,
                    data.parts.iter().map(|part| part.data.len()).sum::<usize>()
                );
            }
        }
        let (model_path, input_path) = (Path::new(&model_path), Path::new(&input_path));
        let started = std::time::Instant::now();
        let loaded = || eprintln!("stem load={:.3}s", started.elapsed().as_secs_f64());
        match std::env::var("MIV_STEM_MODE").as_deref() {
            Ok("vocals") => {
                let mut model = VocalModel::load(model_path).unwrap();
                loaded();
                run(&mut model, input_path, rounds);
            }
            Ok("four") => {
                let mut model = FourPartModel::load(model_path).unwrap();
                loaded();
                run(&mut model, input_path, rounds);
            }
            _ => panic!("MIV_STEM_MODE must be vocals or four"),
        }
    }
}
