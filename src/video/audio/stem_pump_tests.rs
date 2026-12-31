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
        let levels = Arc::new(StemMixLevels::default());
        levels.set(enabled, [1.0; 4]);
        Self::with_levels(rate, levels, norm, hook, chain)
    }

    fn with_levels(
        rate: u32,
        levels: Arc<StemMixLevels>,
        norm: bool,
        hook: Hook,
        chain: Option<AudioDspChain>,
    ) -> Self {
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
        Self::with_clock_and_state(rate, clock, state, hook, chain)
    }

    fn with_clock_and_state(
        rate: u32,
        clock: Arc<AvClock>,
        state: Arc<AtomicU8>,
        hook: Hook,
        chain: Option<AudioDspChain>,
    ) -> Self {
        use crate::video::dsp::coordinator::DspOwner;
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
                .any(|e| matches!(e, EngineEvent::Audio(AudioEvent::BufferReady { epoch, .. }) if epoch == self.clock.current_seek_serial()))
        );
    }
    fn wait_ready(&self) -> AudioEvent {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let event = self.events.recv_deadline(deadline).expect("BufferReady");
            if let EngineEvent::Audio(ready @ AudioEvent::BufferReady { epoch, .. }) = event
                && epoch == self.clock.current_seek_serial()
            {
                return ready;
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
    let settings = StemMixLevels::default();
    settings.set(enabled, gains);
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
                levels: settings.snapshot(),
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
    assert!(matches!(
        first.stem_playback.decide(0, StemBlock::from_source),
        StemDecision::Proceed(StemBlock {
            source: StemBlockSource::Mix(_),
            ..
        })
    ));
    assert!(matches!(
        second.stem_playback.decide(0, |_, _| ()),
        StemDecision::Wait
    ));
    levels.set(false, [0.5; 4]);
    for clock in [&first, &second] {
        assert!(matches!(
            clock.stem_playback.decide(0, StemBlock::from_source),
            StemDecision::Proceed(StemBlock {
                source: StemBlockSource::Original,
                ..
            })
        ));
        for gain in clock.stem_playback.levels.snapshot().gains {
            assert!((gain - 0.5).abs() <= 1.0 / 32767.0);
        }
    }
}

#[test]
fn stem_1406_pump_first_snapshot_during_gain_publication() {
    let data = data();
    for lookup in [true, false] {
        let levels = Arc::new(StemMixLevels::default());
        levels.set(true, [0.0; 4]);
        std::thread::scope(|scope| {
            let (stop, stop_rx) = bounded::<()>(1);
            let (started, running) = bounded(1);
            let updates = Arc::new(AtomicU64::new(0));
            let count = updates.clone();
            let writer_levels = levels.clone();
            let writer = scope.spawn(move || {
                let mut first = true;
                while matches!(
                    stop_rx.try_recv(),
                    Err(crossbeam_channel::TryRecvError::Empty)
                ) {
                    let n = count.fetch_add(1, Ordering::Relaxed);
                    // For Ready, both values encode as exactly zero. The producer
                    // still publishes while the first pump snapshot is taken.
                    let gain = if n % 2 == 0 {
                        0.0
                    } else if lookup {
                        0.75
                    } else {
                        0.25 / 32767.0
                    };
                    writer_levels.set(true, [gain; 4]);
                    if first {
                        started.send(()).unwrap();
                        first = false;
                    }
                    std::thread::yield_now();
                }
            });
            running.recv_timeout(TIMEOUT).unwrap();
            for _ in 0..8 {
                let before = updates.load(Ordering::Relaxed);
                let pump = Pump::with_levels(RATE, levels.clone(), false, Box::new(|_| {}), None);
                if lookup {
                    pump.state.store(state_code::BUFFERING, Ordering::Release);
                    pump.send(0.0, 0, vec![0.25; BLOCK * 2]);
                    pump.wait_pending(1);
                    assert!(pump.buffer.lock().unwrap().processed.is_empty());
                    pump.assert_no_ready();
                } else {
                    pump.source(0, ready(&data));
                    let mut output = Vec::new();
                    pump.step(0.0, 0, vec![0.25; BLOCK * 2], &mut output);
                    pump.finish_epoch(&mut output);
                    assert!(!output.is_empty());
                    assert!(pcm(&output).into_iter().all(|sample| sample == 0.0));
                }
                wait(|| updates.load(Ordering::Relaxed) > before);
            }
            drop(stop);
            writer.join().unwrap();
        });
    }
}

#[test]
fn stem_1406_pump_demux_eof_before_audio_decode() {
    let data = data();
    for enabled in [true, false] {
        let pump = Pump::plain(RATE, enabled);
        pump.state.store(state_code::BUFFERING, Ordering::Release);
        // No AudioFrame has arrived yet, and the decoder has not finished.
        pump.clock.notify_demux_exhausted();
        pump.wait_pending(0);
        if !enabled {
            pump.wait_ready();
            continue;
        }
        pump.assert_no_ready();
        pump.send(0.0, 0, vec![0.25; BLOCK * 2]);
        pump.clock.note_audio_decoded_eos(0);
        pump.wait_pending(1);
        pump.assert_no_ready();
        pump.source(0, ready(&data));
        pump.wait_ready();
        let mut output = Vec::new();
        pump.finish_epoch(&mut output);
        assert!(!output.is_empty());
    }

    // Empty audio, both at open and at a fresh seek generation.
    let pump = Pump::plain(RATE, true);
    for serial in 0..=1 {
        if serial != 0 {
            pump.begin_seek(1.0);
            pump.complete_seek(1.0);
        }
        pump.state.store(state_code::BUFFERING, Ordering::Release);
        pump.clock.notify_demux_exhausted();
        pump.wait_pending(0);
        pump.assert_no_ready();
        pump.clock.note_audio_decoded_eos(serial);
        pump.wait_ready();
        assert!(pump.buffer.lock().unwrap().processed.is_empty());
        pump.state.store(state_code::PLAYING, Ordering::Release);
        pump.events.try_iter().for_each(drop);
    }
}

#[test]
fn stem_1406_gate_paused_play_keeps_original_preroll_and_outputs_silence() {
    use crate::video::engine::{
        actor::{EngineActor, OpenOptions, TransportCommand},
        state::DecoderEvent,
    };
    let levels = Arc::new(StemMixLevels::default());
    levels.set(true, [1.0; 4]);
    let clock = Arc::new(AvClock::new_with_audio_levels(
        1.0,
        Arc::new(AtomicU64::new(0)),
        false,
        1.0,
        Default::default(),
        levels,
    ));
    clock.notify_audio_active();
    let mut actor = EngineActor::new(
        OpenOptions {
            autoplay: true,
            ..Default::default()
        },
        clock.seek_serial_for_test(),
        clock.clone(),
    );
    let pump = Pump::with_clock_and_state(
        RATE,
        clock,
        actor.published_state_handle(),
        Box::new(|_| {}),
        None,
    );
    assert!(Arc::ptr_eq(&pump.state, &actor.published_state_handle()));
    pump.source(0, StemTrackSource::Original(StemOriginalReason::Unprepared));
    assert!(
        pump.clock
            .audio_track_selection
            .set(Arc::new(
                crate::video::audio_track_selection::AudioTrackSelection::new(0)
            ))
            .is_ok()
    );
    actor.begin_loading();
    actor.handle_decoder_event(DecoderEvent::InfoReceived {
        epoch: 0,
        duration_secs: 30.0,
        has_audio: true,
        has_video: true,
    });
    for i in 0..8 {
        pump.send(4.0 + i as f64 * 0.1, 0, vec![0.25; 9600]);
    }
    actor.handle_audio_event(pump.wait_ready());
    assert_eq!(actor.published_state_code(), state_code::BUFFERING);
    actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch: 0, pts: 4.0 });
    assert_eq!(actor.published_state_code(), state_code::BUFFERING);
    let mut output = vec![1.0; BLOCK * 2];
    let (samples, offset) = {
        let buffer = pump.buffer.lock().unwrap();
        (
            buffer.processed.front().unwrap().samples.clone(),
            buffer.drain_offset_in_first,
        )
    };
    fill_output(
        &mut output,
        &pump.buffer,
        &pump.clock,
        &pump.state,
        &pump.diag,
        None,
    );
    assert!(output.iter().all(|&sample| sample == 0.0));
    actor.apply_command(TransportCommand::Pause);
    assert_eq!(actor.published_state_code(), state_code::PAUSED);
    let position = pump.clock.now_secs();
    actor.apply_command(TransportCommand::Play);
    assert_eq!(actor.published_state_code(), state_code::PAUSED);
    assert!(actor.autoplay_intent());
    assert_eq!(pump.clock.now_secs(), position);
    assert_eq!(actor.current_seek_epoch(), 0);
    assert!(pump.clock.take_seek_request().is_none());
    output.fill(1.0);
    fill_output(
        &mut output,
        &pump.buffer,
        &pump.clock,
        &pump.state,
        &pump.diag,
        None,
    );
    assert!(output.iter().all(|&sample| sample == 0.0));
    {
        let buffer = pump.buffer.lock().unwrap();
        assert_eq!(buffer.pump_seek_serial, 0);
        assert_eq!(buffer.processed.front().unwrap().samples, samples);
        assert_eq!(buffer.drain_offset_in_first, offset);
    }
    pump.source(0, StemTrackSource::Original(StemOriginalReason::Cancelled));
    actor.recheck_stem_playback_readiness();
    assert_eq!(actor.published_state_code(), state_code::PLAYING);
    assert_eq!(actor.clock().anchor().pts_secs, position);
    let anchor = actor.clock().anchor();
    actor.recheck_stem_playback_readiness();
    assert_eq!(actor.clock().anchor().wall_at_anchor, anchor.wall_at_anchor);
    fill_output(
        &mut output,
        &pump.buffer,
        &pump.clock,
        &pump.state,
        &pump.diag,
        None,
    );
    assert!(output.iter().any(|&sample| sample != 0.0));
}

