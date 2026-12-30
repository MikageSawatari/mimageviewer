use super::*;
use crate::stem::{StemData, StemMode, opus::OpusPart, test_support};
use crate::video::{
    EngineEventSender, VideoUiWake,
    engine::{EngineEvent, state::AudioEvent},
    stem_mix::StemMixer,
    stem_source::{
        StemBlock, StemBlockSource, StemMixLevels, StemMixSnapshot, StemOriginalReason,
        StemTrackSource,
    },
};
use std::time::{Duration, Instant};

const RATE: u32 = 48_000;
const BLOCK: usize = 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

type Hook = Box<dyn Fn(EffectsPumpTestPoint) + Send>;

fn wait(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !condition() {
        assert!(Instant::now() < deadline, "stem pump condition timed out");
        std::thread::park_timeout(Duration::from_millis(1));
    }
}

struct Pump {
    clock: Arc<AvClock>,
    state: Arc<AtomicU8>,
    buffer: Arc<Mutex<AudioBuffer>>,
    diag: Arc<AudioDiagnostics>,
    tx: Sender<AudioFrame>,
    events: Receiver<EngineEvent>,
    stop: Sender<()>,
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    heads: Arc<AtomicU64>,
    blocks: Arc<AtomicU64>,
    rate: u32,
}

impl Pump {
    fn new(rate: u32, enabled: bool, norm: bool, hook: Hook, chain: Option<AudioDspChain>) -> Self {
        use crate::video::dsp::coordinator::DspOwner;
        let levels = Arc::new(StemMixLevels::default());
        levels.set(enabled, [1.0; 4]);
        let clock = Arc::new(AvClock::new_with_audio_levels(
            1.0,
            Arc::new(AtomicU64::new(0)),
            norm,
            1.0,
            Default::default(),
            levels,
        ));
        clock.notify_audio_active();
        clock.set_playing(true);
        let state = Arc::new(AtomicU8::new(state_code::PLAYING));
        let buffer = tests::make_buffer(rate);
        let diag = tests::make_diag();
        let (tx, rx) = bounded(32);
        let (events_tx, events) = bounded(64);
        let (stop, stop_rx) = bounded(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let heads = Arc::new(AtomicU64::new(0));
        let blocks = Arc::new(AtomicU64::new(0));
        let control = chain.as_ref().map(|chain| {
            let request = chain
                .coordinator
                .reserve(DspOwner::Local {
                    pump_instance: 1406,
                    epoch: 1,
                })
                .unwrap();
            assert!(
                chain
                    .coordinator
                    .wait_handoff(request, Instant::now() + TIMEOUT, &cancel)
                    .unwrap()
                    .grant()
            );
            Arc::new(LocalDspControl {
                pump_instance: 1406,
                epoch: AtomicU64::new(1),
                chain: chain.clone(),
                dsp_armed: AtomicBool::new(true),
                applicable_seen: AtomicBool::new(true),
                test_applicable: AtomicBool::new(false),
                test_handoff_spawn_failure: AtomicBool::new(false),
                test_handoff_attempts: AtomicU64::new(0),
                before_dry_commit: None,
            })
        });
        let (c, b, d, k, st, h, n) = (
            clock.clone(),
            buffer.clone(),
            diag.clone(),
            cancel.clone(),
            state.clone(),
            heads.clone(),
            blocks.clone(),
        );
        let worker = std::thread::spawn(move || {
            let count = std::cell::Cell::new(0);
            EFFECTS_PUMP_TEST_HOOK.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move |point| {
                    if matches!(point, EffectsPumpTestPoint::StemMixed { .. }) {
                        count.set(count.get() + 1);
                    }
                    if matches!(point, EffectsPumpTestPoint::HeadChecked) {
                        n.store(count.get(), Ordering::Release);
                        h.fetch_add(1, Ordering::Release);
                    }
                    hook(point);
                }))
            });
            run_pump(
                rx,
                stop_rx,
                b,
                k,
                c,
                EngineEventSender::new(events_tx, Arc::new(VideoUiWake::default())),
                st,
                d,
                chain,
                control,
            );
            EFFECTS_PUMP_TEST_HOOK.with(|slot| slot.borrow_mut().take());
        });
        Self {
            clock,
            state,
            buffer,
            diag,
            tx,
            events,
            stop,
            cancel,
            worker: Some(worker),
            heads,
            blocks,
            rate,
        }
    }
    fn plain(rate: u32, enabled: bool) -> Self {
        Self::new(rate, enabled, false, Box::new(|_| {}), None)
    }
    fn source(&self, stream: usize, source: StemTrackSource) {
        self.clock.stem_playback.table.set(stream, source);
    }
    fn levels(&self, enabled: bool, gains: [f32; 4]) {
        self.clock.stem_playback.levels.set(enabled, gains);
    }
    fn send(&self, pts: f64, stream: usize, samples: Vec<f32>) {
        send_frame(&self.tx, &self.clock, self.rate, pts, stream, samples);
    }
    fn drain(&self, output: &mut Vec<ProcessedChunk>) {
        output.extend(self.buffer.lock().unwrap().processed.drain(..));
    }
    fn step(&self, pts: f64, stream: usize, samples: Vec<f32>, output: &mut Vec<ProcessedChunk>) {
        let before = self.blocks.load(Ordering::Acquire);
        self.send(pts, stream, samples);
        wait(|| {
            self.drain(output);
            self.blocks.load(Ordering::Acquire) > before
        });
        self.drain(output);
    }
    fn finish_epoch(&self, output: &mut Vec<ProcessedChunk>) {
        self.clock
            .note_audio_decoded_eos(self.clock.current_seek_serial());
        wait(|| {
            self.drain(output);
            self.clock.audio_tail_complete()
        });
        self.drain(output);
    }
    fn begin_seek(&self, pts: f64) {
        self.state.store(state_code::BUFFERING, Ordering::Release);
        self.clock.set_playing(false);
        self.clock.request_seek(pts);
        let mut buffer = self.buffer.lock().unwrap();
        buffer.raw_pending.clear();
        buffer.processed.clear();
        buffer.drain_offset_in_first = 0;
        buffer.next_pts_secs = pts;
        publish_buffer_secs(&buffer, &self.clock);
        self.clock.zero_audio_tx_queued_secs();
    }
    fn complete_seek(&self, pts: f64) {
        self.clock.notify_seek_completed(pts);
        self.clock
            .clear_seek_target_override(self.clock.current_seek_serial());
    }
    fn wait_pending(&self, count: usize) {
        wait(|| self.buffer.lock().unwrap().raw_pending.len() == count);
        let head = self.heads.load(Ordering::Acquire);
        wait(|| self.heads.load(Ordering::Acquire) > head);
    }
    fn assert_no_ready(&self) {
        assert!(
            !self
                .events
                .try_iter()
                .any(|e| matches!(e, EngineEvent::Audio(AudioEvent::BufferReady { .. })))
        );
    }
    fn wait_ready(&self) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let event = self.events.recv_deadline(deadline).expect("BufferReady");
            if matches!(event, EngineEvent::Audio(AudioEvent::BufferReady { epoch, .. }) if epoch==self.clock.current_seek_serial())
            {
                break;
            }
        }
    }
}
impl Drop for Pump {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.stop.try_send(());
        if let Some(worker) = self.worker.take() {
            let result = worker.join();
            if !std::thread::panicking() {
                result.unwrap();
            }
        }
    }
}

