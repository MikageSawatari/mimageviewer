use super::super::stem_source::{
    StemDecision, StemMixLevels, StemMixSnapshot, StemOriginalReason, StemPartState, StemPlayback,
    StemTrackSource, effective_levels,
};
use super::*;
use crate::stem::{StemMode, opus::OpusPart, test_support};
use std::time::{Duration, Instant};

fn levels(enabled: bool, gains: [f32; 4]) -> StemMixLevels {
    let levels = StemMixLevels::default();
    levels.set(enabled, gains);
    levels
}
fn decision(source: &StemTrackSource, settings: &StemMixLevels) -> StemBlock {
    let levels = settings.snapshot(StemMixSnapshot::default());
    assert!(!levels.enabled || !matches!(source, StemTrackSource::Lookup(_)));
    let source = match source {
        StemTrackSource::Ready(data) if levels.enabled => StemBlockSource::Mix(data.clone()),
        _ => StemBlockSource::Original,
    };
    StemBlock { source, levels }
}
fn original(data: &StemData, pts: f64, rate: u32, count: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(count * 2);
    for i in 0..count {
        let t = pts - data.origin_secs + i as f64 / rate as f64;
        let mut sum = [0.0; 2];
        if t >= 0.0 && t < data.frames_48k as f64 / OPUS_RATE as f64 {
            for part in 0..data.parts.len() {
                let tone = test_support::tone(part, t);
                sum[0] += tone[0];
                sum[1] += tone[1];
            }
        }
        out.extend(sum);
    }
    out
}
fn block(
    mixer: &mut StemMixer,
    data: &Arc<StemData>,
    settings: &StemMixLevels,
    pts: f64,
    count: usize,
    stream: usize,
    serial: u64,
) -> Vec<f32> {
    let mut raw = original(data, pts, mixer.rate, count);
    mixer
        .process(
            &mut raw,
            pts,
            stream,
            serial,
            &decision(&StemTrackSource::Ready(data.clone()), settings),
        )
        .unwrap();
    assert_eq!(raw.len(), count * 2);
    raw
}
fn render(data: &Arc<StemData>, rate: u32, pts: f64, count: usize, chunk: usize) -> Vec<f32> {
    let mut mixer = StemMixer::new(rate);
    let settings = levels(true, [1.0; 4]);
    let mut out = Vec::new();
    for start in (0..count).step_by(chunk) {
        out.extend(block(
            &mut mixer,
            data,
            &settings,
            pts + start as f64 / rate as f64,
            chunk.min(count - start),
            1,
            0,
        ));
    }
    out
}
fn max_error(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .map(|(&a, &b)| (a - b).abs())
        .fold(0.0, f32::max)
}
fn best_lag(actual: &[f32], reference: &[f32]) -> (isize, f64) {
    assert_eq!(actual.len(), reference.len());
    let frames = actual.len() / 2;
    (-8isize..=8)
        .map(|lag| {
            let mut dot = 0.0;
            let mut aa = 0.0;
            let mut bb = 0.0;
            for i in 8..frames - 8 {
                for ch in 0..2 {
                    let a = f64::from(actual[(i.checked_add_signed(lag).unwrap()) * 2 + ch]);
                    let b = f64::from(reference[i * 2 + ch]);
                    dot += a * b;
                    aa += a * a;
                    bb += b * b;
                }
            }
            (lag, dot / (aa * bb).sqrt())
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
}
fn assert_aligned(actual: &[f32], target: &[f32]) {
    let (lag, correlation) = best_lag(actual, target);
    assert!(
        lag.abs() <= 1 && correlation > 0.90,
        "lag={lag} correlation={correlation}"
    );
}

#[test]
fn stem_1406_mix_alignment_rates_chunks_negative_origin_and_end() {
    let data = test_support::data(StemMode::Four, 44_100 + 317, -0.25);
    for rate in [44_100, 48_000, 96_000] {
        let count = (data.frames_48k * rate as usize).div_ceil(OPUS_RATE as usize) + 128;
        let baseline = render(&data, rate, data.origin_secs, count, 4096);
        for chunk in [1, 441, 1024] {
            let actual = render(&data, rate, data.origin_secs, count, chunk);
            assert!(
                max_error(&baseline, &actual) < 2e-5,
                "rate={rate} chunk={chunk}"
            );
        }
        let expected = original(&data, data.origin_secs, rate, count);
        assert_aligned(
            &baseline[..(count - 128) * 2],
            &expected[..(count - 128) * 2],
        );
        assert!(
            baseline[(count - 128) * 2..]
                .iter()
                .all(|&sample| sample == 0.0)
        );
        let before = render(
            &data,
            rate,
            data.origin_secs - 0.05,
            (rate / 20) as usize + 512,
            441,
        );
        assert!(before[..(rate / 20) as usize * 2].iter().all(|&x| x == 0.0));
        let late = data.origin_secs + data.frames_48k as f64 / OPUS_RATE as f64 + 0.1;
        assert!(
            render(&data, rate, late, 1024, 441)
                .iter()
                .all(|&x| x == 0.0)
        );
    }
}

#[test]
fn stem_1406_mix_short_and_partial_opus_packets() {
    for input_frames in [441, 1001] {
        let data = test_support::data(StemMode::Vocals, input_frames, -2.5);
        for rate in [44_100, 48_000, 96_000] {
            let true_count = (data.frames_48k * rate as usize).div_ceil(OPUS_RATE as usize);
            let count = true_count + 100;
            let expected = original(&data, data.origin_secs, rate, count);
            let baseline = render(&data, rate, data.origin_secs, count, 4096);
            assert_aligned(&baseline[..true_count * 2], &expected[..true_count * 2]);
            assert!(baseline[true_count * 2..].iter().all(|&x| x == 0.0));
            for chunk in [1, 441, 1024] {
                assert!(
                    max_error(
                        &baseline,
                        &render(&data, rate, data.origin_secs, count, chunk)
                    ) < 2e-5
                );
            }
        }
    }
}

#[test]
fn stem_1406_mix_seek_ab_gap_and_track_changes() {
    let data = test_support::data(StemMode::Vocals, 44_100 * 3 + 47, 0.125);
    let other = test_support::data(StemMode::Four, 44_100 * 3 + 47, 0.125);
    let settings = levels(true, [1.0; 4]);
    for rate in [44_100, 48_000, 96_000] {
        settings.set(true, [1.0; 4]);
        let mut mixer = StemMixer::new(rate);
        let mut check = |pts: f64, serial, stream, data: &Arc<StemData>| {
            let actual = block(&mut mixer, data, &settings, pts, 4096, stream, serial);
            assert_aligned(&actual, &original(data, pts, rate, 4096));
            actual
        };
        let first = data.origin_secs;
        check(first, 1, 1, &data);
        check(first + 4096.0 / rate as f64, 1, 1, &data);
        let middle = first + 1.5;
        check(middle, 1, 1, &data); // same serial, genuine PTS gap
        let seek = first + 0.5;
        let a = check(seek, 2, 1, &data);
        check(seek + 4096.0 / rate as f64, 2, 1, &data);
        let b = check(seek, 3, 1, &data); // A-B return
        assert!(max_error(&a, &b) < 1e-6);
        check(
            first + data.frames_48k as f64 / OPUS_RATE as f64 - 4096.0 / rate as f64,
            4,
            1,
            &data,
        );
        check(seek, 4, 2, &other); // new track uses the other data
        let a = check(seek, 5, 2, &other);
        let b = check(seek, 6, 2, &other); // same PTS, different serial
        assert!(max_error(&a, &b) < 1e-6);
        // Serial alone must reset a reader even when incoming PTS is contiguous.
        let adjacent = seek + 4096.0 / rate as f64;
        check(adjacent, 7, 2, &other);
        assert_eq!(mixer.reading.as_ref().unwrap().output_frames, 4096);
        assert_eq!(
            mixer.reading.as_ref().unwrap().anchor_48k,
            ((adjacent - other.origin_secs) * OPUS_RATE as f64).round() as i64
        );
        // At a new seek the levels apply immediately, without a fade from the previous track.
        settings.set(true, [0.0; 4]);
        let silence = block(&mut mixer, &data, &settings, seek, 1024, 1, 8);
        assert!(silence.iter().all(|&sample| sample == 0.0));
    }
}

fn repeated_data(mode: StemMode, seconds: usize) -> Arc<StemData> {
    let sample = test_support::data(mode, 4410, 0.0);
    let frames_48k = seconds * OPUS_RATE as usize;
    let packets = (frames_48k + INITIAL_PADDING).div_ceil(PACKET_FRAMES);
    let parts = sample
        .parts
        .iter()
        .map(|part| {
            let mut lengths = Vec::with_capacity(packets);
            let mut data = Vec::new();
            let len = part.packet_lengths[1] as usize;
            let begin = part.packet_lengths[0] as usize;
            for _ in 0..packets {
                lengths.push(len as u16);
                data.extend_from_slice(&part.data[begin..begin + len]);
            }
            OpusPart::from_packets(lengths, data).unwrap()
        })
        .collect();
    Arc::new(StemData {
        mode,
        origin_secs: 0.0,
        frames_48k,
        parts,
    })
}

#[test]
fn stem_1406_mix_ten_minutes_without_position_drift() {
    let data = repeated_data(StemMode::Vocals, 600);
    let mut mixer = StemMixer::new(44_100);
    let settings = levels(true, [1.0; 4]);
    let source = StemTrackSource::Ready(data.clone());
    let total = 44_100 * 600;
    let mut samples = vec![0.0; 441 * 2];
    for start in (0..total).step_by(441) {
        mixer
            .process(
                &mut samples,
                start as f64 / 44_100.0,
                0,
                0,
                &decision(&source, &settings),
            )
            .unwrap();
        let reading = mixer.reading.as_ref().unwrap();
        assert_eq!(reading.anchor_48k, 0);
        assert_eq!(reading.output_frames, (start + 441) as u64);
        let expected_input = ((start + 441) / 441 * 480) as i64;
        assert!((expected_input..=expected_input + 128).contains(&reading.reader.position));
    }
    assert!(
        block(&mut mixer, &data, &settings, 600.0, 1024, 0, 0)
            .iter()
            .all(|&sample| sample == 0.0)
    );
}

#[test]
fn stem_1406_mix_off_bit_exact_and_decode_failure_atomic() {
    let data = test_support::data(StemMode::Vocals, 4410, 0.0);
    let mut mixer = StemMixer::new(48_000);
    let settings = levels(false, [0.0; 4]);
    let mut raw = vec![f32::from_bits(0x7fc0_0011), -0.0, 2.0, -2.0];
    let bits = raw.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    for source in [
        StemTrackSource::Ready(data.clone()),
        StemTrackSource::Lookup(None),
        StemTrackSource::Original(StemOriginalReason::Failed),
    ] {
        mixer
            .process(&mut raw, 0.0, 0, 1, &decision(&source, &settings))
            .unwrap();
        assert_eq!(raw.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), bits);
        assert!(mixer.reading.is_none());
        assert_eq!(mixer.mixed.capacity(), 0);
        assert_eq!(mixer.warmup.capacity(), 0);
    }
    let bad = Arc::new(StemData {
        mode: data.mode,
        origin_secs: 0.0,
        frames_48k: 960,
        parts: vec![
            OpusPart::from_packets(vec![1], vec![0xff]).unwrap(),
            data.parts[1].clone(),
        ],
    });
    settings.set(true, [1.0; 4]);
    assert!(
        mixer
            .process(
                &mut raw,
                0.0,
                0,
                2,
                &decision(&StemTrackSource::Ready(bad), &settings)
            )
            .is_err()
    );
    assert_eq!(raw.iter().map(|x| x.to_bits()).collect::<Vec<_>>(), bits);
    assert!(mixer.reading.is_none());
}

#[test]
fn stem_1406_mix_ramps_chunk_independent_and_solo_isolation() {
    let data = test_support::data(StemMode::Vocals, 44_100, 0.0);
    let rate = 48_000;
    let all = render(&data, rate, 0.0, 48_000, 1024);
    let settings = levels(false, [1.0; 4]);
    let run = |chunk: usize| {
        let mut mixer = StemMixer::new(rate);
        let mut result = Vec::new();
        let mut start = 0;
        for (count, enabled, gains) in [
            (4800, false, [1.0; 4]),
            (4800, true, [1.0; 4]),
            (4800, true, [0.0, 1.0, 1.0, 1.0]),
            (4800, false, [0.0, 1.0, 1.0, 1.0]),
            (4800, false, [1.0; 4]),
        ] {
            settings.set(enabled, gains);
            for offset in (0..count).step_by(chunk) {
                result.extend(block(
                    &mut mixer,
                    &data,
                    &settings,
                    (start + offset) as f64 / rate as f64,
                    chunk.min(count - offset),
                    0,
                    1,
                ));
            }
            start += count;
        }
        assert!(mixer.reading.is_none());
        result
    };
    let baseline = run(1024);
    for chunk in [1, 441, 4096] {
        assert!(max_error(&baseline, &run(chunk)) < 2e-5);
    }
    let raw = original(&data, 0.0, rate, baseline.len() / 2);
    for at in [4800, 9600, 14400, 19200] {
        for i in at - 1..at + 1000 {
            for ch in 0..2 {
                let index = i * 2 + ch;
                let d = baseline[index + 2] - baseline[index];
                let original_d = raw[index + 2] - raw[index];
                // No click-size discontinuity, even when a part is removed.
                assert!((d - original_d).abs() < 0.15);
            }
        }
    }
    assert!(max_error(&baseline[19200 * 2..], &raw[19200 * 2..]) == 0.0);
    let mut mixer = StemMixer::new(rate);
    let base = levels(
        true,
        effective_levels(
            [1.0; 4],
            [
                StemPartState::Normal,
                StemPartState::Solo,
                StemPartState::Normal,
                StemPartState::Normal,
            ],
        ),
    );
    let out = block(&mut mixer, &data, &base, 0.0, 48_000, 0, 1);
    // Compare against the separately decoded retained part, exactly; measure
    // residual attributable to the muted part relative to its decoded energy.
    let mut parts = PacketReader::new(data.clone()).unwrap();
    parts.seek(0, PREROLL_PACKETS).unwrap();
    let mut single = vec![[0.0; 2]; 48_000];
    parts
        .mix(
            &mut single,
            &mut [Ramp::at(0.0), Ramp::at(1.0), Ramp::at(0.0), Ramp::at(0.0)],
        )
        .unwrap();
    let error = out
        .iter()
        .zip(single.iter().flatten())
        .map(|(&a, &b)| f64::from(a - b).powi(2))
        .sum::<f64>();
    let muted = all
        .iter()
        .zip(single.iter().flatten())
        .map(|(&a, &b)| f64::from(a - b).powi(2))
        .sum::<f64>();
    assert!(10.0 * (error / muted).log10() <= -40.0);
    assert!(single.iter().flatten().any(|&sample| sample.abs() > 0.05));
}

#[test]
#[ignore = "sub-PC timing measurement"]
fn stem_1406_mix_timing_four_parts_four_times_44100() {
    let path = std::env::var_os("MIV_STEM_OUT").expect("MIV_STEM_OUT");
    let data = repeated_data(StemMode::Four, 240);
    let source = StemTrackSource::Ready(data);
    let levels = levels(true, [1.0; 4]);
    let mut mixer = StemMixer::new(44_100);
    let mut samples = vec![0.0; 1024 * 2];
    let total = 44_100 * 60 * 4;
    let mut times = Vec::new();
    for start in (0..total).step_by(1024) {
        let count = (total - start).min(1024);
        let now = Instant::now();
        mixer
            .process(
                &mut samples[..count * 2],
                start as f64 / 44_100.0,
                0,
                0,
                &decision(&source, &levels),
            )
            .unwrap();
        times.push(now.elapsed());
    }
    // Where the longest block was: the first one also makes the decoders and the resampler.
    let first = times[0];
    let (worst_index, _) = times.iter().enumerate().max_by_key(|(_, t)| **t).unwrap();
    let worst_later = *times[1..].iter().max().unwrap();
    times.sort_unstable();
    let mean = times.iter().map(Duration::as_secs_f64).sum::<f64>() / times.len() as f64;
    let p99 = times[(times.len() * 99).div_ceil(100) - 1];
    let worst = times.last().unwrap();
    let mut worst_seek = Duration::ZERO;
    let mut worst_loop = Duration::ZERO;
    let mut worst_loop_block = Duration::ZERO;
    for serial in 1..=200 {
        let start = Instant::now();
        for i in (0..22_050).step_by(1024) {
            let count = (22_050 - i).min(1024);
            let now = Instant::now();
            mixer
                .process(
                    &mut samples[..count * 2],
                    1.0 + i as f64 / 44_100.0,
                    0,
                    serial,
                    &decision(&source, &levels),
                )
                .unwrap();
            let elapsed = now.elapsed();
            if i == 0 {
                worst_seek = worst_seek.max(elapsed);
            } else {
                worst_loop_block = worst_loop_block.max(elapsed);
            }
        }
        worst_loop = worst_loop.max(start.elapsed());
    }
    let ms = |time: Duration| time.as_secs_f64() * 1000.0;
    // ab_round is the sum of the blocks of one 0.5 s round, not one block.
    let report = format!(
        "blocks={}\nmean_ms={:.6}\np99_ms={:.6}\nfirst_ms={:.6}\nworst_ms={:.6}\nworst_block={worst_index}\nworst_after_first_ms={:.6}\nab_seek_worst_ms={:.6}\nab_other_block_worst_ms={:.6}\nab_round_worst_ms={:.6}\n",
        times.len(),
        mean * 1000.0,
        ms(p99),
        ms(first),
        ms(*worst),
        ms(worst_later),
        ms(worst_seek),
        ms(worst_loop_block),
        ms(worst_loop),
    );
    std::fs::write(path, report).unwrap();
}

#[test]
fn stem_1406_mix_resampled_ramps_and_no_clipping() {
    let data = test_support::data(StemMode::Four, 44_100, 0.0);
    for rate in [44_100, 96_000] {
        let run = |batch: usize| {
            let mut mixer = StemMixer::new(rate);
            let levels = levels(true, [1.0; 4]);
            let mut result = Vec::new();
            let span = rate as usize / 10;
            for (step, (enabled, gains)) in [
                (true, [1.0; 4]),
                (true, [0.0, 1.0, 0.25, 1.0]),
                (false, [0.0, 1.0, 0.25, 1.0]),
                (true, [1.0; 4]),
            ]
            .into_iter()
            .enumerate()
            {
                levels.set(enabled, gains);
                for start in (0..span).step_by(batch) {
                    result.extend(block(
                        &mut mixer,
                        &data,
                        &levels,
                        (step * span + start) as f64 / rate as f64,
                        batch.min(span - start),
                        0,
                        1,
                    ));
                }
            }
            result
        };
        let reference = run(1024);
        for batch in [1, 441, 4096] {
            assert!(max_error(&reference, &run(batch)) < 2e-5);
        }
    }
    let mut encoder = crate::stem::opus::OpusEncoder::new().unwrap();
    let pcm = (0..4410)
        .map(|i| {
            let s = (std::f32::consts::TAU * 440.0 * i as f32 / 44_100.0).sin() * 0.7;
            [s, s]
        })
        .collect::<Vec<_>>();
    encoder.push(&pcm).unwrap();
    let (frames, part) = encoder.finish().unwrap();
    let loud = Arc::new(StemData {
        mode: StemMode::Four,
        origin_secs: 0.0,
        frames_48k: frames,
        parts: vec![part; 4],
    });
    assert!(
        render(&loud, 48_000, 0.0, frames, 1024)
            .iter()
            .any(|&x| x.abs() > 1.0)
    );
}

#[test]
fn stem_1406_mix_ramps_have_the_designed_length_and_never_jump() {
    let data = test_support::data(StemMode::Vocals, 44_100, 0.0);
    let ready = StemTrackSource::Ready(data.clone());
    let original = StemTrackSource::Original(StemOriginalReason::Yielded);
    for (rate, length) in [(48_000, 960), (44_100, 882)] {
        // Silent parts under a constant raw sound show the on/off curve itself.
        let mut mixer = StemMixer::new(rate);
        let settings = levels(false, [0.0; 4]);
        let mut at = 0;
        let mut run = |enabled, source: &StemTrackSource, count: usize| {
            settings.set(enabled, [0.0; 4]);
            let mut raw = vec![1.0; count * 2];
            let pts = at as f64 / rate as f64;
            mixer
                .process(&mut raw, pts, 0, 1, &decision(source, &settings))
                .unwrap();
            at += count;
            (raw, mixer.reading.is_some())
        };
        let check = |out: &[f32], from: f32, to: f32| {
            for (i, frame) in out.chunks_exact(2).enumerate() {
                let t = ((i + 1) as f32 / length as f32).min(1.0);
                let expected = from + (to - from) * t;
                assert!(frame.iter().all(|x| (x - expected).abs() < 1e-5), "{i}");
            }
        };
        assert!(run(false, &ready, 100).0.iter().all(|&x| x == 1.0));
        check(&run(true, &ready, length / 2).0, 1.0, 0.0);
        let (out, reading) = run(false, &ready, length + 50); // back in the middle of the ramp
        check(&out, 0.5, 1.0);
        assert!(!reading && out[length * 2..].iter().all(|&x| x == 1.0));
        check(&run(true, &ready, length + 50).0, 1.0, 0.0);
        // The parts are taken away while they sound.
        let (out, reading) = run(true, &original, length + 50);
        check(&out, 0.0, 1.0);
        assert!(!reading);
    }
    // 10 ms for a knob, also when it turns back halfway.
    let base = render(&data, 48_000, 0.0, 9600, 1024);
    let settings = levels(true, [1.0; 4]);
    let mut mixer = StemMixer::new(48_000);
    let mut at = 0;
    for (gain, count, from) in [(1.0, 4800, 1.0), (0.0, 240, 1.0), (1.0, 960, 0.5f32)] {
        settings.set(true, [gain; 4]);
        let out = block(
            &mut mixer,
            &data,
            &settings,
            at as f64 / 48_000.0,
            count,
            0,
            1,
        );
        for (i, frame) in out.chunks_exact(2).enumerate() {
            let level = from + (gain - from) * ((i + 1) as f32 / 480.0).min(1.0);
            for ch in 0..2 {
                assert!((frame[ch] - base[(at + i) * 2 + ch] * level).abs() < 2e-5);
            }
        }
        at += count;
    }
}

#[test]
fn stem_1406_mix_repeated_tiny_gaps_do_not_add_up() {
    let data = test_support::data(StemMode::Vocals, 44_100 * 2, 0.0);
    let settings = levels(true, [1.0; 4]);
    let rate = 44_100.0;
    let mut mixer = StemMixer::new(44_100);
    for i in 0..150 {
        let pts = f64::from(i) * (441.0 + 0.66) / rate;
        block(&mut mixer, &data, &settings, pts, 441, 0, 1);
        let reading = mixer.reading.as_ref().unwrap();
        let sounding = reading.anchor_48k as f64 / 48_000.0 + reading.output_frames as f64 / rate;
        assert!((sounding - (pts + 441.0 / rate)).abs() < 2.0 / rate, "{i}");
    }
}

#[test]
fn stem_1406_mix_lookup_is_wait_decision() {
    let levels = Arc::new(levels(true, [1.0; 4]));
    let playback = StemPlayback::new(levels);
    assert!(matches!(
        playback.decide(0, &mut StemMixSnapshot::default()),
        StemDecision::Wait
    ));
}

#[test]
fn stem_1406_pump_trim_continuity_and_real_gap() {
    let data = test_support::data(StemMode::Vocals, 44_100 * 2, 0.0);
    let settings = levels(true, [1.0; 4]);
    for rate in [48_000, 44_100] {
        let mut mixer = StemMixer::new(rate);
        let start = 1.024_f64;
        let target = 1.026_f64;
        let count = 1024;
        let skip = ((target - start) * rate as f64).ceil() as usize;
        block(&mut mixer, &data, &settings, target, count - skip, 0, 1);
        for i in 1..=3 {
            let pts = start + (i * count) as f64 / rate as f64;
            block(&mut mixer, &data, &settings, pts, count, 0, 1);
            let reading = mixer.reading.as_ref().unwrap();
            assert_eq!(reading.anchor_pts, target);
            assert_eq!(reading.output_frames, ((i + 1) * count - skip) as u64);
        }
        let gap = start + (4 * count + 3) as f64 / rate as f64;
        block(&mut mixer, &data, &settings, gap, count, 0, 1);
        assert_eq!(mixer.reading.as_ref().unwrap().anchor_pts, gap);
        assert_eq!(mixer.reading.as_ref().unwrap().output_frames, count as u64);
    }
}