#[test]
fn stem_1406_prep_ready_publication_keeps_old_preroll_silent_until_new_seek() {
    use crate::video::engine::{
        actor::{EngineActor, OpenOptions, TransportCommand},
        state::DecoderEvent,
    };
    let data = data();
    for was_playing in [false, true] {
        let levels = Arc::new(StemMixLevels::default());
        let clock = Arc::new(AvClock::new_with_audio_levels(
            1.0,
            Arc::new(AtomicU64::new(0)),
            false,
            1.0,
            Default::default(),
            levels,
        ));
        clock.notify_audio_active();
        assert!(
            clock
                .audio_track_selection
                .set(Arc::new(
                    crate::video::audio_track_selection::AudioTrackSelection::new(0)
                ))
                .is_ok()
        );
        let mut actor = EngineActor::new(
            OpenOptions {
                autoplay: was_playing,
                ..Default::default()
            },
            clock.seek_serial_for_test(),
            clock.clone(),
        );
        let pump = Pump::with_clock_and_state(
            RATE,
            clock,
            actor.published_state_handle(),
            Box::new(|_| {}),
            None,
        );
        actor.begin_loading();
        actor.handle_decoder_event(DecoderEvent::InfoReceived {
            epoch: 0,
            duration_secs: 30.0,
            has_audio: true,
            has_video: true,
        });
        actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch: 0, pts: 0.0 });
        for i in 0..8 {
            pump.send(i as f64 * 0.1, 0, vec![0.25; 9600]);
        }
        actor.handle_audio_event(pump.wait_ready());
        assert_eq!(
            actor.published_state_code(),
            if was_playing {
                state_code::PLAYING
            } else {
                state_code::PAUSED
            }
        );
        assert!(
            pump.buffer
                .lock()
                .unwrap()
                .processed
                .front()
                .unwrap()
                .samples
                .iter()
                .any(|&s| s != 0.0)
        );
        pump.clock.set_audio_preroll_suspended(true);
        pump.source(0, StemTrackSource::Lookup(None));
        pump.levels(true, [0.0; 4]);
        actor.apply_command(TransportCommand::SeekAbsolute { target_secs: 0.0 });
        let epoch = actor.current_seek_epoch();
        pump.clock.set_audio_preroll_suspended(false);
        actor.handle_decoder_event(DecoderEvent::SeekCompleted {
            epoch,
            actual_pts: 0.0,
        });
        actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch, pts: 0.0 });
        pump.send(0.0, 0, vec![0.25; 9600]);
        wait(|| pump.buffer.lock().unwrap().pump_seek_serial == epoch);
        pump.wait_pending(1);
        assert!(pump.buffer.lock().unwrap().processed.is_empty());
        pump.source(0, StemTrackSource::Original(StemOriginalReason::Unprepared));
        actor.recheck_stem_playback_readiness();
        for i in 1..8 {
            pump.send(i as f64 * 0.1, 0, vec![0.25; 9600]);
        }
        actor.handle_audio_event(pump.wait_ready());
        if !was_playing {
            actor.apply_command(TransportCommand::Play);
        }
        assert_ne!(actor.published_state_code(), state_code::PLAYING);
        pump.clock.set_audio_preroll_suspended(true);
        actor.apply_command(TransportCommand::Pause);
        pump.source(0, ready(&data));
        let mut output = vec![1.0; BLOCK * 2];
        fill_output(
            &mut output,
            &pump.buffer,
            &pump.clock,
            &pump.state,
            &pump.diag,
            None,
        );
        assert!(output.iter().all(|&sample| sample == 0.0));
        assert_eq!(actor.current_seek_epoch(), epoch);
        actor.apply_command(TransportCommand::SeekAbsolute { target_secs: 0.0 });
        actor.apply_command(TransportCommand::Play);
        let epoch = actor.current_seek_epoch();
        pump.clock.set_audio_preroll_suspended(false);
        actor.handle_decoder_event(DecoderEvent::SeekCompleted {
            epoch,
            actual_pts: 0.0,
        });
        actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch, pts: 0.0 });
        for i in 0..8 {
            pump.send(i as f64 * 0.1, 0, vec![0.25; 9600]);
        }
        actor.handle_audio_event(pump.wait_ready());
        assert_eq!(actor.published_state_code(), state_code::PLAYING);
        assert!(
            pump.buffer
                .lock()
                .unwrap()
                .processed
                .front()
                .unwrap()
                .samples
                .iter()
                .all(|&s| s == 0.0)
        );
        output.fill(1.0);
        fill_output(
            &mut output,
            &pump.buffer,
            &pump.clock,
            &pump.state,
            &pump.diag,
            None,
        );
        assert!(output.iter().all(|&sample| sample == 0.0));
    }
}