fn send_frame(
    tx: &Sender<AudioFrame>,
    clock: &AvClock,
    rate: u32,
    pts: f64,
    stream: usize,
    samples: Vec<f32>,
) {
    let duration_secs = samples.len() as f64 / (2.0 * rate as f64);
    tx.send_timeout(
        AudioFrame {
            samples,
            pts_secs: pts,
            stream_index: stream,
            duration_secs,
            seek_serial: clock.current_seek_serial(),
            queued_wall_secs: 0.0,
            audio_tx_accounting_epoch: clock.audio_tx_accounting_snapshot().1,
            seek_target_secs: None,
        },
        TIMEOUT,
    )
    .unwrap();
}

fn raw(rate: u32, pts: f64, frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let t = pts + i as f64 / rate as f64;
            let x = 0.12 * (std::f64::consts::TAU * 440.0 * t).sin() as f32;
            [x, -x]
        })
        .collect()
}
fn ready(data: &Arc<StemData>) -> StemTrackSource {
    StemTrackSource::Ready(data.clone())
}
fn data() -> Arc<StemData> {
    test_support::data(StemMode::Four, 44_100 * 3, 0.0)
}

fn premix(
    mixer: &mut StemMixer,
    data: &Arc<StemData>,
    samples: &mut [f32],
    pts: f64,
    stream: usize,
    serial: u64,
    enabled: bool,
    gains: [f32; 4],
) {
    mixer
        .process(
            samples,
            pts,
            stream,
            serial,
            &StemBlock {
                source: if enabled {
                    StemBlockSource::Mix(data.clone())
                } else {
                    StemBlockSource::Original
                },
                levels: StemMixSnapshot { enabled, gains },
            },
        )
        .unwrap();
}
fn pcm(chunks: &[ProcessedChunk]) -> Vec<f32> {
    chunks
        .iter()
        .flat_map(|c| c.samples.iter().copied())
        .collect()
}
fn metadata(chunks: &[ProcessedChunk]) -> Vec<(u64, u64, usize, u64)> {
    chunks
        .iter()
        .map(|c| {
            (
                c.audible_pts_secs.to_bits(),
                c.duration_secs.to_bits(),
                c.samples.len(),
                c.seek_serial,
            )
        })
        .collect()
}
fn same(a: &[ProcessedChunk], b: &[ProcessedChunk]) {
    assert_eq!(metadata(a), metadata(b));
    assert_eq!(
        pcm(a).iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
        pcm(b).iter().map(|x| x.to_bits()).collect::<Vec<_>>()
    );
}

