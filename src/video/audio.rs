//! 動画再生用の音声出力 (cpal 共有 / WASAPI 排他)。
//!
//! [`super::decoder`] が送ってくる [`super::decoder::AudioFrame`] (interleaved stereo f32)
//! を受け、`cpal` の出力ストリームに流す。AV 同期のため、コールバックで「直近に
//! 出力したサンプルの PTS」を [`super::clock::AvClock::set_audio_pts`] で報告する。
//!
//! ## アーキテクチャ
//! - 別スレッド (`audio-pump`) が `audio_rx` から AudioFrame を取り出し、共有
//!   ring buffer に push する (バッファ目安 ~100ms 分)。
//! - `cpal` の出力ストリーム (= `cpal` 内部の RT スレッド) が ring buffer から pop して
//!   出力バッファに書き込む。バッファ枯渇時は無音で埋める。
//!
//! ## 注意
//! cpal 0.18.2 の WASAPI stream は Send + Sync。機器を開いた時点の endpoint に固定する。
//! [`AudioOutput`] が drop されたら自動で停止する。

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender, bounded};

use super::audio_diagnostics::AudioDiagnostics;
use super::audio_stretch::{StretchedAudio, TimeStretcher};
use super::clock::{AvClock, SEEK_TARGET_TOLERANCE_SECS};
use super::decoder::AudioFrame;
use super::engine::actor::state_code;
use super::normalize_boost::{BoostBlock, NormalizeBoost};

const MAX_STALE_AUDIO_DRAIN_PER_TICK: usize = 256;
pub(crate) const READY_THRESHOLD_SECS: f64 = 0.10;
// Keep enough audible data to avoid starving the output immediately at low speed.
const MIN_AUDIO_READY_SECS: f64 = 0.020;
pub(crate) const AUDIO_TRACK_READY_MARGIN_SECS: f64 = 0.50;

#[cfg(windows)]
static NEXT_LOCAL_DSP_PUMP: AtomicU64 = AtomicU64::new(1);

#[cfg(windows)]
struct LocalDspControl {
    pump_instance: u64,
    epoch: AtomicU64,
    chain: AudioDspChain,
    // The ordinary no-stage pump reads only this atomic per block.
    dsp_armed: AtomicBool,
    applicable_seen: AtomicBool,
    #[cfg(test)]
    test_applicable: AtomicBool,
    #[cfg(test)]
    test_handoff_spawn_failure: AtomicBool,
    #[cfg(test)]
    test_handoff_attempts: AtomicU64,
    #[cfg(test)]
    before_dry_commit: Option<Arc<dyn Fn() + Send + Sync>>,
}

#[cfg(windows)]
impl LocalDspControl {
    fn has_applicable_stage(&self) -> bool {
        self.chain.has_applicable_stage() || {
            #[cfg(test)]
            {
                self.test_applicable.load(Ordering::Acquire)
            }
            #[cfg(not(test))]
            {
                false
            }
        }
    }
}

#[cfg(windows)]
pub(crate) enum LocalDspHandoffResult {
    Ready(crate::video::dsp::coordinator::DspHandoff),
    Cancelled,
    TimedOut,
    ResetFailed,
}

#[cfg(windows)]
pub(crate) struct LocalDspHandoff {
    pub request: crate::video::dsp::coordinator::DspRequest,
    pub coordinator: Arc<crate::video::dsp::coordinator::DspProcessingCoordinator>,
    pub receiver: std::sync::mpsc::Receiver<LocalDspHandoffResult>,
}

#[cfg(windows)]
pub(crate) enum LocalDspHandoffStartError {
    CoordinatorUnavailable,
    WorkerSpawnFailed(std::io::Error),
}

#[cfg(windows)]
impl std::fmt::Display for LocalDspHandoffStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CoordinatorUnavailable => write!(f, "DSP coordinator unavailable"),
            Self::WorkerSpawnFailed(error) => write!(f, "DSP handoff worker spawn failed: {error}"),
        }
    }
}

#[cfg(windows)]
fn finish_handoff_spawn_failure(
    control: &LocalDspControl,
    coordinator: &Arc<crate::video::dsp::coordinator::DspProcessingCoordinator>,
    request: crate::video::dsp::coordinator::DspRequest,
    error: std::io::Error,
) -> LocalDspHandoffStartError {
    coordinator.cancel(request);
    control.dsp_armed.store(false, Ordering::Release);
    LocalDspHandoffStartError::WorkerSpawnFailed(error)
}

fn duration_ns_u64(duration: std::time::Duration) -> u64 {
    duration.as_nanos().min(u64::MAX as u128) as u64
}

pub(super) fn device_error_category_label(category: u64) -> &'static str {
    match category {
        1 => "device_not_available",
        2 => "backend_specific",
        _ => "unknown",
    }
}

struct FillTiming<'a> {
    diagnostics: &'a AudioDiagnostics,
    started_at: Option<std::time::Instant>,
}

impl Drop for FillTiming<'_> {
    fn drop(&mut self) {
        if let Some(started_at) = self.started_at {
            self.diagnostics
                .record_fill_duration(duration_ns_u64(started_at.elapsed()));
        }
    }
}

/// Player 側の音声 source。drop は即時失効と非同期の物理解放を要求する。
pub struct AudioOutput {
    request: Option<Arc<super::audio_device::AudioOutputRequest>>,
    /// pump / cpal callback が共有する audio buffer。fast video switch では旧ソースの
    /// processed/raw 音声を先に捨て、ハードウェアへ流れる残りを最小化する。
    buffer: Arc<Mutex<AudioBuffer>>,
    /// pump thread の停止フラグ。
    cancel: Arc<AtomicBool>,
    /// pump スレッド起床用 (recv_timeout より速く抜けるため)。
    shutdown_tx: Sender<()>,
    /// pump スレッドハンドル。drop で join する。
    pump: Option<std::thread::JoinHandle<()>>,
    /// A/V sync drift 計装用 atomic bundle。`clear_buffer` で `audio_out.buffer_clear` を
    /// emit するために保持する (callback / pump へは spawn 時に Arc clone を渡す)。
    diagnostics: Arc<AudioDiagnostics>,
    #[cfg(windows)]
    dsp_control: Option<Arc<LocalDspControl>>,
}

impl AudioOutput {
    #[cfg(test)]
    pub(crate) fn with_output_request_for_test(
        mut self,
        request: Arc<super::audio_device::AudioOutputRequest>,
    ) -> Self {
        self.request = Some(request);
        self
    }
    pub(crate) fn output_ready(&self) -> bool {
        self.request.as_ref().is_none_or(|request| request.ready())
    }
    #[cfg(feature = "test-script")]
    pub(crate) fn test_script_processed_frequency_hz(&self) -> Option<f64> {
        // Snapshot sampling must not wait for the audio callback or pump on the UI thread.
        self.buffer.try_lock().ok()?.last_processed_frequency_hz
    }

    #[cfg(test)]
    pub(crate) fn connected_without_output_for_test(sample_rate: u32) -> Self {
        let buffer = Arc::new(Mutex::new(AudioBuffer {
            revoked: false,

            #[cfg(test)]
            before_clock_write: None,
            #[cfg(test)]
            pump_commit_for_test: None,
            #[cfg(test)]
            before_pump_commit_for_test: None,

            first_consumed_ns: None,
            last_consumed_ns: None,
            processed: std::collections::VecDeque::new(),
            #[cfg(feature = "test-script")]
            last_processed_frequency_hz: None,
            drain_offset_in_first: 0,
            raw_pending: std::collections::VecDeque::new(),
            next_pts_secs: 0.0,
            sample_rate,
            samples_per_sec: sample_rate as f64 * 2.0,
            pump_seek_serial: 0,
            last_fill_stale_clear_logged_serial: 0,
            pdc_latency_secs: 0.0,
            pdc_latency_secs_applied: 0.0,
        }));
        let (shutdown_tx, shutdown_rx) = bounded(1);
        std::mem::forget(shutdown_rx);
        Self {
            request: None,
            buffer,
            cancel: Arc::new(AtomicBool::new(false)),
            shutdown_tx,
            pump: None,
            diagnostics: Arc::new(AudioDiagnostics::new(std::time::Instant::now())),
            #[cfg(windows)]
            dsp_control: None,
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn with_dsp_chain_for_test(
        mut self,
        chain: AudioDspChain,
        applicable: bool,
    ) -> Self {
        self.dsp_control = Some(Arc::new(LocalDspControl {
            pump_instance: NEXT_LOCAL_DSP_PUMP.fetch_add(1, Ordering::Relaxed),
            epoch: AtomicU64::new(0),
            chain,
            dsp_armed: AtomicBool::new(false),
            applicable_seen: AtomicBool::new(false),
            test_applicable: AtomicBool::new(applicable),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: None,
        }));
        self
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_dsp_applicable_for_test(&self, applicable: bool) {
        self.dsp_control
            .as_ref()
            .unwrap()
            .test_applicable
            .store(applicable, Ordering::Release);
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_handoff_spawn_failure_for_test(&self, fail: bool) {
        self.dsp_control
            .as_ref()
            .unwrap()
            .test_handoff_spawn_failure
            .store(fail, Ordering::Release);
    }

    #[cfg(all(test, windows))]
    pub(crate) fn handoff_attempts_for_test(&self) -> u64 {
        self.dsp_control
            .as_ref()
            .unwrap()
            .test_handoff_attempts
            .load(Ordering::Acquire)
    }

    #[cfg(windows)]
    pub(crate) fn has_applicable_dsp(&self) -> bool {
        self.dsp_control
            .as_ref()
            .is_some_and(|control| control.has_applicable_stage())
    }

    #[cfg(windows)]
    pub(crate) fn newly_applicable_dsp(&self) -> bool {
        if !self.output_ready() {
            return false;
        }
        self.dsp_control.as_ref().is_some_and(|control| {
            let applicable = control.has_applicable_stage();
            if !applicable {
                control.applicable_seen.store(false, Ordering::Release);
                if control.dsp_armed.swap(false, Ordering::AcqRel) {
                    control
                        .chain
                        .coordinator
                        .revoke_local(control.pump_instance);
                }
            }
            applicable && !control.applicable_seen.load(Ordering::Acquire)
        })
    }

    #[cfg(windows)]
    /// The activation was reserved or ended with a terminal start error.
    /// A later inactive observation or explicit play request permits another attempt.
    pub(crate) fn note_dsp_activation_handled(&self) {
        if let Some(control) = self.dsp_control.as_ref() {
            control.applicable_seen.store(true, Ordering::Release);
        }
    }

    #[cfg(windows)]
    pub(crate) fn note_dsp_acquisition_not_started(&self) {
        if let Some(control) = self.dsp_control.as_ref() {
            control.applicable_seen.store(false, Ordering::Release);
        }
    }

    #[cfg(windows)]
    pub(crate) fn has_dsp_token(&self) -> bool {
        self.dsp_control.as_ref().is_some_and(|control| {
            control
                .chain
                .coordinator
                .local_has_token(control.pump_instance)
        })
    }

    #[cfg(windows)]
    pub(crate) fn local_dry_resume_allowed(&self) -> bool {
        self.dsp_control
            .as_ref()
            .is_none_or(|control| control.chain.coordinator.local_dry_resume_allowed())
    }

    #[cfg(windows)]
    pub(crate) fn request_dsp_handoff(
        &self,
        ui_wake: Arc<super::VideoUiWake>,
    ) -> Result<LocalDspHandoff, LocalDspHandoffStartError> {
        use crate::video::dsp::coordinator::{DspOwner, HandoffWaitError};
        let control = self
            .dsp_control
            .as_ref()
            .ok_or(LocalDspHandoffStartError::CoordinatorUnavailable)?
            .clone();
        #[cfg(test)]
        control.test_handoff_attempts.fetch_add(1, Ordering::AcqRel);
        control.dsp_armed.store(true, Ordering::Release);
        let epoch = control.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let coordinator = Arc::clone(&control.chain.coordinator);
        let mut reserved = None;
        let mut reserve = || {
            reserved = coordinator.reserve(DspOwner::Local {
                pump_instance: control.pump_instance,
                epoch,
            });
        };
        if let Some(output) = &self.request {
            output.if_ready(reserve);
        } else {
            reserve();
        }
        let Some(request) = reserved else {
            control.dsp_armed.store(false, Ordering::Release);
            return Err(LocalDspHandoffStartError::CoordinatorUnavailable);
        };
        #[cfg(test)]
        if control.test_handoff_spawn_failure.load(Ordering::Acquire) {
            return Err(finish_handoff_spawn_failure(
                &control,
                &coordinator,
                request,
                std::io::Error::other("injected handoff worker spawn failure"),
            ));
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        let cancel = Arc::clone(&self.cancel);
        let coordinator_worker = Arc::clone(&coordinator);
        let worker_control = Arc::clone(&control);
        let spawn = std::thread::Builder::new()
            .name("local-dsp-handoff".into())
            .spawn(move || {
                let outcome = match coordinator_worker.wait_handoff(
                    request,
                    std::time::Instant::now() + std::time::Duration::from_secs(2),
                    &cancel,
                ) {
                    Ok(handoff) => {
                        let user_failure = worker_control
                            .chain
                            .user
                            .as_ref()
                            .filter(|bridge| {
                                !cancel.load(Ordering::Acquire)
                                    && coordinator_worker.is_desired(request)
                                    && bridge.is_enabled()
                                    && bridge.active_slot_count() > 0
                            })
                            .and_then(|bridge| {
                                trace_handoff_reset(
                                    bridge,
                                    worker_control.pump_instance,
                                    "user_vst",
                                )
                                .err()
                                .map(|error| (bridge, error))
                            });
                        let still_desired = || {
                            !cancel.load(Ordering::Acquire)
                                && coordinator_worker.is_desired(request)
                        };
                        if !still_desired() {
                            LocalDspHandoffResult::Cancelled
                        } else {
                            let effetune_failure =
                                worker_control.chain.effetune.snapshot().and_then(
                                    |(generation, bridge)| {
                                        let rate = local_dsp_sample_rate(bridge.sample_rate());
                                        let user_secs = local_user_latency_secs(
                                            worker_control.chain.user.as_ref(),
                                            rate,
                                        );
                                        worker_control
                                            .chain
                                            .effetune
                                            .reset_if_admitted(
                                                user_secs,
                                                bridge.total_latency_samples() as f64 / rate,
                                                || {
                                                    trace_handoff_reset(
                                                        &bridge,
                                                        worker_control.pump_instance,
                                                        "effetune",
                                                    )
                                                },
                                            )
                                            .err()
                                            .map(|error| (generation, error))
                                    },
                                );
                            if !still_desired() {
                                LocalDspHandoffResult::Cancelled
                            } else if user_failure.is_some() || effetune_failure.is_some() {
                                if let Some((bridge, error)) = user_failure {
                                    bridge.disable_with_reason(Some(format!(
                                        "handoff reset: {error}"
                                    )));
                                }
                                if let Some((generation, error)) = effetune_failure {
                                    worker_control.chain.effetune.report_failure_once(
                                        generation,
                                        crate::effetune::EffetuneFailure::ProcessFailed(format!(
                                            "handoff reset: {error}"
                                        )),
                                    );
                                }
                                LocalDspHandoffResult::ResetFailed
                            } else {
                                LocalDspHandoffResult::Ready(handoff)
                            }
                        }
                    }
                    Err(HandoffWaitError::Cancelled) => LocalDspHandoffResult::Cancelled,
                    Err(HandoffWaitError::TimedOut) => LocalDspHandoffResult::TimedOut,
                };
                let _ = sender.send(outcome);
                ui_wake.wake();
            });
        if let Err(error) = spawn {
            return Err(finish_handoff_spawn_failure(
                &control,
                &coordinator,
                request,
                error,
            ));
        }
        Ok(LocalDspHandoff {
            request,
            coordinator,
            receiver,
        })
    }

    #[cfg(test)]
    pub(crate) fn pumping_without_device_for_test(
        sample_rate: u32,
        rx: Receiver<AudioFrame>,
        clock: Arc<AvClock>,
        engine_event_tx: crate::video::EngineEventSender,
        engine_state: Arc<AtomicU8>,
    ) -> Self {
        let mut output = Self::connected_without_output_for_test(sample_rate);
        let (shutdown_tx, shutdown_rx) = bounded(1);
        output.shutdown_tx = shutdown_tx;
        let buffer = Arc::clone(&output.buffer);
        let cancel = Arc::clone(&output.cancel);
        let diagnostics = Arc::clone(&output.diagnostics);
        output.pump = Some(std::thread::spawn(move || {
            run_pump(
                rx,
                shutdown_rx,
                buffer,
                cancel,
                clock,
                engine_event_tx,
                engine_state,
                diagnostics,
                #[cfg(windows)]
                None,
                #[cfg(windows)]
                None,
            );
        }));
        output
    }

    #[cfg(test)]
    pub(crate) fn fill_without_device_for_test(
        &self,
        clock: &Arc<AvClock>,
        engine_state: &Arc<AtomicU8>,
    ) -> (bool, Option<f64>) {
        let before = self
            .diagnostics
            .audio_audible_pts_bits
            .load(Ordering::Acquire);
        let mut samples = [0.0_f32; 960];
        fill_output(
            &mut samples,
            &self.buffer,
            clock,
            engine_state,
            &self.diagnostics,
            None,
        );
        let after = self
            .diagnostics
            .audio_audible_pts_bits
            .load(Ordering::Acquire);
        (
            samples.iter().any(|sample| sample.abs() > 1e-4),
            (after != before).then(|| f64::from_bits(after)),
        )
    }

    #[cfg(test)]
    pub(crate) fn queue_processed_samples_for_test(
        &self,
        samples: Vec<f32>,
        pts: f64,
        clock: &AvClock,
    ) {
        let mut buf = self.buffer.lock().unwrap();
        let duration_secs = samples.len() as f64 / buf.samples_per_sec;
        let seek_serial = clock.current_seek_serial();
        buf.processed.push_back(ProcessedChunk {
            samples,
            audible_pts_secs: pts,
            duration_secs,
            source_secs_per_output_sec: 1.0,
            seek_serial,
            pdc_latency_secs_at_process: 0.0,
            effetune_generation: None,
        });
        publish_buffer_secs(&buf, clock);
    }

    #[cfg(test)]
    pub(crate) fn fill_samples_without_device_for_test(
        &self,
        samples: &mut [f32],
        clock: &Arc<AvClock>,
        engine_state: &Arc<AtomicU8>,
    ) -> (usize, Option<f64>) {
        let before = self.diagnostics.output_frames_total.load(Ordering::Acquire);
        fill_output(
            samples,
            &self.buffer,
            clock,
            engine_state,
            &self.diagnostics,
            None,
        );
        let consumed = self.diagnostics.output_frames_total.load(Ordering::Acquire) - before;
        let pts = (consumed > 0).then(|| {
            f64::from_bits(
                self.diagnostics
                    .audio_audible_pts_bits
                    .load(Ordering::Acquire),
            )
        });
        (consumed as usize, pts)
    }

    pub(crate) fn stream_id(&self) -> Option<u64> {
        self.diagnostics.stream_id()
    }
    pub(crate) fn request_id(&self) -> Option<u64> {
        self.diagnostics.request_id()
    }

    pub fn clear_buffer(&self, clock: &AvClock) {
        // ⚠️ Codex 4 巡目 P1 ① 反映: clear と zero の **前** にすべての snapshot 値を
        // copy-out する。`audio_tx_queued_before` を `clock.zero_audio_tx_queued_secs()`
        // の後に読むと必ず 0 になってしまう (= 初回擬似コードのバグ)。同様に
        // `now_secs_at_clear` も `next_pts_secs = clock.now_secs()` 代入時の値を使いたい
        // ので、lock の中で 1 回だけ読んでおく。
        //
        // ⚠️ Codex 3 巡目 P1 ③ 反映: lock 中は値 copy のみ、`perf::event` は MutexGuard
        // drop 後に呼ぶ (= cpal callback ブロック防止)。
        let mut snapshot_for_log: Option<(f64, f64, f64, f64)> = None;
        if let Ok(mut buf) = self.buffer.lock() {
            if buf.revoked {
                return;
            }
            if crate::perf::is_enabled() {
                let processed_secs: f64 =
                    buf.processed.iter().map(|c| c.duration_secs).sum::<f64>()
                        + remaining_first_chunk_secs(&buf);
                let raw_pending_secs: f64 =
                    buf.raw_pending.iter().map(|f| f.duration_secs).sum::<f64>();
                let audio_tx_queued_before = clock.audio_tx_queued_secs();
                let now_secs_at_clear = clock.now_secs();
                snapshot_for_log = Some((
                    processed_secs,
                    raw_pending_secs,
                    audio_tx_queued_before,
                    now_secs_at_clear,
                ));
            }
            buf.processed.clear();
            #[cfg(feature = "test-script")]
            {
                buf.last_processed_frequency_hz = None;
            }
            buf.raw_pending.clear();
            buf.drain_offset_in_first = 0;
            buf.next_pts_secs = clock.now_secs();
            publish_buffer_secs(&buf, clock);
        }
        // ← MutexGuard drop
        clock.zero_audio_tx_queued_secs();
        // Codex P2 ① 反映: clear で audio buffer が空になった瞬間、`audio_audible_pts` の
        // 旧値を残したままにしない。次の present で旧 audio_pts と新 video_pts を比較して
        // 偽の巨大 av_offset が出るのを防ぐ。
        // 次の audio callback が `set_audio_pts` を呼ぶまでは av_offset は NaN
        // (= overlay / analyzer は体感 A/V offset 未確定として扱う)。
        self.diagnostics.clear_audio_position();
        if let Some((processed, raw_pending, tx_queued, now_at_clear)) = snapshot_for_log {
            crate::perf::event(
                "audio_out",
                "buffer_clear",
                None,
                0,
                &[
                    ("processed_secs_before", serde_json::Value::from(processed)),
                    (
                        "raw_pending_secs_before",
                        serde_json::Value::from(raw_pending),
                    ),
                    ("audio_tx_queued_before", serde_json::Value::from(tx_queued)),
                    ("now_secs_at_clear", serde_json::Value::from(now_at_clear)),
                ],
            );
        }
    }
}

fn shared_stream_config(sample_rate: u32) -> cpal::StreamConfig {
    cpal::StreamConfig {
        channels: 2,
        sample_rate,
        buffer_size: cpal::BufferSize::Default,
    }
}

pub fn warm_up_default_output_device() {
    super::audio_device::initialize_running_rate(Default::default());
    super::audio_device::warm_up(Box::new(|ledger| {
        let host = cpal::default_host();
        let output = super::audio_device::running_output();
        let id = output
            .endpoint
            .ok_or("no resolved warm-up endpoint")?
            .parse::<cpal::DeviceId>()
            .map_err(|e| e.to_string())?;
        let device = host
            .device_by_id(&id)
            .ok_or("warm-up endpoint disappeared")?;
        if ledger.exclusive_open(&id.to_string()) {
            return Err("warm-up endpoint is held exclusively".into());
        }
        let rate = output.sample_rate;
        let stream = device
            .build_output_stream(
                shared_stream_config(rate),
                |out: &mut [f32], _| out.fill(0.0),
                |e| crate::logger::log(format!("audio warm-up: {e}")),
                None,
            )
            .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok((
            Box::new(stream) as super::audio_device::PhysicalStream,
            super::audio_device::OpenedFormat::shared(rate, id.to_string(), String::new()),
        ))
    }));
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        if let Some(request) = &self.request {
            request.close();
        }
        // 1. pump 停止指示
        self.cancel.store(true, Ordering::Release);
        #[cfg(windows)]
        if let Some(control) = &self.dsp_control {
            control
                .chain
                .coordinator
                .end_local_pump(control.pump_instance);
        }
        let _ = self.shutdown_tx.try_send(());
        // 2. 物理 stream の解放は要求の Closed 遷移から service へ送信済み。

        // 3. pump を join。通常は cancel + shutdown signal で 100ms 以内に終了するが、
        //    decoder/engine 側の back-pressure デッドロック等で pump が動けないと join が
        //    無限ブロックして UI thread を固める (2026-05-15、Escape 後の "応答なし"
        //    14秒の正体)。`NativeVideoOutput::drop` と同じく **専用 thread で join** に
        //    付け替え、Drop は即時返す。万一 pump が exit しなくても thread は単に
        //    残るだけで UI には影響しない。
        if let Some(p) = self.pump.take() {
            #[cfg(windows)]
            let retirement = self.dsp_control.as_ref().map(|control| {
                (
                    Arc::clone(&control.chain.coordinator),
                    control.pump_instance,
                )
            });
            let _ = std::thread::Builder::new()
                .name("audio-output-drop-join".to_string())
                .spawn(move || {
                    let _ = p.join();
                    #[cfg(windows)]
                    if let Some((coordinator, pump_instance)) = retirement {
                        coordinator.retire_local(pump_instance);
                    }
                });
        }
    }
}

struct SharedStream {
    stream: Option<cpal::Stream>,
    stream_id: u64,
    opened_request_id: u64,
}
impl super::audio_device::PhysicalOutput for SharedStream {}
impl Drop for SharedStream {
    fn drop(&mut self) {
        if let Some(stream) = &self.stream {
            let _ = cpal::traits::StreamTrait::pause(stream);
        }
        drop(self.stream.take());
        if self.stream_id != 0 {
            super::audio_device::physical_end_event(
                "stream_end",
                self.opened_request_id,
                self.stream_id,
                &[("backend", "SharedCpal".into())],
            );
        }
    }
}

/// **post-VST 処理済 chunk** (raw/processed 分離設計、Codex 助言 2026-05)。
///
/// pump が raw_pending から取り出した AudioFrame を VST process_block して作る。
/// fill_output は processed queue の先頭 chunk から順に drain する。
///
/// chunk 単位で metadata を持つことで:
/// - PDC 変化時に「どの latency で処理した output か」を追跡できる
/// - seek 後の `audible_pts < target` を chunk 単位で trim できる (= pre-seek 漏れ防止)
/// - BufferReady 判定が**post-VST の audible 秒数のみ**で計算できる (= raw を含めない)
#[derive(Clone, Debug)]
pub(crate) struct ProcessedChunk {
    /// post-VST interleaved stereo f32 サンプル。
    pub(crate) samples: Vec<f32>,
    /// **audible PTS** = この chunk の最初のサンプルが「実際にスピーカーから聞こえる」
    /// PTS (秒)。`input_pts - pdc_latency_at_process` で計算。video clock 同期に使う。
    /// mIV Remote の AAC input PTS にもこの source timeline 値を使う。remote では
    /// 適用した合計 latency が chunk 間で変わった場合に重複 sample の除去または無音の挿入を行い、
    /// 最初に残る sample の PTS に補正してから AAC に渡す。
    pub(crate) audible_pts_secs: f64,
    /// chunk の音声時間 (秒) = `samples.len() / samples_per_sec`。
    /// BufferReady 判定や processed cap 比較で再計算を避けるためキャッシュ。
    pub(crate) duration_secs: f64,
    /// output/wall 秒 1 秒に対応する source timeline 秒。
    /// 2.0x なら約 2.0。fill_output はこれで PTS を進める。
    pub(crate) source_secs_per_output_sec: f64,
    /// この chunk がどの seek 世代で生成されたか (= stale 判定用)。
    pub(crate) seek_serial: u64,
    /// VST / boost / limiter を含む処理時点の合計 latency (source 秒)。
    /// 伸縮の入口・出口のずれは入力 PTS に反映済みであり、この値には含めない。
    /// 後続 chunk と差があれば video clock jump で吸収
    /// (旧 `pdc_latency_secs_applied` 比較ロジックを chunk 単位に分離)。
    /// mIV Remote は latency 変化時に sample/PTS を補正してもこの処理時点の値を保ち、
    /// AAC input 前に metadata の有限性も検証する。
    pub(crate) pdc_latency_secs_at_process: f64,
    /// EffeTune slot generation actually applied to this chunk.
    pub(crate) effetune_generation: Option<u64>,
}

/// Estimate the actual post-processing tone from positive zero crossings of one
/// stereo channel. Crossing interpolation avoids the large one-period rounding
/// error on short AAC chunks. This observation never enters production builds.
#[cfg(feature = "test-script")]
fn estimate_processed_frequency_hz(samples: &[f32], sample_rate: u32) -> Option<f64> {
    let mut previous = *samples.first()?;
    let mut first_crossing = None;
    let mut last_crossing = None;
    let mut crossings = 0_u32;
    let mut peak = previous.abs();
    for (frame, pair) in samples.chunks_exact(2).enumerate().skip(1) {
        let current = pair[0];
        peak = peak.max(current.abs());
        if previous < 0.0 && current >= 0.0 {
            let fraction = -f64::from(previous) / f64::from(current - previous);
            let position = (frame - 1) as f64 + fraction;
            first_crossing.get_or_insert(position);
            last_crossing = Some(position);
            crossings += 1;
        }
        previous = current;
    }
    if peak < 1e-4 || crossings < 2 {
        return None;
    }
    let span = last_crossing? - first_crossing?;
    (span > 0.0).then_some((crossings - 1) as f64 * f64::from(sample_rate) / span)
}

#[cfg(test)]
struct CallbackClockGate {
    entered: Sender<()>,
    proceed: Receiver<()>,
}

/// 共有 ring buffer (Mutex 保護)。**raw / processed 2 段構造** (Codex 助言 2026-05)。
///
/// - `raw_pending`: pump が積む pre-VST AudioFrame queue。数秒を超えたら
///   audio_rx intake を止め、bounded channel 経由で demux へ back-pressure を返す。
/// - `processed`: post-VST chunk queue (cap = 0.10 秒 audible 相当)。fill_output が drain。
///   ここの長さが **EQ latency = ユーザーの設定変更が音に届くまでの時間**。
///
/// pump は「processed が target 未満の間だけ」raw → VST process → processed を実行する。
/// EQ 設定変更後の VST process_block には新しい係数が適用され、processed queue 末尾に
/// 並んで 0.10 秒以内にスピーカーへ届く。
pub(super) struct AudioBuffer {
    #[cfg(test)]
    before_clock_write: Option<CallbackClockGate>,
    #[cfg(test)]
    pump_commit_for_test: Option<Sender<()>>,
    #[cfg(test)]
    before_pump_commit_for_test: Option<CallbackClockGate>,

    revoked: bool,

    first_consumed_ns: Option<u64>,
    last_consumed_ns: Option<u64>,
    /// post-VST 処理済 chunk queue。fill_output が `drain_offset_in_first` を進めて
    /// drain。chunk が空になったら pop_front + drain_offset_in_first=0 にリセット。
    processed: std::collections::VecDeque<ProcessedChunk>,
    /// Last chunk admitted to the output queue. Test-script only; reset at every seek/clear.
    #[cfg(feature = "test-script")]
    last_processed_frequency_hz: Option<f64>,
    /// `processed.front()` 内の **次に drain されるサンプルの index** (= interleaved stereo)。
    /// fill_output が advance、chunk fully drain で 0 にリセット + pop_front。
    drain_offset_in_first: usize,
    /// pre-VST raw AudioFrame queue。pump が積む。VST process は `pump_drain_raw_to_processed`
    /// で「processed が cap 未満の間だけ」実行される。
    /// cap = `RAW_BACKPRESSURE_SECS` 相当。超過時は pump が audio_rx intake を一時停止し、
    /// bounded channel 経由で demux に back-pressure を返す。
    raw_pending: std::collections::VecDeque<AudioFrame>,
    /// processed の **次に出力されるサンプルの input PTS (秒)**。
    /// 通常は `processed.front().audible_pts_secs + drain_offset/samples_per_sec` だが、
    /// 旧コードとの互換のため `next_pts_secs` を維持する (= clock.set_audio_pts に渡す値)。
    /// processed が空 (= underrun) のときは「次に届く samples の予測 pts」として保持。
    next_pts_secs: f64,
    /// 出力サンプルレート (Hz)。
    sample_rate: u32,
    /// 1 秒あたりのサンプル数 = sample_rate * 2 (stereo)。
    samples_per_sec: f64,
    /// 最後に push したフレームの seek_serial。AvClock の現行 serial と異なれば
    /// pump thread 側で破棄する。
    pump_seek_serial: u64,
    /// `fill_output` の seek stale clear ログを seek 世代ごとに 1 回に抑えるための記録。
    last_fill_stale_clear_logged_serial: u64,
    /// PDC (Plugin Delay Compensation) 用: 直近 push 時点でのプラグインチェーン
    /// 全体の構造的遅延 (秒)。`fill_output` がこれを `clock.set_audio_pts` で減算し、
    /// video clock を audio より遅らせて A/V sync を保つ。
    ///
    /// **意味**: VST プラグインに `latency_samples = N` の lookahead がある場合、
    /// プラグインの output 1 sample は input N サンプル前に対応する。pump は
    /// 「output sample の input PTS = input frame の PTS」として buffer に push して
    /// いるが、実際にスピーカーから出る音は input PTS - N/sr の時刻に対応するため、
    /// video clock もそこに合わせる必要がある。
    ///
    /// **更新タイミング**: pump push 時に `bridge.total_latency_samples()` から計算。
    /// バッファ内のサンプルは厳密には push 時点ごとに異なる latency 値で処理されている
    /// 可能性があるが、(a) 通常は latency は固定 / 緩慢に変化、(b) 変化時は
    /// 後続 frame で値が更新されるので緩やかに追従、という設計で許容する。
    pdc_latency_secs: f64,
    /// PDC latency 変化を `fill_output` 側で検出するためのトラッキング値。
    /// `pdc_latency_secs` (pump 更新) と `pdc_latency_secs_applied` (fill_output 適用済)
    /// を比較して、不一致なら latency 変化が起きた → video clock を jump 再設定する
    /// (= 通常の monotonic guard を一回バイパス)。
    ///
    /// これによりプラグインモード切替で latency が ±100ms..±数秒 変化しても、
    /// 動画凍結 / 長時間の wall-rate キャッチアップ無しで瞬時に映像位置が補正される
    /// (= ユーザー要望: 「映像ジャンプの方が好ましい」)。
    pdc_latency_secs_applied: f64,
}

impl AudioBuffer {
    pub(super) fn empty(sample_rate: u32) -> Self {
        Self {
            revoked: false,

            #[cfg(test)]
            before_clock_write: None,
            #[cfg(test)]
            pump_commit_for_test: None,
            #[cfg(test)]
            before_pump_commit_for_test: None,

            first_consumed_ns: None,
            last_consumed_ns: None,
            processed: std::collections::VecDeque::with_capacity(32),
            #[cfg(feature = "test-script")]
            last_processed_frequency_hz: None,
            drain_offset_in_first: 0,
            raw_pending: std::collections::VecDeque::with_capacity(64),
            next_pts_secs: 0.0,
            sample_rate,
            samples_per_sec: sample_rate as f64 * 2.0,
            pump_seek_serial: 0,
            last_fill_stale_clear_logged_serial: 0,
            pdc_latency_secs: 0.0,
            pdc_latency_secs_applied: 0.0,
        }
    }
}

pub(super) fn revoke_candidate_buffer(
    buffer: &Mutex<AudioBuffer>,
) -> (Option<u64>, Option<u64>, bool) {
    let mut buffer = buffer.lock().unwrap();
    let first = !buffer.revoked;
    buffer.revoked = true;
    (buffer.first_consumed_ns, buffer.last_consumed_ns, first)
}
#[cfg(test)]
impl AudioBuffer {
    pub(super) fn candidate_marker(&mut self) -> (f64, bool) {
        let before = (self.next_pts_secs, self.revoked);
        self.next_pts_secs = 7.0;
        before
    }
}

// Candidates never overlap: the failed renderer is joined before replacing its source.
// Keep the stable owner lock so a concurrent close still revokes the replacement.
pub(super) fn fresh_candidate_buffer(buffer: &Mutex<AudioBuffer>, rate: u32) {
    let mut buffer = buffer.lock().unwrap();
    *buffer = AudioBuffer {
        revoked: buffer.revoked,
        ..AudioBuffer::empty(rate)
    };
}

#[derive(Debug, Default)]
struct StaleAudioDrainResult {
    dropped: usize,
    deferred_serial: Option<u64>,
    hit_limit: bool,
    disconnected: bool,
    remaining_rx_len: usize,
}

fn drain_stale_audio_rx(
    rx: &Receiver<AudioFrame>,
    live_serial: u64,
    deferred_frame: &mut Option<AudioFrame>,
) -> StaleAudioDrainResult {
    let mut result = StaleAudioDrainResult::default();
    while result.dropped < MAX_STALE_AUDIO_DRAIN_PER_TICK {
        match rx.try_recv() {
            Ok(frame) if frame.seek_serial < live_serial => {
                result.dropped += 1;
            }
            Ok(frame) => {
                result.deferred_serial = Some(frame.seek_serial);
                *deferred_frame = Some(frame);
                break;
            }
            Err(crossbeam_channel::TryRecvError::Empty) => break,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                result.disconnected = true;
                break;
            }
        }
    }
    result.hit_limit = result.dropped >= MAX_STALE_AUDIO_DRAIN_PER_TICK
        && deferred_frame.is_none()
        && !result.disconnected;
    result.remaining_rx_len = rx.len();
    result
}

pub(crate) const SAFETY_LIMITER_LOOKAHEAD_SECS: f64 = 0.005;
const SAFETY_LIMITER_RELEASE_SECS: f64 = 0.100;
/// セーフティリミッターが信号を抑え込む上限。0 dBFS = フルスケール = 波形表現の上限
/// そのもの。これを超えた分だけゲインを下げて hard clip を防ぐ。視聴用の保護なので
/// true peak ヘッドルーム (-1 dBTP 等) は確保しない — それは制作・配信側のガイドライン
/// であって、再生プレイヤーの義務ではない。
const SAFETY_LIMITER_CEILING_DBFS: f32 = 0.0;
/// ピークランプ点灯のしきい値 (ゲインリダクション量)。リミッターが「ceiling に
/// 触れた瞬間」ではなく、ゲインリダクションがこの dB 以上に達したブロックでだけ
/// 点灯させる。タイムストレッチ由来の 1 dB 未満の微小オーバーや f32 演算誤差では
/// 点かず、VST / 音量 boost / normalize boost で実際に gain staging が破綻して
/// 可聴な抑え込みが起きたときだけ点く。
const SAFETY_LIMITER_INDICATOR_GR_DB: f32 = 1.0;
/// normalize gain の変更を dB 空間でならす時間。仮 gain → 確定 gain の段差を隠す。
const NORMALIZE_GAIN_RAMP_SECS: f64 = 4.0;

/// 最終出力の保護と、任意の EffeTune 入力制限に使う lookahead limiter。
///
/// ユーザーがチェーン末尾に limiter を入れていない場合でも、過大出力が WASAPI /
/// OS mixer 側で hard clip するのを避けるための最終安全網。制作向け limiter ではなく
/// 視聴用の保護なのでパラメータは固定。最終段は常時適用し、音量や段の有無による
/// delay-line reset / PDC 切替を起こさない。EffeTune 前段は別 instance の任意設定。
pub(crate) struct SafetyLimiter {
    channels: usize,
    lookahead_frames: usize,
    delay: Vec<f32>,
    delayed_frame: Vec<f32>,
    write_frame: usize,
    gain: f32,
    ceiling: f32,
    /// ピークランプ点灯のしきい値 (線形ゲイン)。ブロック内で要求ゲイン
    /// (`target_gain`) がこの値以下になったら `process_block` が true を返す。
    /// `10^(-SAFETY_LIMITER_INDICATOR_GR_DB / 20)`。
    indicator_gain_threshold: f32,
    release_coeff: f32,
    sample_rate: u32,
}

impl SafetyLimiter {
    pub(crate) fn new(sample_rate: u32, channels: usize) -> Self {
        let lookahead_frames =
            ((sample_rate as f64 * SAFETY_LIMITER_LOOKAHEAD_SECS).round() as usize).max(1);
        let release_coeff =
            (-1.0_f32 / (SAFETY_LIMITER_RELEASE_SECS as f32 * sample_rate as f32)).exp();
        let ceiling = 10.0_f32.powf(SAFETY_LIMITER_CEILING_DBFS / 20.0);
        let indicator_gain_threshold = 10.0_f32.powf(-SAFETY_LIMITER_INDICATOR_GR_DB / 20.0);
        Self {
            channels,
            lookahead_frames,
            delay: vec![0.0; lookahead_frames * channels],
            delayed_frame: vec![0.0; channels],
            write_frame: 0,
            gain: 1.0,
            ceiling,
            indicator_gain_threshold,
            release_coeff,
            sample_rate,
        }
    }

    pub(crate) fn latency_secs(&self) -> f64 {
        self.lookahead_frames as f64 / self.sample_rate as f64
    }

    pub(crate) fn reset(&mut self) {
        self.delay.fill(0.0);
        self.write_frame = 0;
        self.gain = 1.0;
    }

    /// ブロックを処理する。**ゲインリダクション量が `SAFETY_LIMITER_INDICATOR_GR_DB`
    /// dB 以上に達した** (= 要求ゲインが `indicator_gain_threshold` 以下になった)
    /// 場合に true を返す。これはピークランプを点灯すべきかの判定で、リミッター本体は
    /// ceiling を超えた分を常に抑え込む — ランプだけがこのしきい値を持つ。
    ///
    /// 判定は音量フェーダー (出力ゲイン) に依存しない。リミッターはフェーダー前段で
    /// 内部信号に作用するので、戻り値は「内部チェーンが 0 dBFS をどれだけ超えたか」を
    /// そのまま表す。
    pub(crate) fn process_block(&mut self, samples: &mut [f32]) -> bool {
        self.process_block_with_mix(samples, &mut 1.0, 1.0, 0.0)
    }

    /// Mix limited and raw samples from the SAME delay line. The final limiter
    /// always uses mix=1; only the EffeTune input stage ramps this value.
    fn process_block_with_mix(
        &mut self,
        samples: &mut [f32],
        mix: &mut f32,
        target: f32,
        step: f32,
    ) -> bool {
        if samples.is_empty() || self.channels == 0 {
            return false;
        }
        debug_assert_eq!(samples.len() % self.channels, 0);

        let mut min_target_gain = 1.0_f32;
        let frames = samples.len() / self.channels;
        for frame in 0..frames {
            let in_base = frame * self.channels;
            let delay_base = self.write_frame * self.channels;

            let mut peak = 0.0_f32;
            for (ch, delayed_sample) in self.delayed_frame.iter_mut().enumerate() {
                let d = self.delay[delay_base + ch];
                *delayed_sample = d;
                peak = peak.max(d.abs());
                self.delay[delay_base + ch] = samples[in_base + ch];
            }
            for &v in &self.delay {
                peak = peak.max(v.abs());
            }

            let target_gain = if peak > self.ceiling {
                (self.ceiling / peak).min(1.0)
            } else {
                1.0
            };
            min_target_gain = min_target_gain.min(target_gain);
            if target_gain < self.gain {
                self.gain = target_gain;
            } else {
                self.gain = target_gain + (self.gain - target_gain) * self.release_coeff;
            }

            *mix += (target - *mix).clamp(-step, step);
            for (ch, &d) in self.delayed_frame.iter().enumerate() {
                let limited = (d * self.gain).clamp(-self.ceiling, self.ceiling);
                samples[in_base + ch] = if *mix >= 1.0 {
                    limited
                } else if *mix <= 0.0 {
                    d
                } else {
                    d + (limited - d) * *mix
                };
            }
            self.write_frame = (self.write_frame + 1) % self.lookahead_frames;
        }
        min_target_gain <= self.indicator_gain_threshold
    }
}

/// Owns the fixed EffeTune input delay and live wet/dry ramp. Preserve the user-chain buffer so
/// a failed EffeTune block can fall back without either limiting or added latency.
pub(crate) struct EffetuneInputLimiter {
    limiter: SafetyLimiter,
    samples: Vec<f32>,
    generation: Option<u64>,
    mix: f32,
}

impl EffetuneInputLimiter {
    pub(crate) fn new(sample_rate: u32) -> Self {
        Self {
            limiter: SafetyLimiter::new(sample_rate, 2),
            samples: Vec::new(),
            generation: None,
            mix: 1.0,
        }
    }

    pub(crate) fn reset(&mut self) {
        self.limiter.reset();
        self.generation = None;
    }

    pub(crate) fn prepare<'a>(
        &'a mut self,
        input: &'a [f32],
        generation: u64,
        enabled: bool,
    ) -> (&'a [f32], f64) {
        if self.generation != Some(generation) {
            self.reset();
            self.generation = Some(generation);
            self.mix = if enabled { 1.0 } else { 0.0 };
        }
        self.samples.clear();
        self.samples.extend_from_slice(input);
        // The HUD indicator continues to describe the final output limiter only.
        // Keep peak/gain history warm while bypassed. Ramp over the same 5ms
        // interval as lookahead, per frame (both channels share one mix).
        self.limiter.process_block_with_mix(
            &mut self.samples,
            &mut self.mix,
            if enabled { 1.0 } else { 0.0 },
            1.0 / self.limiter.lookahead_frames as f32,
        );
        (&self.samples, self.limiter.latency_secs())
    }
}

#[cfg(windows)]
fn trace_handoff_reset(
    bridge: &super::dsp::DspBridge,
    pump_instance: u64,
    stage: &str,
) -> Result<(), String> {
    let result = bridge.try_reset_plugins_sync();
    let fields = [
        ("pump_instance", serde_json::Value::from(pump_instance)),
        ("stage", serde_json::Value::from(stage)),
        (
            "latency_frames",
            serde_json::Value::from(bridge.total_latency_samples()),
        ),
        ("acknowledged", serde_json::Value::from(result.is_ok())),
    ];
    crate::logger::log(format!(
        "[audio-dsp] handoff_reset: pump_instance={pump_instance} stage={stage} latency_frames={} acknowledged={}",
        bridge.total_latency_samples(),
        result.is_ok()
    ));
    if crate::perf::is_enabled() {
        crate::perf::event("audio_dsp", "handoff_reset", None, 0, &fields);
    }
    result
}

/// Worker-owned diagnostics; never changes transport or DSP state.
#[derive(Default)]
struct AudioEpochTrace {
    serial: u64,
    first_non_silent: [bool; 4],
    drained_frames: usize,
}

impl AudioEpochTrace {
    fn first(&mut self, stage: usize, samples: &[f32], pts: f64, source_rate: f64, rate: u32) {
        if self.first_non_silent[stage] {
            return;
        }
        if let Some(index) = samples.iter().position(|sample| sample.abs() > 1e-6) {
            self.first_non_silent[stage] = true;
            audio_epoch_event(
                "first_non_silent",
                self.serial,
                &[
                    (
                        "stage",
                        serde_json::Value::from(
                            ["decoded", "user_vst", "effetune", "prepared_output"][stage],
                        ),
                    ),
                    (
                        "pts",
                        serde_json::Value::from(
                            pts + (index / 2) as f64 / rate as f64 * source_rate,
                        ),
                    ),
                    ("sample_rate", serde_json::Value::from(rate)),
                ],
            );
        }
    }
}

fn audio_epoch_event(name: &str, serial: u64, fields: &[(&str, serde_json::Value)]) {
    crate::logger::log(format!(
        "[audio-epoch] {name}: serial={serial} {}",
        fields
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(" ")
    ));
    if crate::perf::is_enabled() {
        let mut fields = fields.to_vec();
        fields.push(("seek_serial", serde_json::Value::from(serial)));
        crate::perf::event("audio_epoch", name, None, 0, &fields);
    }
}

/// Only normal EOS drains these delays. Seek/stop discard the owner along with
/// the limiter state. Metadata is captured before trimming/reconciliation so a
/// short last block can still release its held audio with the original PDC.
#[derive(Default)]
pub(crate) enum AudioDspTail {
    #[default]
    Empty,
    Armed(AudioDspTailPlan),
    Draining(AudioDspTailPlan),
}

pub(crate) struct AudioDspTailPlan {
    chunk: ProcessedChunk,
    upstream_frames: usize,
    effetune_frames: usize,
    final_frames: usize,
    gain: f32,
}

impl AudioDspTail {
    pub(crate) fn capture(
        &mut self,
        chunk: &ProcessedChunk,
        effetune_frames: usize,
        pre_frames: usize,
        final_frames: usize,
        gain: f32,
    ) {
        let metadata = ProcessedChunk {
            samples: Vec::new(),
            audible_pts_secs: chunk.audible_pts_secs
                + chunk.duration_secs * chunk.source_secs_per_output_sec,
            duration_secs: 0.0,
            source_secs_per_output_sec: chunk.source_secs_per_output_sec,
            seek_serial: chunk.seek_serial,
            pdc_latency_secs_at_process: chunk.pdc_latency_secs_at_process,
            effetune_generation: chunk.effetune_generation,
        };
        *self = Self::Armed(AudioDspTailPlan {
            chunk: metadata,
            upstream_frames: effetune_frames + pre_frames,
            effetune_frames,
            final_frames,
            gain,
        });
    }

    pub(crate) fn start(&mut self, serial: u64) {
        let previous = std::mem::take(self);
        *self = match previous {
            Self::Armed(plan) if plan.chunk.seek_serial == serial => Self::Draining(plan),
            Self::Draining(plan) if plan.chunk.seek_serial == serial => Self::Draining(plan),
            _ => Self::Empty,
        };
    }

    fn start_local(&mut self, serial: u64, bypassed: bool) {
        self.start(serial);
        if bypassed && let Self::Draining(plan) = self {
            plan.upstream_frames = 0;
        }
    }

    pub(crate) fn complete(&self) -> bool {
        match self {
            Self::Empty => true,
            Self::Draining(plan) => plan.upstream_frames == 0 && plan.final_frames == 0,
            Self::Armed(_) => false,
        }
    }

    fn discard_stale(&mut self, serial: u64) {
        if matches!(self, Self::Armed(plan) | Self::Draining(plan) if plan.chunk.seek_serial != serial)
        {
            *self = Self::Empty;
        }
    }

    pub(crate) fn next(
        &mut self,
        sample_rate: u32,
        pre: &mut EffetuneInputLimiter,
        final_limiter: &mut SafetyLimiter,
        pre_enabled: bool,
        mut process_effetune: impl FnMut(u64, usize, &[f32], &mut [f32]) -> bool,
        mut ceiling_hit: impl FnMut(),
    ) -> Option<ProcessedChunk> {
        let Self::Draining(plan) = self else {
            return None;
        };
        // Match ordinary small audio blocks; one bridge deadline must never cover
        // the whole admitted (up to two seconds) plugin delay.
        let block_frames = (sample_rate as usize / 100).max(1);
        let mut samples;
        if plan.upstream_frames > 0 {
            let frames = plan.upstream_frames.min(block_frames);
            let zeros = vec![0.0; frames * 2];
            let generation = plan
                .chunk
                .effetune_generation
                .expect("upstream tail has an EffeTune stage");
            let (input, _) = pre.prepare(&zeros, generation, pre_enabled);
            samples = vec![0.0; zeros.len()];
            if process_effetune(generation, plan.effetune_frames, input, &mut samples) {
                plan.upstream_frames -= frames;
                if plan.gain > 1.0 {
                    for sample in &mut samples {
                        *sample *= plan.gain;
                    }
                }
            } else {
                // A disabled/replaced/failed stage cannot receive old-generation
                // audio. Retain only the final limiter's already processed tail.
                pre.reset();
                plan.upstream_frames = 0;
                let frames = plan.final_frames.min(block_frames);
                plan.final_frames -= frames;
                samples = vec![0.0; frames * 2];
            }
        } else {
            let frames = plan.final_frames.min(block_frames);
            plan.final_frames -= frames;
            samples = vec![0.0; frames * 2];
        }
        if samples.is_empty() {
            return None;
        }
        if final_limiter.process_block(&mut samples) {
            ceiling_hit();
        }
        let mut chunk = plan.chunk.clone();
        chunk.samples = samples;
        chunk.duration_secs = chunk.samples.len() as f64 / (sample_rate as f64 * 2.0);
        plan.chunk.audible_pts_secs += chunk.duration_secs * chunk.source_secs_per_output_sec;
        Some(chunk)
    }
}

/// preroll (測定前待機) が解除された最初のブロックか判定する (前ブロック suspended かつ
/// 今ブロック released)。true のブロックで normalize gain を snap し、確定 gain で即再生
/// 開始することで 4 秒 ramp (`NORMALIZE_GAIN_RAMP_SECS`) を回避する。中盤再生中の gain 変更
/// (provisional→final refine や曲中 Norm ON/OFF) は preroll を経由しないので従来どおり ramp する。
fn preroll_release_edge(prev_suspended: bool, now_suspended: bool) -> bool {
    prev_suspended && !now_suspended
}

/// audio-pump 内だけで持つ normalize gain smoother。
///
/// `AvClock` は目標 gain だけを atomic publish し、pump が block を処理する時点で
/// 目標変更を検出して dB 空間で ramp する。`audio_preroll_suspended` 中は
/// `snap_to_target` しておくことで、測定前待機解除後の最初の音は仮 gain で始まる。
struct NormalizeGainRamp {
    channels: usize,
    ramp_frames: usize,
    current_db: f32,
    target_db: f32,
    step_db_per_frame: f32,
    remaining_frames: usize,
}

impl NormalizeGainRamp {
    fn new(sample_rate: u32, channels: usize) -> Self {
        let ramp_frames = ((sample_rate as f64 * NORMALIZE_GAIN_RAMP_SECS).round() as usize).max(1);
        Self {
            channels: channels.max(1),
            ramp_frames,
            current_db: 0.0,
            target_db: 0.0,
            step_db_per_frame: 0.0,
            remaining_frames: 0,
        }
    }

    fn snap_to_target(&mut self, target_linear: f32) {
        let db = normalize_linear_to_db(target_linear);
        self.current_db = db;
        self.target_db = db;
        self.step_db_per_frame = 0.0;
        self.remaining_frames = 0;
    }

    /// `samples` に現在の ramp gain を掛ける。
    #[cfg(test)]
    fn apply_to_samples(&mut self, samples: &mut [f32], target_linear: f32) {
        self.apply_to_samples_with_db(samples, target_linear, &mut Vec::new());
    }

    fn apply_to_samples_with_db(
        &mut self,
        samples: &mut [f32],
        target_linear: f32,
        db: &mut Vec<f32>,
    ) {
        db.clear();
        let requested_db = normalize_linear_to_db(target_linear);
        if (requested_db - self.target_db).abs() > 0.001 {
            self.target_db = requested_db;
            self.remaining_frames = self.ramp_frames;
            self.step_db_per_frame =
                (self.target_db - self.current_db) / self.remaining_frames as f32;
        }

        if samples.is_empty() {
            return;
        }

        let frames = samples.len() / self.channels;
        db.resize(frames, 0.0);
        if self.remaining_frames == 0 {
            self.current_db = self.target_db;
            let gain = normalize_db_to_linear(self.current_db);
            db.fill(if (gain - 1.0).abs() > f32::EPSILON {
                self.current_db
            } else {
                0.0
            });
            if (gain - 1.0).abs() > f32::EPSILON {
                for s in samples {
                    *s *= gain;
                }
            }
            return;
        }

        for frame in 0..frames {
            if self.remaining_frames > 0 {
                self.current_db += self.step_db_per_frame;
                self.remaining_frames -= 1;
                if self.remaining_frames == 0 {
                    self.current_db = self.target_db;
                    self.step_db_per_frame = 0.0;
                }
            }
            let gain = normalize_db_to_linear(self.current_db);
            db[frame] = if (gain - 1.0).abs() > f32::EPSILON {
                self.current_db
            } else {
                0.0
            };
            if (gain - 1.0).abs() > f32::EPSILON {
                let base = frame * self.channels;
                for ch in 0..self.channels {
                    if let Some(s) = samples.get_mut(base + ch) {
                        *s *= gain;
                    }
                }
            }
        }

        // 万一 samples.len() が channels の倍数でない場合の defensive tail。
        let tail_start = frames * self.channels;
        if tail_start < samples.len() {
            let gain = normalize_db_to_linear(self.current_db);
            for s in &mut samples[tail_start..] {
                *s *= gain;
            }
        }
    }

    #[cfg(test)]
    fn remaining_frames(&self) -> usize {
        self.remaining_frames
    }
}

fn normalize_linear_to_db(gain: f32) -> f32 {
    let clamped = if gain.is_finite() && gain > 0.0 {
        gain
    } else {
        1.0
    };
    20.0 * clamped.log10()
}

fn normalize_db_to_linear(db: f32) -> f32 {
    if !db.is_finite() {
        return 1.0;
    }
    10.0_f32.powf(db / 20.0)
}

/// output/wall 秒で測った DSP latency を source timeline 秒へ写し、先頭 sample の
/// audible PTS を返す。VST PDC、boost、safety limiter の latency はすべて
/// output 側で加算されるため、変速率を掛けてから source PTS から引く。
/// 負の PTS も pre-target trim まで保持し、0 秒開始時の delay-line silence を除く。
fn audible_pts_after_latency(
    input_pts_secs: f64,
    latency_output_secs: f64,
    source_secs_per_output_sec: f64,
) -> (f64, f64) {
    let latency_source_secs = latency_output_secs * source_secs_per_output_sec;
    (input_pts_secs - latency_source_secs, latency_source_secs)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AudioEffectsHudState {
    pub bypassed: bool,
    pub configured: bool,
}

impl AudioEffectsHudState {
    pub(crate) fn tooltip(self, shortcut: Option<&str>) -> String {
        let mut text = crate::keymap::format_shortcut_label(
            "音響調整 (mIV Sound・VST3) を一時的にオン・オフします",
            shortcut,
        );
        text.push_str(if self.bypassed {
            "\n音響調整を一時的にオフにしています"
        } else if self.configured {
            "\n有効な効果の設定を確認済みです"
        } else {
            "\n有効な効果の設定は確認されていません"
        });
        text
    }
}

#[cfg(windows)]
#[derive(Clone)]
pub struct AudioDspChain {
    pub effects_bypass: Arc<AtomicBool>,
    pub user: Option<Arc<crate::video::dsp::DspBridge>>,
    pub effetune: Arc<crate::effetune::EffetuneAudioSlot>,
    pub coordinator: Arc<crate::video::dsp::coordinator::DspProcessingCoordinator>,
}

#[cfg(windows)]
impl AudioDspChain {
    fn has_applicable_stage(&self) -> bool {
        self.user
            .as_ref()
            .is_some_and(|bridge| bridge.is_enabled() && bridge.active_slot_count() > 0)
            || self
                .effetune
                .snapshot()
                .is_some_and(|(_, bridge)| bridge.is_enabled() && bridge.active_slot_count() > 0)
    }
}

fn wait_for_pump_begin(request: &super::audio_device::AudioOutputRequest, clock: &AvClock) -> bool {
    if matches!(
        request.wait_for_begin(),
        super::audio_device::OutputState::Ready { .. }
    ) {
        true
    } else {
        // The pump's normal retirement path will not run on this exit.
        clock.reset_audio_bookkeeping_only();
        false
    }
}

/// Player の source と pump を準備し、service で開く出力の factory を要求へ登録する。
///
/// 物理 stream は demux が要求を開始した後で service が開く。pump の DSP 初期化は Ready を待つ。
/// AudioOutput の終了は source を失効させ、service へ物理解放を送る。
///
/// `engine_event_tx` (Phase 3d / 8.K): 音声バッファが READY_THRESHOLD に到達して
/// いる間、audio frame ごとに `AudioEvent::BufferReady` を level event として
/// emit する。EngineActor が Buffering → Playing に遷移するためのトリガ。
/// 旧 Phase 3d の「1 度だけ emit」では Loading 中に届いた event が latch reset
/// で消える race があったため、Phase 8.K で level 化した。
/// 音声出力ストリームを起動する。`dsp_chain` はユーザー VST3 を先に、EffeTune を後に
/// 適用する。EffeTune の共有スロットは各ブロックで 1 回だけ読む。
pub(crate) fn start(
    request: Arc<super::audio_device::AudioOutputRequest>,
    audio_rx: Receiver<AudioFrame>,
    clock: Arc<AvClock>,
    engine_event_tx: crate::video::EngineEventSender,
    engine_state: Arc<AtomicU8>,
    diagnostics: Arc<AudioDiagnostics>,
    #[cfg(windows)] dsp_chain: Option<AudioDspChain>,
) -> Result<AudioOutput, String> {
    // Queue resolution before Open; the FIFO owner must never wait on its own queue.
    super::audio_device::initialize_running_rate(Default::default());
    let sample_rate = 48_000;
    let buffer = Arc::new(Mutex::new(AudioBuffer::empty(sample_rate)));

    let cancel = Arc::new(AtomicBool::new(false));
    let (shutdown_tx, shutdown_rx) = bounded::<()>(1);

    // ── pump thread: audio_rx → raw_pending → (VST process) → processed → buffer ──
    let pump_buffer = buffer.clone();
    let pump_cancel = cancel.clone();
    let pump_clock = clock.clone();
    let pump_engine_event_tx = engine_event_tx.clone();
    let pump_engine_state = engine_state.clone();
    let pump_diagnostics = Arc::clone(&diagnostics);
    #[cfg(windows)]
    let dsp_control = dsp_chain.as_ref().map(|chain| {
        Arc::new(LocalDspControl {
            pump_instance: NEXT_LOCAL_DSP_PUMP.fetch_add(1, Ordering::Relaxed),
            epoch: AtomicU64::new(0),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(false),
            applicable_seen: AtomicBool::new(false),
            #[cfg(test)]
            test_applicable: AtomicBool::new(false),
            #[cfg(test)]
            test_handoff_spawn_failure: AtomicBool::new(false),
            #[cfg(test)]
            test_handoff_attempts: AtomicU64::new(0),
            #[cfg(test)]
            before_dry_commit: None,
        })
    });
    #[cfg(windows)]
    let pump_dsp_control = dsp_control.clone();
    #[cfg(windows)]
    let job_dsp_chain = dsp_chain.clone();
    #[cfg(windows)]
    let pump_dsp_chain = dsp_chain;
    let pump_request = Arc::clone(&request);
    let pump_handle = std::thread::Builder::new()
        .name("audio-pump".into())
        .spawn(move || {
            if !wait_for_pump_begin(&pump_request, &pump_clock) {
                return;
            }
            run_pump(
                audio_rx,
                shutdown_rx,
                pump_buffer,
                pump_cancel,
                pump_clock,
                pump_engine_event_tx,
                pump_engine_state,
                pump_diagnostics,
                #[cfg(windows)]
                pump_dsp_chain,
                #[cfg(windows)]
                pump_dsp_control,
            );
        })
        .map_err(|e| format!("spawn audio-pump: {e}"))?;

    // ── cpal output callback: buffer → device ──
    let request_id = request.id();
    diagnostics.publish_request_id(request_id);
    let job_buffer = Arc::clone(&buffer);
    let job_clock = Arc::clone(&clock);
    let job_diagnostics = Arc::clone(&diagnostics);
    let revoke_buffer = Arc::clone(&buffer);
    let revoke_cancel = Arc::clone(&cancel);
    let revoke_shutdown = shutdown_tx.clone();
    #[cfg(windows)]
    let revoke_dsp = dsp_control.clone();
    let open: super::audio_device::OpenJob = Box::new(super::audio_device::ConnectionJob(
        move |ledger: &mut super::audio_device::ledger::Ledger,
              request: &Arc<super::audio_device::AudioOutputRequest>| {
            let buffer = job_buffer;
            let clock = job_clock;
            let diagnostics = job_diagnostics;
            let host = cpal::default_host();
            let selection = request.selection.clone();
            let (endpoint, device) = selection
                .resolve_device(
                    || {
                        host.default_output_device()
                            .and_then(|device| device.id().ok())
                            .map(|id| id.to_string())
                    },
                    |id| {
                        id.parse::<cpal::DeviceId>()
                            .ok()
                            .and_then(|id| host.device_by_id(&id))
                    },
                )
                .map_err(|reason| {
                    request.fail_initial(super::audio_device::OutputFailure::Unavailable(
                        reason.clone(),
                    ));
                    reason
                })?;
            // Bind to the endpoint resolved at open, rather than the default-device monitor.
            let id = endpoint
                .parse::<cpal::DeviceId>()
                .map_err(|e| e.to_string())?;
            let _ = request.endpoint.set(id.to_string());

            let supported = device.default_output_config().ok();
            let sample_rate = super::audio_device::running_sample_rate();
            let device_default_channels = supported
                .as_ref()
                .map(|config| config.channels())
                .unwrap_or(2);
            let device_name = device
                .description()
                .map(|d| d.name().to_owned())
                .unwrap_or_else(|_| "unknown".to_owned());
            let diagnostics_enabled = crate::perf::is_enabled();
            let config = shared_stream_config(sample_rate);

            use super::audio_device::{BackendKind, connection};
            connection::open(
                ledger,
                request,
                &selection,
                connection::Target {
                    endpoint: endpoint.clone(),
                    label: device_name.clone(),
                    rate: sample_rate,
                    mix_sample_rate: supported.as_ref().map(|config| config.sample_rate()),
                },
                &buffer,
                |kind| {
                    let render_buffer = buffer.clone();
                    let render_clock = clock.clone();
                    let render_state = engine_state.clone();
                    let render_diag = diagnostics.clone();
                    let mut previous: Option<std::time::Instant> = None;
                    let mut previous_expected_period_ns = 0;
                    super::audio_device::feed::Source::new(
                        request,
                        diagnostics.clone(),
                        move |out| {
                            let entry = std::time::Instant::now();
                            let guard = render_buffer.lock().unwrap();
                            if guard.revoked {
                                out.fill(0.0);
                                return;
                            }
                            if diagnostics_enabled {
                                let expected =
                                    (out.len() as u64 / 2) * 1_000_000_000 / sample_rate as u64;
                                render_diag.record_callback_entry(
                                    render_diag.wall_ns_now(),
                                    previous.map(|last| {
                                        duration_ns_u64(entry.saturating_duration_since(last))
                                    }),
                                    if kind == BackendKind::WasapiExclusive {
                                        expected
                                    } else {
                                        previous_expected_period_ns
                                    },
                                    render_clock.current_seek_serial(),
                                    render_state.load(Ordering::Relaxed),
                                );
                                previous = Some(entry);
                                previous_expected_period_ns = expected;
                            }
                            drop(guard);
                            let fill_started_at = diagnostics_enabled.then(|| {
                                if kind == BackendKind::WasapiExclusive {
                                    entry
                                } else {
                                    std::time::Instant::now()
                                }
                            });
                            fill_output(
                                out,
                                &render_buffer,
                                &render_clock,
                                &render_state,
                                &render_diag,
                                fill_started_at,
                            );
                        },
                    )
                },
                |kind, target, feed, physical_id| {
                    if kind == BackendKind::WasapiExclusive {
                        #[cfg(windows)]
                        {
                            let render_feed = feed.clone();
                            return super::audio_device::exclusive::open(
                                request_id,
                                physical_id,
                                target.endpoint.clone(),
                                target.label.clone(),
                                target.rate,
                                move |out| render_feed.render(out),
                                super::audio_device::feed::Feed::written,
                                move || feed.end(),
                                |source, error| source.notify_lost(error, 2),
                            );
                        }
                        #[cfg(not(windows))]
                        {
                            return Err("WASAPI is unavailable on this platform".into());
                        }
                    }
                    let render_feed = feed.clone();
                    let stream = device.build_output_stream(
                    config.clone(),
                    move |out: &mut [f32], _: &cpal::OutputCallbackInfo| { render_feed.render(out); },
                    move |err| {
                        let category = if err.kind() == cpal::ErrorKind::DeviceNotAvailable { 1 } else { 2 };
                        feed.lost(err.to_string(), category);
                    },
                    None,
                )
        .map_err(|e| {
            format!(
                "build_output_stream: {e} \
                 (デバイスの既定形式: {device_default_channels}ch、mIV は 2ch ステレオで出力します。\
                 失敗する場合は Windows サウンド設定 → 既定のデバイス → プロパティ → 詳細 で\
                 「2ch 16/24 bit ステレオ」を選択してください)"
            )
        })?;

                    stream.play().map_err(|e| format!("stream.play: {e}"))?;
                    if diagnostics_enabled {
                        #[cfg(windows)]
                        let (vst_enabled, vst_active_slots) = job_dsp_chain
                            .as_ref()
                            .and_then(|chain| chain.user.as_ref())
                            .map(|bridge| (bridge.is_enabled(), bridge.active_slot_count()))
                            .unwrap_or((false, 0));
                        #[cfg(not(windows))]
                        let (vst_enabled, vst_active_slots) = (false, 0usize);
                        crate::perf::event(
                            "audio_out",
                            "stream_open",
                            None,
                            0,
                            &[
                                ("stream_id", physical_id.into()),
                                ("request_id", request_id.into()),
                                ("device", device_name.clone().into()),
                                ("sample_rate", sample_rate.into()),
                                ("channels", 2.into()),
                                ("buffer_size", "default".into()),
                                ("normalize_gain_linear", clock.normalize_gain().into()),
                                ("vst_enabled", vst_enabled.into()),
                                ("vst_active_slots", (vst_active_slots as u64).into()),
                            ],
                        );
                    }

                    Ok((
                        Box::new(SharedStream {
                            stream: Some(stream),
                            stream_id: physical_id,
                            opened_request_id: request_id,
                        }) as super::audio_device::PhysicalStream,
                        {
                            let mut format = super::audio_device::OpenedFormat::shared(
                                sample_rate,
                                id.to_string(),
                                device_name.clone(),
                            );
                            format.mix_sample_rate =
                                supported.as_ref().map(|config| config.sample_rate());
                            format
                        },
                    ))
                },
            )
        },
    ));
    let revoke_diagnostics = diagnostics.clone();
    let revoke = Box::new(move || {
        let (first, last, first_revoke) = { revoke_candidate_buffer(&revoke_buffer) };
        if first_revoke {
            revoke_diagnostics.clear_audio_position();
        }
        if first_revoke && crate::perf::is_enabled() {
            crate::perf::event(
                "audio_out",
                "output_consumption",
                None,
                0,
                &[
                    ("request_id", request_id.into()),
                    ("stream_id", revoke_diagnostics.stream_id().into()),
                    (
                        "first_ns",
                        first
                            .map(serde_json::Value::from)
                            .unwrap_or(serde_json::Value::Null),
                    ),
                    (
                        "last_ns",
                        last.map(serde_json::Value::from)
                            .unwrap_or(serde_json::Value::Null),
                    ),
                ],
            );
        }
        revoke_cancel.store(true, Ordering::Release);
        #[cfg(windows)]
        if let Some(control) = &revoke_dsp {
            control
                .chain
                .coordinator
                .end_local_pump(control.pump_instance);
        }
        let _ = revoke_shutdown.try_send(());
    });
    request.arm(open, revoke);

    Ok(AudioOutput {
        request: Some(request),
        buffer,
        cancel,
        shutdown_tx,
        pump: Some(pump_handle),
        diagnostics,
        #[cfg(windows)]
        dsp_control,
    })
}

/// `AudioBuffer` の各 queue 残量を秒に変換して clock に publish する。
/// pump push / fill_output pop の両方から呼ばれる。
///
/// **3 つの metric を分離して publish** (Codex 助言、2026-05-01 改訂):
/// - `audio_pump_buf_secs` = post-VST `processed` queue 残量 (= EQ latency 指標、
///   かつ **唯一 cpal が今すぐ鳴らせる "cpal-ready playable"**)
/// - `audio_raw_pending_secs` = pre-VST `raw_pending` queue 残量 (= pump 内 raw supply、
///   VST 詰まり / PDC trim drop で playable にならない可能性あり)
/// - `audio_tx_queued_secs` (= 別経路で publish 済、ここでは触らない、decoder→pump 間の
///   bounded supply、cap=audio_tx 32 frames ≒ 0.7 秒)
///
/// `total_audio_buffer_secs()` は **pacing_audio_secs** (= `processed` + `tx_queued` の和)
/// を返す。これは「cpal-ready playable + decoder→pump 間の bounded 予測補助」であり、
/// **厳密な playable ではない** (= tx_queued は pre-VST/pre-pump、cpal が今すぐ鳴らせる
/// audio ではない)。decoder pacing は本値で `in_audio_escape` を判定するが、tx_queued
/// は cap=0.7 秒に縛られるので暴走 supply 誤認のリスクは小さい。
///
/// **raw_pending は含めない** (= Codex 改訂、2026-05-01): VST が遅い/詰まる/PDC trim
/// で drop される場合に raw が満杯でも cpal は silence になりうるため。raw を含めると
/// decoder pacing が `in_audio_escape` を解除できず video が burst → audio underrun
/// したまま映像だけ進む退行。raw_pending は [`AvClock::audio_supply_secs`] で別途参照可。
///
/// **PDC latency は pump_buf に含めない** (= Codex 助言、2026-05-01):
/// 旧版は `secs + pdc_latency_secs` を publish していたが、それだと AudioBuffer が
/// 完全に空 (= cpal underrun 中) でも「PDC 分のバッファあり」に見えてしまい、
/// decoder pacing の `audio_escape` / emergency 補充が発動せず、結果として高 latency 時に
/// 音声がブツブツ途切れる退行を起こす。PDC latency は別 metric で publish する
/// (`set_vst3_pdc_latency_secs`)。先読み許可量だけ `PACE_LEAD + pdc_latency` を加算する設計。
fn publish_buffer_secs(buf: &AudioBuffer, clock: &AvClock) {
    let processed_secs: f64 = buf.processed.iter().map(|c| c.duration_secs).sum::<f64>()
        + remaining_first_chunk_secs(buf);
    let raw_pending_secs: f64 = buf.raw_pending.iter().map(|f| f.duration_secs).sum::<f64>();
    clock.set_audio_pump_buf_secs(processed_secs.max(0.0));
    clock.set_audio_raw_pending_secs(raw_pending_secs.max(0.0));
    clock.set_vst3_pdc_latency_secs(buf.pdc_latency_secs);
}

pub(super) fn complete_audio_tail_and_wake(
    clock: &AvClock,
    serial: u64,
    events: &crate::video::EngineEventSender,
) -> bool {
    if clock.complete_audio_tail(serial) {
        // Commit precedes completion; wake ROOT even when tick has no remaining
        // time deadline while the tail is in flight.
        events.wake_ui();
        true
    } else {
        false
    }
}

#[cfg(windows)]
fn local_tail_dsp_allowed(
    dsp_allowed: bool,
    serial: u64,
    clock: &AvClock,
    cancel: &AtomicBool,
) -> bool {
    dsp_allowed && !cancel.load(Ordering::Acquire) && clock.current_seek_serial() == serial
}

/// audio-pump スレッドの Windows 優先度を `THREAD_PRIORITY_ABOVE_NORMAL` に上げる。
///
/// `audio-pump` は decoder → (VST3 bridge IPC) → cpal ring buffer の橋渡しを担うので、
/// ここが UI 描画スレッド (= 通常優先度) より遅延すると下流の cpal callback が
/// underrun (= プチプチノイズ) を起こす。`THREAD_PRIORITY_TIME_CRITICAL` まで
/// 上げると Windows のスケジューラが他タスクを大きく待たせるので AboveNormal 止まり
/// で十分。VST3 bridge プロセス側の audio thread はさらに TIME_CRITICAL + Pro Audio
/// MMCSS で動いているので、このスレッドが少し遅れても実害は小さい。
#[cfg(windows)]
fn boost_audio_pump_priority() {
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };
    unsafe {
        let h = GetCurrentThread();
        if SetThreadPriority(h, THREAD_PRIORITY_ABOVE_NORMAL).is_err() {
            crate::logger::log("audio-pump: SetThreadPriority(AboveNormal) failed");
        }
    }
}

#[cfg(all(test, windows))]
#[derive(Clone, Copy)]
pub(super) enum EffectsPumpTestPoint {
    Raw,
    StemMix,
    HeadChecked,
    StemMixed {
        elapsed: std::time::Duration,
        serial: u64,
    },
    DspStages {
        user: bool,
        sound: bool,
    },
    BoostTail,
    TailStarted,
}
#[cfg(all(test, windows))]
thread_local! {
    static EFFECTS_PUMP_TEST_HOOK: std::cell::RefCell<Option<Box<dyn Fn(EffectsPumpTestPoint)>>> = const { std::cell::RefCell::new(None) };
}
#[cfg(all(test, windows))]
pub(super) fn effects_pump_test_point(point: EffectsPumpTestPoint) {
    EFFECTS_PUMP_TEST_HOOK.with(|hook| {
        if let Some(hook) = hook.borrow().as_ref() {
            hook(point);
        }
    });
}

#[cfg(windows)]
fn local_dsp_sample_rate(sample_rate: u32) -> f64 {
    if sample_rate == 0 {
        48_000.0
    } else {
        sample_rate as f64
    }
}

#[cfg(windows)]
fn local_user_latency_secs(
    user: Option<&Arc<crate::video::dsp::DspBridge>>,
    sample_rate: f64,
) -> f64 {
    user.filter(|bridge| bridge.is_enabled() && bridge.active_slot_count() > 0)
        .map_or(0.0, |bridge| {
            bridge.total_latency_samples() as f64 / sample_rate
        })
}

// A new seek serial already has the intake/handoff reset; only restore within one serial.
fn effects_restore_needed(history: &mut Option<(u64, bool)>, serial: u64, bypassed: bool) -> bool {
    let restoring = *history == Some((serial, true)) && !bypassed;
    *history = Some((serial, bypassed));
    restoring
}

#[cfg(windows)]
// The caller holds this permit through reset, processing, and commit. Never reacquire it here.
fn reset_local_audio_effects(
    _permit: &crate::video::dsp::coordinator::DspPermit,
    user: Option<&Arc<crate::video::dsp::DspBridge>>,
    slot: Option<&crate::effetune::EffetuneAudioSlot>,
    serial: u64,
    cancel: &AtomicBool,
) -> (Option<String>, Option<(u64, String)>) {
    let mut user_error = None;
    if let Some(bridge) =
        user.filter(|bridge| bridge.is_enabled() && bridge.active_slot_count() > 0)
    {
        let result = bridge.try_reset_plugins_sync();
        audio_epoch_event(
            "plugin_reset",
            serial,
            &[
                ("stage", serde_json::Value::from("user_vst")),
                (
                    "latency_frames",
                    serde_json::Value::from(bridge.total_latency_samples()),
                ),
                ("acknowledged", serde_json::Value::from(result.is_ok())),
            ],
        );
        if let Err(error) = result {
            user_error = Some(error);
        }
    }
    if !cancel.load(Ordering::Acquire)
        && let Some((generation, bridge)) = slot.and_then(|slot| slot.snapshot())
    {
        let rate = local_dsp_sample_rate(bridge.sample_rate());
        let user_secs = local_user_latency_secs(user, rate);
        let result = slot.unwrap().reset_if_admitted(
            user_secs,
            bridge.total_latency_samples() as f64 / rate,
            || bridge.try_reset_plugins_sync(),
        );
        if matches!(result, Ok(false)) {
            return (user_error, None);
        }
        audio_epoch_event(
            "plugin_reset",
            serial,
            &[
                ("stage", serde_json::Value::from("effetune")),
                ("generation", serde_json::Value::from(generation)),
                (
                    "latency_frames",
                    serde_json::Value::from(bridge.total_latency_samples()),
                ),
                ("acknowledged", serde_json::Value::from(result.is_ok())),
            ],
        );
        if let Err(error) = result {
            return (user_error, Some((generation, error)));
        }
    }
    (user_error, None)
}

enum PumpHead<T> {
    WaitNormalize,
    WaitStem,
    Proceed(super::normalize_gain::NormalizeInput, T),
}

/// The same head decision gates both dequeue and BufferReady. Call under the
/// buffer lock; only dequeue clones the Arc, readiness uses the same rule.
fn pump_head<T>(
    clock: &AvClock,
    stream: usize,
    proceed: impl FnOnce(Option<&Arc<crate::stem::StemData>>, super::stem_source::StemMixSnapshot) -> T,
) -> PumpHead<T> {
    let Some(normalize) = clock.normalize_gain_table().input(stream) else {
        return PumpHead::WaitNormalize;
    };
    match clock.stem_playback.decide(stream, proceed) {
        super::stem_source::StemDecision::Wait => PumpHead::WaitStem,
        super::stem_source::StemDecision::Proceed(block) => PumpHead::Proceed(normalize, block),
    }
}

/// raw / processed 2 段構造の audio pump (Codex 助言、2026-05)。
///
/// **動作**:
/// 1. audio_rx から `AudioFrame` を受信 (timeout 付き、自律 refill のため)
/// 2. seek serial 切替時は VST plugin sync reset (= 既存挙動)
/// 3. raw_pending に push。raw が数秒を超えたら audio_rx intake を一時停止する。
/// 4. processed が cap (= 0.10秒) 未満の間、raw → VST process → processed をループ
/// 5. processed の post-VST audible 秒数で BufferReady emit (= raw を**含めない**)
///
/// **mutex ポリシー** (Codex P2-B): VST IPC (= bridge.process_block) 中は
/// AudioBuffer mutex を解放する。lock → pop raw → unlock → process → lock → push processed。
///
/// **自律 refill** (= 2026-05-01 Codex 助言、`processed` starvation 対策):
/// pump の outer loop は `recv_timeout(REFILL_TICK_MS)` で起き、`audio_rx` が空でも
/// `raw_pending → processed` の補充ループを毎 tick 実行する。これにより cpal が
/// processed を drain しても、`audio_rx` の到着を待たずに pump 側が processed を
/// TARGET に保てる。旧設計では outer loop が `recv` で blocking していたため、
/// 1x 再生時に「audio_rx 到着 = ~23ms 間隔」と「cpal drain = ~10ms 間隔」のずれで
/// processed が cap 周期で枯渇 → cpal silence の繰返しになっていた。
fn run_pump(
    rx: Receiver<AudioFrame>,
    shutdown_rx: crossbeam_channel::Receiver<()>,
    buffer: Arc<Mutex<AudioBuffer>>,
    cancel: Arc<AtomicBool>,
    clock: Arc<AvClock>,
    engine_event_tx: crate::video::EngineEventSender,
    engine_state: Arc<AtomicU8>,
    diagnostics: Arc<AudioDiagnostics>,
    #[cfg(windows)] dsp_chain: Option<AudioDspChain>,
    #[cfg(windows)] dsp_control: Option<Arc<LocalDspControl>>,
) {
    #[cfg(windows)]
    boost_audio_pump_priority();
    #[cfg(windows)]
    let (dsp_bridge, effetune_slot, effects_bypass) = match dsp_chain {
        Some(chain) => (chain.user, Some(chain.effetune), chain.effects_bypass),
        None => (None, None, Arc::new(AtomicBool::new(false))),
    };

    // VST3 process_block 用の出力バッファ。再利用して realloc を抑える。
    #[cfg(windows)]
    let mut fx_out: Vec<f32> = Vec::with_capacity(4096);
    #[cfg(windows)]
    let mut effetune_out: Vec<f32> = Vec::with_capacity(4096);
    #[cfg(windows)]
    let mut effetune_health = crate::effetune::composition::StageHealth::default();
    #[cfg(windows)]
    let mut effetune_reset_failed_serial: Option<u64> = None;

    // ── processed queue cap (= EQ latency target) ──
    // EQ 設定変更が音に届くまでの最大時間 = processed 秒数。
    // VST3 IPC 実測 1-2ms + AboveNormal pump で 100ms を試験する。
    const TARGET_PROCESSED_SECS: f64 = 0.10;
    // ── BufferReady 閾値 ──
    // Buffering → Playing の遷移トリガ (level event)。
    // ── raw_pending back-pressure / warning ──
    // 以前は 30 秒を超えたら最新フレームで再 anchor していたが、video packet overflow
    // queue 導入後は demux が audio を大きく先読みできるため、通常の seek/open でも
    // 30 秒 overflow に到達し、曲頭を捨てる副作用が出た。現在は raw が数秒を超えたら
    // audio_rx intake を止め、audio_tx/audio_pkt_tx の bounded queue を通じて demux に
    // 自然な back-pressure を返す。音声は捨てず、先頭から順に消化する。
    const RAW_WARNING_SECS: f64 = 15.0;
    const RAW_BACKPRESSURE_PLAYING_SECS: f64 = 5.0;
    const RAW_BACKPRESSURE_PREROLL_SECS: f64 = 5.0;
    // ── 自律 refill tick (Codex 助言、2026-05-01) ──
    // `recv_timeout` の値。audio_rx が空でも pump をこの間隔で起こし、processed を
    // raw_pending から自律補充する。cpal の典型的な callback 間隔 (10ms) より短く取り、
    // processed underrun を防ぐ。**短すぎ**ると CPU 負荷増、**長すぎ**ると starvation 復活。
    // 2ms 設定: processed cap を 100ms へ縮めた分、低水位追従を速くする。
    const REFILL_TICK_MS: u64 = 2;

    let sample_rate = buffer.lock().unwrap().sample_rate;
    let samples_per_sec = (sample_rate as f64) * 2.0;
    let _ = (samples_per_sec * TARGET_PROCESSED_SECS) as usize; // future use: explicit cap_samples cache
    let mut safety_limiter = SafetyLimiter::new(sample_rate, 2);
    let mut effetune_input_limiter = EffetuneInputLimiter::new(sample_rate);
    let mut dsp_tail = AudioDspTail::default();
    #[cfg(windows)]
    let mut effects_history: Option<(u64, bool)> = None;
    #[cfg(windows)]
    // The last real block decides whether the legacy shutdown flush is needed.
    let mut last_block_effects_bypassed = false;
    #[cfg(windows)]
    let mut tail_effects_bypassed = None;
    #[cfg(windows)]
    let mut last_real_stages = AppliedAudioStages::default();
    let mut epoch_trace = AudioEpochTrace::default();
    let mut logged_first_output_serial = u64::MAX;
    let mut time_stretcher = TimeStretcher::new(sample_rate);
    let mut stem_mixer = super::stem_mix::StemMixer::new(sample_rate);
    let mut normalize_gain_ramp = NormalizeGainRamp::new(sample_rate, 2);
    let mut normalize_boost = NormalizeBoost::new(sample_rate);
    let mut normalize_frame_db = Vec::new();
    let mut last_processed_normalize_stream: Option<usize> = None;
    let mut pending_normalize_stream: Option<usize> = None;
    let mut snap_next_normalize_gain = true;
    // preroll 解除エッジ検出。preroll 中 (測定前待機) は毎ブロック snap_to_target するが、
    // UI スレッドは「set_normalize_gain(確定 gain) → set_audio_preroll_suspended(false)」を
    // 連続で store するため、pump が preroll=true のまま新 gain を snap するブロックを
    // 挟めないことがある (race)。すると解除後の最初の可聴ブロックで旧 gain (=1.0) から
    // 確定 gain へ 4 秒 ramp してしまい、同期スキャンしたのに音量が徐々に上がる。
    // 対策 = 解除エッジ (true→false) の最初のブロックで確実に snap し確定 gain で即開始する。
    // 初期値は実 preroll 状態を Acquire load で取り込む (Codex P2: 超高速 scan で pump が
    // loop 内で preroll=true を一度も観測しなくても edge snap を保証する)。preroll を先に
    // 読んでから gain を snap する。preroll=false 観測時は直前に Release された確定 gain も
    // 必ず可視 (clock.rs の set_normalize_gain / set_audio_preroll_suspended は共に Release)。
    let mut was_preroll_suspended = clock.audio_preroll_suspended();

    let mut activated = false;
    let mut last_seen_seek_serial: u64 = 0;
    // T07 (v0.9.0): VST3 bridge wedge auto-disable のための連続失敗カウンタ。
    // `process_block` が連続 N 回 (= 約 N * block_duration ms の停滞) 失敗したら
    // `disable_with_reason` でセッション中の VST3 を切る。閾値は Codex 助言 (= ~250ms
    // 相当の連続失敗) を反映して 3 回とする。
    //
    // **Counter reset の hysteresis** (Codex P1 round 2 反映): 単に「1 回成功でリセット」
    // すると、partial pipe desync 状態で偶然 Ok を返す block が間に挟まったときに
    // counter がゼロに戻ってしまい、auto-disable に至らない。`HEALTHY_RESET` 回連続で
    // 成功して初めて counter をリセットする。
    #[cfg(windows)]
    const VST3_CONSECUTIVE_FAILURE_DISABLE: u32 = 3;
    #[cfg(windows)]
    const VST3_HEALTHY_RESET: u32 = 5;
    #[cfg(windows)]
    let mut vst3_consecutive_failures: u32 = 0;
    #[cfg(windows)]
    let mut vst3_consecutive_successes: u32 = 0;
    // The VST bridge persists across videos, while each new VideoPlayer starts
    // its seek serial at 0. Reset plugins on the first valid frame too, not only
    // when the serial increases, so previous-video delay/ring tails cannot leak.
    let mut seen_valid_audio_frame = false;
    // このシーク世代の seek_target (= 最初の post-seek フレームの input PTS)。
    // PDC 適用後の chunk が `audible_pts < seek_target` だと「pre-target silence」と
    // 判定して push せずに drop する (= Codex P1-1: 早すぎる BufferReady 防止)。
    // 新 seek 世代の最初のフレームで target を set し、切る総フレーム数を一度決める。
    // 「最初の post-target chunk が processed に届いた」時点で None にすると、その後の
    // chunk は無条件 push でいい。
    //
    // ここでの seek_target は **PDC pre-target silence 判定用**であり、
    // 実際に emit された最初の audio frame PTS を使う。seek 後の audio decode は
    // target まで trim 済みなので通常は target 近傍になる。
    // BufferReady audio_anchor 用の **user-requested target** とは別管理
    // (= `pump_anchor_target_secs` 参照)。
    let mut pre_target_trim = PreTargetTrim::None;
    // **Codex P1 (2026-05-01)**: BufferReady の audio_anchor pts として報告する
    // **user-requested seek target**。
    // demux Flush 経由で全 AudioFrame に焼き付けられている `frame.seek_target_secs`
    // を毎 intake で取り出してここに保存する。
    //
    // 用途: BufferReady emit 時に `audible_pts.max(pump_anchor_target_secs)` で
    // 報告する。通常は audio trim 後なので audible_pts ≈ target で max は no-op。
    // PDC > 0 などで audible_pts が target より前に見える場合も target 側を採用し、
    // Playing 入場時の clock anchor を target に維持する (= timeline 表示が target 固定)。
    //
    // 旧版 (Codex P1 修正前) は `audible_pts` のみで BufferReady を出していたため、
    // PDC などで audible が target より前に見える場合に anchor が巻き戻り、
    // notify_seek_completed(target) で立てた anchor が上書きされ得た。
    let mut pump_anchor_target_secs: Option<f64> = None;
    let mut last_warning_at: Option<std::time::Instant> = None;
    let mut last_stale_drain_log_serial: Option<u64> = None;
    let mut deferred_frame: Option<AudioFrame> = None;

    // ── A/V drift 計装: pump スレッド側の 1Hz snapshot + edge poll ──
    // RT callback (`fill_output`) は atomic 書き込みのみ。実際の `perf::event` は
    // ここから 1Hz / edge で emit する (Codex 3 巡目 P1 ① 反映、xrun 防止)。
    let mut last_diag_log_at = std::time::Instant::now();
    let mut last_silence_total_logged: u64 = 0;
    let mut last_callback_count_logged: u64 = 0;
    let mut last_exclusive_written_frames = 0;
    let mut last_callback_late_count_logged: u64 = 0;
    let mut last_underrun_begin_seq_logged: u64 = 0;
    let mut last_underrun_end_seq_logged: u64 = 0;
    let mut last_seen_underrun_begin_seq: u64 = 0;
    let mut last_seen_underrun_end_seq: u64 = 0;
    let mut last_seen_pts_jump_seq: u64 = 0;
    let mut last_seen_device_error_count: u64 = 0;
    let mut last_seen_stale_clear_seq: u64 = 0;
    let mut last_seen_pdc_change_seq: u64 = 0;

    while !cancel.load(Ordering::Acquire) {
        // The receiver can still contain queued frames while raw back-pressure
        // prevents recv() from observing a disconnected sender. The decode
        // worker's exit publication covers that case without consuming audio
        // ahead of the normal back-pressure limit.
        if clock.audio_worker_exited() {
            break;
        }
        // ── frame 受信 (timeout 付き、Codex 助言): audio_rx 到着を待たず自律 refill ──
        let raw_backpressure_secs = if engine_state.load(Ordering::Acquire) == state_code::PLAYING {
            RAW_BACKPRESSURE_PLAYING_SECS
        } else {
            // The demux/decode packet queues are intentionally shallow now, so
            // Loading/Seeking/Buffering should not let audio run far ahead of
            // video. Use the same non-destructive back-pressure cap as playing.
            RAW_BACKPRESSURE_PREROLL_SECS
        };
        let pause_audio_intake = clock.audio_raw_pending_secs() >= raw_backpressure_secs;
        let frame_opt: Option<AudioFrame> = if let Some(frame) = deferred_frame.take() {
            Some(frame)
        } else if pause_audio_intake {
            crossbeam_channel::select! {
                recv(shutdown_rx) -> _ => { break; },
                default(std::time::Duration::from_millis(REFILL_TICK_MS)) => None,
            }
        } else {
            crossbeam_channel::select! {
                recv(shutdown_rx) -> _ => { break; },
                recv(rx) -> msg => match msg {
                    Ok(f) => Some(f),
                    Err(_) => break,
                },
                default(std::time::Duration::from_millis(REFILL_TICK_MS)) => None,
            }
        };

        // ── frame intake (Some の場合のみ): seek serial 検出、raw_pending push ──
        // 'intake ラベル経由で skip するときも下流の refill / publish は実行する
        // (= Codex 助言の自律 refill)。
        'intake: {
            let Some(frame) = frame_opt else {
                break 'intake;
            };

            clock.add_audio_tx_queued_secs_for_epoch(
                -frame.queued_wall_secs,
                frame.audio_tx_accounting_epoch,
            );

            // ── 新 seek 世代の検出 → VST plugin sync reset (= 既存挙動) ──
            let frame_seek_serial = frame.seek_serial;
            let cur_clock_serial = clock.current_seek_serial();
            let should_reset_plugins = frame_seek_serial >= cur_clock_serial
                && (!seen_valid_audio_frame || frame_seek_serial > last_seen_seek_serial);
            if should_reset_plugins {
                epoch_trace = AudioEpochTrace {
                    serial: frame_seek_serial,
                    ..Default::default()
                };
                #[cfg(windows)]
                let _reset_permit = dsp_control
                    .as_ref()
                    .filter(|control| control.dsp_armed.load(Ordering::Acquire))
                    .and_then(|control| {
                        control
                            .chain
                            .coordinator
                            .local_permit(control.pump_instance)
                    });
                #[cfg(windows)]
                if !cancel.load(Ordering::Acquire)
                    && let Some(permit) = _reset_permit.as_ref()
                {
                    let (user_error, sound_error) = reset_local_audio_effects(
                        permit,
                        dsp_bridge.as_ref(),
                        effetune_slot.as_deref().filter(|_| seen_valid_audio_frame),
                        frame_seek_serial,
                        &cancel,
                    );
                    if let Some(error) = user_error {
                        crate::logger::log(format!(
                            "[VST3] CRITICAL: reset_plugins_sync failed: {error}; pre-seek audio may leak briefly"
                        ));
                    }
                    if let Some((generation, error)) = sound_error {
                        effetune_reset_failed_serial = Some(frame_seek_serial);
                        if let Some(slot) = effetune_slot.as_ref() {
                            slot.report_failure_once(
                                generation,
                                crate::effetune::EffetuneFailure::ProcessFailed(format!(
                                    "seek reset: {error}"
                                )),
                            );
                        }
                    }
                }
                last_seen_seek_serial = frame_seek_serial;
                seen_valid_audio_frame = true;
                // 新 seek 世代: target / activate を reset
                safety_limiter.reset();
                audio_epoch_event(
                    "reset",
                    frame_seek_serial,
                    &[
                        ("input_pts", serde_json::Value::from(frame.pts_secs)),
                        ("sample_rate", serde_json::Value::from(sample_rate)),
                        (
                            "final_limiter_frames",
                            serde_json::Value::from(safety_limiter.lookahead_frames),
                        ),
                        ("pre_limiter_reset", serde_json::Value::from(true)),
                    ],
                );
                dsp_tail = AudioDspTail::Empty;
                #[cfg(windows)]
                effetune_input_limiter.reset();
                // AV seek では履歴も reset。1.0x との境界は TimeStretcher 内でつなぐ。
                time_stretcher.reset();
                // PDC trim 用 seek_target は実際に emit された最初の audio frame PTS。
                // audio decode 側は target まで trim 済みなので通常は target 近傍。
                // 詳細は pre_target_trim の宣言コメント参照。
                pre_target_trim = PreTargetTrim::Undecided {
                    target: frame.pts_secs,
                };
                #[cfg(windows)]
                {
                    tail_effects_bypassed = None;
                    last_real_stages = AppliedAudioStages::default();
                }
                // BufferReady anchor 用 target は demux Flush 経由で焼き付けられた
                // user-requested target。
                // None フォールバック: 失敗 seek / 初期 open など、target が無い場合は
                // BufferReady で audible_pts をそのまま使う。
                pump_anchor_target_secs = frame.seek_target_secs;
                activated = false; // 再度 audio master を試す
            }

            // ── stale check (= clock より古い世代は破棄) ──
            if frame_seek_serial < cur_clock_serial {
                break 'intake;
            }

            if should_reset_plugins {
                let state = engine_state.load(Ordering::Acquire);
                crate::logger::log(format!(
                    "[audio-pump] audio_tx consumer active: serial={frame_seek_serial} pts={:.3} remaining_audio_tx_len={} engine_state={}",
                    frame.pts_secs,
                    rx.len(),
                    super::engine_state_code_name(state)
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "audio_pump",
                        "audio_tx_consumer_active",
                        None,
                        0,
                        &[
                            (
                                "seek_serial",
                                serde_json::Value::from(frame_seek_serial as i64),
                            ),
                            ("pts", serde_json::Value::from(frame.pts_secs)),
                            (
                                "remaining_audio_tx_len",
                                serde_json::Value::from(rx.len() as i64),
                            ),
                            (
                                "engine_state",
                                serde_json::Value::from(super::engine_state_code_name(state)),
                            ),
                        ],
                    );
                }
            }

            // ── raw_pending に積む + seek serial 切替を 1 lock で処理 ──
            let raw_total_secs = {
                let mut buf = buffer.lock().unwrap();
                if buf.revoked {
                    break 'intake;
                }

                // pump_seek_serial 切替 → processed + raw_pending 両方クリア
                if frame_seek_serial > buf.pump_seek_serial {
                    buf.processed.clear();
                    #[cfg(feature = "test-script")]
                    {
                        buf.last_processed_frequency_hz = None;
                    }
                    buf.drain_offset_in_first = 0;
                    buf.raw_pending.clear();
                    buf.next_pts_secs = frame.pts_secs;
                    buf.pump_seek_serial = frame_seek_serial;
                } else if frame_seek_serial < buf.pump_seek_serial {
                    // pump_seek_serial より更に古い (= レース時の保険)
                    drop(buf);
                    break 'intake;
                } else if buf.processed.is_empty()
                    && buf.raw_pending.is_empty()
                    && frame.pts_secs > buf.next_pts_secs
                {
                    // underrun resync は前進方向のみ
                    buf.next_pts_secs = frame.pts_secs;
                }

                // overflow check: raw 合計秒数を計算 (= duration 単位、Codex P2-A 助言)
                let raw_secs: f64 = buf.raw_pending.iter().map(|f| f.duration_secs).sum::<f64>()
                    + frame.duration_secs;

                buf.raw_pending.push_back(frame);
                raw_secs
            };

            // ── overflow / warning 通知 ──
            if raw_total_secs > RAW_WARNING_SECS {
                // warning: 5秒に 1 度ログ。長時間 Buffering の診断用。
                let now = std::time::Instant::now();
                let should_log = match last_warning_at {
                    None => true,
                    Some(t) => now.duration_since(t).as_secs() >= 5,
                };
                if should_log {
                    crate::logger::log(format!(
                        "[audio-pump] raw_pending high water ({:.1}s > {:.1}s warning)",
                        raw_total_secs, RAW_WARNING_SECS,
                    ));
                    last_warning_at = Some(now);
                }
            }

            // audio master 化 (= stale 通過後の最初のフレーム)
            if !activated {
                let guard = buffer.lock().unwrap();
                if !guard.revoked {
                    clock.notify_audio_active();
                    activated = true;
                }
            }
        } // 'intake

        // ── pre-refill seek staleness check (Codex 助言、2026-05-01 改訂 + P2 反映) ──
        // timeout tick で起きた場合、'intake で seek serial 更新が走らないため、
        // 旧 seek 世代の raw/processed を保持したまま VST process してしまう可能性がある。
        // 直接 clock.current_seek_serial() と buf.pump_seek_serial を比較し、
        // pump の方が古ければ raw/processed を clear + tx_queued を 0 化 + publish 0 し、
        // audio_rx に残った stale frame も一気に drain してから refill loop を skip。
        //
        // **tx_queued も 0 化** (Codex P2、2026-05-01 改訂):
        // raw/processed だけ消しても、`total_audio_buffer_secs()` には audio_tx_queued が
        // 残る。decoder の `notify_seek_completed()` が走って add_tx_queued の差分が再構築
        // されるまでの窓で、旧世代の audio_tx 残量が pacing に「playable あり」と誤判断
        // させる可能性があった。`zero_audio_tx_queued_secs()` で即座に 0 化。
        // 旧世代の `add_tx_queued(-duration)` が後から届いても `max(0.0)` で clamp される。
        {
            let cur_clock_serial = clock.current_seek_serial();
            let cleared_pump_serial = {
                let mut buf = buffer.lock().unwrap();
                if buf.pump_seek_serial < cur_clock_serial {
                    let old_serial = buf.pump_seek_serial;
                    buf.processed.clear();
                    #[cfg(feature = "test-script")]
                    {
                        buf.last_processed_frequency_hz = None;
                    }
                    buf.drain_offset_in_first = 0;
                    buf.raw_pending.clear();
                    clock.zero_audio_tx_queued_secs();
                    buf.pump_seek_serial = cur_clock_serial;
                    publish_buffer_secs(&buf, &clock);
                    Some(old_serial)
                } else {
                    None
                }
            };

            if let Some(old_serial) = cleared_pump_serial {
                safety_limiter.reset();
                effetune_input_limiter.reset();
                dsp_tail = AudioDspTail::Empty;
                pre_target_trim = PreTargetTrim::None;
                #[cfg(windows)]
                {
                    tail_effects_bypassed = None;
                    last_real_stages = AppliedAudioStages::default();
                }
                pump_anchor_target_secs = None;
                activated = false;

                let drain_result = drain_stale_audio_rx(&rx, cur_clock_serial, &mut deferred_frame);
                let should_log = drain_result.dropped > 0
                    || drain_result.deferred_serial.is_some()
                    || drain_result.hit_limit
                    || drain_result.disconnected
                    || last_stale_drain_log_serial != Some(cur_clock_serial);
                if should_log {
                    last_stale_drain_log_serial = Some(cur_clock_serial);
                    crate::logger::log(format!(
                        "[audio-pump] stale drain on seek: old_serial={} live_serial={} dropped={} deferred_serial={:?} rx_len={} hit_limit={} disconnected={}",
                        old_serial,
                        cur_clock_serial,
                        drain_result.dropped,
                        drain_result.deferred_serial,
                        drain_result.remaining_rx_len,
                        drain_result.hit_limit,
                        drain_result.disconnected
                    ));
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "audio_pump",
                            "stale_drain_on_seek",
                            None,
                            0,
                            &[
                                ("old_serial", serde_json::Value::from(old_serial as i64)),
                                (
                                    "live_serial",
                                    serde_json::Value::from(cur_clock_serial as i64),
                                ),
                                (
                                    "dropped",
                                    serde_json::Value::from(drain_result.dropped as i64),
                                ),
                                (
                                    "deferred_serial",
                                    drain_result
                                        .deferred_serial
                                        .map(|s| serde_json::Value::from(s as i64))
                                        .unwrap_or(serde_json::Value::Null),
                                ),
                                (
                                    "remaining_rx_len",
                                    serde_json::Value::from(drain_result.remaining_rx_len as i64),
                                ),
                                ("hit_limit", serde_json::Value::from(drain_result.hit_limit)),
                            ],
                        );
                    }
                }
                continue;
            }
        }

        let preroll_now = clock.audio_preroll_suspended();
        if preroll_now {
            was_preroll_suspended = true;
            if let Ok(buf) = buffer.lock() {
                publish_buffer_secs(&buf, &clock);
            }
            continue;
        }
        if preroll_release_edge(was_preroll_suspended, preroll_now) {
            // The next decoded stream owns the target gain. Snap when that frame is processed.
            snap_next_normalize_gain = true;
        }
        was_preroll_suspended = preroll_now;

        // ── raw → VST process → processed loop ──
        // mutex を持たずに VST process_block を呼ぶ (Codex P2-B):
        // 1. lock → pop raw_pending → unlock
        // 2. process_block (no lock)
        // 3. lock → seek_serial check → push processed → unlock
        loop {
            if cancel.load(Ordering::Acquire) {
                break;
            }
            #[cfg(windows)]
            let block_mode = dsp_control
                .as_ref()
                .filter(|control| control.dsp_armed.load(Ordering::Acquire))
                .map(|control| {
                    control
                        .chain
                        .coordinator
                        .local_block_mode(control.pump_instance)
                });
            #[cfg(windows)]
            if matches!(
                block_mode.as_ref(),
                Some(crate::video::dsp::coordinator::LocalBlockMode::Acquiring)
            ) {
                break;
            }
            #[cfg(windows)]
            let dsp_allowed = matches!(
                block_mode.as_ref(),
                Some(crate::video::dsp::coordinator::LocalBlockMode::Dsp(_))
            );
            // 現在の processed 秒数 (= cap 比較用) を lock 内で取得
            let (current_processed_secs, raw_chunk_opt, target_serial) = {
                let mut buf = buffer.lock().unwrap();
                let cur_secs: f64 = buf.processed.iter().map(|c| c.duration_secs).sum::<f64>()
                    + remaining_first_chunk_secs(&buf);
                if cur_secs >= TARGET_PROCESSED_SECS {
                    (cur_secs, None, buf.pump_seek_serial)
                } else if let Some(raw) = buf.raw_pending.front() {
                    match pump_head(
                        &clock,
                        raw.stream_index,
                        super::stem_source::StemBlock::from_source,
                    ) {
                        PumpHead::Proceed(normalize, stem) => {
                            let raw = buf.raw_pending.pop_front().unwrap();
                            (cur_secs, Some((raw, normalize, stem)), buf.pump_seek_serial)
                        }
                        PumpHead::WaitNormalize => {
                            pending_normalize_stream = Some(raw.stream_index);
                            (cur_secs, None, buf.pump_seek_serial)
                        }
                        PumpHead::WaitStem => (cur_secs, None, buf.pump_seek_serial),
                    }
                } else {
                    (cur_secs, None, buf.pump_seek_serial)
                }
            };

            // Decide EOS once for this iteration. If decoding finishes just after
            // this check, the next iteration must flush the boost before beginning
            // the remaining DSP tail.
            let eos_ready_serial =
                if raw_chunk_opt.is_none() && current_processed_secs < TARGET_PROCESSED_SECS {
                    let serial = clock.current_seek_serial();
                    if clock.audio_decoded_eos(serial)
                        && rx.is_empty()
                        && deferred_frame.is_none()
                        && buffer.lock().unwrap().raw_pending.is_empty()
                    {
                        Some(serial)
                    } else {
                        None
                    }
                } else {
                    None
                };
            #[cfg(windows)]
            let raw_effects_bypassed = raw_chunk_opt
                .as_ref()
                .map(|_| effects_bypass.load(Ordering::Acquire));
            let prepared = if let Some((mut raw, normalize, stem)) = raw_chunk_opt {
                #[cfg(all(test, windows))]
                effects_pump_test_point(EffectsPumpTestPoint::Raw);
                if snap_next_normalize_gain
                    || last_processed_normalize_stream != Some(raw.stream_index)
                    || pending_normalize_stream == Some(raw.stream_index)
                {
                    normalize_gain_ramp.snap_to_target(normalize.gain as f32);
                    snap_next_normalize_gain = false;
                }
                last_processed_normalize_stream = Some(raw.stream_index);
                pending_normalize_stream = None;

                // ── Time stretch → normalize gain → VST process_block (mutex 解放中) ──
                epoch_trace.first(0, &raw.samples, raw.pts_secs, 1.0, sample_rate);
                // Stem replacement changes PCM only, before stretching and outside both locks.
                #[cfg(all(test, windows))]
                let stem_started = std::time::Instant::now();
                if let Err(failed) = stem_mixer.process(
                    &mut raw.samples,
                    raw.pts_secs,
                    raw.stream_index,
                    raw.seek_serial,
                    &stem,
                ) {
                    if clock
                        .stem_playback
                        .table
                        .fail_if_current(raw.stream_index, &failed)
                    {
                        crate::logger::log(
                            "audio-pump: stem decode failed; continuing original audio",
                        );
                    }
                }
                #[cfg(all(test, windows))]
                effects_pump_test_point(EffectsPumpTestPoint::StemMixed {
                    elapsed: stem_started.elapsed(),
                    serial: raw.seek_serial,
                });

                let playback_speed = clock.playback_speed();
                let mut stretched =
                    time_stretcher.process(&raw.samples, raw.duration_secs, playback_speed);
                // 音量ノーマライズの線形ゲイン (Phase 2-A): VST3 入力前に掛ける。
                // VST3 (Pro-L2 等) が「-14 LUFS に揃った入力」を見られるよう前段に置く。
                // 目標変更は dB 空間で ramp する。測定前待機からの解除時は上の
                // `snap_to_target` により、最初の可聴 chunk から仮 gain で始まる。
                normalize_gain_ramp.apply_to_samples_with_db(
                    &mut stretched.samples,
                    normalize.gain as f32,
                    &mut normalize_frame_db,
                );
                let block = BoostBlock {
                    serial: raw.seek_serial,
                    stream: raw.stream_index,
                    pts: raw.pts_secs + stretched.source_offset_secs,
                    source_rate: stretched.source_secs_per_output_sec,
                    source: normalize.boost,
                    level: clock.normalize_boost_level.get(),
                };
                Some((stretched, block, true))
            } else if let Some(serial) = eos_ready_serial {
                normalize_boost.take_tail(serial).map(|(block, db)| {
                    normalize_frame_db.clear();
                    normalize_frame_db.push(db);
                    (
                        StretchedAudio {
                            samples: vec![0.0; normalize_boost.latency_frames() * 2],
                            source_secs_per_output_sec: block.source_rate,
                            source_offset_secs: 0.0,
                        },
                        block,
                        false,
                    )
                })
            } else {
                None
            };
            let untrimmed = if let Some((mut stretched, block, real)) = prepared {
                if stretched.samples.is_empty() {
                    continue;
                }
                #[cfg(windows)]
                let block_effects_bypassed = if real {
                    raw_effects_bypassed.unwrap()
                } else {
                    let live_bypassed = effects_bypass.load(Ordering::Acquire);
                    let bypassed = live_bypassed || last_block_effects_bypassed;
                    tail_effects_bypassed = Some(bypassed);
                    bypassed
                };
                #[cfg(all(test, windows))]
                if !real {
                    effects_pump_test_point(EffectsPumpTestPoint::BoostTail);
                }
                normalize_boost.process(&mut stretched.samples, &normalize_frame_db, block, real);
                #[cfg(windows)]
                {
                    let restoring = real
                        && effects_restore_needed(
                            &mut effects_history,
                            block.serial,
                            block_effects_bypassed,
                        );
                    if restoring
                        && !cancel.load(Ordering::Acquire)
                        && let Some(crate::video::dsp::coordinator::LocalBlockMode::Dsp(permit)) =
                            block_mode.as_ref()
                    {
                        let (user_error, sound_error) = reset_local_audio_effects(
                            permit,
                            dsp_bridge.as_ref(),
                            effetune_slot.as_deref(),
                            block.serial,
                            &cancel,
                        );
                        if let Some(error) = user_error {
                            crate::logger::log(format!(
                                "[VST3] CRITICAL: reset_plugins_sync failed: {error}; effects restore reset failed; old effect history may remain briefly"
                            ));
                        }
                        if let Some((generation, error)) = sound_error {
                            effetune_reset_failed_serial = Some(block.serial);
                            if let Some(slot) = effetune_slot.as_ref() {
                                slot.report_failure_once(
                                    generation,
                                    crate::effetune::EffetuneFailure::ProcessFailed(format!(
                                        "effects restore reset: {error}"
                                    )),
                                );
                            }
                        }
                        effetune_input_limiter.reset();
                    }
                    if real {
                        last_block_effects_bypassed = block_effects_bypassed;
                    }
                }
                #[cfg(windows)]
                let mut user_applied = None;
                #[cfg(windows)]
                let (output_samples, mut current_pdc_latency_secs): (
                    Vec<f32>,
                    f64,
                ) = if let Some(b) = &dsp_bridge {
                    if dsp_allowed
                        && !block_effects_bypassed
                        && b.is_enabled()
                        && b.active_slot_count() > 0
                        && (real
                            || last_real_stages
                                .user
                                .is_some_and(|latency| latency == b.total_latency_samples()))
                    {
                        fx_out.resize(stretched.samples.len(), 0.0);
                        let process_result = b.process_block(&stretched.samples, &mut fx_out);
                        let success = process_result.is_ok();
                        if success {
                            // 連続成功カウンタを進め、`HEALTHY_RESET` 回連続成功でようやく
                            // 失敗カウンタをリセット (= partial desync 中の偶発 Ok で counter が
                            // 不当にゼロ戻りするのを防ぐ)
                            vst3_consecutive_successes =
                                vst3_consecutive_successes.saturating_add(1);
                            if vst3_consecutive_successes >= VST3_HEALTHY_RESET {
                                vst3_consecutive_failures = 0;
                            }
                            let total_lat_samples = b.total_latency_samples();
                            user_applied = Some(total_lat_samples);
                            let lat_secs = if total_lat_samples > 0 {
                                total_lat_samples as f64 / sample_rate as f64
                            } else {
                                0.0
                            };
                            (fx_out.clone(), lat_secs)
                        } else {
                            // T07 (v0.9.0): VST3 process_block 失敗時の dry fallback
                            // を **plugin PDC=0** にする。旧コードは
                            // VST latency を残したまま dry サンプルを流していたので、
                            // dry にも PDC 補正が掛かって timing がずれていた。
                            // 連続失敗カウンタを進めて、閾値に達したら auto-disable。
                            vst3_consecutive_failures = vst3_consecutive_failures.saturating_add(1);
                            vst3_consecutive_successes = 0;
                            // ログ rate-limit: 最初の失敗と 10 回ごとに出す
                            if vst3_consecutive_failures == 1 || vst3_consecutive_failures % 10 == 0
                            {
                                crate::logger::log(format!(
                                    "vst3 process_block failed (consecutive #{}): {}",
                                    vst3_consecutive_failures,
                                    process_result.unwrap_err()
                                ));
                            }
                            // T07 (v0.9.0) Codex P1 round 3 反映: 閾値 trigger は `>=` を使う +
                            // chain が現に enabled なときだけ disable を呼ぶ + 呼んだら counter を
                            // 0 にリセットする。
                            //
                            // `==` だけだと:
                            //   1. failures が threshold (3) に到達 → disable
                            //   2. ユーザーが GUI から re-enable
                            //   3. 次の失敗で counter が threshold+1 に → `==` を満たさず
                            //      二度と auto-disable が走らない
                            // という穴ができる。`>=` + counter reset で再 enable 後も正しく動く。
                            if vst3_consecutive_failures >= VST3_CONSECUTIVE_FAILURE_DISABLE
                                && b.is_enabled()
                            {
                                crate::logger::log(format!(
                                    "vst3 process_block has failed {} consecutive times; \
                                 auto-disabling VST3 chain for this session",
                                    vst3_consecutive_failures
                                ));
                                b.disable_with_reason(Some(format!(
                                "VST3 chain wedged after {} consecutive process_block failures; auto-disabled for this session",
                                vst3_consecutive_failures
                            )));
                                vst3_consecutive_failures = 0;
                            }
                            // 注 (Codex P1 round 3 限界事項): HEALTHY_RESET の hysteresis は
                            // 「N 回 Ok 連続 → 正常復帰」と heuristic 判定する。pipe-pairing drift
                            // (= tail of previous + head of current の偶発 Ok 連発) は構造的に
                            // 検出できない。完全な解決には bridge との discard/reset handshake が
                            // 必要で v0.10 で導入予定。drift 継続なら結局再 fail → 再 disable で
                            // 救う。
                            (stretched.samples.clone(), 0.0)
                        }
                    } else {
                        // bridge は enable だが active slot が無い: dry 通過。
                        // active slot 不在のフレームは "成功でも失敗でもない"。counter は
                        // そのまま (= 一度 wedge 警告状態に入ったらユーザーが GUI で
                        // bypass を切る/再有効化するまで保つ)。
                        (stretched.samples.clone(), 0.0)
                    }
                } else {
                    // dsp_bridge ハンドル自体が無い: VST3 サポートが無効化されている。
                    vst3_consecutive_failures = 0;
                    vst3_consecutive_successes = 0;
                    (stretched.samples.clone(), 0.0)
                };
                #[cfg(not(windows))]
                let (mut output_samples, mut current_pdc_latency_secs): (
                    Vec<f32>,
                    f64,
                ) = (stretched.samples.clone(), 0.0);

                epoch_trace.first(
                    1,
                    &output_samples,
                    block.pts
                        - (current_pdc_latency_secs + normalize_boost.latency_secs())
                            * stretched.source_secs_per_output_sec,
                    stretched.source_secs_per_output_sec,
                    sample_rate,
                );

                #[cfg(windows)]
                let mut sound_applied = None;
                #[cfg(all(test, windows))]
                let mut sound_processed_for_test = false;
                #[cfg(windows)]
                let user_latency_secs = current_pdc_latency_secs;
                #[cfg(windows)]
                let mut applied_effetune_latency_secs = 0.0;
                #[cfg(windows)]
                if dsp_allowed
                    && !block_effects_bypassed
                    && let Some(slot) = effetune_slot.as_ref()
                {
                    if let Some((generation, bridge)) = slot.snapshot() {
                        let mut sound_latency_samples = bridge.total_latency_samples();
                        if effetune_reset_failed_serial != Some(block.serial)
                            && (real
                                || (last_real_stages.sound
                                    == Some((generation, sound_latency_samples))
                                    && !slot.is_stale()))
                        {
                            let mut effetune_latency_secs =
                                sound_latency_samples as f64 / sample_rate as f64;
                            let mut admission =
                                slot.admit(current_pdc_latency_secs, effetune_latency_secs);
                            let recovering = real && admission.is_ok() && slot.is_stale();
                            let recovery = if recovering {
                                slot.reset_if_admitted(
                                    current_pdc_latency_secs,
                                    effetune_latency_secs,
                                    || bridge.try_reset_plugins_sync(),
                                )
                                .map(|_| ())
                            } else {
                                Ok(())
                            };
                            if recovering && recovery.is_ok() {
                                // Reset may publish a new latency. Re-admit once, without another reset.
                                sound_latency_samples = bridge.total_latency_samples();
                                effetune_latency_secs =
                                    sound_latency_samples as f64 / sample_rate as f64;
                                admission =
                                    slot.admit(current_pdc_latency_secs, effetune_latency_secs);
                            }
                            if let Err(error) = &recovery {
                                effetune_reset_failed_serial = Some(block.serial);
                                slot.report_failure_once(
                                    generation,
                                    crate::effetune::EffetuneFailure::ProcessFailed(format!(
                                        "latency recovery reset: {error}"
                                    )),
                                );
                            }
                            match (admission, recovery) {
                                (Err(_), _) | (_, Err(_)) => {}
                                (Ok(()), Ok(())) => {
                                    effetune_out.resize(output_samples.len(), 0.0);
                                    let (input, input_latency_secs) = effetune_input_limiter
                                        .prepare(
                                            &output_samples,
                                            generation,
                                            slot.pre_limiter_enabled(),
                                        );
                                    match bridge.process_block(input, &mut effetune_out) {
                                        Ok(()) => {
                                            #[cfg(test)]
                                            {
                                                sound_processed_for_test = bridge.is_enabled()
                                                    && bridge.active_slot_count() > 0;
                                            }
                                            sound_applied =
                                                Some((generation, sound_latency_samples));
                                            effetune_health.succeeded();
                                            applied_effetune_latency_secs =
                                                effetune_latency_secs + input_latency_secs;
                                        }
                                        Err(error) => {
                                            let threshold_reached = effetune_health.failed();
                                            let failures = effetune_health.failure_count();
                                            if failures == 1 || failures % 10 == 0 {
                                                crate::logger::log(format!(
                                                    "EffeTune process_block failed (consecutive #{}): {error}",
                                                    failures
                                                ));
                                            }
                                            if threshold_reached {
                                                slot.report_failure_once(
                                                    generation,
                                                    crate::effetune::EffetuneFailure::ProcessFailed(
                                                        error,
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        effetune_health = crate::effetune::composition::StageHealth::default();
                    }
                }

                #[cfg(all(test, windows))]
                effects_pump_test_point(EffectsPumpTestPoint::DspStages {
                    user: user_applied.is_some(),
                    sound: sound_processed_for_test,
                });
                #[cfg(windows)]
                let effetune_applied = sound_applied.is_some();
                #[cfg(windows)]
                let effetune_generation = sound_applied.map(|(generation, _)| generation);
                #[cfg(windows)]
                if !effetune_applied && !block_effects_bypassed {
                    effetune_input_limiter.reset();
                }

                #[cfg(windows)]
                let (mut output_samples, reusable_effetune_out, composition) =
                    crate::effetune::composition::compose_samples(
                        output_samples,
                        effetune_out,
                        user_latency_secs,
                        effetune_applied,
                        applied_effetune_latency_secs,
                        effetune_generation,
                    );
                #[cfg(windows)]
                {
                    effetune_out = reusable_effetune_out;
                    if real {
                        last_real_stages = AppliedAudioStages {
                            user: user_applied,
                            sound: sound_applied,
                            plugin_latency_secs: composition.plugin_latency_secs,
                        };
                    }
                    // EOS keeps the last real block's timestamp correction,
                    // independently of which stages can process the drain.
                    current_pdc_latency_secs = last_real_stages.plugin_latency_secs;
                }

                epoch_trace.first(
                    2,
                    &output_samples,
                    block.pts
                        - (current_pdc_latency_secs + normalize_boost.latency_secs())
                            * stretched.source_secs_per_output_sec,
                    stretched.source_secs_per_output_sec,
                    sample_rate,
                );

                let pre_limiter_gain = clock.pre_limiter_gain();
                if pre_limiter_gain > 1.0 {
                    for sample in &mut output_samples {
                        *sample *= pre_limiter_gain;
                    }
                }
                // The final output delay is always present, independent of effects/gain.
                if safety_limiter.process_block(&mut output_samples) {
                    clock.mark_limiter_ceiling_hit();
                }
                current_pdc_latency_secs +=
                    safety_limiter.latency_secs() + normalize_boost.latency_secs();

                // ── chunk metadata 計算 ──
                // latency は output 秒で発生するため、source timeline に換算する。
                let duration_secs = output_samples.len() as f64 / samples_per_sec;
                let source_secs_per_output_sec = if duration_secs > 0.0 {
                    stretched.source_secs_per_output_sec
                } else {
                    block.source_rate
                };
                let (audible_pts_secs, current_latency_source_secs) = audible_pts_after_latency(
                    block.pts,
                    current_pdc_latency_secs,
                    source_secs_per_output_sec,
                );

                let full_chunk = ProcessedChunk {
                    samples: output_samples,
                    audible_pts_secs,
                    duration_secs,
                    source_secs_per_output_sec,
                    seek_serial: block.serial,
                    pdc_latency_secs_at_process: current_latency_source_secs,
                    #[cfg(windows)]
                    effetune_generation: composition.effetune_generation,
                    #[cfg(not(windows))]
                    effetune_generation: None,
                };
                #[cfg(windows)]
                let (effect_frames, pre_frames) = if effetune_applied {
                    let pre_frames = effetune_input_limiter.limiter.lookahead_frames;
                    (
                        ((applied_effetune_latency_secs * sample_rate as f64).round() as usize)
                            .saturating_sub(pre_frames),
                        pre_frames,
                    )
                } else {
                    (0, 0)
                };
                #[cfg(not(windows))]
                let (effect_frames, pre_frames) = (0, 0);
                dsp_tail.capture(
                    &full_chunk,
                    effect_frames,
                    pre_frames,
                    safety_limiter.lookahead_frames,
                    pre_limiter_gain,
                );
                if !real {
                    epoch_trace.drained_frames += full_chunk.samples.len() / 2;
                }
                full_chunk
            } else {
                if current_processed_secs >= TARGET_PROCESSED_SECS {
                    break;
                }
                // Read completion before checking the channel: after Decoded, this
                // generation cannot send another real frame. A seek resets the owner.
                let eos_serial = clock.current_seek_serial();
                dsp_tail.discard_stale(eos_serial);
                if eos_ready_serial == Some(eos_serial) {
                    if clock.begin_audio_tail(eos_serial) {
                        #[cfg(windows)]
                        {
                            let bypassed = *tail_effects_bypassed
                                .get_or_insert_with(|| effects_bypass.load(Ordering::Acquire));
                            dsp_tail.start_local(eos_serial, bypassed);
                            #[cfg(test)]
                            effects_pump_test_point(EffectsPumpTestPoint::TailStarted);
                        }
                        #[cfg(not(windows))]
                        dsp_tail.start(eos_serial);
                        audio_epoch_event(
                            "drain_begin",
                            eos_serial,
                            &[("sample_rate", serde_json::Value::from(sample_rate))],
                        );
                    }
                }
                let next = dsp_tail.next(
                    sample_rate,
                    &mut effetune_input_limiter,
                    &mut safety_limiter,
                    {
                        #[cfg(windows)]
                        {
                            effetune_slot
                                .as_ref()
                                .is_some_and(|slot| slot.pre_limiter_enabled())
                        }
                        #[cfg(not(windows))]
                        {
                            false
                        }
                    },
                    |generation, latency_frames, input, output| {
                        #[cfg(windows)]
                        {
                            if tail_effects_bypassed.unwrap_or(false)
                                || !local_tail_dsp_allowed(dsp_allowed, eos_serial, &clock, &cancel)
                            {
                                return false;
                            }
                            let Some(slot) = effetune_slot.as_ref() else {
                                return false;
                            };
                            let Some((live_generation, bridge)) = slot.snapshot() else {
                                return false;
                            };
                            let user_secs =
                                local_user_latency_secs(dsp_bridge.as_ref(), sample_rate as f64);
                            let sound_latency = bridge.total_latency_samples();
                            if !slot
                                .tail_allowed(user_secs, sound_latency as f64 / sample_rate as f64)
                            {
                                return false;
                            }
                            if live_generation != generation
                                || !bridge.is_enabled()
                                || bridge.active_slot_count() == 0
                                || sound_latency as usize != latency_frames
                            {
                                return false;
                            }
                            match bridge.process_block(input, output) {
                                Ok(()) => {
                                    effetune_health.succeeded();
                                    true
                                }
                                Err(error) => {
                                    let threshold_reached = effetune_health.failed();
                                    crate::logger::log(format!(
                                        "EffeTune EOS tail process failed: {error}"
                                    ));
                                    if threshold_reached {
                                        slot.report_failure_once(
                                            generation,
                                            crate::effetune::EffetuneFailure::ProcessFailed(error),
                                        );
                                    }
                                    false
                                }
                            }
                        }
                        #[cfg(not(windows))]
                        {
                            let _ = (generation, latency_frames, input, output);
                            false
                        }
                    },
                    || clock.mark_limiter_ceiling_hit(),
                );
                let Some(chunk) = next else {
                    if dsp_tail.complete() {
                        if complete_audio_tail_and_wake(&clock, eos_serial, &engine_event_tx) {
                            audio_epoch_event(
                                "drain_complete",
                                eos_serial,
                                &[
                                    (
                                        "drained_frames",
                                        serde_json::Value::from(epoch_trace.drained_frames),
                                    ),
                                    ("sample_rate", serde_json::Value::from(sample_rate)),
                                ],
                            );
                        }
                    }
                    break;
                };
                epoch_trace.drained_frames += chunk.samples.len() / 2;
                chunk
            };
            let current_latency_source_secs = untrimmed.pdc_latency_secs_at_process;
            let source_secs_per_output_sec = untrimmed.source_secs_per_output_sec;
            let mut samples = untrimmed.samples;
            let (trim_frames, chunk_audible_pts) = pre_target_trim.trim(
                samples.len() / 2,
                untrimmed.audible_pts_secs,
                current_latency_source_secs,
                source_secs_per_output_sec,
                sample_rate,
            );
            samples.drain(..trim_frames * 2);
            if samples.is_empty() {
                continue; // 全 trim で空になった (= 通常ありえないが防御)
            }
            let chunk_duration = samples.len() as f64 / samples_per_sec;
            let chunk = ProcessedChunk {
                samples,
                audible_pts_secs: chunk_audible_pts,
                duration_secs: chunk_duration,
                source_secs_per_output_sec,
                seek_serial: untrimmed.seek_serial,
                pdc_latency_secs_at_process: current_latency_source_secs,
                effetune_generation: untrimmed.effetune_generation,
            };
            epoch_trace.first(
                3,
                &chunk.samples,
                chunk.audible_pts_secs,
                chunk.source_secs_per_output_sec,
                sample_rate,
            );
            #[cfg(feature = "test-script")]
            let processed_frequency_hz =
                estimate_processed_frequency_hz(&chunk.samples, sample_rate);

            #[cfg(all(test, windows))]
            if matches!(
                block_mode.as_ref(),
                Some(crate::video::dsp::coordinator::LocalBlockMode::Dry(_))
            ) && let Some(hook) = dsp_control
                .as_ref()
                .and_then(|control| control.before_dry_commit.as_ref())
            {
                hook();
            }
            // Dry commits hold the coordinator's ownership lock through the queue push.
            // A grant after dequeue therefore either invalidates this block or follows it.
            #[cfg(test)]
            {
                let gate = buffer.lock().unwrap().before_pump_commit_for_test.take();
                if let Some(gate) = gate {
                    gate.entered.send(()).unwrap();
                    gate.proceed.recv().unwrap();
                }
            }
            let mut cap_exceeded = None;
            let mut latency_change = None;
            let commit = || {
                let mut buf = buffer.lock().unwrap();
                if buf.revoked
                    || cancel.load(Ordering::Acquire)
                    || !processed_chunk_matches_live_seek(
                        chunk.seek_serial,
                        target_serial,
                        buf.pump_seek_serial,
                        clock.current_seek_serial(),
                    )
                {
                    return false;
                }
                // ── cap exceedance check (Codex P2-3): 単 chunk が処理済 cap を超える ──
                // AAC/Opus 等は 23ms/frame なので通常は cap=100ms に余裕。長い frame
                // (= 一部の独自エンコード) では cap を一時的に超える可能性があるので
                // ログだけ出して push する (= 分割は将来課題)。
                let cur_processed_secs: f64 =
                    buf.processed.iter().map(|c| c.duration_secs).sum::<f64>()
                        + remaining_first_chunk_secs(&buf);
                if cur_processed_secs + chunk.duration_secs > TARGET_PROCESSED_SECS * 1.5 {
                    cap_exceeded = Some((cur_processed_secs, chunk.duration_secs));
                }
                // PDC latency 変化のログ + 同期 (= 既存挙動、chunk metadata だが
                // global pdc_latency_secs も維持)
                if (buf.pdc_latency_secs - current_latency_source_secs).abs() > 1e-6 {
                    latency_change = Some((buf.pdc_latency_secs, current_latency_source_secs));
                    buf.pdc_latency_secs = current_latency_source_secs;
                }
                #[cfg(feature = "test-script")]
                {
                    buf.last_processed_frequency_hz = processed_frequency_hz;
                }
                buf.processed.push_back(chunk);
                #[cfg(test)]
                if let Some(tx) = &buf.pump_commit_for_test {
                    let _ = tx.try_send(());
                }
                true
            };
            #[cfg(windows)]
            let committed = match block_mode.as_ref() {
                Some(crate::video::dsp::coordinator::LocalBlockMode::Dry(dry)) => {
                    dry.commit_if_current(commit)
                }
                Some(crate::video::dsp::coordinator::LocalBlockMode::Dsp(_)) | None => commit(),
                Some(crate::video::dsp::coordinator::LocalBlockMode::Acquiring) => unreachable!(),
            };
            #[cfg(not(windows))]
            let committed = commit();
            if !committed {
                continue;
            }
            if let Some((processed_secs, chunk_secs)) = cap_exceeded {
                crate::logger::log(format!(
                    "[audio-pump] processed cap exceeded: {processed_secs:.3}s + {chunk_secs:.3}s > {:.3}s target \
                     (chunk too large to fit; EQ latency briefly elevated)",
                    TARGET_PROCESSED_SECS,
                ));
            }
            if let Some((old_latency, new_latency)) = latency_change {
                crate::logger::log(format!(
                    "Audio latency changed: {:.3}ms -> {:.3}ms source-time",
                    old_latency * 1000.0,
                    new_latency * 1000.0
                ));
            }
        }

        // ── publish_buffer_secs + BufferReady emit ──
        // BufferReady は **processed のみ** で判定 (Codex P1-2、raw を含めない)。
        // pts は **next_audible_pts** = `processed.front().audible_pts + drain_offset/sps`
        // を使う (Codex P1-1 反映、2026-05): seek 直後 next_pts_secs は input pts のまま
        // なので、PDC 適用後の audible 値を渡さないと engine の audio_anchor が
        // target-pdc に固定される。
        //
        // **Codex P1 修正 (2026-05-01)**: BufferReady の audio_anchor は
        // user-requested target を下限にする。seek 後の audio は target まで trim 済み
        // なので通常 audible ≈ target だが、PDC > 0 などで audible が target
        // より前に見えるケースを `pump_anchor_target_secs` との **max** で吸収する:
        //   - precise seek: audible ≈ target → max(audible, target) ≈ target
        //   - PDC 等で audible < target → max は target. anchor が target で固定
        //   - 失敗 / 初期 open: pump_anchor_target = None → audible 単独 (既存挙動)
        //   - BufferStarved (再 buffering): audible は再生位置 >> 旧 target → audible 採用
        let mut wake_buffer_ready = false;
        let publication_guard = buffer.lock().unwrap();
        if publication_guard.revoked {
            break;
        }
        let (processed_secs, cur_audible_pts, cur_serial, pending_at_head, stem_enabled) = {
            let buf = &*publication_guard;
            publish_buffer_secs(&buf, &clock);
            let secs: f64 = buf.processed.iter().map(|c| c.duration_secs).sum::<f64>()
                + remaining_first_chunk_secs(&buf);
            let audible = if let Some(first) = buf.processed.front() {
                first.audible_pts_secs
                    + (buf.drain_offset_in_first as f64 / buf.samples_per_sec)
                        * first.source_secs_per_output_sec
            } else {
                buf.next_pts_secs
            };
            let (pending_at_head, stem_enabled) = if let Some(raw) = buf.raw_pending.front() {
                match pump_head(&clock, raw.stream_index, |_, levels| levels.enabled) {
                    PumpHead::Proceed(_, enabled) => (false, enabled),
                    PumpHead::WaitNormalize | PumpHead::WaitStem => (true, false),
                }
            } else {
                (false, clock.stem_playback.levels.snapshot().enabled)
            };
            (
                secs,
                audible,
                buf.pump_seek_serial,
                pending_at_head,
                stem_enabled,
            )
        };
        // 音声実長が閾値未満のファイル (0.1 秒未満の SFX 等 / 極短音声トラックの動画) は
        // processed がこの閾値に永久に届かず、BufferReady が一度も emit されないまま
        // Buffering 固着する (再生開始不能)。demux がファイル全体を読み切っている
        // (`is_demux_exhausted`) ならこれ以上 processed が増える見込みは無いので、残量に
        // 関わらず readiness を通知する (review-v2.3.0 P2-6)。post-seek で末尾間際に
        // 到達した場合も同様 (残り実データが閾値未満でも開始してよい)。
        if !pending_at_head
            && (audio_ready_with_boost(
                processed_secs,
                sample_rate,
                normalize_boost.latency_secs(),
                time_stretcher.input_delay_output_secs(),
            ) || (clock.is_demux_exhausted()
                && (!stem_enabled
                    || (clock.audio_decode_finished(cur_serial)
                        && rx.is_empty()
                        && deferred_frame.is_none()))))
        {
            // T15 (Codex R-VENG-001): BufferReady を **engine が待っている state でのみ** 送る。
            // 旧コードは Playing 中も pump loop ごと (audio frame rate ≈ 100-200Hz) に
            // BufferReady を try_send していた。engine 側はそれを epoch < current 早期 return
            // で no-op 処理するが、64-cap bounded lane を埋めてしまい、UI stall 中に
            // `SeekCompleted` / `FirstFrameReady` 等 one-shot critical event が
            // `try_send` → `Full` で **silently drop** される race を作っていた
            // (= state が Seeking で固着し audio mute する症状)。
            //
            // BufferReady は readiness latch を埋める edge-style gate。engine が **Buffering
            // または Loading** で待っているときだけ意味がある:
            //   - Loading: 起動直後 / 動画切替直後。FirstFrameReady と並行して latch を埋める
            //   - Buffering: post-seek の readiness 待ち、open 後の autoplay 等
            //   - Seeking: ❌ 含めない (Codex P1 2026-05-16)。`SeekCompleted` 受領で engine は
            //     latch を reset しつつ Buffering に遷移するため、Seeking 中の BufferReady は
            //     latch を「埋めて即 reset」される dead write。むしろ lane を浪費して
            //     SeekCompleted の前で詰まらせる原因になる
            //   - Playing/Paused/Eof: ❌ 含めない (latch 既セット or 不要、handler 早期 return)
            //
            // 再 buffering (`BufferStarved → Buffering`) は現状 production code で
            // BufferStarved 発火経路がないため (v0.9.0 時点で enum 定義 + handler + tests
            // のみ)、再 open 不要。将来 BufferStarved を実装する場合はその時点で本 gate も
            // 見直す。
            //
            // さらに stale-epoch check: `cur_serial != clock.current_seek_serial()` (= pump
            // が新世代 seek を観測する前に古い世代の processed buffer を見ている) のときは
            // 送らない。engine 側 `epoch < current_seek_epoch` で discard される dead event を
            // sender で先に弾く (lane の節約)。
            let engine_st = engine_state.load(Ordering::Acquire);
            let engine_waiting_for_ready =
                matches!(engine_st, state_code::LOADING | state_code::BUFFERING);
            let live_serial = clock.current_seek_serial();
            if engine_waiting_for_ready && cur_serial == live_serial {
                let report_pts = match pump_anchor_target_secs {
                    Some(target) => cur_audible_pts.max(target),
                    None => cur_audible_pts,
                };
                wake_buffer_ready = engine_event_tx
                    .try_send_without_wake(crate::video::engine::EngineEvent::Audio(
                        crate::video::engine::state::AudioEvent::BufferReady {
                            epoch: cur_serial,
                            pts: report_pts,
                            wall_now: std::time::Instant::now(),
                        },
                    ))
                    .is_ok();
            }
        }

        // ── A/V drift instrumentation: 1Hz snapshot + edge JSONL emit (Codex P1 ① 反映) ──
        // RT callback は atomic を書くだけ。実際の `perf::event` (= JSON 構築 + writer
        // mutex) は pump スレッドのここでまとめる。callback への影響ゼロ。
        // The callback publishes this pair under the same existing buffer lock. Copy only;
        // formatting/logging after unlocking keeps the serial and PTS coherent and RT-safe.
        drop(publication_guard);
        #[cfg(all(test, windows))]
        effects_pump_test_point(EffectsPumpTestPoint::HeadChecked);
        if wake_buffer_ready {
            engine_event_tx.wake_ui();
        }
        let first_output = {
            let _buf = buffer.lock().unwrap();
            let serial = diagnostics.first_output_serial.load(Ordering::Acquire);
            (serial != u64::MAX && serial != logged_first_output_serial).then(|| {
                (
                    serial,
                    f64::from_bits(diagnostics.first_output_pts_bits.load(Ordering::Relaxed)),
                )
            })
        };
        if let Some((serial, pts)) = first_output {
            logged_first_output_serial = serial;
            audio_epoch_event(
                "first_device_output",
                serial,
                &[
                    ("pts", serde_json::Value::from(pts)),
                    ("stream_id", diagnostics.stream_id().into()),
                    ("request_id", diagnostics.request_id().into()),
                    ("sample_rate", serde_json::Value::from(sample_rate)),
                ],
            );
        }

        if crate::perf::is_enabled() {
            let log_now = std::time::Instant::now();
            let stream_id = diagnostics.stream_id();
            let request_id = diagnostics.request_id();

            // (1) 1Hz snapshot: underrun 状態 / 直近 1 秒の silence ms / バッファ残量
            if log_now.duration_since(last_diag_log_at) >= std::time::Duration::from_secs(1) {
                let cur_underrun = diagnostics.audio_underrun_active.load(Ordering::Acquire);
                let silence_total = diagnostics
                    .audio_silence_samples_total
                    .load(Ordering::Acquire);
                let silence_delta_samples = silence_total.saturating_sub(last_silence_total_logged);
                last_silence_total_logged = silence_total;
                let silence_delta_ms = (silence_delta_samples as f64 / samples_per_sec) * 1000.0;
                let callback_count = diagnostics.callback_count.load(Ordering::Acquire);
                let callback_count_delta =
                    callback_count.saturating_sub(last_callback_count_logged);
                last_callback_count_logged = callback_count;
                let callback_late_count = diagnostics.callback_late_count.load(Ordering::Acquire);
                let callback_late_count_delta =
                    callback_late_count.saturating_sub(last_callback_late_count_logged);
                last_callback_late_count_logged = callback_late_count;
                let underrun_begin_seq =
                    diagnostics.audio_underrun_begin_seq.load(Ordering::Acquire);
                let underrun_begin_delta =
                    underrun_begin_seq.saturating_sub(last_underrun_begin_seq_logged);
                last_underrun_begin_seq_logged = underrun_begin_seq;
                let underrun_end_seq = diagnostics.audio_underrun_end_seq.load(Ordering::Acquire);
                let underrun_end_delta =
                    underrun_end_seq.saturating_sub(last_underrun_end_seq_logged);
                last_underrun_end_seq_logged = underrun_end_seq;
                let (interval_max_ns, late_max_ns, lock_wait_max_ns, fill_max_ns) =
                    diagnostics.take_interval_maxima_ns();
                let mut fields = vec![
                    ("underrun_active", serde_json::Value::from(cur_underrun)),
                    (
                        "silence_ms_last_sec",
                        serde_json::Value::from(silence_delta_ms),
                    ),
                    ("processed_secs", serde_json::Value::from(processed_secs)),
                    (
                        "raw_pending_secs",
                        serde_json::Value::from(clock.audio_raw_pending_secs()),
                    ),
                    (
                        "audio_tx_queued_secs",
                        serde_json::Value::from(clock.audio_tx_queued_secs()),
                    ),
                    ("callback_count", serde_json::Value::from(callback_count)),
                    (
                        "callback_count_delta",
                        serde_json::Value::from(callback_count_delta),
                    ),
                    (
                        "callback_late_count",
                        serde_json::Value::from(callback_late_count),
                    ),
                    (
                        "callback_late_count_delta",
                        serde_json::Value::from(callback_late_count_delta),
                    ),
                    (
                        "callback_expected_period_ms",
                        serde_json::Value::from(
                            diagnostics
                                .callback_expected_period_ns
                                .load(Ordering::Acquire) as f64
                                / 1.0e6,
                        ),
                    ),
                    (
                        "callback_interval_ms_latest",
                        serde_json::Value::from(
                            diagnostics
                                .callback_interval_latest_ns
                                .load(Ordering::Acquire) as f64
                                / 1.0e6,
                        ),
                    ),
                    (
                        "callback_latest_wall_ns",
                        serde_json::Value::from(
                            diagnostics.callback_latest_wall_ns.load(Ordering::Acquire),
                        ),
                    ),
                    (
                        "callback_interval_ms_max",
                        serde_json::Value::from(interval_max_ns as f64 / 1.0e6),
                    ),
                    (
                        "callback_late_ms_max",
                        serde_json::Value::from(late_max_ns as f64 / 1.0e6),
                    ),
                    (
                        "buffer_lock_wait_ms_max",
                        serde_json::Value::from(lock_wait_max_ns as f64 / 1.0e6),
                    ),
                    (
                        "fill_ms_max",
                        serde_json::Value::from(fill_max_ns as f64 / 1.0e6),
                    ),
                    (
                        "seek_serial",
                        serde_json::Value::from(
                            diagnostics.callback_seek_serial.load(Ordering::Acquire),
                        ),
                    ),
                    (
                        "engine_state",
                        serde_json::Value::from(
                            diagnostics.callback_engine_state.load(Ordering::Acquire),
                        ),
                    ),
                    ("stream_id", diagnostics.stream_id().into()),
                    ("request_id", diagnostics.request_id().into()),
                    (
                        "underrun_begin_seq",
                        serde_json::Value::from(underrun_begin_seq),
                    ),
                    (
                        "underrun_begin_delta",
                        serde_json::Value::from(underrun_begin_delta),
                    ),
                    (
                        "underrun_end_seq",
                        serde_json::Value::from(underrun_end_seq),
                    ),
                    (
                        "underrun_end_delta",
                        serde_json::Value::from(underrun_end_delta),
                    ),
                ];
                let written = diagnostics
                    .exclusive_written_frames_total
                    .load(Ordering::Relaxed);
                if clock.audio_output_request.get().is_some_and(|request| {
                    matches!(request.state(),
                    super::audio_device::OutputState::Ready { format, .. }
                        if format.backend == super::audio_device::BackendKind::WasapiExclusive)
                }) {
                    fields.push((
                        "written_frames_delta",
                        serde_json::Value::from(
                            written.saturating_sub(last_exclusive_written_frames),
                        ),
                    ));
                }
                last_exclusive_written_frames = written;
                crate::perf::event("audio_out", "snapshot", None, 0, &fields);
                last_diag_log_at = log_now;
            }

            // (2) underrun begin/end edge: callback 側が seq を bump しているので
            //     その変化を poll して即時 emit (50-200ms 解像度で取りたい)。
            let cur_begin_seq = diagnostics.audio_underrun_begin_seq.load(Ordering::Acquire);
            if cur_begin_seq != last_seen_underrun_begin_seq {
                let edge_delta = cur_begin_seq.saturating_sub(last_seen_underrun_begin_seq);
                last_seen_underrun_begin_seq = cur_begin_seq;
                let wall_ns = diagnostics
                    .audio_underrun_begin_wall_ns
                    .load(Ordering::Acquire);
                let edge_age_ms =
                    ((diagnostics.wall_ns_now().saturating_sub(wall_ns)) as f64) / 1.0e6;
                crate::perf::event(
                    "audio_out",
                    "underrun_begin",
                    None,
                    0,
                    &[
                        ("stream_id", stream_id.into()),
                        ("request_id", request_id.into()),
                        ("count", serde_json::Value::from(cur_begin_seq)),
                        ("delta", serde_json::Value::from(edge_delta)),
                        (
                            "seek_serial",
                            serde_json::Value::from(
                                diagnostics.callback_seek_serial.load(Ordering::Acquire),
                            ),
                        ),
                        (
                            "engine_state",
                            serde_json::Value::from(
                                diagnostics.callback_engine_state.load(Ordering::Acquire),
                            ),
                        ),
                        ("edge_wall_ns", serde_json::Value::from(wall_ns as i64)),
                        ("edge_age_ms", serde_json::Value::from(edge_age_ms)),
                    ],
                );
            }
            let cur_end_seq = diagnostics.audio_underrun_end_seq.load(Ordering::Acquire);
            if cur_end_seq != last_seen_underrun_end_seq {
                let edge_delta = cur_end_seq.saturating_sub(last_seen_underrun_end_seq);
                last_seen_underrun_end_seq = cur_end_seq;
                let wall_ns = diagnostics
                    .audio_underrun_end_wall_ns
                    .load(Ordering::Acquire);
                let edge_age_ms =
                    ((diagnostics.wall_ns_now().saturating_sub(wall_ns)) as f64) / 1.0e6;
                crate::perf::event(
                    "audio_out",
                    "underrun_end",
                    None,
                    0,
                    &[
                        ("stream_id", stream_id.into()),
                        ("request_id", request_id.into()),
                        ("count", serde_json::Value::from(cur_end_seq)),
                        ("delta", serde_json::Value::from(edge_delta)),
                        (
                            "seek_serial",
                            serde_json::Value::from(
                                diagnostics.callback_seek_serial.load(Ordering::Acquire),
                            ),
                        ),
                        (
                            "engine_state",
                            serde_json::Value::from(
                                diagnostics.callback_engine_state.load(Ordering::Acquire),
                            ),
                        ),
                        ("edge_wall_ns", serde_json::Value::from(wall_ns as i64)),
                        ("edge_age_ms", serde_json::Value::from(edge_age_ms)),
                    ],
                );
            }

            // (3) audio_pts_jump: callback 側で閾値判定済みのものだけ seq が上がる。
            let cur_jump_seq = diagnostics.audio_pts_jump_seq.load(Ordering::Acquire);
            if cur_jump_seq != last_seen_pts_jump_seq {
                let edge_delta = cur_jump_seq.saturating_sub(last_seen_pts_jump_seq);
                last_seen_pts_jump_seq = cur_jump_seq;
                let req = f64::from_bits(
                    diagnostics
                        .audio_pts_jump_requested_bits
                        .load(Ordering::Acquire),
                );
                let prev = f64::from_bits(
                    diagnostics
                        .audio_pts_jump_prev_now_bits
                        .load(Ordering::Acquire),
                );
                let after = f64::from_bits(
                    diagnostics
                        .audio_pts_jump_after_now_bits
                        .load(Ordering::Acquire),
                );
                let wall_ns = diagnostics.audio_pts_jump_wall_ns.load(Ordering::Acquire);
                let req_delta_ms = (req - prev) * 1000.0;
                let applied_delta_ms = (after - prev) * 1000.0;
                let edge_age_ms =
                    ((diagnostics.wall_ns_now().saturating_sub(wall_ns)) as f64) / 1.0e6;
                crate::perf::event(
                    "audio_out",
                    "audio_pts_jump",
                    None,
                    0,
                    &[
                        ("stream_id", stream_id.into()),
                        ("request_id", request_id.into()),
                        ("count", serde_json::Value::from(cur_jump_seq)),
                        ("delta", serde_json::Value::from(edge_delta)),
                        ("requested_pts", serde_json::Value::from(req)),
                        ("prev_now", serde_json::Value::from(prev)),
                        ("after_now", serde_json::Value::from(after)),
                        ("requested_delta_ms", serde_json::Value::from(req_delta_ms)),
                        (
                            "applied_delta_ms",
                            serde_json::Value::from(applied_delta_ms),
                        ),
                        ("edge_wall_ns", serde_json::Value::from(wall_ns as i64)),
                        ("edge_age_ms", serde_json::Value::from(edge_age_ms)),
                    ],
                );
            }
        }

        let device_errors = diagnostics.device_error_count.load(Ordering::Acquire);
        if device_errors != last_seen_device_error_count {
            let delta = device_errors.saturating_sub(last_seen_device_error_count);
            last_seen_device_error_count = device_errors;
            let category = diagnostics.device_error_category.load(Ordering::Acquire);
            crate::logger::log(format!(
                "cpal output stream error: category={} count={} delta={}",
                device_error_category_label(category),
                device_errors,
                delta
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "audio_out",
                    "device_error",
                    None,
                    0,
                    &[
                        ("stream_id", diagnostics.stream_id().into()),
                        ("request_id", diagnostics.request_id().into()),
                        (
                            "category",
                            serde_json::Value::from(device_error_category_label(category)),
                        ),
                        ("count", serde_json::Value::from(device_errors)),
                        ("delta", serde_json::Value::from(delta)),
                        (
                            "edge_wall_ns",
                            serde_json::Value::from(
                                diagnostics.device_error_wall_ns.load(Ordering::Acquire),
                            ),
                        ),
                    ],
                );
            }
        }
        let stale_seq = diagnostics.stale_clear_seq.load(Ordering::Acquire);
        if stale_seq != last_seen_stale_clear_seq {
            let stale_delta = stale_seq.saturating_sub(last_seen_stale_clear_seq);
            last_seen_stale_clear_seq = stale_seq;
            let pump_serial = diagnostics.stale_clear_pump_serial.load(Ordering::Acquire);
            let live_serial = diagnostics.stale_clear_live_serial.load(Ordering::Acquire);
            let processed_secs = f64::from_bits(
                diagnostics
                    .stale_clear_processed_secs_bits
                    .load(Ordering::Acquire),
            );
            let raw_pending_secs = f64::from_bits(
                diagnostics
                    .stale_clear_raw_pending_secs_bits
                    .load(Ordering::Acquire),
            );
            crate::logger::log(format!(
                "[audio-out] fill_output stale clear: count={stale_seq} delta={stale_delta} pump_serial={pump_serial} live_serial={live_serial} processed_secs={processed_secs:.3} raw_pending_secs={raw_pending_secs:.3}"
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "audio_out",
                    "fill_output_stale_clear",
                    None,
                    0,
                    &[
                        ("stream_id", diagnostics.stream_id().into()),
                        ("request_id", diagnostics.request_id().into()),
                        ("count", serde_json::Value::from(stale_seq)),
                        ("delta", serde_json::Value::from(stale_delta)),
                        ("pump_serial", serde_json::Value::from(pump_serial)),
                        ("live_serial", serde_json::Value::from(live_serial)),
                        ("processed_secs", serde_json::Value::from(processed_secs)),
                        (
                            "raw_pending_secs",
                            serde_json::Value::from(raw_pending_secs),
                        ),
                    ],
                );
            }
        }
        let pdc_seq = diagnostics.pdc_change_seq.load(Ordering::Acquire);
        if pdc_seq != last_seen_pdc_change_seq {
            let pdc_delta = pdc_seq.saturating_sub(last_seen_pdc_change_seq);
            last_seen_pdc_change_seq = pdc_seq;
            let delta_secs = f64::from_bits(
                diagnostics
                    .pdc_change_delta_secs_bits
                    .load(Ordering::Acquire),
            );
            let pts_secs =
                f64::from_bits(diagnostics.pdc_change_pts_secs_bits.load(Ordering::Acquire));
            crate::logger::log(format!(
                "[VST3 PDC] fill_output: count={pdc_seq} delta={pdc_delta} chunk latency change ({:+.1}ms) -> jump video clock to {:.3}s",
                delta_secs * 1000.0,
                pts_secs
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "audio_out",
                    "pdc_change",
                    None,
                    0,
                    &[
                        ("stream_id", diagnostics.stream_id().into()),
                        ("request_id", diagnostics.request_id().into()),
                        ("count", serde_json::Value::from(pdc_seq)),
                        ("delta", serde_json::Value::from(pdc_delta)),
                        ("delta_ms", serde_json::Value::from(delta_secs * 1000.0)),
                        ("pts", serde_json::Value::from(pts_secs)),
                    ],
                );
            }
        }
    }
    if let Some(request) = clock.audio_output_request.get() {
        request.lost(super::audio_device::OutputFailure::DecodeEnded);
    }
    {
        // Every exit retires this source's queues, including shutdown under back-pressure.
        let mut buf = buffer.lock().unwrap();
        buf.processed.clear();
        #[cfg(feature = "test-script")]
        {
            buf.last_processed_frequency_hz = None;
        }
        buf.raw_pending.clear();
        buf.drain_offset_in_first = 0;
        buf.pdc_latency_secs = 0.0;
        buf.pdc_latency_secs_applied = 0.0;
        buf.next_pts_secs = clock.now_secs();
        publish_buffer_secs(&buf, &clock);
        drop(buf);
        clock.reset_audio_bookkeeping_only();
        clock.mark_audio_inactive();
    }
    // ── 終了時の silence flush (= 既存) ──
    // T20 (Codex P2 2026-05-16): cancel が立っているときは flush_silence をスキップする。
    // `flush_silence(480, 10)` は 10 反復で各反復 200ms timeout = 最大 2 秒ブロック。
    // 通常終了 (= 動画 EOF / 停止) では tail silence を吐き切る価値があるが、cancel 経由
    // (= 動画切替 / Drop) では即 exit したいので skip。
    #[cfg(windows)]
    if !last_block_effects_bypassed
        && !cancel.load(Ordering::Acquire)
        && let Some(_flush_permit) = dsp_control
            .as_ref()
            .filter(|control| control.dsp_armed.load(Ordering::Acquire))
            .and_then(|control| {
                control
                    .chain
                    .coordinator
                    .local_permit(control.pump_instance)
            })
    {
        if let Some(b) = &dsp_bridge {
            if b.is_enabled() && b.active_slot_count() > 0 {
                b.flush_silence(480, 10);
            }
        }
        if let Some(slot) = effetune_slot.as_ref()
            && let Some((_, bridge)) = slot.snapshot()
        {
            let user_secs = local_user_latency_secs(dsp_bridge.as_ref(), sample_rate as f64);
            if bridge.is_enabled()
                && bridge.active_slot_count() > 0
                && slot.tail_allowed(
                    user_secs,
                    bridge.total_latency_samples() as f64 / sample_rate as f64,
                )
            {
                bridge.flush_silence(480, 10);
            }
        }
    }
    #[cfg(windows)]
    if let Some(control) = &dsp_control {
        control
            .chain
            .coordinator
            .end_local_pump(control.pump_instance);
    }
    crate::logger::log("audio-pump terminated");
}

fn processed_chunk_matches_live_seek(
    chunk_serial: u64,
    dequeued_serial: u64,
    pump_serial: u64,
    clock_serial: u64,
) -> bool {
    chunk_serial == dequeued_serial && chunk_serial == pump_serial && chunk_serial == clock_serial
}

// Fractional stretch carry (<1 frame) plus trim rounding (<=1 frame).
fn audio_ready_with_boost(
    processed: f64,
    rate: u32,
    boost_delay: f64,
    stretch_input_delay: f64,
) -> bool {
    let rate = rate as f64;
    let frames = (processed * rate).round();
    let threshold = READY_THRESHOLD_SECS * rate
        - (boost_delay * rate).round()
        - (stretch_input_delay * rate).round();
    frames + 2.0 >= threshold.max((MIN_AUDIO_READY_SECS * rate).round())
}

/// pre-target trim (Codex P1-1: 遅延の大きい plugin で早すぎる BufferReady を防ぐ)。
///
/// 遅延 N の経路では、最初の N 秒分の出力は delay line の無音になる。そのまま push すると
/// 無音で BufferReady が出て、時計の anchor も誤る。target より前の出力を先頭から捨てる。
///
/// 捨てる量は世代の最初のブロックで総フレーム数として 1 回決め、以後は残りを数える。
/// PTS と実フレーム数には 1 フレーム未満の差があり、ブロックごとに PTS から計算し直すと、
/// 切り終わりが次のブロックへ移っただけで 1 フレームずれる (§1.1377)。
/// 遅延の合計か速さが変わった時、または予想時刻より 2 出力フレームを超える空きがある時に決め直す。
#[derive(Clone, Copy)]
enum PreTargetTrim {
    None,
    Undecided {
        target: f64,
    },
    Remaining {
        target: f64,
        latency_frames: usize,
        speed: f64,
        frames: usize,
        next_audible_pts: f64,
    },
}

fn pre_target_frames(
    audible_pts: f64,
    target: f64,
    speed: f64,
    samples_per_sec: f64,
    channels: usize,
) -> usize {
    if audible_pts >= target - 1e-6 {
        return 0;
    }
    // Preserve the old interleaved-sample rounding before stereo alignment.
    (((target - audible_pts) / speed.max(1e-6) * samples_per_sec).round() as usize) / channels
}

impl PreTargetTrim {
    fn trim(
        &mut self,
        block_frames: usize,
        audible_pts: f64,
        latency_source_secs: f64,
        speed: f64,
        rate: u32,
    ) -> (usize, f64) {
        let latency_frames = (latency_source_secs / speed.max(1e-6) * rate as f64).round() as usize;
        let (target, remaining, expected_start) = match *self {
            Self::None => return (0, audible_pts),
            Self::Remaining {
                target,
                latency_frames: previous,
                speed: previous_speed,
                frames,
                next_audible_pts,
            } if previous == latency_frames
                && previous_speed == speed
                && audible_pts <= next_audible_pts + 2.0 / rate as f64 * speed =>
            {
                (target, frames, next_audible_pts)
            }
            Self::Undecided { target } | Self::Remaining { target, .. } => (
                target,
                pre_target_frames(audible_pts, target, speed, rate as f64 * 2.0, 2),
                audible_pts,
            ),
        };
        let cut = remaining.min(block_frames);
        *self = if cut < block_frames {
            Self::None
        } else {
            Self::Remaining {
                target,
                latency_frames,
                speed,
                frames: remaining - cut,
                next_audible_pts: expected_start + block_frames as f64 / rate as f64 * speed,
            }
        };
        (cut, audible_pts + cut as f64 / rate as f64 * speed)
    }
}

#[derive(Default, Clone, Copy)]
pub(crate) struct AppliedAudioStages {
    pub user: Option<u32>,
    pub sound: Option<(u64, u32)>,
    pub plugin_latency_secs: f64,
}

fn remaining_first_chunk_secs(buf: &AudioBuffer) -> f64 {
    if let Some(first) = buf.processed.front() {
        let consumed = buf.drain_offset_in_first as f64 / buf.samples_per_sec;
        // 完全 chunk の duration を一度引いて、残り部分だけ加える表現にすると複雑なので、
        // **front 全体は別途 sum() に含む前提で、消費分だけ引く**:
        // sum(duration_secs of all chunks) - drain_offset/samples_per_sec
        // 呼び出し元で `total_secs = sum() + remaining_first_chunk_secs(...)` となるよう、
        // ここでは負の補正値を返す (= 既に sum に含まれた drain_offset 相当を引く)。
        -consumed.min(first.duration_secs)
    } else {
        0.0
    }
}

/// PLAYING drain path 出口で呼ぶ silence/underrun 集計ヘルパー (RT-safe)。
///
/// ## 適用範囲 (Codex 5 巡目 P2 ②)
/// **PLAYING かつ `clock.is_playing()` 通過後の drain path** の出口だけで呼ぶ。
/// `fill_output` 内の他の silence return 経路 (= stale clear / 非 PLAYING /
/// pause の意図 silence) は **underrun ではない**ので finalize は通さない。
/// さもないと意図無音を underrun と誤計測する。
///
/// ## 単位
/// `want` / `written` は **stereo interleaved の f32 sample 数** (= `want = 2 * frames`)。
/// silence ms は `want / samples_per_sec * 1000.0` (`samples_per_sec = sample_rate * 2.0`)。
/// JSONL emit は pump スレッドが atomic を読んで行う (callback では何も emit しない)。
pub(crate) fn finalize_fill_output(diagnostics: &AudioDiagnostics, want: usize, written: usize) {
    let silence_samples = want.saturating_sub(written);
    if silence_samples > 0 {
        diagnostics
            .audio_silence_samples_total
            .fetch_add(silence_samples as u64, Ordering::Release);
        let was = diagnostics
            .audio_underrun_active
            .swap(true, Ordering::AcqRel);
        if !was {
            // begin edge — begin 専用 atomic 群を更新
            diagnostics
                .audio_underrun_begin_wall_ns
                .store(diagnostics.wall_ns_now(), Ordering::Release);
            diagnostics
                .audio_underrun_begin_seq
                .fetch_add(1, Ordering::Release);
        }
    } else {
        let was = diagnostics
            .audio_underrun_active
            .swap(false, Ordering::AcqRel);
        if was {
            // end edge — end 専用 atomic 群を更新
            diagnostics
                .audio_underrun_end_wall_ns
                .store(diagnostics.wall_ns_now(), Ordering::Release);
            diagnostics
                .audio_underrun_end_seq
                .fetch_add(1, Ordering::Release);
        }
    }
}

fn fill_output(
    out: &mut [f32],
    buffer: &Arc<Mutex<AudioBuffer>>,
    clock: &Arc<AvClock>,
    engine_state: &Arc<AtomicU8>,
    diagnostics: &Arc<AudioDiagnostics>,
    callback_started_at: Option<std::time::Instant>,
) {
    // ── pre-seek discard (= state gate より先、Codex P1-4) ──
    let clock_serial = clock.current_seek_serial();
    let lock_started_at = callback_started_at.map(|_| std::time::Instant::now());
    let mut buf = buffer.lock().unwrap();
    fill_output_locked(
        out,
        &mut buf,
        clock,
        engine_state,
        diagnostics,
        callback_started_at,
        clock_serial,
        lock_started_at,
    );
}

fn fill_output_locked(
    out: &mut [f32],
    buf: &mut AudioBuffer,
    clock: &Arc<AvClock>,
    engine_state: &Arc<AtomicU8>,
    diagnostics: &Arc<AudioDiagnostics>,
    callback_started_at: Option<std::time::Instant>,
    clock_serial: u64,
    lock_started_at: Option<std::time::Instant>,
) {
    if buf.revoked {
        out.fill(0.0);
        return;
    }
    let _timing = FillTiming {
        diagnostics,
        started_at: callback_started_at,
    };

    if let Some(started_at) = lock_started_at {
        diagnostics.record_buffer_lock_wait(duration_ns_u64(started_at.elapsed()));
    }

    if buf.pump_seek_serial < clock_serial {
        let pump_serial = buf.pump_seek_serial;
        let processed_secs: f64 = buf.processed.iter().map(|c| c.duration_secs).sum::<f64>()
            + remaining_first_chunk_secs(&buf);
        let raw_pending_secs: f64 = buf.raw_pending.iter().map(|f| f.duration_secs).sum::<f64>();
        let should_log = buf.last_fill_stale_clear_logged_serial != clock_serial;
        if should_log {
            buf.last_fill_stale_clear_logged_serial = clock_serial;
        }
        buf.processed.clear();
        #[cfg(feature = "test-script")]
        {
            buf.last_processed_frequency_hz = None;
        }
        buf.drain_offset_in_first = 0;
        buf.raw_pending.clear();
        publish_buffer_secs(&buf, clock);
        if should_log {
            diagnostics.record_stale_clear(
                pump_serial,
                clock_serial,
                processed_secs,
                raw_pending_secs,
            );
        }
        out.fill(0.0);
        return;
    }

    if clock.audio_preroll_suspended() {
        publish_buffer_secs(&buf, clock);
        out.fill(0.0);
        return;
    }

    // ── EngineState gate (Codex P1-4): PLAYING 以外は silence + 非 drain ──
    //
    // PLAYING 以外で processed を drain しないため、上流が音声を作り続けると
    // raw_pending → processed → audio_tx → audio_pkt_tx の順に逆圧が連鎖する。
    // そのため decoder.rs の audio decode thread は PAUSED/EOF で park し、タイル
    // fast swap 中などの停止状態で audio 側だけが queue を満杯にしないようにする。
    if engine_state.load(Ordering::Acquire) != state_code::PLAYING {
        publish_buffer_secs(&buf, clock);
        out.fill(0.0);
        return;
    }

    let want = out.len();

    // 一時停止中は無音 (samples 保持、PTS も進めない)
    if !clock.is_playing() {
        out.fill(0.0);
        return;
    }

    let vol = clock.output_volume();

    // ── chunk-based drain (Codex P1-1 反映、2026-05) ──
    // processed の先頭 chunk から `drain_offset_in_first` 経由で順に取り出す。
    // **drain した最後のサンプルの audible_pts** を track し、`set_audio_pts` に
    // そのまま渡す (= PDC 引き算は不要、chunk metadata に baked-in 済み)。
    // 旧版は `buf.next_pts_secs - buf.pdc_latency_secs` で video clock を作って
    // いたが、`buf.next_pts_secs` は input pts のままなので PDC=1s で seek すると
    // `pts_for_video = target - 1s` で逆向きジャンプしていた。chunk.audible_pts を
    // 使えば `target` 起点の正しい時刻になる (Codex P1-1 修正)。
    let mut real_consumed: usize = 0;
    let mut written = 0;
    let samples_per_sec = buf.samples_per_sec;
    // 最後に drain したサンプル「直後」の audible PTS (= 次に drain される予定の PTS)。
    // chunk が pop_front されても、その chunk の最終 audible PTS を保持し続ける。
    let mut next_audible_pts: Option<f64> = None;
    let mut last_source_rate = 1.0;
    let mut max_source_rate = 0.0_f64;
    // drain 中に chunk が切り替わったか (= PDC latency が変化した可能性)
    let mut chunk_pdc_latency_at_drain: Option<f64> = None;

    while written < want {
        let take = if let Some(first) = buf.processed.front() {
            let remaining = first
                .samples
                .len()
                .saturating_sub(buf.drain_offset_in_first);
            remaining.min(want - written)
        } else {
            0
        };
        if take == 0 {
            // underrun: 残りを silence
            for o in &mut out[written..] {
                *o = 0.0;
            }
            break;
        }
        let first = buf.processed.front().unwrap();
        let chunk_audible_pts = first.audible_pts_secs;
        let chunk_latency = first.pdc_latency_secs_at_process;
        let chunk_source_rate = first.source_secs_per_output_sec;
        last_source_rate = chunk_source_rate;
        max_source_rate = max_source_rate.max(chunk_source_rate);
        chunk_pdc_latency_at_drain = Some(chunk_latency);

        for i in 0..take {
            out[written + i] = first.samples[buf.drain_offset_in_first + i] * vol;
        }
        let output_serial = first.seek_serial;
        if diagnostics.first_output_serial.load(Ordering::Relaxed) != output_serial
            && let Some(index) = out[written..written + take]
                .iter()
                .position(|sample| sample.abs() > 1e-6)
        {
            let pts = chunk_audible_pts
                + ((buf.drain_offset_in_first + index) / 2) as f64 / (samples_per_sec / 2.0)
                    * chunk_source_rate;
            diagnostics
                .first_output_pts_bits
                .store(pts.to_bits(), Ordering::Relaxed);
            diagnostics
                .first_output_serial
                .store(output_serial, Ordering::Release);
        }
        written += take;
        real_consumed += take;
        buf.drain_offset_in_first += take;

        // chunk 内 drain 後の audible_pts を計算 (= 次に drain される予定の PTS)
        next_audible_pts = Some(
            chunk_audible_pts
                + (buf.drain_offset_in_first as f64 / samples_per_sec) * chunk_source_rate,
        );

        if buf.drain_offset_in_first >= buf.processed.front().map(|c| c.samples.len()).unwrap_or(0)
        {
            buf.processed.pop_front();
            buf.drain_offset_in_first = 0;
        }
    }

    // ── bookkeeping ──
    if real_consumed > 0 && callback_started_at.is_some() {
        let now = diagnostics.wall_ns_now();
        buf.first_consumed_ns.get_or_insert(now);
        buf.last_consumed_ns = Some(now);
    }
    if real_consumed == 0 {
        publish_buffer_secs(&buf, clock);
        if buf.pump_seek_serial >= clock.current_seek_serial() && !clock.is_seeking() {
            clock.use_setting_speed_without_audio();
        }
        // PLAYING drain path の full underrun 出口。silence_samples = want。
        finalize_fill_output(diagnostics, want, written);
        return;
    }

    // **buf.next_pts_secs を audible PTS で更新** (= chunk metadata baked-in)。
    // 以後 publish_buffer_secs / underrun resync は audible PTS ベースで動く。
    if let Some(audible) = next_audible_pts {
        diagnostics
            .output_frames_total
            .fetch_add((real_consumed / 2) as u64, Ordering::Release);

        buf.next_pts_secs = audible;
    }
    let pts_for_video = next_audible_pts.unwrap_or(buf.next_pts_secs);
    let pump_serial = buf.pump_seek_serial;

    // PDC latency 変化検出 + ジャンプ判定 (= chunk.pdc_latency_secs_at_process ベース、
    // Codex P2-C 反映)。
    // chunk が切り替わって新 latency が現 applied と差があれば jump。
    const PDC_JUMP_THRESHOLD_SECS: f64 = 0.1;
    let mut latency_jumped = false;
    if let Some(latency) = chunk_pdc_latency_at_drain {
        let delta_secs = latency - buf.pdc_latency_secs_applied;
        if delta_secs.abs() > PDC_JUMP_THRESHOLD_SECS {
            latency_jumped = true;
            diagnostics.record_pdc_change(delta_secs, pts_for_video);
        }
        if delta_secs.abs() > 1e-6 {
            buf.pdc_latency_secs_applied = latency;
        }
    }

    publish_buffer_secs(&buf, clock);

    #[cfg(test)]
    if let Some(gate) = buf.before_clock_write.take() {
        gate.entered.send(()).unwrap();
        gate.proceed.recv().unwrap();
    }
    if pump_serial >= clock.current_seek_serial() {
        // ── audio_pts_jump 計装 (Codex 5 巡目 P2 ① 反映、上書き対策) ──
        // requested vs applied を計測して、wall-rate cap や monotonic guard が
        // 効いた場合の差分を検出する。**大ジャンプ専用 atomic** に書くのは
        // `should_record_pts_jump` 閾値判定で true のときだけ (= 通常の小さい更新は
        // pump が読む前に上書きされない)。
        let lyrics_trial_serial_before = clock.current_seek_serial();
        let prev_now = clock.now_secs();
        let requested = pts_for_video;
        if latency_jumped {
            clock.set_audio_pts_jump(pts_for_video, last_source_rate);
        } else {
            clock.set_audio_pts(pts_for_video, last_source_rate, max_source_rate);
        }
        let after_now = clock.now_secs();
        let req_delta_ms = (requested - prev_now) * 1000.0;
        let applied_delta_ms = (after_now - prev_now) * 1000.0;

        // ── 体感ズレ検出用の連続メトリクス ──
        // Norm 経路で `clear_audio_output_buffer` が `raw_pending` 5 秒分を捨てた後、
        // 新しく届く audio frame の audible PTS は前回 clock より +5s 先になる。
        // 一方 wall-rate cap で master clock は 1.02x rate でしか追いつけないため、
        // この差は数分間そのまま残る。`av_drift_ms` (= video − master_clock) は両方が
        // 連動して進むので 0 近辺に張り付き、ユーザー体感の音映像差を捉えられない。
        // ここで `audio_audible_pts` と `audio_lead_ms` を毎 callback 更新することで
        // overlay と analyze_perf 側がこの状況を即座に把握できるようにする。
        //
        // Codex P2 ② 反映: `audio_lead_ms` は **post-apply residual** にする。
        //   旧版: `req_delta = requested − prev_now` (= 補正要求量)
        //   新版: `lead = requested − after_now` (= 補正後でも残っている乖離)
        // 旧版だと wall extrapolation 分で通常時にも +10ms 程度の偽 lead が見えた。
        // 新版は通常時 ≈ 0、Norm 経路バグ時のみ +5000ms 級が表示される。
        let post_apply_lead_ms = (requested - after_now) * 1000.0;
        // 試作 D 記録: the consumed PCM serial distinguishes a seek after the admission check.
        diagnostics.lyrics_trial_lead.record(
            post_apply_lead_ms,
            pump_serial,
            lyrics_trial_serial_before,
            clock.current_seek_serial(),
            diagnostics.wall_ns_now(),
        );
        diagnostics
            .audio_audible_pts_bits
            .store(requested.to_bits(), Ordering::Release);
        // bits 書き込み → valid=true の順 (= load 側は valid → bits の逆順で読むので、
        // この順だと「valid=true で旧 bits」の中間状態が見えない)
        diagnostics
            .audio_audible_pts_valid
            .store(true, Ordering::Release);
        diagnostics
            .audio_lead_ms_bits
            .store(post_apply_lead_ms.to_bits(), Ordering::Release);

        if AudioDiagnostics::should_record_pts_jump(req_delta_ms, applied_delta_ms) {
            diagnostics
                .audio_pts_jump_requested_bits
                .store(requested.to_bits(), Ordering::Release);
            diagnostics
                .audio_pts_jump_prev_now_bits
                .store(prev_now.to_bits(), Ordering::Release);
            diagnostics
                .audio_pts_jump_after_now_bits
                .store(after_now.to_bits(), Ordering::Release);
            diagnostics
                .audio_pts_jump_wall_ns
                .store(diagnostics.wall_ns_now(), Ordering::Release);
            diagnostics
                .audio_pts_jump_seq
                .fetch_add(1, Ordering::Release);
        }
        if (pts_for_video - after_now).abs() <= SEEK_TARGET_TOLERANCE_SECS {
            clock.clear_seek_target_override(pump_serial);
        }
    }

    // PLAYING drain path の正常終了出口。silence_samples = want - written
    // (= 0 なら recovery edge、>0 なら partial underrun)。
    finalize_fill_output(diagnostics, want, written);
}

#[cfg(test)]
pub(crate) use tests::ShortHeadAudioPumpForTest;
#[cfg(all(test, windows))]
pub(crate) use tests::install_standby_test_output;

#[cfg(all(test, windows))]
#[path = "audio/stem_pump_tests.rs"]
mod stem_pump_tests;

#[cfg(test)]
mod tests {
    //! `fill_output` の bookkeeping invariant をテストで pin する。
    //!
    //! Codex review (= `.claude/codex-reviews/fill-output-bookkeeping-result.md`) の
    //! 提案テスト 2 件 + 完全 drain ケースを実装。実消費ベース bookkeeping が
    //! 各シナリオで意図通り動くことを構造的に保証する。

    use super::*;

    #[test]
    fn fallback_candidate_has_fresh_source_without_reviving_closed_output() {
        for revoked in [false, true] {
            let buffer = Mutex::new(AudioBuffer::empty(96_000));
            {
                let mut source = buffer.lock().unwrap();
                source.revoked = revoked;
                source
                    .processed
                    .push_back(make_chunk(vec![0.5; 12], 5.0, 192_000.0));
                source.first_consumed_ns = Some(10);
                source.last_consumed_ns = Some(20);
                source.next_pts_secs = 5.0;
                source.pdc_latency_secs = 0.5;
                source.drain_offset_in_first = 12;
            }
            fresh_candidate_buffer(&buffer, 96_000);
            let source = buffer.lock().unwrap();
            assert_eq!(source.revoked, revoked);
            assert_eq!(source.sample_rate, 96_000);
            assert!(source.processed.is_empty() && source.raw_pending.is_empty());
            assert_eq!(source.first_consumed_ns, None);
            assert_eq!(source.last_consumed_ns, None);
            assert_eq!(source.next_pts_secs, 0.0);
            assert_eq!(source.pdc_latency_secs, 0.0);
            assert_eq!(source.drain_offset_in_first, 0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn lost_output_cannot_reserve_or_revoke_sibling_dsp_grant() {
        use crate::video::dsp::coordinator::{DspOwner, DspProcessingCoordinator};
        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let owner = coordinator
            .reserve(DspOwner::Local {
                pump_instance: u64::MAX,
                epoch: 1,
            })
            .unwrap();
        let handoff = coordinator
            .wait_handoff(
                owner,
                std::time::Instant::now() + std::time::Duration::from_secs(1),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(handoff.grant());
        drop(handoff);
        let (tx, _) = bounded(1);
        let output = super::super::audio_device::AudioOutputRequest::new(
            crate::video::EngineEventSender::new(
                tx,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            false,
        );
        struct Stream;
        impl super::super::audio_device::PhysicalOutput for Stream {}
        output.arm(
            Box::new(super::super::audio_device::SharedCpal(|| {
                Ok((
                    Box::new(Stream) as super::super::audio_device::PhysicalStream,
                    super::super::audio_device::OpenedFormat::shared(
                        48_000,
                        "fake".into(),
                        "fake".into(),
                    ),
                ))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(
            output.begin(true),
            super::super::audio_device::OutputState::Ready { .. }
        ));
        output.lost(super::super::audio_device::OutputFailure::DeviceLost(
            "removed".into(),
        ));
        let audio = AudioOutput::connected_without_output_for_test(48_000)
            .with_dsp_chain_for_test(
                AudioDspChain {
                    effects_bypass: Arc::new(AtomicBool::new(false)),
                    user: None,
                    effetune: Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                    coordinator: Arc::clone(&coordinator),
                },
                true,
            )
            .with_output_request_for_test(output);
        assert!(
            audio
                .request_dsp_handoff(Arc::new(crate::video::VideoUiWake::default()))
                .is_err()
        );
        assert!(coordinator.is_granted(owner));
    }

    #[test]
    fn shared_open_and_warmup_config_use_running_rate_and_stereo() {
        for rate in [44_100, 96_000] {
            let config = super::shared_stream_config(rate);
            assert_eq!(config.sample_rate, rate);
            assert_eq!(config.channels, 2);
            assert!(matches!(config.buffer_size, cpal::BufferSize::Default));
        }
        let source = include_str!("audio.rs");
        let warmup = source
            .split("pub fn warm_up_default_output_device()")
            .nth(1)
            .unwrap()
            .split("impl Drop for AudioOutput")
            .next()
            .unwrap();
        assert!(warmup.contains("running_output()"));
        assert!(warmup.contains(".endpoint"));
        assert!(warmup.contains("shared_stream_config(rate)"));
        assert!(!warmup.contains("default_output_device()"));
    }

    #[test]
    fn buffer_ready_wakes_ui_after_releasing_publication_buffer() {
        let clock = make_clock();
        let buffer = make_buffer(1_000);
        let (frames, rx) = bounded(1);
        let (shutdown, stopped) = bounded(1);
        let (events, received) = bounded(8);
        let (woke, wake_result) = bounded(1);
        let wake = Arc::new(crate::video::VideoUiWake::default());
        let wake_buffer = Arc::clone(&buffer);
        assert!(
            wake.wake
                .set(Arc::new(move || {
                    let _ = woke.try_send(wake_buffer.try_lock().is_ok());
                }))
                .is_ok()
        );
        let events = crate::video::EngineEventSender::new(events, wake);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let worker = std::thread::spawn(move || {
            run_pump(
                rx,
                stopped,
                buffer,
                worker_cancel,
                clock,
                events,
                Arc::new(AtomicU8::new(state_code::BUFFERING)),
                make_diag(),
                #[cfg(windows)]
                None,
                #[cfg(windows)]
                None,
            )
        });
        frames
            .send(AudioFrame {
                samples: vec![0.25; 1_000],
                pts_secs: 0.0,
                duration_secs: 0.5,
                seek_serial: 0,
                stream_index: 0,
                seek_target_secs: None,
                queued_wall_secs: 0.5,
                audio_tx_accounting_epoch: 0,
            })
            .unwrap();
        let result = wake_result.recv_timeout(std::time::Duration::from_secs(3));
        cancel.store(true, Ordering::Release);
        let _ = shutdown.try_send(());
        worker.join().unwrap();
        assert_eq!(result, Ok(true));
        assert!(received.try_iter().any(|e| matches!(
            e,
            crate::video::engine::EngineEvent::Audio(
                crate::video::engine::state::AudioEvent::BufferReady { .. }
            )
        )));
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn processed_chunk_frequency_estimator_identifies_fixture_tones() {
        for tone in [440.0, 880.0, 1320.0] {
            let samples = (0..2048)
                .flat_map(|frame| {
                    let phase = std::f64::consts::TAU * tone * frame as f64 / 48_000.0;
                    [phase.sin() as f32, phase.sin() as f32]
                })
                .collect::<Vec<_>>();
            let estimated = estimate_processed_frequency_hz(&samples, 48_000).unwrap();
            assert!(
                (estimated - tone).abs() < 2.0,
                "tone={tone} estimated={estimated}"
            );
        }
        assert_eq!(
            estimate_processed_frequency_hz(&vec![0.0; 4096], 48_000),
            None
        );
    }
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn dry_block_dequeued_before_seek_cannot_commit_after_clock_serial_advances() {
        assert!(super::processed_chunk_matches_live_seek(7, 7, 7, 7));
        // The pump's buffer serial can lag the clock after a seek request.
        assert!(!super::processed_chunk_matches_live_seek(7, 7, 7, 8));
        assert!(!super::processed_chunk_matches_live_seek(7, 7, 8, 8));
    }

    #[cfg(windows)]
    #[test]
    fn eos_local_tail_host_admission_rechecks_permit_seek_and_cancel() {
        let clock = make_clock();
        let cancel = AtomicBool::new(false);
        assert!(local_tail_dsp_allowed(true, 0, &clock, &cancel));
        assert!(!local_tail_dsp_allowed(false, 0, &clock, &cancel));
        cancel.store(true, Ordering::Release);
        assert!(!local_tail_dsp_allowed(true, 0, &clock, &cancel));
        cancel.store(false, Ordering::Release);
        clock.request_seek(1.0);
        assert!(!local_tail_dsp_allowed(true, 0, &clock, &cancel));
        assert!(local_tail_dsp_allowed(true, 1, &clock, &cancel));
    }

    #[cfg(windows)]
    #[test]
    fn dry_pump_block_cannot_commit_after_concurrent_grant() {
        use crate::video::dsp::coordinator::{DspOwner, DspProcessingCoordinator};

        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let chain = AudioDspChain {
            effects_bypass: Arc::new(AtomicBool::new(false)),
            user: None,
            effetune: Arc::new(crate::effetune::EffetuneAudioSlot::default()),
            coordinator: Arc::clone(&coordinator),
        };
        let (at_commit_tx, at_commit_rx) = bounded(1);
        let (release_tx, release_rx) = bounded(1);
        let control = Arc::new(LocalDspControl {
            pump_instance: 81,
            epoch: AtomicU64::new(0),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(true),
            applicable_seen: AtomicBool::new(false),
            test_applicable: AtomicBool::new(false),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: Some(Arc::new(move || {
                at_commit_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            })),
        });
        let buffer = make_buffer(48_000);
        let clock = make_clock();
        let cancel = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = bounded(1);
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let (event_tx, _event_rx) = bounded(8);
        let event_tx = crate::video::EngineEventSender::new(
            event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let pump = {
            let buffer = Arc::clone(&buffer);
            let cancel = Arc::clone(&cancel);
            let clock = Arc::clone(&clock);
            std::thread::spawn(move || {
                run_pump(
                    audio_rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    event_tx,
                    playing_state(),
                    make_diag(),
                    Some(chain),
                    Some(control),
                );
            })
        };
        audio_tx
            .send(AudioFrame {
                samples: vec![0.25; 1_920],
                pts_secs: 0.0,
                stream_index: 0,
                seek_serial: 0,
                duration_secs: 0.02,
                queued_wall_secs: 0.02,
                audio_tx_accounting_epoch: 0,
                seek_target_secs: Some(0.0),
            })
            .unwrap();
        at_commit_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("pump must reach the real dry-block commit");
        let request = coordinator
            .reserve(DspOwner::Local {
                pump_instance: 81,
                epoch: 1,
            })
            .unwrap();
        let handoff = coordinator
            .wait_handoff(
                request,
                std::time::Instant::now() + std::time::Duration::from_secs(1),
                &AtomicBool::new(false),
            )
            .unwrap();
        assert!(handoff.grant());
        release_tx.send(()).unwrap();
        cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.send(());
        pump.join().unwrap();
        assert!(buffer.lock().unwrap().processed.is_empty());
    }

    #[test]
    fn effects_bypass_seek_first_block_does_not_double_reset() {
        let mut history = None;
        assert!(!effects_restore_needed(&mut history, 0, true));
        assert!(!effects_restore_needed(&mut history, 1, false));
        assert!(!effects_restore_needed(&mut history, 1, true));
        assert!(effects_restore_needed(&mut history, 1, false));
        assert!(!effects_restore_needed(&mut history, 1, false));
    }

    #[cfg(windows)]
    struct EffectsTestProcessor {
        resets: AtomicU64,
        calls: AtomicU64,
        delay: Mutex<std::collections::VecDeque<f32>>,
        flip_during_process: Option<Arc<AtomicBool>>,
        flushes: AtomicU64,
        latency: u32,
        fail_reset: AtomicBool,
        latency_after_reset: AtomicU64,
        gain: Mutex<f32>,
        reported_latency: AtomicU64,
        events: Mutex<Vec<&'static str>>,
    }

    #[cfg(windows)]
    impl Default for EffectsTestProcessor {
        fn default() -> Self {
            Self {
                resets: AtomicU64::new(0),
                calls: AtomicU64::new(0),
                delay: Mutex::new(std::collections::VecDeque::from(vec![0.0; 8])),
                flip_during_process: None,
                flushes: AtomicU64::new(0),
                latency: 4,
                fail_reset: AtomicBool::new(false),
                latency_after_reset: AtomicU64::new(u64::MAX),
                gain: Mutex::new(1.0),
                reported_latency: AtomicU64::new(u64::MAX),
                events: Mutex::new(Vec::new()),
            }
        }
    }

    #[cfg(windows)]
    impl crate::video::dsp::TestAudioProcessor for EffectsTestProcessor {
        fn reset(&self) -> Result<(), String> {
            self.events.lock().unwrap().push("reset");
            self.resets.fetch_add(1, Ordering::AcqRel);
            if self.fail_reset.load(Ordering::Acquire) {
                return Err("fixture reset failure".into());
            }
            let after = self.latency_after_reset.load(Ordering::Acquire);
            if after != u64::MAX {
                self.reported_latency.store(after, Ordering::Release);
            }
            *self.delay.lock().unwrap() =
                std::collections::VecDeque::from(vec![0.0; self.latency as usize * 2]);
            Ok(())
        }
        fn latency(&self) -> u32 {
            let reported = self.reported_latency.load(Ordering::Acquire);
            if reported == u64::MAX {
                self.latency
            } else {
                reported as u32
            }
        }
        fn flush(&self) {
            self.flushes.fetch_add(1, Ordering::AcqRel);
        }
        fn process(&self, input: &[f32], output: &mut [f32]) -> Result<(), String> {
            self.events.lock().unwrap().push("process");
            self.calls.fetch_add(1, Ordering::AcqRel);
            if let Some(flag) = &self.flip_during_process {
                flag.store(true, Ordering::Release);
            }
            let gain = *self.gain.lock().unwrap();
            let mut delay = self.delay.lock().unwrap();
            for (src, dst) in input.iter().zip(output) {
                delay.push_back(*src);
                *dst = delay.pop_front().unwrap() * gain;
            }
            Ok(())
        }
    }

    #[cfg(windows)]
    #[test]
    fn effects_bypass_pump_shares_block_value_and_restores_without_handoff() {
        use crate::video::dsp::{
            DspBridge,
            coordinator::{DspOwner, DspProcessingCoordinator},
        };
        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let mut chain = test_chain(coordinator.clone());
        chain.effetune.set_pre_limiter_enabled(false);
        let user = Arc::new(EffectsTestProcessor::default());
        let sound = Arc::new(EffectsTestProcessor::default());
        let user_bridge = DspBridge::new();
        user_bridge.install_audio_processor_for_test(user.clone());
        let sound_bridge = DspBridge::new();
        sound_bridge.install_audio_processor_for_test(sound.clone());
        chain.user = Some(user_bridge);
        chain.effetune.publish_audio_for_test(7, sound_bridge);
        let bypass = chain.effects_bypass.clone();
        bypass.store(true, Ordering::Release);
        assert!(chain.has_applicable_stage());
        let request = coordinator
            .reserve(DspOwner::Local {
                pump_instance: 1142,
                epoch: 1,
            })
            .unwrap();
        assert!(
            coordinator
                .wait_handoff(
                    request,
                    std::time::Instant::now() + std::time::Duration::from_secs(2),
                    &AtomicBool::new(false)
                )
                .unwrap()
                .grant()
        );
        let control = Arc::new(LocalDspControl {
            pump_instance: 1142,
            epoch: AtomicU64::new(1),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(true),
            applicable_seen: AtomicBool::new(true),
            test_applicable: AtomicBool::new(false),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: None,
        });
        let (tx, shutdown, cancel, buffer, pump) = start_test_pump(chain, control.clone());
        send_test_frame(&tx, 0.0);
        assert!(processed_reaches(&buffer, 1));
        let dry = buffer.lock().unwrap().processed.pop_front().unwrap();
        assert_eq!(dry.pdc_latency_secs_at_process, 0.015); // both fixed delays remain
        assert!(
            dry.samples
                .iter()
                .all(|sample| (*sample - 0.25).abs() < 0.0001)
        );
        assert_eq!(user.calls.load(Ordering::Acquire), 0);
        assert_eq!(sound.calls.load(Ordering::Acquire), 0);
        let initial_resets = user.resets.load(Ordering::Acquire);
        bypass.store(false, Ordering::Release);
        send_test_frame(&tx, 0.03);
        assert!(processed_reaches(&buffer, 1));
        let wet = buffer.lock().unwrap().processed.pop_front().unwrap();
        assert!((wet.pdc_latency_secs_at_process - (0.020 + 8.0 / 48_000.0)).abs() < 1e-9);
        assert!(
            wet.samples[976..]
                .iter()
                .all(|sample| (*sample - 0.25).abs() < 0.0001)
        );
        assert_eq!(user.resets.load(Ordering::Acquire), initial_resets + 1);
        assert_eq!(sound.resets.load(Ordering::Acquire), 1);
        assert_eq!(user.calls.load(Ordering::Acquire), 1);
        assert_eq!(sound.calls.load(Ordering::Acquire), 1);
        bypass.store(true, Ordering::Release);
        send_test_frame(&tx, 0.06);
        assert!(processed_reaches(&buffer, 1));
        let dry_again = buffer.lock().unwrap().processed.pop_front().unwrap();
        assert_eq!(dry_again.pdc_latency_secs_at_process, 0.015);
        assert!(
            dry_again.samples[480..]
                .iter()
                .all(|sample| (*sample - 0.25).abs() < 0.0001)
        );
        assert_eq!(user.resets.load(Ordering::Acquire), initial_resets + 1);
        assert_eq!(control.test_handoff_attempts.load(Ordering::Acquire), 0);
        assert!(coordinator.is_granted(request));
        cancel.store(true, Ordering::Release);
        let _ = shutdown.send(());
        pump.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn effects_bypass_mid_block_change_does_not_split_stages() {
        use crate::video::dsp::{
            DspBridge,
            coordinator::{DspOwner, DspProcessingCoordinator},
        };
        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let mut chain = test_chain(coordinator.clone());
        chain.effetune.set_pre_limiter_enabled(false);
        let user = Arc::new(EffectsTestProcessor {
            flip_during_process: Some(chain.effects_bypass.clone()),
            ..Default::default()
        });
        let sound = Arc::new(EffectsTestProcessor::default());
        let bridge = DspBridge::new();
        bridge.install_audio_processor_for_test(user.clone());
        chain.user = Some(bridge);
        let bridge = DspBridge::new();
        bridge.install_audio_processor_for_test(sound.clone());
        chain.effetune.publish_audio_for_test(1, bridge);
        let request = coordinator
            .reserve(DspOwner::Local {
                pump_instance: 1142,
                epoch: 1,
            })
            .unwrap();
        assert!(
            coordinator
                .wait_handoff(
                    request,
                    std::time::Instant::now() + std::time::Duration::from_secs(2),
                    &AtomicBool::new(false)
                )
                .unwrap()
                .grant()
        );
        let control = Arc::new(LocalDspControl {
            pump_instance: 1142,
            epoch: AtomicU64::new(1),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(true),
            applicable_seen: AtomicBool::new(true),
            test_applicable: AtomicBool::new(false),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: None,
        });
        let (tx, shutdown, cancel, buffer, pump) = start_test_pump(chain, control);
        send_test_frame(&tx, 0.0);
        assert!(processed_reaches(&buffer, 1));
        assert_eq!(user.calls.load(Ordering::Acquire), 1);
        assert_eq!(sound.calls.load(Ordering::Acquire), 1);
        cancel.store(true, Ordering::Release);
        let _ = shutdown.send(());
        pump.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn effects_bypass_tokenless_pump_never_resets_or_processes() {
        let coordinator =
            Arc::new(crate::video::dsp::coordinator::DspProcessingCoordinator::default());
        let mut chain = test_chain(coordinator);
        let processor = Arc::new(EffectsTestProcessor::default());
        let bridge = crate::video::dsp::DspBridge::new();
        bridge.install_audio_processor_for_test(processor.clone());
        chain.user = Some(bridge);
        let bypass = chain.effects_bypass.clone();
        bypass.store(true, Ordering::Release);
        let control = Arc::new(LocalDspControl {
            pump_instance: 1142,
            epoch: AtomicU64::new(0),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(true),
            applicable_seen: AtomicBool::new(true),
            test_applicable: AtomicBool::new(false),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: None,
        });
        let (tx, shutdown, cancel, buffer, pump) = start_test_pump(chain, control);
        send_test_frame(&tx, 0.0);
        assert!(processed_reaches(&buffer, 1));
        buffer.lock().unwrap().processed.clear();
        bypass.store(false, Ordering::Release);
        send_test_frame(&tx, 0.03);
        assert!(processed_reaches(&buffer, 1));
        assert_eq!(processor.resets.load(Ordering::Acquire), 0);
        assert_eq!(processor.calls.load(Ordering::Acquire), 0);
        cancel.store(true, Ordering::Release);
        let _ = shutdown.send(());
        pump.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn effects_reset_uses_held_permit_during_another_reservation() {
        use crate::video::dsp::{
            DspBridge,
            coordinator::{DspOwner, DspProcessingCoordinator},
        };
        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let request = coordinator
            .reserve(DspOwner::Local {
                pump_instance: 1142,
                epoch: 1,
            })
            .unwrap();
        assert!(
            coordinator
                .wait_handoff(
                    request,
                    std::time::Instant::now() + std::time::Duration::from_secs(2),
                    &AtomicBool::new(false)
                )
                .unwrap()
                .grant()
        );
        let permit = coordinator.local_permit(1142).unwrap();
        let _next = coordinator
            .reserve(DspOwner::Local {
                pump_instance: 1143,
                epoch: 1,
            })
            .unwrap();
        assert!(coordinator.local_permit(1142).is_none());
        let processor = Arc::new(EffectsTestProcessor::default());
        let bridge = DspBridge::new();
        bridge.install_audio_processor_for_test(processor.clone());
        let sound = Arc::new(EffectsTestProcessor::default());
        let sound_bridge = DspBridge::new();
        sound_bridge.install_audio_processor_for_test(sound.clone());
        let slot = crate::effetune::EffetuneAudioSlot::default();
        slot.publish_audio_for_test(7, sound_bridge);
        assert_eq!(
            reset_local_audio_effects(
                &permit,
                Some(&bridge),
                Some(&slot),
                0,
                &AtomicBool::new(false)
            ),
            (None, None)
        );
        assert_eq!(processor.resets.load(Ordering::Acquire), 1);
        assert_eq!(sound.resets.load(Ordering::Acquire), 1);
    }

    #[cfg(windows)]
    pub(super) fn test_chain(
        coordinator: Arc<crate::video::dsp::coordinator::DspProcessingCoordinator>,
    ) -> AudioDspChain {
        AudioDspChain {
            effects_bypass: Arc::new(AtomicBool::new(false)),
            user: None,
            effetune: Arc::new(crate::effetune::EffetuneAudioSlot::default()),
            coordinator,
        }
    }

    #[cfg(windows)]
    struct EffectsPumpFixture {
        tx: Sender<AudioFrame>,
        shutdown: Sender<()>,
        cancel: Arc<AtomicBool>,
        buffer: Arc<Mutex<AudioBuffer>>,
        clock: Arc<AvClock>,
        chain: AudioDspChain,
        user: Arc<EffectsTestProcessor>,
        sound: Arc<EffectsTestProcessor>,
        worker: Option<std::thread::JoinHandle<()>>,
    }
    #[cfg(windows)]
    impl EffectsPumpFixture {
        fn new(
            bypassed: bool,
            latency: u32,
            hook: impl FnOnce(AudioDspChain, Arc<AvClock>) -> Box<dyn Fn(EffectsPumpTestPoint) + Send>,
        ) -> Self {
            Self::with_stages(bypassed, latency, true, true, hook)
        }

        fn with_stages(
            bypassed: bool,
            latency: u32,
            user_enabled: bool,
            sound_enabled: bool,
            hook: impl FnOnce(AudioDspChain, Arc<AvClock>) -> Box<dyn Fn(EffectsPumpTestPoint) + Send>,
        ) -> Self {
            Self::with_stage_delays(bypassed, 4, latency, user_enabled, sound_enabled, hook)
        }

        fn with_stage_delays(
            bypassed: bool,
            user_latency: u32,
            latency: u32,
            user_enabled: bool,
            sound_enabled: bool,
            hook: impl FnOnce(AudioDspChain, Arc<AvClock>) -> Box<dyn Fn(EffectsPumpTestPoint) + Send>,
        ) -> Self {
            use crate::video::dsp::{
                DspBridge,
                coordinator::{DspOwner, DspProcessingCoordinator},
            };
            let coordinator = Arc::new(DspProcessingCoordinator::default());
            let mut chain = test_chain(coordinator.clone());
            chain.effects_bypass.store(bypassed, Ordering::Release);
            chain.effetune.set_pre_limiter_enabled(false);
            let user = Arc::new(EffectsTestProcessor {
                latency: user_latency,
                delay: Mutex::new(std::collections::VecDeque::from(vec![
                    0.0;
                    user_latency as usize
                        * 2
                ])),
                ..Default::default()
            });
            let sound = Arc::new(EffectsTestProcessor {
                latency,
                delay: Mutex::new(std::collections::VecDeque::from(vec![
                    0.0;
                    latency as usize * 2
                ])),
                ..Default::default()
            });
            let bridge = DspBridge::new();
            if user_enabled {
                bridge.install_audio_processor_for_test(user.clone());
            }
            chain.user = Some(bridge);
            if sound_enabled {
                let bridge = DspBridge::new();
                bridge.install_audio_processor_for_test(sound.clone());
                chain.effetune.publish_audio_for_test(7, bridge);
            }
            let request = coordinator
                .reserve(DspOwner::Local {
                    pump_instance: 1142,
                    epoch: 1,
                })
                .unwrap();
            assert!(
                coordinator
                    .wait_handoff(
                        request,
                        std::time::Instant::now() + std::time::Duration::from_secs(2),
                        &AtomicBool::new(false)
                    )
                    .unwrap()
                    .grant()
            );
            let control = Arc::new(LocalDspControl {
                pump_instance: 1142,
                epoch: AtomicU64::new(1),
                chain: chain.clone(),
                dsp_armed: AtomicBool::new(true),
                applicable_seen: AtomicBool::new(true),
                test_applicable: AtomicBool::new(false),
                test_handoff_spawn_failure: AtomicBool::new(false),
                test_handoff_attempts: AtomicU64::new(0),
                before_dry_commit: None,
            });
            let clock = make_clock();
            let buffer = make_buffer(48_000);
            let cancel = Arc::new(AtomicBool::new(false));
            let (tx, rx) = bounded(2);
            let (shutdown, shutdown_rx) = bounded(1);
            let (events, _rx) = bounded(32);
            let events = crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            );
            let callback = hook(chain.clone(), clock.clone());
            let (c, b, k, ch) = (clock.clone(), buffer.clone(), cancel.clone(), chain.clone());
            let worker = std::thread::spawn(move || {
                EFFECTS_PUMP_TEST_HOOK.with(|slot| *slot.borrow_mut() = Some(callback));
                run_pump(
                    rx,
                    shutdown_rx,
                    b,
                    k,
                    c,
                    events,
                    playing_state(),
                    make_diag(),
                    Some(ch),
                    Some(control),
                );
                EFFECTS_PUMP_TEST_HOOK.with(|slot| slot.borrow_mut().take());
            });
            Self {
                tx,
                shutdown,
                cancel,
                buffer,
                clock,
                chain,
                user,
                sound,
                worker: Some(worker),
            }
        }
        fn send(&self, pts: f64) {
            self.tx
                .send(AudioFrame {
                    samples: vec![0.25; 2880],
                    pts_secs: pts,
                    stream_index: 0,
                    seek_serial: self.clock.current_seek_serial(),
                    duration_secs: 0.03,
                    queued_wall_secs: 0.03,
                    audio_tx_accounting_epoch: 0,
                    seek_target_secs: None,
                })
                .unwrap();
        }
        fn finish(&mut self) {
            self.shutdown.send(()).unwrap();
            self.worker.take().unwrap().join().unwrap();
        }
    }
    #[cfg(windows)]
    impl Drop for EffectsPumpFixture {
        fn drop(&mut self) {
            self.cancel.store(true, Ordering::Release);
            let _ = self.shutdown.try_send(());
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
    #[cfg(windows)]
    fn wait_effects_test(mut ready: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !ready() {
            assert!(std::time::Instant::now() < deadline, "pump deadline");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    #[cfg(windows)]
    #[test]
    fn effects_flush_preserves_normal_and_empty_exit_but_skips_fx_dry_exit() {
        for last_bypassed in [None, Some(false), Some(true)] {
            let mut fixture =
                EffectsPumpFixture::new(last_bypassed.unwrap_or(true), 4, |_, _| Box::new(|_| {}));
            if last_bypassed.is_some() {
                fixture.send(1.0);
                assert!(processed_reaches(&fixture.buffer, 1));
            }
            // Current flag is intentionally different: flush follows the last real block, or the legacy default if none.
            fixture
                .chain
                .effects_bypass
                .store(!last_bypassed.unwrap_or(true), Ordering::Release);
            fixture.finish();
            let expected = u64::from(last_bypassed != Some(true));
            assert_eq!(fixture.user.flushes.load(Ordering::Acquire), expected);
            assert_eq!(fixture.sound.flushes.load(Ordering::Acquire), expected);
        }
    }
    #[cfg(windows)]
    #[test]
    fn effects_real_pump_seek_restore_resets_each_stage_once() {
        let mut fixture = EffectsPumpFixture::new(true, 4, |_, _| Box::new(|_| {}));
        fixture.send(1.0);
        assert!(processed_reaches(&fixture.buffer, 1));
        let before = (
            fixture.user.resets.load(Ordering::Acquire),
            fixture.sound.resets.load(Ordering::Acquire),
        );
        fixture.buffer.lock().unwrap().processed.clear();
        fixture.clock.request_seek(2.0);
        fixture.clock.notify_seek_completed(2.0);
        fixture.chain.effects_bypass.store(false, Ordering::Release);
        fixture.send(2.0);
        assert!(processed_reaches(&fixture.buffer, 1));
        assert_eq!(fixture.user.resets.load(Ordering::Acquire), before.0 + 1);
        assert_eq!(fixture.sound.resets.load(Ordering::Acquire), before.1 + 1);
        fixture.finish();
    }
    #[cfg(windows)]
    #[test]
    fn effects_real_pump_restore_keeps_permit_when_another_owner_reserves() {
        let mut fixture = EffectsPumpFixture::new(true, 4, |chain, _| {
            let blocks = std::cell::Cell::new(0);
            Box::new(move |point| {
                if matches!(point, EffectsPumpTestPoint::Raw) {
                    blocks.set(blocks.get() + 1);
                    if blocks.get() == 2 {
                        chain
                            .coordinator
                            .reserve(crate::video::dsp::coordinator::DspOwner::Local {
                                pump_instance: 1143,
                                epoch: 1,
                            })
                            .unwrap();
                        assert!(chain.coordinator.local_permit(1142).is_none());
                    }
                }
            })
        });
        fixture.send(1.0);
        assert!(processed_reaches(&fixture.buffer, 1));
        fixture.buffer.lock().unwrap().processed.clear();
        let before = fixture.user.resets.load(Ordering::Acquire);
        fixture.chain.effects_bypass.store(false, Ordering::Release);
        fixture.send(1.03);
        wait_effects_test(|| fixture.sound.resets.load(Ordering::Acquire) == 1);
        assert_eq!(fixture.user.resets.load(Ordering::Acquire), before + 1);
        fixture.finish();
    }
    #[cfg(windows)]
    #[test]
    fn effects_real_pump_tail_latches_switch_and_completes_clock_eos() {
        for (last_bypassed, tail_bypassed) in [(false, true), (false, false), (true, false)] {
            let mut fixture = EffectsPumpFixture::new(last_bypassed, 4800, |chain, _| {
                Box::new(move |point| {
                    if matches!(point, EffectsPumpTestPoint::BoostTail) {
                        chain
                            .effects_bypass
                            .store(!tail_bypassed, Ordering::Release);
                    }
                })
            });
            // Initial/seek output is trimmed to the first input PTS. Feed strictly
            // more than the whole pipeline delay before waiting for audible output.
            // send() supplies 1440 stereo frames per block at the fixture's rate.
            const FRAMES_PER_BLOCK: usize = 1440;
            let sample_rate = fixture.buffer.lock().unwrap().sample_rate;
            let limiter_frames = SafetyLimiter::new(sample_rate, 2).lookahead_frames;
            let boost_frames = NormalizeBoost::new(sample_rate).latency_frames();
            let pipeline_delay_frames = limiter_frames
                + boost_frames
                + if last_bypassed {
                    0
                } else {
                    fixture.user.latency as usize + fixture.sound.latency as usize + limiter_frames
                };
            let priming_blocks = pipeline_delay_frames / FRAMES_PER_BLOCK + 1;
            for block in 0..priming_blocks {
                fixture.send(1.0 + (block * FRAMES_PER_BLOCK) as f64 / sample_rate as f64);
            }
            assert!(processed_reaches(&fixture.buffer, 1));
            let before = fixture.sound.calls.load(Ordering::Acquire);
            assert_eq!(
                before,
                if last_bypassed {
                    0
                } else {
                    priming_blocks as u64
                }
            );
            let (mut end, last_pdc) = {
                let mut buffer = fixture.buffer.lock().unwrap();
                let last = buffer.processed.back().unwrap();
                let end = last.audible_pts_secs + last.duration_secs;
                let pdc = last.pdc_latency_secs_at_process;
                buffer.processed.clear();
                (end, pdc)
            };
            fixture
                .chain
                .effects_bypass
                .store(tail_bypassed, Ordering::Release);
            fixture.clock.note_audio_decoded_eos(0);
            let mut emitted = 0;
            let mut emitted_nonzero = false;
            wait_effects_test(|| {
                let mut buffer = fixture.buffer.lock().unwrap();
                emitted += buffer
                    .processed
                    .drain(..)
                    .map(|chunk| {
                        assert!((chunk.audible_pts_secs - end).abs() < 1e-9);
                        assert_eq!(chunk.pdc_latency_secs_at_process, last_pdc);
                        end += chunk.duration_secs;
                        emitted_nonzero |= chunk.samples.iter().any(|sample| sample.abs() > 1e-6);
                        chunk.samples.len()
                    })
                    .sum::<usize>();
                fixture.clock.audio_tail_complete()
            });
            let upstream_frames = if last_bypassed || tail_bypassed {
                0
            } else {
                fixture.sound.latency as usize + limiter_frames
            };
            assert_eq!(
                emitted,
                (boost_frames + upstream_frames + limiter_frames) * 2
            );
            assert!(emitted_nonzero, "the final limiter must release held audio");
            assert!(fixture.clock.audio_tail_complete());
            assert_eq!(
                fixture.chain.effects_bypass.load(Ordering::Acquire),
                !tail_bypassed
            );
            assert!(!fixture.clock.begin_audio_tail(0));
            let tail_calls = fixture.sound.calls.load(Ordering::Acquire) - before;
            if last_bypassed || tail_bypassed {
                assert_eq!(tail_calls, 0);
            } else {
                let tail_block_frames = (sample_rate as usize / 100).max(1);
                assert_eq!(
                    tail_calls,
                    1 + upstream_frames.div_ceil(tail_block_frames) as u64
                );
            }
            fixture.finish();
        }
    }

    #[cfg(windows)]
    #[test]
    fn norm_boost_1377_local_eos_skips_newly_enabled_stages() {
        for case in 0..3 {
            let bypassed = case == 0;
            let mut fixture =
                EffectsPumpFixture::with_stages(bypassed, 4, bypassed, bypassed, |_, _| {
                    Box::new(|_| {})
                });
            fixture.send(1.0);
            assert!(processed_reaches(&fixture.buffer, 1));
            assert_eq!(fixture.user.calls.load(Ordering::Acquire), 0);
            assert_eq!(fixture.sound.calls.load(Ordering::Acquire), 0);
            let user_resets = fixture.user.resets.load(Ordering::Acquire);
            let sound_resets = fixture.sound.resets.load(Ordering::Acquire);
            match case {
                0 => fixture.chain.effects_bypass.store(false, Ordering::Release),
                1 => {
                    let bridge = crate::video::dsp::DspBridge::new();
                    bridge.install_audio_processor_for_test(fixture.sound.clone());
                    fixture.chain.effetune.publish_audio_for_test(7, bridge);
                }
                _ => fixture
                    .chain
                    .user
                    .as_ref()
                    .unwrap()
                    .install_audio_processor_for_test(fixture.user.clone()),
            }
            fixture.clock.note_audio_decoded_eos(0);
            wait_effects_test(|| fixture.clock.audio_tail_complete());
            let buffer = fixture.buffer.lock().unwrap();
            let mut pts = 1.0;
            let mut output = Vec::new();
            for chunk in &buffer.processed {
                assert!((chunk.audible_pts_secs - pts).abs() < 1e-9);
                pts += chunk.duration_secs;
                output.extend_from_slice(&chunk.samples);
            }
            assert_eq!(output, vec![0.25; 2880]);
            assert_eq!(fixture.user.calls.load(Ordering::Acquire), 0);
            assert_eq!(fixture.sound.calls.load(Ordering::Acquire), 0);
            assert_eq!(fixture.user.resets.load(Ordering::Acquire), user_resets);
            assert_eq!(fixture.sound.resets.load(Ordering::Acquire), sound_resets);
            drop(buffer);
            fixture.finish();
        }
    }

    #[cfg(windows)]
    #[test]
    fn norm_boost_1377_local_eos_skips_recovered_or_replaced_sound() {
        for replaced in [false, true] {
            let mut fixture = latency_fixture();
            if !replaced {
                fixture.exceed_sound_latency();
                fixture.latency_block(1.03);
                fixture.restore_sound_latency();
            }
            let sound_calls = fixture.sound.calls.load(Ordering::Acquire);
            let sound_resets = fixture.sound.resets.load(Ordering::Acquire);
            let new_sound = Arc::new(EffectsTestProcessor::default());
            if replaced {
                let bridge = crate::video::dsp::DspBridge::new();
                bridge.install_audio_processor_for_test(new_sound.clone());
                fixture.chain.effetune.publish_audio_for_test(8, bridge);
            }
            fixture.clock.note_audio_decoded_eos(0);
            wait_effects_test(|| fixture.clock.audio_tail_complete());
            let buffer = fixture.buffer.lock().unwrap();
            let emitted: usize = buffer
                .processed
                .iter()
                .map(|chunk| chunk.samples.len() / 2)
                .sum();
            assert_eq!(emitted, 720);
            assert!(
                buffer
                    .processed
                    .iter()
                    .flat_map(|chunk| &chunk.samples)
                    .any(|sample| sample.abs() > 1e-6)
            );
            assert_eq!(fixture.sound.calls.load(Ordering::Acquire), sound_calls);
            assert_eq!(fixture.sound.resets.load(Ordering::Acquire), sound_resets);
            assert_eq!(new_sound.calls.load(Ordering::Acquire), 0);
            assert_eq!(new_sound.resets.load(Ordering::Acquire), 0);
            drop(buffer);
            fixture.finish();
        }
    }

    #[cfg(windows)]
    #[test]
    fn norm_boost_1377_local_eos_skips_user_latency_change() {
        let mut fixture =
            EffectsPumpFixture::with_stage_delays(false, 0, 0, true, false, |_, _| {
                Box::new(|_| {})
            });
        fixture.send(1.0);
        assert!(processed_reaches(&fixture.buffer, 1));
        assert_eq!(fixture.user.calls.load(Ordering::Acquire), 1);
        fixture.user.reported_latency.store(2400, Ordering::Release);
        fixture.clock.note_audio_decoded_eos(0);
        wait_effects_test(|| fixture.clock.audio_tail_complete());
        let buffer = fixture.buffer.lock().unwrap();
        let mut end = 1.0;
        let mut output = Vec::new();
        for chunk in &buffer.processed {
            assert!((chunk.audible_pts_secs - end).abs() < 1e-9);
            end += chunk.duration_secs;
            output.extend_from_slice(&chunk.samples);
        }
        assert_eq!(fixture.user.calls.load(Ordering::Acquire), 1);
        assert_eq!(output, vec![0.25; 2880]);
        assert!((end - 1.03).abs() < 1e-9);
        drop(buffer);
        fixture.finish();
    }

    #[cfg(windows)]
    #[test]
    fn norm_boost_1377_local_eos_skips_sound_latency_changes_in_same_generation() {
        for new_latency in [0, 4800] {
            let old_latency = 48;
            let mut fixture = EffectsPumpFixture::with_stage_delays(
                false,
                0,
                old_latency,
                false,
                true,
                |_, _| Box::new(|_| {}),
            );
            fixture.send(1.0);
            assert!(processed_reaches(&fixture.buffer, 1));
            assert_eq!(fixture.sound.calls.load(Ordering::Acquire), 1);
            let before = fixture.sound.resets.load(Ordering::Acquire);
            fixture
                .sound
                .reported_latency
                .store(new_latency, Ordering::Release);
            fixture.clock.note_audio_decoded_eos(0);
            wait_effects_test(|| fixture.clock.audio_tail_complete());
            let buffer = fixture.buffer.lock().unwrap();
            let mut end = 1.0;
            let mut gap = 0.0;
            let mut output = Vec::new();
            let first_pdc = buffer
                .processed
                .front()
                .unwrap()
                .pdc_latency_secs_at_process;
            for chunk in &buffer.processed {
                assert!(chunk.audible_pts_secs >= end - 1e-9);
                gap += (chunk.audible_pts_secs - end).max(0.0);
                assert_eq!(chunk.pdc_latency_secs_at_process, first_pdc);
                end = chunk.audible_pts_secs + chunk.duration_secs;
                output.extend_from_slice(&chunk.samples);
            }
            let skipped_frames =
                old_latency as usize + SafetyLimiter::new(48_000, 2).lookahead_frames;
            assert!(gap.abs() < 1e-9);
            assert!((end - (1.03 - skipped_frames as f64 / 48_000.0)).abs() < 1e-9);
            assert_eq!(output, vec![0.25; (1440 - skipped_frames) * 2]);
            assert_eq!(fixture.sound.calls.load(Ordering::Acquire), 1);
            assert_eq!(fixture.sound.resets.load(Ordering::Acquire), before);
            assert_eq!(fixture.chain.effetune.snapshot().unwrap().0, 7);
            drop(buffer);
            fixture.finish();
        }
    }

    // Section 1.1310: use reported latency independently of the small fake delay line,
    // just as latency_changed can arrive without another audio process call.
    #[cfg(windows)]
    impl EffectsPumpFixture {
        fn latency_block(&self, pts: f64) -> ProcessedChunk {
            self.send(pts);
            assert!(processed_reaches(&self.buffer, 1));
            self.buffer.lock().unwrap().processed.pop_front().unwrap()
        }

        fn exceed_sound_latency(&self) {
            self.sound.reported_latency.store(96_000, Ordering::Release);
        }

        fn restore_sound_latency(&self) {
            self.sound.reported_latency.store(4, Ordering::Release);
        }
    }

    #[cfg(windows)]
    fn latency_fixture() -> EffectsPumpFixture {
        let fixture = EffectsPumpFixture::new(false, 4, |_, _| Box::new(|_| {}));
        *fixture.sound.gain.lock().unwrap() = 2.0;
        fixture.latency_block(1.0);
        fixture
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_keeps_slot_and_same_bridge_without_failure() {
        let fixture = latency_fixture();
        let (_, bridge) = fixture.chain.effetune.snapshot().unwrap();
        fixture.exceed_sound_latency();
        fixture.latency_block(1.03);
        let retained = fixture.chain.effetune.snapshot();
        assert!(retained.is_some(), "latency must not report a slot failure");
        let (generation, retained) = retained.unwrap();
        assert_eq!(generation, 7);
        assert!(Arc::ptr_eq(&bridge, &retained));
        assert!(bridge.is_enabled());
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_skips_sound_process_while_user_vst_continues() {
        let fixture = latency_fixture();
        let before = fixture.sound.calls.load(Ordering::Acquire);
        fixture.exceed_sound_latency();
        fixture.latency_block(1.03);
        fixture.latency_block(1.06);
        assert_eq!(fixture.sound.calls.load(Ordering::Acquire), before);
        assert_eq!(fixture.user.calls.load(Ordering::Acquire), 3);
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_outputs_upstream_audio_without_sound_pdc() {
        let fixture = latency_fixture();
        fixture.exceed_sound_latency();
        let chunk = fixture.latency_block(1.03);
        assert_eq!(chunk.effetune_generation, None);
        assert!((chunk.pdc_latency_secs_at_process - (0.015 + 4.0 / 48_000.0)).abs() < 1e-9);
        assert!(
            chunk.samples[480..]
                .iter()
                .all(|s| (*s - 0.25).abs() < 1e-6)
        );
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_recovery_resets_only_sound_once_before_processing_same_seek() {
        let fixture = latency_fixture();
        let serial = fixture.clock.current_seek_serial();
        let user_resets = fixture.user.resets.load(Ordering::Acquire);
        fixture.exceed_sound_latency();
        fixture.latency_block(1.03);
        fixture.sound.events.lock().unwrap().clear();
        fixture.restore_sound_latency();
        fixture.latency_block(1.06);
        fixture.latency_block(1.09);
        assert_eq!(
            *fixture.sound.events.lock().unwrap(),
            ["reset", "process", "process"]
        );
        assert_eq!(fixture.user.resets.load(Ordering::Acquire), user_resets);
        assert_eq!(fixture.user.calls.load(Ordering::Acquire), 4);
        assert_eq!(fixture.clock.current_seek_serial(), serial);
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_recovery_readmits_changed_latency_without_second_reset() {
        let fixture = latency_fixture();
        fixture.exceed_sound_latency();
        fixture.latency_block(1.03);
        fixture.restore_sound_latency();
        fixture
            .sound
            .latency_after_reset
            .store(96_001, Ordering::Release);
        fixture.sound.events.lock().unwrap().clear();
        let chunk = fixture.latency_block(1.06);
        assert_eq!(*fixture.sound.events.lock().unwrap(), ["reset"]);
        assert_eq!(chunk.effetune_generation, None);
        assert!(
            chunk.samples[480..]
                .iter()
                .all(|s| (*s - 0.25).abs() < 1e-6)
        );
        assert!(fixture.chain.effetune.snapshot().is_some());
        assert!(fixture.chain.effetune.is_stale());
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_recovery_publishes_latency_read_after_reset() {
        let fixture = latency_fixture();
        fixture.exceed_sound_latency();
        fixture.latency_block(1.03);
        fixture.restore_sound_latency();
        fixture
            .sound
            .latency_after_reset
            .store(12, Ordering::Release);
        fixture.sound.events.lock().unwrap().clear();
        let chunk = fixture.latency_block(1.06);
        assert_eq!(*fixture.sound.events.lock().unwrap(), ["reset", "process"]);
        assert!((chunk.pdc_latency_secs_at_process - (0.020 + 16.0 / 48_000.0)).abs() < 1e-9);
        assert!(fixture.chain.effetune.snapshot().is_some());
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_recovery_reset_failure_reports_failure_and_keeps_upstream_audio() {
        let fixture = latency_fixture();
        fixture.exceed_sound_latency();
        fixture.latency_block(1.03);
        fixture.restore_sound_latency();
        fixture.sound.fail_reset.store(true, Ordering::Release);
        let calls = fixture.sound.calls.load(Ordering::Acquire);
        let chunk = fixture.latency_block(1.06);
        assert!(fixture.chain.effetune.snapshot().is_none());
        assert_eq!(fixture.sound.calls.load(Ordering::Acquire), calls);
        assert_eq!(chunk.effetune_generation, None);
        assert!(
            chunk.samples[480..]
                .iter()
                .all(|s| (*s - 0.25).abs() < 1e-6)
        );
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_seek_skips_sound_reset_and_recovers_with_one_reset() {
        let fixture = latency_fixture();
        fixture.exceed_sound_latency();
        fixture.sound.events.lock().unwrap().clear();
        fixture.clock.request_seek(2.0);
        fixture.clock.notify_seek_completed(2.0);
        fixture.latency_block(2.0);
        assert!(fixture.sound.events.lock().unwrap().is_empty());
        assert!(fixture.chain.effetune.snapshot().is_some());
        fixture.restore_sound_latency();
        fixture.latency_block(2.02);
        assert_eq!(*fixture.sound.events.lock().unwrap(), ["reset", "process"]);
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_fx_restore_skips_sound_reset_and_recovers_with_one_reset() {
        let fixture = latency_fixture();
        fixture.chain.effects_bypass.store(true, Ordering::Release);
        fixture.latency_block(1.03);
        fixture.exceed_sound_latency();
        fixture.sound.events.lock().unwrap().clear();
        fixture.chain.effects_bypass.store(false, Ordering::Release);
        fixture.latency_block(1.06);
        assert!(fixture.sound.events.lock().unwrap().is_empty());
        assert!(fixture.chain.effetune.snapshot().is_some());
        let user_resets = fixture.user.resets.load(Ordering::Acquire);
        fixture.restore_sound_latency();
        fixture.latency_block(1.09);
        assert_eq!(*fixture.sound.events.lock().unwrap(), ["reset", "process"]);
        assert_eq!(fixture.user.resets.load(Ordering::Acquire), user_resets);
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_handoff_skips_sound_reset_and_recovers_before_process() {
        let fixture = latency_fixture();
        fixture.exceed_sound_latency();
        fixture.sound.events.lock().unwrap().clear();
        // Exercise the actual handoff worker; there is no in-flight pump block.
        let output = AudioOutput::connected_without_output_for_test(48_000)
            .with_dsp_chain_for_test(fixture.chain.clone(), true);
        let handoff = output
            .request_dsp_handoff(Arc::new(crate::video::VideoUiWake::default()))
            .unwrap_or_else(|error| panic!("{error}"));
        let outcome = handoff
            .receiver
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        let LocalDspHandoffResult::Ready(ready) = outcome else {
            panic!("handoff failed");
        };
        assert!(ready.grant());
        let skipped = fixture.sound.events.lock().unwrap().is_empty();
        assert!(skipped, "over-limit handoff must not reset Sound");
        assert!(fixture.chain.effetune.snapshot().is_some());
        // Return ownership to the original pump; the low-latency handoff may
        // reset again, as explicitly accepted by the design.
        drop(output);
        let request = fixture
            .chain
            .coordinator
            .reserve(crate::video::dsp::coordinator::DspOwner::Local {
                pump_instance: 1142,
                epoch: 2,
            })
            .unwrap();
        let ready = fixture
            .chain
            .coordinator
            .wait_handoff(
                request,
                std::time::Instant::now() + std::time::Duration::from_secs(3),
                &fixture.cancel,
            )
            .unwrap();
        assert!(ready.grant());
        fixture.restore_sound_latency();
        fixture.latency_block(1.03);
        assert_eq!(*fixture.sound.events.lock().unwrap(), ["reset", "process"]);
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_exit_skips_sound_flush_but_preserves_user_flush() {
        let mut fixture = latency_fixture();
        fixture.exceed_sound_latency();
        // No more real blocks: the exit itself must re-read the latency.
        fixture.finish();
        assert_eq!(fixture.user.flushes.load(Ordering::Acquire), 1);
        assert_eq!(fixture.sound.flushes.load(Ordering::Acquire), 0);
    }

    #[cfg(windows)]
    #[test]
    fn latency_limit_local_eos_skips_sound_tail_and_preserves_final_limiter_drain() {
        let owner = Arc::new(Mutex::new(None::<Arc<EffectsTestProcessor>>));
        let hook_owner = owner.clone();
        let fixture = EffectsPumpFixture::new(false, 4, move |_, _| {
            Box::new(move |point| {
                if matches!(point, EffectsPumpTestPoint::TailStarted) {
                    hook_owner
                        .lock()
                        .unwrap()
                        .as_ref()
                        .unwrap()
                        .reported_latency
                        .store(96_000, Ordering::Release);
                }
            })
        });
        *owner.lock().unwrap() = Some(fixture.user.clone());
        *fixture.sound.gain.lock().unwrap() = 2.0;
        fixture.latency_block(1.0);
        let before = fixture.sound.calls.load(Ordering::Acquire);
        // Change only the combined admission after the boost block has passed.
        fixture.clock.note_audio_decoded_eos(0);
        let mut samples = Vec::new();
        wait_effects_test(|| {
            for chunk in fixture.buffer.lock().unwrap().processed.drain(..) {
                samples.extend(chunk.samples);
            }
            fixture.clock.audio_tail_complete()
        });
        // Completion is published after the final chunk; collect that too.
        for chunk in fixture.buffer.lock().unwrap().processed.drain(..) {
            samples.extend(chunk.samples);
        }
        assert_eq!(fixture.sound.calls.load(Ordering::Acquire), before + 1);
        assert_eq!(
            samples.len(),
            (SafetyLimiter::new(48_000, 2).lookahead_frames
                + NormalizeBoost::new(48_000).latency_frames())
                * 2
        );
        assert!(samples.iter().any(|s| s.abs() > 1e-6));
        assert!(fixture.chain.effetune.snapshot().is_some());
    }

    #[cfg(windows)]
    fn start_test_pump(
        chain: AudioDspChain,
        control: Arc<LocalDspControl>,
    ) -> (
        Sender<AudioFrame>,
        Sender<()>,
        Arc<AtomicBool>,
        Arc<Mutex<AudioBuffer>>,
        std::thread::JoinHandle<()>,
    ) {
        let buffer = make_buffer(48_000);
        let cancel = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = bounded(2);
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let (event_tx, _event_rx) = bounded(8);
        let event_tx = crate::video::EngineEventSender::new(
            event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let pump_buffer = Arc::clone(&buffer);
        let pump_cancel = Arc::clone(&cancel);
        let pump = std::thread::spawn(move || {
            run_pump(
                audio_rx,
                shutdown_rx,
                pump_buffer,
                pump_cancel,
                make_clock(),
                event_tx,
                playing_state(),
                make_diag(),
                Some(chain),
                Some(control),
            );
        });
        (audio_tx, shutdown_tx, cancel, buffer, pump)
    }

    #[cfg(windows)]
    fn send_test_frame(tx: &Sender<AudioFrame>, pts_secs: f64) {
        tx.send(AudioFrame {
            samples: vec![0.25; 2_880],
            pts_secs,
            stream_index: 0,
            seek_serial: 0,
            duration_secs: 0.03,
            queued_wall_secs: 0.03,
            audio_tx_accounting_epoch: 0,
            seek_target_secs: Some(0.0),
        })
        .unwrap();
    }

    fn processed_reaches(buffer: &Arc<Mutex<AudioBuffer>>, count: usize) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if buffer.lock().unwrap().processed.len() >= count {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        false
    }

    #[cfg(windows)]
    #[test]
    fn other_playing_pump_grant_preserves_dry_pump_commit() {
        use crate::video::dsp::coordinator::{DspOwner, DspProcessingCoordinator};

        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let chain = test_chain(Arc::clone(&coordinator));
        let (at_commit_tx, at_commit_rx) = bounded(1);
        let (release_tx, release_rx) = bounded(1);
        let dry_control = Arc::new(LocalDspControl {
            pump_instance: 91,
            epoch: AtomicU64::new(0),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(true),
            applicable_seen: AtomicBool::new(false),
            test_applicable: AtomicBool::new(false),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: Some(Arc::new(move || {
                at_commit_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            })),
        });
        let (dry_tx, dry_shutdown, dry_cancel, dry_buffer, dry_pump) =
            start_test_pump(chain.clone(), dry_control);
        send_test_frame(&dry_tx, 0.0);
        at_commit_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("dry pump must reach commit");

        let owner_control = Arc::new(LocalDspControl {
            pump_instance: 92,
            epoch: AtomicU64::new(0),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(true),
            applicable_seen: AtomicBool::new(true),
            test_applicable: AtomicBool::new(true),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: None,
        });
        let (owner_tx, owner_shutdown, owner_cancel, owner_buffer, owner_pump) =
            start_test_pump(chain, owner_control);
        let request = coordinator
            .reserve(DspOwner::Local {
                pump_instance: 92,
                epoch: 1,
            })
            .unwrap();
        assert!(
            coordinator
                .wait_handoff(
                    request,
                    std::time::Instant::now() + std::time::Duration::from_secs(1),
                    &AtomicBool::new(false),
                )
                .unwrap()
                .grant()
        );
        send_test_frame(&owner_tx, 0.0);
        let owner_committed = processed_reaches(&owner_buffer, 1);
        release_tx.send(()).unwrap();
        let dry_committed = processed_reaches(&dry_buffer, 1);
        dry_cancel.store(true, Ordering::Release);
        owner_cancel.store(true, Ordering::Release);
        let _ = dry_shutdown.send(());
        let _ = owner_shutdown.send(());
        dry_pump.join().unwrap();
        owner_pump.join().unwrap();
        assert!(
            owner_committed,
            "new owner's playing pump must emit DSP audio"
        );
        assert!(
            dry_committed,
            "unrelated dry pump must retain its audible block"
        );
    }

    #[cfg(windows)]
    #[test]
    fn tokenless_stage_deactivation_preserves_in_flight_dry_audio() {
        use crate::video::dsp::coordinator::{DspOwner, DspProcessingCoordinator};

        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let owner = coordinator
            .reserve(DspOwner::Local {
                pump_instance: 102,
                epoch: 1,
            })
            .unwrap();
        assert!(
            coordinator
                .wait_handoff(
                    owner,
                    std::time::Instant::now() + std::time::Duration::from_secs(1),
                    &AtomicBool::new(false),
                )
                .unwrap()
                .grant()
        );

        let chain = test_chain(Arc::clone(&coordinator));
        let (at_commit_tx, at_commit_rx) = bounded(1);
        let (release_tx, release_rx) = bounded(1);
        let control = Arc::new(LocalDspControl {
            pump_instance: 101,
            epoch: AtomicU64::new(0),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(true),
            applicable_seen: AtomicBool::new(true),
            test_applicable: AtomicBool::new(true),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: Some(Arc::new(move || {
                at_commit_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            })),
        });
        let mut output = AudioOutput::connected_without_output_for_test(48_000);
        output.dsp_control = Some(Arc::clone(&control));
        let (audio_tx, shutdown_tx, cancel, buffer, pump) = start_test_pump(chain, control);
        send_test_frame(&audio_tx, 0.0);
        at_commit_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("dry block must pause before commit");

        output.set_dsp_applicable_for_test(false);
        assert!(!output.newly_applicable_dsp());
        release_tx.send(()).unwrap();
        let committed = processed_reaches(&buffer, 1);
        cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.send(());
        pump.join().unwrap();
        drop(output);
        assert!(
            committed,
            "deactivation must not discard an unrelated dry block"
        );
        assert!(coordinator.is_granted(owner));
    }

    #[cfg(windows)]
    #[test]
    fn no_stage_pump_uses_only_atomic_gate_while_coordinator_lock_is_held() {
        use crate::video::dsp::coordinator::DspProcessingCoordinator;

        let coordinator = Arc::new(DspProcessingCoordinator::default());
        let chain = test_chain(Arc::clone(&coordinator));
        let control = Arc::new(LocalDspControl {
            pump_instance: 93,
            epoch: AtomicU64::new(0),
            chain: chain.clone(),
            dsp_armed: AtomicBool::new(false),
            applicable_seen: AtomicBool::new(false),
            test_applicable: AtomicBool::new(false),
            test_handoff_spawn_failure: AtomicBool::new(false),
            test_handoff_attempts: AtomicU64::new(0),
            before_dry_commit: None,
        });
        let (audio_tx, shutdown_tx, cancel, buffer, pump) = start_test_pump(chain, control);
        send_test_frame(&audio_tx, 0.0);
        assert!(processed_reaches(&buffer, 1));

        let (locked_tx, locked_rx) = bounded(1);
        let (release_tx, release_rx) = bounded(1);
        let holder = std::thread::spawn(move || {
            coordinator.with_state_lock_for_test(|| {
                locked_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            });
        });
        locked_rx.recv().unwrap();
        send_test_frame(&audio_tx, 0.03);
        let committed_while_locked = processed_reaches(&buffer, 2);
        release_tx.send(()).unwrap();
        holder.join().unwrap();
        cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.send(());
        pump.join().unwrap();
        assert!(
            committed_while_locked,
            "no-stage pump must not take the coordinator lock"
        );
    }

    fn make_clock() -> Arc<AvClock> {
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(0.6, seek_serial));
        clock.set_playing(true);
        clock.notify_audio_active();
        clock
    }

    pub(super) fn make_buffer(sample_rate: u32) -> Arc<Mutex<AudioBuffer>> {
        Arc::new(Mutex::new(AudioBuffer {
            revoked: false,

            #[cfg(test)]
            before_clock_write: None,
            #[cfg(test)]
            pump_commit_for_test: None,
            #[cfg(test)]
            before_pump_commit_for_test: None,

            first_consumed_ns: None,
            last_consumed_ns: None,
            processed: std::collections::VecDeque::new(),
            #[cfg(feature = "test-script")]
            last_processed_frequency_hz: None,
            drain_offset_in_first: 0,
            raw_pending: std::collections::VecDeque::new(),
            next_pts_secs: 0.0,
            sample_rate,
            samples_per_sec: sample_rate as f64 * 2.0,
            pump_seek_serial: 0,
            last_fill_stale_clear_logged_serial: 0,
            pdc_latency_secs: 0.0,
            pdc_latency_secs_applied: 0.0,
        }))
    }

    /// PLAYING engine state を test 用に作る。
    fn playing_state() -> Arc<AtomicU8> {
        Arc::new(AtomicU8::new(state_code::PLAYING))
    }

    /// テスト用 AudioDiagnostics (= atomic 全 0、started_at = now)。
    pub(super) fn make_diag() -> Arc<AudioDiagnostics> {
        Arc::new(AudioDiagnostics::new(std::time::Instant::now()))
    }

    /// テスト用の processed chunk を作る。
    fn make_chunk(samples: Vec<f32>, pts_secs: f64, samples_per_sec: f64) -> ProcessedChunk {
        let duration_secs = samples.len() as f64 / samples_per_sec;
        ProcessedChunk {
            samples,
            audible_pts_secs: pts_secs,
            duration_secs,
            source_secs_per_output_sec: 1.0,
            seek_serial: 0,
            pdc_latency_secs_at_process: 0.0,
            effetune_generation: None,
        }
    }

    /// Stereo device memory and an injected frame clock; never sleeps or opens hardware.
    #[derive(Clone, Default)]
    struct RecordedOutput1351 {
        written: Vec<f32>,
        fifo: std::collections::VecDeque<f32>,
        played_frames: u64,
    }
    impl RecordedOutput1351 {
        fn write(&mut self, samples: &[f32]) {
            self.written.extend_from_slice(samples);
            self.fifo.extend(samples.iter().copied());
        }
        fn take(&mut self, frames: usize) {
            assert!(self.fifo.len() >= frames * 2, "fake device underrun");
            self.fifo.drain(..frames * 2);
            self.played_frames += frames as u64;
        }
    }

    fn recorded_stream1351(
        buffer: &Arc<Mutex<AudioBuffer>>,
        clock: &Arc<AvClock>,
        state: &Arc<AtomicU8>,
        diagnostics: &Arc<AudioDiagnostics>,
        callbacks: usize,
        exclusive: bool,
        mut before_write: impl FnMut(usize),
    ) -> RecordedOutput1351 {
        use super::super::audio_device::exclusive::{Wake, render_loop};
        use std::cell::{Cell, RefCell};
        let device = RefCell::new(RecordedOutput1351::default());
        let tick = Cell::new(0);
        let start = std::time::Instant::now();
        let mut write = |frames: u32| {
            before_write(tick.get());
            let mut out = vec![f32::NAN; frames as usize * 2];
            super::super::clock::with_audio_output_wall_for_test(
                start + std::time::Duration::from_millis(tick.get() as u64 * 10),
                || fill_output(&mut out, buffer, clock, state, diagnostics, None),
            );
            device.borrow_mut().write(&out);
            Ok::<_, &'static str>(())
        };
        if exclusive {
            render_loop(
                3528,
                std::time::Duration::from_millis(220),
                crate::video::audio_device::exclusive::startup_deadline(
                    std::time::Duration::from_millis(220),
                    std::time::Duration::from_millis(80),
                ),
                || Ok((device.borrow().fifo.len() / 2) as u32),
                &mut write,
                || Ok(start),
                |_| {},
                || Ok(()),
                || {
                    let n = tick.get() + 1;
                    tick.set(n);
                    if n >= callbacks {
                        return Ok(Wake::Stop);
                    }
                    device.borrow_mut().take(441);
                    Ok(Wake::Audio)
                },
                || start + std::time::Duration::from_millis(tick.get() as u64 * 10),
                |_| "fake startup timeout",
                || "fake full timeout",
            )
            .unwrap();
        } else {
            for n in 0..callbacks {
                tick.set(n);
                if n > 0 {
                    device.borrow_mut().take(441);
                }
                write(441).unwrap();
            }
        }
        device.into_inner()
    }

    #[test]
    fn next_video_writes_no_previous_audio_or_glitch_before_its_first_sample() {
        for exclusive in [true, false] {
            // Close an actually playing previous source, then exercise its revoked callback.
            let old = make_buffer(44_100);
            let old_clock = make_clock();
            old_clock.set_volume(1.0);
            old.lock()
                .unwrap()
                .processed
                .push_back(make_chunk(vec![0.5; 44_100], 0.0, 88_200.0));
            let state = playing_state();
            let diag = make_diag();
            let prior = recorded_stream1351(&old, &old_clock, &state, &diag, 3, exclusive, |_| {});
            assert!(prior.written.contains(&0.5));
            revoke_candidate_buffer(&old);
            let revoked =
                recorded_stream1351(&old, &old_clock, &state, &diag, 2, exclusive, |_| {});
            assert!(revoked.written.iter().all(|s| *s == 0.0));

            let clock = make_clock();
            clock.set_volume(1.0);
            clock.set_playing(false);
            state.store(state_code::PAUSED, Ordering::Release);
            let (tx, rx) = bounded(4);
            let (events, _events_rx) = bounded(8);
            let mut audio = AudioOutput::pumping_without_device_for_test(
                44_100,
                rx,
                clock.clone(),
                crate::video::EngineEventSender::new(
                    events,
                    Arc::new(crate::video::VideoUiWake::default()),
                ),
                state.clone(),
            );
            let (committed, ack) = bounded(4);
            audio.buffer.lock().unwrap().pump_commit_for_test = Some(committed);
            let send = |serial, offset: usize, count: usize, value| {
                tx.send(AudioFrame {
                    samples: vec![value; count * 2],
                    pts_secs: offset as f64 / 44_100.0,
                    stream_index: 0,
                    seek_serial: serial,
                    duration_secs: count as f64 / 44_100.0,
                    queued_wall_secs: 0.0,
                    audio_tx_accounting_epoch: 0,
                    seek_target_secs: Some(0.0),
                })
                .unwrap();
                ack.recv_timeout(std::time::Duration::from_secs(2))
                    .expect("pump commit barrier");
            };
            // Serial zero has a distinct marker, queued before the pre-play seek.
            // It is longer than both fixed delays (15 ms), or nothing would be committed.
            send(0, 0, 1323, -0.25);
            clock.request_seek(0.0);
            clock.notify_seek_completed(0.0);
            let serial = clock.current_seek_serial();
            assert_eq!(serial, 1);
            clock.clear_seek_target_override(serial);
            let preplay = recorded_stream1351(
                &audio.buffer,
                &clock,
                &state,
                &audio.diagnostics,
                2,
                exclusive,
                |_| {},
            );
            assert!(preplay.written.iter().all(|s| *s == 0.0));
            clock.set_playing(true);
            state.store(state_code::PLAYING, Ordering::Release);
            let mut supplied = 0;
            let next = recorded_stream1351(
                &audio.buffer,
                &clock,
                &state,
                &audio.diagnostics,
                65,
                exclusive,
                |_| {
                    // The first supply is the 80ms exclusive prefill, or 30ms when shared
                    // to cover both fixed delays; later writes consume exactly 10ms.
                    let count = match (supplied, exclusive) {
                        (0, true) => 3528,
                        (0, false) => 1323,
                        _ => 441,
                    };
                    // Packets never straddle the known silence boundary.
                    let mut left = count;
                    while left > 0 {
                        let n = if supplied < 22_050 {
                            left.min(22_050 - supplied)
                        } else {
                            left
                        };
                        send(
                            serial,
                            supplied,
                            n,
                            if supplied < 22_050 { 0.0 } else { 0.125 },
                        );
                        supplied += n;
                        left -= n;
                    }
                },
            );
            // Own and join the fake pump explicitly, without detached cleanup races.
            audio.cancel.store(true, Ordering::Release);
            audio.shutdown_tx.try_send(()).unwrap();
            audio.pump.take().unwrap().join().unwrap();
            let first = next
                .written
                .iter()
                .position(|s| *s != 0.0)
                .expect("next source must become audible");
            assert!(first >= 22_050 * 2);
            assert!(next.written[..first].iter().all(|s| *s == 0.0));
            assert!(next.written[first..].iter().all(|s| *s == 0.125));
            assert!(!next.written.contains(&0.5));
            assert!(!next.written.contains(&-0.25), "serial zero leaked");
            assert_eq!(next.written.windows(2).filter(|w| w[0] != w[1]).count(), 1);
        }
    }

    struct Device1408 {
        feed: std::sync::Weak<super::super::audio_device::feed::Feed>,
        record: Mutex<RecordedOutput1351>,
        stops: std::sync::atomic::AtomicUsize,
        exclusive: bool,
    }
    impl Device1408 {
        fn tick(&self) -> Vec<f32> {
            self.tick_frames(441)
        }
        fn tick_frames(&self, frames: usize) -> Vec<f32> {
            let mut record = self.record.lock().unwrap();
            record.take(frames);
            let mut samples = vec![f32::NAN; frames * 2];
            let token = self.feed.upgrade().unwrap().render(&mut samples);
            record.write(&samples);
            if self.exclusive {
                super::super::audio_device::feed::Feed::written(token, frames as u32);
            }
            samples
        }
    }
    struct Physical1408(Arc<Device1408>);
    impl super::super::audio_device::PhysicalOutput for Physical1408 {}
    impl Drop for Physical1408 {
        fn drop(&mut self) {
            self.0.stops.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn exclusive_reopen_writes_only_silence_until_ready_then_every_first_sample_in_order() {
        use super::super::audio_device::{self, *};
        use audio_device::connection::OpenError;
        use audio_device::exclusive::{Wake, render_loop, startup_deadline};
        use std::cell::Cell;
        use std::time::{Duration, Instant};

        let mut old =
            super::super::VideoPlayer::stream_ready_disconnected_for_test("old-reopen.mp4".into());
        let time = audio_device::ledger::ManualTime::new();
        let standby = Duration::from_millis(300);
        let selection = OutputSelection {
            mode: crate::settings::AudioOutputMode::WasapiExclusive,
            device_id: Some("fake-1408".into()),
            label: "fake-1408".into(),
        };
        let (previous, worker) = AudioOutputRequest::selected_joinable_with_timing_for_test(
            old.engine_event_tx.clone(),
            selection.clone(),
            time.timing(standby, Duration::from_millis(110)),
        );
        let old_devices = Arc::new(Mutex::new(Vec::new()));
        arm_player1408(
            &mut old,
            &previous,
            selection.clone(),
            old_devices.clone(),
            0.5,
        );
        let old_device = old_devices.lock().unwrap()[0].clone();
        assert!(old_device.tick().iter().all(|sample| *sample == 0.5));
        old.shutdown();
        previous.service_barrier_for_test();
        assert!(old_device.tick().iter().all(|sample| *sample == 0.0));
        time.advance(standby);
        previous.service_barrier_for_test();
        assert_eq!(old_device.stops.load(Ordering::SeqCst), 1);

        let (wake, _events) = bounded(8);
        let request = previous.sibling_for_test(
            crate::video::EngineEventSender::new(
                wake,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            selection.clone(),
        );
        let buffer = make_buffer(44_100);
        let render_buffer = buffer.clone();
        let revoke_buffer = buffer.clone();
        let clock = make_clock();
        clock.set_volume(1.0);
        clock.set_muted(false);
        let state = playing_state();
        let diag = make_diag();
        let devices = Arc::new(Mutex::new(Vec::<Arc<Device1408>>::new()));
        let physical_devices = devices.clone();
        request.arm(
            Box::new(ConnectionJob(
                move |ledger: &mut ledger::Ledger, request: &Arc<AudioOutputRequest>| {
                    connection::open(
                        ledger,
                        request,
                        &selection,
                        connection::Target {
                            endpoint: "fake-1408".into(),
                            label: "fake-1408".into(),
                            rate: 44_100,
                            mix_sample_rate: None,
                        },
                        &render_buffer,
                        |_| {
                            assert_eq!(render_buffer.lock().unwrap().next_pts_secs, 0.0);
                            let buffer = render_buffer.clone();
                            let clock = clock.clone();
                            let state = state.clone();
                            let diag = diag.clone();
                            feed::Source::new(request, diag.clone(), move |samples| {
                                fill_output(samples, &buffer, &clock, &state, &diag, None)
                            })
                        },
                        |kind, target, feed, _| {
                            assert_eq!(kind, BackendKind::WasapiExclusive);
                            let device = Arc::new(Device1408 {
                                feed: Arc::downgrade(&feed),
                                record: Mutex::new(RecordedOutput1351::default()),
                                stops: std::sync::atomic::AtomicUsize::new(0),
                                exclusive: true,
                            });
                            let first = {
                                let mut devices = physical_devices.lock().unwrap();
                                assert!(devices.len() < 2);
                                assert!(
                                    devices
                                        .iter()
                                        .all(|device| device.stops.load(Ordering::SeqCst) == 1)
                                );
                                let first = devices.is_empty();
                                devices.push(device.clone());
                                first
                            };
                            let stream = Physical1408(device.clone());
                            let origin = Instant::now();
                            let ticks = Cell::new(0u64);
                            let ready = Cell::new(false);
                            let full_timeout = Duration::from_millis(220);
                            let result = render_loop(
                                3528,
                                full_timeout,
                                startup_deadline(full_timeout, Duration::from_millis(80)),
                                || Ok((device.record.lock().unwrap().fifo.len() / 2) as u32),
                                |frames| {
                                    let mut samples = vec![f32::NAN; frames as usize * 2];
                                    feed::Feed::written(feed.render(&mut samples), frames);
                                    device.record.lock().unwrap().write(&samples);
                                    Ok(())
                                },
                                || Ok(origin),
                                |_| ready.set(true),
                                || Ok(()),
                                || {
                                    // Hand the successful fake's subsequent callbacks to the test.
                                    if ready.get() {
                                        return Ok(Wake::Stop);
                                    }
                                    ticks.set(ticks.get() + 1);
                                    if !first || ticks.get() == 1 {
                                        device.record.lock().unwrap().take(if first {
                                            3528
                                        } else {
                                            441
                                        });
                                    }
                                    Ok(Wake::Audio)
                                },
                                || origin + Duration::from_millis(ticks.get() * 10),
                                |_| OpenError::NotStarted("injected startup timeout".into()),
                                || panic!("unexpected failure after startup"),
                            );
                            if let Err(error) = result {
                                assert!(first);
                                drop(feed.end());
                                // Mark first-attempt bookkeeping so skipping the fresh buffer
                                // on reopen is observable even though no decoded PCM exists yet.
                                render_buffer.lock().unwrap().next_pts_secs = 7.0;
                                return Err(error);
                            }
                            assert!(!first && ready.get());
                            let mut format = OpenedFormat::shared(
                                target.rate,
                                target.endpoint.clone(),
                                target.label.clone(),
                            );
                            format.backend = kind;
                            format.device_buffer_duration = Duration::from_millis(80);
                            Ok((Box::new(stream) as PhysicalStream, format))
                        },
                    )
                },
            )),
            Box::new(move || {
                revoke_candidate_buffer(&revoke_buffer);
            }),
        );
        assert!(
            matches!(request.begin(true), OutputState::Ready { format, .. }
            if format.backend == BackendKind::WasapiExclusive && format.fallback_notice.is_none())
        );
        let devices = devices.lock().unwrap();
        assert_eq!(devices.len(), 2);
        let first = &devices[0];
        let second = &devices[1];
        assert_eq!(first.stops.load(Ordering::SeqCst), 1);
        assert_eq!(first.record.lock().unwrap().written, vec![0.0; 3528 * 4]);
        assert!(second.tick().iter().all(|sample| *sample == 0.0));
        let silent_samples = (3528 + 10 * 441) * 2;
        assert_eq!(
            second.record.lock().unwrap().written,
            vec![0.0; silent_samples]
        );

        // As in the decoder, supply the new media only after Ready. Each stereo
        // sample is distinct, with chunk boundaries independent of device writes.
        let samples: Vec<f32> = (1..=3 * 441 * 2)
            .map(|sample| sample as f32 / 8192.0)
            .collect();
        for (index, chunk) in samples.chunks(257 * 2).enumerate() {
            buffer.lock().unwrap().processed.push_back(make_chunk(
                chunk.to_vec(),
                index as f64 * 257.0 / 44_100.0,
                88_200.0,
            ));
        }
        for _ in 0..3 {
            second.tick();
        }
        let record = second.record.lock().unwrap();
        assert!(
            record.written[..silent_samples]
                .iter()
                .all(|sample| *sample == 0.0)
        );
        assert_eq!(&record.written[silent_samples..], samples.as_slice());
        assert!(!record.written.contains(&0.5));
        drop(record);
        drop(devices);
        request.close();
        request.service_barrier_for_test();
        drop(request);
        drop(old);
        drop(previous);
        worker.join().unwrap();
    }

    fn arm_player1408(
        player: &mut super::super::VideoPlayer,
        request: &Arc<super::super::audio_device::AudioOutputRequest>,
        selection: super::super::audio_device::OutputSelection,
        devices: Arc<Mutex<Vec<Arc<Device1408>>>>,
        marker: f32,
    ) {
        arm_player1408_at_rate(player, request, selection, devices, marker, 44_100);
    }

    fn arm_player1408_at_rate(
        player: &mut super::super::VideoPlayer,
        request: &Arc<super::super::audio_device::AudioOutputRequest>,
        selection: super::super::audio_device::OutputSelection,
        devices: Arc<Mutex<Vec<Arc<Device1408>>>>,
        marker: f32,
        rate: u32,
    ) {
        use super::super::audio_device::{self, *};
        let clock = player.clock.clone();
        clock.set_volume(1.0);
        clock.set_muted(false);
        clock.set_playing(true);
        clock.notify_audio_active();
        player
            .engine_state_atomic
            .store(state_code::PLAYING, Ordering::Release);
        let audio = player.audio.as_ref().unwrap();
        let source = audio.buffer.clone();
        let render_source = source.clone();
        let render_clock = clock.clone();
        let render_state = player.engine_state_atomic.clone();
        let diagnostics = audio.diagnostics.clone();
        diagnostics.publish_request_id(request.id());
        request.arm(
            Box::new(ConnectionJob(
                move |ledger: &mut ledger::Ledger, request: &Arc<AudioOutputRequest>| {
                    audio_device::connection::open(
                        ledger,
                        request,
                        &selection,
                        connection::Target {
                            endpoint: "fake-1408".into(),
                            label: "fake-1408".into(),
                            rate,
                            mix_sample_rate: Some(rate),
                        },
                        &render_source,
                        |_| {
                            let buffer = render_source.clone();
                            let clock = render_clock.clone();
                            let state = render_state.clone();
                            let diag = diagnostics.clone();
                            feed::Source::new(request, diagnostics.clone(), move |samples| {
                                fill_output(samples, &buffer, &clock, &state, &diag, None)
                            })
                        },
                        |kind, target, feed, _| {
                            let exclusive = kind == BackendKind::WasapiExclusive;
                            assert!(
                                !devices.lock().unwrap().iter().any(|device| {
                                    device.stops.load(Ordering::SeqCst) == 0
                                        && (exclusive || device.exclusive)
                                }),
                                "incompatible physical output still open"
                            );
                            let capacity_ms = if exclusive { 80 } else { 22 };
                            let capacity = (rate * capacity_ms / 1000) as usize;
                            let mut record = RecordedOutput1351::default();
                            let mut samples = vec![f32::NAN; capacity * 2];
                            let _ = feed.render(&mut samples);
                            assert!(samples.iter().all(|sample| *sample == 0.0));
                            record.write(&samples);
                            let device = Arc::new(Device1408 {
                                feed: Arc::downgrade(&feed),
                                record: Mutex::new(record),
                                stops: std::sync::atomic::AtomicUsize::new(0),
                                exclusive,
                            });
                            devices.lock().unwrap().push(device.clone());
                            let mut format = OpenedFormat::shared(
                                target.rate,
                                target.endpoint.clone(),
                                target.label.clone(),
                            );
                            format.backend = kind;
                            if exclusive {
                                format.device_buffer_duration = std::time::Duration::from_secs_f64(
                                    capacity as f64 / rate as f64,
                                );
                            }
                            Ok((Box::new(Physical1408(device)) as PhysicalStream, format))
                        },
                    )
                },
            )),
            Box::new(move || {
                revoke_candidate_buffer(&source);
            }),
        );
        assert!(matches!(request.begin(true), OutputState::Ready { .. }));
        player
            .clock
            .audio_output_request
            .set(request.clone())
            .ok()
            .unwrap();
        player.audio = Some(
            player
                .audio
                .take()
                .unwrap()
                .with_output_request_for_test(request.clone()),
        );
        player
            .audio
            .as_ref()
            .unwrap()
            .buffer
            .lock()
            .unwrap()
            .processed
            .push_back(make_chunk(
                vec![marker; rate as usize * 2],
                0.0,
                rate as f64 * 2.0,
            ));
    }

    fn closing_output1408(exclusive: bool, decode_ended_first: bool, reuse: bool) {
        use super::super::audio_device::{self, *};
        use std::time::Duration;
        let mut first =
            super::super::VideoPlayer::stream_ready_disconnected_for_test("old-1408.mp4".into());
        let time = audio_device::ledger::ManualTime::new();
        let standby = Duration::from_millis(300);
        let selection = OutputSelection {
            mode: if exclusive {
                crate::settings::AudioOutputMode::WasapiExclusive
            } else {
                crate::settings::AudioOutputMode::Shared
            },
            device_id: Some("fake-1408".into()),
            label: "fake-1408".into(),
        };
        let (request, worker) = AudioOutputRequest::selected_joinable_with_timing_for_test(
            first.engine_event_tx.clone(),
            selection.clone(),
            time.timing(standby, Duration::from_millis(110)),
        );
        let devices = Arc::new(Mutex::new(Vec::new()));
        arm_player1408(
            &mut first,
            &request,
            selection.clone(),
            devices.clone(),
            0.5,
        );
        let device = devices.lock().unwrap()[0].clone();
        for _ in 0..11 {
            assert!(device.tick().iter().all(|s| *s == 0.5));
        }
        if decode_ended_first {
            request.lost(OutputFailure::DecodeEnded);
        }
        first.shutdown();
        assert!(device.tick().iter().all(|s| *s == 0.0));
        request.service_barrier_for_test();
        for _ in 0..10 {
            assert!(device.tick().iter().all(|s| *s == 0.0));
        }
        assert_eq!(device.stops.load(Ordering::SeqCst), 0);
        if reuse {
            let mut second = super::super::VideoPlayer::stream_ready_disconnected_for_test(
                "new-1408.mp4".into(),
            );
            let next = request.sibling_for_test(second.engine_event_tx.clone(), selection.clone());
            arm_player1408(&mut second, &next, selection, devices.clone(), 0.125);
            assert_eq!(devices.lock().unwrap().len(), 1);
            assert!(device.tick().iter().all(|s| *s == 0.125));
            assert_eq!(device.stops.load(Ordering::SeqCst), 0);
            second.shutdown();
            next.service_barrier_for_test();
            for _ in 0..10 {
                assert!(device.tick().iter().all(|s| *s == 0.0));
            }
            drop(second);
            drop(next);
        }
        time.advance(standby - Duration::from_millis(1));
        request.service_barrier_for_test();
        assert_eq!(device.stops.load(Ordering::SeqCst), 0);
        assert!(device.tick().iter().all(|s| *s == 0.0));
        time.advance(Duration::from_millis(1));
        request.service_barrier_for_test();
        assert_eq!(device.stops.load(Ordering::SeqCst), 1);
        assert!(device.record.lock().unwrap().fifo.iter().all(|s| *s == 0.0));
        drop(first);
        drop(request);
        worker.join().unwrap();
    }
    #[test]
    fn shutdown_reuses_shared_and_exclusive_with_new_player_pcm() {
        for exclusive in [false, true] {
            closing_output1408(exclusive, false, true);
        }
    }

    #[test]
    fn new_and_reused_outputs_use_actual_rate_for_fill_and_clock() {
        use super::super::audio_device::{self, *};
        use std::time::{Duration, Instant};
        for exclusive in [false, true] {
            for rate in [44_100u32, 96_000] {
                let time = audio_device::ledger::ManualTime::new();
                let selection = OutputSelection {
                    mode: if exclusive {
                        crate::settings::AudioOutputMode::WasapiExclusive
                    } else {
                        crate::settings::AudioOutputMode::Shared
                    },
                    device_id: Some("fake-1408".into()),
                    label: "fake-1408".into(),
                };
                let mut first = super::super::VideoPlayer::stream_ready_disconnected_for_test(
                    "rate-first.mp4".into(),
                );
                let (request, worker) = AudioOutputRequest::selected_joinable_with_timing_for_test(
                    first.engine_event_tx.clone(),
                    selection.clone(),
                    time.timing(Duration::from_millis(300), Duration::from_millis(110)),
                );
                let devices = Arc::new(Mutex::new(Vec::new()));
                let check = |player: &super::super::VideoPlayer,
                             device: &Device1408,
                             marker: f32| {
                    let diagnostics = &player.audio.as_ref().unwrap().diagnostics;
                    let frames = (rate / 100) as usize;
                    player.clock.set_paused_position(0.0);
                    let origin = Instant::now();
                    for tick in 1..=3 {
                        let samples = super::super::clock::with_audio_output_wall_for_test(
                            origin + Duration::from_millis(tick * 10),
                            || device.tick_frames(frames),
                        );
                        assert!(samples.iter().all(|sample| *sample == marker));
                        assert_eq!(
                            diagnostics.output_frames_total.load(Ordering::Acquire),
                            tick * frames as u64
                        );
                        assert!(
                            (player.clock.anchor_pts_for_test() - tick as f64 * 0.01).abs() < 1e-6,
                            "rate={rate}, exclusive={exclusive}, tick={tick}, clock={}",
                            player.clock.anchor_pts_for_test()
                        );
                    }
                };
                assert_eq!(
                    first
                        .audio
                        .as_ref()
                        .unwrap()
                        .buffer
                        .lock()
                        .unwrap()
                        .sample_rate,
                    48_000
                );
                arm_player1408_at_rate(
                    &mut first,
                    &request,
                    selection.clone(),
                    devices.clone(),
                    0.5,
                    rate,
                );
                let device = devices.lock().unwrap()[0].clone();
                check(&first, &device, 0.5);
                first.shutdown();
                request.service_barrier_for_test();
                let mut second = super::super::VideoPlayer::stream_ready_disconnected_for_test(
                    "rate-second.mp4".into(),
                );
                assert_eq!(
                    second
                        .audio
                        .as_ref()
                        .unwrap()
                        .buffer
                        .lock()
                        .unwrap()
                        .sample_rate,
                    48_000
                );
                let next =
                    request.sibling_for_test(second.engine_event_tx.clone(), selection.clone());
                arm_player1408_at_rate(&mut second, &next, selection, devices.clone(), 0.125, rate);
                assert_eq!(devices.lock().unwrap().len(), 1);
                check(&second, &device, 0.125);
                second.shutdown();
                drop(second);
                drop(next);
                drop(first);
                drop(request);
                worker.join().unwrap();
            }
        }
    }

    #[test]
    fn reuse_before_next_callback_preserves_device_tail_but_writes_only_new_pcm() {
        use super::super::audio_device::{self, *};
        use std::time::Duration;
        for exclusive in [false, true] {
            let time = audio_device::ledger::ManualTime::new();
            let selection = OutputSelection {
                mode: if exclusive {
                    crate::settings::AudioOutputMode::WasapiExclusive
                } else {
                    crate::settings::AudioOutputMode::Shared
                },
                device_id: Some("fake-1408".into()),
                label: "fake-1408".into(),
            };
            let mut first = super::super::VideoPlayer::stream_ready_disconnected_for_test(
                "tail-old.mp4".into(),
            );
            let (request, worker) = AudioOutputRequest::selected_joinable_with_timing_for_test(
                first.engine_event_tx.clone(),
                selection.clone(),
                time.timing(Duration::from_millis(300), Duration::from_millis(110)),
            );
            let devices = Arc::new(Mutex::new(Vec::new()));
            arm_player1408(
                &mut first,
                &request,
                selection.clone(),
                devices.clone(),
                0.5,
            );
            let device = devices.lock().unwrap()[0].clone();
            for _ in 0..11 {
                assert!(device.tick().iter().all(|sample| *sample == 0.5));
            }
            let before = device.record.lock().unwrap().clone();
            assert!(before.fifo.iter().all(|sample| *sample == 0.5));
            first.shutdown();
            request.service_barrier_for_test();
            let mut second = super::super::VideoPlayer::stream_ready_disconnected_for_test(
                "tail-new.mp4".into(),
            );
            let next = request.sibling_for_test(second.engine_event_tx.clone(), selection.clone());
            arm_player1408(&mut second, &next, selection, devices.clone(), 0.125);
            assert_eq!(devices.lock().unwrap().len(), 1);
            {
                let record = device.record.lock().unwrap();
                assert_eq!(record.played_frames, before.played_frames);
                assert_eq!(record.written, before.written);
                assert_eq!(record.fifo, before.fifo);
            }
            let samples = device.tick();
            assert!(samples.iter().all(|sample| *sample == 0.125));
            {
                let record = device.record.lock().unwrap();
                assert_eq!(record.played_frames, before.played_frames + 441);
                let queued = before.fifo.len() - 882;
                assert!(record.fifo.iter().take(queued).all(|sample| *sample == 0.5));
                assert!(
                    record
                        .fifo
                        .iter()
                        .skip(queued)
                        .all(|sample| *sample == 0.125)
                );
                assert_eq!(&record.written[before.written.len()..], samples.as_slice());
            }
            second.shutdown();
            drop(second);
            drop(next);
            drop(first);
            drop(request);
            worker.join().unwrap();
        }
    }
    #[test]
    fn shutdown_standby_writes_silence_until_expiry() {
        for exclusive in [false, true] {
            closing_output1408(exclusive, false, false);
        }
    }
    #[test]
    fn decode_ended_before_shutdown_standby_writes_silence_until_expiry() {
        for exclusive in [false, true] {
            closing_output1408(exclusive, true, false);
        }
    }

    pub(crate) struct StandbyTestOutput {
        request: Arc<super::super::audio_device::AudioOutputRequest>,
        time: super::super::audio_device::ledger::ManualTime,
        device: Arc<Device1408>,
    }
    impl StandbyTestOutput {
        pub(crate) fn assert_still_in_use(&self) {
            self.time.advance(std::time::Duration::from_millis(310));
            self.request.service_barrier_for_test();
            assert!(self.request.ready());
            assert_eq!(self.device.stops.load(Ordering::SeqCst), 0);
            assert!(self.device.feed.upgrade().is_some());
        }
    }
    impl Drop for StandbyTestOutput {
        fn drop(&mut self) {
            self.request.close();
        }
    }
    pub(crate) fn install_standby_test_output(
        player: &mut super::super::VideoPlayer,
        exclusive: bool,
    ) -> StandbyTestOutput {
        use super::super::audio_device::*;
        use std::time::Duration;
        let time = ledger::ManualTime::new();
        let selection = OutputSelection {
            mode: if exclusive {
                crate::settings::AudioOutputMode::WasapiExclusive
            } else {
                crate::settings::AudioOutputMode::Shared
            },
            device_id: Some("fake-1408".into()),
            label: "fake-1408".into(),
        };
        let (request, _worker) = AudioOutputRequest::selected_joinable_with_timing_for_test(
            player.engine_event_tx.clone(),
            selection.clone(),
            time.timing(Duration::from_millis(300), Duration::from_millis(110)),
        );
        let devices = Arc::new(Mutex::new(Vec::new()));
        arm_player1408(player, &request, selection, devices.clone(), 0.5);
        let device = devices.lock().unwrap()[0].clone();
        StandbyTestOutput {
            request,
            time,
            device,
        }
    }

    #[cfg(windows)]
    #[test]
    fn paused_seek_track_switch_eof_and_loop_keep_physical_output_in_use() {
        for exclusive in [false, true] {
            let mut player = super::super::VideoPlayer::stream_ready_disconnected_for_test(
                "transport-1408.mp4".into(),
            );
            player.configure_native_timing_for_test(0.0, 30.0, true, false);
            player.set_opened_audio_stream_for_test(2, 1);
            let output = install_standby_test_output(&mut player, exclusive);
            {
                use super::super::engine::state::{AudioEvent, DecoderEvent};
                let mut actor = player.engine.lock().unwrap();
                actor.begin_loading();
                actor.handle_decoder_event(DecoderEvent::InfoReceived {
                    epoch: 0,
                    duration_secs: 30.0,
                    has_audio: true,
                    has_video: true,
                });
                actor.handle_audio_event(AudioEvent::BufferReady {
                    epoch: 0,
                    pts: 0.0,
                    wall_now: std::time::Instant::now(),
                });
                actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch: 0, pts: 0.0 });
                actor.apply_command(super::super::engine::actor::TransportCommand::Play);
            }
            player.set_playing(false);
            output.assert_still_in_use();
            player.seek_paused(5.0);
            output.assert_still_in_use();
            assert_ne!(
                player.select_audio_track(1).outcome,
                super::super::audio_track_selection::AudioTrackSelectOutcome::Rejected
            );
            output.assert_still_in_use();
            player.shutdown();
            for looping in [false, true] {
                let mut player = super::super::VideoPlayer::stream_ready_disconnected_for_test(
                    "eof-1408.mp4".into(),
                );
                player.configure_native_timing_for_test(30.0, 30.0, true, false);
                let output = install_standby_test_output(&mut player, exclusive);
                player.set_loop_enabled(looping);
                player.audio.as_ref().unwrap().clear_buffer(&player.clock);
                player.notify_demux_exhausted_for_test();
                let serial = player.current_seek_serial();
                player.tick(&egui::Context::default());
                player.backdate_eof_quiet_for_test(std::time::Duration::from_secs(1));
                player.tick(&egui::Context::default());
                if looping {
                    assert_eq!(player.current_seek_serial(), serial + 1);
                } else {
                    assert!(!player.is_playing());
                }
                output.assert_still_in_use();
                player.shutdown();
            }
        }
    }

    #[test]
    fn pump_closed_after_ready_before_begin_resets_queued_bookkeeping() {
        use super::super::audio_device::*;
        struct Stream;
        impl PhysicalOutput for Stream {}
        let clock = make_clock();
        let (events, _received) = bounded(8);
        let (request, service_worker) = AudioOutputRequest::selected_joinable_for_test(
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            OutputSelection::default(),
        );
        request.arm(
            Box::new(SharedCpal(|| {
                Ok((
                    Box::new(Stream) as PhysicalStream,
                    OpenedFormat::shared(44_100, "fake".into(), "fake".into()),
                ))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(request.begin(true), OutputState::Ready { .. }));
        let (frames, queued) = bounded(1);
        clock.add_audio_tx_queued_secs(0.01);
        frames
            .send(AudioFrame {
                samples: vec![0.5; 882],
                pts_secs: 0.0,
                stream_index: 0,
                seek_serial: 0,
                duration_secs: 0.01,
                queued_wall_secs: 0.01,
                audio_tx_accounting_epoch: clock.audio_tx_accounting_snapshot().1,
                seek_target_secs: Some(0.0),
            })
            .unwrap();
        let (entered, at_begin) = bounded(1);
        let (proceed, release) = bounded(1);
        let pump_request = request.clone();
        let pump_clock = clock.clone();
        let worker = std::thread::spawn(move || {
            entered.send(()).unwrap();
            release.recv().unwrap();
            let begin = wait_for_pump_begin(&pump_request, &pump_clock);
            // The queued decoder frame was never consumed by run_pump.
            assert_eq!(queued.len(), 1);
            begin
        });
        at_begin
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        request.close();
        proceed.send(()).unwrap();
        let began = worker.join().unwrap();
        drop(request);
        service_worker.join().unwrap();
        assert!(!began);
        assert_eq!(clock.audio_tx_queued_secs(), 0.0);
        assert_eq!(clock.audio_processed_secs(), 0.0);
    }

    #[test]
    fn pump_begin_preserves_ready_and_cleans_no_audio_exits() {
        use super::super::audio_device::*;
        struct Stream;
        impl PhysicalOutput for Stream {}
        for ready in [false, true] {
            let clock = make_clock();
            let (events, _received) = bounded(8);
            let (request, worker) = AudioOutputRequest::selected_joinable_for_test(
                crate::video::EngineEventSender::new(
                    events,
                    Arc::new(crate::video::VideoUiWake::default()),
                ),
                OutputSelection::default(),
            );
            request.arm(
                Box::new(SharedCpal(|| {
                    Ok((
                        Box::new(Stream) as PhysicalStream,
                        OpenedFormat::shared(44_100, "fake".into(), "fake".into()),
                    ))
                })),
                Box::new(|| {}),
            );
            let state = request.begin(ready);
            assert_eq!(matches!(state, OutputState::Ready { .. }), ready);
            if !ready {
                assert!(matches!(
                    state,
                    OutputState::NoAudio(OutputFailure::NoTrack)
                ));
            }
            clock.add_audio_tx_queued_secs(0.25);
            let began = wait_for_pump_begin(&request, &clock);
            request.close();
            drop(request);
            worker.join().unwrap();
            assert_eq!(began, ready);
            assert_eq!(clock.audio_tx_queued_secs(), if ready { 0.25 } else { 0.0 });
        }
    }

    #[test]
    fn revoked_pump_commit_cannot_repopulate_or_reach_the_device() {
        let clock = make_clock();
        let state = playing_state();
        let (frames, rx) = bounded(1);
        let (events, _rx) = bounded(8);
        let mut audio = AudioOutput::pumping_without_device_for_test(
            44_100,
            rx,
            clock.clone(),
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            state.clone(),
        );
        let (committed, commits) = bounded(8);
        audio.buffer.lock().unwrap().pump_commit_for_test = Some(committed);
        let (entered, ready) = bounded(1);
        let (proceed, release) = bounded(1);
        audio.buffer.lock().unwrap().before_pump_commit_for_test = Some(CallbackClockGate {
            entered,
            proceed: release,
        });
        frames
            .send(AudioFrame {
                // Longer than both fixed delays, so that the pump has output to commit.
                samples: vec![0.5; 2646],
                pts_secs: 0.0,
                stream_index: 0,
                seek_serial: 0,
                duration_secs: 0.03,
                queued_wall_secs: 0.0,
                audio_tx_accounting_epoch: 0,
                seek_target_secs: Some(0.0),
            })
            .unwrap();
        ready
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        revoke_candidate_buffer(&audio.buffer);
        audio.shutdown_tx.send(()).unwrap();
        proceed.send(()).unwrap();
        audio.pump.take().unwrap().join().unwrap();
        assert!(
            commits.try_iter().next().is_none(),
            "revoked source committed before pump cleanup"
        );
        assert!(audio.buffer.lock().unwrap().processed.is_empty());
        let mut out = [1.0; 882];
        fill_output(
            &mut out,
            &audio.buffer,
            &clock,
            &state,
            &audio.diagnostics,
            None,
        );
        assert!(out.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn polled_variable_writes_fill_output_clock_tracks_real_device_rate_and_transport() {
        use super::super::audio_device::exclusive::{Wake, render_loop};
        use std::cell::Cell;
        for quantum in [512u32, 441] {
            for scenario in [
                "continuous",
                "initial_silence",
                "pause_resume",
                "queue_exhausted",
            ] {
                let clock = make_clock();
                let buffer = make_buffer(44_100);
                let diagnostics = make_diag();
                let state = playing_state();
                let start = std::time::Instant::now();
                let elapsed = Cell::new(0u64);
                let queued = Cell::new(0u32);
                let device_consumed = Cell::new(0u64);
                let writes = Cell::new(0u64);
                let supplied = Cell::new(0usize);
                let split_chunk = Cell::new(false);
                let wakes = Cell::new(0usize);
                let write_lengths = std::cell::RefCell::new(std::collections::BTreeSet::new());
                render_loop(
                    1764,
                    std::time::Duration::from_millis(220),
                    crate::video::audio_device::exclusive::startup_deadline(
                        std::time::Duration::from_millis(220),
                        std::time::Duration::from_millis(40),
                    ),
                    || Ok::<_, &str>(queued.get()),
                    |frames| {
                        let secs = elapsed.get() as f64 / 1e9;
                        let silent = scenario == "initial_silence" && secs < 1.0;
                        let paused = scenario == "pause_resume" && (30.0..32.0).contains(&secs);
                        state.store(
                            if paused {
                                state_code::PAUSED
                            } else {
                                state_code::PLAYING
                            },
                            Ordering::Release,
                        );
                        if !silent && !paused {
                            // Source packet boundaries are independent of every device write.
                            // A finite 50.04s source also exercises a partial final callback.
                            let source_frames = if scenario == "queue_exhausted" {
                                44_100 * 50 + 1764
                            } else {
                                44_100 * 110
                            };
                            let mut buf = buffer.lock().unwrap();
                            let mut queued_frames = (buf
                                .processed
                                .iter()
                                .map(|chunk| chunk.samples.len())
                                .sum::<usize>()
                                - buf.drain_offset_in_first)
                                / 2;
                            // Keep a fixed producer lead, without sizing packets to the output slice.
                            while queued_frames < 1764 && supplied.get() < source_frames {
                                let offset = supplied.get();
                                let packet_frames = (source_frames - offset).min(257);
                                buf.processed.push_back(make_chunk(
                                    vec![0.25; packet_frames * 2],
                                    offset as f64 / 44_100.0,
                                    88_200.0,
                                ));
                                supplied.set(offset + packet_frames);
                                queued_frames += packet_frames;
                            }
                        }
                        let consumed_before =
                            diagnostics.output_frames_total.load(Ordering::Acquire);
                        if writes.get() > 0 {
                            write_lengths.borrow_mut().insert(frames);
                        }
                        let mut out = vec![0.0; frames as usize * 2];
                        super::super::clock::with_audio_output_wall_for_test(
                            start + std::time::Duration::from_nanos(elapsed.get()),
                            || fill_output(&mut out, &buffer, &clock, &state, &diagnostics, None),
                        );
                        split_chunk.set(
                            split_chunk.get() || buffer.lock().unwrap().drain_offset_in_first > 0,
                        );
                        if (scenario == "initial_silence" && secs < 1.0)
                            || paused
                            || (scenario == "queue_exhausted"
                                && consumed_before == 44_100 * 50 + 1764)
                        {
                            assert!(out.iter().all(|sample| *sample == 0.0));
                        }
                        writes.set(writes.get() + frames as u64);
                        queued.set(queued.get() + frames);
                        Ok(())
                    },
                    || Ok(start),
                    |_| {},
                    || Ok(()),
                    || {
                        let n = wakes.get();
                        if n == 10_000 {
                            return Ok(Wake::Stop);
                        }
                        let ns =
                            elapsed.get() + [3, 7, 20, 5, 25, 4, 6, 15, 5, 10][n % 10] * 1_000_000;
                        elapsed.set(ns);
                        let target = ns * 44_100 / 1_000_000_000 / quantum as u64 * quantum as u64;
                        let take = (target - device_consumed.get()) as u32;
                        assert!(queued.get() > take);
                        queued.set(queued.get() - take);
                        device_consumed.set(target);
                        wakes.set(n + 1);
                        Ok(Wake::Audio)
                    },
                    || start + std::time::Duration::from_nanos(elapsed.get()),
                    |_| "startup timeout",
                    || "full timeout",
                )
                .unwrap();
                assert!(split_chunk.get(), "output must split a source packet");
                assert_eq!(writes.get() - 1764, device_consumed.get());
                assert!(write_lengths.borrow().contains(&quantum));
                assert!(
                    write_lengths.borrow().contains(&(quantum * 2)),
                    "lengths={:?}",
                    write_lengths.borrow()
                );
                assert_eq!(elapsed.get(), 100_000_000_000);
                let consumed_secs =
                    diagnostics.output_frames_total.load(Ordering::Acquire) as f64 / 44_100.0;
                // The clock reports written PCM, including the initial prefill. Its 1.02 cap
                // can trail by one device quantum after a short wake, never cumulatively.
                assert!(
                    (clock.now_secs() - consumed_secs).abs() < 0.020,
                    "{quantum} {scenario}: clock={} consumed={consumed_secs}",
                    clock.now_secs()
                );
                let expected = match scenario {
                    "initial_silence" => 99.04,
                    "pause_resume" => 98.04,
                    "queue_exhausted" => 50.04,
                    _ => 100.04,
                };
                // 40ms prefill; at each transport boundary the 25ms maximum wake plus
                // one device quantum stays within the 40ms tolerance.
                assert!(
                    (consumed_secs - expected).abs() < 0.040,
                    "{scenario}: {consumed_secs}"
                );
            }
        }
    }

    #[test]
    fn callback_trace_records_first_non_silent_pts_and_actual_consumption_per_seek() {
        let clock = make_clock();
        clock.set_volume(1.0);
        let buffer = make_buffer(1_000);
        let diagnostics = make_diag();
        let state = playing_state();
        buffer.lock().unwrap().processed.push_back(make_chunk(
            vec![0.0, 0.0, 0.0, 0.0, 0.25, -0.25],
            0.0,
            2_000.0,
        ));
        let mut out = [0.0; 10];
        fill_output(&mut out, &buffer, &clock, &state, &diagnostics, None);
        assert_eq!(diagnostics.output_frames_total.load(Ordering::Acquire), 3);
        assert_eq!(diagnostics.first_output_serial.load(Ordering::Acquire), 0);
        assert_eq!(
            f64::from_bits(diagnostics.first_output_pts_bits.load(Ordering::Acquire)),
            0.002
        );
        assert_eq!(&out[6..], &[0.0; 4]); // underrun padding is not counted as real PCM

        clock.request_seek(0.0);
        clock.notify_seek_completed(0.0);
        clock.clear_seek_target_override(clock.current_seek_serial());
        clock.set_playing(true);
        let serial = clock.current_seek_serial();
        let mut chunk = make_chunk(vec![0.0, 0.0, 0.3, -0.3], 0.0, 2_000.0);
        chunk.seek_serial = serial;
        {
            let mut buf = buffer.lock().unwrap();
            buf.pump_seek_serial = serial;
            buf.processed.push_back(chunk);
        }
        fill_output(&mut out, &buffer, &clock, &state, &diagnostics, None);
        assert_eq!(diagnostics.output_frames_total.load(Ordering::Acquire), 5);
        assert_eq!(
            diagnostics.first_output_serial.load(Ordering::Acquire),
            serial
        );
        assert_eq!(
            f64::from_bits(diagnostics.first_output_pts_bits.load(Ordering::Acquire)),
            0.001
        );
    }

    #[test]
    fn eos_tail_releases_pre_and_final_limiter_through_delayed_effetune() {
        for rate in [1_000, 44_100, 48_000] {
            for enabled in [false, true] {
                for frames in [3, rate as usize / 50] {
                    let mut pre = EffetuneInputLimiter::new(rate);
                    let mut final_limiter = SafetyLimiter::new(rate, 2);
                    let pre_frames = final_limiter.lookahead_frames;
                    let effect_frames = rate as usize / 200;
                    let mut delay = std::collections::VecDeque::from(vec![0.0; effect_frames * 2]);
                    let mut effect =
                        |generation, latency_frames, input: &[f32], output: &mut [f32]| {
                            assert_eq!(generation, 7);
                            assert_eq!(latency_frames, effect_frames);
                            for (src, dst) in input.iter().zip(output) {
                                delay.push_back(*src);
                                *dst = delay.pop_front().unwrap();
                            }
                            true
                        };
                    let input = vec![0.35, -0.7].repeat(frames);
                    let (limited, _) = pre.prepare(&input, 7, enabled);
                    let mut samples = vec![0.0; input.len()];
                    effect(7, effect_frames, limited, &mut samples);
                    final_limiter.process_block(&mut samples);
                    let mut chunk = make_chunk(samples.clone(), 10.0, rate as f64 * 2.0);
                    chunk.effetune_generation = Some(7);
                    chunk.source_secs_per_output_sec = 2.0;
                    chunk.pdc_latency_secs_at_process =
                        (pre_frames + effect_frames + final_limiter.lookahead_frames) as f64
                            / rate as f64
                            * 2.0;
                    let mut tail = AudioDspTail::default();
                    tail.capture(
                        &chunk,
                        effect_frames,
                        pre_frames,
                        final_limiter.lookahead_frames,
                        1.0,
                    );
                    tail.start(0);
                    let mut end_pts = chunk.audible_pts_secs + chunk.duration_secs * 2.0;
                    while !tail.complete() {
                        let next = tail
                            .next(
                                rate,
                                &mut pre,
                                &mut final_limiter,
                                enabled,
                                &mut effect,
                                || panic!("no reduction expected"),
                            )
                            .unwrap();
                        assert_eq!(
                            next.pdc_latency_secs_at_process,
                            chunk.pdc_latency_secs_at_process
                        );
                        assert!((next.audible_pts_secs - end_pts).abs() < 1e-9);
                        assert!(next.samples.len() <= (rate as usize / 100).max(1) * 2);
                        end_pts += next.duration_secs * 2.0;
                        samples.extend(next.samples);
                    }
                    let leading = (pre_frames + effect_frames + final_limiter.lookahead_frames) * 2;
                    assert_eq!(&samples[..leading], vec![0.0; leading]);
                    assert_eq!(&samples[leading..], input);
                    // Repeated EOS cannot emit the same lookahead twice.
                    tail.start(0);
                    assert!(
                        tail.next(
                            rate,
                            &mut pre,
                            &mut final_limiter,
                            enabled,
                            &mut effect,
                            || {}
                        )
                        .is_none()
                    );
                }
            }
        }
    }

    #[test]
    fn effects_tail_plan_preserves_final_limiter_drain() {
        for bypassed in [true, false] {
            let mut pre = EffetuneInputLimiter::new(1_000);
            let mut limiter = SafetyLimiter::new(1_000, 2);
            let mut samples = vec![0.25; 20];
            limiter.process_block(&mut samples);
            let mut chunk = make_chunk(samples, 0.0, 2_000.0);
            chunk.effetune_generation = Some(7);
            let mut tail = AudioDspTail::default();
            tail.capture(&chunk, 20, 0, limiter.lookahead_frames, 1.0);
            tail.start_local(0, bypassed);
            let mut calls = 0;
            let mut output = Vec::new();
            // Pure plan coverage complements the real-pump latch regression below.
            while let Some(chunk) = tail.next(
                1_000,
                &mut pre,
                &mut limiter,
                false,
                |_, _, input, output| {
                    calls += 1;
                    output.copy_from_slice(input);
                    true
                },
                || {},
            ) {
                output.extend(chunk.samples);
            }
            assert!(tail.complete());
            assert!(!output.is_empty());
            assert!(output.iter().any(|sample| *sample > 0.0));
            assert_eq!(calls == 0, bypassed);
        }
    }

    #[test]
    fn eos_tail_stale_generation_or_failed_stage_discards_upstream_audio() {
        let rate = 1_000;
        let mut pre = EffetuneInputLimiter::new(rate);
        let mut final_limiter = SafetyLimiter::new(rate, 2);
        let input = vec![0.6; 40];
        let (limited, _) = pre.prepare(&input, 7, true);
        let mut output = limited.to_vec();
        final_limiter.process_block(&mut output);
        let mut chunk = make_chunk(output, 0.0, 2_000.0);
        chunk.effetune_generation = Some(7);
        let mut tail = AudioDspTail::default();
        tail.capture(&chunk, 0, 5, 5, 1.0);
        tail.start(0);
        let next = tail
            .next(
                rate,
                &mut pre,
                &mut final_limiter,
                true,
                |_, _, _, _| false,
                || {},
            )
            .unwrap();
        assert_eq!(next.samples, vec![0.6; 10]);
        assert!(tail.complete());
        tail.capture(&chunk, 0, 5, 5, 1.0);
        tail.discard_stale(1);
        tail.start(1);
        assert!(
            tail.next(
                rate,
                &mut pre,
                &mut final_limiter,
                true,
                |_, _, _, _| panic!("stale stage"),
                || {}
            )
            .is_none()
        );
    }

    #[test]
    fn eos_local_pump_commits_nonzero_final_tail_once_and_only_on_normal_eos() {
        for (normal_eos, frames, volume, input, expected) in [
            (false, 20, 1.0, 0.25, 0.25),
            (true, 3, 1.0, 0.25, 0.25),
            (true, 20, 1.0, 1.28, 1.0),
            (true, 20, 2.0, 0.25, 0.5),
        ] {
            let clock = make_clock();
            clock.set_volume(volume);
            let buffer = make_buffer(1_000);
            let (tx, rx) = bounded(2);
            let (shutdown_tx, shutdown_rx) = bounded(1);
            let (event_tx, _event_rx) = bounded(8);
            let event_tx = crate::video::EngineEventSender::new(
                event_tx,
                Arc::new(crate::video::VideoUiWake::default()),
            );
            let cancel = Arc::new(AtomicBool::new(false));
            let worker = {
                let (clock, buffer, cancel) = (clock.clone(), buffer.clone(), cancel.clone());
                std::thread::spawn(move || {
                    run_pump(
                        rx,
                        shutdown_rx,
                        buffer,
                        cancel,
                        clock,
                        event_tx,
                        playing_state(),
                        make_diag(),
                        #[cfg(windows)]
                        None,
                        #[cfg(windows)]
                        None,
                    )
                })
            };
            tx.send(AudioFrame {
                samples: vec![input; frames * 2],
                pts_secs: 1.0,
                duration_secs: frames as f64 / 1_000.0,
                seek_serial: 0,
                stream_index: 0,
                seek_target_secs: None,
                queued_wall_secs: frames as f64 / 1_000.0,
                audio_tx_accounting_epoch: 0,
            })
            .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            if !normal_eos {
                while buffer.lock().unwrap().processed.is_empty()
                    && std::time::Instant::now() < deadline
                {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                assert!(!buffer.lock().unwrap().processed.is_empty());
            }
            if normal_eos {
                clock.note_audio_decoded_eos(0);
                while !clock.audio_tail_complete() && std::time::Instant::now() < deadline {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                assert!(clock.audio_tail_complete());
                clock.note_audio_decoded_eos(0);
                assert!(clock.audio_tail_complete());
                assert!(
                    !clock.begin_audio_tail(0),
                    "duplicate EOS must not restart the tail"
                );
            }
            // Inspect committed audio while the source is live; shutdown retires its queue.
            let buf = buffer.lock().unwrap();
            let samples: Vec<_> = buf
                .processed
                .iter()
                .flat_map(|chunk| chunk.samples.clone())
                .collect();
            assert_eq!(
                samples.len(),
                if normal_eos {
                    frames * 2
                } else {
                    (frames - 15) * 2
                }
            );
            assert_eq!(samples, vec![expected; samples.len()]);
            assert!(
                buf.processed
                    .iter()
                    .all(|chunk| chunk.pdc_latency_secs_at_process == 0.015)
            );
            assert_eq!(clock.limiter_ceiling_hit_seq() > 0, input > 1.0);
            // Freeze publication before letting the pump clear its queues.
            cancel.store(true, Ordering::Release);
            let _ = shutdown_tx.try_send(());
            drop(buf);
            worker.join().unwrap();
            assert!(buffer.lock().unwrap().processed.is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn zero_start_pump_trims_latency_and_preserves_samples_through_eos_loop_and_seek() {
        for rate in [44_100, 48_000] {
            let lookahead = (SAFETY_LIMITER_LOOKAHEAD_SECS * rate as f64).round() as usize
                + NormalizeBoost::new(rate).latency_frames();
            for chunks in [
                vec![3],
                vec![lookahead],
                vec![lookahead + 1],
                vec![1, 2],
                vec![rate as usize / 50; 2],
            ] {
                for native in [false, true] {
                    let frames: usize = chunks.iter().sum();
                    let duration = frames as f64 / rate as f64;
                    let expected: Vec<f32> = (0..frames)
                        .flat_map(|index| {
                            let sample = 0.2 + index as f32 / frames as f32 * 0.2;
                            [sample, -sample]
                        })
                        .collect();
                    let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(
                        "zero-start.mp4".into(),
                    );
                    player.configure_native_timing_for_test(0.0, duration, true, false);
                    // This pump fixture has no video producer or presenter frames.
                    // Exercise audio EOS without inventing a pending video tail.
                    player.info.as_mut().unwrap().has_video = false;
                    if !native {
                        player.native_output = None;
                    }
                    player.clock.set_volume(1.0);
                    player.clock.set_muted(false);
                    player.clock.notify_audio_active();
                    player.set_loop_enabled(true);
                    let (tx, rx) = bounded(8);
                    player.audio = Some(AudioOutput::pumping_without_device_for_test(
                        rate,
                        rx,
                        player.clock.clone(),
                        player.engine_event_tx.clone(),
                        player.engine_state_atomic.clone(),
                    ));
                    let ctx = egui::Context::default();
                    for phase in 0..3 {
                        let serial = player.current_seek_serial();
                        // Model the decoder's post-seek acknowledgement; the actual loop/seek
                        // requests below create the serial and clear/reset the real pump.
                        player.clock.notify_seek_completed(0.0);
                        player.clock.clear_seek_target_override(serial);
                        player.clock.set_playing(true);
                        player
                            .engine_state_atomic
                            .store(state_code::PLAYING, Ordering::Release);
                        let mut offset = 0;
                        for count in &chunks {
                            tx.send(AudioFrame {
                                samples: expected[offset * 2..(offset + count) * 2].to_vec(),
                                pts_secs: offset as f64 / rate as f64,
                                duration_secs: *count as f64 / rate as f64,
                                seek_serial: serial,
                                stream_index: 0,
                                seek_target_secs: (phase != 0).then_some(0.0),
                                queued_wall_secs: *count as f64 / rate as f64,
                                audio_tx_accounting_epoch: player
                                    .clock
                                    .audio_tx_accounting_snapshot()
                                    .1,
                            })
                            .unwrap();
                            offset += count;
                        }
                        player.clock.note_audio_decoded_eos(serial);
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(3);
                        while !player.clock.audio_tail_complete()
                            && std::time::Instant::now() < deadline
                        {
                            std::thread::sleep(std::time::Duration::from_millis(2));
                        }
                        assert!(
                            player.clock.audio_tail_complete(),
                            "rate={rate} phase={phase}"
                        );
                        let audio = player.audio.as_ref().unwrap();
                        {
                            let buf = audio.buffer.lock().unwrap();
                            let output: Vec<f32> = buf
                                .processed
                                .iter()
                                .flat_map(|chunk| chunk.samples.iter().copied())
                                .collect();
                            assert_eq!(
                                output.len() / 2,
                                frames,
                                "rate={rate} phase={phase} chunks={chunks:?}"
                            );
                            assert_eq!(
                                output, expected,
                                "no startup silence, missing samples or stale tail"
                            );
                            let mut end = 0.0;
                            for chunk in &buf.processed {
                                assert_eq!(chunk.seek_serial, serial);
                                assert!(
                                    (chunk.audible_pts_secs - end).abs() < 1e-12,
                                    "overlap/gap: rate={rate} phase={phase} pts={} end={end}",
                                    chunk.audible_pts_secs
                                );
                                assert!(
                                    (chunk.pdc_latency_secs_at_process
                                        - lookahead as f64 / rate as f64)
                                        .abs()
                                        < 1e-12
                                );
                                end += chunk.duration_secs;
                            }
                            assert!((end - duration).abs() < 1e-12);
                        }
                        let mut consumed = vec![0.0; expected.len()];
                        fill_output(
                            &mut consumed,
                            &audio.buffer,
                            &player.clock,
                            &player.engine_state_atomic,
                            &audio.diagnostics,
                            None,
                        );
                        assert_eq!(consumed, expected);
                        assert!(audio.buffer.lock().unwrap().processed.is_empty());
                        player.displayed_frame_seq.fetch_add(1, Ordering::AcqRel);
                        if phase == 0 {
                            player.clock.notify_demux_exhausted();
                            let _ = player.tick(&ctx);
                            player
                                .backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
                            let _ = player.tick(&ctx);
                            assert!(
                                player.current_seek_serial() > serial,
                                "real EOF loop must seek to zero"
                            );
                        } else if phase == 1 {
                            player.seek(
                                0.0,
                                crate::video::SeekPlayback::PreserveIntent,
                                crate::video::SeekOrigin::User,
                            );
                            assert!(
                                player.current_seek_serial() > serial,
                                "user seek to zero must be issued"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn final_limiter_local_keeps_delay_during_normalize_ramp_across_unity() {
        let clock = make_clock();
        clock.set_volume(1.0);
        clock.set_normalize_gain(0.5);
        let buffer = make_buffer(1_000);
        let (tx, rx) = bounded(2);
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let (event_tx, _event_rx) = bounded(8);
        let event_tx = crate::video::EngineEventSender::new(
            event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let worker = {
            let (clock, buffer, cancel) = (clock.clone(), buffer.clone(), cancel.clone());
            std::thread::spawn(move || {
                run_pump(
                    rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    event_tx,
                    playing_state(),
                    make_diag(),
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                )
            })
        };
        let send = |frames: usize, pts_secs| {
            tx.send(AudioFrame {
                samples: vec![0.25; frames * 2],
                pts_secs,
                duration_secs: frames as f64 / 1_000.0,
                seek_serial: 0,
                stream_index: 0,
                seek_target_secs: None,
                queued_wall_secs: frames as f64 / 1_000.0,
                audio_tx_accounting_epoch: 0,
            })
            .unwrap()
        };
        send(20, 1.0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while buffer.lock().unwrap().processed.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(!buffer.lock().unwrap().processed.is_empty());
        clock.set_normalize_gain(2.0);
        send(4_000, 1.02);
        while buffer.lock().unwrap().processed.len() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        // The live queue contains the limiter delay; shutdown deliberately discards it.
        let buf = buffer.lock().unwrap();
        assert_eq!(buf.processed.len(), 2);
        let first = &buf.processed[0];
        let ramp = &buf.processed[1];
        assert_eq!(first.samples.len(), 10);
        assert!(
            first
                .samples
                .iter()
                .all(|sample| (*sample - 0.125).abs() < 1e-7)
        );
        // The 15 frames still held by both delays keep the gain they came in with.
        assert_eq!(&ramp.samples[..30], vec![first.samples[0]; 30]);
        assert!(ramp.samples.windows(2).all(|pair| pair[1] >= pair[0]));
        assert!(ramp.samples.last().unwrap() > &0.49);
        for chunk in &buf.processed {
            assert_eq!(chunk.pdc_latency_secs_at_process, 0.015);
        }
        assert!(
            (ramp.audible_pts_secs - first.audible_pts_secs - first.duration_secs).abs() < 1e-9
        );
        assert_eq!(clock.limiter_ceiling_hit_seq(), 0);
        cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.try_send(());
        drop(buf);
        worker.join().unwrap();
        assert!(buffer.lock().unwrap().processed.is_empty());
    }

    #[test]
    fn eos_completion_wakes_root_once_and_rejects_stale_or_cancelled_work() {
        let clock = make_clock();
        let ctx = egui::Context::default();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let callback_requests = requests.clone();
        ctx.set_request_repaint_callback(move |request| {
            callback_requests.lock().unwrap().push(request)
        });
        let wake = Arc::new(crate::video::VideoUiWake::default());
        wake.bind_egui_context(&ctx);
        let (tx, _rx) = bounded(1);
        let events = crate::video::EngineEventSender::new(tx, wake);
        clock.note_audio_decoded_eos(0);
        assert!(clock.begin_audio_tail(0));
        complete_audio_tail_and_wake(&clock, 0, &events);
        assert!(clock.audio_tail_complete());
        complete_audio_tail_and_wake(&clock, 0, &events);
        clock.request_seek(0.0);
        complete_audio_tail_and_wake(&clock, 0, &events);
        complete_audio_tail_and_wake(&clock, 1, &events);
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].viewport_id, egui::ViewportId::ROOT);
        assert!(requests[0].delay.is_zero());
    }

    #[test]
    fn track_switch_output_pts_and_clock_stay_continuous_through_pump_and_callback() {
        use crate::video::decoder;

        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/audio-tracks/multi-timebase.mp4");
        let input = ffmpeg_the_third::format::input(&fixture).unwrap();
        let time_bases: Vec<_> = [1, 2, 3]
            .map(|index| {
                let base = input.stream(index).unwrap().time_base();
                (base.numerator(), base.denominator())
            })
            .into_iter()
            .collect();
        assert_eq!(time_bases, [(1, 48_000), (1, 44_100), (1, 32_000)]);

        let serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, serial));
        clock.set_playing(true);
        let demux_cancel = Arc::new(AtomicBool::new(false));
        let engine_state = playing_state();
        let (raw_event_tx, event_rx) = bounded(256);
        let engine_event_tx = crate::video::EngineEventSender::new(
            raw_event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let handles = decoder::spawn(
            fixture,
            Arc::clone(&clock),
            Arc::clone(&demux_cancel),
            48_000,
            false,
            crate::settings::VideoDeinterlaceMode::Off,
            #[cfg(windows)]
            None,
            Arc::clone(&engine_state),
            engine_event_tx.clone(),
            Arc::new(AtomicU64::new(0)),
            Arc::new(decoder::VideoDynamicState::default()),
        );
        let info = handles
            .info_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(
            info.audio_tracks
                .iter()
                .map(|track| (track.sample_rate, track.channels))
                .collect::<Vec<_>>(),
            vec![
                (Some(48_000), Some(2)),
                (Some(44_100), Some(6)),
                (Some(32_000), Some(1))
            ]
        );
        let selection = handles
            .audio_track_selection_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let buffer = make_buffer(48_000);
        let diagnostics = make_diag();
        let pump_cancel = Arc::new(AtomicBool::new(false));
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let pump = {
            let rx = handles.audio_rx.clone();
            let buffer = Arc::clone(&buffer);
            let cancel = Arc::clone(&pump_cancel);
            let clock = Arc::clone(&clock);
            let state = Arc::clone(&engine_state);
            let diagnostics = Arc::clone(&diagnostics);
            std::thread::spawn(move || {
                run_pump(
                    rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    engine_event_tx,
                    state,
                    diagnostics,
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                );
            })
        };

        let mut previous_pts: Option<f64> = None;
        let mut previous_clock: Option<f64> = None;
        let mut previous_callback_at: Option<std::time::Instant> = None;
        for stream_index in [2, 1, 3, 2] {
            let target = if stream_index == 2 && previous_pts.is_none() {
                None
            } else {
                let target = clock.now_secs();
                assert_eq!(
                    selection.request(stream_index),
                    crate::video::audio_track_selection::AudioTrackRequestOutcome::Accepted
                );
                clock.request_seek(target);
                Some(target)
            };
            let expected_serial = clock.current_seek_serial();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut consumed = 0;
            let mut first_pts = None;
            while consumed < 8 && std::time::Instant::now() < deadline {
                while handles.video_rx.try_recv().is_ok() {}
                while event_rx.try_recv().is_ok() {}
                let before = diagnostics.audio_audible_pts_bits.load(Ordering::Acquire);
                let buffer_serial = buffer.lock().unwrap().pump_seek_serial;
                let mut output = [0.0_f32; 960]; // 10 ms at 48 kHz stereo
                fill_output(
                    &mut output,
                    &buffer,
                    &clock,
                    &engine_state,
                    &diagnostics,
                    None,
                );
                let after = diagnostics.audio_audible_pts_bits.load(Ordering::Acquire);
                if buffer_serial == expected_serial
                    && after != before
                    && output.iter().any(|sample| sample.abs() > 1e-4)
                {
                    let pts = f64::from_bits(after);
                    let now = clock.now_secs();
                    let callback_at = std::time::Instant::now();
                    let elapsed = previous_callback_at
                        .map(|at| callback_at.duration_since(at).as_secs_f64())
                        .unwrap_or(0.0);
                    if first_pts.is_none() {
                        first_pts = Some(pts);
                        if let Some(target) = target {
                            assert!(
                                (pts - target).abs() < 0.18,
                                "stream={stream_index} first output PTS={pts} target={target}"
                            );
                            assert!(
                                previous_pts.is_none_or(|prev| pts >= prev - 0.04),
                                "stream={stream_index} output PTS regressed"
                            );
                        }
                    }
                    if let Some(prev) = previous_pts {
                        assert!(pts >= prev - 0.04 && pts - prev < elapsed + 0.18);
                    }
                    if let Some(prev) = previous_clock {
                        assert!(now >= prev - 0.04 && now - prev < elapsed + 0.18);
                    }
                    assert!((now - pts).abs() < elapsed + 0.18);
                    previous_pts = Some(pts);
                    previous_clock = Some(now);
                    previous_callback_at = Some(callback_at);
                    consumed += 1;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert_eq!(consumed, 8, "no output for stream={stream_index}");
            assert_eq!(selection.snapshot().applied.stream_index, stream_index);
        }

        pump_cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.try_send(());
        demux_cancel.store(true, Ordering::Release);
        pump.join().unwrap();
    }

    fn disconnected_pump_releases_eof_gate(loop_enabled: bool) {
        use crate::video::engine::EngineEvent;
        use crate::video::engine::actor::{EngineActor, OpenOptions};
        use crate::video::engine::state::{AudioEvent, DecoderEvent};

        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, Arc::clone(&seek_serial)));
        let mut actor = EngineActor::new(
            OpenOptions {
                loop_enabled,
                ..OpenOptions::default()
            },
            seek_serial,
            Arc::clone(&clock),
        );
        actor.begin_loading();
        actor.handle_decoder_event(DecoderEvent::InfoReceived {
            epoch: 0,
            duration_secs: 1.0,
            has_audio: true,
            has_video: true,
        });
        actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch: 0, pts: 0.0 });

        let buffer = make_buffer(48_000);
        let diagnostics = make_diag();
        let cancel = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = bounded(32);
        let (_shutdown_tx, shutdown_rx) = bounded(1);
        let (raw_event_tx, event_rx) = bounded(64);
        let event_tx = crate::video::EngineEventSender::new(
            raw_event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let pump = {
            let buffer = Arc::clone(&buffer);
            let cancel = Arc::clone(&cancel);
            let clock = Arc::clone(&clock);
            let state = actor.published_state_handle();
            std::thread::spawn(move || {
                run_pump(
                    audio_rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    event_tx,
                    state,
                    diagnostics,
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                );
            })
        };
        for index in 0..20 {
            audio_tx
                .send(AudioFrame {
                    samples: vec![0.0; 9_600],
                    pts_secs: index as f64 * 0.1,
                    seek_serial: 0,
                    stream_index: 0,
                    duration_secs: 0.1,
                    queued_wall_secs: 0.0,
                    audio_tx_accounting_epoch: 0,
                    seek_target_secs: None,
                })
                .unwrap();
        }
        let ready = event_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap();
        let EngineEvent::Audio(AudioEvent::BufferReady {
            epoch,
            pts,
            wall_now,
        }) = ready
        else {
            panic!("expected pump BufferReady");
        };
        actor.handle_audio_event(AudioEvent::BufferReady {
            epoch,
            pts,
            wall_now,
        });
        assert_eq!(actor.published_state_code(), state_code::PLAYING);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while clock.audio_raw_pending_secs() <= 0.1 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(clock.audio_raw_pending_secs() > 0.1);

        drop(audio_tx);
        pump.join().unwrap();
        assert!(buffer.lock().unwrap().raw_pending.is_empty());
        assert!(buffer.lock().unwrap().processed.is_empty());
        assert_eq!(clock.audio_raw_pending_secs(), 0.0);
        assert_eq!(clock.audio_processed_secs(), 0.0);
        assert_eq!(clock.audio_tx_queued_secs(), 0.0);
        assert!(!clock.is_audio_active());
        actor.handle_audio_event(AudioEvent::AudioInactive);
        clock.notify_demux_exhausted();
        let quiet = clock.is_demux_exhausted()
            && clock.audio_processed_secs() < 0.020
            && clock.audio_raw_pending_secs() < 0.020
            && clock.audio_tx_queued_secs() < 0.020;
        assert!(quiet, "EOF/loop quiet gate must open after pump disconnect");
        actor.handle_decoder_event(DecoderEvent::EofReached {
            epoch: 0,
            duration_secs: 1.0,
        });
        assert_eq!(
            actor.published_state_code(),
            if loop_enabled {
                state_code::SEEKING
            } else {
                state_code::EOF
            }
        );
    }

    #[test]
    fn disconnected_pump_with_raw_pending_allows_eof() {
        disconnected_pump_releases_eof_gate(false);
    }

    #[test]
    fn disconnected_pump_with_raw_pending_allows_loop_seek() {
        disconnected_pump_releases_eof_gate(true);
    }

    #[test]
    fn pending_track_gates_only_its_frames_and_blocks_eof_ready() {
        use crate::video::engine::EngineEvent;
        use crate::video::engine::state::AudioEvent;
        let clock = Arc::new(AvClock::new_with_normalize(
            1.0,
            Arc::new(AtomicU64::new(0)),
            true,
            1.0,
        ));
        clock.normalize_gain_table().set_gain(1, 1.0);
        let request = clock
            .normalize_gain_table()
            .begin_lookup(2, -14000)
            .unwrap();
        let buffer = make_buffer(48_000);
        let diagnostics = make_diag();
        let cancel = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = bounded(8);
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let (raw_event_tx, event_rx) = bounded(16);
        let event_tx = crate::video::EngineEventSender::new(
            raw_event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let state = Arc::new(AtomicU8::new(state_code::BUFFERING));
        let worker = {
            let clock = Arc::clone(&clock);
            let buffer = Arc::clone(&buffer);
            let cancel = Arc::clone(&cancel);
            std::thread::spawn(move || {
                run_pump(
                    audio_rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    event_tx,
                    state,
                    diagnostics,
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                )
            })
        };
        let frame = |stream_index, pts_secs| AudioFrame {
            samples: vec![0.1; 4_800],
            pts_secs,
            seek_serial: 0,
            stream_index,
            duration_secs: 0.05,
            queued_wall_secs: 0.0,
            audio_tx_accounting_epoch: 0,
            seek_target_secs: None,
        };
        audio_tx.send(frame(1, 0.0)).unwrap();
        audio_tx.send(frame(2, 0.05)).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while (buffer.lock().unwrap().processed.is_empty()
            || buffer.lock().unwrap().raw_pending.is_empty())
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            !buffer.lock().unwrap().processed.is_empty(),
            "resolved stream must process"
        );
        assert_eq!(
            buffer
                .lock()
                .unwrap()
                .raw_pending
                .front()
                .unwrap()
                .stream_index,
            2
        );
        clock.notify_demux_exhausted();
        assert!(
            event_rx
                .recv_timeout(std::time::Duration::from_millis(100))
                .is_err(),
            "EOF must not publish readiness while a Pending frame blocks raw"
        );
        assert!(clock.normalize_gain_table().resolve(request, 2.0));
        let ready = event_rx
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert!(matches!(
            ready,
            EngineEvent::Audio(AudioEvent::BufferReady { .. })
        ));
        // Readiness can be published as soon as the head is resolved, before
        // the worker finishes draining that frame into processed audio.
        let drain_deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !buffer.lock().unwrap().raw_pending.is_empty()
            && std::time::Instant::now() < drain_deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(buffer.lock().unwrap().raw_pending.is_empty());
        cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.send(());
        worker.join().unwrap();
    }

    /// Headless test entry to the real pump, with no physical output or effects.
    /// Cancellation and join also run if a test assertion unwinds.
    pub(crate) struct ShortHeadAudioPumpForTest {
        buffer: Arc<Mutex<AudioBuffer>>,
        cancel: Arc<AtomicBool>,
        shutdown: Sender<()>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl ShortHeadAudioPumpForTest {
        pub(crate) fn start(
            audio_rx: Receiver<AudioFrame>,
            clock: Arc<AvClock>,
            cancel: Arc<AtomicBool>,
            engine_state: Arc<AtomicU8>,
            event_tx: crate::video::EngineEventSender,
        ) -> Self {
            Self::start_at_rate(48_000, audio_rx, clock, cancel, engine_state, event_tx)
        }

        fn start_at_rate(
            rate: u32,
            audio_rx: Receiver<AudioFrame>,
            clock: Arc<AvClock>,
            cancel: Arc<AtomicBool>,
            engine_state: Arc<AtomicU8>,
            event_tx: crate::video::EngineEventSender,
        ) -> Self {
            let buffer = make_buffer(rate);
            let (shutdown, shutdown_rx) = bounded(1);
            let worker_buffer = Arc::clone(&buffer);
            let worker_cancel = Arc::clone(&cancel);
            let worker = std::thread::spawn(move || {
                run_pump(
                    audio_rx,
                    shutdown_rx,
                    worker_buffer,
                    worker_cancel,
                    clock,
                    event_tx,
                    engine_state,
                    make_diag(),
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                );
            });
            Self {
                buffer,
                cancel,
                shutdown,
                worker: Some(worker),
            }
        }

        fn stop(&mut self) -> std::thread::Result<()> {
            self.cancel.store(true, Ordering::Release);
            let _ = self.shutdown.try_send(());
            self.worker.take().map_or(Ok(()), |worker| worker.join())
        }

        pub(crate) fn finish(mut self) {
            self.stop().unwrap();
        }
    }

    impl Drop for ShortHeadAudioPumpForTest {
        fn drop(&mut self) {
            let _ = self.stop();
        }
    }

    const SHORT_HEAD_AUDIO_1377_TRIMMED_FRAMES: usize = 720;

    fn short_head_audio_1377_check_ready(
        state: u8,
        rate: u32,
        speed: f64,
        after_seek: bool,
        chunks: &[usize],
        expected_frames: usize,
        expect_ready: bool,
    ) {
        use crate::video::engine::{EngineEvent, state::AudioEvent};
        use std::time::{Duration, Instant};

        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.set_playback_speed(speed);
        let target = if after_seek { 59.0 } else { 0.0 };
        if after_seek {
            clock.request_seek(target);
            clock.notify_seek_completed(target);
            clock.clear_seek_target_override(clock.current_seek_serial());
        }
        let serial = clock.current_seek_serial();
        let cancel = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = bounded(8);
        let (raw_event_tx, event_rx) = bounded(16);
        let pump = ShortHeadAudioPumpForTest::start_at_rate(
            rate,
            audio_rx,
            Arc::clone(&clock),
            cancel,
            Arc::new(AtomicU8::new(state)),
            crate::video::EngineEventSender::new(
                raw_event_tx,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
        );

        let mut start = 0;
        let rate_f64 = rate as f64;
        for &count in chunks {
            let samples = (start..start + count)
                .flat_map(|frame| {
                    let phase = std::f64::consts::TAU * 440.0 * frame as f64 / rate_f64;
                    let sample = (0.1 * phase.sin()) as f32;
                    [sample, sample]
                })
                .collect();
            audio_tx
                .send(AudioFrame {
                    samples,
                    pts_secs: target + start as f64 / rate_f64,
                    seek_serial: serial,
                    stream_index: 0,
                    duration_secs: count as f64 / rate_f64,
                    queued_wall_secs: 0.0,
                    audio_tx_accounting_epoch: clock.audio_tx_accounting_snapshot().1,
                    seek_target_secs: after_seek.then_some(target),
                })
                .unwrap();
            start += count;
        }
        // Keep audio_tx connected and leave both demux and audio decoder EOS unset.
        if expect_ready {
            let event = event_rx
                .recv_timeout(Duration::from_secs(3))
                .expect("110 ms head audio must publish BufferReady without EOF");
            assert!(matches!(
                event,
                EngineEvent::Audio(AudioEvent::BufferReady { epoch, .. }) if epoch == serial
            ));
        }

        // The processed cap can leave the final chunk in raw_pending. Count both
        // queues after the initial trim, without fixing their individual lengths.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let (processed, pending) = {
                let buffer = pump.buffer.lock().unwrap();
                (
                    buffer
                        .processed
                        .iter()
                        .map(|chunk| chunk.samples.len() / 2)
                        .sum::<usize>(),
                    buffer
                        .raw_pending
                        .iter()
                        .map(|frame| frame.samples.len() / 2)
                        .sum::<usize>(),
                )
            };
            if processed > 0
                && processed + (pending as f64 / speed).floor() as usize == expected_frames
            {
                break;
            }
            if expected_frames == 0 && processed == 0 && pending == 0 && audio_tx.is_empty() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "state={state} processed={processed} raw_pending={pending}, expected total {expected_frames}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        if !expect_ready {
            assert!(
                matches!(
                    event_rx.recv_timeout(Duration::from_millis(200)),
                    Err(crossbeam_channel::RecvTimeoutError::Timeout)
                ),
                "short head audio must not publish BufferReady without EOF"
            );
            if expected_frames == 0 {
                assert!(pump.buffer.lock().unwrap().processed.is_empty());
            }
        }
        assert!(!clock.is_demux_exhausted());
        assert!(!clock.audio_decoded_eos(serial));
        assert!(!clock.audio_tail_complete());
        pump.finish();
        drop(audio_tx);
    }

    #[test]
    fn norm_boost_1377_local_pump_matches_python_with_complete_tail_and_pts() {
        use super::super::normalize_boost::tests::{
            GOLDEN_24, GOLDEN_70, GOLDEN_100, RATE, compare_golden, input_frames, reference_output,
        };
        use super::super::normalize_gain::{NormalizeBoostLevel, TrackMeasurement};
        use super::super::normalize_types::NormalizeRange;
        for (width, percent, golden) in [
            (15.6, 70, GOLDEN_70),
            (15.6, 100, GOLDEN_100),
            (24.0, 50, GOLDEN_24),
        ] {
            let level = NormalizeBoostLevel::default();
            level.set(percent);
            let clock = Arc::new(AvClock::new_with_normalize_boost(
                1.0,
                Arc::new(AtomicU64::new(0)),
                true,
                1.0,
                level,
            ));
            clock.normalize_gain_table().set_gain_with_measurement(
                0,
                1.0,
                Some(TrackMeasurement::new(
                    -14000,
                    Some(1),
                    Some(NormalizeRange {
                        lra_lu: width,
                        audio_duration_secs: 120.0,
                    }),
                    -4.0,
                )),
            );
            let (tx, rx) = bounded(8);
            let (events, _events_rx) = bounded(16);
            let pump = ShortHeadAudioPumpForTest::start(
                rx,
                Arc::clone(&clock),
                Arc::new(AtomicBool::new(false)),
                playing_state(),
                crate::video::EngineEventSender::new(
                    events,
                    Arc::new(crate::video::VideoUiWake::default()),
                ),
            );
            let input = input_frames();
            let mut output = Vec::new();
            let mut end = 0.0;
            let mut collect = || {
                let mut buffer = pump.buffer.lock().unwrap();
                for chunk in buffer.processed.drain(..) {
                    assert!((chunk.audible_pts_secs - end).abs() < 1e-9);
                    assert!((chunk.pdc_latency_secs_at_process - 0.015).abs() < 1e-12);
                    end += chunk.duration_secs;
                    output.extend(chunk.samples);
                }
            };
            for (index, samples) in input.chunks(2048).enumerate() {
                tx.send(AudioFrame {
                    samples: samples.to_vec(),
                    pts_secs: index as f64 * 1024.0 / RATE as f64,
                    duration_secs: samples.len() as f64 / 2.0 / RATE as f64,
                    seek_serial: 0,
                    stream_index: 0,
                    queued_wall_secs: 0.0,
                    audio_tx_accounting_epoch: 0,
                    seek_target_secs: None,
                })
                .unwrap();
                assert!(processed_reaches(&pump.buffer, 1));
                collect();
            }
            clock.note_audio_decoded_eos(0);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while !clock.audio_tail_complete() {
                collect();
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            collect();
            drop(collect);
            assert_eq!(output.len(), input.len());
            compare_golden(&output, 0, golden);
            assert_eq!(output.as_slice(), &reference_output(width, percent)[960..]);
            assert!((end - 8.0).abs() < 1e-9);
            pump.finish();
            drop(tx);
        }
    }

    #[test]
    fn norm_boost_1377_local_disabled_is_bit_exact_with_short_eos_and_split_blocks() {
        use super::super::normalize_gain::{NormalizeBoostLevel, TrackMeasurement};
        use super::super::normalize_types::NormalizeRange;
        for (enabled, level, width) in [
            (false, 100, None),
            (true, 0, Some(15.6)),
            (true, 100, None),
            (true, 100, Some(5.0)),
        ] {
            for frames in [3_usize, 240, 960] {
                let boost = NormalizeBoostLevel::default();
                boost.set(level);
                let clock = Arc::new(AvClock::new_with_normalize_boost(
                    1.0,
                    Arc::new(AtomicU64::new(0)),
                    enabled,
                    1.0,
                    boost,
                ));
                if enabled {
                    clock.normalize_gain_table().set_gain_with_measurement(
                        0,
                        1.0,
                        Some(TrackMeasurement::new(
                            -14000,
                            Some(1),
                            width.map(|lra_lu| NormalizeRange {
                                lra_lu,
                                audio_duration_secs: 120.0,
                            }),
                            -4.0,
                        )),
                    );
                }
                let (tx, rx) = bounded(8);
                let (events, _event_rx) = bounded(16);
                let pump = ShortHeadAudioPumpForTest::start(
                    rx,
                    clock.clone(),
                    Arc::new(AtomicBool::new(false)),
                    playing_state(),
                    crate::video::EngineEventSender::new(
                        events,
                        Arc::new(crate::video::VideoUiWake::default()),
                    ),
                );
                let input: Vec<f32> = (0..frames * 2)
                    .map(|i| {
                        if i >= (frames * 2).saturating_sub(20) {
                            0.125
                        } else {
                            0.0
                        }
                    })
                    .collect();
                for (index, samples) in input.chunks(480).enumerate() {
                    tx.send(AudioFrame {
                        samples: samples.to_vec(),
                        pts_secs: index as f64 * 240.0 / 48_000.0,
                        duration_secs: samples.len() as f64 / 96_000.0,
                        seek_serial: 0,
                        stream_index: 0,
                        queued_wall_secs: 0.0,
                        audio_tx_accounting_epoch: 0,
                        seek_target_secs: None,
                    })
                    .unwrap();
                }
                clock.note_audio_decoded_eos(0);
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while !clock.audio_tail_complete() {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                let buffer = pump.buffer.lock().unwrap();
                let mut output = Vec::new();
                let mut pts = 0.0;
                for chunk in &buffer.processed {
                    assert!((chunk.audible_pts_secs - pts).abs() < 1e-9);
                    pts += chunk.duration_secs;
                    output.extend(chunk.samples.iter().map(|s| s.to_bits()));
                }
                assert_eq!(
                    output,
                    input.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
                );
                assert!((pts - frames as f64 / 48_000.0).abs() < 1e-9);
                drop(buffer);
                pump.finish();
                drop(tx);
            }
        }
    }

    #[test]
    fn norm_boost_1377_near_end_seek_discards_old_delay_and_drains_new_audio() {
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (tx, rx) = bounded(8);
        let (events, _event_rx) = bounded(16);
        let pump = ShortHeadAudioPumpForTest::start(
            rx,
            clock.clone(),
            Arc::new(AtomicBool::new(false)),
            playing_state(),
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
        );
        tx.send(AudioFrame {
            samples: vec![0.4; 2048],
            pts_secs: 0.0,
            duration_secs: 1024.0 / 48_000.0,
            seek_serial: 0,
            stream_index: 0,
            queued_wall_secs: 0.0,
            audio_tx_accounting_epoch: 0,
            seek_target_secs: None,
        })
        .unwrap();
        assert!(processed_reaches(&pump.buffer, 1));

        let target = 59.995;
        clock.request_seek(target);
        let serial = clock.current_seek_serial();
        clock.notify_seek_completed(target);
        clock.clear_seek_target_override(serial);
        tx.send(AudioFrame {
            samples: vec![0.125; 480],
            pts_secs: target,
            duration_secs: 0.005,
            seek_serial: serial,
            stream_index: 0,
            queued_wall_secs: 0.0,
            audio_tx_accounting_epoch: clock.audio_tx_accounting_snapshot().1,
            seek_target_secs: Some(target),
        })
        .unwrap();
        clock.note_audio_decoded_eos(serial);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !clock.audio_tail_complete() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let buffer = pump.buffer.lock().unwrap();
        let mut pts = target;
        let mut samples = Vec::new();
        for chunk in &buffer.processed {
            assert_eq!(chunk.seek_serial, serial);
            assert!((chunk.audible_pts_secs - pts).abs() < 1e-9);
            pts += chunk.duration_secs;
            samples.extend_from_slice(&chunk.samples);
        }
        assert_eq!(samples, vec![0.125; 480]);
        assert!((pts - 60.0).abs() < 1e-9);
        drop(buffer);
        pump.finish();
        drop(tx);
    }

    #[test]
    fn norm_boost_1377_gain_ramp_reports_unchanged_actual_frame_gain() {
        let mut expected_db = 0.0_f32;
        let target_db = 20.0_f32 * 2.0_f32.log10();
        let step = target_db / 4000.0;
        let mut observed = NormalizeGainRamp::new(1000, 2);
        let mut boost = NormalizeBoost::new(1000);
        let mut db = Vec::new();
        for (index, level) in [0, 70, 100, 5].into_iter().enumerate() {
            let mut b = vec![0.1; 2000];
            observed.apply_to_samples_with_db(&mut b, 2.0, &mut db);
            for (i, (frame, gain_db)) in b.chunks_exact(2).zip(&db).enumerate() {
                expected_db += step;
                if index == 3 && i == 999 {
                    expected_db = target_db;
                }
                let expected_sample = 0.1 * 10.0_f32.powf(expected_db / 20.0);
                assert_eq!(*gain_db, expected_db);
                assert_eq!(frame, &[expected_sample; 2]);
            }
            let mut block = super::super::normalize_boost::tests::block(
                super::super::normalize_boost::tests::measured(15.6),
                level,
            );
            block.pts = index as f64;
            boost.process(&mut b, &db, block, true);
        }
        assert_eq!(observed.remaining_frames(), 0);
        assert_eq!(observed.current_db, target_db);
    }

    #[test]
    fn short_head_audio_1377_110ms_ready_in_loading_and_buffering() {
        for state in [state_code::LOADING, state_code::BUFFERING] {
            short_head_audio_1377_check_ready(
                state,
                48_000,
                1.0,
                false,
                &[1024, 1024, 1024, 1024, 1024, 160],
                5280 - SHORT_HEAD_AUDIO_1377_TRIMMED_FRAMES,
                true,
            );
        }
    }

    #[test]
    fn short_head_audio_1377_90ms_not_ready_in_loading_and_buffering() {
        for state in [state_code::LOADING, state_code::BUFFERING] {
            short_head_audio_1377_check_ready(
                state,
                48_000,
                1.0,
                false,
                &[1024, 1024, 1024, 1024, 224],
                4320 - SHORT_HEAD_AUDIO_1377_TRIMMED_FRAMES,
                false,
            );
        }
    }

    #[test]
    fn short_head_audio_1377_old_minimum_and_three_frames_shorter() {
        for rate in [48_000_u32, 44_100] {
            let old_delay = SafetyLimiter::new(rate, 2).lookahead_frames;
            let input_frames = rate as usize / 10 + old_delay;
            let delay = old_delay + NormalizeBoost::new(rate).latency_frames();
            for state in [state_code::LOADING, state_code::BUFFERING] {
                for (frames, ready) in [
                    (input_frames, true),
                    (input_frames - 2, true),
                    (input_frames - 3, false),
                ] {
                    let chunks: Vec<_> = (0..frames)
                        .step_by(1024)
                        .map(|i| (frames - i).min(1024))
                        .collect();
                    short_head_audio_1377_check_ready(
                        state,
                        rate,
                        1.0,
                        false,
                        &chunks,
                        frames - delay,
                        ready,
                    );
                }
            }
        }
    }

    #[test]
    fn short_head_audio_1377_seek_with_105_and_115ms_remaining() {
        for rate in [48_000_u32, 44_100] {
            let delay = SafetyLimiter::new(rate, 2).lookahead_frames
                + NormalizeBoost::new(rate).latency_frames();
            for ms in [105, 115] {
                let frames = (rate as f64 * ms as f64 / 1000.0).round() as usize;
                let chunks: Vec<_> = (0..frames)
                    .step_by(1024)
                    .map(|i| (frames - i).min(1024))
                    .collect();
                short_head_audio_1377_check_ready(
                    state_code::BUFFERING,
                    rate,
                    1.0,
                    true,
                    &chunks,
                    frames - delay,
                    true,
                );
            }
        }
    }

    #[test]
    fn short_head_audio_1377_double_speed_fractional_stretch_and_trim() {
        let rate = 48_000;
        let stretch = signalsmith_stretch::Stretch::preset_default(2, rate);
        let d = stretch.output_latency() + SafetyLimiter::new(rate, 2).lookahead_frames;
        let chunks = [2 * d - 199, 677, 9120];
        let expected = chunks.iter().sum::<usize>() / 2
            - d
            - NormalizeBoost::new(rate).latency_frames()
            - (stretch.input_latency() as f64 / 2.0).round() as usize;
        assert_eq!(expected, 2879);
        short_head_audio_1377_check_ready(
            state_code::LOADING,
            rate,
            2.0,
            false,
            &chunks,
            expected,
            true,
        );
    }

    #[test]
    fn speed_seam_1438_head_ready_with_twenty_ms_minimum() {
        let rate = 48_000;
        let stretch = signalsmith_stretch::Stretch::preset_default(2, rate);
        let final_delay = SafetyLimiter::new(rate, 2).lookahead_frames;
        let boost_delay = NormalizeBoost::new(rate).latency_frames();
        let old_minimum = rate as usize / 10 + stretch.output_latency() + final_delay - 2;
        for speed in [0.25_f64, 0.5, 0.55, 0.6, 0.65, 0.75, 0.85, 0.9, 1.25, 2.0] {
            let stretch_delay =
                stretch.input_latency() as f64 / speed + stretch.output_latency() as f64;
            let discard = (stretch_delay - 1.0e-9).ceil() as usize;
            // Whole discarded frames can overshoot the stretch delay by a fraction,
            // which the head cut then takes back (rounded per interleaved sample).
            let overshoot = discard as f64 - stretch_delay;
            let trim =
                (((final_delay + boost_delay) as f64 - overshoot) * 2.0).round() as usize / 2;
            let reduction = (stretch.input_latency() as f64 / speed).round() as usize;
            let ready_frames = (rate as usize / 10)
                .saturating_sub(boost_delay + reduction)
                .max(rate as usize / 50)
                - 2;
            let old_input = (old_minimum as f64 * speed).ceil() as usize;
            let input = ((discard + trim + ready_frames) as f64 * speed).ceil() as usize;
            if speed <= 0.85 {
                assert!(input > old_input);
            } else {
                assert_eq!(input, old_input);
            }
            for after_seek in [false, true] {
                let state = if after_seek {
                    state_code::BUFFERING
                } else {
                    state_code::LOADING
                };
                for (frames, ready) in [(input, true), (input - 2, false)] {
                    let expected =
                        ((frames as f64 / speed).floor() as usize).saturating_sub(discard + trim);
                    let chunks: Vec<_> = (0..frames)
                        .step_by(1024)
                        .map(|start| (frames - start).min(1024))
                        .collect();
                    short_head_audio_1377_check_ready(
                        state, rate, speed, after_seek, &chunks, expected, ready,
                    );
                }
            }
        }
    }

    #[test]
    fn speed_seam_1438_pump_continues_audio_and_pts_across_unity_boundaries() {
        for (speed, frames, output) in [(1.25, 10240, 3008), (4.0, 18432, 1008)] {
            check_speed_seam_1438_pump(speed, frames, output);
        }
    }

    fn check_speed_seam_1438_pump(
        stretch_speed: f64,
        stretch_frames: usize,
        stretch_output: usize,
    ) {
        let rate = 48_000;
        let clock = make_clock();
        let state = playing_state();
        let diagnostics = make_diag();
        let (tx, rx) = bounded(8);
        let (events, _events_rx) = bounded(16);
        let pump = ShortHeadAudioPumpForTest::start(
            rx,
            Arc::clone(&clock),
            Arc::new(AtomicBool::new(false)),
            state.clone(),
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
        );
        let mut input_start = 0;
        let mut previous: Option<ProcessedChunk> = None;
        for (speed, frames, block, expected_output) in [
            (1.0, 4800, 4800, 4080),
            (stretch_speed, stretch_frames, 1024, stretch_output),
            (1.0, 1024, 1024, 3072),
            (1.0, 1024, 1024, 3072),
        ] {
            clock.set_playback_speed(speed);
            // The stretch stage must pass through several calls with no output.
            for _ in 0..frames / block {
                let samples = (input_start..input_start + block)
                    .flat_map(|index| {
                        let v = (0.2
                            * (index as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin())
                            as f32;
                        [v, v]
                    })
                    .collect();
                tx.send(AudioFrame {
                    samples,
                    pts_secs: input_start as f64 / rate as f64,
                    duration_secs: block as f64 / rate as f64,
                    seek_serial: clock.current_seek_serial(),
                    stream_index: 0,
                    queued_wall_secs: 0.0,
                    audio_tx_accounting_epoch: clock.audio_tx_accounting_snapshot().1,
                    seek_target_secs: None,
                })
                .unwrap();
                input_start += block;
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                let ready_frames: usize = pump
                    .buffer
                    .lock()
                    .unwrap()
                    .processed
                    .iter()
                    .map(|chunk| chunk.samples.len() / 2)
                    .sum();
                if ready_frames == expected_output {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "speed {speed}: processed {ready_frames}, expected {expected_output}"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            loop {
                let chunk = pump.buffer.lock().unwrap().processed.front().cloned();
                let Some(chunk) = chunk else {
                    break;
                };
                assert!((chunk.pdc_latency_secs_at_process - 0.015 * speed).abs() < 1e-9);
                assert!(
                    chunk
                        .samples
                        .chunks(960)
                        .all(|samples| samples.iter().any(|v| v.abs() > 1e-5))
                );
                if let Some(previous) = previous.as_ref() {
                    // Fixed downstream delay is expressed at each block's source rate.
                    let previous_end = previous.audible_pts_secs
                        + previous.duration_secs * previous.source_secs_per_output_sec;
                    let pdc_delta =
                        previous.pdc_latency_secs_at_process - chunk.pdc_latency_secs_at_process;
                    assert!(
                        (chunk.audible_pts_secs - previous_end - pdc_delta).abs()
                            <= 1.0 / rate as f64
                    );
                    assert!(chunk.audible_pts_secs > previous.audible_pts_secs);
                } else {
                    assert!(chunk.audible_pts_secs.abs() <= 1.0 / rate as f64);
                }
                let mut output = vec![0.0; chunk.samples.len()];
                fill_output(
                    &mut output,
                    &pump.buffer,
                    &clock,
                    &state,
                    &diagnostics,
                    None,
                );
                assert!(output.iter().any(|sample| sample.abs() > 1e-5));
                assert_eq!(diagnostics.pdc_change_seq.load(Ordering::Acquire), 0);
                assert!(
                    (pump.buffer.lock().unwrap().pdc_latency_secs_applied
                        - chunk.pdc_latency_secs_at_process)
                        .abs()
                        < 1e-9
                );
                previous = Some(chunk);
            }
        }
        // The boost and final limiter still drain from the last real block's end.
        let previous = previous.unwrap();
        let mut end = previous.audible_pts_secs + previous.duration_secs;
        let mut tail_frames = 0;
        clock.note_audio_decoded_eos(clock.current_seek_serial());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let complete = clock.audio_tail_complete();
            for chunk in pump.buffer.lock().unwrap().processed.drain(..) {
                assert!((chunk.audible_pts_secs - end).abs() <= 1.0 / rate as f64);
                assert_eq!(chunk.source_secs_per_output_sec, 1.0);
                end += chunk.duration_secs;
                tail_frames += chunk.samples.len() / 2;
            }
            if complete {
                break;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(
            tail_frames,
            NormalizeBoost::new(rate).latency_frames()
                + SafetyLimiter::new(rate, 2).lookahead_frames
        );
        pump.finish();
    }

    fn speed_seam_1438_assert_clock_at(
        clock: &AvClock,
        pts: f64,
        wall: std::time::Instant,
        speed: f64,
    ) {
        assert!((clock.anchor_pts_for_test() - pts).abs() < 1e-8);
        let before = std::time::Instant::now();
        let now = clock.now_secs();
        let after = std::time::Instant::now();
        let low = pts + before.saturating_duration_since(wall).as_secs_f64() * speed;
        let high = pts + after.saturating_duration_since(wall).as_secs_f64() * speed;
        assert!(
            (low - 1e-8..=high + 1e-8).contains(&now),
            "clock {now}, expected {low}..{high} (rate {speed})"
        );
    }

    #[test]
    fn speed_seam_1438_clock_uses_consumed_speed_after_setting_change() {
        use super::super::clock::with_audio_output_wall_for_test;
        for (old, new) in [(1.0, 0.5), (2.0, 1.0), (0.5, 2.0)] {
            let clock = make_clock();
            let buffer = make_buffer(48_000);
            let state = playing_state();
            let diag = make_diag();
            clock.set_playback_speed(old);
            let mut chunk = make_chunk(vec![0.25; 480 * 2 * 10], 10.0, 96_000.0);
            chunk.source_secs_per_output_sec = old;
            buffer.lock().unwrap().processed.push_back(chunk);
            let start = std::time::Instant::now() - std::time::Duration::from_millis(200);
            for i in 1..=10 {
                let wall = start + std::time::Duration::from_millis(10 * i);
                let mut out = [0.0; 960];
                with_audio_output_wall_for_test(wall, || {
                    fill_output(&mut out, &buffer, &clock, &state, &diag, None);
                });
                let pts = 10.0 + i as f64 * 0.01 * old;
                speed_seam_1438_assert_clock_at(&clock, pts, wall, old);
                if i == 1 {
                    clock.set_playback_speed(new);
                    assert_eq!(clock.playback_speed(), new);
                    speed_seam_1438_assert_clock_at(&clock, pts, wall, old);
                } else {
                    assert_eq!(clock.playback_speed(), new);
                }
            }
        }
    }

    fn speed_seam_1438_assert_empty_callback_keeps_anchor(
        clock: &Arc<AvClock>,
        buffer: &Arc<Mutex<AudioBuffer>>,
        state: &Arc<AtomicU8>,
        diag: &Arc<AudioDiagnostics>,
        wall: std::time::Instant,
    ) {
        use super::super::clock::with_audio_output_wall_for_test;
        let before = clock.anchor_for_test();
        let mut out = [1.0; 960];
        with_audio_output_wall_for_test(wall, || {
            fill_output(&mut out, buffer, clock, state, diag, None);
        });
        assert!(out.iter().all(|&sample| sample == 0.0));
        let after = clock.anchor_for_test();
        assert_eq!(after.source, before.source);
        assert_eq!(after.pts_secs, before.pts_secs);
        assert_eq!(after.wall_at_anchor, before.wall_at_anchor);
        assert_eq!(after.speed, before.speed);
    }

    #[test]
    fn speed_seam_1438_clock_uses_setting_after_audio_drains_without_jumping() {
        use super::super::clock::with_audio_output_wall_for_test;
        use std::time::{Duration, Instant};
        for (old, new, ended) in [(1.0, 2.0, true), (2.0, 0.5, false)] {
            let clock = make_clock();
            let buffer = make_buffer(48_000);
            let state = playing_state();
            let diag = make_diag();
            clock.set_playback_speed(old);
            let mut chunk = make_chunk(vec![0.25; 960], 10.0, 96_000.0);
            chunk.source_secs_per_output_sec = old;
            buffer.lock().unwrap().processed.push_back(chunk);
            let last_wall = Instant::now() - Duration::from_millis(200);
            let mut out = [0.0; 960];
            with_audio_output_wall_for_test(last_wall, || {
                fill_output(&mut out, &buffer, &clock, &state, &diag, None);
            });
            let last_pts = 10.0 + 0.01 * old;
            assert!(buffer.lock().unwrap().processed.is_empty());
            if ended {
                clock.note_audio_decoded_eos(clock.current_seek_serial());
            }
            clock.set_playback_speed(new);
            assert_eq!(clock.playback_speed(), new);
            speed_seam_1438_assert_clock_at(&clock, last_pts, last_wall, old);

            let wall = last_wall + Duration::from_millis(10);
            with_audio_output_wall_for_test(wall, || {
                fill_output(&mut out, &buffer, &clock, &state, &diag, None);
            });
            assert!(out.iter().all(|&sample| sample == 0.0));
            let pts = last_pts + 0.01 * old;
            speed_seam_1438_assert_clock_at(&clock, pts, wall, new);
            assert_eq!(
                clock.anchor_for_test().source,
                crate::video::engine::clock::ClockSource::Audio
            );
            // Subsequent empty callbacks at the same speed must not reanchor.
            speed_seam_1438_assert_empty_callback_keeps_anchor(
                &clock,
                &buffer,
                &state,
                &diag,
                wall + Duration::from_millis(10),
            );
            assert!((buffer.lock().unwrap().next_pts_secs - last_pts).abs() < 1e-8);
            assert_eq!(diag.output_frames_total.load(Ordering::Acquire), 480);
        }
    }

    #[test]
    fn speed_seam_1438_clock_uses_latest_setting_when_old_speed_audio_ends() {
        use super::super::clock::with_audio_output_wall_for_test;
        use std::time::{Duration, Instant};
        let clock = make_clock();
        let buffer = make_buffer(48_000);
        let state = playing_state();
        let diag = make_diag();
        // The requested speed already changed, but the last queued audio is 3x.
        clock.set_playback_speed(0.5);
        let mut chunk = make_chunk(vec![0.25; 960], 10.0, 96_000.0);
        chunk.source_secs_per_output_sec = 3.0;
        buffer.lock().unwrap().processed.push_back(chunk);
        let last_wall = Instant::now() - Duration::from_millis(200);
        let mut out = [0.0; 1920];
        with_audio_output_wall_for_test(last_wall, || {
            fill_output(&mut out, &buffer, &clock, &state, &diag, None);
        });
        assert!(out[..960].iter().any(|&sample| sample != 0.0));
        assert!(out[960..].iter().all(|&sample| sample == 0.0));
        // Even a partial underrun retains the speed of the consumed audio.
        let last_pts = 10.03;
        speed_seam_1438_assert_clock_at(&clock, last_pts, last_wall, 3.0);
        clock.note_audio_decoded_eos(clock.current_seek_serial());

        let wall = last_wall + Duration::from_millis(20);
        with_audio_output_wall_for_test(wall, || {
            fill_output(&mut out, &buffer, &clock, &state, &diag, None);
        });
        assert!(out.iter().all(|&sample| sample == 0.0));
        speed_seam_1438_assert_clock_at(&clock, last_pts + 0.020 * 3.0, wall, 0.5);
        assert_eq!(clock.playback_speed(), 0.5);
    }

    #[test]
    fn speed_seam_1438_silent_callback_keeps_wall_and_frozen_anchors() {
        use crate::video::engine::clock::{ClockAnchor, ClockSource};
        use std::time::{Duration, Instant};
        let clock = make_clock();
        let buffer = make_buffer(48_000);
        let state = playing_state();
        let diag = make_diag();
        clock.mark_audio_inactive();
        clock.set_playback_speed(2.0);
        let start = Instant::now() - Duration::from_millis(200);
        clock.engine_start_playing(ClockAnchor::wall(5.0, start));
        assert_eq!(clock.anchor_for_test().source, ClockSource::Wall);
        speed_seam_1438_assert_empty_callback_keeps_anchor(
            &clock,
            &buffer,
            &state,
            &diag,
            start + Duration::from_millis(10),
        );
        speed_seam_1438_assert_clock_at(&clock, 5.0, start, 2.0);

        clock.engine_freeze_at(6.0);
        clock.set_playback_speed(0.5);
        state.store(state_code::PAUSED, Ordering::Release);
        assert_eq!(clock.anchor_for_test().source, ClockSource::Frozen);
        speed_seam_1438_assert_empty_callback_keeps_anchor(
            &clock,
            &buffer,
            &state,
            &diag,
            Instant::now(),
        );
        assert_eq!(clock.now_secs(), 6.0);
    }

    #[test]
    fn speed_seam_1438_blocked_silent_callback_keeps_audio_anchor() {
        use super::super::clock::with_audio_output_wall_for_test;
        use std::time::{Duration, Instant};
        let clock = make_clock();
        let buffer = make_buffer(48_000);
        let state = playing_state();
        let diag = make_diag();
        let start = Instant::now() - Duration::from_millis(200);
        with_audio_output_wall_for_test(start, || clock.set_audio_pts_jump(10.0, 1.0));
        clock.set_playback_speed(2.0);
        let wall = start + Duration::from_millis(10);

        // State gates precede the drain path even if an Audio anchor survives
        // briefly during a transition.
        for code in [state_code::PAUSED, state_code::SEEKING] {
            state.store(code, Ordering::Release);
            speed_seam_1438_assert_empty_callback_keeps_anchor(
                &clock, &buffer, &state, &diag, wall,
            );
        }
        state.store(state_code::PLAYING, Ordering::Release);
        clock.set_audio_preroll_suspended(true);
        speed_seam_1438_assert_empty_callback_keeps_anchor(&clock, &buffer, &state, &diag, wall);
        clock.set_audio_preroll_suspended(false);

        clock.request_seek(20.0);
        // First discard the old generation, then model a new generation whose
        // first sample has not arrived yet and whose seek override is still set.
        speed_seam_1438_assert_empty_callback_keeps_anchor(&clock, &buffer, &state, &diag, wall);
        buffer.lock().unwrap().pump_seek_serial = clock.current_seek_serial();
        speed_seam_1438_assert_empty_callback_keeps_anchor(&clock, &buffer, &state, &diag, wall);
    }

    #[test]
    fn speed_seam_1438_mixed_callback_cap_and_jump_use_consumed_rates() {
        use super::super::clock::with_audio_output_wall_for_test;
        for (first_rate, last_rate, multiplier) in [(2.0, 0.5, 1.02), (0.75, 0.5, 1.10)] {
            let clock = make_clock();
            let buffer = make_buffer(48_000);
            let state = playing_state();
            let diag = make_diag();
            clock.set_playback_speed(0.25);
            let start = std::time::Instant::now() - std::time::Duration::from_millis(200);
            with_audio_output_wall_for_test(start, || clock.set_audio_pts_jump(10.0, first_rate));
            // Feed a large PTS advance to exercise the cap. Both rates occur in one callback.
            for (pts, speed) in [(10.0, first_rate), (11.0, last_rate)] {
                let mut chunk = make_chunk(vec![0.25; 960], pts, 96_000.0);
                chunk.source_secs_per_output_sec = speed;
                buffer.lock().unwrap().processed.push_back(chunk);
            }
            let mut out = [0.0; 1920];
            let wall = start + std::time::Duration::from_millis(20);
            with_audio_output_wall_for_test(wall, || {
                fill_output(&mut out, &buffer, &clock, &state, &diag, None);
            });
            let capped = 10.0 + 0.020 * first_rate * multiplier;
            speed_seam_1438_assert_clock_at(&clock, capped, wall, last_rate);

            let mut chunk = make_chunk(vec![0.25; 960], 12.0, 96_000.0);
            chunk.source_secs_per_output_sec = 0.75;
            chunk.pdc_latency_secs_at_process = 0.2;
            buffer.lock().unwrap().processed.push_back(chunk);
            let wall = wall + std::time::Duration::from_millis(10);
            with_audio_output_wall_for_test(wall, || {
                fill_output(&mut out[..960], &buffer, &clock, &state, &diag, None);
            });
            speed_seam_1438_assert_clock_at(&clock, 12.0 + 0.010 * 0.75, wall, 0.75);
            assert_eq!(diag.pdc_change_seq.load(Ordering::Acquire), 1);
        }
    }

    struct SpeedSeamClockPump {
        pump: ShortHeadAudioPumpForTest,
        tx: Sender<AudioFrame>,
        _events: Receiver<crate::video::engine::EngineEvent>,
        clock: Arc<AvClock>,
        state: Arc<AtomicU8>,
        diag: Arc<AudioDiagnostics>,
        input_pos: usize,
        wall: std::time::Instant,
    }

    impl SpeedSeamClockPump {
        fn new() -> Self {
            let clock = make_clock();
            clock.set_playback_speed(3.0);
            let state = playing_state();
            let (tx, rx) = bounded(8);
            let (events, events_rx) = bounded(16);
            let pump = ShortHeadAudioPumpForTest::start(
                rx,
                Arc::clone(&clock),
                Arc::new(AtomicBool::new(false)),
                Arc::clone(&state),
                crate::video::EngineEventSender::new(
                    events,
                    Arc::new(crate::video::VideoUiWake::default()),
                ),
            );
            Self {
                pump,
                tx,
                _events: events_rx,
                clock,
                state,
                diag: make_diag(),
                input_pos: 0,
                wall: std::time::Instant::now(),
            }
        }

        fn push(&mut self, blocks: usize, stream_index: usize) {
            for _ in 0..blocks {
                let samples = (self.input_pos..self.input_pos + 1024)
                    .flat_map(|i| {
                        let v = (0.2 * (i as f64 * std::f64::consts::TAU * 440.0 / 48_000.0).sin())
                            as f32;
                        [v, v]
                    })
                    .collect();
                self.tx
                    .send(AudioFrame {
                        samples,
                        pts_secs: self.input_pos as f64 / 48_000.0,
                        duration_secs: 1024.0 / 48_000.0,
                        seek_serial: self.clock.current_seek_serial(),
                        stream_index,
                        queued_wall_secs: 0.0,
                        audio_tx_accounting_epoch: self.clock.audio_tx_accounting_snapshot().1,
                        seek_target_secs: None,
                    })
                    .unwrap();
                self.input_pos += 1024;
            }
        }

        fn wait_frames(&self, expected: usize) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            loop {
                let buffered = {
                    let buf = self.pump.buffer.lock().unwrap();
                    (buf.processed.iter().map(|c| c.samples.len()).sum::<usize>()
                        - buf.drain_offset_in_first)
                        / 2
                };
                if buffered == expected {
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "processed {buffered}, expected {expected}"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        }

        fn drain(&mut self, frames: usize, last_speed: f64) {
            use super::super::clock::with_audio_output_wall_for_test;
            let (pts, speed) = {
                let buf = self.pump.buffer.lock().unwrap();
                let mut remaining = frames * 2 + buf.drain_offset_in_first;
                let mut end = None;
                for chunk in &buf.processed {
                    if remaining <= chunk.samples.len() {
                        end = Some((
                            chunk.audible_pts_secs
                                + remaining as f64 / 96_000.0 * chunk.source_secs_per_output_sec,
                            chunk.source_secs_per_output_sec,
                        ));
                        break;
                    }
                    remaining -= chunk.samples.len();
                }
                end.expect("enough processed audio")
            };
            assert_eq!(speed, last_speed);
            let previous = self.clock.anchor_pts_for_test();
            self.wall += std::time::Duration::from_secs_f64(frames as f64 / 48_000.0);
            let mut out = vec![0.0; frames * 2];
            with_audio_output_wall_for_test(self.wall, || {
                fill_output(
                    &mut out,
                    &self.pump.buffer,
                    &self.clock,
                    &self.state,
                    &self.diag,
                    None,
                );
            });
            assert!(out.iter().any(|v| v.abs() > 1e-5));
            speed_seam_1438_assert_clock_at(&self.clock, pts, self.wall, speed);
            assert!(self.clock.anchor_pts_for_test() >= previous);
        }

        fn start_unity(&mut self) {
            self.push(20, 0);
            // 20,480 source frames at 3x, less the initial stretch discard and DSP trim.
            self.wait_frames(2266);
            self.drain(480, 3.0);
            self.clock.set_playback_speed(1.0);
            self.push(1, 0);
            self.wait_frames(2266 - 480 + 3072);
            // One callback crosses the 3x/1x boundary, including the PDC timestamp change.
            self.drain(2266 - 480 + 3072, 1.0);
        }
    }

    #[test]
    fn speed_seam_1438_pump_clock_follows_unity_catch_up_and_latest_request() {
        for pause in [false, true] {
            let mut seam = SpeedSeamClockPump::new();
            seam.start_unity();
            seam.clock.set_playback_speed(0.5);
            // I + O * 3 plus the two source frames of fractional carry.
            let mut unheard = 11_522 - 2048;
            for i in 0..5 {
                let catch_up = unheard.min(2048);
                let frames = 1024 + catch_up;
                seam.push(1, 0);
                seam.wait_frames(frames);
                assert_eq!(
                    seam.pump
                        .buffer
                        .lock()
                        .unwrap()
                        .processed
                        .front()
                        .unwrap()
                        .source_secs_per_output_sec,
                    1.0
                );
                if pause && i == 0 {
                    let pts = seam.clock.anchor_pts_for_test();
                    seam.clock.engine_freeze_at(pts);
                    seam.state.store(state_code::PAUSED, Ordering::Release);
                    for speed in [2.0, 0.75, 0.5] {
                        seam.clock.set_playback_speed(speed);
                        assert_eq!(seam.clock.playback_speed(), speed);
                        assert_eq!(seam.clock.now_secs(), pts);
                    }
                    let mut out = [1.0; 960];
                    fill_output(
                        &mut out,
                        &seam.pump.buffer,
                        &seam.clock,
                        &seam.state,
                        &seam.diag,
                        None,
                    );
                    assert!(out.iter().all(|&v| v == 0.0));
                    seam.wait_frames(frames);
                    seam.wall = std::time::Instant::now();
                    seam.clock.engine_start_playing(
                        crate::video::engine::clock::ClockAnchor::audio(pts, seam.wall),
                    );
                    seam.state.store(state_code::PLAYING, Ordering::Release);
                }
                unheard -= catch_up;
                if unheard != 0 {
                    seam.drain(frames, 1.0);
                } else {
                    // Leave the last unity chunk for a mixed callback with the first slow output.
                    seam.push(5, 0);
                    seam.wait_frames(frames + 1600);
                    assert_eq!(seam.clock.playback_speed(), 0.5);
                    seam.drain(frames + 1600, 0.5);
                }
            }
            assert_eq!(unheard, 0);
            seam.pump.finish();
        }
    }

    #[test]
    fn speed_seam_1438_seek_and_track_change_clear_waiting_transition() {
        for stream in [0, 2] {
            let mut seam = SpeedSeamClockPump::new();
            seam.start_unity();
            seam.clock.set_playback_speed(0.5);
            let previous_serial = seam.clock.current_seek_serial();
            // Both seeking and a track switch issue a new seek serial before decoded frames arrive.
            seam.clock.request_seek(5.0);
            assert!(seam.clock.current_seek_serial() > previous_serial);
            seam.clock.notify_seek_completed(5.0);
            seam.input_pos = 5 * 48_000;
            seam.push(5, stream);
            seam.wait_frames(880); // The first 1,600 slow frames, less the DSP head trim.
            let buf = seam.pump.buffer.lock().unwrap();
            assert_eq!(buf.pump_seek_serial, seam.clock.current_seek_serial());
            assert!(!buf.processed.is_empty());
            assert!(
                buf.processed
                    .iter()
                    .all(|chunk| chunk.source_secs_per_output_sec == 0.5
                        && chunk.seek_serial == seam.clock.current_seek_serial())
            );
            drop(buf);
            seam.pump.finish();
        }
    }

    #[test]
    fn speed_seam_1438_cancel_ends_pump_during_waiting_transition() {
        let mut seam = SpeedSeamClockPump::new();
        seam.start_unity();
        seam.clock.set_playback_speed(0.5);
        seam.pump.cancel.store(true, Ordering::Release);
        let _ = seam.pump.shutdown.try_send(());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !seam.pump.worker.as_ref().unwrap().is_finished() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        seam.pump.finish();
    }

    #[test]
    fn norm_boost_1377_trim_counts_frames_across_fractional_pts_and_replans_latency() {
        let rate = 44_100;
        let latency = 661.0 / rate as f64;
        let second_pts = 441.5 / rate as f64 - latency;
        let mut trim = PreTargetTrim::Undecided { target: 0.0 };
        let (first, _) = trim.trim(441, -latency, latency, 1.0, rate);
        let (second, pts) = trim.trim(441, second_pts, latency, 1.0, rate);
        assert_eq!((first, second), (441, 220));
        assert!((pts - 0.5 / rate as f64).abs() < 1e-12);
        assert_eq!(trim.trim(441, 0.1, latency, 1.0, rate).0, 0);

        let mut trim = PreTargetTrim::Undecided { target: 0.0 };
        assert_eq!(trim.trim(441, -latency, latency, 1.0, rate).0, 441);
        let changed = 700.0 / rate as f64;
        let second_pts = 441.5 / rate as f64 - changed;
        assert_eq!(trim.trim(441, second_pts, changed, 1.0, rate).0, 258);

        let mut trim = PreTargetTrim::Undecided { target: 0.0 };
        assert_eq!(trim.trim(441, -latency, latency, 1.0, rate).0, 441);
        assert_eq!(
            trim.trim(441, -100.0 / rate as f64, latency * 2.0, 2.0, rate)
                .0,
            50
        );
    }

    #[test]
    fn norm_boost_1377_trim_replans_only_for_genuine_forward_gap() {
        let rate = 48_000;
        let latency = 0.015;
        let mut trim = PreTargetTrim::Undecided { target: 0.0 };
        assert_eq!(trim.trim(96, -latency, latency, 1.0, rate).0, 96);
        let (cut, pts) = trim.trim(4848, 0.012 - latency, latency, 1.0, rate);
        assert_eq!(cut, 144);
        assert!(pts.abs() < 1e-12);

        let mut trim = PreTargetTrim::Undecided { target: 0.0 };
        assert_eq!(trim.trim(96, -latency, latency, 1.0, rate).0, 96);
        // With a 0.75-frame stamp difference, recomputing would cut one frame less.
        let second_pts = 96.75 / rate as f64 - latency;
        assert_eq!(trim.trim(1024, second_pts, latency, 1.0, rate).0, 624);
    }

    #[test]
    fn norm_boost_1377_trim_replans_after_accumulated_forward_gaps() {
        let rate = 48_000;
        let latency = 0.015;
        let mut trim = PreTargetTrim::Undecided { target: 0.0 };
        assert_eq!(trim.trim(96, -latency, latency, 1.0, rate).0, 96);
        assert_eq!(
            trim.trim(96, 98.0 / rate as f64 - latency, latency, 1.0, rate)
                .0,
            96
        );
        let (cut, pts) = trim.trim(4845, 196.0 / rate as f64 - latency, latency, 1.0, rate);
        assert_eq!(cut, 524);
        assert!(pts.abs() < 1e-12);
        assert!(matches!(trim, PreTargetTrim::None));
    }

    #[test]
    fn short_head_audio_1377_forward_and_accumulated_gaps_ready_without_eof() {
        for (inputs, expected_frames) in [
            (&[(0.0, 96), (0.012, 4848)][..], 4704),
            (
                &[(0.0, 96), (98.0 / 48_000.0, 96), (196.0 / 48_000.0, 4845)][..],
                4321,
            ),
        ] {
            check_short_head_audio_1377_gap_ready(inputs, expected_frames);
        }
    }

    fn check_short_head_audio_1377_gap_ready(inputs: &[(f64, usize)], expected_frames: usize) {
        use crate::video::engine::{EngineEvent, state::AudioEvent};
        use std::time::Duration;
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (tx, rx) = bounded(8);
        let (events, event_rx) = bounded(16);
        let pump = ShortHeadAudioPumpForTest::start(
            rx,
            clock.clone(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU8::new(state_code::LOADING)),
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
        );
        for &(pts_secs, frames) in inputs {
            tx.send(AudioFrame {
                samples: vec![0.25; frames * 2],
                pts_secs,
                duration_secs: frames as f64 / 48_000.0,
                seek_serial: 0,
                stream_index: 0,
                queued_wall_secs: 0.0,
                audio_tx_accounting_epoch: 0,
                seek_target_secs: None,
            })
            .unwrap();
        }
        assert!(matches!(
            event_rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            EngineEvent::Audio(AudioEvent::BufferReady { epoch: 0, .. })
        ));
        let buffer = pump.buffer.lock().unwrap();
        assert_eq!(
            buffer
                .processed
                .iter()
                .map(|chunk| chunk.samples.len() / 2)
                .sum::<usize>(),
            expected_frames
        );
        assert!(buffer.processed.front().unwrap().audible_pts_secs.abs() < 1e-9);
        drop(buffer);
        assert!(!clock.is_demux_exhausted());
        assert!(!clock.audio_decoded_eos(0));
        pump.finish();
        drop(tx);
    }

    #[test]
    fn norm_boost_1377_fractional_seek_pts_preserves_every_sample() {
        let rate = 44_100;
        let target = 10.0;
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.request_seek(target);
        let serial = clock.current_seek_serial();
        clock.notify_seek_completed(target);
        clock.clear_seek_target_override(serial);
        let (tx, rx) = bounded(8);
        let (events, _event_rx) = bounded(16);
        let pump = ShortHeadAudioPumpForTest::start_at_rate(
            rate,
            rx,
            clock.clone(),
            Arc::new(AtomicBool::new(false)),
            playing_state(),
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
        );
        let input: Vec<f32> = (0..882 * 2).map(|i| (i as f32 - 882.0) / 4096.0).collect();
        for (index, samples) in input.chunks(882).enumerate() {
            tx.send(AudioFrame {
                samples: samples.to_vec(),
                pts_secs: target + index as f64 * 441.5 / rate as f64,
                duration_secs: 441.0 / rate as f64,
                seek_serial: serial,
                stream_index: 0,
                queued_wall_secs: 0.0,
                audio_tx_accounting_epoch: clock.audio_tx_accounting_snapshot().1,
                seek_target_secs: Some(target),
            })
            .unwrap();
        }
        clock.note_audio_decoded_eos(serial);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !clock.audio_tail_complete() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let buffer = pump.buffer.lock().unwrap();
        let output: Vec<_> = buffer
            .processed
            .iter()
            .flat_map(|chunk| chunk.samples.iter().map(|s| s.to_bits()))
            .collect();
        assert_eq!(
            output,
            input.iter().map(|s| s.to_bits()).collect::<Vec<_>>()
        );
        assert!(
            (buffer.processed.front().unwrap().audible_pts_secs - target - 0.5 / rate as f64).abs()
                < 1e-9
        );
        drop(buffer);
        pump.finish();
    }

    #[test]
    fn norm_boost_1377_pending_remeasurement_keeps_boost_history() {
        use super::super::normalize_boost::tests::{block, measured};
        use super::super::normalize_gain::{NormalizeBoostLevel, TrackMeasurement};
        use super::super::normalize_types::NormalizeRange;
        let rate = 48_000;
        let level = NormalizeBoostLevel::default();
        level.set(100);
        let clock = Arc::new(AvClock::new_with_normalize_boost(
            1.0,
            Arc::new(AtomicU64::new(0)),
            true,
            1.0,
            level,
        ));
        let measurement = |width| {
            Some(TrackMeasurement::new(
                -14000,
                Some(1),
                Some(NormalizeRange {
                    lra_lu: width,
                    audio_duration_secs: 120.0,
                }),
                -4.0,
            ))
        };
        let table = clock.normalize_gain_table();
        table.set_gain_with_measurement(0, 1.0, measurement(15.6));
        let (tx, rx) = bounded(8);
        let (events, _event_rx) = bounded(16);
        let pump = ShortHeadAudioPumpForTest::start(
            rx,
            clock.clone(),
            Arc::new(AtomicBool::new(false)),
            playing_state(),
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
        );
        let first = vec![0.4; 2048];
        let second = vec![0.02; 2048];
        let send = |samples: Vec<f32>, pts| {
            tx.send(AudioFrame {
                duration_secs: samples.len() as f64 / (rate as f64 * 2.0),
                samples,
                pts_secs: pts,
                seek_serial: 0,
                stream_index: 0,
                queued_wall_secs: 0.0,
                seek_target_secs: None,
                audio_tx_accounting_epoch: clock.audio_tx_accounting_snapshot().1,
            })
            .unwrap()
        };
        send(first.clone(), 0.0);
        assert!(processed_reaches(&pump.buffer, 1));
        table.reset(true);
        let request = table.begin_lookup(0, -14000).unwrap();
        send(second.clone(), 1024.0 / rate as f64);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while clock.audio_raw_pending_secs() < 0.02 {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(pump.buffer.lock().unwrap().processed.len(), 1);
        assert!(table.resolve_with_measurement(request, 0.5, measurement(24.0)));
        clock.note_audio_decoded_eos(0);
        while !clock.audio_tail_complete() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let buffer = pump.buffer.lock().unwrap();
        let mut output = Vec::new();
        let mut pts = 0.0;
        for chunk in &buffer.processed {
            assert_eq!(chunk.seek_serial, 0);
            assert!((chunk.audible_pts_secs - pts).abs() < 1e-9);
            pts += chunk.duration_secs;
            output.extend_from_slice(&chunk.samples);
        }
        drop(buffer);
        let mut reference = NormalizeBoost::new(rate);
        let mut expected = first;
        reference.process(&mut expected, &[0.0], block(measured(15.6), 100), true);
        let mut next = second;
        let db = 20.0_f32 * 0.5_f32.log10();
        for sample in &mut next {
            *sample *= 10.0_f32.powf(db / 20.0);
        }
        reference.process(&mut next, &[db], block(measured(24.0), 100), true);
        expected.extend(next);
        let (tail, db) = reference.take_tail(0).unwrap();
        let mut zeros = vec![0.0; reference.latency_frames() * 2];
        reference.process(&mut zeros, &[db], tail, false);
        expected.extend(zeros);
        assert_eq!(
            output.as_slice(),
            &expected[reference.latency_frames() * 2..]
        );
        assert!(
            output.iter().all(|sample| *sample > 0.0),
            "remeasurement must not introduce silence"
        );
        assert_eq!(clock.current_seek_serial(), 0);
        pump.finish();
    }

    #[test]
    fn selected_track_is_pending_before_seek_publication_and_pump_processing() {
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("selection-pump-seam.mkv"),
        );
        player.set_opened_audio_stream_for_test(2, 1);
        player.set_opened_audio_stream_for_test(1, 1);
        player.reset_normalize_gains(true);
        player.set_normalize_gain_for_stream(1, 1.0);
        let selection = player.select_audio_track(2);
        assert_eq!(
            selection.outcome,
            crate::video::AudioTrackSelectOutcome::Requested
        );
        assert!(selection.normalize_unresolved);
        let seek = player
            .clock
            .take_seek_request()
            .expect("selection publishes seek");
        assert_eq!(player.normalize_gain_for_stream(2), None);

        let clock = Arc::clone(&player.clock);
        let buffer = make_buffer(48_000);
        let diagnostics = make_diag();
        let cancel = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = bounded(8);
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let (raw_event_tx, _event_rx) = bounded(16);
        let event_tx = crate::video::EngineEventSender::new(
            raw_event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let state = Arc::new(AtomicU8::new(state_code::BUFFERING));
        let worker = {
            let clock = Arc::clone(&clock);
            let buffer = Arc::clone(&buffer);
            let cancel = Arc::clone(&cancel);
            std::thread::spawn(move || {
                run_pump(
                    audio_rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    event_tx,
                    state,
                    diagnostics,
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                )
            })
        };
        audio_tx
            .send(AudioFrame {
                samples: vec![0.1; 4_800],
                pts_secs: 0.0,
                seek_serial: seek.serial,
                stream_index: 2,
                duration_secs: 0.05,
                queued_wall_secs: 0.0,
                audio_tx_accounting_epoch: 0,
                seek_target_secs: Some(0.0),
            })
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while buffer.lock().unwrap().raw_pending.is_empty() && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let pending = buffer.lock().unwrap();
        assert!(
            pending.processed.is_empty(),
            "selected stream cannot process at unity"
        );
        assert_eq!(pending.raw_pending.front().unwrap().stream_index, 2);
        drop(pending);
        cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.send(());
        worker.join().unwrap();
    }

    #[test]
    fn exited_decode_worker_clears_raw_backpressure_without_receiving_queued_frames() {
        use crate::video::engine::actor::{EngineActor, OpenOptions};
        use crate::video::engine::state::DecoderEvent;

        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, Arc::clone(&seek_serial)));
        let mut actor = EngineActor::new(OpenOptions::default(), seek_serial, Arc::clone(&clock));
        actor.begin_loading();
        actor.handle_decoder_event(DecoderEvent::InfoReceived {
            epoch: 0,
            duration_secs: 6.0,
            has_audio: true,
            has_video: true,
        });

        let buffer = make_buffer(48_000);
        let frame = AudioFrame {
            samples: vec![0.0; 576_000],
            pts_secs: 0.0,
            seek_serial: 0,
            stream_index: 0,
            duration_secs: 6.0,
            queued_wall_secs: 0.0,
            audio_tx_accounting_epoch: 0,
            seek_target_secs: None,
        };
        buffer.lock().unwrap().raw_pending.push_back(frame);
        publish_buffer_secs(&buffer.lock().unwrap(), &clock);
        assert!(clock.audio_raw_pending_secs() > 5.0);
        let (audio_tx, audio_rx) = bounded(1);
        audio_tx
            .send(AudioFrame {
                samples: vec![0.0; 9_600],
                pts_secs: 6.0,
                seek_serial: 0,
                stream_index: 0,
                duration_secs: 0.1,
                queued_wall_secs: 0.0,
                audio_tx_accounting_epoch: 0,
                seek_target_secs: None,
            })
            .unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let (raw_event_tx, _event_rx) = bounded(64);
        let event_tx = crate::video::EngineEventSender::new(
            raw_event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );
        let (done_tx, done_rx) = bounded(1);
        clock.note_audio_worker_exit();
        let pump = {
            let buffer = Arc::clone(&buffer);
            let cancel = Arc::clone(&cancel);
            let clock = Arc::clone(&clock);
            let state = actor.published_state_handle();
            std::thread::spawn(move || {
                run_pump(
                    audio_rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    event_tx,
                    state,
                    make_diag(),
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                );
                done_tx.send(()).unwrap();
            })
        };
        let exited = done_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .is_ok();
        if !exited {
            cancel.store(true, Ordering::Release);
            shutdown_tx.send(()).unwrap();
        }
        pump.join().unwrap();
        assert!(
            exited,
            "pump stayed behind raw back-pressure after worker exit"
        );
        assert!(buffer.lock().unwrap().raw_pending.is_empty());
        assert_eq!(clock.audio_raw_pending_secs(), 0.0);
        drop(audio_tx);
    }

    #[test]
    fn audible_pts_uses_source_timeline_latency_and_preserves_negative_pts() {
        let (audible, latency_source) = audible_pts_after_latency(10.0, 0.125, 1.0);
        assert!((audible - 9.875).abs() < 1.0e-12);
        assert!((latency_source - 0.125).abs() < 1.0e-12);

        let (audible_2x, latency_source_2x) = audible_pts_after_latency(10.0, 0.125, 2.0);
        assert!((audible_2x - 9.75).abs() < 1.0e-12);
        assert!((latency_source_2x - 0.25).abs() < 1.0e-12);

        let (negative, _) = audible_pts_after_latency(0.05, 0.125, 1.0);
        assert!((negative + 0.075).abs() < 1.0e-12);
    }

    #[test]
    fn remote_local_mute_keeps_playing_callback_as_processed_consumer() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let _mute = clock.acquire_remote_local_output_mute();
        assert_eq!(clock.output_volume(), 0.0);
        let samples_per_sec = buf.lock().unwrap().samples_per_sec;
        buf.lock()
            .unwrap()
            .processed
            .push_back(make_chunk(vec![0.5; 480], 0.0, samples_per_sec));

        let mut out = [1.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &playing_state(), &make_diag(), None);

        assert!(buf.lock().unwrap().processed.is_empty());
        assert!(out.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn headless_seek_readiness_keeps_audio_tx_draining_without_a_device() {
        const SAMPLE_RATE: u32 = 48_000;
        const FRAME_SECS: f64 = 0.02;
        const FRAME_COUNT: usize = 400;

        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let buffer = make_buffer(SAMPLE_RATE);
        let diagnostics = make_diag();
        let engine_state = Arc::new(AtomicU8::new(state_code::BUFFERING));
        let cancel = Arc::new(AtomicBool::new(false));
        let (audio_tx, audio_rx) = bounded(32);
        let queue_observer = audio_tx.clone();
        let (shutdown_tx, shutdown_rx) = bounded(1);
        let (raw_event_tx, event_rx) = bounded(64);
        let event_tx = crate::video::EngineEventSender::new(
            raw_event_tx,
            Arc::new(crate::video::VideoUiWake::default()),
        );

        let pump = {
            let buffer = Arc::clone(&buffer);
            let cancel = Arc::clone(&cancel);
            let clock = Arc::clone(&clock);
            let engine_state = Arc::clone(&engine_state);
            let diagnostics = Arc::clone(&diagnostics);
            std::thread::spawn(move || {
                run_pump(
                    audio_rx,
                    shutdown_rx,
                    buffer,
                    cancel,
                    clock,
                    event_tx,
                    engine_state,
                    diagnostics,
                    #[cfg(windows)]
                    None,
                    #[cfg(windows)]
                    None,
                );
            })
        };

        let (producer_done_tx, producer_done_rx) = bounded(1);
        std::thread::spawn(move || {
            for index in 0..FRAME_COUNT {
                let pts_secs = index as f64 * FRAME_SECS;
                let frame = AudioFrame {
                    samples: vec![0.0; (SAMPLE_RATE as f64 * 2.0 * FRAME_SECS) as usize],
                    pts_secs,
                    seek_serial: 0,
                    stream_index: 0,
                    duration_secs: FRAME_SECS,
                    queued_wall_secs: FRAME_SECS,
                    audio_tx_accounting_epoch: 0,
                    seek_target_secs: Some(0.0),
                };
                if audio_tx
                    .send_timeout(frame, std::time::Duration::from_secs(3))
                    .is_err()
                {
                    producer_done_tx.send(false).unwrap();
                    return;
                }
            }
            producer_done_tx.send(true).unwrap();
        });

        let ready = event_rx
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("audio pump must publish BufferReady without a cpal device");
        assert!(matches!(
            ready,
            crate::video::engine::EngineEvent::Audio(
                crate::video::engine::state::AudioEvent::BufferReady { .. }
            )
        ));
        engine_state.store(state_code::PLAYING, Ordering::Release);
        clock.set_playing(true);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let produced_all = loop {
            let mut out = vec![0.0; 1_920];
            fill_output(&mut out, &buffer, &clock, &engine_state, &diagnostics, None);
            match producer_done_rx.try_recv() {
                Ok(result) => break result,
                Err(crossbeam_channel::TryRecvError::Disconnected) => break false,
                Err(crossbeam_channel::TryRecvError::Empty)
                    if std::time::Instant::now() < deadline =>
                {
                    std::thread::yield_now();
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break false,
            }
        };

        assert!(
            produced_all,
            "audio_tx must not remain full after headless readiness reaches Playing"
        );
        while queue_observer.len() > 0 && std::time::Instant::now() < deadline {
            let mut out = vec![0.0; 1_920];
            fill_output(&mut out, &buffer, &clock, &engine_state, &diagnostics, None);
            std::thread::yield_now();
        }
        assert_eq!(
            queue_observer.len(),
            0,
            "audio pump must take every queued decoder frame"
        );

        cancel.store(true, Ordering::Release);
        let _ = shutdown_tx.try_send(());
        pump.join().unwrap();
    }

    fn make_audio_frame(seek_serial: u64) -> AudioFrame {
        AudioFrame {
            samples: vec![0.0; 2],
            pts_secs: seek_serial as f64,
            seek_serial,
            stream_index: 0,
            duration_secs: 0.01,
            queued_wall_secs: 0.01,
            audio_tx_accounting_epoch: 0,
            seek_target_secs: Some(seek_serial as f64),
        }
    }

    #[test]
    fn normalize_gain_ramp_interpolates_in_db_space() {
        let mut ramp = NormalizeGainRamp::new(10, 2);
        let target = 10.0_f32.powf(6.0 / 20.0);
        let mut first_quarter = vec![1.0_f32; 20]; // 10 stereo frames; full ramp = 40 frames.

        ramp.apply_to_samples(&mut first_quarter, target);

        assert!(first_quarter[0] > 1.0);
        assert!(first_quarter[18] < target);
        assert_eq!(ramp.remaining_frames(), 30);

        let mut rest = vec![1.0_f32; 80];
        ramp.apply_to_samples(&mut rest, target);

        assert_eq!(ramp.remaining_frames(), 0);
        assert!((rest[78] - target).abs() < 1.0e-5);
    }

    #[test]
    fn normalize_gain_ramp_can_snap_for_preroll() {
        let mut ramp = NormalizeGainRamp::new(48_000, 2);
        ramp.apply_to_samples(&mut [1.0_f32; 16], 2.0);
        ramp.snap_to_target(0.5);

        let mut samples = vec![1.0_f32; 8];
        ramp.apply_to_samples(&mut samples, 0.5);

        assert_eq!(ramp.remaining_frames(), 0);
        assert!(samples.iter().all(|s| (*s - 0.5).abs() < 1.0e-6));
    }

    #[test]
    fn preroll_release_edge_detects_only_true_to_false() {
        assert!(preroll_release_edge(true, false), "解除エッジ (snap する)");
        assert!(
            !preroll_release_edge(false, false),
            "通常再生 (ramp を活かす)"
        );
        assert!(!preroll_release_edge(true, true), "preroll 継続中");
        assert!(!preroll_release_edge(false, true), "preroll 開始エッジ");
    }

    /// 再生前スキャン (deferred normalize) の解除エッジで snap すれば、確定 gain で
    /// 最初のブロックから始まり 4 秒 ramp しない、という pump の不変条件を検証する。
    /// pump は preroll 中 old gain を snap し続け (race で確定 gain を捕まえ損ねうる)、
    /// 解除エッジで確定 gain を snap する。そのシーケンスを再現する。
    #[test]
    fn normalize_gain_snap_on_preroll_release_edge_avoids_ramp() {
        let mut ramp = NormalizeGainRamp::new(48_000, 2);
        ramp.snap_to_target(1.0); // pump 起動時の初期 snap
        // preroll 中: old gain (=1.0) を snap し続ける (確定前)。
        ramp.snap_to_target(1.0);
        // 解除エッジ: UI が set_normalize_gain(2.0) → preroll 解除。pump は解除ブロックで
        // 確定 gain=2.0 を snap する。
        ramp.snap_to_target(2.0);
        // 解除後の最初の可聴ブロック: target=2.0 を適用しても snap 済みなので ramp を arm しない。
        let mut samples = vec![1.0_f32; 32];
        ramp.apply_to_samples(&mut samples, 2.0);
        assert_eq!(
            ramp.remaining_frames(),
            0,
            "解除エッジ snap 後は ramp しない"
        );
        assert!(
            samples.iter().all(|s| (*s - 2.0).abs() < 1.0e-4),
            "最初のブロックから確定 gain で始まる (徐々に上がらない)"
        );
    }

    #[test]
    fn drain_stale_audio_rx_drops_old_and_defers_first_current() {
        let (tx, rx) = bounded(8);
        tx.send(make_audio_frame(1)).unwrap();
        tx.send(make_audio_frame(1)).unwrap();
        tx.send(make_audio_frame(2)).unwrap();
        tx.send(make_audio_frame(3)).unwrap();

        let mut deferred = None;
        let result = drain_stale_audio_rx(&rx, 2, &mut deferred);

        assert_eq!(result.dropped, 2);
        assert_eq!(result.deferred_serial, Some(2));
        assert_eq!(deferred.as_ref().map(|f| f.seek_serial), Some(2));
        assert_eq!(
            rx.len(),
            1,
            "frames after the deferred one must stay queued"
        );
        assert!(!result.disconnected);
    }

    #[test]
    fn drain_stale_audio_rx_drops_all_stale_without_deferred() {
        let (tx, rx) = bounded(8);
        tx.send(make_audio_frame(0)).unwrap();
        tx.send(make_audio_frame(1)).unwrap();

        let mut deferred = None;
        let result = drain_stale_audio_rx(&rx, 2, &mut deferred);

        assert_eq!(result.dropped, 2);
        assert_eq!(result.deferred_serial, None);
        assert!(deferred.is_none());
        assert_eq!(rx.len(), 0);
        assert!(!result.hit_limit);
    }

    #[test]
    fn safety_limiter_delays_audio_by_lookahead() {
        let mut limiter = SafetyLimiter::new(1_000, 2);
        assert_eq!(limiter.lookahead_frames, 5);

        let mut samples = vec![0.0_f32; 12];
        samples[0] = 0.5;
        samples[1] = -0.5;
        assert!(!limiter.process_block(&mut samples));

        assert!(
            samples[..10].iter().all(|&v| v == 0.0),
            "first five stereo frames should be lookahead silence"
        );
        assert!((samples[10] - 0.5).abs() < 1e-6);
        assert!((samples[11] + 0.5).abs() < 1e-6);
    }

    #[test]
    fn safety_limiter_catches_lookahead_spike() {
        let mut limiter = SafetyLimiter::new(1_000, 2);
        let mut samples = vec![0.0_f32; 18];
        samples[0] = 0.25;
        samples[1] = -0.25;
        samples[2] = 2.0;
        samples[3] = -2.0;

        assert!(limiter.process_block(&mut samples));

        let ceiling = limiter.ceiling;
        let max_abs = samples.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        assert!(
            max_abs <= ceiling + 1e-6,
            "limiter output should stay under ceiling ({max_abs} > {ceiling})"
        );
        assert!(
            samples.iter().any(|&v| v.abs() > 0.0),
            "delayed non-silence should still pass through"
        );
    }

    #[test]
    fn safety_limiter_passes_signal_below_full_scale() {
        // -1 dBFS ~ 0 dBFS の素材は ceiling (0 dBFS) を超えないので素通し。
        // 旧 ceiling (-1 dBFS) では抑えられていたケースが、そのまま通ることを確認する。
        let mut limiter = SafetyLimiter::new(1_000, 2);
        let mut samples = vec![0.0_f32; 18];
        samples[0] = 0.95; // ≈ -0.45 dBFS
        samples[1] = -0.95;
        assert!(!limiter.process_block(&mut samples));
        assert!((samples[10] - 0.95).abs() < 1e-6);
        assert!((samples[11] + 0.95).abs() < 1e-6);
    }

    #[test]
    fn safety_limiter_indicator_ignores_sub_threshold_overshoot() {
        // ceiling を ~0.5 dB だけ超えるピーク: リミッターは抑え込むが、ゲイン
        // リダクションが SAFETY_LIMITER_INDICATOR_GR_DB (1 dB) 未満なので
        // ピークランプは点かない (タイムストレッチの微小オーバー相当)。
        let mut limiter = SafetyLimiter::new(1_000, 2);
        let mut samples = vec![0.0_f32; 18];
        samples[0] = 1.06;
        samples[1] = -1.06;
        assert!(!limiter.process_block(&mut samples));
        let max_abs = samples.iter().fold(0.0_f32, |acc, &v| acc.max(v.abs()));
        assert!(
            max_abs <= limiter.ceiling + 1e-6,
            "limiter still protects the output even below the indicator threshold"
        );
    }

    #[test]
    fn safety_limiter_indicator_fires_on_one_db_reduction() {
        // 1 dB 以上のゲインリダクションを要するピーク → ピークランプ点灯。
        let mut limiter = SafetyLimiter::new(1_000, 2);
        let mut samples = vec![0.0_f32; 18];
        samples[0] = 1.5;
        samples[1] = -1.5;
        assert!(limiter.process_block(&mut samples));
    }

    #[test]
    fn safety_limiter_keeps_delay_across_blocks() {
        let mut limiter = SafetyLimiter::new(1_000, 2);
        let mut first = vec![0.0_f32; 6];
        first[0] = 0.5;
        first[1] = -0.5;
        assert!(!limiter.process_block(&mut first));
        assert!(
            first.iter().all(|&v| v == 0.0),
            "first block is shorter than lookahead, so it should be delayed"
        );

        let mut second = vec![0.0_f32; 6];
        assert!(!limiter.process_block(&mut second));
        assert!((second[4] - 0.5).abs() < 1e-6);
        assert!((second[5] + 0.5).abs() < 1e-6);
    }

    #[test]
    fn safety_limiter_releases_gain_across_blocks() {
        let mut limiter = SafetyLimiter::new(1_000, 2);
        let mut loud = vec![0.0_f32; 14];
        loud[0] = 2.0;
        loud[1] = -2.0;
        assert!(limiter.process_block(&mut loud));
        let gain_after_peak = limiter.gain;
        assert!(
            gain_after_peak < 0.6,
            "loud peak should force immediate gain reduction"
        );

        let mut quiet = vec![0.0_f32; 200];
        assert!(!limiter.process_block(&mut quiet));
        assert!(
            limiter.gain > gain_after_peak,
            "gain should recover across later blocks"
        );
        assert!(limiter.gain < 1.0, "release should be gradual, not instant");
    }

    #[test]
    fn safety_limiter_reset_clears_delay_line() {
        let mut limiter = SafetyLimiter::new(1_000, 2);
        let mut samples = vec![0.5_f32; 12];
        assert!(!limiter.process_block(&mut samples));
        limiter.reset();

        let mut silence = vec![0.0_f32; 12];
        assert!(!limiter.process_block(&mut silence));
        assert!(
            silence.iter().all(|&v| v == 0.0),
            "reset should prevent old delayed audio from leaking"
        );
    }

    #[test]
    fn effetune_pre_limiter_limits_a_copy_and_off_preserves_delayed_input() {
        let input = vec![1.28, -1.27].repeat(32);
        let mut limiter = EffetuneInputLimiter::new(1_000);
        let (limited, latency) = limiter.prepare(&input, 1, true);
        assert_eq!(latency, 0.005);
        assert!(limited.iter().all(|sample| sample.abs() <= 1.0));
        assert!(limited.iter().any(|sample| sample.abs() > 0.9));
        assert_eq!(input[0], 1.28);
        let (dry, latency) = limiter.prepare(&input, 1, false);
        assert_eq!(&dry[12..], &input[12..]);
        assert_eq!(latency, 0.005);
        let mut bypassed = EffetuneInputLimiter::new(1_000);
        let (dry, latency) = bypassed.prepare(&input, 1, false);
        assert_eq!(&dry[..10], &[0.0; 10]);
        assert_eq!(&dry[10..], &input[..input.len() - 10]);
        assert_eq!(latency, 0.005);
    }

    #[test]
    fn effetune_pre_limiter_reset_and_generation_clear_old_audio() {
        let mut limiter = EffetuneInputLimiter::new(1_000);
        for reset_kind in 0..2 {
            limiter.prepare(&[0.8, -0.8].repeat(3), 1, true);
            let generation = match reset_kind {
                0 => {
                    limiter.reset();
                    1
                }
                _ => 2,
            };
            let (samples, _) = limiter.prepare(&[0.0; 20], generation, true);
            assert!(samples.iter().all(|sample| *sample == 0.0));
        }
    }

    #[test]
    fn effetune_pre_limiter_live_toggle_keeps_frames_latency_and_history() {
        for rate in [1_000, 44_100, 48_000] {
            let mut pre = EffetuneInputLimiter::new(rate);
            let delay = pre.limiter.lookahead_frames;
            let input: Vec<_> = (0..delay * 9)
                .flat_map(|i| {
                    let x = (i + 1) as f32 / (delay * 10) as f32;
                    [x, -x]
                })
                .collect();
            let mut output = Vec::new();
            // One-frame blocks, including rapid reversals, must neither drop nor
            // duplicate even a sub-ceiling frame held across a setting change.
            for (i, frame) in input.chunks_exact(2).enumerate() {
                let enabled = i < delay * 2 || i >= delay * 5 || i == delay * 3;
                let (samples, latency) = pre.prepare(frame, 7, enabled);
                assert_eq!(latency, delay as f64 / rate as f64);
                output.extend_from_slice(samples);
                assert_eq!(pre.generation, Some(7));
            }
            let zeros = vec![0.0; delay * 2];
            let (tail, _) = pre.prepare(&zeros, 7, true);
            output.extend_from_slice(tail);
            assert_eq!(&output[..delay * 2], vec![0.0; delay * 2]);
            assert_eq!(&output[delay * 2..], input);
        }
    }

    #[test]
    fn effetune_pre_limiter_live_toggle_crossfades_without_reset_or_channel_skew() {
        for rate in [1_000, 44_100, 48_000] {
            let mut pre = EffetuneInputLimiter::new(rate);
            let n = pre.limiter.lookahead_frames;
            pre.prepare(&vec![2.0, -2.0].repeat(n * 2), 9, true);
            let mut previous = 1.0_f32;
            let input = [2.0, -2.0].repeat(n + 1);
            for enabled in [false, true, false, true] {
                let (samples, latency) = pre.prepare(&input, 9, enabled);
                assert_eq!(latency, n as f64 / rate as f64);
                for frame in samples.chunks_exact(2) {
                    assert_eq!(frame[0], -frame[1]);
                    assert!((frame[0] - previous).abs() <= 1.0 / n as f32 + 1e-5);
                    assert!((1.0..=2.0).contains(&frame[0]));
                    previous = frame[0];
                }
                assert!((previous - if enabled { 1.0 } else { 2.0 }).abs() < 1e-5);
                assert_eq!(pre.limiter.gain, 0.5);
                assert_eq!(pre.generation, Some(9));
            }
            // Reverse in the middle of the ramp, from its current mix.
            pre.prepare(&[2.0, -2.0], 9, false);
            let mix = pre.mix;
            pre.prepare(&[2.0, -2.0], 9, true);
            assert!(pre.mix > mix);
        }
    }

    /// 完全 underrun (= processed 空) で callback が来ても `next_pts_secs` が進まない。
    #[test]
    fn fill_output_empty_buffer_does_not_advance_pts() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let pts_before = buf.lock().unwrap().next_pts_secs;

        let mut out = [1.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &playing_state(), &make_diag(), None);

        let pts_after = buf.lock().unwrap().next_pts_secs;
        assert_eq!(
            pts_before, pts_after,
            "empty buffer must not advance next_pts_secs"
        );
        assert!(
            out.iter().all(|&s| s == 0.0),
            "output should be all silence on full underrun"
        );
    }

    #[test]
    fn revoked_callback_waiting_for_buffer_cannot_consume_or_reanchor_clock() {
        let buffer = make_buffer(48_000);
        let clock = make_clock();
        let diagnostics = make_diag();
        let mut guard = buffer.lock().unwrap();
        let samples_per_sec = guard.samples_per_sec;
        guard
            .processed
            .push_back(make_chunk(vec![0.5; 480], 0.0, samples_per_sec));
        let (entered, waiting) = bounded(1);
        let callback = {
            let buffer = Arc::clone(&buffer);
            let clock = Arc::clone(&clock);
            let diagnostics = Arc::clone(&diagnostics);
            std::thread::spawn(move || {
                entered.send(()).unwrap();
                let mut output = [1.0; 480];
                fill_output(
                    &mut output,
                    &buffer,
                    &clock,
                    &playing_state(),
                    &diagnostics,
                    None,
                );
                output
            })
        };
        waiting.recv().unwrap();
        guard.revoked = true;
        clock.mark_audio_lane_lost();
        clock.set_fallback_anchor(77.0);
        drop(guard);
        assert!(callback.join().unwrap().iter().all(|sample| *sample == 0.0));
        assert_eq!(
            buffer
                .lock()
                .unwrap()
                .processed
                .front()
                .unwrap()
                .samples
                .len(),
            480
        );
        assert_eq!(diagnostics.output_frames_total.load(Ordering::Acquire), 0);
        assert!(clock.now_secs() >= 77.0);
    }

    #[test]
    fn shutdown_and_input_disconnect_share_queue_and_accounting_cleanup() {
        for shutdown in [false, true] {
            let buffer = make_buffer(48_000);
            let clock = make_clock();
            {
                let mut buffer = buffer.lock().unwrap();
                let rate = buffer.samples_per_sec;
                buffer
                    .processed
                    .push_back(make_chunk(vec![0.2; 480], 0.0, rate));
                buffer.raw_pending.push_back(AudioFrame {
                    samples: vec![0.1; 960],
                    pts_secs: 0.0,
                    stream_index: 0,
                    seek_serial: 0,
                    duration_secs: 0.01,
                    queued_wall_secs: 0.01,
                    audio_tx_accounting_epoch: 0,
                    seek_target_secs: Some(0.0),
                });
                publish_buffer_secs(&buffer, &clock);
            }
            clock.add_audio_tx_queued_secs(0.5);
            let (input, rx) = bounded(1);
            let _producer = if shutdown {
                Some(input)
            } else {
                drop(input);
                None
            };
            let (stop, stopped) = bounded(1);
            if shutdown {
                stop.send(()).unwrap();
            }
            let (events, _received) = bounded(8);
            let events = crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            );
            run_pump(
                rx,
                stopped,
                Arc::clone(&buffer),
                Arc::new(AtomicBool::new(false)),
                Arc::clone(&clock),
                events,
                playing_state(),
                make_diag(),
                #[cfg(windows)]
                None,
                #[cfg(windows)]
                None,
            );
            let buffer = buffer.lock().unwrap();
            assert!(buffer.raw_pending.is_empty() && buffer.processed.is_empty());
            assert_eq!(clock.audio_tx_queued_secs(), 0.0);
            assert_eq!(clock.audio_processed_secs(), 0.0);
        }
    }

    #[test]
    fn loss_after_sample_removal_waits_for_old_clock_write_before_wall_anchor() {
        use crate::video::audio_device::*;
        struct FakeStream;
        impl PhysicalOutput for FakeStream {}
        let buffer = make_buffer(48_000);
        let clock = make_clock();
        let (entered, at_clock) = bounded(0);
        let (proceed, release_clock) = bounded(0);
        {
            let mut buffer = buffer.lock().unwrap();
            let rate = buffer.samples_per_sec;
            buffer
                .processed
                .push_back(make_chunk(vec![0.2; 480], 0.0, rate));
            buffer.before_clock_write = Some(CallbackClockGate {
                entered,
                proceed: release_clock,
            });
        }
        let (events, _) = bounded(1);
        let request = AudioOutputRequest::new(
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            false,
        );
        let (revoke_entered, revoking) = bounded(1);
        let revoke_buffer = Arc::clone(&buffer);
        request.arm(
            Box::new(SharedCpal(|| {
                Ok((
                    Box::new(FakeStream) as PhysicalStream,
                    OpenedFormat::shared(48_000, "fake".into(), "fake".into()),
                ))
            })),
            Box::new(move || {
                let _ = revoke_entered.try_send(());
                revoke_buffer.lock().unwrap().revoked = true;
            }),
        );
        assert!(matches!(request.begin(true), OutputState::Ready { .. }));
        let callback = {
            let buffer = Arc::clone(&buffer);
            let clock = Arc::clone(&clock);
            std::thread::spawn(move || {
                let mut out = [0.0; 240];
                fill_output(
                    &mut out,
                    &buffer,
                    &clock,
                    &playing_state(),
                    &make_diag(),
                    None,
                );
            })
        };
        at_clock.recv().unwrap();
        let (finished, done) = bounded(1);
        let loss = {
            let request = Arc::clone(&request);
            std::thread::spawn(move || {
                request.lost(OutputFailure::DeviceLost("removed".into()));
                finished.send(()).unwrap();
            })
        };
        revoking.recv().unwrap();
        assert!(matches!(
            done.recv_timeout(std::time::Duration::from_millis(20)),
            Err(crossbeam_channel::RecvTimeoutError::Timeout)
        ));
        proceed.send(()).unwrap();
        done.recv().unwrap();
        clock.mark_audio_lane_lost();
        clock.set_fallback_anchor(77.0);
        callback.join().unwrap();
        loss.join().unwrap();
        assert!(clock.now_secs() >= 77.0);
        request.close();
    }

    #[test]
    fn source_loss_revokes_only_own_callback_while_sibling_continues() {
        use crate::video::audio_device::*;
        struct FakeStream;
        impl PhysicalOutput for FakeStream {}
        fn source() -> (
            AudioOutput,
            Arc<AvClock>,
            Sender<AudioFrame>,
            Arc<AudioOutputRequest>,
        ) {
            let clock = make_clock();
            let (events, _) = bounded(64);
            let events = crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            );
            let request = AudioOutputRequest::new(events.clone(), false);
            let (tx, rx) = bounded(4);
            let output = start(
                Arc::clone(&request),
                rx,
                Arc::clone(&clock),
                events,
                playing_state(),
                make_diag(),
                #[cfg(windows)]
                None,
            )
            .unwrap();
            request.replace_backend_for_test(Box::new(SharedCpal(|| {
                Ok((
                    Box::new(FakeStream) as PhysicalStream,
                    OpenedFormat::shared(48_000, "fake".into(), "fake".into()),
                ))
            })));
            assert!(matches!(request.begin(true), OutputState::Ready { .. }));
            {
                let mut buffer = output.buffer.lock().unwrap();
                let rate = buffer.samples_per_sec;
                buffer
                    .processed
                    .push_back(make_chunk(vec![0.25; 480], 0.0, rate));
            }
            (output, clock, tx, request)
        }
        let (first, first_clock, _first_tx, first_request) = source();
        let (second, second_clock, _second_tx, second_request) = source();
        let (events, _) = bounded(1);
        let blocker = AudioOutputRequest::new(
            crate::video::EngineEventSender::new(
                events,
                Arc::new(crate::video::VideoUiWake::default()),
            ),
            false,
        );
        let (entered, busy) = bounded(0);
        let (unblock, blocked) = bounded(0);
        blocker.arm(
            Box::new(SharedCpal(move || {
                entered.send(()).unwrap();
                blocked.recv().unwrap();
                Ok((
                    Box::new(FakeStream) as PhysicalStream,
                    OpenedFormat::shared(48_000, "blocked".into(), "blocked".into()),
                ))
            })),
            Box::new(|| {}),
        );
        let worker = {
            let blocker = Arc::clone(&blocker);
            std::thread::spawn(move || blocker.begin(true))
        };
        busy.recv().unwrap();
        first_request.lost(OutputFailure::DeviceLost("removed".into()));
        first_clock.mark_audio_lane_lost();
        first_clock.set_fallback_anchor(77.0);
        let mut silent = [1.0; 240];
        let mut audible = [0.0; 240];
        fill_output(
            &mut silent,
            &first.buffer,
            &first_clock,
            &playing_state(),
            &first.diagnostics,
            None,
        );
        fill_output(
            &mut audible,
            &second.buffer,
            &second_clock,
            &playing_state(),
            &second.diagnostics,
            None,
        );
        assert!(silent.iter().all(|sample| *sample == 0.0));
        assert!(audible.iter().any(|sample| *sample != 0.0));
        assert!(second_request.ready());
        assert!(!second_clock.audio_lane_lost());
        assert!(first_clock.now_secs() >= 77.0);
        unblock.send(()).unwrap();
        assert!(matches!(worker.join().unwrap(), OutputState::Ready { .. }));
        blocker.close();
        first_request.close();
        second_request.close();
    }

    /// 部分 drain: chunk に 100 samples だけ入れる → 100 sample drain → 残り silence。
    #[test]
    fn fill_output_partial_drain_advances_only_real_consumed() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let samples_per_sec = buf.lock().unwrap().samples_per_sec;

        {
            let mut b = buf.lock().unwrap();
            b.processed
                .push_back(make_chunk(vec![0.5; 100], 0.0, samples_per_sec));
        }
        let pts_before = buf.lock().unwrap().next_pts_secs;

        let mut out = [0.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &playing_state(), &make_diag(), None);

        let pts_after = buf.lock().unwrap().next_pts_secs;
        let expected_advance = 100.0 / (48_000.0 * 2.0);
        assert!(
            (pts_after - pts_before - expected_advance).abs() < 1e-12,
            "partial drain: pts must advance by real_consumed/samples_per_sec only",
        );
        for (i, &v) in out.iter().take(100).enumerate() {
            assert!((v - 0.3).abs() < 1e-6, "sample {i} should be 0.3, got {v}");
        }
        for (i, &v) in out.iter().skip(100).enumerate() {
            assert_eq!(v, 0.0, "sample {} should be silence", i + 100);
        }
    }

    /// 完全 drain: chunk に 480 samples → drain 完了。
    #[test]
    fn fill_output_full_drain_advances_full_amount() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let samples_per_sec = buf.lock().unwrap().samples_per_sec;

        {
            let mut b = buf.lock().unwrap();
            b.processed
                .push_back(make_chunk(vec![0.5; 480], 0.0, samples_per_sec));
        }
        let pts_before = buf.lock().unwrap().next_pts_secs;

        let mut out = [0.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &playing_state(), &make_diag(), None);

        let pts_after = buf.lock().unwrap().next_pts_secs;
        let expected_advance = 480.0 / (48_000.0 * 2.0);
        assert!(
            (pts_after - pts_before - expected_advance).abs() < 1e-12,
            "full drain advances pts by want/samples_per_sec",
        );
    }

    /// engine PLAYING 以外のときは silence + buffer drain しない。
    #[test]
    fn fill_output_silences_when_not_playing_state() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let samples_per_sec = buf.lock().unwrap().samples_per_sec;

        {
            let mut b = buf.lock().unwrap();
            b.processed
                .push_back(make_chunk(vec![0.5; 480], 0.0, samples_per_sec));
        }
        let len_before: usize = buf
            .lock()
            .unwrap()
            .processed
            .iter()
            .map(|c| c.samples.len())
            .sum();

        let buffering_state = Arc::new(AtomicU8::new(state_code::BUFFERING));
        let mut out = [1.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &buffering_state, &make_diag(), None);

        let len_after: usize = buf
            .lock()
            .unwrap()
            .processed
            .iter()
            .map(|c| c.samples.len())
            .sum();
        assert_eq!(len_before, len_after, "Buffering: must not drain processed");
        assert!(
            out.iter().all(|&s| s == 0.0),
            "Buffering: output must be silence"
        );
    }

    /// PAUSED 中は drain せず、PLAYING へ戻したら同じ buffer を消費し始める。
    #[test]
    fn fill_output_paused_then_playing_starts_drain() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let samples_per_sec = buf.lock().unwrap().samples_per_sec;
        let state = Arc::new(AtomicU8::new(state_code::PAUSED));

        {
            let mut b = buf.lock().unwrap();
            b.processed
                .push_back(make_chunk(vec![0.5; 480], 0.0, samples_per_sec));
        }
        let pts_before = buf.lock().unwrap().next_pts_secs;

        let mut out = [1.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &state, &make_diag(), None);
        assert!(
            out.iter().all(|&s| s == 0.0),
            "Paused: output must be silence"
        );
        assert_eq!(
            buf.lock().unwrap().processed.front().unwrap().samples.len(),
            480,
            "Paused: processed chunk must remain queued"
        );
        assert_eq!(
            buf.lock().unwrap().next_pts_secs,
            pts_before,
            "Paused: pts must not advance"
        );

        state.store(state_code::PLAYING, Ordering::Release);
        fill_output(&mut out, &buf, &clock, &state, &make_diag(), None);
        assert!(
            out.iter().all(|&s| (s - 0.3).abs() < 1e-6),
            "Playing: buffered samples should be drained with volume applied"
        );
        assert!(
            buf.lock().unwrap().processed.is_empty(),
            "Playing: processed chunk should be consumed"
        );
    }

    #[test]
    fn lyrics_trial_lead_only_advances_when_callback_updates_clock() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let diagnostics = make_diag();
        let state = Arc::new(AtomicU8::new(state_code::PAUSED));
        let mut out = [0.0; 480];
        fill_output(&mut out, &buf, &clock, &state, &diagnostics, None);
        assert!(diagnostics.lyrics_trial_lead.read().is_none());
        {
            let mut b = buf.lock().unwrap();
            let samples_per_sec = b.samples_per_sec;
            b.processed
                .push_back(make_chunk(vec![0.5; 480], 0.0, samples_per_sec));
        }
        state.store(state_code::PLAYING, Ordering::Release);
        fill_output(&mut out, &buf, &clock, &state, &diagnostics, None);
        let sample = diagnostics.lyrics_trial_lead.read().unwrap();
        state.store(state_code::PAUSED, Ordering::Release);
        fill_output(&mut out, &buf, &clock, &state, &diagnostics, None);
        assert_eq!(diagnostics.lyrics_trial_lead.read(), Some(sample));
    }

    /// ブロック全体が target 前なら全部捨て、target 以降なら 1 フレームも捨てない。
    #[test]
    fn pre_target_trim_drops_before_target_and_keeps_after() {
        let rate = 48_000;
        let mut trim = PreTargetTrim::Undecided { target: 5.0 };
        assert_eq!(trim.trim(1104, 4.0, 1.0, 1.0, rate).0, 1104);
        assert!(matches!(
            trim,
            PreTargetTrim::Remaining { frames: 46_896, .. }
        ));

        let mut trim = PreTargetTrim::Undecided { target: 5.0 };
        assert_eq!(trim.trim(1104, 5.5, 0.0, 1.0, rate), (0, 5.5));
        assert!(matches!(trim, PreTargetTrim::None));
    }

    /// target を跨ぐブロックは先頭だけを捨て、PTS を target に合わせる。2 倍速では半分の量。
    #[test]
    fn pre_target_trim_splits_the_crossing_block_at_each_speed() {
        for (audible, target, speed, frames) in [(5.0, 5.5, 1.0, 24_000), (4.0, 4.5, 2.0, 12_000)] {
            let mut trim = PreTargetTrim::Undecided { target };
            let (cut, pts) = trim.trim(48_000, audible, 0.5, speed, 48_000);
            assert_eq!(cut, frames);
            assert!((pts - target).abs() < 1e-6);
            assert!(matches!(trim, PreTargetTrim::None));
        }
    }

    /// 遅延 1 秒 + 10 秒へのシーク。合計でちょうど 1 秒分を捨て、その後は捨てない。
    #[test]
    fn pre_target_trim_drops_exactly_one_second_of_latency() {
        let (rate, block) = (48_000, 1104);
        let mut trim = PreTargetTrim::Undecided { target: 10.0 };
        let mut total = 0;
        for index in 0..50 {
            let audible = 9.0 + (index * block) as f64 / rate as f64;
            let (cut, pts) = trim.trim(block, audible, 1.0, 1.0, rate);
            total += cut;
            if cut < block {
                assert!(pts >= 10.0 - 1e-6);
            }
        }
        assert_eq!(total, 48_000);
    }

    /// chunk の audible_pts ベースで clock が更新される (Codex P1-1 修正の検証)。
    /// PDC=1s で seek=10 のシナリオを模擬: chunk.audible_pts = 10.0、drain 240 samples
    /// (= 0.0025秒@96kHz) → next_pts_secs = 10.0025、clock の audio_pts も同値。
    /// 旧コード `pts_for_video = next_pts - pdc_latency` だと 9.0025 になり target-pdc
    /// に逆ジャンプしていた。
    #[test]
    fn fill_output_uses_chunk_audible_pts_for_clock() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let samples_per_sec = buf.lock().unwrap().samples_per_sec;
        // PDC=1s plugin で input pts=11.0、audible=10.0 (= seek_target) の chunk
        let target_audible = 10.0;
        {
            let mut b = buf.lock().unwrap();
            // global pdc_latency_secs (= legacy field) は 1.0 にしておく (= PDC ON 状態)
            b.pdc_latency_secs = 1.0;
            b.pdc_latency_secs_applied = 1.0;
            // initial next_pts_secs は 0 のまま (= 旧コードでは pts_for_video=-1.0 になる)
            b.next_pts_secs = 0.0;
            // PDC=1s で input pts=11.0 → audible_pts=10.0 (= target)
            let chunk = ProcessedChunk {
                samples: vec![0.5; 480],
                audible_pts_secs: target_audible,
                duration_secs: 480.0 / samples_per_sec,
                source_secs_per_output_sec: 1.0,
                seek_serial: 0,
                pdc_latency_secs_at_process: 1.0,
                effetune_generation: None,
            };
            b.processed.push_back(chunk);
        }

        let mut out = [0.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &playing_state(), &make_diag(), None);

        // drain 後、buf.next_pts_secs が audible_pts ベースで更新されている
        let expected_audible_after = target_audible + 480.0 / samples_per_sec;
        let actual = buf.lock().unwrap().next_pts_secs;
        assert!(
            (actual - expected_audible_after).abs() < 1e-9,
            "next_pts_secs should be chunk.audible_pts + drain_offset/sps \
             (expected ~{expected_audible_after}, got {actual})",
        );
        // clock.now_secs() も target_audible 付近のはず (= 旧バグだと target-1s 付近)
        let clock_now = clock.now_secs();
        assert!(
            clock_now > target_audible - 0.1,
            "clock should be near target_audible ({target_audible}), not target-pdc \
             (got {clock_now})",
        );
    }

    /// 複数 chunk からの drain: 240 + 240 = 480 samples を 1 callback で取る。
    #[test]
    fn fill_output_drains_across_multiple_chunks() {
        let buf = make_buffer(48_000);
        let clock = make_clock();
        let samples_per_sec = buf.lock().unwrap().samples_per_sec;

        {
            let mut b = buf.lock().unwrap();
            b.processed
                .push_back(make_chunk(vec![0.5; 240], 0.0, samples_per_sec));
            b.processed
                .push_back(make_chunk(vec![0.25; 240], 0.0, samples_per_sec));
        }

        let mut out = [0.0_f32; 480];
        fill_output(&mut out, &buf, &clock, &playing_state(), &make_diag(), None);

        // 最初 240 samples: 0.5 * 0.6 = 0.3
        for &v in out.iter().take(240) {
            assert!((v - 0.3).abs() < 1e-6);
        }
        // 後 240 samples: 0.25 * 0.6 = 0.15
        for &v in out.iter().skip(240) {
            assert!((v - 0.15).abs() < 1e-6);
        }
        // 両 chunk drain 済み
        assert_eq!(buf.lock().unwrap().processed.len(), 0);
    }

    // ── finalize_fill_output: PLAYING drain path 出口の silence/underrun 集計 ──
    // (Codex 5 巡目 P3 ③ 反映)。
    // - want / written は **stereo interleaved sample 数**。silence_samples = want - written。
    // - silence_samples > 0 → underrun begin edge (false → true) で begin_seq +1。
    // - silence_samples == 0 → underrun end edge (true → false) で end_seq +1。
    // - 連続呼び出しで edge にならない場合 (= 同じ状態のまま) は seq を上げない。

    #[test]
    fn finalize_fill_output_full_underrun_writes_silence_total_and_begin_edge() {
        let diag = make_diag();
        // 初期: active=false, totals=0
        assert!(!diag.audio_underrun_active.load(Ordering::Acquire));
        assert_eq!(diag.audio_silence_samples_total.load(Ordering::Acquire), 0);

        // want=1024, written=0 → silence_samples=1024 (full underrun)
        finalize_fill_output(&diag, 1024, 0);

        assert!(diag.audio_underrun_active.load(Ordering::Acquire));
        assert_eq!(
            diag.audio_silence_samples_total.load(Ordering::Acquire),
            1024
        );
        assert_eq!(diag.audio_underrun_begin_seq.load(Ordering::Acquire), 1);
        assert_eq!(diag.audio_underrun_end_seq.load(Ordering::Acquire), 0);
    }

    #[test]
    fn finalize_fill_output_partial_underrun_increments_silence() {
        let diag = make_diag();

        // want=1024, written=512 → silence_samples=512 (partial underrun)
        finalize_fill_output(&diag, 1024, 512);

        assert!(diag.audio_underrun_active.load(Ordering::Acquire));
        assert_eq!(
            diag.audio_silence_samples_total.load(Ordering::Acquire),
            512
        );
        assert_eq!(diag.audio_underrun_begin_seq.load(Ordering::Acquire), 1);
    }

    #[test]
    fn finalize_fill_output_recovery_emits_end_edge() {
        let diag = make_diag();

        // 1) full underrun → begin edge
        finalize_fill_output(&diag, 1024, 0);
        assert!(diag.audio_underrun_active.load(Ordering::Acquire));
        assert_eq!(diag.audio_underrun_begin_seq.load(Ordering::Acquire), 1);

        // 2) full drain → end edge
        finalize_fill_output(&diag, 1024, 1024);
        assert!(!diag.audio_underrun_active.load(Ordering::Acquire));
        assert_eq!(diag.audio_underrun_end_seq.load(Ordering::Acquire), 1);
        // silence_samples_total は変わらない (= 1 回目の 1024 のまま)
        assert_eq!(
            diag.audio_silence_samples_total.load(Ordering::Acquire),
            1024
        );
    }

    #[test]
    fn finalize_fill_output_no_edge_when_state_unchanged() {
        let diag = make_diag();

        // 連続 full drain (= 通常運転)
        finalize_fill_output(&diag, 1024, 1024);
        finalize_fill_output(&diag, 1024, 1024);
        finalize_fill_output(&diag, 1024, 1024);
        // begin/end 共に変化なし
        assert_eq!(diag.audio_underrun_begin_seq.load(Ordering::Acquire), 0);
        assert_eq!(diag.audio_underrun_end_seq.load(Ordering::Acquire), 0);

        // 連続 underrun (= begin edge は最初の 1 回だけ、その後は seq 不変)
        finalize_fill_output(&diag, 1024, 0);
        finalize_fill_output(&diag, 1024, 0);
        finalize_fill_output(&diag, 1024, 0);
        assert_eq!(diag.audio_underrun_begin_seq.load(Ordering::Acquire), 1);
        // 累積 silence は毎回 +1024 加算
        assert_eq!(
            diag.audio_silence_samples_total.load(Ordering::Acquire),
            1024 * 3
        );
    }

    #[test]
    fn finalize_fill_output_silence_ms_conversion_via_samples_per_sec() {
        // silence_samples を ms に換算するロジックを再現:
        // silence_ms = silence_samples / samples_per_sec * 1000.0
        // (samples_per_sec = sample_rate * 2.0 for stereo interleaved)
        let diag = make_diag();
        let sample_rate = 48_000_u32;
        let samples_per_sec = sample_rate as f64 * 2.0;

        // 50ms 相当: 50ms * 48kHz * 2ch = 4800 samples
        finalize_fill_output(&diag, 4800, 0);
        let silence_total = diag.audio_silence_samples_total.load(Ordering::Acquire);
        let silence_ms = (silence_total as f64 / samples_per_sec) * 1000.0;
        assert!(
            (silence_ms - 50.0).abs() < 0.01,
            "expected 50ms, got {silence_ms}ms"
        );
    }

    #[test]
    fn finalize_fill_output_full_drain_from_clean_state_no_edge() {
        // edge は **状態変化** のときだけ。クリーンな状態 (active=false) で full drain
        // (silence=0) を呼んでも end_seq は上がらない (= false → false なら no-op)。
        let diag = make_diag();
        finalize_fill_output(&diag, 1024, 1024);
        assert_eq!(diag.audio_underrun_end_seq.load(Ordering::Acquire), 0);
        assert_eq!(diag.audio_underrun_begin_seq.load(Ordering::Acquire), 0);
        assert!(!diag.audio_underrun_active.load(Ordering::Acquire));
    }
}