#[test]
fn stem_1406_gate_shared_actor_pump_lookup_waits_for_audio_after_picture() {
    use crate::video::engine::{
        actor::{EngineActor, OpenOptions},
        state::DecoderEvent,
    };
    let levels = Arc::new(StemMixLevels::default());
    levels.set(true, [1.0; 4]);
    let clock = Arc::new(AvClock::new_with_audio_levels(
        1.0,
        Arc::new(AtomicU64::new(0)),
        false,
        1.0,
        Default::default(),
        levels,
    ));
    clock.notify_audio_active();
    let mut actor = EngineActor::new(
        OpenOptions {
            autoplay: true,
            ..Default::default()
        },
        clock.seek_serial_for_test(),
        clock.clone(),
    );
    assert!(
        clock
            .audio_track_selection
            .set(Arc::new(
                crate::video::audio_track_selection::AudioTrackSelection::new(0)
            ))
            .is_ok()
    );
    let pump = Pump::with_clock_and_state(
        RATE,
        clock,
        actor.published_state_handle(),
        Box::new(|_| {}),
        None,
    );
    actor.begin_loading();
    actor.handle_decoder_event(DecoderEvent::InfoReceived {
        epoch: 0,
        duration_secs: 30.0,
        has_audio: true,
        has_video: true,
    });
    actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch: 0, pts: 0.0 });
    pump.send(0.0, 0, vec![0.25; 9600]);
    pump.wait_pending(1);
    pump.assert_no_ready();
    assert_eq!(actor.published_state_code(), state_code::BUFFERING);
    assert!(pump.buffer.lock().unwrap().processed.is_empty());
    pump.source(0, StemTrackSource::Original(StemOriginalReason::Cancelled));
    actor.recheck_stem_playback_readiness();
    assert_eq!(actor.published_state_code(), state_code::BUFFERING);
    for i in 1..8 {
        pump.send(i as f64 * 0.1, 0, vec![0.25; 9600]);
    }
    actor.handle_audio_event(pump.wait_ready());
    assert_eq!(actor.published_state_code(), state_code::PLAYING);
    assert_eq!(actor.current_seek_epoch(), 0);
}