// All comparisons use the real pump on both sides. The reference substitutes
// PCM before sending the AudioFrame, and keeps the stem path disabled.
fn compare(
    rate: u32,
    data: &Arc<StemData>,
    steps: &[(f64, bool, [f32; 4])],
    start: f64,
    frames: usize,
    repetitions: usize,
    end_of_stream: bool,
) -> Vec<ProcessedChunk> {
    let live = Pump::plain(rate, true);
    let reference = Pump::plain(rate, false);
    let dry = Pump::plain(rate, false);
    live.source(0, ready(data));
    let mut mixer = StemMixer::new(rate);
    let mut last = Vec::new();
    for round in 0..repetitions {
        if round != 0 {
            for pump in [&live, &reference, &dry] {
                pump.begin_seek(start);
                pump.complete_seek(start);
                pump.state.store(state_code::PLAYING, Ordering::Release);
                pump.clock.set_playing(true);
            }
        }
        let mut a = Vec::new();
        let mut b = Vec::new();
        let mut dry_output = Vec::new();
        for (index, offset) in (0..frames).step_by(BLOCK).enumerate() {
            let (speed, enabled, gains) = steps[index % steps.len()];
            live.clock.set_playback_speed(speed);
            reference.clock.set_playback_speed(speed);
            dry.clock.set_playback_speed(speed);
            live.levels(enabled, gains);
            let pts = start + offset as f64 / rate as f64;
            let original = raw(rate, pts, BLOCK.min(frames - offset));
            let mut mixed = original.clone();
            premix(
                &mut mixer,
                data,
                &mut mixed,
                pts,
                0,
                live.clock.current_seek_serial(),
                enabled,
                gains,
            );
            dry.step(pts, 0, original.clone(), &mut dry_output);
            live.step(pts, 0, original, &mut a);
            reference.step(pts, 0, mixed, &mut b);
        }
        if end_of_stream {
            live.finish_epoch(&mut a);
            reference.finish_epoch(&mut b);
            dry.finish_epoch(&mut dry_output);
        }
        same(&a, &b);
        assert_eq!(metadata(&a), metadata(&dry_output));
        assert!(!a.is_empty());
        if repetitions > 1 && steps[0].2[0] == 0.0 {
            let samples = pcm(&a);
            for window in samples.chunks(rate as usize / 10 * 2) {
                if window.len() >= rate as usize / 20 * 2 {
                    let muted = frequency_power(window, rate, 311.0);
                    let kept = frequency_power(window, rate, 1913.0);
                    assert!(muted < kept * 0.15 + 1e-7, "muted part at round {round}");
                }
            }
        }
        last = a;
    }
    last
}

#[test]
fn stem_1406_pump_shared_levels_independent_tables() {
    use crate::video::stem_source::StemDecision;
    let levels = Arc::new(StemMixLevels::default());
    levels.set(true, [0.25; 4]);
    let make = || {
        AvClock::new_with_audio_levels(
            1.0,
            Arc::new(AtomicU64::new(0)),
            false,
            1.0,
            Default::default(),
            levels.clone(),
        )
    };
    let first = make();
    let second = make();
    assert!(Arc::ptr_eq(
        &first.stem_playback.levels,
        &second.stem_playback.levels
    ));
    first.stem_playback.table.set(0, ready(&data()));
    let mut snapshot = StemMixSnapshot::default();
    assert!(matches!(
        first.stem_playback.decide(0, &mut snapshot),
        StemDecision::Proceed(StemBlock {
            source: StemBlockSource::Mix(_),
            ..
        })
    ));
    assert!(matches!(
        second.stem_playback.decide(0, &mut snapshot),
        StemDecision::Wait
    ));
    levels.set(false, [0.5; 4]);
    for clock in [&first, &second] {
        assert!(matches!(
            clock.stem_playback.decide(0, &mut snapshot),
            StemDecision::Proceed(StemBlock {
                source: StemBlockSource::Original,
                ..
            })
        ));
        assert_eq!(snapshot.gains, [0.5; 4]);
    }
}

#[test]
fn stem_1406_pump_off_bit_exact() {
    let data = data();
    for source in [ready(&data), StemTrackSource::Lookup(None)] {
        let pump = Pump::plain(RATE, false);
        pump.source(0, source);
        let mut output = Vec::new();
        let mut input = Vec::new();
        for i in 0..12 {
            let pts = (i * BLOCK) as f64 / RATE as f64;
            let samples = raw(RATE, pts, BLOCK);
            input.extend_from_slice(&samples);
            pump.step(pts, 0, samples, &mut output);
        }
        pump.finish_epoch(&mut output);
        let mut compared = 0;
        for chunk in &output {
            let start = (chunk.audible_pts_secs * RATE as f64).round() as isize;
            for (i, pair) in chunk.samples.chunks_exact(2).enumerate() {
                let frame = start + i as isize;
                if frame >= 0 && (frame as usize) * 2 < input.len() {
                    assert_eq!(pair[0].to_bits(), input[frame as usize * 2].to_bits());
                    assert_eq!(pair[1].to_bits(), input[frame as usize * 2 + 1].to_bits());
                    compared += 1;
                }
            }
        }
        assert_eq!(compared, input.len() / 2);
    }
}

#[test]
fn stem_1406_pump_lookup_eos_norm_order_and_original_reasons() {
    let data = data();
    let reasons = [
        StemOriginalReason::Unprepared,
        StemOriginalReason::Cancelled,
        StemOriginalReason::Yielded,
        StemOriginalReason::Failed,
        StemOriginalReason::LongerThanTenMinutes,
        StemOriginalReason::Unavailable,
    ];
    let answers =
        std::iter::once(ready(&data)).chain(reasons.into_iter().map(StemTrackSource::Original));
    for answer in answers {
        for norm_first in [true, false] {
            let pump = Pump::new(RATE, true, true, Box::new(|_| {}), None);
            pump.state.store(state_code::BUFFERING, Ordering::Release);
            let gain = if norm_first { 0.5 } else { 1.0 };
            let original = raw(RATE, 0.0, BLOCK * 2);
            pump.send(0.0, 0, original.clone());
            pump.wait_pending(1);
            pump.clock.notify_demux_exhausted();
            pump.clock.note_audio_decoded_eos(0);
            pump.wait_pending(1);
            assert!(pump.buffer.lock().unwrap().processed.is_empty());
            pump.assert_no_ready();
            if norm_first {
                pump.clock.normalize_gain_table().set_gain(0, gain);
            } else {
                pump.source(0, answer.clone());
            }
            pump.wait_pending(1);
            assert!(pump.buffer.lock().unwrap().processed.is_empty());
            pump.assert_no_ready();
            if norm_first {
                pump.source(0, answer.clone());
            } else {
                pump.clock.normalize_gain_table().set_gain(0, gain);
            }
            pump.wait_ready();
            let mut actual = Vec::new();
            pump.finish_epoch(&mut actual);
            let reference = Pump::new(RATE, false, true, Box::new(|_| {}), None);
            reference.clock.normalize_gain_table().set_gain(0, gain);
            let mut expected = Vec::new();
            let mut samples = original;
            if matches!(answer, StemTrackSource::Ready(_)) {
                premix(
                    &mut StemMixer::new(RATE),
                    &data,
                    &mut samples,
                    0.0,
                    0,
                    0,
                    true,
                    [1.0; 4],
                );
            }
            reference.step(0.0, 0, samples, &mut expected);
            reference.finish_epoch(&mut expected);
            same(&actual, &expected);
        }
    }
}

#[test]
fn stem_1406_pump_only_waits_for_head_stream() {
    let pump = Pump::plain(RATE, true);
    pump.source(1, ready(&data()));
    let mut output = Vec::new();
    pump.step(0.0, 1, raw(RATE, 0.0, BLOCK), &mut output);
    assert!(!output.is_empty());
    pump.send(BLOCK as f64 / RATE as f64, 2, raw(RATE, 0.0, BLOCK));
    pump.wait_pending(1);
    assert!(pump.buffer.lock().unwrap().processed.is_empty());
    pump.source(
        2,
        StemTrackSource::Original(StemOriginalReason::Unavailable),
    );
    wait(|| pump.buffer.lock().unwrap().raw_pending.is_empty());
}

#[test]
fn stem_1406_pump_dequeued_decision_and_unlocked_mix() {
    let old = data();
    let new = test_support::data(StemMode::Vocals, 44_100 * 3, 0.0);
    for replacement in [StemTrackSource::Lookup(None), ready(&new)] {
        let (raw_tx, raw_rx) = bounded(1);
        let (mix_tx, mix_rx) = bounded(1);
        let (release_raw, go_raw) = bounded(1);
        let (release_mix, go_mix) = bounded(1);
        let pump = Pump::new(
            RATE,
            true,
            false,
            Box::new(move |point| match point {
                EffectsPumpTestPoint::Raw => {
                    raw_tx.send(()).unwrap();
                    go_raw.recv_timeout(TIMEOUT).unwrap();
                }
                EffectsPumpTestPoint::StemMix => {
                    mix_tx.send(()).unwrap();
                    go_mix.recv_timeout(TIMEOUT).unwrap();
                }
                _ => {}
            }),
            None,
        );
        pump.source(0, ready(&old));
        let original = raw(RATE, 0.0, BLOCK);
        pump.send(0.0, 0, original.clone());
        raw_rx.recv_timeout(TIMEOUT).unwrap();
        pump.source(0, replacement);
        release_raw.send(()).unwrap();
        mix_rx.recv_timeout(TIMEOUT).unwrap();
        let buffer = pump.buffer.clone();
        let (locked, received) = bounded(1);
        let other = std::thread::spawn(move || {
            let _guard = buffer.lock().unwrap();
            locked.send(()).unwrap();
        });
        let lock_result = received.recv_timeout(TIMEOUT);
        release_mix.send(()).unwrap();
        other.join().unwrap();
        lock_result.unwrap();
        wait(|| pump.blocks.load(Ordering::Acquire) == 1);
        let mut actual = Vec::new();
        pump.finish_epoch(&mut actual);
        let reference = Pump::plain(RATE, false);
        let mut mixed = original;
        premix(
            &mut StemMixer::new(RATE),
            &old,
            &mut mixed,
            0.0,
            0,
            0,
            true,
            [1.0; 4],
        );
        let mut expected = Vec::new();
        reference.step(0.0, 0, mixed, &mut expected);
        reference.finish_epoch(&mut expected);
        same(&actual, &expected);
    }
}

#[test]
fn stem_1406_pump_seek_drops_in_flight_block() {
    let data = data();
    let (entered, observed) = bounded(1);
    let (release, proceed) = bounded(1);
    let first = std::cell::Cell::new(true);
    let pump = Pump::new(
        RATE,
        true,
        false,
        Box::new(move |p| {
            if matches!(p, EffectsPumpTestPoint::Raw) && first.replace(false) {
                entered.send(()).unwrap();
                proceed.recv_timeout(TIMEOUT).unwrap();
            }
        }),
        None,
    );
    pump.source(0, ready(&data));
    pump.send(0.5, 0, raw(RATE, 0.5, BLOCK));
    observed.recv_timeout(TIMEOUT).unwrap();
    pump.begin_seek(0.5);
    release.send(()).unwrap();
    wait(|| pump.blocks.load(Ordering::Acquire) == 1);
    assert!(pump.buffer.lock().unwrap().processed.is_empty());
    pump.complete_seek(0.5);
    let mut output = Vec::new();
    pump.step(0.5, 0, raw(RATE, 0.5, BLOCK), &mut output);
    pump.finish_epoch(&mut output);
    assert!(output.iter().all(|c| c.seek_serial == 1));
    let reference = compare(RATE, &data, &[(1.0, true, [1.0; 4])], 0.5, BLOCK, 2, true);
    same(&output, &reference);
}