#[test]
fn stem_1406_pump_muted_all_samples_after_open_seek_ab_and_lookup() {
    let data = data();
    for speed in [1.0, 0.75] {
        let live = Pump::plain(RATE, true);
        let dry = Pump::plain(RATE, false);
        live.levels(true, [0.0; 4]);
        live.source(0, ready(&data));
        for pump in [&live, &dry] {
            pump.clock.set_playback_speed(speed);
        }

        // Open, a precise seek, twenty A-B returns, and a Lookup resolution.
        for round in 0..=22 {
            let start = if round == 0 { 0.0 } else { 0.5 };
            if round != 0 {
                for pump in [&live, &dry] {
                    pump.begin_seek(start);
                    pump.complete_seek(start);
                }
            }
            if round == 22 {
                live.source(0, StemTrackSource::Lookup(None));
            }
            let mut actual = Vec::new();
            let mut baseline = Vec::new();
            for offset in (0..RATE as usize / 4).step_by(BLOCK) {
                let pts = start + offset as f64 / RATE as f64;
                let samples = vec![0.25; 2 * BLOCK.min(RATE as usize / 4 - offset)];
                dry.step(pts, 0, samples.clone(), &mut baseline);
                if round == 22 && offset == 0 {
                    let before = live.blocks.load(Ordering::Acquire);
                    live.send(pts, 0, samples);
                    live.wait_pending(1);
                    assert!(live.buffer.lock().unwrap().processed.is_empty());
                    live.source(0, ready(&data));
                    wait(|| {
                        live.drain(&mut actual);
                        live.blocks.load(Ordering::Acquire) > before
                    });
                    live.drain(&mut actual);
                } else {
                    live.step(pts, 0, samples, &mut actual);
                }
            }
            if round == 0 || round == 22 {
                live.finish_epoch(&mut actual);
                dry.finish_epoch(&mut baseline);
            }
            assert!(!actual.is_empty(), "round {round}, speed {speed}");
            assert_eq!(metadata(&actual), metadata(&baseline));
            assert!(pcm(&baseline).into_iter().any(|sample| sample != 0.0));
            assert!(
                pcm(&actual).into_iter().all(|sample| sample == 0.0),
                "nonzero sample at round {round}, speed {speed}"
            );
            live.events.try_iter().for_each(drop);
            dry.events.try_iter().for_each(drop);
        }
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
) -> Result<Option<AudioDspChain>, &'static str> {
    use crate::video::dsp::DspBridge;
    if vst.is_none() && sound.is_none() {
        return Ok(None);
    }
    let mut chain = tests::test_chain(Arc::default());
    let load = |bridge: &Arc<DspBridge>, path: &str, stage: &'static str| {
        bridge.enable().map_err(|_| stage)?;
        bridge
            .add_plugin(path, rate, 2048, false, true, None, None, None)
            .map_err(|_| stage)?;
        if bridge.active_slot_count() == 0 {
            return Err(stage);
        }
        bridge.reset_plugins_sync();
        Ok(())
    };
    if let Some(path) = vst {
        // Kept apart from the profile of the installed mIV Sound, which may stand in here.
        let bridge = DspBridge::new_for_miv_sound(directory.join("user"));
        load(&bridge, path, "user VST3")?;
        chain.user = Some(bridge);
    }
    if let Some(path) = sound {
        let bridge = DspBridge::new_for_miv_sound(directory.join("sound"));
        load(&bridge, path, "mIV Sound")?;
        chain.effetune.publish_audio_for_test(1, bridge);
    }
    Ok(Some(chain))
}