#[test]
fn stem_1406_pump_speeds_and_live_speed_changes() {
    let data = data();
    for speed in [0.5, 0.6, 0.75, 0.8, 1.0, 2.0, 4.0] {
        compare(
            RATE,
            &data,
            &[(speed, true, [1.0; 4])],
            0.5,
            RATE as usize / 2,
            1,
            true,
        );
    }
    compare(
        RATE,
        &data,
        &[
            (1.0, true, [1.0; 4]),
            (0.75, true, [1.0; 4]),
            (0.75, true, [1.0; 4]),
            (1.0, true, [1.0; 4]),
        ],
        0.5,
        RATE as usize,
        1,
        true,
    );
}

fn frequency_power(samples: &[f32], rate: u32, hz: f64) -> f64 {
    let (re, im) = samples
        .chunks_exact(2)
        .enumerate()
        .fold((0.0, 0.0), |(r, i), (n, p)| {
            let phase = std::f64::consts::TAU * hz * n as f64 / rate as f64;
            (
                r + f64::from(p[0]) * phase.cos(),
                i + f64::from(p[0]) * phase.sin(),
            )
        });
    (re * re + im * im) / (samples.len() as f64 / 2.0).powi(2)
}

#[test]
fn stem_1406_pump_practice_ab_muted_part() {
    let data = data();
    for speed in [0.5, 0.75, 0.8] {
        for frames in [RATE as usize / 4, RATE as usize / 2] {
            let muted = compare(
                RATE,
                &data,
                &[(speed, true, [0.0, 1.0, 1.0, 1.0])],
                0.5,
                frames,
                21,
                false,
            );
            let all = compare(
                RATE,
                &data,
                &[(speed, true, [1.0; 4])],
                0.5,
                frames,
                1,
                false,
            );
            let muted = pcm(&muted);
            let all = pcm(&all);
            for (m, a) in muted
                .chunks(RATE as usize / 10 * 2)
                .zip(all.chunks(RATE as usize / 10 * 2))
            {
                if m.len() >= RATE as usize / 20 * 2 {
                    assert!(
                        frequency_power(m, RATE, 311.0)
                            < frequency_power(a, RATE, 311.0) * 0.15 + 1e-7
                    );
                }
            }
        }
    }
}

#[test]
fn stem_1406_pump_live_enable_disable_and_knobs() {
    let data = data();
    let mut steps = Vec::new();
    for (on, gains) in [
        (false, [1.0; 4]),
        (true, [1.0; 4]),
        (true, [0.0, 1.0, 1.0, 1.0]),
        (false, [0.0, 1.0, 1.0, 1.0]),
    ] {
        steps.extend(std::iter::repeat_n((1.0, on, gains), 8));
    }
    let output = compare(RATE, &data, &steps, 0.0, BLOCK * steps.len(), 1, true);
    let samples = pcm(&output);
    for boundary in [8 * BLOCK, 16 * BLOCK, 24 * BLOCK] {
        for i in boundary.saturating_sub(2)..boundary + 960 {
            assert!((samples[i * 2 + 2] - samples[i * 2]).abs() < 0.35);
        }
    }
}

#[test]
fn stem_1406_pump_corrupt_packet_and_replacement() {
    let data = data();
    let mut parts = data.parts.clone();
    let part = &parts[0];
    let packet = 8;
    let offset: usize = part.packet_lengths[..packet]
        .iter()
        .map(|&x| x as usize)
        .sum();
    let len = part.packet_lengths[packet] as usize;
    let mut bytes = part.data.clone();
    bytes.splice(offset..offset + len, [0xff]);
    let mut lengths = part.packet_lengths.clone();
    lengths[packet] = 1;
    parts[0] = OpusPart::from_packets(lengths, bytes).unwrap();
    let bad = Arc::new(StemData {
        mode: data.mode,
        origin_secs: data.origin_secs,
        frames_48k: data.frames_48k,
        parts,
    });
    for replace in [false, true] {
        let (entered, observed) = bounded(1);
        let (release, proceed) = bounded(1);
        let count = std::cell::Cell::new(0);
        let pump = Pump::new(
            RATE,
            true,
            false,
            Box::new(move |point| {
                if matches!(point, EffectsPumpTestPoint::StemMix) {
                    let i = count.get();
                    count.set(i + 1);
                    if i == 1 {
                        entered.send(()).unwrap();
                        proceed.recv_timeout(TIMEOUT).unwrap();
                    }
                }
            }),
            None,
        );
        pump.source(0, ready(&bad));
        let mut actual = Vec::new();
        let reference = Pump::plain(RATE, false);
        let mut expected = Vec::new();
        let mut mixer = StemMixer::new(RATE);
        let first = raw(RATE, 0.0, BLOCK);
        let mut mixed = first.clone();
        premix(&mut mixer, &bad, &mut mixed, 0.0, 0, 0, true, [1.0; 4]);
        pump.step(0.0, 0, first, &mut actual);
        reference.step(0.0, 0, mixed, &mut expected);
        // The gap forces the read into the corrupt packet during preroll.
        let pts = 8.0 * 960.0 / RATE as f64;
        let second = raw(RATE, pts, BLOCK);
        pump.send(pts, 0, second.clone());
        observed.recv_timeout(TIMEOUT).unwrap();
        if replace {
            pump.source(0, ready(&data));
        }
        release.send(()).unwrap();
        wait(|| pump.blocks.load(Ordering::Acquire) == 2);
        let mut failed = second.clone();
        assert!(
            mixer
                .process(
                    &mut failed,
                    pts,
                    0,
                    0,
                    &StemBlock {
                        source: StemBlockSource::Mix(bad.clone()),
                        levels: StemMixSnapshot {
                            enabled: true,
                            gains: [1.0; 4]
                        },
                    }
                )
                .is_err()
        );
        assert_eq!(failed, second);
        reference.step(pts, 0, second, &mut expected);
        let next_pts = pts + BLOCK as f64 / RATE as f64;
        let next = raw(RATE, next_pts, BLOCK);
        let mut expected_next = next.clone();
        premix(
            &mut mixer,
            &data,
            &mut expected_next,
            next_pts,
            0,
            0,
            replace,
            [1.0; 4],
        );
        pump.step(next_pts, 0, next, &mut actual);
        reference.step(next_pts, 0, expected_next, &mut expected);
        pump.finish_epoch(&mut actual);
        reference.finish_epoch(&mut expected);
        same(&actual, &expected);
        let current = pump.clock.stem_playback.table.get(0);
        if replace {
            assert!(matches!(current,StemTrackSource::Ready(d) if Arc::ptr_eq(&d,&data)));
        } else {
            assert!(matches!(
                current,
                StemTrackSource::Original(StemOriginalReason::Failed)
            ));
        }
    }
}

#[test]
fn stem_1406_pump_output_rates() {
    let data = data();
    for rate in [44_100, 96_000] {
        let output = compare(
            rate,
            &data,
            &[(1.0, true, [1.0; 4])],
            0.5,
            rate as usize / 2,
            1,
            true,
        );
        let target = (0..rate as usize / 2)
            .flat_map(|i| {
                let t = 0.5 + i as f64 / rate as f64;
                (0..4)
                    .map(|part| test_support::tone(part, t))
                    .fold([0.0; 2], |a, b| [a[0] + b[0], a[1] + b[1]])
            })
            .collect::<Vec<_>>();
        // Check sample position using the strongest cross-correlation of +/- 2 frames.
        let mut actual = Vec::new();
        for chunk in &output {
            let first = ((chunk.audible_pts_secs - 0.5) * rate as f64).round() as isize;
            for (offset, pair) in chunk.samples.chunks_exact(2).enumerate() {
                let frame = first + offset as isize;
                if frame >= 0 && (frame as usize) * 2 < target.len() {
                    assert_eq!(actual.len(), frame as usize * 2);
                    actual.extend_from_slice(pair);
                }
            }
        }
        assert_eq!(actual.len(), target.len());
        let lag = (-2isize..=2)
            .max_by(|&a, &b| {
                let score = |lag: isize| {
                    (2..(actual.len().min(target.len()) / 2 - 2))
                        .map(|i| {
                            f64::from(actual[(i.checked_add_signed(lag).unwrap()) * 2])
                                * f64::from(target[i * 2])
                        })
                        .sum::<f64>()
                };
                score(a).total_cmp(&score(b))
            })
            .unwrap();
        assert!(lag.abs() <= 1);
    }
}

#[derive(Clone, Copy)]
struct LoadCondition {
    speed: f64,
    rate: u32,
    ab_seconds: Option<f64>,
    enabled: bool,
    effects: bool,
}

fn real_chain(
    rate: u32,
    vst: Option<&str>,
    sound: Option<&str>,
    directory: &std::path::Path,
) -> Option<AudioDspChain> {
    use crate::video::dsp::DspBridge;
    if vst.is_none() && sound.is_none() {
        return None;
    }
    let mut chain = tests::test_chain(Arc::default());
    let load = |bridge: &Arc<DspBridge>, path: &str| {
        bridge.enable().unwrap();
        bridge
            .add_plugin(path, rate, 2048, false, true, None, None, None)
            .unwrap();
        assert!(bridge.active_slot_count() > 0);
        bridge.reset_plugins_sync();
    };
    if let Some(path) = vst {
        // Kept apart from the profile of the installed mIV Sound, which may stand in here.
        let bridge = DspBridge::new_for_miv_sound(directory.join("user"));
        load(&bridge, path);
        chain.user = Some(bridge);
    }
    if let Some(path) = sound {
        let bridge = DspBridge::new_for_miv_sound(directory.join("sound"));
        load(&bridge, path);
        chain.effetune.publish_audio_for_test(1, bridge);
    }
    Some(chain)
}

fn buffered_seconds(buffer: &Arc<Mutex<AudioBuffer>>) -> f64 {
    let buf = buffer.lock().unwrap();
    buf.processed.iter().map(|c| c.duration_secs).sum::<f64>() + remaining_first_chunk_secs(&buf)
}