#[derive(Default)]
struct LoadStages {
    total: u64,
    user: u64,
    sound: u64,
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
    let stages = Arc::new(Mutex::new(LoadStages::default()));
    let observed_stages = stages.clone();
    let measuring = Arc::new(AtomicBool::new(true));
    let measuring_hook = measuring.clone();
    let enabled = condition.enabled;
    let mut pump = Pump::new(
        condition.rate,
        enabled,
        false,
        Box::new(move |point| {
            if !measuring_hook.load(Ordering::Acquire) {
                return;
            }
            match point {
                EffectsPumpTestPoint::StemMixed { elapsed, serial } if enabled => {
                    observed.lock().unwrap().push((elapsed, serial));
                }
                EffectsPumpTestPoint::DspStages { user, sound } => {
                    let mut counts = observed_stages.lock().unwrap();
                    counts.total += 1;
                    counts.user += u64::from(user);
                    counts.sound += u64::from(sound);
                }
                _ => {}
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
                                if first.send_timeout(serial, TIMEOUT).is_err() {
                                    return false;
                                }
                            }
                            offset += BLOCK;
                        }
                        Err(error) => {
                            pump.clock
                                .add_audio_tx_queued_secs_for_epoch(-queued_wall_secs, epoch);
                            if matches!(error, crossbeam_channel::SendTimeoutError::Disconnected(_))
                            {
                                return stopped.load(Ordering::Acquire);
                            }
                        }
                    }
                }
            }
            true
        });
        let callback = scope.spawn(|| {
            let start_pts = 0.5;
            let mut producer_ok = command.try_send((0, start_pts)).is_ok();
            let mut pending_ack = Some(0);
            let mut initial_ready = false;
            let mut pending_seek: Option<Instant> = None;
            let mut seeks_requested = 0u64;
            let mut waits = Vec::<Duration>::new();
            let mut minimum: Option<(f64, u64, u64)> = None;
            let mut callbacks_since_seek = 0u64;
            let mut actual_samples = 0u64;
            let mut callback_samples = 0u64;
            let mut underrun_calls = 0u64;
            let mut segment_frames = 0u64;
            let mut out = vec![0.0; condition.rate as usize / 100 * 2];
            let period = Duration::from_millis(10);
            let mut lateness_sum = Duration::ZERO;
            let mut lateness_max = Duration::ZERO;
            let mut pump_stopped = false;

            // Initial preroll and every subsequent seek use the real event.
            // Include initial buffering in the wall-time measurement.
            let started = Instant::now();
            for tick in 0..seconds * 100 {
                let scheduled = started + period.mul_f64((tick + 1) as f64);
                if let Some(delay) = scheduled.checked_duration_since(Instant::now()) {
                    std::thread::sleep(delay);
                }
                pump_stopped |= pump.worker.as_ref().is_some_and(|worker| worker.is_finished());

                if let Some(serial) = pending_ack {
                    match first_received.try_recv() {
                        Ok(ack) if ack == serial => {
                            pending_ack = None;
                            if serial != 0 {
                                pump.clock.notify_seek_completed(start_pts);
                                pump.state.store(state_code::BUFFERING, Ordering::Release);
                            }
                        }
                        Ok(_) | Err(crossbeam_channel::TryRecvError::Disconnected) => producer_ok = false,
                        Err(crossbeam_channel::TryRecvError::Empty) => {}
                    }
                }
                let serial = pump.clock.current_seek_serial();
                let ready = pump.events.try_iter().any(|event| matches!(
                    event, EngineEvent::Audio(AudioEvent::BufferReady { epoch, .. }) if epoch == serial
                ));
                if ready && pending_ack.is_none() && pump.state.load(Ordering::Acquire) == state_code::BUFFERING {
                    initial_ready = true;
                    pump.clock.set_playing(true);
                    pump.state.store(state_code::PLAYING, Ordering::Release);
                }

                let playing = pump.state.load(Ordering::Acquire) == state_code::PLAYING;
                let before = pump.diag.output_frames_total.load(Ordering::Acquire);
                let silence = pump.diag.audio_silence_samples_total.load(Ordering::Acquire);
                callbacks_since_seek += 1;
                let callback_start = Instant::now();
                let lateness = callback_start.saturating_duration_since(scheduled);
                lateness_sum += lateness;
                lateness_max = lateness_max.max(lateness);
                if let Ok(mut buffer) = pump.buffer.lock() {
                    fill_output_locked(
                        &mut out, &mut buffer, &pump.clock, &pump.state, &pump.diag,
                        Some(callback_start), serial, Some(callback_start),
                    );
                    if playing {
                        let remaining = (buffer.processed.iter().map(|c| c.duration_secs).sum::<f64>()
                            + remaining_first_chunk_secs(&buffer)).max(0.0);
                        if minimum.is_none_or(|(previous, _, _)| remaining < previous) {
                            minimum = Some((remaining, serial, callbacks_since_seek));
                        }
                    }
                } else {
                    pump_stopped = true;
                    out.fill(0.0);
                }
                let consumed = pump.diag.output_frames_total.load(Ordering::Acquire) - before;
                callback_samples += out.len() as u64;
                actual_samples += consumed * 2;
                segment_frames += consumed;
                if playing && pump.diag.audio_silence_samples_total.load(Ordering::Acquire) > silence {
                    underrun_calls += 1;
                }
                if consumed > 0 {
                    if let Some(when) = pending_seek.take() {
                        waits.push(Instant::now().duration_since(when));
                    }
                }

                if producer_ok && !pump_stopped && playing && pending_seek.is_none()
                    && condition.ab_seconds.is_some_and(|ab| segment_frames as f64 / condition.rate as f64 * condition.speed >= ab)
                {
                    let when = Instant::now();
                    pump.begin_seek(start_pts);
                    pump.state.store(state_code::SEEKING, Ordering::Release);
                    let serial = pump.clock.current_seek_serial();
                    seeks_requested += 1;
                    pending_seek = Some(when);
                    pending_ack = Some(serial);
                    producer_ok = command.try_send((serial, start_pts)).is_ok();
                    segment_frames = 0;
                    callbacks_since_seek = 0;
                }
            }
            measuring.store(false, Ordering::Release);
            pump_stopped |= pump.worker.as_ref().is_some_and(|worker| worker.is_finished());
            let ended = Instant::now();
            let pending_wait = pending_seek.map(|when| ended.duration_since(when));
            let ms = |d: Duration| d.as_secs_f64() * 1000.0;
            let seek_mean = if waits.is_empty() { 0.0 } else {
                waits.iter().map(|d| ms(*d)).sum::<f64>() / waits.len() as f64
            };
            let minimum_seeks = condition.ab_seconds.map_or(0, |ab| {
                (seconds as f64 / (ab / condition.speed + 0.5) / 2.0).ceil().max(1.0) as u64
            });
            let seek_ok = waits.len() as u64 >= minimum_seeks
                && pending_wait.is_none_or(|age| age <= Duration::from_millis(500));
            let valid = initial_ready && actual_samples > 0 && producer_ok && !pump_stopped && seek_ok;

            serde_json::json!({
                "sample_rate": condition.rate, "ab_seconds": condition.ab_seconds,
                "effects": condition.effects, "enabled": condition.enabled,
                "effects_load_failed": serde_json::Value::Null,
                "minimum_buffer_ms": minimum.map(|(secs, _, _)| secs * 1000.0),
                "minimum_buffer_seek_serial": minimum.map(|(_, serial, _)| serial),
                "minimum_buffer_callback_after_seek": minimum.map(|(_, _, callback)| callback),
                "underrun_callbacks": underrun_calls,
                "underrun_events": pump.diag.audio_underrun_begin_seq.load(Ordering::Acquire),
                "underrun_ms": pump.diag.audio_silence_samples_total.load(Ordering::Acquire) as f64
                    / (2.0 * condition.rate as f64) * 1000.0,
                "seek_count": waits.len(),
                "seek_requested": seeks_requested,
                "seek_started": waits.len(),
                "seek_required": minimum_seeks,
                "seek_pending_ms": pending_wait.map(ms),
                "seek_mean_ms": seek_mean,
                "seek_max_ms": waits.iter().copied().max().map(ms).unwrap_or(0.0),
                "callback_samples": callback_samples, "consumed_samples": actual_samples,
                "consumed_seconds": actual_samples as f64 / (2.0 * condition.rate as f64),
                "callback_late_mean_ms": ms(lateness_sum) / (seconds * 100) as f64,
                "callback_late_max_ms": ms(lateness_max),
                "initial_ready": initial_ready,
                "pump_stopped": pump_stopped,
                "producer_ok": producer_ok,
                "valid": valid,
            })
        });
        let result = callback.join();
        stopped.store(true, Ordering::Release);
        let producer_ok = producer.join().unwrap_or(false);
        let mut result = result.unwrap();
        if !producer_ok {
            result["producer_ok"] = serde_json::json!(false);
            result["valid"] = serde_json::json!(false);
        }
        result
    });
    // A failed/stopped pump must invalidate this row, not prevent writing
    // the remaining conditions. Only after observing its state request shutdown.
    let mut result = result;
    let stopped_early = pump
        .worker
        .as_ref()
        .is_some_and(|worker| worker.is_finished());
    pump.cancel.store(true, Ordering::Release);
    let _ = pump.stop.try_send(());
    let panicked = pump
        .worker
        .take()
        .is_some_and(|worker| worker.join().is_err());
    if stopped_early || panicked {
        result["pump_stopped"] = serde_json::json!(true);
        result["valid"] = serde_json::json!(false);
    }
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
    let counts = stages.lock().unwrap();
    result["dsp_blocks"] = serde_json::json!(counts.total);
    result["vst3_blocks"] = serde_json::json!(counts.user);
    result["sound_blocks"] = serde_json::json!(counts.sound);
    if condition.effects
        && (counts.total == 0 || counts.user != counts.total || counts.sound != counts.total)
    {
        result["valid"] = serde_json::json!(false);
    }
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
            "effects_load_failed",
            "enabled",
            "minimum_buffer_ms",
            "minimum_buffer_seek_serial",
            "minimum_buffer_callback_after_seek",
            "underrun_callbacks",
            "underrun_events",
            "underrun_ms",
            "seek_count",
            "seek_requested",
            "seek_started",
            "seek_required",
            "seek_pending_ms",
            "seek_mean_ms",
            "seek_max_ms",
            "callback_samples",
            "consumed_samples",
            "consumed_seconds",
            "callback_late_mean_ms",
            "callback_late_max_ms",
            "initial_ready",
            "pump_stopped",
            "producer_ok",
            "dsp_blocks",
            "vst3_blocks",
            "sound_blocks",
            "valid",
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
        assert!(consumed <= u64::from(rate) * 2);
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
                        let (chain, load_failed) = if effects {
                            match real_chain(rate, vst.as_deref(), sound.as_deref(), profile.path())
                            {
                                Ok(chain) => (chain, None),
                                Err(stage) => (None, Some(stage)),
                            }
                        } else {
                            (None, None)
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
                        report["effects_load_failed"] = serde_json::json!(load_failed);
                        if load_failed.is_some() {
                            report["valid"] = serde_json::json!(false);
                        }
                        reports.push(report);
                        // After every condition, so that a stopped run still leaves its rows.
                        std::fs::write(&output, serde_json::to_vec_pretty(&reports).unwrap())
                            .unwrap();
                    }
                }
            }
        }
    }
    let invalid = reports
        .iter()
        .filter(|report| report["valid"].as_bool() != Some(true))
        .collect::<Vec<_>>();
    assert!(
        invalid.is_empty(),
        "invalid load conditions: {}",
        serde_json::to_string_pretty(&invalid).unwrap()
    );
}