// Each callback is scheduled against an absolute deadline. If a callback runs
// late, the following callbacks execute immediately until caught up.
fn run_load(
    condition: LoadCondition,
    seconds: u64,
    data: &Arc<StemData>,
    chain: Option<AudioDspChain>,
) -> serde_json::Value {
    let times = Arc::new(Mutex::new(Vec::<(Duration, u64)>::new()));
    let observed = times.clone();
    let enabled = condition.enabled;
    let pump = Pump::new(
        condition.rate,
        enabled,
        false,
        Box::new(move |point| {
            if let EffectsPumpTestPoint::StemMixed { elapsed, serial } = point {
                if enabled {
                    observed.lock().unwrap().push((elapsed, serial));
                }
            }
        }),
        chain.clone(),
    );
    pump.source(0, ready(data));
    pump.clock.set_playback_speed(condition.speed);
    pump.clock.set_playing(false);
    pump.state.store(state_code::BUFFERING, Ordering::Release);
    let (command, request) = bounded::<(u64, f64)>(1);
    let (first, first_received) = bounded::<u64>(1);
    let stopped = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let producer = scope.spawn(|| {
            while !stopped.load(Ordering::Acquire) {
                let Ok((serial, start)) = request.recv_timeout(Duration::from_millis(10)) else {
                    continue;
                };
                let mut offset = 0usize;
                while !stopped.load(Ordering::Acquire) && pump.clock.current_seek_serial() == serial
                {
                    let pts = start + offset as f64 / condition.rate as f64;
                    let samples = raw(condition.rate, pts, BLOCK);
                    let duration_secs = BLOCK as f64 / condition.rate as f64;
                    let (speed, epoch) = pump.clock.audio_tx_accounting_snapshot();
                    let queued_wall_secs = duration_secs / speed;
                    let frame = AudioFrame {
                        samples,
                        pts_secs: pts,
                        stream_index: 0,
                        seek_serial: serial,
                        duration_secs,
                        queued_wall_secs,
                        audio_tx_accounting_epoch: epoch,
                        seek_target_secs: Some(start),
                    };
                    pump.clock
                        .add_audio_tx_queued_secs_for_epoch(queued_wall_secs, epoch);
                    match pump.tx.send_timeout(frame, Duration::from_millis(10)) {
                        Ok(()) => {
                            if offset == 0 {
                                first.send_timeout(serial, TIMEOUT).unwrap();
                            }
                            offset += BLOCK;
                        }
                        Err(error) => {
                            pump.clock
                                .add_audio_tx_queued_secs_for_epoch(-queued_wall_secs, epoch);
                            if matches!(error, crossbeam_channel::SendTimeoutError::Disconnected(_))
                            {
                                return;
                            }
                        }
                    }
                }
            }
        });
        let callback=scope.spawn(|| {
            let start_pts=0.5;
            command.send((0,start_pts)).unwrap();
            assert_eq!(first_received.recv_timeout(TIMEOUT).unwrap(),0);
            let mut pending_seek: Option<Instant>=None;
            let mut waits=Vec::<Duration>::new();
            let mut min_buffer=f64::INFINITY;
            let mut actual_samples=0u64;
            let mut callback_samples=0u64;
            let mut underrun_calls=0u64;
            let mut segment_frames=0u64;
            let mut out=vec![0.0;condition.rate as usize/100*2];
            let period=Duration::from_millis(10);
            // Start the measurement after initial preroll so the requested
            // duration includes real playback (but subsequent seek waits count).
            wait(|| buffered_seconds(&pump.buffer)>=0.10);
            pump.clock.set_playing(true);
            pump.state.store(state_code::PLAYING,Ordering::Release);
            let started=Instant::now();
            for tick in 0..seconds*100 {
                let scheduled=started+period.mul_f64((tick+1) as f64);
                if let Some(delay)=scheduled.checked_duration_since(Instant::now()) {
                    std::thread::sleep(delay);
                }
                if pending_seek.is_some() && buffered_seconds(&pump.buffer)>=0.10 {
                    pump.clock.set_playing(true);
                    pump.state.store(state_code::PLAYING,Ordering::Release);
                }
                if pump.state.load(Ordering::Acquire)==state_code::PLAYING {
                    min_buffer=min_buffer.min(buffered_seconds(&pump.buffer));
                }
                let before=pump.diag.output_frames_total.load(Ordering::Acquire);
                let silence=pump.diag.audio_silence_samples_total.load(Ordering::Acquire);
                let playing=pump.state.load(Ordering::Acquire)==state_code::PLAYING;
                fill_output(&mut out,&pump.buffer,&pump.clock,&pump.state,&pump.diag,Some(Instant::now()));
                let consumed=pump.diag.output_frames_total.load(Ordering::Acquire)-before;
                callback_samples+=out.len() as u64;
                actual_samples+=consumed*2;
                segment_frames+=consumed;
                if playing && pump.diag.audio_silence_samples_total.load(Ordering::Acquire)>silence {
                    underrun_calls+=1;
                }
                if consumed>0 {
                    if let Some(when)=pending_seek.take() {
                        waits.push(Instant::now().duration_since(when));
                    }
                }
                if pending_seek.is_none() && condition.ab_seconds.is_some_and(|ab|
                    segment_frames as f64/condition.rate as f64*condition.speed>=ab) {
                    let when=Instant::now();
                    pump.begin_seek(start_pts);
                    let serial=pump.clock.current_seek_serial();
                    command.send_timeout((serial,start_pts),TIMEOUT).unwrap();
                    assert_eq!(first_received.recv_timeout(TIMEOUT).unwrap(),serial);
                    pump.clock.notify_seek_completed(start_pts);
                    pending_seek=Some(when);
                    segment_frames=0;
                }
            }
            let ms=|d:Duration| d.as_secs_f64()*1000.0;
            let seek_mean=if waits.is_empty(){0.0}else{waits.iter().map(|d|ms(*d)).sum::<f64>()/waits.len() as f64};
            serde_json::json!({
                "sample_rate":condition.rate,"ab_seconds":condition.ab_seconds,
                "effects":condition.effects,"enabled":condition.enabled,
                "minimum_buffer_ms":if min_buffer.is_finite(){min_buffer*1000.0}else{0.0},
                "underrun_callbacks":underrun_calls,
                "underrun_events":pump.diag.audio_underrun_begin_seq.load(Ordering::Acquire),
                "underrun_ms":pump.diag.audio_silence_samples_total.load(Ordering::Acquire) as f64/(2.0*condition.rate as f64)*1000.0,
                "seek_count":waits.len(),"seek_mean_ms":seek_mean,
                "seek_max_ms":waits.iter().copied().max().map(ms).unwrap_or(0.0),
                "callback_samples":callback_samples,"consumed_samples":actual_samples,
            })
        });
        let result = callback.join();
        stopped.store(true, Ordering::Release);
        producer.join().unwrap();
        result.unwrap()
    });
    drop(pump);
    if let Some(chain) = chain {
        if let Some(bridge) = chain.user {
            bridge.disable();
        }
        if let Some((_, bridge)) = chain.effetune.snapshot() {
            bridge.disable();
        }
    }
    let times = times.lock().unwrap();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let mut sorted = times.iter().map(|(d, _)| *d).collect::<Vec<_>>();
    sorted.sort_unstable();
    let worst = times.iter().enumerate().max_by_key(|(_, v)| v.0);
    let mut result = result;
    result["mix_blocks"] = serde_json::json!(times.len());
    result["mix_mean_ms"] = serde_json::json!(if sorted.is_empty() {
        0.0
    } else {
        sorted.iter().map(|d| ms(*d)).sum::<f64>() / sorted.len() as f64
    });
    result["mix_p99_ms"] = serde_json::json!(if sorted.is_empty() {
        0.0
    } else {
        ms(sorted[(sorted.len() * 99).div_ceil(100) - 1])
    });
    result["mix_max_ms"] = serde_json::json!(worst.map(|(_, v)| ms(v.0)).unwrap_or(0.0));
    result["mix_max_block"] = serde_json::json!(worst.map(|(i, _)| i + 1));
    result["mix_max_post_seek"] =
        serde_json::json!(worst.is_some_and(|(i, v)| i > 0 && v.1 != times[i - 1].1));
    result
}

#[test]
fn stem_1406_pump_load_json_smoke() {
    let data = test_support::data(StemMode::Four, 44_100 * 8, 0.0);
    for enabled in [false, true] {
        let rate = 44_100;
        let report = run_load(
            LoadCondition {
                speed: 1.0,
                rate,
                ab_seconds: Some(0.25),
                enabled,
                effects: false,
            },
            1,
            &data,
            None,
        );
        for key in [
            "sample_rate",
            "ab_seconds",
            "effects",
            "enabled",
            "minimum_buffer_ms",
            "underrun_callbacks",
            "underrun_events",
            "underrun_ms",
            "seek_count",
            "seek_mean_ms",
            "seek_max_ms",
            "callback_samples",
            "consumed_samples",
            "mix_blocks",
            "mix_mean_ms",
            "mix_p99_ms",
            "mix_max_ms",
            "mix_max_block",
            "mix_max_post_seek",
        ] {
            assert!(report.get(key).is_some(), "{key}");
        }
        assert_eq!(
            report["callback_samples"].as_u64(),
            Some(u64::from(rate) * 2)
        );
        let consumed = report["consumed_samples"].as_u64().unwrap();
        assert_eq!(consumed % 2, 0);
        assert!(consumed > 0 && consumed <= u64::from(rate) * 2);
    }
}

#[test]
#[ignore = "sub-PC real-time headless load measurement; set MIV_STEM_OUT"]
fn stem_1406_pump_load() {
    let output =
        std::env::var_os("MIV_STEM_OUT").expect("MIV_STEM_OUT must name the output JSON file");
    let seconds = std::env::var("MIV_STEM_SECS")
        .ok()
        .map(|s| s.parse::<u64>().expect("MIV_STEM_SECS integer"))
        .unwrap_or(20);
    assert!(seconds > 0);
    let vst = std::env::var("MIV_STEM_VST3").ok();
    let sound = std::env::var("MIV_STEM_SOUND").ok();
    let profile = crate::data_dir::TestDataDirGuard::new();
    let data = test_support::data(StemMode::Four, 44_100 * (seconds as usize * 4 + 10), 0.0);
    let mut reports = Vec::new();
    // A full dry matrix, plus the full effects matrix when either path was provided.
    for effects in [false, true] {
        if effects && vst.is_none() && sound.is_none() {
            continue;
        }
        for speed in [0.5, 0.75, 1.0, 4.0] {
            for rate in [48_000, 44_100] {
                for ab_seconds in [None, Some(0.25), Some(0.5), Some(4.0)] {
                    for enabled in [false, true] {
                        let chain = if effects {
                            real_chain(rate, vst.as_deref(), sound.as_deref(), profile.path())
                        } else {
                            None
                        };
                        let mut report = run_load(
                            LoadCondition {
                                speed,
                                rate,
                                ab_seconds,
                                enabled,
                                effects,
                            },
                            seconds,
                            &data,
                            chain,
                        );
                        report["speed"] = serde_json::json!(speed);
                        reports.push(report);
                        // After every condition, so that a stopped run still leaves its rows.
                        std::fs::write(&output, serde_json::to_vec_pretty(&reports).unwrap())
                            .unwrap();
                    }
                }
            }
        }
    }
}
