//! 動画・音声デコーダ worker。
//!
//! 1 動画につき 1 スレッド。`std::thread::spawn` で起動して bounded mpsc にフレームを流す。
//! UI スレッドは [`crate::video::VideoPlayer`] 経由でフレームを取り出す。
//!
//! ## 設計
//! - **動画**: `swscale` で BGRA に変換し [`VideoFrame`] として送出。
//! - **音声**: `swresample` で f32 stereo / 48kHz に変換し [`AudioFrame`] として送出。
//! - **クロック**: [`crate::video::clock::AvClock`] を共有。音声出力スレッドが
//!   `set_audio_pts` を呼び、ここでは `take_seek_request` を見るだけ。
//! - **シーク**: `AvClock::take_seek_request` で要求を pull し、`av_seek_frame` →
//!   デコーダ flush → 目標 PTS まで進めた最初のフレームに `seek_serial` を載せて送出。
//!   UI 側は古い serial のフレームを破棄する。
//! - **キャンセル**: `cancel: Arc<AtomicBool>` を毎ループ確認。Drop 時に true。
//!
//! ## ffmpeg-the-third のバージョン依存性
//! このファイルは `ffmpeg-the-third = "3"` 系を想定して書いている。
//! 2 系・4 系では `ChannelLayout` 周りの API が変わっているので、
//! `cargo check` で型エラーが出たらそこを最初に疑うこと。

use super::audio_resample_timeline::AudioResampleTimeline;
use super::media_timeline::MediaTimeline;
use ffmpeg_the_third as ffmpeg;

#[cfg(test)]
#[path = "timeline_origin_tests.rs"]
mod timeline_origin_tests;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicUsize, Ordering};

use crate::video::audio_track_selection::{
    AudioTrackChoice, AudioTrackSelection, AudioTrackSwitchFailureReason,
};
use crossbeam_channel::{Receiver, SendTimeoutError, Sender, TryRecvError, bounded};

use super::clock::AvClock;
#[path = "decoder_send_wait.rs"]
mod send_wait_diagnostics;
use super::display_metadata::{VideoOrientation, orientation_from_stream};
use super::spherical_metadata::{
    VideoSphericalMapping, VideoStereoLayout, spherical_from_stream, stereo_layout_from_stream,
};
use super::stream::video_tap::{VideoTapController, VideoTapProducer, video_tap_channel};
use send_wait_diagnostics::{ConsumerState, Notice as SendWaitNotice, SendWaitPolicy};

/// 同時に走っている **video decode thread** (= `run_video_decode`) の数。
///
/// 2026-05-13 の調査で、fast-swap 連射 (= ホイール連射) で video decode thread の
/// `avcodec_send_packet` が hard-stuck する事象が確認された。原因は旧 fast-swap で
/// 残された stuck thread が D3D11VA 周辺リソース (AVCodecContext + hw_frames_ctx の
/// surface pool、共有 GpuVideoDevice の video processor slot 等) を解放しないまま
/// 居座り、新 HW decoder の `avcodec_send_packet` が driver 内で永続待機に入る、
/// という contention パターン。`VideoPlayer::drop` は `cancel` フラグを立てるだけで
/// `JoinHandle` を保持しないので、FFmpeg 内停止中の thread は cancel を観測できず、
/// リソースを返さない。
///
/// 本カウンタは video decode thread の入口で `+1`、関数終了直前 (RAII guard で
/// パニック含めて確実に呼ぶ) に `-1` する。`run_decoder` (demux thread) は数えない:
/// 実際に stuck するのは `avcodec_send_packet` を呼ぶ video decode thread だけで、
/// demux thread は packet queue が詰まれば普通に停止する (= cancel 観測可能)。
///
/// fast-swap 側 (`try_start_native_video_fast_swap`) はこのカウンタを参照し、閾値を
/// 超えていれば新規 swap を抑制する。
pub static LIVE_VIDEO_DECODE_THREADS: AtomicUsize = AtomicUsize::new(0);

/// Native video open / fast-swap が同時に生かす video decode thread の上限。
///
/// 2026-05-15 の実機ログで、NVIDIA D3D11VA + shared texture + keyed mutex 経路は
/// 旧 decoder と新 decoder が重なっただけでも `send_packet` / keyed mutex 待ちが
/// 秒単位に伸び、最終的に DXGI device removed へ進むことを確認した。複数 HW decode
/// 自体は一般に可能だが、mIV の fast-swap は decoder create/drop と presenter の
/// shared-output 回収が密に重なるため、安定性優先で同時数を 1 に制限する。
pub const MAX_LIVE_VIDEO_DECODE_THREADS: usize = 1;

/// `run_video_decode` の入口で `new()`、関数 return / unwind 時に `drop()` で
/// `LIVE_VIDEO_DECODE_THREADS` を ±1 する RAII guard。
pub(crate) struct VideoDecodeAliveGuard;

impl VideoDecodeAliveGuard {
    pub(crate) fn new() -> Self {
        let prev = LIVE_VIDEO_DECODE_THREADS.fetch_add(1, Ordering::AcqRel);
        crate::logger::log(format!(
            "[decoder-lifecycle] video-decode thread spawn: live_count={}",
            prev + 1
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "decoder_lifecycle",
                "video_decode_spawn",
                None,
                0,
                &[("live_count", serde_json::Value::from((prev + 1) as i64))],
            );
        }
        Self
    }
}

impl Drop for VideoDecodeAliveGuard {
    fn drop(&mut self) {
        let prev = LIVE_VIDEO_DECODE_THREADS.fetch_sub(1, Ordering::AcqRel);
        crate::logger::log(format!(
            "[decoder-lifecycle] video-decode thread exit: live_count={}",
            prev.saturating_sub(1)
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "decoder_lifecycle",
                "video_decode_exit",
                None,
                0,
                &[(
                    "live_count",
                    serde_json::Value::from(prev.saturating_sub(1) as i64),
                )],
            );
        }
    }
}

// 2026-05-15: 一時的に `wait_for_live_decoders_below` (UI thread で 5-10ms polling
// sleep して live count が落ちるのを待つ helper) を導入したが、UI thread での同期
// sleep は応答性を悪化させる (Codex 指摘 #1)。helper ごと撤去し、UI 経路は非ブロッキング
// 判定 (`LIVE_VIDEO_DECODE_THREADS.load`) + perf event 計装に統一する。
//
// 「前 decoder の exit を待ってから新 decoder を spawn する」の効果は、UI thread で
// 同期 wait せず、`App::update` の後続 tick で再判定する pending に寄せる。
// 通常 open は `NativeVideoOpenPending`、動画→動画の fullscreen source-swap は
// `NativeVideoSourceSwapPending` を使い、live decoder 数が上限以上の間は新 decoder を
// 作らない。
//   1. 旧 player を build の前に eager drop (source-swap pending では NativeVideoOutput
//      だけ退避し、presenter HWND は表示したまま維持)
//   2. D3D11VA SRWLOCK で context 直列化 (実装済、ハードスタックそのものは防げる)
//   3. fast-swap は live >= max なら source-swap pending に積む
//   4. 通常 open は live >= max なら `NativeVideoOpenPending` に積み、空くまで spawn しない

const AUDIO_PACKET_QUEUE_CAP: usize = 64;
const VIDEO_PACKET_QUEUE_CAP: usize = 32;
const AUDIO_CONTROL_QUEUE_CAP: usize = 8;
const VIDEO_CONTROL_QUEUE_CAP: usize = 8;
const VIDEO_PACKET_OVERFLOW_MAX_BYTES: usize = 64 * 1024 * 1024;
const DEMUX_PACKET_SEND_WAIT_WARN_MS: f64 = 20.0;
const DEMUX_PACKET_SEND_TIMEOUT_MS: u64 = 2;
const VIDEO_PACING_SLEEP_MS: u64 = 1;
const VIDEO_PREROLL_TRIM_TOLERANCE_SECS: f64 = 0.0005;

fn before_preroll_target(pts: f64, target: f64) -> bool {
    pts + VIDEO_PREROLL_TRIM_TOLERANCE_SECS < target
}

fn before_forward_step_target(pts: f64, base: f64) -> bool {
    pts <= base + VIDEO_PREROLL_TRIM_TOLERANCE_SECS
}

fn skip_nonref_packet(
    eligibility: super::nonref_skip::NonrefSkip,
    deinterlace_needed: bool,
    pts: Option<f64>,
    trim_before: Option<f64>,
    frame_step: Option<&FrameStepDecodeState>,
) -> bool {
    use super::nonref_skip::NonrefSkip;
    if eligibility != NonrefSkip::Allowed || deinterlace_needed {
        return false;
    }
    let Some(pts) = pts else {
        return false;
    };
    match frame_step {
        Some(step) => step.direction > 0 && before_forward_step_target(pts, step.base_secs),
        None => trim_before.is_some_and(|min| before_preroll_target(pts, min)),
    }
}

fn log_frame_step_nonref_count(serial: u64, pts: f64, requested: u64) {
    if crate::perf::is_enabled() {
        crate::perf::event(
            "video",
            "frame_step_selected",
            None,
            0,
            &[
                ("serial", serde_json::Value::from(serial)),
                ("pts", serde_json::Value::from(pts)),
                (
                    "nonref_skip_requested_packets",
                    serde_json::Value::from(requested),
                ),
            ],
        );
    }
}

fn sleep_video_pacing() {
    std::thread::sleep(std::time::Duration::from_millis(VIDEO_PACING_SLEEP_MS));
}

const EAGAIN_ERRNO: i32 = 11;

fn engine_state_code_name(code: u8) -> &'static str {
    match code {
        crate::video::engine::actor::state_code::IDLE => "Idle",
        crate::video::engine::actor::state_code::LOADING => "Loading",
        crate::video::engine::actor::state_code::BUFFERING => "Buffering",
        crate::video::engine::actor::state_code::PLAYING => "Playing",
        crate::video::engine::actor::state_code::PAUSED => "Paused",
        crate::video::engine::actor::state_code::SEEKING => "Seeking",
        crate::video::engine::actor::state_code::EOF => "Eof",
        _ => "Unknown",
    }
}

fn engine_state_parks_decode(code: u8) -> bool {
    code == crate::video::engine::actor::state_code::PAUSED
        || code == crate::video::engine::actor::state_code::EOF
}

fn send_wait_consumer_state(clock: &AvClock, engine_state: &AtomicU8) -> ConsumerState {
    ConsumerState {
        engine: engine_state.load(Ordering::Acquire),
        playing: clock.is_playing(),
        // The atomic seek override is set before request publication. A paused
        // seek still needs its first frame/flush; it is not an idle pause.
        seeking: clock.is_seeking(),
    }
}

/// One owner per bounded send, shared by logger and perf. Drop pairs an announced
/// intentional wait even when cancel, seek or disconnect returns from the loop.
struct SendWaitDiagnostics<'a> {
    clock: &'a AvClock,
    engine_state: &'a AtomicU8,
    cancel: &'a AtomicBool,
    started: std::time::Instant,
    initial_serial: u64,
    policy: SendWaitPolicy,
    category: &'static str,
    prefix: &'static str,
    stream: &'static str,
    message: &'static str,
    queue_cap: usize,
    queue_len: usize,
    end_reason: &'static str,
}

impl<'a> SendWaitDiagnostics<'a> {
    fn new(
        clock: &'a AvClock,
        engine_state: &'a AtomicU8,
        cancel: &'a AtomicBool,
        interval_ms: u64,
        stream: &'static str,
        message: &'static str,
        queue_cap: usize,
    ) -> Self {
        Self {
            clock,
            engine_state,
            cancel,
            started: std::time::Instant::now(),
            initial_serial: clock.current_seek_serial(),
            policy: SendWaitPolicy::new(
                std::time::Duration::from_millis(interval_ms),
                send_wait_consumer_state(clock, engine_state),
            ),
            category: if message == "frame" { "audio" } else { "demux" },
            prefix: if message == "frame" {
                "audio-decode"
            } else {
                "demux"
            },
            stream,
            message,
            queue_cap,
            queue_len: 0,
            end_reason: "sent",
        }
    }

    fn periodic(&mut self, queue_len: usize) -> bool {
        self.queue_len = queue_len;
        let state = send_wait_consumer_state(self.clock, self.engine_state);
        let notice = self.policy.poll(self.started.elapsed(), state);
        match notice {
            Some(SendWaitNotice::Periodic) => true,
            Some(notice) => {
                self.emit(
                    notice,
                    if matches!(notice, SendWaitNotice::Enter { .. }) {
                        "consumer_stopped"
                    } else if state.seeking {
                        "seek"
                    } else {
                        "state_changed"
                    },
                );
                false
            }
            None => false,
        }
    }

    fn emit(&self, notice: SendWaitNotice, reason: &'static str) {
        let (event, state, stopped_ms) = match notice {
            SendWaitNotice::Enter { state } => ("intentional_send_wait_begin", state, None),
            SendWaitNotice::Exit { state, stopped_for } => (
                "intentional_send_wait_end",
                state,
                Some(stopped_for.as_secs_f64() * 1000.0),
            ),
            SendWaitNotice::Periodic => return,
        };
        let wait_ms = self.started.elapsed().as_secs_f64() * 1000.0;
        crate::logger::log(format!(
            "[{}] {} {} {event}: state={} wait_ms={wait_ms:.1} stopped_ms={:.1} queue_len={}/{} seek_serial={} reason={reason}",
            self.prefix,
            self.stream,
            self.message,
            engine_state_code_name(state.engine),
            stopped_ms.unwrap_or_default(),
            self.queue_len,
            self.queue_cap,
            self.clock.current_seek_serial(),
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                self.category,
                event,
                None,
                0,
                &[
                    ("stream", serde_json::Value::from(self.stream)),
                    ("message", serde_json::Value::from(self.message)),
                    (
                        "engine_state",
                        serde_json::Value::from(engine_state_code_name(state.engine)),
                    ),
                    ("wait_ms", serde_json::Value::from(wait_ms)),
                    (
                        "stopped_ms",
                        stopped_ms
                            .map(serde_json::Value::from)
                            .unwrap_or(serde_json::Value::Null),
                    ),
                    ("queue_len", serde_json::Value::from(self.queue_len as i64)),
                    ("queue_cap", serde_json::Value::from(self.queue_cap as i64)),
                    (
                        "seek_serial",
                        serde_json::Value::from(self.clock.current_seek_serial() as i64),
                    ),
                    ("reason", serde_json::Value::from(reason)),
                ],
            );
        }
    }
}

impl Drop for SendWaitDiagnostics<'_> {
    fn drop(&mut self) {
        if let Some(notice) = self.policy.finish(self.started.elapsed()) {
            let reason = if self.cancel.load(Ordering::Acquire) {
                "cancelled"
            } else if self.clock.current_seek_serial() != self.initial_serial {
                "seek"
            } else {
                self.end_reason
            };
            self.emit(notice, reason);
        }
    }
}

// Preserve bounded-channel back-pressure during normal playback while still
// letting fullscreen close/cancel cut through a full demux packet queue quickly.
fn send_demux_msg_cancel_aware<T>(
    tx: &Sender<T>,
    mut msg: T,
    cancel: &AtomicBool,
    stream: &'static str,
    msg_kind: &'static str,
    queue_cap: usize,
    clock: &AvClock,
    engine_state: &AtomicU8,
) -> bool {
    let wait_started = std::time::Instant::now();
    let mut wait_diagnostics = SendWaitDiagnostics::new(
        clock,
        engine_state,
        cancel,
        250,
        stream,
        msg_kind,
        queue_cap,
    );
    loop {
        if observe_output_lane_end(clock, cancel) && stream == "audio" {
            return false;
        }
        if cancel.load(Ordering::Acquire) {
            return false;
        }
        match tx.send_timeout(
            msg,
            std::time::Duration::from_millis(DEMUX_PACKET_SEND_TIMEOUT_MS),
        ) {
            Ok(()) => return true,
            Err(SendTimeoutError::Disconnected(_)) => {
                wait_diagnostics.end_reason = "disconnected";
                return false;
            }
            Err(SendTimeoutError::Timeout(returned)) => {
                msg = returned;
                let now = std::time::Instant::now();
                let waited = now.duration_since(wait_started);
                if wait_diagnostics.periodic(tx.len()) {
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "demux",
                            "control_send_waiting",
                            None,
                            0,
                            &[
                                ("stream", serde_json::Value::from(stream)),
                                ("message", serde_json::Value::from(msg_kind)),
                                (
                                    "wait_ms",
                                    serde_json::Value::from(waited.as_secs_f64() * 1000.0),
                                ),
                                ("queue_len", serde_json::Value::from(tx.len() as i64)),
                                ("queue_cap", serde_json::Value::from(queue_cap as i64)),
                            ],
                        );
                    }
                    if waited >= std::time::Duration::from_secs(1) {
                        crate::logger::log(format!(
                            "[demux] {stream} {msg_kind} send still waiting {:.1}ms queue_len={}/{}",
                            waited.as_secs_f64() * 1000.0,
                            tx.len(),
                            queue_cap
                        ));
                    }
                }
            }
        }
    }
}

enum DemuxPacketSend {
    Sent,
    Cancelled,
    SeekPending,
    AudioDisconnected,
}

// Packet sends are back-pressure points, but seek/flush is control traffic.
// If a seek arrives while a packet queue is full, dropping the old packet and
// returning to the demux loop lets the Flush marker reach decoders promptly.
fn send_demux_packet_seek_aware<T>(
    tx: &Sender<T>,
    mut msg: T,
    clock: &AvClock,
    engine_state: &AtomicU8,
    cancel: &AtomicBool,
    stream: &'static str,
    queue_cap: usize,
) -> DemuxPacketSend {
    let wait_started = std::time::Instant::now();
    let mut wait_diagnostics = SendWaitDiagnostics::new(
        clock,
        engine_state,
        cancel,
        250,
        stream,
        "packet",
        queue_cap,
    );
    loop {
        if observe_output_lane_end(clock, cancel) && stream == "audio" {
            return DemuxPacketSend::AudioDisconnected;
        }
        if cancel.load(Ordering::Acquire) {
            return DemuxPacketSend::Cancelled;
        }
        if clock.peek_seek_request_pending() {
            return DemuxPacketSend::SeekPending;
        }
        match tx.send_timeout(
            msg,
            std::time::Duration::from_millis(DEMUX_PACKET_SEND_TIMEOUT_MS),
        ) {
            Ok(()) => return DemuxPacketSend::Sent,
            Err(SendTimeoutError::Disconnected(_)) => {
                wait_diagnostics.end_reason = "disconnected";
                return DemuxPacketSend::Cancelled;
            }
            Err(SendTimeoutError::Timeout(returned)) => {
                msg = returned;
                let now = std::time::Instant::now();
                let waited = now.duration_since(wait_started);
                if wait_diagnostics.periodic(tx.len()) {
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "demux",
                            "packet_send_waiting",
                            None,
                            0,
                            &[
                                ("stream", serde_json::Value::from(stream)),
                                (
                                    "wait_ms",
                                    serde_json::Value::from(waited.as_secs_f64() * 1000.0),
                                ),
                                ("queue_len", serde_json::Value::from(tx.len() as i64)),
                                ("queue_cap", serde_json::Value::from(queue_cap as i64)),
                                (
                                    "seek_serial",
                                    serde_json::Value::from(clock.current_seek_serial() as i64),
                                ),
                            ],
                        );
                    }
                    if waited >= std::time::Duration::from_secs(1) {
                        crate::logger::log(format!(
                            "[demux] {stream} packet send still waiting {:.1}ms queue_len={}/{} seek_serial={}",
                            waited.as_secs_f64() * 1000.0,
                            tx.len(),
                            queue_cap,
                            clock.current_seek_serial()
                        ));
                    }
                }
            }
        }
    }
}

// Audio packet back-pressure must not strand already-demuxed video packets.
// During precise seek preroll the demux thread may have enough video packets in
// pending_video_packets to reach the target, while the next audio packet send is
// blocked by the frozen Buffering audio pipeline. Drain the video overflow on
// each audio send timeout so FirstFrameReady can still be produced.
fn send_audio_packet_with_video_drain(
    audio_pkt_tx: &Sender<AudioPacketMsg>,
    mut msg: AudioPacketMsg,
    clock: &AvClock,
    engine_state: &AtomicU8,
    cancel: &AtomicBool,
    pending_video_packets: &mut VecDeque<QueuedVideoPacket>,
    pending_video_packet_bytes: &mut usize,
    video_pkt_tx: &Sender<VideoPacketMsg>,
) -> DemuxPacketSend {
    let wait_started = std::time::Instant::now();
    let mut wait_diagnostics = SendWaitDiagnostics::new(
        clock,
        engine_state,
        cancel,
        250,
        "audio",
        "packet",
        AUDIO_PACKET_QUEUE_CAP,
    );
    loop {
        if observe_output_lane_end(clock, cancel) {
            return DemuxPacketSend::AudioDisconnected;
        }
        if cancel.load(Ordering::Acquire) {
            return DemuxPacketSend::Cancelled;
        }
        if clock.peek_seek_request_pending() {
            return DemuxPacketSend::SeekPending;
        }
        match audio_pkt_tx.send_timeout(
            msg,
            std::time::Duration::from_millis(DEMUX_PACKET_SEND_TIMEOUT_MS),
        ) {
            Ok(()) => return DemuxPacketSend::Sent,
            Err(SendTimeoutError::Disconnected(_)) => {
                wait_diagnostics.end_reason = "disconnected";
                return if cancel.load(Ordering::Acquire) {
                    DemuxPacketSend::Cancelled
                } else {
                    DemuxPacketSend::AudioDisconnected
                };
            }
            Err(SendTimeoutError::Timeout(returned)) => {
                msg = returned;
                if !pending_video_packets.is_empty() {
                    let before_packets = pending_video_packets.len();
                    let before_bytes = *pending_video_packet_bytes;
                    if !drain_pending_video_packets(
                        pending_video_packets,
                        pending_video_packet_bytes,
                        video_pkt_tx,
                        clock,
                        cancel,
                    ) {
                        wait_diagnostics.end_reason = "video_drain_failed";
                        return DemuxPacketSend::Cancelled;
                    }
                    let after_packets = pending_video_packets.len();
                    if after_packets < before_packets && crate::perf::is_enabled() {
                        crate::perf::event(
                            "demux",
                            "audio_wait_video_drain",
                            None,
                            0,
                            &[
                                (
                                    "drained_packets",
                                    serde_json::Value::from(
                                        (before_packets - after_packets) as i64,
                                    ),
                                ),
                                (
                                    "before_packets",
                                    serde_json::Value::from(before_packets as i64),
                                ),
                                (
                                    "after_packets",
                                    serde_json::Value::from(after_packets as i64),
                                ),
                                ("before_bytes", serde_json::Value::from(before_bytes as i64)),
                                (
                                    "after_bytes",
                                    serde_json::Value::from(*pending_video_packet_bytes as i64),
                                ),
                                (
                                    "video_pkt_tx_len",
                                    serde_json::Value::from(video_pkt_tx.len() as i64),
                                ),
                                (
                                    "seek_serial",
                                    serde_json::Value::from(clock.current_seek_serial() as i64),
                                ),
                            ],
                        );
                    }
                }

                #[cfg(test)]
                clock.wait_at_demux_audio_backpressure_for_test(pending_video_packets.len());
                let now = std::time::Instant::now();
                let waited = now.duration_since(wait_started);
                if wait_diagnostics.periodic(audio_pkt_tx.len()) {
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "demux",
                            "packet_send_waiting",
                            None,
                            0,
                            &[
                                ("stream", serde_json::Value::from("audio")),
                                (
                                    "wait_ms",
                                    serde_json::Value::from(waited.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "queue_len",
                                    serde_json::Value::from(audio_pkt_tx.len() as i64),
                                ),
                                (
                                    "queue_cap",
                                    serde_json::Value::from(AUDIO_PACKET_QUEUE_CAP as i64),
                                ),
                                (
                                    "seek_serial",
                                    serde_json::Value::from(clock.current_seek_serial() as i64),
                                ),
                            ],
                        );
                    }
                    if waited >= std::time::Duration::from_secs(1) {
                        crate::logger::log(format!(
                            "[demux] audio packet send still waiting {:.1}ms queue_len={}/{} seek_serial={}",
                            waited.as_secs_f64() * 1000.0,
                            audio_pkt_tx.len(),
                            AUDIO_PACKET_QUEUE_CAP,
                            clock.current_seek_serial()
                        ));
                    }
                }
            }
        }
    }
}

fn frame_best_effort_timestamp(raw: *const ffmpeg_the_third::ffi::AVFrame) -> Option<i64> {
    if raw.is_null() {
        return None;
    }
    // SAFETY: callers pass a raw pointer obtained from a live FFmpeg frame.
    // We only read the timestamp field and do not retain the pointer.
    let ts = unsafe { (*raw).best_effort_timestamp };
    if ts == ffmpeg_the_third::ffi::AV_NOPTS_VALUE {
        None
    } else {
        Some(ts)
    }
}

pub(crate) fn video_frame_timestamp(frame: &ffmpeg_the_third::util::frame::Video) -> Option<i64> {
    // SAFETY: ffmpeg-the-third exposes the raw AVFrame pointer through an
    // unsafe method; the frame is borrowed and alive for this call.
    let raw = unsafe { frame.as_ptr() };
    frame_best_effort_timestamp(raw).or_else(|| frame.pts())
}

pub(crate) fn audio_frame_timestamp(
    frame: &ffmpeg_the_third::util::frame::audio::Audio,
) -> Option<i64> {
    // SAFETY: ffmpeg-the-third exposes the raw AVFrame pointer through an
    // unsafe method; the frame is borrowed and alive for this call.
    let raw = unsafe { frame.as_ptr() };
    frame_best_effort_timestamp(raw).or_else(|| frame.pts())
}

fn sane_video_rate(rate: ffmpeg_the_third::Rational) -> Option<(i32, i32)> {
    if rate.numerator() > 0 && rate.denominator() > 0 {
        Some((rate.numerator(), rate.denominator()))
    } else {
        None
    }
}

fn selected_video_rate(
    avg_rate: ffmpeg_the_third::Rational,
    stream_rate: ffmpeg_the_third::Rational,
) -> Option<(i32, i32)> {
    sane_video_rate(avg_rate).or_else(|| sane_video_rate(stream_rate))
}

fn packet_timestamp(packet: &ffmpeg_the_third::Packet) -> Option<i64> {
    packet.pts().or_else(|| packet.dts())
}

/// Phase B (3-thread split): demux thread から video decode thread に流すメッセージ。
///
/// Phase A で audio decode を分離した後も、demux と video decode は同じスレッドで
/// 動いていた。video decode 中に I/O bound な demux が止まると、(1) 音声 packet も
/// 流れず audio decode 待機が広がる、(2) HDD random read のスパイクが video decode
/// 経路の中で吸収されない、という二次的なストールが残る。Phase B は demux も独立
/// スレッドにして video decode と並行動作させる。
///
/// `Packet` / `Eof` は順序保証のため同じ bounded queue に置く。`Flush` は seek
/// 制御トラフィックなので [`VideoControlMsg`] の別 channel で優先配送する。
/// `Packet` には `seek_serial` を含める。video decode thread は `Flush` 受領で
/// ローカル serial を更新しつつ、clock の live serial が先に進んだ場合も古い
/// packet を捨てる。
enum VideoPacketMsg {
    /// avformat から取り出した未デコード動画 packet。video decode thread が
    /// `send_packet` → `receive_frame` → (GPU blit / swscale) → pacing →
    /// `video_tx.try_send` を行う。
    Packet {
        serial: u64,
        packet: ffmpeg_the_third::Packet,
    },
    /// Drain the codec and temporal filter for this generation, then wait for seek/cancel.
    Eof { serial: u64 },
}

/// seek Flush は packet queue とは別の control channel で送る。
///
/// 旧構造では `Flush` も [`VideoPacketMsg::Packet`] と同じ bounded queue に
/// 入っていたため、動画 packet queue が満杯の状態で seek すると Flush が
/// decode thread に届かず、`video flush send still waiting` が続くことがあった。
enum VideoControlMsg {
    /// シーク完了通知。video decode thread はこれを受けて自分の avcodec デコーダ
    /// を `flush()` し、`current_seek_serial` を更新する。
    ///
    /// `trim_before_secs` は post-seek preroll trim 用。`Some(t)` で受信側は
    ///   `drop_before_secs = Some(t)` を設定し target ぴったりに着地。
    ///   frame-step seek では `frame_step` が前後フレームを選ぶため video trim は
    ///   `None` にする。seek 失敗時も `None` で trim なし通常 pacing へ戻す。
    Flush {
        serial: u64,
        trim_before_secs: Option<f64>,
        frame_step: Option<FrameStepDecodeSpec>,
    },
}

#[derive(Clone, Copy, Debug)]
struct FrameStepDecodeSpec {
    base_secs: f64,
    direction: i32,
}

struct FrameStepDecodeState {
    base_secs: f64,
    direction: i32,
    previous: Option<(ffmpeg_the_third::util::frame::video::Video, f64)>,
}

enum FrameStepSelection {
    Selected(f64, Option<ffmpeg_the_third::util::frame::video::Video>),
    Skip,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VideoReceiveOrigin {
    Decoded,
    FilterDrain,
    RetainedFilterOutput,
}

fn discard_aborted_frame_step_output(
    frame: ffmpeg_the_third::util::frame::video::Video,
    discard_serial: Option<u64>,
    current_serial: u64,
) -> Option<ffmpeg_the_third::util::frame::video::Video> {
    (discard_serial != Some(current_serial)).then_some(frame)
}

#[derive(Clone, Copy)]
enum FrameStepUnresolvedReason<'a> {
    NoCandidateEos,
    OutputFailed(&'a str),
}

impl FrameStepUnresolvedReason<'_> {
    fn label(&self) -> &str {
        match self {
            Self::NoCandidateEos => "no_candidate_eos",
            Self::OutputFailed(reason) => reason,
        }
    }
}

// Both pre-filter and post-filter selection use this handoff. Capture base
// before retiring the decode state; selected PTS is never the failure position.
fn select_frame_step_output(
    state: &mut Option<FrameStepDecodeState>,
    frame: &mut ffmpeg_the_third::util::frame::video::Video,
    pts: f64,
    base_for_output: &mut f64,
) -> FrameStepSelection {
    let step = state.as_mut().expect("frame-step selection owner");
    let base = step.base_secs;
    let selection = step.select(frame, pts);
    if matches!(selection, FrameStepSelection::Selected(..)) {
        *base_for_output = base;
        *state = None;
    }
    selection
}

// The operation and terminal failure handling stay together, so CPU-only tests
// can exercise the GPU pressure policy without allocating a D3D11 device.
fn run_frame_step_gpu_output<T, E>(
    output: impl FnOnce() -> Result<T, E>,
    resource_pressure: impl FnOnce(&E) -> bool,
    selected: bool,
    base: f64,
    clock: &AvClock,
    serial: u64,
    discard: &mut Option<u64>,
    post_seek_sent: &mut bool,
    cancel: &AtomicBool,
    events: &crate::video::EngineEventSender,
) -> Result<T, E> {
    let result = output();
    if let Err(error) = &result
        && resource_pressure(error)
        && selected
    {
        finish_unresolved_frame_step(
            clock,
            serial,
            base,
            FrameStepUnresolvedReason::OutputFailed("gpu_resource_pressure"),
            discard,
            cancel,
            events,
        );
        *post_seek_sent = true;
    }
    result
}

fn run_frame_step_copy_props(
    copy_props: impl FnOnce() -> i32,
    selected: bool,
    base: f64,
    clock: &AvClock,
    serial: u64,
    discard: &mut Option<u64>,
    post_seek_sent: &mut bool,
    cancel: &AtomicBool,
    events: &crate::video::EngineEventSender,
) -> i32 {
    let result = copy_props();
    if result < 0 && selected {
        finish_unresolved_frame_step(
            clock,
            serial,
            base,
            FrameStepUnresolvedReason::OutputFailed("av_frame_copy_props"),
            discard,
            cancel,
            events,
        );
        *post_seek_sent = true;
    }
    result
}

fn finish_unresolved_frame_step(
    clock: &AvClock,
    serial: u64,
    base: f64,
    reason: FrameStepUnresolvedReason<'_>,
    abort_discard_serial: &mut Option<u64>,
    cancel: &AtomicBool,
    engine_event_tx: &crate::video::EngineEventSender,
) {
    let label = reason.label();
    crate::logger::log(format!(
        "[video-decode] frame-step unresolved: serial={serial} base={base:.6} reason={label}; clearing seek override"
    ));
    if let FrameStepUnresolvedReason::OutputFailed(_) = reason {
        clock.mark_seek_interrupted(serial);
        *abort_discard_serial = Some(serial);
        if crate::perf::is_enabled() {
            crate::perf::event(
                "video",
                "frame_step_output_failed",
                None,
                0,
                &[
                    ("serial", serde_json::Value::from(serial as i64)),
                    ("base", serde_json::Value::from(base)),
                    ("reason", serde_json::Value::from(label)),
                ],
            );
        }
    }
    clock.clear_seek_target_override(serial);
    let mut event = crate::video::engine::EngineEvent::Decoder(
        crate::video::engine::state::DecoderEvent::FrameStepUnresolved {
            epoch: serial,
            base,
        },
    );
    engine_event_tx.wake_ui();
    loop {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        match engine_event_tx.send_timeout(event, std::time::Duration::from_millis(10)) {
            Ok(()) | Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => return,
            Err(crossbeam_channel::SendTimeoutError::Timeout(pending)) => event = pending,
        }
    }
}

fn wait_for_post_seek_video_tx_space(
    post_seek_frame_sent: bool,
    video_tx: &Sender<VideoFrame>,
    video_pkt_rx: &Receiver<VideoPacketMsg>,
    current_seek_serial: u64,
    pts_secs: f64,
    engine_st: u8,
    clock_seeking: bool,
    post_seek_tx_full_last_log: &mut Option<std::time::Instant>,
) -> bool {
    if !video_tx.is_full() {
        *post_seek_tx_full_last_log = None;
        return false;
    }
    if post_seek_frame_sent {
        return false;
    }
    let now = std::time::Instant::now();
    if post_seek_tx_full_last_log
        .is_none_or(|last| now.duration_since(last) >= std::time::Duration::from_millis(500))
    {
        crate::logger::log(format!(
            "[video-decode] post-seek first frame waiting for video_tx space: serial={current_seek_serial} frame_pts={pts_secs:.3} video_tx_len={} pkt_rx_len={} engine_state={} clock_seeking={clock_seeking}",
            video_tx.len(),
            video_pkt_rx.len(),
            engine_state_code_name(engine_st),
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "video",
                "post_seek_video_tx_full_wait",
                None,
                0,
                &[
                    (
                        "serial",
                        serde_json::Value::from(current_seek_serial as i64),
                    ),
                    ("frame_pts", serde_json::Value::from(pts_secs)),
                    (
                        "video_tx_len",
                        serde_json::Value::from(video_tx.len() as i64),
                    ),
                    (
                        "pkt_rx_len",
                        serde_json::Value::from(video_pkt_rx.len() as i64),
                    ),
                    (
                        "engine_state",
                        serde_json::Value::from(engine_state_code_name(engine_st)),
                    ),
                    ("clock_seeking", serde_json::Value::from(clock_seeking)),
                ],
            );
        }
        *post_seek_tx_full_last_log = Some(now);
    }
    sleep_video_pacing();
    true
}

enum VideoOutputReadiness {
    Ready,
    NewSeekPending,
    Cancelled,
}

/// Park before taking a pooled shared D3D11 output slot.
///
/// The normal GPU pacing loop runs after `try_gpu_blit_path`, so it already owns
/// one `shared_output_pool` slot. When paused source queues own the rest of the
/// pool, acquiring that slot times out before the pause park can run.
fn wait_before_gpu_output_allocation(
    cancel: &AtomicBool,
    clock: &AvClock,
    engine_state: &AtomicU8,
    video_tx: &Sender<VideoFrame>,
    video_pkt_rx: &Receiver<VideoPacketMsg>,
    current_seek_serial: u64,
    pts_secs: f64,
    post_seek_frame_sent: bool,
    first_frame_delivered: bool,
    pause_park_last_log: &mut Option<std::time::Instant>,
    post_seek_tx_full_last_log: &mut Option<std::time::Instant>,
) -> VideoOutputReadiness {
    loop {
        if cancel.load(Ordering::Acquire) {
            return VideoOutputReadiness::Cancelled;
        }
        if clock.current_seek_serial() != current_seek_serial {
            return VideoOutputReadiness::NewSeekPending;
        }

        let engine_st = engine_state.load(Ordering::Acquire);
        if wait_for_post_seek_video_tx_space(
            post_seek_frame_sent,
            video_tx,
            video_pkt_rx,
            current_seek_serial,
            pts_secs,
            engine_st,
            clock.is_seeking(),
            post_seek_tx_full_last_log,
        ) {
            continue;
        }
        // Keep this gate in sync with the post-blit pause park below; it must
        // only block frames that the normal pacing loop would park after blit.
        if should_bypass_pacing_for_startup_first_frame(first_frame_delivered) {
            return VideoOutputReadiness::Ready;
        }
        if should_bypass_pause_park_for_post_seek_first_frame(
            clock.is_seeking(),
            post_seek_frame_sent,
        ) {
            return VideoOutputReadiness::Ready;
        }
        if engine_state_parks_decode(engine_st) {
            let now = std::time::Instant::now();
            if pause_park_last_log
                .is_none_or(|last| now.duration_since(last) >= std::time::Duration::from_secs(2))
            {
                crate::logger::log(format!(
                    "[video-decode] pre-output pause park: serial={current_seek_serial} frame_pts={pts_secs:.3} state={} pkt_rx_len={} video_tx_len={} clock_playing={} clock_seeking={}",
                    engine_state_code_name(engine_st),
                    video_pkt_rx.len(),
                    video_tx.len(),
                    clock.is_playing(),
                    clock.is_seeking()
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "video",
                        "pause_park",
                        None,
                        0,
                        &[
                            ("stage", serde_json::Value::from("pre_output")),
                            (
                                "serial",
                                serde_json::Value::from(current_seek_serial as i64),
                            ),
                            ("frame_pts", serde_json::Value::from(pts_secs)),
                            (
                                "engine_state",
                                serde_json::Value::from(engine_state_code_name(engine_st)),
                            ),
                            (
                                "pkt_rx_len",
                                serde_json::Value::from(video_pkt_rx.len() as i64),
                            ),
                            (
                                "video_tx_len",
                                serde_json::Value::from(video_tx.len() as i64),
                            ),
                            ("clock_playing", serde_json::Value::from(clock.is_playing())),
                            ("clock_seeking", serde_json::Value::from(clock.is_seeking())),
                        ],
                    );
                }
                *pause_park_last_log = Some(now);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            continue;
        }
        if pause_park_last_log.take().is_some() {
            crate::logger::log(format!(
                "[video-decode] pre-output pause park exit: serial={current_seek_serial} frame_pts={pts_secs:.3} state={} pkt_rx_len={} video_tx_len={} clock_playing={} clock_seeking={}",
                engine_state_code_name(engine_st),
                video_pkt_rx.len(),
                video_tx.len(),
                clock.is_playing(),
                clock.is_seeking()
            ));
        }
        return VideoOutputReadiness::Ready;
    }
}

fn should_bypass_pause_park_for_post_seek_first_frame(
    clock_seeking: bool,
    post_seek_frame_sent: bool,
) -> bool {
    clock_seeking && !post_seek_frame_sent
}

fn should_bypass_pacing_for_startup_first_frame(first_frame_delivered: bool) -> bool {
    !first_frame_delivered
}

impl FrameStepDecodeState {
    fn new(spec: FrameStepDecodeSpec) -> Self {
        Self {
            base_secs: spec.base_secs.max(0.0),
            direction: spec.direction,
            previous: None,
        }
    }

    fn select(
        &mut self,
        frame: &mut ffmpeg_the_third::util::frame::video::Video,
        pts_secs: f64,
    ) -> FrameStepSelection {
        if self.direction < 0 {
            if pts_secs < self.base_secs - VIDEO_PREROLL_TRIM_TOLERANCE_SECS {
                let previous =
                    std::mem::replace(frame, ffmpeg_the_third::util::frame::video::Video::empty());
                self.previous = Some((previous, pts_secs));
                return FrameStepSelection::Skip;
            }
            if let Some((prev, prev_pts)) = self.previous.take() {
                let following = std::mem::replace(frame, prev);
                return FrameStepSelection::Selected(prev_pts, Some(following));
            }
            return FrameStepSelection::Selected(pts_secs, None);
        }

        if before_forward_step_target(pts_secs, self.base_secs) {
            return FrameStepSelection::Skip;
        }
        FrameStepSelection::Selected(pts_secs, None)
    }
}

enum VideoDecodeInput {
    Control(VideoControlMsg),
    Packet(VideoPacketMsg),
}

/// `recv_video_decode_input_with_timeout` の timeout 版。指定時間内に何も来なければ
/// `Some(None)` を返す。
/// disconnect なら `None`、入力ありなら `Some(Some(input))`。
///
/// 2026-05-15 (Codex B 助言): first-frame watchdog で cancel チェックを定期的に行えるよう、
/// recv を timeout 化する。timeout 経過後に呼出側 (`run_video_decode`) で経過時間を見て
/// 一定時間 frame ゼロなら `set_decode_failed(true)` + thread exit する。
fn recv_video_decode_input_with_timeout(
    video_ctl_rx: &Receiver<VideoControlMsg>,
    video_pkt_rx: &Receiver<VideoPacketMsg>,
    timeout: std::time::Duration,
) -> Option<Option<VideoDecodeInput>> {
    match video_ctl_rx.try_recv() {
        Ok(msg) => return Some(Some(VideoDecodeInput::Control(msg))),
        Err(TryRecvError::Empty) => {}
        Err(TryRecvError::Disconnected) => return None,
    }

    crossbeam_channel::select_biased! {
        recv(video_ctl_rx) -> msg => match msg {
            Ok(m) => Some(Some(VideoDecodeInput::Control(m))),
            Err(_) => None,
        },
        recv(video_pkt_rx) -> msg => match msg {
            Ok(m) => Some(Some(VideoDecodeInput::Packet(m))),
            Err(_) => None,
        },
        default(timeout) => Some(None),
    }
}

#[cfg(test)]
#[path = "mpeg_keyframe_seek_decoder_tests.rs"]
mod mpeg_keyframe_seek_decoder_tests;

struct QueuedVideoPacket {
    serial: u64,
    packet: ffmpeg_the_third::Packet,
    pts_secs: Option<f64>,
    size_bytes: usize,
}

fn queue_held_seek_video(
    reader: &mut super::keyframe_seek::PacketReader,
    video_stream: usize,
    serial: u64,
    timeline: MediaTimeline,
    seconds_per_tick: f64,
    pending: &mut VecDeque<QueuedVideoPacket>,
    pending_bytes: &mut usize,
) {
    reader.take_held_video(video_stream, |packet| {
        let pts_secs = packet_timestamp(&packet)
            .map(|pts| timeline.raw_to_media_secs(pts as f64 * seconds_per_tick));
        let size_bytes = packet.size();
        *pending_bytes = pending_bytes.saturating_add(size_bytes);
        pending.push_back(QueuedVideoPacket {
            serial,
            packet,
            pts_secs,
            size_bytes,
        });
    });
}

fn emit_demux_packet_send_wait(
    stream: &'static str,
    wait_ms: f64,
    queue_len_before: usize,
    queue_cap: usize,
    packet_pts: Option<f64>,
    seek_serial: u64,
) {
    crate::logger::log(format!(
        "[demux] {stream} packet send waited {wait_ms:.1}ms queue_len_before={queue_len_before}/{queue_cap} pts={}",
        packet_pts
            .map(|pts| format!("{pts:.3}"))
            .unwrap_or_else(|| "-".to_string())
    ));
    if crate::perf::is_enabled() {
        crate::perf::event(
            "demux",
            "packet_send_wait",
            None,
            0,
            &[
                ("stream", serde_json::Value::from(stream)),
                ("wait_ms", serde_json::Value::from(wait_ms)),
                (
                    "queue_len_before",
                    serde_json::Value::from(queue_len_before as i64),
                ),
                ("queue_cap", serde_json::Value::from(queue_cap as i64)),
                (
                    "packet_pts",
                    packet_pts
                        .map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                ),
                ("seek_serial", serde_json::Value::from(seek_serial as i64)),
            ],
        );
    }
}

fn emit_video_packet_overflow_queued(
    pending_packets: usize,
    pending_bytes: usize,
    queue_len_before: usize,
    packet_pts: Option<f64>,
    seek_serial: u64,
) {
    crate::logger::log(format!(
        "[demux] video packet overflow queued pending={pending_packets} bytes={pending_bytes} queue_len_before={queue_len_before}/{VIDEO_PACKET_QUEUE_CAP} pts={}",
        packet_pts
            .map(|pts| format!("{pts:.3}"))
            .unwrap_or_else(|| "-".to_string())
    ));
    if crate::perf::is_enabled() {
        crate::perf::event(
            "demux",
            "video_packet_overflow_queued",
            None,
            0,
            &[
                (
                    "pending_packets",
                    serde_json::Value::from(pending_packets as i64),
                ),
                (
                    "pending_bytes",
                    serde_json::Value::from(pending_bytes as i64),
                ),
                (
                    "queue_len_before",
                    serde_json::Value::from(queue_len_before as i64),
                ),
                (
                    "queue_cap",
                    serde_json::Value::from(VIDEO_PACKET_QUEUE_CAP as i64),
                ),
                (
                    "packet_pts",
                    packet_pts
                        .map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                ),
                ("seek_serial", serde_json::Value::from(seek_serial as i64)),
            ],
        );
    }
}

// HwDevice (= AVBufferRef のラッパー) を別スレッドに move するため Send を実装する。
// FFmpeg の av_buffer_ref / av_buffer_unref は内部で atomic refcount を使っているので、
// 異なるスレッドからの ref/unref は安全 (Sync は不要 = 1 thread が排他所有する形で使う)。
unsafe impl Send for HwDevice {}

fn pending_video_pts_span_ms(pending_video_packets: &VecDeque<QueuedVideoPacket>) -> Option<f64> {
    let first = pending_video_packets.front()?.pts_secs?;
    let last = pending_video_packets.back()?.pts_secs?;
    let span_ms = (last - first) * 1000.0;
    if span_ms.is_finite() && span_ms >= 0.0 {
        Some(span_ms)
    } else {
        None
    }
}

/// 直近の `drain_full_hit` perf event を emit した時刻 (= rate-limit 用)。
///
/// 2026-05-15 (Codex 助言): 旧コードは毎 drain 失敗で event を吐いていたため、
/// 1 セッションで 417,515 件を観測。perf log 自体の I/O が UI を重くしていた。
/// **200ms 以下の連続発火を抑制** する。状態変化 (= queue_state が変わる) は
/// `queue_state` event で別途記録されるので、drain_full_hit は集計目的だけに
/// 留めて構わない。
static DRAIN_FULL_HIT_LAST_AT_NANOS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
const DRAIN_FULL_HIT_MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(200);

fn emit_demux_drain_full_hit(
    pending_video_packets: &VecDeque<QueuedVideoPacket>,
    pending_video_packet_bytes: usize,
    video_pkt_tx_len: usize,
    seek_serial: u64,
) {
    if !crate::perf::is_enabled() {
        return;
    }
    // rate limit: 直前の emit から MIN_INTERVAL 経たないうちはスキップ。
    // CAS で 1 thread だけ通す (= 過剰 emit を抑える)。Instant は cross-thread で
    // 使いにくいので nanos の monotonic clock を AtomicU64 で持つ簡易実装。
    let now_nanos = {
        use std::sync::OnceLock;
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        let start = START.get_or_init(std::time::Instant::now);
        start.elapsed().as_nanos() as u64
    };
    let last = DRAIN_FULL_HIT_LAST_AT_NANOS.load(std::sync::atomic::Ordering::Acquire);
    if now_nanos.saturating_sub(last) < DRAIN_FULL_HIT_MIN_INTERVAL.as_nanos() as u64 {
        return;
    }
    // CAS で last を更新できなければ別 thread が先に出した → 自分はスキップ。
    if DRAIN_FULL_HIT_LAST_AT_NANOS
        .compare_exchange(
            last,
            now_nanos,
            std::sync::atomic::Ordering::AcqRel,
            std::sync::atomic::Ordering::Acquire,
        )
        .is_err()
    {
        return;
    }
    crate::perf::event(
        "demux",
        "drain_full_hit",
        None,
        0,
        &[
            (
                "pending_video_packets",
                serde_json::Value::from(pending_video_packets.len() as i64),
            ),
            (
                "pending_video_bytes",
                serde_json::Value::from(pending_video_packet_bytes as i64),
            ),
            (
                "video_pkt_tx_len",
                serde_json::Value::from(video_pkt_tx_len as i64),
            ),
            (
                "pending_video_pts_span_ms",
                pending_video_pts_span_ms(pending_video_packets)
                    .map(serde_json::Value::from)
                    .unwrap_or(serde_json::Value::Null),
            ),
            ("seek_serial", serde_json::Value::from(seek_serial as i64)),
        ],
    );
}

fn emit_demux_queue_state(
    pending_video_packets: &VecDeque<QueuedVideoPacket>,
    pending_video_packet_bytes: usize,
    pending_video_peak_packets: usize,
    pending_video_peak_bytes: usize,
    video_pkt_tx: &Sender<VideoPacketMsg>,
    audio_pkt_tx: &Sender<AudioPacketMsg>,
) {
    if crate::perf::is_enabled() {
        crate::perf::event(
            "demux",
            "queue_state",
            None,
            0,
            &[
                (
                    "pending_video_packets",
                    serde_json::Value::from(pending_video_packets.len() as i64),
                ),
                (
                    "pending_video_bytes",
                    serde_json::Value::from(pending_video_packet_bytes as i64),
                ),
                (
                    "pending_video_peak_packets",
                    serde_json::Value::from(pending_video_peak_packets as i64),
                ),
                (
                    "pending_video_peak_bytes",
                    serde_json::Value::from(pending_video_peak_bytes as i64),
                ),
                (
                    "video_pkt_tx_len",
                    serde_json::Value::from(video_pkt_tx.len() as i64),
                ),
                (
                    "audio_pkt_tx_len",
                    serde_json::Value::from(audio_pkt_tx.len() as i64),
                ),
                (
                    "pending_video_pts_span_ms",
                    pending_video_pts_span_ms(pending_video_packets)
                        .map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                ),
            ],
        );
    }
}

struct BwdifFilter {
    graph: ffmpeg_the_third::filter::Graph,
    key: BwdifFilterKey,
    force_all_frames: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BwdifFilterKey {
    pix_fmt: ffmpeg_the_third::format::Pixel,
    width: u32,
    height: u32,
    sar_num: i32,
    sar_den: i32,
    time_base_num: i32,
    time_base_den: i32,
}

impl BwdifFilter {
    fn new(key: BwdifFilterKey, force_all_frames: bool) -> Result<Self, String> {
        use ffmpeg_the_third as ffmpeg;

        let buffer = ffmpeg::filter::find("buffer").ok_or("FFmpeg filter 'buffer' not found")?;
        let buffersink =
            ffmpeg::filter::find("buffersink").ok_or("FFmpeg filter 'buffersink' not found")?;
        let pix_fmt = Into::<ffmpeg::ffi::AVPixelFormat>::into(key.pix_fmt) as i32;
        let args = format!(
            "video_size={}x{}:pix_fmt={}:time_base={}/{}:pixel_aspect={}/{}",
            key.width,
            key.height,
            pix_fmt,
            key.time_base_num.max(1),
            key.time_base_den.max(1),
            key.sar_num.max(1),
            key.sar_den.max(1)
        );

        let mut graph = ffmpeg::filter::Graph::new();
        graph
            .add(&buffer, "in", &args)
            .map_err(|e| format!("bwdif buffer init: {e}"))?;
        {
            let mut sink = graph
                .add(&buffersink, "out", "")
                .map_err(|e| format!("bwdif buffersink init: {e}"))?;
            sink.set_pixel_format(key.pix_fmt);
        }

        let deint = if force_all_frames {
            "bwdif=mode=send_frame:parity=auto:deint=all"
        } else {
            "bwdif=mode=send_frame:parity=auto:deint=interlaced"
        };
        graph
            .output("in", 0)
            .and_then(|p| p.input("out", 0))
            .and_then(|p| p.parse(deint))
            .map_err(|e| format!("bwdif graph parse: {e}"))?;
        graph
            .validate()
            .map_err(|e| format!("bwdif graph validate: {e}"))?;

        Ok(Self {
            graph,
            key,
            force_all_frames,
        })
    }

    fn matches(&self, key: BwdifFilterKey, force_all_frames: bool) -> bool {
        self.key == key && self.force_all_frames == force_all_frames
    }

    fn filter_one(
        &mut self,
        frame: &ffmpeg_the_third::util::frame::video::Video,
    ) -> Result<Option<ffmpeg_the_third::util::frame::video::Video>, String> {
        let mut input = frame.clone();
        input.set_pts(video_frame_timestamp(frame));
        {
            let mut src_ctx = self
                .graph
                .get("in")
                .ok_or_else(|| "bwdif source context missing".to_string())?;
            src_ctx
                .source()
                .add(&input)
                .map_err(|e| format!("bwdif source add: {e}"))?;
        }
        drop(input);

        self.receive()
    }

    fn flush(&mut self) -> Result<(), String> {
        self.graph
            .get("in")
            .ok_or_else(|| "bwdif source context missing".to_string())?
            .source()
            .flush()
            .map_err(|e| format!("bwdif source EOF: {e}"))
    }

    fn receive(&mut self) -> Result<Option<ffmpeg_the_third::util::frame::video::Video>, String> {
        use ffmpeg_the_third as ffmpeg;
        let mut output = ffmpeg::util::frame::video::Video::empty();
        {
            let mut sink_ctx = self
                .graph
                .get("out")
                .ok_or_else(|| "bwdif sink context missing".to_string())?;
            let output_tb = unsafe { ffmpeg::ffi::av_buffersink_get_time_base(sink_ctx.as_ptr()) };
            match sink_ctx.sink().frame(&mut output) {
                Ok(()) => {
                    // bwdif halves the link time base even in send_frame mode. Keep
                    // all downstream selection/pacing in the decoder's input units.
                    if let Some(pts) = output.pts() {
                        let pts = unsafe {
                            ffmpeg::ffi::av_rescale_q(
                                pts,
                                output_tb,
                                ffmpeg::ffi::AVRational {
                                    num: self.key.time_base_num,
                                    den: self.key.time_base_den,
                                },
                            )
                        };
                        output.set_pts(Some(pts));
                        // Filter outputs can retain the input best-effort timestamp;
                        // the output PTS is authoritative after temporal filtering.
                        unsafe {
                            (*output.as_mut_ptr()).best_effort_timestamp = pts;
                        }
                    }
                    Ok(Some(output))
                }
                Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN_ERRNO => Ok(None),
                Err(ffmpeg::Error::Eof) => Ok(None),
                Err(e) => Err(format!("bwdif sink frame: {e}")),
            }
        }
    }
}

fn bwdif_filter_key(
    frame: &ffmpeg_the_third::util::frame::video::Video,
    time_base_num: i32,
    time_base_den: i32,
) -> BwdifFilterKey {
    let sar = frame.aspect_ratio();
    let sar_num = sar.numerator();
    let sar_den = sar.denominator();
    BwdifFilterKey {
        pix_fmt: frame.format(),
        width: frame.width(),
        height: frame.height(),
        sar_num: if sar_num > 0 { sar_num } else { 1 },
        sar_den: if sar_den > 0 { sar_den } else { 1 },
        time_base_num: time_base_num.max(1),
        time_base_den: time_base_den.max(1),
    }
}

/// SAR (sample aspect ratio) を `(u32, u32)` に正規化する。
/// 未指定 (0/0, 0/1)・負値・不正値はすべて `(1, 1)` (正方ピクセル) として扱う。
pub fn normalize_sar(num: i32, den: i32) -> (u32, u32) {
    if num <= 0 || den <= 0 {
        (1, 1)
    } else {
        (num as u32, den as u32)
    }
}

fn field_order_is_interlaced(field_order: ffmpeg_the_third::FieldOrder) -> bool {
    matches!(
        field_order,
        ffmpeg_the_third::FieldOrder::TT
            | ffmpeg_the_third::FieldOrder::BB
            | ffmpeg_the_third::FieldOrder::TB
            | ffmpeg_the_third::FieldOrder::BT
    )
}

fn should_try_deinterlace(
    mode: crate::settings::VideoDeinterlaceMode,
    frame_interlaced: bool,
    stream_interlaced: bool,
    failure_logged: bool,
) -> bool {
    mode.is_enabled()
        && !failure_logged
        && (mode.force_all_frames() || frame_interlaced || stream_interlaced)
}

/// Changing a mode invalidates both temporal history and a previous failure latch.
/// Generic history permits a pure transition regression without an FFmpeg graph.
fn reconcile_deinterlace_mode<T>(
    previous: &mut crate::settings::VideoDeinterlaceMode,
    current: crate::settings::VideoDeinterlaceMode,
    filter: &mut Option<T>,
    failure_logged: &mut bool,
) -> Option<u8> {
    if *previous == current {
        return None;
    }
    *previous = current;
    *filter = None;
    *failure_logged = false;
    Some(if current.is_enabled() {
        DEINT_STATUS_PENDING
    } else {
        DEINT_STATUS_INACTIVE
    })
}

fn bwdif_force_all_frames(
    mode: crate::settings::VideoDeinterlaceMode,
    stream_interlaced: bool,
) -> bool {
    // A stream interlace hint applies to every frame. Keep graph policy stable
    // when individual frame flags are missing or mixed, preserving bwdif history.
    mode.force_all_frames()
        || (mode == crate::settings::VideoDeinterlaceMode::Auto && stream_interlaced)
}

fn drain_pending_video_packets(
    pending_video_packets: &mut VecDeque<QueuedVideoPacket>,
    pending_video_packet_bytes: &mut usize,
    video_pkt_tx: &Sender<VideoPacketMsg>,
    clock: &AvClock,
    cancel: &AtomicBool,
) -> bool {
    use crossbeam_channel::TrySendError;

    while let Some(queued) = pending_video_packets.pop_front() {
        if cancel.load(Ordering::Acquire) {
            pending_video_packets.push_front(queued);
            return false;
        }

        let QueuedVideoPacket {
            serial,
            packet,
            pts_secs,
            size_bytes,
        } = queued;

        let live_serial = clock.current_seek_serial();
        if serial != live_serial {
            *pending_video_packet_bytes = pending_video_packet_bytes.saturating_sub(size_bytes);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "demux",
                    "video_packet_overflow_stale_discarded",
                    None,
                    0,
                    &[
                        ("packet_serial", serde_json::Value::from(serial as i64)),
                        ("live_serial", serde_json::Value::from(live_serial as i64)),
                        (
                            "pending_packets",
                            serde_json::Value::from(pending_video_packets.len() as i64),
                        ),
                    ],
                );
            }
            continue;
        }

        match video_pkt_tx.try_send(VideoPacketMsg::Packet { serial, packet }) {
            Ok(()) => {
                *pending_video_packet_bytes = pending_video_packet_bytes.saturating_sub(size_bytes);
            }
            Err(TrySendError::Full(VideoPacketMsg::Packet {
                serial: ret_serial,
                packet: ret_packet,
            })) => {
                pending_video_packets.push_front(QueuedVideoPacket {
                    serial: ret_serial,
                    packet: ret_packet,
                    pts_secs,
                    size_bytes,
                });
                emit_demux_drain_full_hit(
                    pending_video_packets,
                    *pending_video_packet_bytes,
                    video_pkt_tx.len(),
                    ret_serial,
                );
                break;
            }
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => return false,
        }
    }
    true
}

/// Phase A (3-thread split): demux + video decode thread から audio decode thread に
/// 流すメッセージ。
///
/// 旧構造では `run_decoder` が音声 packet を受け取った時点で `send_packet` →
/// `receive_frame` → `swresample` → `audio_tx.send` まで実行していたが、
/// `audio_tx` (bounded=32) が満杯のときに `audio_tx.send` がブロックすると、
/// 同じスレッドで動いている動画 demux/decode も停止してしまい、
/// `video_tx` (bounded=24) が空 → UI 側 `buf 0/24` が頻発していた。
///
/// Phase A では音声 decode を独立スレッドに切り出し、demux 側は `Packet` を
/// `audio_pkt_tx` に enqueue するだけにする。`audio_pkt_tx` (small bounded queue) が満杯に
/// なっても demux スレッドが一時停止するだけで、video decode は別経路でそのまま
/// 進行する (Phase B で demux も video decode から分離予定)。
///
/// `Packet` / `Eof` は順序保証のため同じ bounded queue に置く。seek `Flush` は
/// [`AudioControlMsg`] の別 channel で優先配送する。audio worker は packet/frame
/// 送出時に live seek serial も確認し、Flush 到達前でも旧世代の音を捨てる。
enum AudioPacketMsg {
    /// avformat から取り出した未デコード音声 packet。audio decode thread が
    /// `send_packet` → `receive_frame` → resample → `audio_tx.send` を行う。
    Packet {
        serial: u64,
        packet: ffmpeg_the_third::Packet,
    },
    /// EOF 到達通知。audio decode thread は内部 decoder を flush して残フレームを
    /// drain (= 末尾の音声を出し切る)、その後次の `Flush` か `Packet` か
    /// channel disconnect を待つ。
    Eof { serial: u64 },
}

/// seek Flush は packet queue とは別の control channel で送る。
enum AudioControlMsg {
    /// シーク完了通知。audio decode thread はこれを受けたら自分の avcodec デコーダ
    /// を `flush()` する。
    ///
    /// **2 つの target を分離管理**:
    /// - `seek_target_secs`: pump 経由で BufferReady の audio_anchor pts に伝搬。
    ///   keyframe pts ではなくユーザー要求 target を維持する。
    /// - `trim_before_secs`: `drop_before_secs` (= preroll 切り捨て下限) として保持。
    ///   `None` で trim をスキップ。
    Flush {
        serial: u64,
        seek_target_secs: Option<f64>,
        trim_before_secs: Option<f64>,
        replace_setup: Option<Box<AudioSetup>>,
    },
}

/// The serial of the last seek whose Flush was accepted by every existing
/// decoder lane. A UI seek can advance the live clock serial before its request
/// is published, so the live serial must never label packets read by demux.
struct DemuxSerial(u64);

#[derive(Debug, PartialEq, Eq)]
enum SeekFlushResult {
    Accepted,
    AudioLost,
    Terminated,
}

fn retry_audio_inactive(
    pending: &mut Option<crate::video::engine::EngineEvent>,
    engine_event_tx: &crate::video::EngineEventSender,
) {
    let Some(event) = pending.take() else {
        return;
    };
    if let Err(crossbeam_channel::TrySendError::Full(event)) = engine_event_tx.try_send(event) {
        *pending = Some(event);
    }
}

pub(super) const AUDIO_ONLY_LANE_LOST_REASON: &str =
    "音声デコード処理が終了したため再生を停止しました";

/// Audio-only has no remaining decode lane. The demux exits immediately, so
/// unlike AudioInactive this terminal event cannot be retried by its loop.
fn send_audio_only_lane_failed(
    kind: crate::video::engine::state::AudioLaneFailure,
    cancel: &AtomicBool,
    engine_event_tx: &crate::video::EngineEventSender,
) {
    let mut event = crate::video::engine::EngineEvent::Decoder(
        crate::video::engine::state::DecoderEvent::AudioLaneFailed { kind },
    );
    engine_event_tx.wake_ui();
    loop {
        if cancel.load(Ordering::Acquire) {
            return;
        }
        match engine_event_tx.send_timeout(event, std::time::Duration::from_millis(10)) {
            Ok(()) | Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => return,
            Err(crossbeam_channel::SendTimeoutError::Timeout(pending)) => event = pending,
        }
    }
}

fn detach_audio_lane(
    audio_stream_idx: &mut Option<usize>,
    audio_time_base: &mut Option<(f64, f64)>,
    clock: &AvClock,
    selection: Option<&AudioTrackSelection>,
    pending_audio_inactive: &mut Option<crate::video::engine::EngineEvent>,
    engine_event_tx: &crate::video::EngineEventSender,
    has_video: bool,
    cancel: &AtomicBool,
) {
    if let Some(request) = clock.audio_output_request.get() {
        request.lost(super::audio_device::OutputFailure::DecodeEnded);
    }
    if let Some(selection) = selection {
        selection.close_lane();
    }
    *audio_stream_idx = None;
    *audio_time_base = None;
    if clock.audio_lane_lost() {
        return;
    }
    let current_pts = clock.now_secs();
    clock.mark_audio_lane_lost();
    clock.set_fallback_anchor(current_pts);
    clock.reset_audio_bookkeeping_only();
    if !has_video {
        send_audio_only_lane_failed(output_failure_kind(clock), cancel, engine_event_tx);
        return;
    }
    *pending_audio_inactive = Some(crate::video::engine::EngineEvent::Audio(
        crate::video::engine::state::AudioEvent::AudioInactive,
    ));
    retry_audio_inactive(pending_audio_inactive, engine_event_tx);
}

pub(super) fn output_failure_kind(
    clock: &AvClock,
) -> crate::video::engine::state::AudioLaneFailure {
    use super::audio_device::{OutputFailure, OutputState};
    if clock.audio_output_request.get().is_some_and(|r| {
        matches!(
            r.state(),
            OutputState::Lost(OutputFailure::DeviceLost(_) | OutputFailure::ServiceStopped)
                | OutputState::NoAudio(
                    OutputFailure::Open(_)
                        | OutputFailure::Unavailable(_)
                        | OutputFailure::Timeout
                        | OutputFailure::ServiceStopped
                        | OutputFailure::DeviceLost(_)
                )
        )
    }) {
        crate::video::engine::state::AudioLaneFailure::Output
    } else {
        crate::video::engine::state::AudioLaneFailure::Decode
    }
}

fn publish_audio_lane_end(
    clock: &AvClock,
    events: &crate::video::EngineEventSender,
    has_video: bool,
    cancel: &AtomicBool,
) {
    // Only the demux calls this, including while retaining a back-pressured video message.
    if cancel.load(Ordering::Acquire) {
        return;
    }
    if clock.audio_output_request.get().is_some_and(|r| {
        matches!(
            r.state(),
            super::audio_device::OutputState::Closed
                | super::audio_device::OutputState::NoAudio(
                    super::audio_device::OutputFailure::NoTrack
                )
        )
    }) {
        return;
    }
    if let Some(selection) = clock.audio_track_selection.get() {
        selection.close_lane();
    }
    if clock.audio_lane_lost() {
        return;
    }
    let current_pts = clock.now_secs();
    clock.mark_audio_lane_lost();
    clock.set_fallback_anchor(current_pts);
    clock.reset_audio_bookkeeping_only();
    if !has_video {
        send_audio_only_lane_failed(output_failure_kind(clock), cancel, events);
        return;
    }
    if let Some(request) = clock.audio_output_request.get() {
        let mut pending = request.audio_inactive.lock().unwrap();
        *pending = Some(crate::video::engine::EngineEvent::Audio(
            crate::video::engine::state::AudioEvent::AudioInactive,
        ));
        retry_audio_inactive(&mut pending, events);
    }
}

fn initial_lane_rate(
    state: super::audio_device::OutputState,
    fallback: u32,
    published: impl FnOnce() -> Option<u32>,
    cancelled: bool,
) -> Option<u32> {
    use super::audio_device::OutputState;
    if cancelled || matches!(state, OutputState::Closed) {
        return None;
    }
    Some(match state {
        OutputState::Ready { sample_rate, .. } => sample_rate,
        _ => published().unwrap_or(fallback),
    })
}

fn observe_output_lane_end(clock: &AvClock, cancel: &AtomicBool) -> bool {
    if cancel.load(Ordering::Acquire) {
        return false;
    }
    let Some(request) = clock.audio_output_request.get() else {
        return false;
    };
    let lost = match request.state() {
        super::audio_device::OutputState::Lost(_) => true,
        super::audio_device::OutputState::NoAudio(reason) => {
            reason != super::audio_device::OutputFailure::NoTrack
        }
        _ => false,
    };
    if !lost {
        return false;
    }
    retry_audio_inactive(
        &mut request.audio_inactive.lock().unwrap(),
        request.event_sender(),
    );
    if let Some(has_video) = request.has_video.get() {
        publish_audio_lane_end(clock, request.event_sender(), *has_video, cancel);
    }
    true
}

struct AudioWorkerExitGuard(Arc<AvClock>);

impl Drop for AudioWorkerExitGuard {
    fn drop(&mut self) {
        if let Some(request) = self.0.audio_output_request.get() {
            request.lost(super::audio_device::OutputFailure::DecodeEnded);
        }
        self.0.note_audio_worker_exit();
    }
}

fn video_packet_msg(
    packet: ffmpeg_the_third::Packet,
    serial: &DemuxSerial,
    clock: &AvClock,
) -> VideoPacketMsg {
    VideoPacketMsg::Packet {
        serial: serial.packet_serial(clock),
        packet,
    }
}

fn audio_packet_msg(
    packet: ffmpeg_the_third::Packet,
    serial: &DemuxSerial,
    clock: &AvClock,
) -> AudioPacketMsg {
    AudioPacketMsg::Packet {
        serial: serial.packet_serial(clock),
        packet,
    }
}

fn packet_matches_seek(serial: u64, decoder_serial: u64, clock: &AvClock) -> bool {
    serial == decoder_serial && serial == clock.current_seek_serial()
}

impl DemuxSerial {
    fn packet_serial(&self, clock: &AvClock) -> u64 {
        debug_assert!(self.0 <= clock.current_seek_serial());
        self.0
    }

    fn send_seek_flushes(
        &mut self,
        serial: u64,
        video: Option<(&Sender<VideoControlMsg>, VideoControlMsg)>,
        audio: Option<(&Sender<AudioControlMsg>, AudioControlMsg)>,
        cancel: &AtomicBool,
        force_audio_disconnect: bool,
        diagnostics: (&AvClock, &AtomicU8),
    ) -> SeekFlushResult {
        let has_video = video.is_some();
        if let Some((tx, msg)) = video {
            if !send_demux_msg_cancel_aware(
                tx,
                msg,
                cancel,
                "video",
                "flush",
                VIDEO_CONTROL_QUEUE_CAP,
                diagnostics.0,
                diagnostics.1,
            ) {
                return SeekFlushResult::Terminated;
            }
        }
        if let Some((tx, msg)) = audio {
            if force_audio_disconnect
                || !send_demux_msg_cancel_aware(
                    tx,
                    msg,
                    cancel,
                    "audio",
                    "flush",
                    AUDIO_CONTROL_QUEUE_CAP,
                    diagnostics.0,
                    diagnostics.1,
                )
            {
                if cancel.load(Ordering::Acquire) {
                    return SeekFlushResult::Terminated;
                }
                if has_video {
                    self.0 = serial;
                }
                return SeekFlushResult::AudioLost;
            }
        }
        // This is independent of seek success and of SeekCompleted delivery.
        self.0 = serial;
        SeekFlushResult::Accepted
    }
}

enum AudioDecodeInput {
    Control(AudioControlMsg),
    Packet(AudioPacketMsg),
}

fn recv_audio_decode_input_with_output(
    audio_ctl_rx: &Receiver<AudioControlMsg>,
    audio_pkt_rx: &Receiver<AudioPacketMsg>,
    clock: &AvClock,
    held: &mut Option<AudioPacketMsg>,
) -> Option<AudioDecodeInput> {
    let end = clock
        .audio_output_request
        .get()
        .map(|r| r.lane_end())
        .unwrap_or_else(crossbeam_channel::never);
    recv_audio_decode_input_inner(
        audio_ctl_rx,
        audio_pkt_rx,
        &end,
        held,
        #[cfg(test)]
        || {},
    )
}

fn recv_audio_decode_input_inner(
    audio_ctl_rx: &Receiver<AudioControlMsg>,
    audio_pkt_rx: &Receiver<AudioPacketMsg>,
    end: &Receiver<()>,
    held: &mut Option<AudioPacketMsg>,
    #[cfg(test)] after_packet: impl FnOnce(),
) -> Option<AudioDecodeInput> {
    // The output lane ending has the same priority as in the blocking select.
    if !matches!(end.try_recv(), Err(TryRecvError::Empty)) {
        return None;
    }
    match audio_ctl_rx.try_recv() {
        Ok(msg) => return Some(AudioDecodeInput::Control(msg)),
        Err(TryRecvError::Empty) => {}
        // A packet already removed from its channel still belongs to this worker.
        Err(TryRecvError::Disconnected) => return held.take().map(AudioDecodeInput::Packet),
    }

    if let Some(packet) = held.take() {
        return Some(AudioDecodeInput::Packet(packet));
    }

    crossbeam_channel::select_biased! {
        recv(end) -> _ => None,
        recv(audio_ctl_rx) -> msg => msg.ok().map(AudioDecodeInput::Control),
        recv(audio_pkt_rx) -> msg => {
            let packet = msg.ok()?;
            #[cfg(test)]
            after_packet();
            // select_biased checks the channels separately. Demux sends Flush
            // before packets/Eof of that generation, so recheck control after
            // receiving the packet and hold it while pending Flushes run.
            match audio_ctl_rx.try_recv() {
                Ok(control) => {
                    *held = Some(packet);
                    Some(AudioDecodeInput::Control(control))
                }
                Err(_) => Some(AudioDecodeInput::Packet(packet)),
            }
        },
    }
}

#[cfg(test)]
fn recv_audio_decode_input(
    audio_ctl_rx: &Receiver<AudioControlMsg>,
    audio_pkt_rx: &Receiver<AudioPacketMsg>,
    held: &mut Option<AudioPacketMsg>,
) -> Option<AudioDecodeInput> {
    recv_audio_decode_input_inner(
        audio_ctl_rx,
        audio_pkt_rx,
        &crossbeam_channel::never(),
        held,
        || {},
    )
}

/// 1 動画フレーム。CPU readback (旧経路) と GPU 共有テクスチャ (新経路) の二択。
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub data: VideoFrameData,
    /// Sample aspect ratio (= pixel aspect ratio)。1/1 = 正方ピクセル。
    /// アナモフィック動画 (NTSC DVD 等で SAR=97/80 など) で native presenter が
    /// 表示比を補正するために使う。`VideoInfo` 経由の display geometry command と違い、
    /// フレームに同梱して presenter thread へ直接届けることで、ソース切替直後の
    /// 最初のフレームが旧動画の SAR で描かれるのを防ぐ。
    pub sar_num: u32,
    pub sar_den: u32,
    /// Container display matrix normalized to a quarter-turn/reflection value.
    /// Kept on each frame so fast-swap presents the first new-source frame with
    /// matching geometry before the slower `VideoInfo` command path completes.
    pub orientation: VideoOrientation,
    /// 提示時刻 (秒)。AvClock との比較に使う。
    pub pts_secs: f64,
    /// シーク世代。これが現行の AvClock seek_serial と異なれば UI は捨てる。
    pub seek_serial: u64,
}

/// 動画フレームのピクセルデータ。
pub enum VideoFrameData {
    /// CPU 上の RGBA8 (CPU 経路: SW デコード or HW + av_hwframe_transfer_data + swscale)。
    /// `Vec<u8>` は `width * height * 4` バイト。
    Cpu(Vec<u8>),
    /// GPU 上の D3D11 NT 共有テクスチャ (GPU 経路: HW + VideoProcessorBlt → RGBA shared)。
    /// native presenter (`crate::video::native_presenter`) が `OpenSharedResource1` で
    /// 受け取り、自分の D3D11 swap chain backbuffer に Copy/Blit して present する。
    /// `D3d11Frame::Drop` は slot の使用権を返し、フレーム所有の HANDLE だけを close する。
    #[cfg(windows)]
    Gpu(crate::video::gpu_renderer::D3d11Frame),
}

impl VideoFrameData {
    /// 旧来の CPU bgra アクセス互換 (call sites の段階的移行用)。
    /// GPU フレームでは `None` を返す。
    #[allow(dead_code)]
    pub fn cpu_bgra(&self) -> Option<&[u8]> {
        match self {
            Self::Cpu(b) => Some(b.as_slice()),
            #[cfg(windows)]
            Self::Gpu(_) => None,
        }
    }
}

/// 1 音声フレーム (interleaved stereo f32、48kHz)。
pub struct AudioFrame {
    pub samples: Vec<f32>,
    pub pts_secs: f64,
    pub seek_serial: u64,
    /// The setup that decoded this frame; S3 uses it for per-track Norm gain.
    pub stream_index: usize,
    /// このフレーム分の元音声の再生時間 (source timeline 秒)。
    pub duration_secs: f64,
    /// decoder→pump 間の tx queue 会計に使う wall 秒。enqueue 時の playback speed で
    /// 固定し、pump 受信時も同じ値を減算する。
    pub queued_wall_secs: f64,
    /// `queued_wall_secs` を加算した時点の会計世代。速度変更で世代が進んだ後の
    /// 旧 frame は音声としては使うが、tx queue 会計からは除外する。
    pub audio_tx_accounting_epoch: u64,
    /// この `seek_serial` におけるユーザー要求 seek 位置 (秒)。
    ///
    /// **背景 (Codex P1 修正、2026-05-01)**: pump 側で BufferReady の audio_anchor を
    /// target ベースで報告するため、demux Flush 経由で受け取った target 値を audio
    /// decode thread が **同じ seek_serial の全 frame に焼き付けて** 伝搬する
    /// (= 1-shot ではなく persistent: pump がどのタイミングで frame を観測しても
    /// target を取り出せる)。
    ///
    /// audio は target まで trim するため `pts_secs` ≈ target で frame が emit される。
    /// それでも `audible_pts.max(target)` の
    /// max 演算は安全側として保持している (= PDC > 0 の場合 audible_pts < target が
    /// 発生しうる、初期 open の audio anchor 等のケース)。
    ///
    /// 値の意味:
    /// - `Some(target)`: seek が走った世代の frame。pump は BufferReady pts の下限として
    ///   max 演算する (= audible_pts.max(target))。
    /// - `None`: 非 seek flush (= 失敗 or 初期 open)。pump は audible_pts を素朴に使う。
    pub seek_target_secs: Option<f64>,
}

/// 動画再生中に decoder/presenter スレッドから UI へ伝える動的状態 (右パネル
/// 表示用)。`VideoPlayer::open` で 1 度生成し、decoder thread (deinterlace 状態) と
/// present thread (per-frame プレゼン経路) で書き込み、UI が Acquire load する。
///
/// fast-swap 時は同じ Arc が `SwitchSourcePayload` に乗って引き継がれる。
#[derive(Default, Debug)]
pub struct VideoDynamicState {
    /// 直近フレームのプレゼン経路。
    /// `PRESENT_PATH_PENDING` (0) / `PRESENT_PATH_GPU` (1) / `PRESENT_PATH_CPU` (2)。
    pub present_path: AtomicU8,
    /// デインターレース状態。
    /// `DEINT_STATUS_PENDING` (0) / `DEINT_STATUS_INACTIVE` (1) /
    /// `DEINT_STATUS_ACTIVE` (2) / `DEINT_STATUS_FAILED` (3)。
    pub deinterlace_status: AtomicU8,
    /// インターレース検出 (`stream_interlaced || frame_interlaced`)。一度 true に
    /// なったら再生中ずっと latched (= プログレッシブ素材内に少数 interlaced
    /// フレームが混ざるケースの表示安定化)。
    pub interlace_detected: AtomicBool,
    #[cfg(test)]
    nonref_skip_disabled_for_test: AtomicBool,
    #[cfg(test)]
    nonref_skip_requested_for_test: std::sync::atomic::AtomicU64,
    #[cfg(test)]
    nonref_decoded_frames_for_test: std::sync::atomic::AtomicU64,
}

pub const PRESENT_PATH_PENDING: u8 = 0;
pub const PRESENT_PATH_GPU: u8 = 1;
pub const PRESENT_PATH_CPU: u8 = 2;

pub const DEINT_STATUS_PENDING: u8 = 0;
pub const DEINT_STATUS_INACTIVE: u8 = 1;
pub const DEINT_STATUS_ACTIVE: u8 = 2;
pub const DEINT_STATUS_FAILED: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentPathSnapshot {
    Pending,
    Gpu,
    Cpu,
}

impl PresentPathSnapshot {
    pub fn from_atomic(v: u8) -> Self {
        match v {
            PRESENT_PATH_GPU => Self::Gpu,
            PRESENT_PATH_CPU => Self::Cpu,
            _ => Self::Pending,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeinterlaceStatusSnapshot {
    Pending,
    Inactive,
    Active,
    Failed,
}

impl DeinterlaceStatusSnapshot {
    pub fn from_atomic(v: u8) -> Self {
        match v {
            DEINT_STATUS_INACTIVE => Self::Inactive,
            DEINT_STATUS_ACTIVE => Self::Active,
            DEINT_STATUS_FAILED => Self::Failed,
            _ => Self::Pending,
        }
    }
}

/// Open 時に demux が列挙した、decoder のある音声 stream。
#[derive(Clone, Debug, PartialEq)]
pub struct AudioTrackInfo {
    /// AVStream index。選択と packet routing の key。
    pub stream_index: usize,
    /// 音声 stream 中の 1 始まりの順番 (再生不可の stream も数える)。
    pub ordinal: usize,
    /// metadata の language。未指定、空、und は None。
    pub language: Option<String>,
    /// metadata の title。handler_name 等からは推測しない。
    pub title: Option<String>,
    /// decoder 名ではなく codec 名。
    pub codec: String,
    /// codecpar の値。0 は未知として None。
    pub channels: Option<u32>,
    pub sample_rate: Option<u32>,
    /// AV_DISPOSITION_DEFAULT が立っているか。
    pub disposition_default: bool,
    /// Media seconds from this stream's timestamps and stream metadata only.
    pub start_secs: Option<f64>,
    pub end_secs: Option<f64>,
}

/// デコード開始時に分かる動画情報。UI の HUD で利用。
#[derive(Clone, Debug)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub duration_secs: f64,
    /// Effective origin; diagnostics and legacy resume migration only.
    pub timeline_origin_secs: f64,
    /// Stream codec id name (h264 / hevc / av1 / vp9 ...).
    pub video_codec: String,
    /// FFmpeg decoder selected by avcodec_find_decoder/open_as.
    pub video_decoder: String,
    /// Whether the selected/default decoder advertises D3D11VA output.
    pub d3d11va_supported: bool,
    /// Compact debug summary of the decoder's D3D11VA-capable HW configs.
    pub d3d11va_config: String,
    pub audio_codec: Option<String>,
    /// 音声ストリーム単体の平均ビットレート (bps)。`AVCodecParameters::bit_rate` を流す。
    /// 0 のときは未知 (Opus / FLAC や VBR 設定でコンテナに記録されていないケース)。
    pub audio_bit_rate_bps: i64,
    pub has_audio: bool,
    /// decoder が見つかる音声 stream のみを stream 順に列挙。
    pub audio_tracks: Vec<AudioTrackInfo>,
    /// 常に best(Audio) の stream index。開けたかどうかとは独立。
    pub default_audio_stream_index: Option<usize>,
    /// demux が open 時に実際に開いた stream。音声出力 device の成否とは独立。
    pub opened_audio_stream_index: Option<usize>,
    /// 保存済みトラックの open 失敗。音声出力 device の成否とは独立して UI へ渡す。
    pub open_notice: Option<crate::video::audio_track_selection::AudioTrackOpenNotice>,
    /// timed playable video stream を持つか。audio-only ファイル (映像トラック無し /
    /// 添付画像 = cover art のみ) では false。false のとき width/height/avg_fps は 0、
    /// video_codec/video_decoder は "none"。engine 側の readiness gate
    /// (`ReadinessLatch::is_ready`) と、UI の映像有無判定に使う。
    pub has_video: bool,
    /// HW デコードが実際に有効化されたか (sw / hw_d3d11va)。
    pub hw_decode_active: bool,
    /// GPU 経路 (D3D11 video processor blit) が利用可能か (環境としての能力)。
    /// 第 1 フレーム到着時に確定。`false` の間は CPU readback 経路。
    /// **per-frame の実プレゼン経路は `dynamic.present_path` を参照**。
    pub gpu_path_active: bool,
    /// decoder/presenter スレッドと共有する動的状態。
    pub dynamic: Arc<VideoDynamicState>,
    /// 動画ファイルに埋め込まれた標準メタデータ (Phase 5.4)。
    /// FFmpeg avformat が解釈できる形式 (Matroska tags / MP4 udta / ffmetadata) を
    /// 想定。値が無いキーは None。
    pub title: Option<String>,
    pub album: Option<String>,
    pub artist: Option<String>,
    /// Raw bounded lyric candidate, read on the decode worker.
    pub lyrics_embedded: Option<String>,
    /// Original webpage URL embedded by external tools (`PURL`,
    /// `webpage_url`, etc.). Only HTTP(S) URLs are surfaced to the UI.
    pub original_url: Option<String>,
    pub description: Option<String>,
    /// 平均フレームレート (Phase 5.4 の右パネル表示用)。
    pub avg_fps: f64,
    /// streaming encoder の CFR time base に使う、decoder が選択した正確な rate。
    /// audio-only では 0/0。
    pub fps_num: u32,
    pub fps_den: u32,
    /// 平均ビットレート (bps、Phase 6 の上ホバーバー表示用)。0 のときは未知。
    /// `AVFormatContext.bit_rate` をそのまま流す。
    pub bit_rate_bps: i64,
    /// 埋め込みチャプター (Phase 5.4)。`AVChapter*` 配列を時間秒単位で 1 度だけ
    /// 抽出して保持する。空配列ならチャプターは無し。
    pub chapters: Vec<Chapter>,
    /// Sample aspect ratio (= pixel aspect ratio)。アナモフィック動画で
    /// `width × height` の raw pixel サイズと表示サイズが異なる場合に
    /// `display_w = width * sar_num / sar_den` で補正する。
    /// 未指定 / 不正値は (1, 1) に正規化する。
    pub sar_num: u32,
    pub sar_den: u32,
    /// Container display matrix normalized to 0/90/180/270 plus reflection.
    pub orientation: VideoOrientation,
    /// Selected stream's normalized spherical projection metadata, if present.
    pub spherical_mapping: Option<VideoSphericalMapping>,
    /// Selected stream's stereo layout. Undeclared streams normalize to mono.
    pub stereo_layout: VideoStereoLayout,
}

/// 埋め込みチャプター 1 件分。`AVChapter` の `start`/`end` を `time_base` で秒に
/// 変換済の値を持つ。
#[derive(Clone, Debug)]
pub struct Chapter {
    pub start_secs: f64,
    pub end_secs: f64,
    pub title: Option<String>,
}

/// チャプター列から、ループ境界として使う「区間の開始秒」を **正規化済み Vec** で返す。
/// finite + nonneg + sort + dedup (1us 単位)。`start_at` / `first_boundary_after` は
/// この正規化を前提に動く。
pub fn boundary_starts_from_chapters(chapters: &[Chapter]) -> Vec<f64> {
    let mut v: Vec<f64> = chapters
        .iter()
        .map(|c| c.start_secs)
        .filter(|s| s.is_finite() && *s >= 0.0)
        .collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v.dedup_by(|a, b| (*a - *b).abs() < 1.0e-6);
    v
}

#[cfg(test)]
mod chapter_tests {
    use super::*;

    #[test]
    fn boundary_starts_filters_nan_and_negative() {
        let chs = vec![
            Chapter {
                start_secs: f64::NAN,
                end_secs: 1.0,
                title: None,
            },
            Chapter {
                start_secs: -1.0,
                end_secs: 2.0,
                title: None,
            },
            Chapter {
                start_secs: 5.0,
                end_secs: 10.0,
                title: None,
            },
        ];
        assert_eq!(boundary_starts_from_chapters(&chs), vec![5.0]);
    }

    #[test]
    fn boundary_starts_sorts_and_dedups() {
        let chs = vec![
            Chapter {
                start_secs: 10.0,
                end_secs: 20.0,
                title: None,
            },
            Chapter {
                start_secs: 5.0,
                end_secs: 10.0,
                title: None,
            },
            Chapter {
                start_secs: 5.0,
                end_secs: 10.0,
                title: None,
            }, // dup
        ];
        assert_eq!(boundary_starts_from_chapters(&chs), vec![5.0, 10.0]);
    }

    #[test]
    fn boundary_starts_handles_empty() {
        assert_eq!(boundary_starts_from_chapters(&[]), Vec::<f64>::new());
    }
}

pub struct DecodeHandles {
    /// 動画フレーム受信。容量 4 (UI 1 フレーム/リフレッシュで十分)。
    pub video_rx: crossbeam_channel::Receiver<VideoFrame>,
    /// 音声フレーム受信。容量 32 (~1 秒分のバッファ余地)。
    pub audio_rx: crossbeam_channel::Receiver<AudioFrame>,
    /// 動画情報の単発通知 (open 完了時)。
    pub info_rx: crossbeam_channel::Receiver<Result<VideoInfo, String>>,
    /// Present only when demux opened an audio decoder. The player discards it
    /// if the output device could not be started.
    pub(crate) audio_track_selection_rx:
        crossbeam_channel::Receiver<Arc<crate::video::audio_track_selection::AudioTrackSelection>>,
    /// 動画オープン (avformat_open_input + find_stream_info) の進捗。UI スレッドが
    /// `tick` で読んで HUD に「メタデータ読込中... N MB / Y MB」を表示する。
    /// 共有 Arc なので VideoPlayer が clone を保持して使う。
    pub prep_progress: Arc<crate::video::avio_progress::PreparingProgress>,
    /// mIV Remote streaming session が decoder-output tap を着脱する制御口。
    pub(crate) video_tap: VideoTapController,
}

/// デコーダワーカーを起動する。ファイルオープン (`avformat_open_input`) も worker
/// thread 内で行うので、UI スレッドはこの関数を呼ぶだけで即座に返る。
///
/// `target_audio_sample_rate` は音声出力デバイスのサンプルレート (cpal 側で決定)。
/// 通常 48000。
///
/// `hw_decode` が true なら D3D11VA HW デコードを試行する。D3D11VA config を持たない
/// codec は通常の SW 経路を使う。D3D11VA config がある decoder ではまず HW で開き、
/// HW device 初期化 / decoder open 失敗は失敗扱いにする。例外として、最初のフレーム前の
/// `get_format` で D3D11 が候補に出なかった場合だけ、FFmpeg がそのストリームを HW 非対応と
/// 判定したものとして SW で 1 回開き直す。D3D11 が候補に出た後の runtime HW 失敗は、
/// 従来通りフォールバックせず失敗扱いにする。
/// `engine_state` は `EngineActor::published_state_handle()` で取得した
/// `Arc<AtomicU8>` (Phase 3d)。pacing loop で `state == Playing` のときだけ
/// audio_buf escape を有効化する。
/// `engine_event_tx` (Phase 3e) は decoder thread から SeekCompleted を engine に
/// 通知するために使う。これがないと runtime seek 後 engine が永久 Seeking 状態に
/// 張り付き、pacing escape も解除されない。
pub(crate) fn spawn(
    path: PathBuf,
    clock: Arc<AvClock>,
    cancel: Arc<AtomicBool>,
    target_audio_sample_rate: u32,
    hw_decode: bool,
    deinterlace: crate::settings::VideoDeinterlaceMode,
    #[cfg(windows)] gpu_video_device: Option<
        std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    >,
    engine_state: Arc<std::sync::atomic::AtomicU8>,
    engine_event_tx: crate::video::EngineEventSender,
    skipped_frame_count: Arc<std::sync::atomic::AtomicU64>,
    dynamic: Arc<VideoDynamicState>,
) -> DecodeHandles {
    spawn_with_initial_audio_track(
        path,
        clock,
        cancel,
        target_audio_sample_rate,
        hw_decode,
        Arc::new(super::DeinterlaceControl::new(deinterlace)),
        #[cfg(windows)]
        gpu_video_device,
        engine_state,
        engine_event_tx,
        skipped_frame_count,
        dynamic,
        None,
    )
}

pub(crate) fn spawn_with_initial_audio_track(
    path: PathBuf,
    clock: Arc<AvClock>,
    cancel: Arc<AtomicBool>,
    target_audio_sample_rate: u32,
    hw_decode: bool,
    deinterlace_control: Arc<super::DeinterlaceControl>,
    #[cfg(windows)] gpu_video_device: Option<
        std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    >,
    engine_state: Arc<std::sync::atomic::AtomicU8>,
    engine_event_tx: crate::video::EngineEventSender,
    skipped_frame_count: Arc<std::sync::atomic::AtomicU64>,
    dynamic: Arc<VideoDynamicState>,
    initial_audio_track: Option<crate::video::SavedAudioTrackChoice>,
) -> DecodeHandles {
    // 60fps 1080p で 8 フレーム = 約 130ms のバッファ。decoder pacing の閾値
    // (100ms) と組み合わせて「pacing 直前に 1-2 フレーム余裕がある」状態を
    // 維持し、vsync 1 周期で取り損ねた分を次周期に displayable な状態で
    // 取れるようにする。bounded(4) では 60fps で常に Full → drop に陥る。
    // Phase 8.J: 8 → 24 に増やす。
    // - GPU 経路: 1 frame = HANDLE+メタのみ、メモリコスト無視
    // - CPU 経路: 1080p RGBA × 24 = 192MB (= 許容範囲)
    // 2026-05-15 (Codex 助言): 旧 cap=24 → 8 に縮小。24 だと presenter 側
    // `source.queue` (旧 cap なし) と合わせて最大 47 frame 分の `OUTPUT_RING_SIZE`
    // slot を占有し、共有 pool (= 16) を超えて pool exhausted → CPU readback
    // fallback → adapter memory 悪化 → wgpu OOM の連鎖を生んでいた。8 にすることで
    // 30fps で約 270ms 分の buffer。micro-burst stall は保持 (= presenter 側 queue が
    // 別途吸収する)、大きな stall は frame drop で潔く諦める方向に倒す。
    let (video_tx, video_rx) = bounded::<VideoFrame>(8);
    let (audio_tx, audio_rx) = bounded::<AudioFrame>(32);
    let (info_tx, info_rx) = bounded::<Result<VideoInfo, String>>(1);
    let (audio_track_selection_tx, audio_track_selection_rx) = bounded(1);
    let (video_tap, video_tap_producer) = video_tap_channel();

    // 動画 open 進捗 atomic 群。worker spawn 前に Arc を作っておき、worker thread に
    // clone を渡しつつ DecodeHandles 経由で UI にも一本同じ Arc を返す (Codex の指摘
    // するとおり drop シーケンス順は問題にならない: UI が clone を保持していれば
    // worker が終わっても Arc は生きる)。
    let prep_progress = crate::video::avio_progress::PreparingProgress::new();
    let prep_progress_for_worker = Arc::clone(&prep_progress);

    std::thread::Builder::new()
        .name("video-demux".into())
        .spawn(move || {
            // run_decoder の panic を thread 境界で捕捉する。捕捉しないと
            // デコーダースレッドが無言で死に、`info_tx` に Ok/Err どちらも
            // 送られず engine が Loading のまま永久固着する (= フルスクリーンに
            // 「デコード開始中」が出たまま固まる。2026-05-14 の mono WMV 不具合)。
            // panic.log / mimageviewer.log への記録は panic フックが行うので、
            // ここでは engine/UI を救出するためのエラー通知だけ行う。
            let info_tx_for_panic = info_tx.clone();
            let engine_event_tx_for_panic = engine_event_tx.clone();
            let clock_for_panic = Arc::clone(&clock);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_decoder(
                    path,
                    clock,
                    cancel,
                    target_audio_sample_rate,
                    hw_decode,
                    deinterlace_control,
                    #[cfg(windows)]
                    gpu_video_device,
                    engine_state,
                    engine_event_tx,
                    video_tx,
                    video_tap_producer,
                    audio_tx,
                    info_tx,
                    audio_track_selection_tx,
                    skipped_frame_count,
                    dynamic,
                    prep_progress_for_worker,
                    initial_audio_track,
                );
            }));
            // Early input errors and panic can return before begin(). Do not leave
            // the pump waiting for a request that this demux will never start.
            if let Some(request) = clock_for_panic.audio_output_request.get() {
                request.fail_initial(super::audio_device::OutputFailure::DecodeEnded);
            }
            if outcome.is_err() {
                // info 未送信 (= 再生開始前の panic) なら Err を流して open path を
                // エラー表示に倒す (info_rx の Err 経路 = VideoPlayer.error)。
                // info 送信済みで bounded(1) が埋まっている場合 try_send は失敗するが、
                // そのケースは既に再生が始まっているので下の Failed event 側で拾う。
                if info_tx_for_panic
                    .try_send(Err("動画の再生中に内部エラーが発生しました".to_string()))
                    .is_ok()
                {
                    engine_event_tx_for_panic.wake_ui();
                }
                // 再生開始後の panic 用: engine を Loading/Playing から Idle へ戻す。
                let _ =
                    engine_event_tx_for_panic.try_send(crate::video::engine::EngineEvent::Decoder(
                        crate::video::engine::state::DecoderEvent::Failed {
                            reason: "decoder thread panicked".to_string(),
                        },
                    ));
                // info 送信後の panic では actor の Failed ハンドラが engine を Idle に
                // 戻すだけでエラーを surface しない。UI の唯一の in-flight 失敗経路
                // (mod.rs: `if self.clock.decode_failed()`) を発火させ、無言フリーズ
                // ではなくエラー表示に倒す (v1.0.0 安定性レビュー P3-2)。
                clock_for_panic.set_decode_failed(true);
                engine_event_tx_for_panic.wake_ui();
            }
        })
        .expect("spawn video-decode thread");

    DecodeHandles {
        video_rx,
        audio_rx,
        info_rx,
        audio_track_selection_rx,
        prep_progress,
        video_tap,
    }
}

fn send_video_info(
    info_tx: &Sender<Result<VideoInfo, String>>,
    engine_event_tx: &crate::video::EngineEventSender,
    result: Result<VideoInfo, String>,
) {
    if info_tx.send(result).is_ok() {
        engine_event_tx.wake_ui();
    }
}

/// Input の stream metadata だけを読む。音声 setup / 出力 device には触れない。
#[cfg(test)]
fn enumerate_audio_tracks(input: &ffmpeg_the_third::format::context::Input) -> Vec<AudioTrackInfo> {
    enumerate_audio_tracks_with_timeline(input, MediaTimeline::from_input(input))
}

pub(crate) fn enumerate_audio_tracks_with_timeline(
    input: &ffmpeg_the_third::format::context::Input,
    timeline: MediaTimeline,
) -> Vec<AudioTrackInfo> {
    use ffmpeg_the_third::codec::decoder;
    enumerate_audio_tracks_with_decoder_and_timeline(
        input,
        |codec_id| decoder::find(codec_id).is_some(),
        timeline,
    )
}

#[cfg(test)]
fn enumerate_audio_tracks_with_decoder(
    input: &ffmpeg_the_third::format::context::Input,
    decoder_available: impl Fn(ffmpeg_the_third::codec::Id) -> bool,
) -> Vec<AudioTrackInfo> {
    enumerate_audio_tracks_with_decoder_and_timeline(
        input,
        decoder_available,
        MediaTimeline::from_input(input),
    )
}

fn enumerate_audio_tracks_with_decoder_and_timeline(
    input: &ffmpeg_the_third::format::context::Input,
    decoder_available: impl Fn(ffmpeg_the_third::codec::Id) -> bool,
    timeline: MediaTimeline,
) -> Vec<AudioTrackInfo> {
    use ffmpeg_the_third::format::stream::Disposition;
    use ffmpeg_the_third::media::Type as MediaType;

    let file_text = crate::media_tag_text::FileTagText::from_input(input);
    let mut audio_ordinal = 0;
    input
        .streams()
        .filter_map(|stream| {
            let params = stream.parameters();
            if params.medium() != MediaType::Audio {
                return None;
            }
            audio_ordinal += 1;
            let codec_id = params.id();
            if !decoder_available(codec_id) {
                return None;
            }
            let metadata = stream.metadata();
            let metadata = file_text.dict(&metadata);
            let language = metadata
                .get("language")
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty() && !value.eq_ignore_ascii_case("und"))
                .map(str::to_owned);
            let title = metadata
                .get("title")
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
            let raw_start = stream.start_time();
            let time_base = stream.time_base();
            let media_start = (raw_start != ffmpeg_the_third::ffi::AV_NOPTS_VALUE
                && time_base.numerator() > 0
                && time_base.denominator() > 0)
                .then(|| {
                    timeline.raw_to_media_secs(
                        raw_start as f64 * f64::from(stream.time_base().numerator())
                            / f64::from(stream.time_base().denominator()),
                    )
                });
            let start_secs = media_start.and_then(valid_stream_secs);
            let stream_duration =
                stream_timestamp_secs(stream.duration(), stream.time_base(), false);
            let end_secs = if let Some(duration) = stream_duration {
                let origin = if raw_start == ffmpeg_the_third::ffi::AV_NOPTS_VALUE {
                    Some(timeline.raw_to_media_secs(0.0))
                } else {
                    // An actual negative preroll start can still have a known,
                    // nonnegative end. Validate the two absolute bounds separately.
                    media_start
                };
                origin.and_then(|start| valid_stream_secs(start + duration))
            } else if raw_start == 0 || raw_start == ffmpeg_the_third::ffi::AV_NOPTS_VALUE {
                metadata
                    .get("DURATION")
                    .as_deref()
                    .and_then(parse_stream_duration_tag)
            } else {
                None
            };
            Some(AudioTrackInfo {
                stream_index: stream.index(),
                ordinal: audio_ordinal,
                language,
                title,
                codec: codec_id.name().to_owned(),
                channels: Some(params.ch_layout().channels()).filter(|&value| value != 0),
                sample_rate: Some(params.sample_rate()).filter(|&value| value != 0),
                disposition_default: stream.disposition().contains(Disposition::DEFAULT),
                start_secs,
                end_secs,
            })
        })
        .collect()
}

#[test]
fn tag_text_1370_stream_title_and_embedded_text() {
    let (_dir, input) = crate::media_tag_text::tests::raw_metadata_input();
    let tracks = enumerate_audio_tracks_with_decoder(&input, |_| true);
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].title.as_deref(), Some("夜空のテスト"));
    assert_eq!(tracks[0].language.as_deref(), Some("jpn"));
    assert_eq!(tracks[0].end_secs, Some(1.0));
    assert_eq!(
        read_embedded_lyrics(&input).as_deref(),
        Some("夜空のテスト")
    );
}

#[test]
fn tag_text_1370_sibling_stream_title_and_lyrics() {
    for chapter in [false, true] {
        let (_dir, input) = crate::media_tag_text::tests::sibling_input(chapter);
        let tracks = enumerate_audio_tracks_with_decoder(&input, |_| true);
        assert_eq!(tracks[0].title.as_deref(), Some("猫"));
        assert_eq!(read_embedded_lyrics(&input).as_deref(), Some("猫"));
    }
}

fn valid_stream_secs(value: f64) -> Option<f64> {
    (value.is_finite() && value >= 0.0).then_some(value)
}

fn stream_timestamp_secs(
    value: i64,
    time_base: ffmpeg_the_third::Rational,
    allow_zero: bool,
) -> Option<f64> {
    if value < 0
        || (!allow_zero && value == 0)
        || time_base.numerator() <= 0
        || time_base.denominator() <= 0
    {
        return None;
    }
    valid_stream_secs(value as f64 * time_base.numerator() as f64 / time_base.denominator() as f64)
}

/// Matroska's stream DURATION tag, accepted only for zero/unknown starts.
fn parse_stream_duration_tag(value: &str) -> Option<f64> {
    let mut parts = value.split(':');
    let hours = parts.next()?.parse::<u64>().ok()?;
    let minutes = parts.next()?.parse::<u32>().ok()?;
    let seconds = parts.next()?.parse::<f64>().ok()?;
    if parts.next().is_some() || minutes >= 60 || !(0.0..60.0).contains(&seconds) {
        return None;
    }
    valid_stream_secs(hours as f64 * 3600.0 + minutes as f64 * 60.0 + seconds)
}

/// 動画オープン (= prepare) フェーズ中だけ demux thread の CPU 優先度を
/// `THREAD_PRIORITY_ABOVE_NORMAL` に上げる RAII ガード。Drop で元の優先度に戻す。
///
/// 目的: indexer 等のバックグラウンドワーカーが HDD seek を握っているときに、
/// 動画オープンの moov atom 読み込みが OS スケジューラ上で割り込みやすくする。
/// `THREAD_PRIORITY_TIME_CRITICAL` まで上げると他タスク (UI 描画含む) が長く
/// 待たされる懸念があるので AboveNormal で十分。`audio.rs::boost_audio_pump_priority`
/// と同じ階梯。
#[cfg(windows)]
struct DemuxPriorityBoost {
    handle: windows::Win32::Foundation::HANDLE,
    prev: windows::Win32::System::Threading::THREAD_PRIORITY,
    restored: bool,
}

#[cfg(windows)]
impl DemuxPriorityBoost {
    fn begin() -> Option<Self> {
        use windows::Win32::System::Threading::{
            GetCurrentThread, GetThreadPriority, SetThreadPriority, THREAD_PRIORITY,
            THREAD_PRIORITY_ABOVE_NORMAL,
        };
        unsafe {
            let h = GetCurrentThread();
            // GetThreadPriority は失敗時に i32::MAX (= THREAD_PRIORITY_ERROR_RETURN) を
            // 返すが、windows crate には定数が無いので magic 値で比較する。
            // 失敗ケースでは prev に i32::MAX を持つことになり、Drop の
            // SetThreadPriority(_, i32::MAX) も無効値として失敗するが、副作用は
            // 「AboveNormal のまま残る」だけで致命的でない。
            let prev_raw = GetThreadPriority(h);
            if prev_raw == i32::MAX {
                crate::logger::log("[demux] GetThreadPriority failed; skipping boost");
                return None;
            }
            if SetThreadPriority(h, THREAD_PRIORITY_ABOVE_NORMAL).is_err() {
                crate::logger::log("[demux] SetThreadPriority(AboveNormal) failed");
                return None;
            }
            Some(Self {
                handle: h,
                prev: THREAD_PRIORITY(prev_raw),
                restored: false,
            })
        }
    }
}

#[cfg(windows)]
impl Drop for DemuxPriorityBoost {
    fn drop(&mut self) {
        if self.restored {
            return;
        }
        use windows::Win32::System::Threading::SetThreadPriority;
        unsafe {
            let _ = SetThreadPriority(self.handle, self.prev);
        }
        self.restored = true;
    }
}

/// audio-only 対応 (2026-07-02): `run_decoder` (demux thread) が video stream の
/// 有無を Option で扱うための束。映像トラックがあれば `Some`、audio-only ファイル
/// (映像トラック無し / 添付画像 = cover art のみ) では `None`。
///
/// `Some` の中身のうち `decoder` / `hw_format_probe` / `hw_device` / `params_owned` /
/// `codec_id` は video decode thread へ **move** される (= 通常運用では VideoSetup 自体は
/// drop されず destructure で消費される)。フィールド宣言順は `decoder` → `hw_format_probe`
/// → `hw_device` とし、万一 drop される経路でも `run_video_decode` と同じ安全な drop 順
/// (decoder を HW helper より先に落とす) を保つ。
struct VideoSetup {
    // ── video decode thread へ move する所有物 (drop 順のため先頭) ──
    decoder: ffmpeg_the_third::decoder::Video,
    hw_format_probe: Option<Arc<HwFormatProbeState>>,
    hw_device: Option<HwDevice>,
    params_owned: ffmpeg_the_third::codec::Parameters,
    codec_id: ffmpeg_the_third::codec::Id,
    // ── VideoInfo / perf / thread spawn / demux で参照する値 ──
    stream_idx: usize,
    tb_num_i32: i32,
    tb_den_i32: i32,
    fps_num: u32,
    fps_den: u32,
    sar_num: u32,
    sar_den: u32,
    orientation: VideoOrientation,
    spherical_mapping: Option<VideoSphericalMapping>,
    stereo_layout: VideoStereoLayout,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    avg_fps: f64,
    codec_name: String,
    decoder_name: String,
    /// `format!("{field_order:?}")` 済みの文字列 (log / perf 用。型依存を避ける)。
    field_order_debug: String,
    stream_interlaced: bool,
    hw_active_initially: bool,
    hw_probe: D3d11vaProbe,
}

/// Shared timed-video selection; cover art is never playback video.
pub(super) fn select_video_stream(
    input: &ffmpeg::format::context::Input,
) -> Option<ffmpeg::format::stream::Stream<'_>> {
    use ffmpeg::media::Type as MediaType;
    let is_real_video_stream = |s: &ffmpeg::format::stream::Stream| {
        s.parameters().medium() == MediaType::Video
            && !s
                .disposition()
                .contains(ffmpeg::format::stream::Disposition::ATTACHED_PIC)
    };
    input
        .streams()
        .best(MediaType::Video)
        .filter(&is_real_video_stream)
        .or_else(|| input.streams().find(&is_real_video_stream))
}

fn run_decoder(
    path: PathBuf,
    clock: Arc<AvClock>,
    cancel: Arc<AtomicBool>,
    target_audio_sample_rate: u32,
    hw_decode_requested: bool,
    deinterlace_control: Arc<super::DeinterlaceControl>,
    #[cfg(windows)] gpu_video_device: Option<
        std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    >,
    engine_state: Arc<std::sync::atomic::AtomicU8>,
    engine_event_tx: crate::video::EngineEventSender,
    video_tx: Sender<VideoFrame>,
    video_tap: VideoTapProducer,
    audio_tx: Sender<AudioFrame>,
    info_tx: Sender<Result<VideoInfo, String>>,
    audio_track_selection_tx: Sender<Arc<crate::video::audio_track_selection::AudioTrackSelection>>,
    skipped_frame_count: Arc<std::sync::atomic::AtomicU64>,
    dynamic: Arc<VideoDynamicState>,
    prep_progress: Arc<crate::video::avio_progress::PreparingProgress>,
    initial_audio_track: Option<crate::video::SavedAudioTrackChoice>,
) {
    use ffmpeg_the_third as ffmpeg;
    // Phase B: Pixel / ScaleContext / ScaleFlags / Video は run_video_decode に移管。
    // run_decoder = demux thread はもう video frame を直接触らない。
    use ffmpeg::media::Type as MediaType;

    // ── FFmpeg ライブラリ初期化 ──
    // 2026-05-12「動画を準備中…」遅延解析: `VideoPlayer::open done` (main thread の
    // 同期 setup 完了) から `[video-decode] first packet for serial=0` までの遅延が
    // p90=459ms / p99=3s / max=8.3s と bimodal。瞬時に動く動画と数秒待つ動画が
    // 混在する。原因は本 thread (= run_decoder = demux thread) の入口処理:
    // (a) `format::input` の container parse (moov atom 末尾だと全データ scan)
    // (b) `open_video_decoder_with_candidates` の HW (D3D11VA) attach
    // のどちらか。各ステップの elapsed を log すれば次回再現でピンポイントに犯人特定可能。
    let open_phase_t0 = std::time::Instant::now();
    let path_label = path.display().to_string();
    crate::logger::log(format!("[demux] run_decoder start: path={path_label}"));
    if let Err(e) = ffmpeg::init() {
        send_video_info(
            &info_tx,
            &engine_event_tx,
            Err(format!("ffmpeg::init failed: {e}")),
        );
        return;
    }
    crate::logger::log(format!(
        "[demux] ffmpeg::init done in {:.1}ms",
        open_phase_t0.elapsed().as_secs_f64() * 1000.0
    ));

    // ── ファイルを開く (custom AVIO 経由で進捗 atomic を更新) ──
    //
    // 2026-05-12 リファクタ: 旧 `ffmpeg::format::input` は avformat_open_input +
    // avformat_find_stream_info を一括で呼んでしまい、UI から進捗が見えなかった。
    // `input_with_progress` は同じ 2 段を内部で分けて呼び、callback 内で
    // `prep_progress.add_bytes(n)` / `set_phase(...)` を更新する。UI の draw_video_hud は
    // `phase` と `bytes_read` を見て「メタデータ読込中... NN MB」「ストリーム解析中...」
    // を切り替え表示する。
    prep_progress.set_phase(crate::video::avio_progress::prep_phase::OPENING);
    let format_input_t0 = std::time::Instant::now();
    // prepare フェーズ中だけ demux thread の CPU 優先度を AboveNormal に上げる。
    // Windows のスケジューラは CPU 優先度が高いスレッドの I/O 要求も優先キューに
    // 入れやすくなるため、indexer (= 通常優先度) と HDD seek を取り合うときに
    // 動画 read が割り込みやすくなる。RAII ガードで scope を抜けたら自動復元。
    let (mut input, timings) = {
        #[cfg(windows)]
        let _prep_priority = DemuxPriorityBoost::begin();
        match crate::video::avio_progress::input_with_progress(&path, Arc::clone(&prep_progress)) {
            Ok(v) => v,
            Err(e) => {
                send_video_info(&info_tx, &engine_event_tx, Err(format!("open input: {e}")));
                return;
            }
        }
    };
    crate::logger::log(format!(
        "[demux] avformat_open_input done in {:.1}ms (cumulative {:.1}ms)",
        timings.open_input_ms,
        open_phase_t0.elapsed().as_secs_f64() * 1000.0
    ));
    crate::logger::log(format!(
        "[demux] avformat_find_stream_info done in {:.1}ms (cumulative {:.1}ms, bytes_read={})",
        timings.find_stream_info_ms,
        open_phase_t0.elapsed().as_secs_f64() * 1000.0,
        prep_progress.bytes_read()
    ));
    // total を残しておく (旧フォーマットとの互換のため。後で grep / analyze script で活用可能)
    crate::logger::log(format!(
        "[demux] format::input done in {:.1}ms (cumulative {:.1}ms)",
        format_input_t0.elapsed().as_secs_f64() * 1000.0,
        open_phase_t0.elapsed().as_secs_f64() * 1000.0
    ));

    let timeline = MediaTimeline::from_input(&input);
    let audio_tracks = enumerate_audio_tracks_with_timeline(&input, timeline);

    // ── 動画ストリーム選択 (任意) ──
    //
    // audio-only 対応 (2026-07-02): 映像トラックが無ければ `None` (= 素の音声ファイル)。
    // 音声トラックもここより後で判定し、両方無ければ初めてエラーにする。
    //
    // **添付画像 (cover art) の除外**: MP3/FLAC/M4A の埋め込みジャケットは FFmpeg 上
    // `AV_DISPOSITION_ATTACHED_PIC` の video stream として見える。これを video とみなすと
    // 大半の音楽ファイルが「映像あり」誤判定になり、静止画 1 枚を HW decode しに行くので
    // 除外する (= timed playable video のみを video とする)。
    //
    // 選択は「非 attached-pic の video stream から選ぶ」形にする (Codex P2, round 2):
    // `best(Video)` が万一 attached-pic を返しても、その裏に本物の video があれば拾えるよう
    // find() で再探索する。`best()` を単に filter するだけだと、real video + cover art で
    // best が attached-pic を返した場合に real video を取り逃す。
    let selected_video_stream = select_video_stream(&input);
    let video_setup: Option<VideoSetup> = match selected_video_stream {
        Some(video_stream) => {
            let video_stream_idx = video_stream.index();
            let video_time_base = video_stream.time_base();
            let video_orientation = orientation_from_stream(&video_stream);
            let video_spherical_mapping = spherical_from_stream(&video_stream);
            let video_stereo_layout = stereo_layout_from_stream(&video_stream);
            let video_params = video_stream.parameters();
            let (video_fps_num, video_fps_den) =
                selected_video_rate(video_stream.avg_frame_rate(), video_stream.rate())
                    .map(|(n, d)| (n as u32, d as u32))
                    .unwrap_or((0u32, 0u32));
            // SAR (= sample aspect ratio) は AVCodecParameters から読む。container 側
            // (MP4 / MKV / MOV / AVI) の値が正、raw H.264 ストリーム等では未指定 (0/0)
            // で 1:1 にフォールバック。アナモフィック動画 (NTSC DVD 等) は SAR != 1:1。
            let video_sar_rational = video_params.sample_aspect_ratio();
            let (video_sar_num, video_sar_den) = normalize_sar(
                video_sar_rational.numerator(),
                video_sar_rational.denominator(),
            );
            let video_avg_fps = if video_fps_num == 0 || video_fps_den == 0 {
                0.0
            } else {
                video_fps_num as f64 / video_fps_den as f64
            };
            // VPP ContentDesc に渡す raw 分数 (= num/den のまま渡すことで丸め誤差を排除)。
            // 0 の場合は VPP 側で 60/1 にフォールバックされる。
            let video_params_owned = match clone_codec_parameters(&video_params) {
                Ok(p) => p,
                Err(e) => {
                    send_video_info(
                        &info_tx,
                        &engine_event_tx,
                        Err(format!("video codec parameters clone: {e}")),
                    );
                    return;
                }
            };
            let video_field_order = video_params_owned.field_order();
            let video_stream_interlaced = field_order_is_interlaced(video_field_order);
            // ── HW デコード初期化 (D3D11VA) ──
            // D3D11VA config を持つ decoder は HW 経路だけを試し、HW 初期化 / open 失敗を
            // アプリ側不具合として表面化させる。D3D11VA config がそもそも無い codec は
            // 通常の SW decoder で開く。
            //
            // gpu_video_device が利用可能な場合は **mIV 側で作成した D3D11 デバイス** を
            // FFmpeg に渡して共有する (= HW デコーダの NV12 出力と ID3D11VideoProcessor が
            // 同じデバイス上で動き、CreateVideoProcessorInputView で受け渡せる)。
            // gpu_video_device 不在 / 失敗時は従来通り FFmpeg が新デバイスを作成し、
            // 出力は av_hwframe_transfer_data で CPU readback する旧経路。
            let codec_id = video_params_owned.id();
            let stream_codec_name = codec_id.name().to_string();
            let effective_hw_decode_requested = hw_decode_requested;
            // open_video_decoder_with_candidates の elapsed を log (2026-05-12「動画を準備中…」
            // 遅延解析: format::input と HW attach のどちらが遅いかを切り分けるため)。
            let decoder_open_t0 = std::time::Instant::now();
            let opened_video_result = if effective_hw_decode_requested {
                #[cfg(windows)]
                {
                    open_video_decoder_with_candidates(
                        &video_params_owned,
                        codec_id,
                        true,
                        gpu_video_device.as_ref(),
                    )
                }
                #[cfg(not(windows))]
                {
                    open_video_decoder_with_candidates(&video_params_owned, codec_id, true)
                }
            } else {
                #[cfg(windows)]
                {
                    open_video_decoder_with_candidates(
                        &video_params_owned,
                        codec_id,
                        false,
                        gpu_video_device.as_ref(),
                    )
                }
                #[cfg(not(windows))]
                {
                    open_video_decoder_with_candidates(&video_params_owned, codec_id, false)
                }
            };
            let opened_video = match opened_video_result {
                Ok(v) => v,
                Err(e) => {
                    send_video_info(
                        &info_tx,
                        &engine_event_tx,
                        Err(format!("video decoder open: {e}")),
                    );
                    return;
                }
            };
            crate::logger::log(format!(
                "[demux] open_video_decoder done in {:.1}ms hw_requested={effective_hw_decode_requested} codec={stream_codec_name} (cumulative {:.1}ms)",
                decoder_open_t0.elapsed().as_secs_f64() * 1000.0,
                open_phase_t0.elapsed().as_secs_f64() * 1000.0
            ));
            let video_decoder = opened_video.decoder;
            let video_decoder_name = opened_video.decoder_name;
            let hw_probe = opened_video.hw_probe;
            let hw_format_probe = opened_video.hw_format_probe;
            let hw_active_initially = opened_video.hw_device.is_some();
            let _hw_device = opened_video.hw_device;
            let src_w = video_decoder.width();
            let src_h = video_decoder.height();

            // 出力サイズは GPU テクスチャ上限に合わせて縮める
            let max_dim = crate::app::MAX_TEXTURE_DIM as u32;
            let (dst_w, dst_h) = clamp_dims(src_w, src_h, max_dim);

            // **scaler は lazy 構築**。
            // HW デコード時は `frame.format()` が `AV_PIX_FMT_D3D11` で、av_hwframe_transfer_data
            // で SW 取り出した結果は通常 NV12 (10-bit HEVC なら P010)。SW デコードでも `format()`
            // は decoder の出力フォーマットに依存する (yuv420p / yuvj420p / 等)。最初の 1 フレームを
            // 受け取った時点の **実際の入力フォーマット + 寸法** で初期化する。
            // (key に width/height を含めるのは、HW のサーフェス内部寸法と display 寸法が
            // 異なる場合や mid-stream で resolution change が起きた場合に
            // ScaleContext::run が `InputChanged` で全 frame skip に陥るのを防ぐため。)
            // Phase B: scaler / scaler_key / first_frame_event_logged はすべて
            // run_video_decode のローカル変数として所有される (= デコーダ + GPU パスは別 thread)。

            Some(VideoSetup {
                decoder: video_decoder,
                hw_format_probe,
                hw_device: _hw_device,
                params_owned: video_params_owned,
                codec_id,
                stream_idx: video_stream_idx,
                tb_num_i32: video_time_base.numerator(),
                tb_den_i32: video_time_base.denominator(),
                fps_num: video_fps_num,
                fps_den: video_fps_den,
                sar_num: video_sar_num,
                sar_den: video_sar_den,
                orientation: video_orientation,
                spherical_mapping: video_spherical_mapping,
                stereo_layout: video_stereo_layout,
                src_w,
                src_h,
                dst_w,
                dst_h,
                avg_fps: video_avg_fps,
                codec_name: stream_codec_name,
                decoder_name: video_decoder_name,
                field_order_debug: format!("{video_field_order:?}"),
                stream_interlaced: video_stream_interlaced,
                hw_active_initially,
                hw_probe,
            })
        }
        None => None,
    };
    let has_video = video_setup.is_some();

    // ── 音声ストリーム選択 (任意) ──
    let default_audio_stream_index = input.streams().best(MediaType::Audio).map(|s| s.index());
    let initial_stream_index = crate::video::audio_track_selection::resolve_initial_audio_track(
        &audio_tracks,
        default_audio_stream_index,
        initial_audio_track.as_ref(),
    );
    let saved_matched = initial_audio_track.as_ref().is_some_and(|choice| {
        crate::video::audio_track_selection::resolve_initial_audio_track(
            &audio_tracks,
            None,
            Some(choice),
        ) == Some(choice.stream_index)
    });
    let output_request = clock.audio_output_request.get().cloned();
    if let Some(request) = &output_request {
        let _ = request.has_video.set(has_video);
    }
    let target_audio_sample_rate = if let Some(request) = &output_request {
        let Some(rate) = initial_lane_rate(
            request.begin(initial_stream_index.is_some()),
            target_audio_sample_rate,
            || super::audio_device::published_output().map(|o| o.sample_rate),
            cancel.load(Ordering::Acquire),
        ) else {
            return;
        };
        rate
    } else {
        target_audio_sample_rate
    };
    let selected_audio_stream = initial_stream_index.and_then(|index| input.stream(index));
    #[cfg(test)]
    let injected_open_setup_failure = clock.take_audio_setup_failure_for_test();
    #[cfg(not(test))]
    let injected_open_setup_failure = false;
    let mut audio_setup = selected_audio_stream.and_then(|stream| {
        (if injected_open_setup_failure {
            Err("injected AudioSetup failure".to_string())
        } else {
            build_audio_setup(&input, stream.index(), target_audio_sample_rate, timeline)
        })
        .inspect_err(|error| crate::logger::log(format!("audio setup failed: {error}")))
        .ok()
    });
    let saved_open_failed = saved_matched && audio_setup.is_none();
    if saved_open_failed {
        audio_setup = default_audio_stream_index.and_then(|index| {
            build_audio_setup(&input, index, target_audio_sample_rate, timeline)
                .inspect_err(|error| {
                    crate::logger::log(format!("default audio setup failed: {error}"))
                })
                .ok()
        });
    }
    if audio_setup.is_none() {
        if let Some(request) = &output_request {
            request.lost(super::audio_device::OutputFailure::SetupFailed);
        }
    }
    let audio_track_selection = audio_setup.as_ref().map(|setup| {
        Arc::new(crate::video::audio_track_selection::AudioTrackSelection::new(setup.stream_idx))
    });
    if let Some(selection) = audio_track_selection.as_ref() {
        let _ = clock.audio_track_selection.set(Arc::clone(selection));
        let _ = audio_track_selection_tx.try_send(Arc::clone(selection));
    }

    let has_audio = audio_setup.is_some();
    let opened_audio_stream_index = audio_setup.as_ref().map(|setup| setup.stream_idx);
    if !has_audio {
        // 音声無し動画: 最初から fallback wall clock を使う
        clock.mark_audio_inactive();
    }

    // audio-only 対応: video も audio も無ければ再生できるものが無い。ここで初めて
    // エラーにする (= 添付画像だけの MP3 で映像も音声も開けなかった等の異常時)。
    if !has_video && !has_audio {
        send_video_info(
            &info_tx,
            &engine_event_tx,
            Err("再生可能なストリームが見つかりません".into()),
        );
        return;
    }

    // VideoInfo / interlace / log で使う映像 scalar 値を default 付きで取り出す
    // (audio-only は width/height=0・codec/decoder="none"・sar=1:1)。
    let (
        vi_width,
        vi_height,
        vi_video_codec,
        vi_video_decoder,
        vi_d3d11va_supported,
        vi_d3d11va_config,
        vi_hw_active,
        vi_avg_fps,
        vi_fps_num,
        vi_fps_den,
        vi_sar_num,
        vi_sar_den,
        vi_orientation,
        vi_spherical_mapping,
        vi_stereo_layout,
        vi_stream_interlaced,
    ) = match video_setup.as_ref() {
        Some(v) => (
            v.src_w,
            v.src_h,
            v.codec_name.clone(),
            v.decoder_name.clone(),
            v.hw_probe.d3d11va_supported,
            v.hw_probe.d3d11va_config.clone(),
            v.hw_active_initially,
            v.avg_fps,
            v.fps_num,
            v.fps_den,
            v.sar_num,
            v.sar_den,
            v.orientation,
            v.spherical_mapping,
            v.stereo_layout,
            v.stream_interlaced,
        ),
        None => (
            0,
            0,
            "none".to_string(),
            "none".to_string(),
            false,
            String::new(),
            false,
            0.0,
            0,
            0,
            1,
            1,
            VideoOrientation::IDENTITY,
            None,
            VideoStereoLayout::Mono,
            false,
        ),
    };

    // ── 動画情報を通知 ──
    let duration_secs = duration_to_secs(input.duration());
    #[cfg(windows)]
    let gpu_path_active = gpu_video_device.is_some();
    #[cfg(not(windows))]
    let gpu_path_active = false;

    // ── 埋め込みメタデータ + チャプター (Phase 5.4) ──
    // 標準キーを拾う。Matroska / MP4 / ffmetadata で共通する小文字キー名を探し、
    // 大文字違いも順に試す。値が空なら None。
    let metadata = crate::media_tags::read_container_tags(&input);
    let title = metadata.title;
    let album = metadata.album;
    let artist = metadata.artist;
    let original_url = metadata.original_url;
    let description = metadata.description;
    let chapters: Vec<Chapter> = input
        .chapters()
        .enumerate()
        .map(|(index, c)| {
            // chapter time は AVChapter::time_base 単位の整数で、秒換算は
            // start * (num/den)。time_base が 0/0 なら 0.0 にフォールバック。
            let tb = c.time_base();
            let tb_num = tb.numerator() as f64;
            let tb_den = tb.denominator() as f64;
            let to_secs = |t: i64| -> f64 {
                if tb_den > 0.0 {
                    timeline.raw_to_media_secs(t as f64 * tb_num / tb_den)
                } else {
                    0.0
                }
            };
            let title = metadata.chapters[index].clone();
            Chapter {
                start_secs: to_secs(c.start()),
                end_secs: to_secs(c.end()),
                title,
            }
        })
        .collect();

    let bit_rate_bps = input.bit_rate();
    // ストリーム interlaced 判定を `dynamic.interlace_detected` の初期値として記録。
    // フレームごとの latched 更新 (frame_interlaced=true で立つ) は run_video_decode 内で行う。
    if vi_stream_interlaced {
        dynamic.interlace_detected.store(true, Ordering::Release);
    }
    let info = VideoInfo {
        width: vi_width,
        height: vi_height,
        duration_secs,
        timeline_origin_secs: timeline.origin_secs(),
        video_codec: vi_video_codec,
        video_decoder: vi_video_decoder,
        d3d11va_supported: vi_d3d11va_supported,
        d3d11va_config: vi_d3d11va_config,
        audio_codec: audio_setup.as_ref().map(|a| a.codec_name.clone()),
        audio_bit_rate_bps: audio_setup.as_ref().map(|a| a.bit_rate_bps).unwrap_or(0),
        has_audio,
        audio_tracks: audio_tracks.clone(),
        default_audio_stream_index,
        opened_audio_stream_index,
        open_notice: saved_open_failed.then_some(
            crate::video::audio_track_selection::AudioTrackOpenNotice::SavedTrackUnavailable,
        ),
        has_video,
        hw_decode_active: vi_hw_active,
        gpu_path_active,
        dynamic: Arc::clone(&dynamic),
        title,
        album,
        artist,
        lyrics_embedded: read_embedded_lyrics(&input),
        original_url,
        description,
        avg_fps: vi_avg_fps,
        fps_num: vi_fps_num,
        fps_den: vi_fps_den,
        bit_rate_bps,
        chapters,
        sar_num: vi_sar_num,
        sar_den: vi_sar_den,
        orientation: vi_orientation,
        spherical_mapping: vi_spherical_mapping,
        stereo_layout: vi_stereo_layout,
    };
    send_video_info(&info_tx, &engine_event_tx, Ok(info));

    if let Some(v) = video_setup.as_ref() {
        crate::logger::log(format!(
            "video decoder: timeline_origin_secs={} codec={} decoder={} hw_requested={hw_decode_requested} hw_effective={hw_decode_requested} d3d11va_supported={} hw_active_initially={} gpu_path={gpu_path_active} field_order={} stream_interlaced={} sar={}/{} d3d11va_config={}",
            timeline.origin_secs(),
            v.codec_name,
            v.decoder_name,
            v.hw_probe.d3d11va_supported,
            v.hw_active_initially,
            v.field_order_debug,
            v.stream_interlaced,
            v.sar_num,
            v.sar_den,
            v.hw_probe.d3d11va_config
        ));
    }

    // perf: 動画特性を 1 行に記録 (解析時の最初の手がかり)。audio-only では映像特性が
    // 無いので video_setup 有り時のみ emit する。
    if let (true, Some(v)) = (crate::perf::is_enabled(), video_setup.as_ref()) {
        // 以降の perf body を字面等価に保つための rebind (旧 setup ローカル名へ再束縛)。
        let video_decoder = &v.decoder;
        let hw_active_initially = v.hw_active_initially;
        let src_w = v.src_w;
        let src_h = v.src_h;
        let dst_w = v.dst_w;
        let dst_h = v.dst_h;
        let stream_codec_name = v.codec_name.clone();
        let video_decoder_name = v.decoder_name.clone();
        let hw_probe = &v.hw_probe;
        let video_field_order_dbg = v.field_order_debug.clone();
        let video_stream_interlaced = v.stream_interlaced;
        let video_avg_fps = v.avg_fps;
        let pix_fmt = format!("{:?}", video_decoder.format());
        let decode_path = if hw_active_initially {
            "hw_d3d11va"
        } else {
            "sw"
        };
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file_size = std::fs::metadata(&path)
            .map(|m| m.len() as i64)
            .unwrap_or(-1);
        let (
            audio_codec,
            audio_rate,
            audio_ch,
            audio_input_rate,
            audio_input_ch,
            audio_input_layout,
            audio_input_format,
            audio_decoder_stereo_requested,
            audio_decoder_stereo_effective,
            audio_fast_downmix,
        ) = audio_setup
            .as_ref()
            .map(|a| {
                (
                    a.codec_name.clone(),
                    a.out_rate as i64,
                    a.output_channels as i64,
                    a.input_rate as i64,
                    a.input_channels as i64,
                    a.input_layout_desc.clone(),
                    a.input_format.clone(),
                    a.decoder_stereo_requested,
                    a.decoder_stereo_effective,
                    a.fast_downmix.is_some(),
                )
            })
            .unwrap_or_else(|| {
                (
                    "none".to_string(),
                    0,
                    0,
                    0,
                    0,
                    "none".to_string(),
                    "none".to_string(),
                    false,
                    false,
                    false,
                )
            });
        crate::perf::event(
            "video",
            "open",
            None,
            0,
            &[
                ("file", serde_json::Value::from(file_name)),
                ("file_size", serde_json::Value::from(file_size)),
                ("width", serde_json::Value::from(src_w as i64)),
                ("height", serde_json::Value::from(src_h as i64)),
                ("dst_w", serde_json::Value::from(dst_w as i64)),
                ("dst_h", serde_json::Value::from(dst_h as i64)),
                ("pix_fmt", serde_json::Value::from(pix_fmt)),
                ("decode_path", serde_json::Value::from(decode_path)),
                ("video_codec", serde_json::Value::from(stream_codec_name)),
                ("video_decoder", serde_json::Value::from(video_decoder_name)),
                (
                    "hw_decode_requested",
                    serde_json::Value::from(hw_decode_requested),
                ),
                (
                    "d3d11va_supported",
                    serde_json::Value::from(hw_probe.d3d11va_supported),
                ),
                (
                    "d3d11va_config",
                    serde_json::Value::from(hw_probe.d3d11va_config.clone()),
                ),
                (
                    "field_order",
                    serde_json::Value::from(video_field_order_dbg),
                ),
                (
                    "stream_interlaced",
                    serde_json::Value::from(video_stream_interlaced),
                ),
                ("avg_fps", serde_json::Value::from(video_avg_fps)),
                ("duration_secs", serde_json::Value::from(duration_secs)),
                (
                    "timeline_origin_secs",
                    serde_json::Value::from(timeline.origin_secs()),
                ),
                ("audio_codec", serde_json::Value::from(audio_codec)),
                ("audio_rate", serde_json::Value::from(audio_rate)),
                ("audio_channels", serde_json::Value::from(audio_ch)),
                (
                    "audio_input_rate",
                    serde_json::Value::from(audio_input_rate),
                ),
                (
                    "audio_input_channels",
                    serde_json::Value::from(audio_input_ch),
                ),
                (
                    "audio_input_layout",
                    serde_json::Value::from(audio_input_layout),
                ),
                (
                    "audio_input_format",
                    serde_json::Value::from(audio_input_format),
                ),
                (
                    "audio_decoder_stereo_requested",
                    serde_json::Value::from(audio_decoder_stereo_requested),
                ),
                (
                    "audio_decoder_stereo_effective",
                    serde_json::Value::from(audio_decoder_stereo_effective),
                ),
                (
                    "audio_fast_downmix",
                    serde_json::Value::from(audio_fast_downmix),
                ),
            ],
        );
    }

    // ── Phase A (3-thread split): audio decode を独立スレッドに切り出す ──
    // 音声 packet 検出時は decode せず `audio_pkt_tx` に enqueue するだけにする。
    // これにより `audio_tx` (bounded=32) が満杯でも demux/video decode は止まらず、
    // `video_tx` (bounded=24) が枯渇しなくなる (旧構造の "buf 0/24" 振動の解消)。
    //
    // Keep this packet queue shallow. Audio prefill belongs in AudioBuffer
    // raw_pending; seek Flush is carried by audio_ctl_tx so it can cut ahead
    // of old compressed packets.
    let mut audio_stream_idx_for_demux: Option<usize> = audio_setup.as_ref().map(|a| a.stream_idx);
    let mut audio_time_base_for_demux: Option<(f64, f64)> = audio_setup
        .as_ref()
        .map(|a| (a.time_base_num, a.time_base_den));
    let (audio_pkt_tx, audio_pkt_rx) = bounded::<AudioPacketMsg>(AUDIO_PACKET_QUEUE_CAP);
    let (audio_ctl_tx, audio_ctl_rx) = bounded::<AudioControlMsg>(AUDIO_CONTROL_QUEUE_CAP);
    // audio decode thread の JoinHandle。run_decoder 終了時に
    // `drop(audio_pkt_tx)` → channel disconnect → audio thread exit を経由して join する。
    // `audio_setup` は ここで consume される (= 以降 demux からは触らない)。
    let audio_decode_handle: Option<std::thread::JoinHandle<()>> = if let Some(setup) = audio_setup
    {
        let clock_a = clock.clone();
        let cancel_a = cancel.clone();
        let engine_state_a = engine_state.clone();
        // audio_tx の所有を audio decode thread に move。run_decoder 側は
        // 以降 audio_tx を直接触らない (audio_pkt_tx 経由で間接的に流す)。
        let audio_tx_for_thread = audio_tx;
        Some(
            std::thread::Builder::new()
                .name("video-audio-decode".into())
                .spawn(move || {
                    let _exit_guard = AudioWorkerExitGuard(Arc::clone(&clock_a));
                    run_audio_decode(
                        setup,
                        audio_pkt_rx,
                        audio_ctl_rx,
                        audio_tx_for_thread,
                        clock_a,
                        cancel_a,
                        engine_state_a,
                    );
                })
                .expect("spawn video-audio-decode thread"),
        )
    } else {
        // 音声無し動画: audio_tx と audio_pkt_rx を即 close する。AudioOutput pump は
        // 元から起動しないか、起動しても channel disconnect で即終了する。
        drop(audio_tx);
        drop(audio_pkt_rx);
        drop(audio_ctl_rx);
        None
    };

    // ── Phase B (3-thread split): video decode も独立スレッドに切り出す ──
    // 旧構造では demux と video decode が同居しており、4K HEVC SW デコードや
    // HDD random read 100-300ms スパイクで video decode が止まると demux も止まり、
    // 音声 packet の `audio_pkt_tx` への流量も途絶えていた (= audio decode thread が
    // 飢餓状態に)。Phase B では demux thread が `input.packets()` ループを単独で
    // 回し、video packet を `video_pkt_tx` に enqueue するだけに専念する。
    //
    // Keep the direct video packet channel shallow. Seek Flush uses the
    // separate control channel below so it cannot be buried behind old packets.
    // Sustained compressed-video burst absorption is handled by the demux-side
    // bounded overflow queue.
    // audio-only 対応: 映像の stream index / time_base は video_setup から取り出す。
    // audio-only では demux ループの video routing が Some(idx) 判定で unreachable に
    // なるので値は unused だが、型と参照を揃えるため常に用意する。
    let video_stream_idx: Option<usize> = video_setup.as_ref().map(|v| v.stream_idx);
    let (video_tb_num, video_tb_den) = match video_setup.as_ref() {
        Some(v) => (v.tb_num_i32 as f64, v.tb_den_i32 as f64),
        None => (1.0, 1.0),
    };
    // video packet / control channel は **常に生成** する (demux ループの video routing
    // block を字面等価に保ち、動画リグレッションを避けるため)。audio-only では下の else で
    // rx と frame sender を drop して disconnect させ、video decode thread は spawn しない。
    // ⚠ audio-only で video_pkt_tx / video_ctl_tx へ送る経路は「死んだ receiver への send」に
    // なるので、seek Flush / EOF / packet routing の 3 経路すべてを `video_stream_idx.is_some()`
    // または Some(idx) 判定で gate してある (新たな video send を足すときも同じ gate を通すこと)。
    let (video_pkt_tx, video_pkt_rx) = bounded::<VideoPacketMsg>(VIDEO_PACKET_QUEUE_CAP);
    let (video_ctl_tx, video_ctl_rx) = bounded::<VideoControlMsg>(VIDEO_CONTROL_QUEUE_CAP);
    let video_decode_handle: Option<std::thread::JoinHandle<()>> = if let Some(v) = video_setup {
        let VideoSetup {
            decoder: video_decoder,
            hw_format_probe,
            hw_device: _hw_device,
            params_owned: video_params_owned,
            codec_id,
            tb_num_i32,
            tb_den_i32,
            fps_num: video_fps_num,
            fps_den: video_fps_den,
            sar_num: video_sar_num,
            sar_den: video_sar_den,
            orientation: video_orientation,
            dst_w,
            dst_h,
            stream_interlaced: video_stream_interlaced,
            hw_active_initially,
            ..
        } = v;
        let clock_v = clock.clone();
        let cancel_v = cancel.clone();
        let engine_state_v = engine_state.clone();
        let engine_event_tx_v = engine_event_tx.clone();
        let skipped_frame_count_v = skipped_frame_count.clone();
        let dynamic_v = Arc::clone(&dynamic);
        // video_tx の所有を video decode thread に move。run_decoder (= demux) 側は
        // 以降 video_tx を直接触らない (video_pkt_tx 経由で間接的に流す)。
        let video_tx_for_thread = video_tx;
        let video_tap_for_thread = video_tap;
        // gpu_video_device は cfg(windows) のみ存在する Option<Arc<...>>。
        // Arc は move で thread 跨ぎ OK。
        #[cfg(windows)]
        let gpu_video_device_v = gpu_video_device;
        Some(
            std::thread::Builder::new()
                .name("video-decode".into())
                .spawn(move || {
                    run_video_decode(
                        // gpu_video_device を **最初**に渡すことで、関数内 drop 順を
                        // `_hw_device → video_decoder → hw_format_probe → gpu_video_device`
                        // (= 反転で最後) にする。FFmpeg cleanup が CS を握る間 Arc と
                        // get_format probe を生かす (Codex P1 2026-05-16)。詳細は
                        // run_video_decode 冒頭のコメント参照。
                        #[cfg(windows)]
                        gpu_video_device_v,
                        hw_format_probe,
                        video_decoder,
                        _hw_device,
                        video_params_owned,
                        codec_id,
                        video_pkt_rx,
                        video_ctl_rx,
                        video_tx_for_thread,
                        video_tap_for_thread,
                        clock_v,
                        cancel_v,
                        engine_state_v,
                        engine_event_tx_v,
                        skipped_frame_count_v,
                        dst_w,
                        dst_h,
                        tb_num_i32,
                        tb_den_i32,
                        video_tb_num,
                        video_tb_den,
                        timeline,
                        video_fps_num,
                        video_fps_den,
                        video_sar_num,
                        video_sar_den,
                        video_orientation,
                        hw_active_initially,
                        deinterlace_control,
                        video_stream_interlaced,
                        dynamic_v,
                    )
                })
                .expect("spawn video-decode thread"),
        )
    } else {
        // audio-only: video decode thread は spawn しない。video 系 channel の rx と
        // frame sender (video_tx) を drop して disconnect させる (= tick / native
        // presenter 側は video_rx が空のまま、future_frames も空)。
        drop(video_pkt_rx);
        drop(video_ctl_rx);
        drop(video_tx);
        drop(video_tap);
        None
    };
    // この時点で run_decoder = demux thread として再構成される。video_decoder /
    // _hw_device / hw_format_probe / gpu_video_device / video_tx はすべて video decode
    // thread が所有 (audio-only では上記いずれも存在しない)。
    // 以下のループは demux + seek 調停 + EOF idle wait に専念する。

    // ── デコードループ (demux thread) ──

    let mut pending_video_packets: VecDeque<QueuedVideoPacket> = VecDeque::new();
    let mut pending_video_packet_bytes: usize = 0;
    let mut pending_video_peak_packets: usize = 0;
    let mut pending_video_peak_bytes: usize = 0;
    let mut next_video_overflow_log_bytes: usize = 0;
    let mut last_demux_queue_state_at = std::time::Instant::now();
    // try_send に失敗した SeekCompleted の再送待ち (serial, actual_pts)。SeekCompleted は
    // one-shot の critical event で、engine event lane (bounded 64) が Buffering 中の
    // BufferReady + UI 停滞で満杯のときに silently drop すると engine が Seeking に固着する
    // (「シーク中」表示 + 無音のまま、次の seek まで回復しない)。native FirstFrameReady の
    // pending 再送と同じ考え方でループ先頭から再送する (review-v2.3.0 P2-7)。
    let mut pending_seek_completed: Option<(u64, f64)> = None;
    // AudioInactive is a one-shot readiness change; a full engine event lane
    // must not lose it, including while demux is idle at EOF.
    let pending_audio_inactive = clock
        .audio_output_request
        .get()
        .map(|request| Arc::clone(&request.audio_inactive))
        .unwrap_or_else(|| Arc::new(std::sync::Mutex::new(None)));
    // Both decode workers start at open serial 0. Requests made while opening
    // are still pending and must be handled before any packet gets their serial.
    let mut demux_serial = DemuxSerial(0);
    let mut packet_reader = super::keyframe_seek::PacketReader::default();

    'outer: loop {
        if cancel.load(Ordering::Acquire) {
            break;
        }
        if audio_stream_idx_for_demux.is_some()
            && (observe_output_lane_end(&clock, &cancel) || clock.audio_worker_exited())
        {
            detach_audio_lane(
                &mut audio_stream_idx_for_demux,
                &mut audio_time_base_for_demux,
                &clock,
                audio_track_selection.as_deref(),
                &mut pending_audio_inactive.lock().unwrap(),
                &engine_event_tx,
                video_stream_idx.is_some(),
                &cancel,
            );
            if video_stream_idx.is_none() {
                break 'outer;
            }
        }
        retry_audio_inactive(
            &mut pending_audio_inactive.lock().unwrap(),
            &engine_event_tx,
        );
        // 前回失敗した SeekCompleted を再送。新しい seek が始まっていたら (serial が進んで
        // いたら) demux はこの後その seek を処理して新しい SeekCompleted を送るので、stale な
        // pending は捨てる。
        if pending_audio_inactive.lock().unwrap().is_none()
            && let Some((pending_serial, pending_pts)) = pending_seek_completed
        {
            if pending_serial != clock.current_seek_serial() {
                pending_seek_completed = None;
            } else if engine_event_tx
                .try_send(crate::video::engine::EngineEvent::Decoder(
                    crate::video::engine::state::DecoderEvent::SeekCompleted {
                        epoch: pending_serial,
                        actual_pts: pending_pts,
                    },
                ))
                .is_ok()
            {
                crate::logger::log(format!(
                    "[decoder] SeekCompleted resent after full event lane serial={pending_serial}"
                ));
                pending_seek_completed = None;
            }
        }

        // loop-top の pending video drain。cancel/disconnect で false なら 'outer break。
        if !drain_pending_video_packets(
            &mut pending_video_packets,
            &mut pending_video_packet_bytes,
            &video_pkt_tx,
            &clock,
            &cancel,
        ) {
            break 'outer;
        }
        if pending_video_packets.is_empty() {
            next_video_overflow_log_bytes = 0;
        }
        if crate::perf::is_enabled()
            && last_demux_queue_state_at.elapsed() >= std::time::Duration::from_secs(1)
        {
            emit_demux_queue_state(
                &pending_video_packets,
                pending_video_packet_bytes,
                pending_video_peak_packets,
                pending_video_peak_bytes,
                &video_pkt_tx,
                &audio_pkt_tx,
            );
            last_demux_queue_state_at = std::time::Instant::now();
        }

        // シーク要求を確認
        #[cfg(test)]
        let seek_request = clock.take_demux_seek_request_for_test();
        #[cfg(not(test))]
        let seek_request = clock.take_seek_request();
        if let Some(req) = seek_request {
            let super::clock::SeekRequest {
                target_secs,
                serial,
                kind,
            } = req;
            // Audio is adopted at the trim lower bound, not necessarily at
            // the demux seek start. Frame-step scans from before its base.
            let audio_adoption_start_secs = match kind {
                super::clock::SeekRequestKind::Precise => target_secs,
                super::clock::SeekRequestKind::FrameStep { base_secs, .. } => base_secs,
            };
            // Snapshot desired only after taking the seek request. UI publishes
            // desired before request_seek; this order preserves latest-wins.
            let mut switch_candidate: Option<AudioTrackChoice> = audio_track_selection
                .as_ref()
                .and_then(|selection| selection.snapshot().switch_candidate());
            if let Some(choice) = switch_candidate {
                let available = audio_tracks
                    .iter()
                    .find(|track| track.stream_index == choice.stream_index)
                    .is_some_and(|track| {
                        super::audio_track_selection::audio_track_available_at(
                            track,
                            audio_adoption_start_secs,
                        )
                    });
                if available {
                    audio_track_selection
                        .as_ref()
                        .unwrap()
                        .begin_attempt(choice);
                } else {
                    audio_track_selection
                        .as_ref()
                        .unwrap()
                        .defer_if_current(choice);
                    switch_candidate = None;
                }
            }
            let mut replacement_setup: Option<Box<AudioSetup>> = None;
            let mut replacement_route: Option<(usize, (f64, f64))> = None;
            if let Some(choice) = switch_candidate {
                if audio_stream_idx_for_demux.is_none() {
                    audio_track_selection
                        .as_ref()
                        .unwrap()
                        .fail(choice, AudioTrackSwitchFailureReason::WorkerGone);
                    switch_candidate = None;
                } else if audio_stream_idx_for_demux != Some(choice.stream_index) {
                    let setup_started = std::time::Instant::now();
                    #[cfg(test)]
                    let injected_failure = clock.take_audio_setup_failure_for_test();
                    #[cfg(not(test))]
                    let injected_failure = false;
                    let result = if injected_failure {
                        Err("injected AudioSetup failure".to_string())
                    } else {
                        build_audio_setup(
                            &input,
                            choice.stream_index,
                            target_audio_sample_rate,
                            timeline,
                        )
                    };
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "audio",
                            "audio_setup_build",
                            None,
                            choice.generation,
                            &[
                                ("stream_index", serde_json::Value::from(choice.stream_index)),
                                (
                                    "ms",
                                    serde_json::Value::from(
                                        setup_started.elapsed().as_secs_f64() * 1000.0,
                                    ),
                                ),
                                ("success", serde_json::Value::from(result.is_ok())),
                            ],
                        );
                    }
                    match result {
                        Ok(setup) => {
                            replacement_route = Some((
                                setup.stream_idx,
                                (setup.time_base_num, setup.time_base_den),
                            ));
                            replacement_setup = Some(Box::new(setup));
                        }
                        Err(error) => {
                            crate::logger::log(format!(
                                "audio track setup failed: stream={} generation={} error={error}",
                                choice.stream_index, choice.generation
                            ));
                            audio_track_selection
                                .as_ref()
                                .unwrap()
                                .fail(choice, AudioTrackSwitchFailureReason::SetupFailed);
                            switch_candidate = None;
                        }
                    }
                }
            }
            let frame_step = match kind {
                super::clock::SeekRequestKind::Precise => None,
                super::clock::SeekRequestKind::FrameStep {
                    base_secs,
                    direction,
                } => Some(FrameStepDecodeSpec {
                    base_secs,
                    direction,
                }),
            };
            // Phase B: post_seek_frame_sent / drop_before_secs / current_seek_serial は
            // すべて video decode thread のローカル変数として所有される。demux thread は
            // 「seek 要求を受け取り → 共通 seek owner を実行 → 両 decode thread に Flush
            // marker を送る」までを担当。
            // タイムスタンプは AV_TIME_BASE_Q (1/1_000_000 秒、マイクロ秒) 単位。
            let target_pts = timeline.media_to_av_time_base(target_secs);

            // 後方 / 絶対シークは共通 owner の backward seek を使う。TS / PS では
            // BACKWARD だけでは key に着かないため、手前の窓を確認して保持列を渡す。
            // `avformat_seek_file` (= `Input::seek`) は AVSEEK_FLAG_BACKWARD を
            // 無視するため、デマクサが target を跨いだ前後どちらの keyframe を
            // 選ぶか不定。索引を持つ形式では av_seek_frame の BACKWARD を使う。
            // Phase 9.F (2026-04-30): 前方/後方/絶対に関係なく **常に backward seek**
            // (= `av_seek_frame + AVSEEK_FLAG_BACKWARD`) を使う。旧コードは前方相対で
            // `input.seek(target..)` (= avformat_seek_file with min_ts=target、target 以降
            // の keyframe に着地) を使い、preroll なしで「最寄り keyframe から再生」する
            // 設計だったが、forward seek は target+0.5〜2 秒の keyframe に着地し video
            // 1 枚目 pts >> target になる。一方 mp4 の音声 packet は keyframe pts より
            // 少し前から届くため、anchor.pts (= audio_pts) < video frame pts となり、
            // UI tick の `pts <= now + lead_tol` 判定で video frame が future 扱い →
            // 表示停止、音声だけ進む現象が起きていた。
            //
            // target 以前から video/audio の preroll を復号するため、anchor を target
            // に書いても preroll の video frame は anchor より過去 =
            // `pts <= now + lead_tol` で処理できる。mIV はすべての seek で preroll
            // trim (= drop_before_secs) を行い、target 前の keyframe preview は表示しない。
            // これにより 1 秒 seek などで映像が「逆方向へ跳ねる」見え方を避ける。
            #[cfg(test)]
            let injected_seek_failure = clock.take_demux_seek_failure_for_test();
            #[cfg(not(test))]
            let injected_seek_failure = false;
            let mut seek_result = if injected_seek_failure {
                packet_reader.clear();
                Err(ffmpeg::Error::from(-22))
            } else {
                packet_reader.seek(&mut input, -1, target_pts, video_stream_idx, || {
                    #[cfg(test)]
                    clock.wait_at_demux_seek_gate_for_test();
                    cancel.load(Ordering::Acquire)
                        || clock.peek_seek_request_pending()
                        || clock.current_seek_serial() != serial
                })
            };
            #[cfg(test)]
            clock.record_demux_seek_for_test(super::clock::DemuxSeekObservation {
                serial,
                pending_video_packets: pending_video_packets.len(),
                audio_packet_queue_len: audio_pkt_tx.len(),
                outcome: seek_result.as_ref().ok().copied(),
            });
            // Supersession is not a seek failure. In particular, do not retry
            // forward, apply the prepared audio setup, flush/adopt this serial,
            // or send its SeekCompleted. Locals drop the obsolete setup here.
            if seek_result == Ok(super::keyframe_seek::SeekOutcome::Aborted)
                || cancel.load(Ordering::Acquire)
                || clock.peek_seek_request_pending()
                || clock.current_seek_serial() != serial
            {
                packet_reader.clear();
                if cancel.load(Ordering::Acquire) {
                    break 'outer;
                }
                continue 'outer;
            }
            // backward が失敗したら forward を retry (= EOF 近傍など、target 以前に
            // keyframe が無い場合)。
            if seek_result.is_err() && !injected_seek_failure {
                crate::logger::log(format!(
                    "backward seek failed at {target_secs:.3}s, retry as forward"
                ));
                packet_reader.clear();
                seek_result = input
                    .seek(target_pts, target_pts..)
                    .map(|()| super::keyframe_seek::SeekOutcome::Unverified);
            }
            crate::logger::log(format!(
                "seek: target={target_secs:.3}s audio_adoption_start={audio_adoption_start_secs:.3}s serial={serial} kind={kind:?} result={seek_result:?}"
            ));
            if seek_result.is_err() {
                if let Some(choice) = switch_candidate.take() {
                    audio_track_selection
                        .as_ref()
                        .unwrap()
                        .fail(choice, AudioTrackSwitchFailureReason::SeekFailed);
                }
                replacement_setup = None;
                replacement_route = None;
                // 完全失敗: override を明示解除しないと pace_now が target 固定で
                // UI が hang する。clock 経由で wall extrapolation に切替える。
                clock.mark_seek_interrupted(serial);
                clock.clear_seek_target_override(serial);
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "video",
                        "seek_failure_abort",
                        None,
                        0,
                        &[
                            ("target", serde_json::Value::from(target_secs)),
                            ("serial", serde_json::Value::from(serial as i64)),
                        ],
                    );
                }
            }
            // Phase B: video / audio どちらの decoder も別 thread が所有しているので、
            // Flush は channel 経由で送る。順序保証 channel なので、Flush 後に enqueue
            // される packet は前世代として処理されない。
            //
            // Audio の採用開始位置は可用性判定と同じ値を使う。video は
            // frame-step 時に base 前後の候補を選ぶため trim を送らない:
            //
            // - `seek_target_for_flush`: 成功時は audio 採用開始位置。pump が
            //   BufferReady の audio_anchor pts に使う。失敗時のみ `None`。
            // - video trim: 通常 seek 成功時は target、frame-step と失敗時は None。
            // - audio trim: 成功時は採用開始位置、失敗時は None。
            let seek_target_for_flush = if seek_result.is_ok() {
                Some(audio_adoption_start_secs)
            } else {
                None
            };
            let video_trim_before = if seek_result.is_ok() {
                if frame_step.is_some() {
                    None
                } else {
                    Some(target_secs)
                }
            } else {
                None
            };
            let audio_trim_before = if seek_result.is_ok() {
                Some(audio_adoption_start_secs)
            } else {
                None
            };
            // Flush は packet queue とは別の control channel で送る。packet queue
            // が満杯でも seek 制御が古い packet の後ろに埋もれないようにする。
            if !pending_video_packets.is_empty() {
                crate::logger::log(format!(
                    "[demux] discarded {} queued video packets ({} bytes) for seek serial={serial}",
                    pending_video_packets.len(),
                    pending_video_packet_bytes
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "demux",
                        "video_packet_overflow_discarded",
                        None,
                        0,
                        &[
                            (
                                "pending_packets",
                                serde_json::Value::from(pending_video_packets.len() as i64),
                            ),
                            (
                                "pending_bytes",
                                serde_json::Value::from(pending_video_packet_bytes as i64),
                            ),
                            ("seek_serial", serde_json::Value::from(serial as i64)),
                        ],
                    );
                }
                pending_video_packets.clear();
                pending_video_packet_bytes = 0;
                next_video_overflow_log_bytes = 0;
            }
            // Only existing lanes participate (audio-only/video-only). An audio
            // disconnect without cancel removes that lane after video Flush succeeds.
            #[cfg(test)]
            let force_audio_disconnect =
                switch_candidate.is_some() && clock.take_audio_flush_failure_for_test();
            #[cfg(not(test))]
            let force_audio_disconnect = false;
            let flush_result = demux_serial.send_seek_flushes(
                serial,
                video_stream_idx.map(|_| {
                    (
                        &video_ctl_tx,
                        VideoControlMsg::Flush {
                            serial,
                            trim_before_secs: video_trim_before,
                            frame_step,
                        },
                    )
                }),
                audio_stream_idx_for_demux.map(|_| {
                    (
                        &audio_ctl_tx,
                        AudioControlMsg::Flush {
                            serial,
                            seek_target_secs: seek_target_for_flush,
                            trim_before_secs: audio_trim_before,
                            replace_setup: replacement_setup.take(),
                        },
                    )
                }),
                &cancel,
                force_audio_disconnect,
                (&clock, &engine_state),
            );
            match flush_result {
                SeekFlushResult::Accepted => {
                    if let Some(choice) = switch_candidate {
                        if let Some((stream_idx, time_base)) = replacement_route {
                            audio_stream_idx_for_demux = Some(stream_idx);
                            audio_time_base_for_demux = Some(time_base);
                        }
                        audio_track_selection.as_ref().unwrap().apply(choice);
                    }
                }
                SeekFlushResult::AudioLost => {
                    if cancel.load(Ordering::Acquire) {
                        break 'outer;
                    }
                    detach_audio_lane(
                        &mut audio_stream_idx_for_demux,
                        &mut audio_time_base_for_demux,
                        &clock,
                        audio_track_selection.as_deref(),
                        &mut pending_audio_inactive.lock().unwrap(),
                        &engine_event_tx,
                        video_stream_idx.is_some(),
                        &cancel,
                    );
                    if video_stream_idx.is_none() {
                        break 'outer;
                    }
                    crate::logger::log("[demux] audio lane lost during Flush; continuing video");
                }
                SeekFlushResult::Terminated => break 'outer,
            }
            // Old pending packets were discarded above, and the new serial's
            // Flush has been accepted. Queue ALL held video without blocking
            // before held audio enters its potentially backpressured send.
            if let Some(video_stream) = video_stream_idx {
                queue_held_seek_video(
                    &mut packet_reader,
                    video_stream,
                    serial,
                    timeline,
                    video_tb_num / video_tb_den,
                    &mut pending_video_packets,
                    &mut pending_video_packet_bytes,
                );
                pending_video_peak_packets =
                    pending_video_peak_packets.max(pending_video_packets.len());
                pending_video_peak_bytes = pending_video_peak_bytes.max(pending_video_packet_bytes);
            }
            // 成功時のみ anchor を target に進める。失敗時に target を anchor すると
            // demux 位置とクロックが食い違い、anchor < frame_pts な audio set_audio_pts
            // 経路が monotonic-clamp で進まなくなる。
            // 失敗経路は anchor 据え置き + 音声会計だけリセットし、後続の最初の有効
            // frame / sample が set_audio_pts / set_fallback_anchor 経由で自然に
            // 現在位置にアンカーし直す。
            if seek_result.is_ok() {
                clock.notify_seek_completed(audio_adoption_start_secs);
            } else {
                clock.reset_audio_bookkeeping_only();
            }
            // Phase 3e: engine にも SeekCompleted を通知 (= Seeking → Buffering 遷移)。
            // これがないと engine は永久 Seeking 状態に張り付き、pacing escape が
            // 解除されない。lane 満杯 (Full) で送れなかったら pending に退避して
            // ループ先頭から再送する (review-v2.3.0 P2-7)。Disconnected は engine 側の
            // teardown 中なので再送しない。
            let completed = crate::video::engine::EngineEvent::Decoder(
                crate::video::engine::state::DecoderEvent::SeekCompleted {
                    epoch: serial,
                    actual_pts: audio_adoption_start_secs,
                },
            );
            if pending_audio_inactive.lock().unwrap().is_some() {
                pending_seek_completed = Some((serial, audio_adoption_start_secs));
            } else {
                match engine_event_tx.try_send(completed) {
                    Err(crossbeam_channel::TrySendError::Full(_)) => {
                        pending_seek_completed = Some((serial, audio_adoption_start_secs));
                    }
                    _ => {
                        pending_seek_completed = None;
                    }
                }
            }
        }

        // A request publishes its serial before its payload. After an aborted
        // seek the Input position is unspecified: stay at the existing worker
        // pacing boundary until that newer request can perform its own seek.
        if demux_serial.0 != clock.current_seek_serial() {
            packet_reader.clear();
            sleep_video_pacing();
            continue 'outer;
        }

        // 1 パケット読み込み前に pending video backlog を drain。
        if !drain_pending_video_packets(
            &mut pending_video_packets,
            &mut pending_video_packet_bytes,
            &video_pkt_tx,
            &clock,
            &cancel,
        ) {
            break 'outer;
        }

        #[cfg(test)]
        clock.wait_at_demux_packet_gate_for_test();
        let mut got_packet = false;
        while let Some(item) = packet_reader.next(&mut input) {
            let (stream, packet) = match item {
                Ok(sp) => sp,
                Err(e) => {
                    crate::logger::log(format!("packet read error: {e}"));
                    break;
                }
            };
            got_packet = true;
            if cancel.load(Ordering::Acquire) {
                break 'outer;
            }
            if Some(stream) == video_stream_idx {
                // Phase B: video packet は decode せず video decode thread に転送する。
                // pre-decode preroll trim (= drop_before_secs check) と pacing logic は
                // すべて video decode thread 側に移管。
                //
                // `send` (blocking) を使う理由: packet 同士の順序を保ち、bounded
                // queue が満杯なら demux 側を一時 stall させて逆圧をかけるのが正しい。
                // seek Flush は別 control channel で優先配送するので、ここでは
                // packet queue の満杯に巻き込まれない。
                let packet_pts = packet_timestamp(&packet).map(|pts| {
                    timeline.raw_to_media_secs((pts as f64) * video_tb_num / video_tb_den)
                });
                let packet_size = packet.size();
                let seek_serial = demux_serial.packet_serial(&clock);
                let queue_len_before = video_pkt_tx.len();
                if !pending_video_packets.is_empty()
                    && !drain_pending_video_packets(
                        &mut pending_video_packets,
                        &mut pending_video_packet_bytes,
                        &video_pkt_tx,
                        &clock,
                        &cancel,
                    )
                {
                    break 'outer;
                }
                if !pending_video_packets.is_empty() || video_pkt_tx.is_full() {
                    while pending_video_packet_bytes.saturating_add(packet_size)
                        > VIDEO_PACKET_OVERFLOW_MAX_BYTES
                    {
                        let Some(queued) = pending_video_packets.pop_front() else {
                            break;
                        };
                        let QueuedVideoPacket {
                            serial,
                            packet,
                            pts_secs,
                            size_bytes,
                        } = queued;
                        let send_t0 = std::time::Instant::now();
                        match send_demux_packet_seek_aware(
                            &video_pkt_tx,
                            VideoPacketMsg::Packet { serial, packet },
                            &clock,
                            &engine_state,
                            &cancel,
                            "video",
                            VIDEO_PACKET_QUEUE_CAP,
                        ) {
                            DemuxPacketSend::Sent => {}
                            DemuxPacketSend::Cancelled => break 'outer,
                            DemuxPacketSend::SeekPending => {
                                pending_video_packet_bytes =
                                    pending_video_packet_bytes.saturating_sub(size_bytes);
                                continue 'outer;
                            }
                            DemuxPacketSend::AudioDisconnected => unreachable!(),
                        }
                        pending_video_packet_bytes =
                            pending_video_packet_bytes.saturating_sub(size_bytes);
                        let wait_ms = send_t0.elapsed().as_secs_f64() * 1000.0;
                        if wait_ms >= DEMUX_PACKET_SEND_WAIT_WARN_MS {
                            emit_demux_packet_send_wait(
                                "video",
                                wait_ms,
                                queue_len_before,
                                VIDEO_PACKET_QUEUE_CAP,
                                pts_secs,
                                serial,
                            );
                        }
                    }
                    let queued_bytes = pending_video_packet_bytes.saturating_add(packet_size);
                    if queued_bytes <= VIDEO_PACKET_OVERFLOW_MAX_BYTES {
                        let should_log = pending_video_packets.is_empty()
                            || queued_bytes >= next_video_overflow_log_bytes;
                        pending_video_packet_bytes = queued_bytes;
                        pending_video_packets.push_back(QueuedVideoPacket {
                            serial: seek_serial,
                            packet,
                            pts_secs: packet_pts,
                            size_bytes: packet_size,
                        });
                        pending_video_peak_packets =
                            pending_video_peak_packets.max(pending_video_packets.len());
                        pending_video_peak_bytes =
                            pending_video_peak_bytes.max(pending_video_packet_bytes);
                        if should_log {
                            emit_video_packet_overflow_queued(
                                pending_video_packets.len(),
                                pending_video_packet_bytes,
                                queue_len_before,
                                packet_pts,
                                seek_serial,
                            );
                            next_video_overflow_log_bytes =
                                pending_video_packet_bytes.saturating_add(8 * 1024 * 1024);
                        }
                        break;
                    }
                }
                let send_t0 = std::time::Instant::now();
                match send_demux_packet_seek_aware(
                    &video_pkt_tx,
                    video_packet_msg(packet, &demux_serial, &clock),
                    &clock,
                    &engine_state,
                    &cancel,
                    "video",
                    VIDEO_PACKET_QUEUE_CAP,
                ) {
                    DemuxPacketSend::Sent => {}
                    // video decode thread が既に終了している → 自分も exit。
                    DemuxPacketSend::Cancelled => break 'outer,
                    DemuxPacketSend::SeekPending => continue 'outer,
                    DemuxPacketSend::AudioDisconnected => unreachable!(),
                }
                let wait_ms = send_t0.elapsed().as_secs_f64() * 1000.0;
                if wait_ms >= DEMUX_PACKET_SEND_WAIT_WARN_MS {
                    emit_demux_packet_send_wait(
                        "video",
                        wait_ms,
                        queue_len_before,
                        VIDEO_PACKET_QUEUE_CAP,
                        packet_pts,
                        seek_serial,
                    );
                }
                break; // 1 パケット消費したらループ先頭でシークチェック
            } else if let Some(audio_idx) = audio_stream_idx_for_demux {
                if stream == audio_idx {
                    // Phase A: 音声 packet は decode せず audio decode thread に転送する。
                    // packet 段階の pre-decode preroll trim と sample-level trim は両方
                    // audio decode thread 側に移管した (= AudioControlMsg::Flush で渡した
                    // `trim_before_secs` を audio thread が `drop_before_secs` として保持)。
                    //
                    // `send` (blocking) を使う理由: packet 同士の順序を保ち、bounded queue が
                    // 満杯なら demux 側を一時 stall させて逆圧をかけるのが正しい
                    // (seek Flush は別 control channel で優先配送する)
                    // (audio_pkt_rx 側が止まっているのに packet を取り続けると memory が
                    // 無制限に膨らむ)。ただし stall 中も pending video overflow は drain
                    // する。precise seek では video 側の FirstFrameReady が Buffering を
                    // 抜ける条件なので、既に読めている video packet を audio back-pressure
                    // の後ろに取り残さない。
                    let packet_pts = audio_time_base_for_demux.and_then(|(tb_num, tb_den)| {
                        packet_timestamp(&packet)
                            .map(|pts| timeline.raw_to_media_secs((pts as f64) * tb_num / tb_den))
                    });
                    let seek_serial = demux_serial.packet_serial(&clock);
                    let queue_len_before = audio_pkt_tx.len();
                    let send_t0 = std::time::Instant::now();
                    match send_audio_packet_with_video_drain(
                        &audio_pkt_tx,
                        audio_packet_msg(packet, &demux_serial, &clock),
                        &clock,
                        &engine_state,
                        &cancel,
                        &mut pending_video_packets,
                        &mut pending_video_packet_bytes,
                        &video_pkt_tx,
                    ) {
                        DemuxPacketSend::Sent => {}
                        // cancel or video drain failure keeps the terminal path.
                        DemuxPacketSend::Cancelled => break 'outer,
                        DemuxPacketSend::SeekPending => continue 'outer,
                        DemuxPacketSend::AudioDisconnected => {
                            if cancel.load(Ordering::Acquire) {
                                break 'outer;
                            }
                            detach_audio_lane(
                                &mut audio_stream_idx_for_demux,
                                &mut audio_time_base_for_demux,
                                &clock,
                                audio_track_selection.as_deref(),
                                &mut pending_audio_inactive.lock().unwrap(),
                                &engine_event_tx,
                                video_stream_idx.is_some(),
                                &cancel,
                            );
                            if video_stream_idx.is_none() {
                                break 'outer;
                            }
                            crate::logger::log(
                                "[demux] audio lane lost during packet send; continuing video",
                            );
                            continue 'outer;
                        }
                    }
                    #[cfg(test)]
                    clock.wait_after_audio_packet_for_test();
                    let wait_ms = send_t0.elapsed().as_secs_f64() * 1000.0;
                    if wait_ms >= DEMUX_PACKET_SEND_WAIT_WARN_MS {
                        emit_demux_packet_send_wait(
                            "audio",
                            wait_ms,
                            queue_len_before,
                            AUDIO_PACKET_QUEUE_CAP,
                            packet_pts,
                            seek_serial,
                        );
                    }
                    break; // 1 パケット消費したらループ先頭でシークチェック
                }
            }
        }
        if !got_packet {
            if !pending_video_packets.is_empty() {
                sleep_video_pacing();
                continue;
            }
            // EOF or demux stall。先に seek 要求をチェック (race で EOF flag 立てる
            // 前に新シークが来ていれば即通常ループに戻る)。
            if clock.peek_seek_request_pending() {
                continue;
            }
            // EOF 確定。スレッドは終わらせず、cancel か新しい seek 要求が来るまで
            // idle ループで待つ。これで末尾停止後の re-seek / replay が
            // decoder 再生成なしで動作する。
            clock.notify_demux_exhausted();
            engine_event_tx.wake_ui();
            // Phase A: audio decode thread にも Eof を通知して残フレームを drain させる。
            // (= 末尾の音声を確実に出し切る。drain しないと数十 ms の音声が抜ける。)
            if audio_stream_idx_for_demux.is_some() {
                let _ = send_demux_msg_cancel_aware(
                    &audio_pkt_tx,
                    AudioPacketMsg::Eof {
                        serial: demux_serial.packet_serial(&clock),
                    },
                    &cancel,
                    "audio",
                    "eof",
                    AUDIO_PACKET_QUEUE_CAP,
                    &clock,
                    &engine_state,
                );
            }
            // Drain video codec and bwdif through their normal output path.
            // audio-only では video thread が無い (rx は drop 済み) ので送らない。
            if video_stream_idx.is_some() {
                let _ = send_demux_msg_cancel_aware(
                    &video_pkt_tx,
                    VideoPacketMsg::Eof {
                        serial: demux_serial.packet_serial(&clock),
                    },
                    &cancel,
                    "video",
                    "eof",
                    VIDEO_PACKET_QUEUE_CAP,
                    &clock,
                    &engine_state,
                );
            }
            loop {
                if cancel.load(Ordering::Acquire) {
                    crate::logger::log(format!("video decoder finished: {}", path.display()));
                    break 'outer;
                }
                if audio_stream_idx_for_demux.is_some()
                    && (observe_output_lane_end(&clock, &cancel) || clock.audio_worker_exited())
                {
                    detach_audio_lane(
                        &mut audio_stream_idx_for_demux,
                        &mut audio_time_base_for_demux,
                        &clock,
                        audio_track_selection.as_deref(),
                        &mut pending_audio_inactive.lock().unwrap(),
                        &engine_event_tx,
                        video_stream_idx.is_some(),
                        &cancel,
                    );
                    if video_stream_idx.is_none() {
                        break 'outer;
                    }
                }
                retry_audio_inactive(
                    &mut pending_audio_inactive.lock().unwrap(),
                    &engine_event_tx,
                );
                if pending_audio_inactive.lock().unwrap().is_none() {
                    if let Some((pending_serial, pending_pts)) = pending_seek_completed {
                        if pending_serial != clock.current_seek_serial() {
                            pending_seek_completed = None;
                        } else if engine_event_tx
                            .try_send(crate::video::engine::EngineEvent::Decoder(
                                crate::video::engine::state::DecoderEvent::SeekCompleted {
                                    epoch: pending_serial,
                                    actual_pts: pending_pts,
                                },
                            ))
                            .is_ok()
                        {
                            pending_seek_completed = None;
                        }
                    }
                }
                if clock.peek_seek_request_pending() {
                    clock.clear_demux_exhausted();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    // Phase A/B: 終了時の cleanup。各 channel sender を drop → channel disconnect →
    // 各 decode thread の recv() が Err で抜け → exit → join。
    // 順序: audio を先に join (= cpal stream の bookkeeping を Drop より前に
    // 完了させたい)、次に video。
    drop(audio_pkt_tx);
    drop(audio_ctl_tx);
    if let Some(handle) = audio_decode_handle {
        if let Err(e) = handle.join() {
            crate::logger::log(format!("video-audio-decode thread panicked: {e:?}"));
        }
    }
    drop(video_pkt_tx);
    drop(video_ctl_tx);
    // audio-only では video decode thread を spawn していない (= None)。
    if let Some(handle) = video_decode_handle {
        if let Err(e) = handle.join() {
            crate::logger::log(format!("video-decode thread panicked: {e:?}"));
        }
    }
}

/// Phase B: 動画 decode + (HW D3D11VA GPU blit / SW swscale) + pacing + VideoFrame
/// 送出を担う独立スレッド。
///
/// 旧 `run_decoder` の動画 packet 処理ブロック (~450 行) を、`video_pkt_rx` /
/// `video_ctl_rx` から受け取った [`VideoPacketMsg`] / [`VideoControlMsg`] を
/// 処理する形に再構成したもの。
///
/// 呼び出し元 (= demux thread) は動画 packet を `video_pkt_tx` に enqueue する
/// だけで、`video_tx` (bounded=24) が満杯のときも自スレッドはブロックしない
/// (= drop してカウンタ加算)。`video_pkt_rx` (small bounded queue) は demux ↔ video decode
/// の逆圧経路として機能する。
///
/// シーク時は demux 側が `VideoControlMsg::Flush { serial, trim_before_secs, frame_step }`
/// を control channel に送る。この thread は `Flush` 受領で内部 decoder を
/// `flush()` し、`current_seek_serial` / `drop_before_secs` / `post_seek_frame_sent`
/// をリセットする。`drop_before_secs` には `trim_before_secs` が入り、target 前の
/// frame はすべて drop する。frame-step seek では `drop_before_secs` を使わず、
/// decoded PTS を見ながら base の直前または直後の 1 枚だけを送出する。
///
/// EOF drains the codec followed by bwdif. Both use the ordinary selection,
/// pacing and enqueue path, so the temporal filter's last frame is presented too.
#[allow(clippy::too_many_arguments)]
fn run_video_decode(
    // **Drop order 注意** (Codex P1 2026-05-16): `gpu_video_device` を **最初** に宣言し、
    // 関数 return / panic 時に「逆生成順」で drop されるとき **最後** に落ちるようにする。
    // Rust の関数パラメータは宣言順に作成され、reverse-creation-order で drop される
    // ため、宣言順を `gpu_video_device → hw_format_probe → video_decoder → hw_device → ...`
    // にすると、実 drop 順は `... → hw_device → video_decoder → hw_format_probe
    // → gpu_video_device` になる。
    //
    // `video_decoder` の `AVCodecContext` は内部で `av_buffer_ref(hw_device_ctx)` 経由で
    // `AVHWDeviceContext` への参照を保持しており、video_decoder.drop の中で
    // `avcodec_free_context` が走るまで release されない。FFmpeg の D3D11VA cleanup は
    // この最終 free 時点で内部 hwframes 等の teardown で **lock/unlock callback を呼びうる**
    // (`hwcontext_d3d11va.h` の docstring 「lock also protect access to the internal staging
    // texture」より)。callback は `GpuVideoDevice::d3d_lock` (= CRITICAL_SECTION) を握りに
    // 行くので、その時点で Arc が drop されて CS が DeleteCriticalSection 済みだと UB。
    //
    // 旧並び (`video_decoder` を最初に宣言) では gpu_video_device Arc が先に drop され、
    // 最後の Arc だった場合に CS が削除された状態で video_decoder.drop が FFmpeg teardown を
    // 起動する経路があった。本並びでその race を構造的に防ぐ。
    #[cfg(windows)] gpu_video_device: Option<
        std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    >,
    mut hw_format_probe: Option<Arc<HwFormatProbeState>>,
    mut video_decoder: ffmpeg_the_third::decoder::Video,
    mut hw_device: Option<HwDevice>,
    video_params: ffmpeg_the_third::codec::Parameters,
    codec_id: ffmpeg_the_third::codec::Id,
    video_pkt_rx: Receiver<VideoPacketMsg>,
    video_ctl_rx: Receiver<VideoControlMsg>,
    video_tx: Sender<VideoFrame>,
    mut video_tap: VideoTapProducer,
    clock: Arc<AvClock>,
    cancel: Arc<AtomicBool>,
    engine_state: Arc<std::sync::atomic::AtomicU8>,
    engine_event_tx: crate::video::EngineEventSender,
    skipped_frame_count: Arc<std::sync::atomic::AtomicU64>,
    dst_w: u32,
    dst_h: u32,
    video_tb_num_i32: i32,
    video_tb_den_i32: i32,
    video_tb_num: f64,
    video_tb_den: f64,
    timeline: MediaTimeline,
    video_fps_num: u32,
    video_fps_den: u32,
    video_sar_num: u32,
    video_sar_den: u32,
    video_orientation: VideoOrientation,
    hw_active_initially: bool,
    deinterlace_control: Arc<super::DeinterlaceControl>,
    stream_interlaced: bool,
    dynamic: Arc<VideoDynamicState>,
) {
    use ffmpeg::format::Pixel;
    use ffmpeg::software::scaling::{Context as ScaleContext, Flags as ScaleFlags};
    use ffmpeg::util::frame::video::Video;
    use ffmpeg_the_third as ffmpeg;

    // LIVE_VIDEO_DECODE_THREADS の生存範囲を関数全体に揃える RAII guard。関数 return /
    // panic / 早期 return すべてで Drop が走り、`-1` が確実に発火する。fast-swap 側は
    // 本カウンタを参照して連射時の HW decoder 同時起動数を上限で抑える
    // (try_start_native_video_fast_swap 参照)。
    let _alive_guard = VideoDecodeAliveGuard::new();

    let mut scaler: Option<ScaleContext> = None;
    let mut scaler_key: Option<(Pixel, u32, u32)> = None;
    let mut deinterlace = deinterlace_control.mode();
    let mut deinterlacer: Option<BwdifFilter> = None;
    let mut deinterlace_failure_logged = false;
    let mut deinterlace_cpu_fallback_logged = false;
    // デインターレース設定が `Off` なら最初から Inactive。それ以外は最初の bwdif
    // 判定までは Pending のまま (= 起動直後・seek 直後の誤表示回避)。
    if !deinterlace.is_enabled() {
        dynamic
            .deinterlace_status
            .store(DEINT_STATUS_INACTIVE, Ordering::Release);
    }
    let mut first_frame_event_logged = false;
    let mut first_frame_delivered = false;
    let mut current_seek_serial: u64 = 0;
    let mut drop_before_secs: Option<f64> = None;
    let mut post_seek_frame_sent: bool = true;
    let mut last_enqueued_pts: f64 = 0.0;
    let mut stale_drop_burst_count: u64 = 0;
    let mut first_packet_logged_for_serial: Option<u64> = None;
    let mut preroll_drop_count: u64 = 0;
    let mut preroll_reached_logged_for_serial: Option<u64> = None;
    let mut observed_hw_frames_ctx: Vec<usize> = Vec::new();
    let mut pause_park_last_log: Option<std::time::Instant> = None;
    let mut post_seek_tx_full_last_log: Option<std::time::Instant> = None;
    let mut frame_step_decode: Option<FrameStepDecodeState> = None;
    let mut frame_step_abort_discard_serial: Option<u64> = None;
    let new_nonref_skip = || {
        #[cfg(test)]
        if dynamic
            .nonref_skip_disabled_for_test
            .load(Ordering::Acquire)
        {
            return super::nonref_skip::NonrefSkip::Disabled;
        }
        super::nonref_skip::NonrefSkip::for_decoder(&video_params)
    };
    let mut nonref_skip = new_nonref_skip();
    let mut nonref_skip_requested_packets = 0u64;
    // `send_packet` 連続失敗カウンタ (Codex 解析 2026-05-15)。
    // GPU resource pressure で D3D11 surface 取得が失敗した場合などに
    // `avcodec_send_packet` が AVERROR(ENOSYS) 等を返し続ける。旧コードは `continue`
    // で全パケットを流していたため、1 動画につきエラーログが数千回 (実測 4158 回)
    // 出て decode が永遠に進まなかった。
    // `get_hw_format` が D3D11 を候補に出さなかったケースは、最初のフレーム前に限り
    // FFmpeg のストリーム互換性判定として扱い、下の send_packet error branch で SW を
    // 1 回だけ開き直す。
    // 連続 N 回**致命**失敗で thread を exit させ、LIVE_VIDEO_DECODE_THREADS を減らして
    // 上位の throttle 判定が正しく機能するようにする。1 個 decode 成功 (= receive_frame
    // 1 枚以上) でリセット。**EAGAIN は致命ではない** (decoder 内部 buffer が満杯で
    // 「先に receive_frame で drain しろ」の意味、Codex P1 2026-05-15) のでカウンタを
    // 触らず、packet を `pending_resend_packet` に保持して次 iteration で再送する。
    const MAX_CONSECUTIVE_SEND_PACKET_ERRORS: u32 = 5;
    let mut consecutive_send_packet_errors: u32 = 0;
    let mut recoverable_invalid_data_packets: u64 = 0;
    let mut hw_format_sw_fallback_attempted = false;
    let mut hw_format_sw_fallback_active = false;
    let mut hw_invalid_data_sw_fallback_attempted = false;
    // pending packet には保存時の seek serial を attach する (Codex P1 2026-05-15)。
    // 消費前に `clock.current_seek_serial()` および local `current_seek_serial` と
    // 一致するか確認し、seek が進行中 (= live serial が先行) なら packet を破棄して
    // 通常 recv 経路に戻る (= Flush を確実に処理する)。
    let mut pending_resend_packet: Option<(u64, ffmpeg_the_third::Packet)> = None;

    // First-frame watchdog (Codex B 助言 2026-05-15): 規定時間内に最初の frame が
    // `video_tx` に届かない場合、decoder が hung していると判定して `set_decode_failed(true)`
    // + thread exit する。これにより:
    //   1. UI が「準備中」のまま無期限固着するのを防ぐ (上位で decode_failed を polling)
    //   2. `LIVE_VIDEO_DECODE_THREADS` カウンタが解放され、後続の動画 open が通る
    //   3. 旧 video_ctl_rx / video_pkt_rx が `select!` で永久 block しても回避可能
    //      (= recv に timeout を入れた)
    //
    // ConsecPressureCounter は ResourcePressure 連続発生時の fail-fast 用 (Codex 4)。
    const FIRST_FRAME_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
    const RECV_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
    const MAX_CONSECUTIVE_RESOURCE_PRESSURE: u32 = 60;
    let mut watchdog_start = std::time::Instant::now();
    let mut consecutive_resource_pressure: u32 = 0;

    'outer: loop {
        if let Some(status) = reconcile_deinterlace_mode(
            &mut deinterlace,
            deinterlace_control.mode(),
            &mut deinterlacer,
            &mut deinterlace_failure_logged,
        ) {
            dynamic.deinterlace_status.store(status, Ordering::Release);
            crate::logger::log(format!(
                "video deinterlace: mode changed to {:?}",
                deinterlace
            ));
        }
        if cancel.load(Ordering::Acquire) {
            break;
        }
        // EAGAIN で前回 send が拒否された packet があれば、新規 recv より優先して再送に
        // 回す (Codex P1 2026-05-15)。ただし下記のいずれかなら破棄して recv 経路へ:
        //   1. local `current_seek_serial` と pending serial が不一致 (本来起き得ない
        //      だが defensive)
        //   2. `clock.current_seek_serial()` が local より先行 = seek 要求が UI 側で
        //      発火済 (request_seek で先 increment、Flush は demux 経由で遅れて到着)。
        //      この場合 pending を保持したまま再送すると stale packet を flush 前の
        //      decoder に注ぎ込み、seek 後に古いフレームが混ざるリスクがある。
        // 通常 recv 経路に戻すと、ctl_rx に積まれた Flush が既存の match arm で
        // 処理されて `current_seek_serial` が追い付く。
        // First-frame watchdog (Codex B 2026-05-15): まだ first frame が video_tx に
        // 届いていない場合、
        // 経過時間が FIRST_FRAME_TIMEOUT を超えていたら decode_failed を立てて exit する。
        // 旧 thread が `recv` で永久ブロックして `LIVE_VIDEO_DECODE_THREADS` を詰める症状の
        // 対策 (= 実機 2026-05-15 で live_count=4 まで累積した固着の根本対策)。
        if !first_frame_delivered && watchdog_start.elapsed() >= FIRST_FRAME_TIMEOUT {
            crate::logger::log(format!(
                "[video-decode] first-frame watchdog timeout after {:.1}s, exiting thread",
                watchdog_start.elapsed().as_secs_f64()
            ));
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "video_decode",
                    "first_frame_timeout",
                    None,
                    current_seek_serial,
                    &[(
                        "elapsed_secs",
                        serde_json::Value::from(watchdog_start.elapsed().as_secs_f64()),
                    )],
                );
            }
            clock.set_decode_failed(true);
            engine_event_tx.wake_ui();
            break 'outer;
        }

        let packet = if let Some((pending_serial, p)) = pending_resend_packet.take() {
            let live_serial = clock.current_seek_serial();
            if pending_serial != current_seek_serial || pending_serial != live_serial {
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "video_decode",
                        "pending_packet_dropped_for_seek",
                        None,
                        current_seek_serial,
                        &[
                            (
                                "pending_serial",
                                serde_json::Value::from(pending_serial as i64),
                            ),
                            ("live_serial", serde_json::Value::from(live_serial as i64)),
                        ],
                    );
                }
                // pending は take() で既に破棄済。continue で recv 経路に流れて Flush を処理。
                continue;
            }
            Some(p)
        } else {
            // recv は timeout 付きで呼ぶ。timeout で抜けた場合は watchdog + cancel チェックの
            // ために 'outer の頭に戻る (= packet 待ちで永久ブロックさせない)。
            let msg = match recv_video_decode_input_with_timeout(
                &video_ctl_rx,
                &video_pkt_rx,
                RECV_TIMEOUT,
            ) {
                Some(Some(m)) => m,
                Some(None) => continue, // timeout → watchdog 再評価
                None => break,          // demux thread exited → channel disconnect
            };
            match msg {
                VideoDecodeInput::Control(VideoControlMsg::Flush {
                    serial,
                    trim_before_secs,
                    frame_step,
                }) => {
                    if stale_drop_burst_count > 0 {
                        crate::logger::log(format!(
                            "[video-decode] stale packet burst drained before flush: count={stale_drop_burst_count} next_serial={serial} live_serial={}",
                            clock.current_seek_serial()
                        ));
                        stale_drop_burst_count = 0;
                    }
                    let prev_serial = current_seek_serial;
                    let engine_st = engine_state.load(Ordering::Acquire);
                    crate::logger::log(format!(
                        "[video-decode] flush received: serial={serial} prev_serial={prev_serial} trim_before={trim_before_secs:?} frame_step={frame_step:?} pkt_rx_len={} video_tx_len={} engine_state={}",
                        video_pkt_rx.len(),
                        video_tx.len(),
                        engine_state_code_name(engine_st)
                    ));
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "video",
                            "flush_received",
                            None,
                            0,
                            &[
                                ("serial", serde_json::Value::from(serial as i64)),
                                ("prev_serial", serde_json::Value::from(prev_serial as i64)),
                                (
                                    "trim_before",
                                    trim_before_secs
                                        .map(serde_json::Value::from)
                                        .unwrap_or(serde_json::Value::Null),
                                ),
                                (
                                    "pkt_rx_len",
                                    serde_json::Value::from(video_pkt_rx.len() as i64),
                                ),
                                (
                                    "video_tx_len",
                                    serde_json::Value::from(video_tx.len() as i64),
                                ),
                                (
                                    "engine_state",
                                    serde_json::Value::from(engine_state_code_name(engine_st)),
                                ),
                            ],
                        );
                    }
                    video_decoder.flush();
                    current_seek_serial = serial;
                    // seek 後は古い serial の packet を再送しない。EAGAIN で保持していた
                    // packet があれば破棄 (Codex P1 2026-05-15)。
                    pending_resend_packet = None;
                    consecutive_send_packet_errors = 0;
                    recoverable_invalid_data_packets = 0;
                    // bwdif keeps a tiny temporal window. Drop it on seek so the
                    // first post-seek frame cannot be compared with pre-seek data.
                    deinterlacer = None;
                    // seek 直後は次の bwdif 判定が走るまで状態が確定しない。Failed は
                    // 永続するので保持、それ以外は Pending に戻して UI の「待機中」
                    // 表示を一時的に避ける。
                    if !deinterlace_failure_logged && deinterlace.is_enabled() {
                        dynamic
                            .deinterlace_status
                            .store(DEINT_STATUS_PENDING, Ordering::Release);
                    }
                    drop_before_secs = trim_before_secs;
                    frame_step_decode = frame_step.map(FrameStepDecodeState::new);
                    frame_step_abort_discard_serial = None;
                    nonref_skip_requested_packets = 0;
                    #[cfg(test)]
                    dynamic
                        .nonref_skip_requested_for_test
                        .store(0, Ordering::Release);
                    #[cfg(test)]
                    dynamic
                        .nonref_decoded_frames_for_test
                        .store(0, Ordering::Release);
                    first_packet_logged_for_serial = None;
                    preroll_drop_count = 0;
                    preroll_reached_logged_for_serial = None;
                    pause_park_last_log = None;
                    post_seek_tx_full_last_log = None;
                    // trim_before / frame-step あり → target 到達 frame を post-seek 1 枚目として待つ。
                    post_seek_frame_sent =
                        drop_before_secs.is_none() && frame_step_decode.is_none();
                    continue;
                }
                VideoDecodeInput::Packet(VideoPacketMsg::Eof { serial }) => {
                    if !packet_matches_seek(serial, current_seek_serial, &clock) {
                        continue;
                    }
                    crate::logger::log(format!(
                        "[video-decode] EOF drain: serial={current_seek_serial}"
                    ));
                    None
                }
                VideoDecodeInput::Packet(VideoPacketMsg::Packet { serial, packet }) => {
                    let live_seek_serial = clock.current_seek_serial();
                    if !packet_matches_seek(serial, current_seek_serial, &clock) {
                        stale_drop_burst_count = stale_drop_burst_count.saturating_add(1);
                        if crate::perf::is_enabled() {
                            let reason = if serial != live_seek_serial {
                                "live_seek_advanced"
                            } else {
                                "decoder_serial_mismatch"
                            };
                            crate::perf::event(
                                "video",
                                "stale_packet_drop",
                                None,
                                0,
                                &[
                                    ("reason", serde_json::Value::from(reason)),
                                    ("packet_serial", serde_json::Value::from(serial as i64)),
                                    (
                                        "decoder_serial",
                                        serde_json::Value::from(current_seek_serial as i64),
                                    ),
                                    (
                                        "live_serial",
                                        serde_json::Value::from(live_seek_serial as i64),
                                    ),
                                ],
                            );
                        }
                        continue;
                    }
                    if stale_drop_burst_count > 0 {
                        crate::logger::log(format!(
                            "[video-decode] stale packet burst ended: count={stale_drop_burst_count} serial={serial} live_serial={live_seek_serial} pkt_rx_len={}",
                            video_pkt_rx.len()
                        ));
                        stale_drop_burst_count = 0;
                    }
                    if first_packet_logged_for_serial != Some(serial) {
                        let packet_pts = packet_timestamp(&packet).map(|pts| {
                            timeline.raw_to_media_secs((pts as f64) * video_tb_num / video_tb_den)
                        });
                        crate::logger::log(format!(
                            "[video-decode] first packet for serial={serial}: pts={packet_pts:?} pkt_rx_len={} video_tx_len={}",
                            video_pkt_rx.len(),
                            video_tx.len()
                        ));
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "video",
                                "first_packet_for_serial",
                                None,
                                0,
                                &[
                                    ("serial", serde_json::Value::from(serial as i64)),
                                    (
                                        "packet_pts",
                                        packet_pts
                                            .map(serde_json::Value::from)
                                            .unwrap_or(serde_json::Value::Null),
                                    ),
                                    (
                                        "pkt_rx_len",
                                        serde_json::Value::from(video_pkt_rx.len() as i64),
                                    ),
                                    (
                                        "video_tx_len",
                                        serde_json::Value::from(video_tx.len() as i64),
                                    ),
                                ],
                            );
                        }
                        first_packet_logged_for_serial = Some(serial);
                    }
                    Some(packet)
                }
            }
        };

        let send_t0 = std::time::Instant::now();
        let draining_eof = packet.is_none();
        let mut codec_eof_sent = false;
        if let Some(packet) = packet {
            // Inspect every accepted configuration candidate, even during ordinary
            // playback or when this particular packet cannot be skipped.
            nonref_skip.observe_packet(
                codec_id,
                super::nonref_skip::extradata(&video_params),
                &packet,
            );
            let current_deinterlace = deinterlace_control.mode();
            let skip_nonref = skip_nonref_packet(
                nonref_skip,
                deinterlacer.is_some()
                    || current_deinterlace != deinterlace
                    || should_try_deinterlace(
                        current_deinterlace,
                        dynamic.interlace_detected.load(Ordering::Acquire),
                        stream_interlaced,
                        deinterlace_failure_logged,
                    ),
                packet.pts().map(|pts| {
                    timeline.raw_to_media_secs(pts as f64 * video_tb_num / video_tb_den)
                }),
                drop_before_secs,
                frame_step_decode.as_ref(),
            );
            // FFmpeg snapshots skip_frame for each accepted packet. Reapply it
            // even after EAGAIN and after opening a replacement decoder.
            unsafe {
                (*video_decoder.as_mut_ptr()).skip_frame = if skip_nonref {
                    ffmpeg::ffi::AVDiscard::AVDISCARD_NONREF
                } else {
                    ffmpeg::ffi::AVDiscard::AVDISCARD_DEFAULT
                };
            }
            if let Err(e) = video_decoder.send_packet(&packet) {
                // EAGAIN は致命ではない — decoder 内部の output buffer が満杯で
                // 「先に receive_frame で drain しろ」の意味 (Codex P1 2026-05-15)。
                // packet を `pending_resend_packet` に保持して、この iteration で
                // receive_frame ループに進んで drain し、次 iteration の頭で再送する。
                let is_eagain = matches!(
                    &e,
                    ffmpeg::Error::Other { errno } if *errno == EAGAIN_ERRNO
                );
                if is_eagain {
                    // serial を attach して保存。次 iteration の頭で seek mismatch check が
                    // 入り、stale な再送を防ぐ (Codex P1 2026-05-15)。
                    pending_resend_packet = Some((current_seek_serial, packet));
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "video_decode",
                            "send_packet_eagain",
                            None,
                            current_seek_serial,
                            &[],
                        );
                    }
                    // 致命系カウンタは触らない。受信ループに進む (drain) — `packet` を
                    // 使わないので borrow は終わっている。
                } else {
                    if hw_device.is_some()
                        && should_retry_sw_after_hw_format_refusal(
                            hw_active_initially,
                            first_frame_delivered,
                            hw_format_sw_fallback_attempted,
                            hw_format_probe.as_deref(),
                        )
                    {
                        hw_format_sw_fallback_attempted = true;
                        let (callbacks, d3d11_offered, d3d11_refused) =
                            hw_format_probe.as_deref().map_or((0, 0, 0), |probe| {
                                (
                                    probe.callback_count(),
                                    probe.d3d11_offered_count(),
                                    probe.d3d11_refused_count(),
                                )
                            });
                        crate::logger::log(format!(
                            "[video-decode] get_format did not offer D3D11 before first frame; reopening SW decoder: codec={} send_packet_err={e} callbacks={callbacks} d3d11_offered={d3d11_offered} d3d11_refused={d3d11_refused}",
                            codec_id.name()
                        ));
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "video_decode",
                                "hw_format_sw_retry",
                                None,
                                current_seek_serial,
                                &[
                                    ("codec", serde_json::Value::from(codec_id.name())),
                                    ("callbacks", serde_json::Value::from(callbacks as i64)),
                                    (
                                        "d3d11_offered",
                                        serde_json::Value::from(d3d11_offered as i64),
                                    ),
                                    (
                                        "d3d11_refused",
                                        serde_json::Value::from(d3d11_refused as i64),
                                    ),
                                ],
                            );
                        }
                        let reopened_result = {
                            #[cfg(windows)]
                            {
                                open_video_decoder_with_candidates(
                                    &video_params,
                                    codec_id,
                                    false,
                                    gpu_video_device.as_ref(),
                                )
                            }
                            #[cfg(not(windows))]
                            {
                                open_video_decoder_with_candidates(&video_params, codec_id, false)
                            }
                        };
                        match reopened_result {
                            Ok(reopened) => {
                                let decoder_name = reopened.decoder_name.clone();
                                let new_hw_probe = reopened.hw_probe.clone();
                                // Drop the old decoder while the old get_format probe and HW
                                // device reference are still alive, then release the HW side.
                                video_decoder = reopened.decoder;
                                nonref_skip = new_nonref_skip();
                                hw_format_probe = reopened.hw_format_probe;
                                hw_device = reopened.hw_device;
                                hw_format_sw_fallback_active = true;
                                consecutive_send_packet_errors = 0;
                                watchdog_start = std::time::Instant::now();
                                pending_resend_packet = Some((current_seek_serial, packet));
                                crate::logger::log(format!(
                                    "[video-decode] SW decoder reopened after get_format refusal: codec={} decoder={decoder_name} d3d11va_supported={} d3d11va_config={}",
                                    codec_id.name(),
                                    new_hw_probe.d3d11va_supported,
                                    new_hw_probe.d3d11va_config
                                ));
                                continue;
                            }
                            Err(open_err) => {
                                crate::logger::log(format!(
                                    "[video-decode] SW decoder reopen failed after get_format refusal: codec={} err={open_err}",
                                    codec_id.name()
                                ));
                            }
                        }
                    }
                    let recoverable_invalid_data =
                        is_recoverable_send_packet_invalid_data(&e, first_frame_delivered);
                    if recoverable_invalid_data
                        && hw_device.is_some()
                        && !hw_invalid_data_sw_fallback_attempted
                    {
                        hw_invalid_data_sw_fallback_attempted = true;
                        crate::logger::log(format!(
                            "[video-decode] HW send_packet returned InvalidData after first frame; reopening SW decoder: codec={}",
                            codec_id.name()
                        ));
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "video_decode",
                                "hw_invalid_data_sw_retry",
                                None,
                                current_seek_serial,
                                &[("codec", serde_json::Value::from(codec_id.name()))],
                            );
                        }
                        let reopened_result = {
                            #[cfg(windows)]
                            {
                                open_video_decoder_with_candidates(
                                    &video_params,
                                    codec_id,
                                    false,
                                    gpu_video_device.as_ref(),
                                )
                            }
                            #[cfg(not(windows))]
                            {
                                open_video_decoder_with_candidates(&video_params, codec_id, false)
                            }
                        };
                        match reopened_result {
                            Ok(reopened) => {
                                let decoder_name = reopened.decoder_name.clone();
                                let new_hw_probe = reopened.hw_probe.clone();
                                video_decoder = reopened.decoder;
                                nonref_skip = new_nonref_skip();
                                hw_format_probe = reopened.hw_format_probe;
                                hw_device = reopened.hw_device;
                                hw_format_sw_fallback_active = true;
                                consecutive_send_packet_errors = 0;
                                recoverable_invalid_data_packets = 0;
                                watchdog_start = std::time::Instant::now();
                                pending_resend_packet = Some((current_seek_serial, packet));
                                scaler = None;
                                scaler_key = None;
                                deinterlacer = None;
                                crate::logger::log(format!(
                                    "[video-decode] SW decoder reopened after runtime InvalidData: codec={} decoder={decoder_name} d3d11va_supported={} d3d11va_config={}",
                                    codec_id.name(),
                                    new_hw_probe.d3d11va_supported,
                                    new_hw_probe.d3d11va_config
                                ));
                                continue;
                            }
                            Err(open_err) => {
                                crate::logger::log(format!(
                                    "[video-decode] SW decoder reopen failed after runtime InvalidData: codec={} err={open_err}",
                                    codec_id.name()
                                ));
                            }
                        }
                    }
                    if recoverable_invalid_data {
                        recoverable_invalid_data_packets =
                            recoverable_invalid_data_packets.saturating_add(1);
                        if recoverable_invalid_data_packets <= 5
                            || recoverable_invalid_data_packets % 100 == 0
                        {
                            crate::logger::log(format!(
                                "[video-decode] skipped InvalidData packet after first frame: count={recoverable_invalid_data_packets} pkt_rx_len={} video_tx_len={}",
                                video_pkt_rx.len(),
                                video_tx.len()
                            ));
                        }
                        if crate::perf::is_enabled()
                            && (recoverable_invalid_data_packets <= 5
                                || recoverable_invalid_data_packets % 100 == 0)
                        {
                            crate::perf::event(
                                "video_decode",
                                "invalid_data_packet_skipped",
                                None,
                                current_seek_serial,
                                &[(
                                    "count",
                                    serde_json::Value::from(
                                        recoverable_invalid_data_packets as i64,
                                    ),
                                )],
                            );
                        }
                        continue;
                    }
                    // 致命系: ENOSYS / EINVAL / External 等。連続失敗で thread を exit。
                    consecutive_send_packet_errors += 1;
                    crate::logger::log(format!(
                        "video send_packet: {e} (consecutive_errors={consecutive_send_packet_errors})"
                    ));
                    if consecutive_send_packet_errors >= MAX_CONSECUTIVE_SEND_PACKET_ERRORS {
                        // HW decode が runtime に壊れている (D3D11 は候補に出たが GPU resource
                        // pressure で内部 surface 取得が連続失敗、等) と判断して decode thread
                        // を exit させる。ここでは SW フォールバックしない (ユーザーポリシー)。
                        // 上位は frame が来ないので「準備中」のままになるが、`LIVE_VIDEO_DECODE_THREADS` の
                        // カウンタが減るので throttle が正しく機能し、他動画への navigation は
                        // 通る (= UI 全体は固まらない、Codex 解析 2026-05-15 反映)。
                        // `AvClock::set_decode_failed(true)` で上位 UI に伝える (Codex P2)。
                        crate::logger::log(format!(
                            "[video-decode] send_packet exhausted: {consecutive_send_packet_errors} consecutive errors, exiting thread"
                        ));
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "video_decode",
                                "send_packet_exhausted",
                                None,
                                current_seek_serial,
                                &[(
                                    "consecutive_errors",
                                    serde_json::Value::from(consecutive_send_packet_errors as i64),
                                )],
                            );
                        }
                        clock.set_decode_failed(true);
                        engine_event_tx.wake_ui();
                        break 'outer;
                    }
                    continue;
                }
            } else {
                // packet 投入成功 → 致命系 counter リセット (EAGAIN は前段で別管理)。
                if skip_nonref {
                    nonref_skip_requested_packets += 1;
                    #[cfg(test)]
                    dynamic
                        .nonref_skip_requested_for_test
                        .store(nonref_skip_requested_packets, Ordering::Release);
                }
                consecutive_send_packet_errors = 0;
                recoverable_invalid_data_packets = 0;
            }
        // EAGAIN 経路または送信成功時は receive_frame ループに進む。
        // 1 枚でも取れたら error カウンタは更にリセット (= 後段の receive ループ内で行う)。
        // `avcodec_send_packet` は HW decode 経路で D3D11 device context を内部使用する。
        // fast-swap 連射時に複数 decoder + presenter blit が同 context を並行使用すると
        // driver 内で hard-stuck する事象があった (D3D11VA context 直列化で対策済み)。
        // 万一再発したときに「send_packet がどれだけ遅い/止まっているか」を切り分け
        // られるよう、20ms 超の send_packet は perf event で記録 (Codex 助言)。
        // 健全な HW decode は通常 < 5ms なので、20ms 超は contention の兆候。
        // 100ms 超は従来通り logger にも 1 行警告を残す (運用時の grep 用)。
        } else {
            // No packet-local discard policy for EOF drain.
            unsafe {
                (*video_decoder.as_mut_ptr()).skip_frame =
                    ffmpeg::ffi::AVDiscard::AVDISCARD_DEFAULT;
            }
            match video_decoder.send_eof() {
                Ok(()) | Err(ffmpeg::Error::Eof) => codec_eof_sent = true,
                Err(ffmpeg::Error::Other { errno }) if errno == EAGAIN_ERRNO => {}
                Err(error) => crate::logger::log(format!("video decoder EOF: {error}")),
            }
        }
        let send_packet_ms = send_t0.elapsed().as_secs_f64() * 1000.0;
        if send_packet_ms > 20.0 && crate::perf::is_enabled() {
            crate::perf::event(
                "video_decode",
                "slow_send_packet",
                None,
                current_seek_serial,
                &[
                    ("ms", serde_json::Value::from(send_packet_ms)),
                    (
                        "pkt_rx_len",
                        serde_json::Value::from(video_pkt_rx.len() as i64),
                    ),
                    (
                        "video_tx_len",
                        serde_json::Value::from(video_tx.len() as i64),
                    ),
                    (
                        "live_decoders",
                        serde_json::Value::from(
                            LIVE_VIDEO_DECODE_THREADS.load(Ordering::Acquire) as i64
                        ),
                    ),
                ],
            );
        }
        if send_packet_ms > 100.0 {
            crate::logger::log(format!(
                "[video-decode] slow send_packet: {send_packet_ms:.1}ms serial={current_seek_serial} \
                 pkt_rx_len={} video_tx_len={} live_decoders={}",
                video_pkt_rx.len(),
                video_tx.len(),
                LIVE_VIDEO_DECODE_THREADS.load(Ordering::Acquire),
            ));
        }
        let mut draining_filter = false;
        // A backward step returns its crossing frame to this receive loop only.
        let mut following_frame: Option<(Video, VideoReceiveOrigin)> = None;
        loop {
            let mut frame = Video::empty();
            let receive_origin = if let Some((following, origin)) = following_frame.take() {
                frame = following;
                origin
            } else if draining_filter {
                match deinterlacer.as_mut().map(BwdifFilter::receive) {
                    Some(Ok(Some(output))) => {
                        frame = output;
                        VideoReceiveOrigin::FilterDrain
                    }
                    Some(Err(error)) => {
                        crate::logger::log(format!("video deinterlace: EOF drain failed: {error}"));
                        dynamic
                            .deinterlace_status
                            .store(DEINT_STATUS_FAILED, Ordering::Release);
                        deinterlace_failure_logged = true;
                        break;
                    }
                    _ => break,
                }
            } else {
                if video_decoder.receive_frame(&mut frame).is_err() {
                    if draining_eof {
                        if !codec_eof_sent {
                            // EOF can be refused with EAGAIN until available codec
                            // output is consumed. Retry only at that boundary.
                            match video_decoder.send_eof() {
                                Ok(()) | Err(ffmpeg::Error::Eof) => {
                                    codec_eof_sent = true;
                                    continue;
                                }
                                Err(error) => crate::logger::log(format!(
                                    "video decoder EOF after drain: {error}"
                                )),
                            }
                        }
                        if let Some(filter) = deinterlacer.as_mut() {
                            if let Err(error) = filter.flush() {
                                crate::logger::log(format!(
                                    "video deinterlace: EOF flush failed: {error}"
                                ));
                                dynamic
                                    .deinterlace_status
                                    .store(DEINT_STATUS_FAILED, Ordering::Release);
                                deinterlace_failure_logged = true;
                                break;
                            }
                            draining_filter = true;
                            continue;
                        }
                    }
                    break;
                }
                // Observe only actual decoder output, including preroll and
                // frames that will never be published. The latch lives until reopen.
                #[cfg(test)]
                dynamic
                    .nonref_decoded_frames_for_test
                    .fetch_add(1, Ordering::Release);
                nonref_skip.observe_timestamp(
                    frame.pts(),
                    frame_best_effort_timestamp(unsafe { frame.as_ptr() }),
                );
                VideoReceiveOrigin::Decoded
            };
            let filter_output = receive_origin != VideoReceiveOrigin::Decoded;
            if let Some(status) = reconcile_deinterlace_mode(
                &mut deinterlace,
                deinterlace_control.mode(),
                &mut deinterlacer,
                &mut deinterlace_failure_logged,
            ) {
                dynamic.deinterlace_status.store(status, Ordering::Release);
                crate::logger::log(format!(
                    "video deinterlace: mode changed to {:?}",
                    deinterlace
                ));
            }
            // Temporal filtering needs every input, including the preroll and frames
            // before a frame-step target. Only its outputs may be selected/dropped.
            let select_after_filter = !filter_output
                && (deinterlacer.is_some()
                    || should_try_deinterlace(
                        deinterlace,
                        frame.is_interlaced(),
                        stream_interlaced,
                        deinterlace_failure_logged,
                    ));
            if cancel.load(Ordering::Acquire) {
                break 'outer;
            }
            // receive_frame が成功 = decoder は前進している。連続エラーカウンタを
            // リセットして transient な send_packet エラー (driver の一時的な
            // resource pressure 等) を許容する (Codex 助言 2026-05-15)。
            consecutive_send_packet_errors = 0;
            recoverable_invalid_data_packets = 0;
            let decode_ms = send_t0.elapsed().as_secs_f64() * 1000.0;
            let mut pts_secs = match video_frame_timestamp(&frame) {
                Some(pts) => timeline.raw_to_media_secs((pts as f64) * video_tb_num / video_tb_den),
                None if frame_step_decode.is_some() => {
                    frame = Video::empty();
                    continue;
                }
                None => 0.0,
            };
            let Some(mut frame) = discard_aborted_frame_step_output(
                frame,
                frame_step_abort_discard_serial,
                current_seek_serial,
            ) else {
                continue;
            };
            let mut frame_step_selected_this_frame = false;
            let mut frame_step_base_this_frame = 0.0;
            if !select_after_filter && frame_step_decode.is_some() {
                let selection = select_frame_step_output(
                    &mut frame_step_decode,
                    &mut frame,
                    pts_secs,
                    &mut frame_step_base_this_frame,
                );
                match selection {
                    FrameStepSelection::Selected(selected_pts, following) => {
                        following_frame = following.map(|frame| {
                            let origin = if filter_output {
                                VideoReceiveOrigin::RetainedFilterOutput
                            } else {
                                VideoReceiveOrigin::Decoded
                            };
                            (frame, origin)
                        });
                        pts_secs = selected_pts;
                        frame_step_selected_this_frame = true;
                        crate::logger::log(format!(
                            "[video-decode] frame-step selected: serial={current_seek_serial} pts={pts_secs:.6} nonref_skip_requested_packets={nonref_skip_requested_packets}"
                        ));
                        log_frame_step_nonref_count(
                            current_seek_serial,
                            pts_secs,
                            nonref_skip_requested_packets,
                        );
                    }
                    FrameStepSelection::Skip => continue,
                }
            }
            // post-seek preroll: target 前のフレームは描画しない
            if !select_after_filter && let Some(min) = drop_before_secs {
                if before_preroll_target(pts_secs, min) {
                    preroll_drop_count = preroll_drop_count.saturating_add(1);
                    if crate::perf::is_enabled()
                        && (preroll_drop_count == 1 || preroll_drop_count % 30 == 0)
                    {
                        crate::perf::event(
                            "video",
                            "preroll_drop",
                            None,
                            0,
                            &[
                                (
                                    "serial",
                                    serde_json::Value::from(current_seek_serial as i64),
                                ),
                                ("count", serde_json::Value::from(preroll_drop_count as i64)),
                                ("frame_pts", serde_json::Value::from(pts_secs)),
                                ("trim_before", serde_json::Value::from(min)),
                                (
                                    "pkt_rx_len",
                                    serde_json::Value::from(video_pkt_rx.len() as i64),
                                ),
                            ],
                        );
                    }
                    continue;
                } else {
                    if preroll_reached_logged_for_serial != Some(current_seek_serial) {
                        crate::logger::log(format!(
                            "[video-decode] preroll reached target: serial={current_seek_serial} dropped={preroll_drop_count} first_pts={pts_secs:.3} trim_before={min:.3} nonref_skip_requested_packets={nonref_skip_requested_packets} pkt_rx_len={} video_tx_len={}",
                            video_pkt_rx.len(),
                            video_tx.len()
                        ));
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "video",
                                "preroll_reached",
                                None,
                                0,
                                &[
                                    (
                                        "serial",
                                        serde_json::Value::from(current_seek_serial as i64),
                                    ),
                                    (
                                        "nonref_skip_requested_packets",
                                        serde_json::Value::from(nonref_skip_requested_packets),
                                    ),
                                    (
                                        "dropped",
                                        serde_json::Value::from(preroll_drop_count as i64),
                                    ),
                                    ("first_pts", serde_json::Value::from(pts_secs)),
                                    ("trim_before", serde_json::Value::from(min)),
                                    (
                                        "pkt_rx_len",
                                        serde_json::Value::from(video_pkt_rx.len() as i64),
                                    ),
                                    (
                                        "video_tx_len",
                                        serde_json::Value::from(video_tx.len() as i64),
                                    ),
                                ],
                            );
                        }
                        preroll_reached_logged_for_serial = Some(current_seek_serial);
                    }
                    // target に到達した。以降は pts >= target なので preroll guard を自然に
                    // 通過し、通常 frame として readiness に使われる。
                }
            }

            // mIV Remote video tap: this is the one point after decoded PTS / seek / preroll
            // selection and before the D3D11 GPU-vs-CPU presentation split. A D3D11 frame is
            // downloaded synchronously here so the queue never retains a decoder-pool surface;
            // SW frames use a shallow AVFrame ref. Stream-resolution swscale and encoding remain
            // in `stream::video_tap::VideoStreamEncoder`. With no active tap this returns before
            // cloning, readback, or allocation and the existing presentation path is intact.
            if receive_origin == VideoReceiveOrigin::RetainedFilterOutput
                || (!filter_output && (!select_after_filter || frame_step_decode.is_none()))
            {
                video_tap.try_publish(&frame, pts_secs, current_seek_serial);
            }

            // ── GPU 経路 (HW デコード + 共有 D3D11 device) ──
            // frame.format() == AV_PIX_FMT_D3D11 かつ mIV 側で GpuVideoDevice が
            // 利用可能な場合、av_hwframe_transfer_data + swscale を **完全に
            // スキップ** して、ID3D11VideoProcessor で直接 NV12→RGBA blit する。
            // 出力は NT 共有 ID3D11Texture2D で D3D11 native presenter へ渡される。
            #[cfg(windows)]
            if matches!(frame.format(), Pixel::D3D11) {
                let frame_hwframes_snapshot = d3d11va_hwframes_snapshot_from_frame(&frame);
                if let Some(snapshot) = frame_hwframes_snapshot.as_ref() {
                    if !observed_hw_frames_ctx.contains(&snapshot.ctx_ptr) {
                        observed_hw_frames_ctx.push(snapshot.ctx_ptr);
                        let decoder_snapshot =
                            d3d11va_hwframes_snapshot_from_decoder(&video_decoder);
                        emit_d3d11va_hwframes_event(
                            "observed",
                            "first_frame_for_hw_frames_ctx",
                            current_seek_serial,
                            Some(snapshot),
                            &[
                                ("codec", serde_json::Value::from(codec_id.name())),
                                (
                                    "decoder_hw_frames_ctx",
                                    serde_json::Value::from(
                                        decoder_snapshot
                                            .as_ref()
                                            .map_or(0u64, |s| s.ctx_ptr as u64),
                                    ),
                                ),
                                (
                                    "decoder_hw_frames_ctx_ref",
                                    serde_json::Value::from(
                                        decoder_snapshot
                                            .as_ref()
                                            .map_or(0u64, |s| s.ref_ptr as u64),
                                    ),
                                ),
                                ("dst_w", serde_json::Value::from(dst_w as i64)),
                                ("dst_h", serde_json::Value::from(dst_h as i64)),
                                (
                                    "observed_count",
                                    serde_json::Value::from(observed_hw_frames_ctx.len() as i64),
                                ),
                            ],
                        );
                    }
                }
                let deinterlace_wants_cpu = deinterlacer.is_some()
                    || should_try_deinterlace(
                        deinterlace,
                        frame.is_interlaced(),
                        stream_interlaced,
                        deinterlace_failure_logged,
                    );
                if deinterlace_wants_cpu {
                    if !deinterlace_cpu_fallback_logged {
                        crate::logger::log(
                            "video deinterlace: using CPU bwdif path for D3D11VA frames"
                                .to_string(),
                        );
                        deinterlace_cpu_fallback_logged = true;
                    }
                } else if let Some(gpu_dev) = gpu_video_device.as_ref() {
                    // Codex P2 (2026-05-10): GPU 経路 (D3D11VA + try_gpu_blit_path) は
                    // CPU bwdif 分岐に到達しない。Auto モードで progressive 素材の場合、
                    // ここで明示的に Inactive へ遷移させないと右パネルが「自動 - 確認中」の
                    // まま固まる。
                    if deinterlace.is_enabled() && !deinterlace_failure_logged {
                        let prev = dynamic.deinterlace_status.load(Ordering::Relaxed);
                        if prev != DEINT_STATUS_INACTIVE && prev != DEINT_STATUS_FAILED {
                            dynamic
                                .deinterlace_status
                                .store(DEINT_STATUS_INACTIVE, Ordering::Release);
                        }
                    }
                    match wait_before_gpu_output_allocation(
                        cancel.as_ref(),
                        clock.as_ref(),
                        engine_state.as_ref(),
                        &video_tx,
                        &video_pkt_rx,
                        current_seek_serial,
                        pts_secs,
                        post_seek_frame_sent,
                        first_frame_delivered,
                        &mut pause_park_last_log,
                        &mut post_seek_tx_full_last_log,
                    ) {
                        VideoOutputReadiness::Ready => {}
                        VideoOutputReadiness::NewSeekPending => continue 'outer,
                        VideoOutputReadiness::Cancelled => break 'outer,
                    }
                    match run_frame_step_gpu_output(
                        || {
                            try_gpu_blit_path(
                                gpu_dev,
                                &frame,
                                dst_w,
                                dst_h,
                                video_sar_num,
                                video_sar_den,
                                video_orientation,
                                pts_secs,
                                current_seek_serial,
                                &mut first_frame_event_logged,
                                hw_active_initially,
                                video_fps_num,
                                video_fps_den,
                            )
                        },
                        |e| e.is_resource_pressure(),
                        frame_step_selected_this_frame,
                        frame_step_base_this_frame,
                        &clock,
                        current_seek_serial,
                        &mut frame_step_abort_discard_serial,
                        &mut post_seek_frame_sent,
                        &cancel,
                        &engine_event_tx,
                    ) {
                        Ok(gpu_frame_out) => {
                            // GPU blit 自体は成功したので、ResourcePressure の連続カウントは
                            // ここで切る。video_tx が満杯で落ちる場合は別の back-pressure。
                            consecutive_resource_pressure = 0;
                            // ── デコーダのペーシング (GPU 経路) ──
                            // (詳細コメントは旧 run_decoder GPU 経路コメント参照、
                            //  Phase 8.K の PACE_LEAD=0.30 / post_seek_frame_sent /
                            //  SEEK_BURST_LEAD_MAX_SECS / generation race check 等)。
                            //
                            // **PDC-aware pacing** (2026-05-01, Codex 助言):
                            // VST3 plugin が PDC latency=N を報告したとき、video clock は
                            // N 秒遅れて進行する。pace_lead に `pdc_latency` を加えて
                            // VIDEO_QUEUE_LEAD_CAP_SECS で cap (= queue 過剰生産防止)。
                            //
                            // audio_buf は **actual buffer のみ** (= PDC は別 metric)。
                            // これにより cpal underrun 時 (= AudioBuffer 空) には audio_escape
                            // が確実に発動する。
                            //
                            // **微小 frame drop 修正** (2026-05-01, Codex 助言、追加修正):
                            // 旧: `audio_buf < AUDIO_CRITICAL_LO` で video frame の pace_lead
                            //     bypass を許可していた → PDC 大時に audio_buf が
                            //     構造的に低水位 (= 70-80ms) になり、bypass が常時発動して
                            //     queue を future frame で満杯にし、UI 表示 gap (= 微小スキップ)
                            //     を引き起こしていた
                            // 新: `pace_lead` bypass 条件は `ahead < SEEK_BURST_LEAD_MAX_SECS`
                            //     のみ (= seek/burst 直後の小ahead) に限定。actual audio low は
                            //     video frame の過剰生産で解決しない (= demux/audio decode は
                            //     別 thread)。
                            // 同時に AUDIO_SAFE_LO/HI を AudioBuffer cap (300ms) 前提の値に縮小
                            // (= VST 有効時の steady state 70-80ms で常時 escape にならないため)。
                            const PACE_LEAD_SECS: f64 = 0.30;
                            const AUDIO_SAFE_LO: f64 = 0.10; // 旧 0.25 (= cap 1.5s 時代)
                            const AUDIO_SAFE_HI: f64 = 0.20; // 旧 0.75 (= cap 300ms に整合)
                            const SEEK_BURST_LEAD_MAX_SECS: f64 = 0.20;
                            const AUDIO_CRITICAL_LO: f64 = 0.03; // 旧 0.08 (= 将来 audio 専用 emergency 用に保持)
                            let mut in_audio_escape = false;
                            let mut new_seek_pending = false;
                            // Phase 9.C (2026-04-30): pause-park。旧コードは
                            // `while !cancel && clock.is_playing()` で pause 時に loop が
                            // 抜けて try_send に落ち、decoder が HW デコード上限速度で
                            // バーストして video_tx (cap=24) を溢れさせていた
                            // (実測: 261 dropped_full / セッション)。
                            //
                            // Phase 9.D (2026-04-30 fixup): park 条件を
                            // `engine_state in [PAUSED, EOF]` に変更。
                            // 旧 9.C 版は `!clock.is_playing()` で park していたが、
                            // 動画 open 直後 (= autoplay=false で Loading 状態) も
                            // is_playing()=false で park してしまい、post-seek frame が
                            // 生成されず「動画を準備中…」のまま停止する regression があった。
                            // EngineState::parks_decoder() が true を返す state
                            // (= Paused/Eof) のみで park、Loading/Buffering/Seeking 中は
                            // pacing logic に進む (= pace_lead=0 で 1 frame ずつ処理)。
                            loop {
                                if cancel.load(Ordering::Acquire) {
                                    break;
                                }
                                // ⚠️ seek_serial check は **park sleep より先**:
                                // paused 状態のまま seek 要求が来たケース (将来 pause 維持
                                // seek を入れたとき) でも、park sleep の 50ms を待たずに
                                // 即 break して新世代を処理できるようにする。
                                if clock.current_seek_serial() != current_seek_serial {
                                    new_seek_pending = true;
                                    break;
                                }
                                let engine_st = engine_state.load(Ordering::Acquire);
                                if wait_for_post_seek_video_tx_space(
                                    post_seek_frame_sent,
                                    &video_tx,
                                    &video_pkt_rx,
                                    current_seek_serial,
                                    pts_secs,
                                    engine_st,
                                    clock.is_seeking(),
                                    &mut post_seek_tx_full_last_log,
                                ) {
                                    continue;
                                }
                                // Keep this gate in sync with
                                // wait_before_gpu_output_allocation().
                                if should_bypass_pacing_for_startup_first_frame(
                                    first_frame_delivered,
                                ) {
                                    break;
                                }
                                if should_bypass_pause_park_for_post_seek_first_frame(
                                    clock.is_seeking(),
                                    post_seek_frame_sent,
                                ) {
                                    break;
                                }
                                if engine_state_parks_decode(engine_st) {
                                    let now = std::time::Instant::now();
                                    if pause_park_last_log.is_none_or(|last| {
                                        now.duration_since(last)
                                            >= std::time::Duration::from_secs(2)
                                    }) {
                                        crate::logger::log(format!(
                                            "[video-decode] pause park: serial={current_seek_serial} frame_pts={pts_secs:.3} state={} pkt_rx_len={} video_tx_len={} clock_playing={} clock_seeking={}",
                                            engine_state_code_name(engine_st),
                                            video_pkt_rx.len(),
                                            video_tx.len(),
                                            clock.is_playing(),
                                            clock.is_seeking()
                                        ));
                                        if crate::perf::is_enabled() {
                                            crate::perf::event(
                                                "video",
                                                "pause_park",
                                                None,
                                                0,
                                                &[
                                                    (
                                                        "serial",
                                                        serde_json::Value::from(
                                                            current_seek_serial as i64,
                                                        ),
                                                    ),
                                                    (
                                                        "frame_pts",
                                                        serde_json::Value::from(pts_secs),
                                                    ),
                                                    (
                                                        "engine_state",
                                                        serde_json::Value::from(
                                                            engine_state_code_name(engine_st),
                                                        ),
                                                    ),
                                                    (
                                                        "pkt_rx_len",
                                                        serde_json::Value::from(
                                                            video_pkt_rx.len() as i64
                                                        ),
                                                    ),
                                                    (
                                                        "video_tx_len",
                                                        serde_json::Value::from(
                                                            video_tx.len() as i64
                                                        ),
                                                    ),
                                                    (
                                                        "clock_playing",
                                                        serde_json::Value::from(clock.is_playing()),
                                                    ),
                                                    (
                                                        "clock_seeking",
                                                        serde_json::Value::from(clock.is_seeking()),
                                                    ),
                                                ],
                                            );
                                        }
                                        pause_park_last_log = Some(now);
                                    }
                                    std::thread::sleep(std::time::Duration::from_millis(50));
                                    continue;
                                }
                                if pause_park_last_log.take().is_some() {
                                    crate::logger::log(format!(
                                        "[video-decode] pause park exit: serial={current_seek_serial} frame_pts={pts_secs:.3} state={} pkt_rx_len={} video_tx_len={} clock_playing={} clock_seeking={}",
                                        engine_state_code_name(engine_st),
                                        video_pkt_rx.len(),
                                        video_tx.len(),
                                        clock.is_playing(),
                                        clock.is_seeking()
                                    ));
                                }
                                let audio_buf = clock.total_audio_buffer_secs();
                                let audio_active = clock.is_audio_active();
                                // Phase 9.D (2026-04-30): Buffering 中も PACE_LEAD で
                                // lookahead を許可する。旧 (Phase 9.C 以前): pace_lead=0
                                // で 1 frame ずつ生産して engine が Buffering→Playing に
                                // 遷移するまで stall していたため、Playing 遷移時に
                                // future_frames がほぼ空 → UI 消費に追いつかず frame
                                // batching → silent dropped_past。
                                //
                                // 新挙動: Buffering でも 0.30s の lookahead を許可
                                // (= 60fps で 18 frames、30fps で 9 frames)。pace_now は
                                // Frozen のまま (= clock 進行なし)、ahead が PACE_LEAD に
                                // 達するまで decoder は frame を生産。これにより
                                // Buffering→Playing 遷移時には buffer がほぼ満杯
                                // (ユーザー要望: 「バッファが半分まで埋まったら開始」)。
                                let engine_playing =
                                    engine_st == crate::video::engine::actor::state_code::PLAYING;
                                let allow_pace_lead = engine_playing
                                    || engine_st
                                        == crate::video::engine::actor::state_code::BUFFERING;
                                if audio_active {
                                    if audio_buf < AUDIO_SAFE_LO {
                                        in_audio_escape = true;
                                    } else if audio_buf >= AUDIO_SAFE_HI {
                                        in_audio_escape = false;
                                    }
                                }
                                let ahead = pts_secs - clock.video_pacing_now_secs();
                                // Phase 9.E (2026-04-30 fixup): post-seek 1 枚目は
                                // **audio_buf に関係なく必ず送出** (= override clear に必須)。
                                // 旧コード (Phase 8.F-9.D) は seek_burst 全体を
                                // `audio_buf < AUDIO_SAFE_HI` で gate していたが、forward
                                // seek (= avformat が target 後の keyframe に着地) で
                                // ahead が 0.5-2 秒になり、かつ audio buffer が満杯
                                // (= 一時停止後など) のとき、`!post_seek_frame_sent` 経路が
                                // 発火せず 1 枚目が送出できない → override が永久残留 →
                                // deadlock になっていた。
                                const VIDEO_QUEUE_LEAD_CAP_SECS: f64 = 0.60;
                                let playback_speed = clock.playback_speed();
                                let seek_burst_lead = (SEEK_BURST_LEAD_MAX_SECS * playback_speed)
                                    .min(VIDEO_QUEUE_LEAD_CAP_SECS);
                                if clock.is_seeking()
                                    && !in_audio_escape
                                    && audio_buf < AUDIO_SAFE_HI
                                {
                                    if ahead < seek_burst_lead {
                                        break;
                                    }
                                    if audio_active && audio_buf < AUDIO_SAFE_LO {
                                        break;
                                    }
                                }
                                // PDC-aware pace_lead (Codex 助言、2026-05-01 改訂):
                                // VST3 plugin の構造的遅延分だけ先読み許可量を増やす
                                // (= plugin に未来 input を供給するため demux/decode を
                                // 進める)。ただし decoded video frame queue 容量
                                // (= video_tx 24 + future_frames 24 = 48 frames ≒ 800ms@60fps)
                                // を超えて先読みすると queue が常時 full → dropped_full 連発 →
                                // queue 先頭 PTS が `now + (pace_lead - queue_span)` 先行で
                                // 表示不可、という構造的スタッターを起こす。
                                //
                                // VIDEO_QUEUE_LEAD_CAP_SECS で安全側 0.60s に cap する
                                // (= 60fps で 36 frames 相当)。compressed-packet bursts are
                                // absorbed by the demux-side overflow queue rather than by this
                                // direct control/packet channel.
                                // 非 Windows では VST3 機能なし → pdc_latency=0 = 既存動作。
                                #[cfg(windows)]
                                let pdc_latency = clock
                                    .vst3_pdc_latency_secs()
                                    .min(crate::video::dsp::MAX_PDC_LATENCY_SECS);
                                #[cfg(not(windows))]
                                let pdc_latency: f64 = 0.0;
                                let pace_lead = if allow_pace_lead {
                                    (PACE_LEAD_SECS * playback_speed + pdc_latency)
                                        .min(VIDEO_QUEUE_LEAD_CAP_SECS)
                                } else {
                                    0.0
                                };
                                if ahead <= pace_lead {
                                    break;
                                }
                                // audio_escape bypass: actual audio が低水位かつ ahead が小さいとき
                                // (= seek/burst 直後の post-seek 1 枚目補填) のみ pace_lead を超えた
                                // 送出を許可。`audio_buf < AUDIO_CRITICAL_LO` 単独 bypass は撤去
                                // (= Codex 助言、2026-05-01。video frame の過剰生産は audio を救わない)。
                                let _ = AUDIO_CRITICAL_LO; // 将来 audio 専用 emergency 用に定数保持
                                if in_audio_escape && ahead < seek_burst_lead {
                                    break;
                                }
                                sleep_video_pacing();
                            }
                            if new_seek_pending {
                                // Phase B: 新世代 seek 受信時は次の recv() に戻る。
                                // 以降のフレームも generation race check で同様に
                                // skip され、Flush に到達したら video_decoder.flush()
                                // で残バッファごと clean up される。
                                continue 'outer;
                            }
                            use crossbeam_channel::TrySendError;
                            let pts_gap = pts_secs - last_enqueued_pts;
                            let mut dropped_full = false;
                            let mut send_disconnected = false;
                            // 2026-05 root fix: 非 PLAYING (= Loading/Buffering/Seeking) で
                            // queue 満杯時は drop せず、cancel / seek-aware で短く wait する。
                            // 旧挙動: 即 drop → 起動直後に冒頭 14 frame が dropped_full、
                            // 1 枚目→2 枚目の present 間隔が 770ms 超に拡大していた。
                            // Playing 中の drop は意図的な backpressure として温存する
                            // (= 遅れ気味の presenter に追従するため最新を保持する)。
                            let mut frame_holder: Option<VideoFrame> = Some(gpu_frame_out);
                            while let Some(item) = frame_holder.take() {
                                match video_tx.try_send(item) {
                                    Ok(()) => {
                                        last_enqueued_pts = pts_secs;
                                        post_seek_frame_sent = true;
                                        first_frame_delivered = true;
                                        break;
                                    }
                                    Err(TrySendError::Full(mut returned)) => {
                                        let engine_st_inner = engine_state.load(Ordering::Acquire);
                                        let is_playing = engine_st_inner
                                            == crate::video::engine::actor::state_code::PLAYING;
                                        if is_playing {
                                            dropped_full = true;
                                            if let VideoFrameData::Gpu(gpu) = &mut returned.data {
                                                gpu.reset_unpresented_shared_output();
                                            }
                                            skipped_frame_count
                                                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                            break;
                                        }
                                        if cancel.load(Ordering::Acquire) {
                                            send_disconnected = true;
                                            // shared output handle のリーク防止 (presenter に
                                            // 渡らないまま discard する)。
                                            if let VideoFrameData::Gpu(gpu) = &mut returned.data {
                                                gpu.reset_unpresented_shared_output();
                                            }
                                            break;
                                        }
                                        if clock.current_seek_serial() != current_seek_serial {
                                            new_seek_pending = true;
                                            if let VideoFrameData::Gpu(gpu) = &mut returned.data {
                                                gpu.reset_unpresented_shared_output();
                                            }
                                            break;
                                        }
                                        frame_holder = Some(returned);
                                        std::thread::sleep(std::time::Duration::from_millis(5));
                                    }
                                    Err(TrySendError::Disconnected(_)) => {
                                        send_disconnected = true;
                                        break;
                                    }
                                }
                            }
                            if crate::perf::is_enabled() {
                                crate::perf::event(
                                    "video",
                                    "decode",
                                    None,
                                    0,
                                    &[
                                        ("pts", serde_json::Value::from(pts_secs)),
                                        ("path", serde_json::Value::from("gpu_blit")),
                                        ("dropped_full", serde_json::Value::from(dropped_full)),
                                        ("pts_gap_ms", serde_json::Value::from(pts_gap * 1000.0)),
                                        (
                                            "audio_buf_secs",
                                            serde_json::Value::from(
                                                clock.total_audio_buffer_secs(),
                                            ),
                                        ),
                                        // 診断用: raw/processed/tx を分離して記録
                                        // (Codex 助言、2026-05-01)
                                        (
                                            "audio_processed_secs",
                                            serde_json::Value::from(clock.audio_processed_secs()),
                                        ),
                                        (
                                            "audio_raw_pending_secs",
                                            serde_json::Value::from(clock.audio_raw_pending_secs()),
                                        ),
                                        (
                                            "audio_tx_queued_secs",
                                            serde_json::Value::from(clock.audio_tx_queued_secs()),
                                        ),
                                        (
                                            "pace_now",
                                            serde_json::Value::from(clock.video_pacing_now_secs()),
                                        ),
                                    ],
                                );
                            }
                            if dropped_full && frame_step_selected_this_frame {
                                finish_unresolved_frame_step(
                                    &clock,
                                    current_seek_serial,
                                    frame_step_base_this_frame,
                                    FrameStepUnresolvedReason::OutputFailed("video_tx_full_gpu"),
                                    &mut frame_step_abort_discard_serial,
                                    &cancel,
                                    &engine_event_tx,
                                );
                                post_seek_frame_sent = true;
                            }
                            if send_disconnected {
                                break 'outer;
                            }
                            // 2026-05 root fix 関連: 送出 retry 中に新世代 seek を観測した
                            // 場合は次の outer iteration で再 dispatch する (= 既存の
                            // pacing-loop new_seek_pending check と等価扱い)。
                            if new_seek_pending {
                                continue 'outer;
                            }
                            continue;
                        }
                        Err(e) => {
                            // 2026-05-15 (Codex 助言): pool exhausted / E_OUTOFMEMORY 等の
                            // `ResourcePressure` 系は CPU readback fallback **しない**。
                            // CPU 経路は av_hwframe_transfer_data + swscale + GPU upload
                            // を要求し、adapter memory をさらに食って OOM 連鎖を加速する。
                            // pressure 中はフレームを潔く drop し、pacing は次フレームで回復させる。
                            // 通常の GPU 失敗 (= 一過性のエラー) は従来通り CPU fallback。
                            if e.is_resource_pressure() {
                                consecutive_resource_pressure += 1;
                                crate::logger::log(format!(
                                    "GPU path failed (resource pressure, consec={consecutive_resource_pressure}), dropping frame: {e}"
                                ));
                                if crate::perf::is_enabled() {
                                    crate::perf::event(
                                        "video_decode",
                                        "frame_dropped_resource_pressure",
                                        None,
                                        current_seek_serial,
                                        &[
                                            ("error", serde_json::Value::from(format!("{e}"))),
                                            ("pts_secs", serde_json::Value::from(pts_secs)),
                                            (
                                                "consecutive",
                                                serde_json::Value::from(
                                                    consecutive_resource_pressure as i64,
                                                ),
                                            ),
                                        ],
                                    );
                                }
                                // Codex 4 助言 (2026-05-15): 連続 ResourcePressure 上限を
                                // 超えたら decode_failed として exit。「first frame が
                                // 出ないまま drop だけが続く」Buffering 固着の fail-fast。
                                // 60 回 (≒ 30fps で 2 秒分、24fps で 2.5 秒分) を超えたら
                                // pool が回復する見込みは低いと判定する。
                                if consecutive_resource_pressure
                                    >= MAX_CONSECUTIVE_RESOURCE_PRESSURE
                                {
                                    crate::logger::log(format!(
                                        "[video-decode] resource pressure exhausted: {consecutive_resource_pressure} consecutive drops, exiting thread"
                                    ));
                                    if crate::perf::is_enabled() {
                                        crate::perf::event(
                                            "video_decode",
                                            "resource_pressure_exhausted",
                                            None,
                                            current_seek_serial,
                                            &[(
                                                "consecutive",
                                                serde_json::Value::from(
                                                    consecutive_resource_pressure as i64,
                                                ),
                                            )],
                                        );
                                    }
                                    clock.set_decode_failed(true);
                                    engine_event_tx.wake_ui();
                                    break 'outer;
                                }
                                // この frame は捨てて次の packet 処理に進む
                                continue;
                            }
                            // 一過性エラー: counter リセット (= pressure ではないので)
                            consecutive_resource_pressure = 0;
                            crate::logger::log(format!(
                                "GPU path failed, fallback to CPU readback: {e}"
                            ));
                            // フォールスルーして既存の CPU 経路に進む。
                        }
                    }
                }
            }

            // HW デコードの場合、`frame.format()` は `AV_PIX_FMT_D3D11`。
            // av_hwframe_transfer_data で GPU → CPU メモリに NV12 (10-bit なら P010)
            // として落とし、その SW フレームを scaler に食わせる。
            let mut sw_owned: Option<Video> = None;
            let frame_for_scaler: &Video = {
                let fmt = frame.format();
                if matches!(fmt, Pixel::D3D11) {
                    let mut sw = Video::empty();
                    unsafe {
                        use ffmpeg_the_third::ffi::av_hwframe_transfer_data;
                        let ret = av_hwframe_transfer_data(sw.as_mut_ptr(), frame.as_ptr(), 0);
                        if ret < 0 {
                            crate::logger::log(format!("av_hwframe_transfer_data failed: {ret}"));
                            if frame_step_selected_this_frame {
                                let reason = format!("av_hwframe_transfer_data:{ret}");
                                finish_unresolved_frame_step(
                                    &clock,
                                    current_seek_serial,
                                    frame_step_base_this_frame,
                                    FrameStepUnresolvedReason::OutputFailed(&reason),
                                    &mut frame_step_abort_discard_serial,
                                    &cancel,
                                    &engine_event_tx,
                                );
                                post_seek_frame_sent = true;
                            }
                            continue;
                        }
                        // Transfer copies pixels only. bwdif also needs the source
                        // timestamp and interlace/field flags for temporal selection.
                        let ret = run_frame_step_copy_props(
                            || ffmpeg::ffi::av_frame_copy_props(sw.as_mut_ptr(), frame.as_ptr()),
                            frame_step_selected_this_frame,
                            frame_step_base_this_frame,
                            &clock,
                            current_seek_serial,
                            &mut frame_step_abort_discard_serial,
                            &mut post_seek_frame_sent,
                            &cancel,
                            &engine_event_tx,
                        );
                        if ret < 0 {
                            crate::logger::log(format!(
                                "av_frame_copy_props after HW transfer failed: {ret}"
                            ));
                            continue;
                        }
                    }
                    sw_owned = Some(sw);
                    sw_owned.as_ref().unwrap()
                } else {
                    &frame
                }
            };

            let mut filtered_owned: Option<Video> = None;
            let mut pts_secs_for_output = pts_secs;
            let frame_interlaced = frame.is_interlaced();
            // インターレース検出 (latched true)。すでに true なら store スキップで
            // ホットパスの atomic 書き込みを最小化。
            if frame_interlaced && !dynamic.interlace_detected.load(Ordering::Relaxed) {
                dynamic.interlace_detected.store(true, Ordering::Release);
            }
            if !filter_output
                && (deinterlacer.is_some()
                    || should_try_deinterlace(
                        deinterlace,
                        frame_interlaced,
                        stream_interlaced,
                        deinterlace_failure_logged,
                    ))
            {
                let key = bwdif_filter_key(frame_for_scaler, video_tb_num_i32, video_tb_den_i32);
                let force_all_frames = bwdif_force_all_frames(deinterlace, stream_interlaced);
                let needs_new_graph = deinterlacer
                    .as_ref()
                    .is_none_or(|f| !f.matches(key, force_all_frames));
                if needs_new_graph {
                    match BwdifFilter::new(key, force_all_frames) {
                        Ok(f) => {
                            crate::logger::log(format!(
                                "video deinterlace: bwdif enabled mode={} fmt={:?} size={}x{}",
                                if force_all_frames {
                                    "all"
                                } else {
                                    "interlaced"
                                },
                                key.pix_fmt,
                                key.width,
                                key.height
                            ));
                            deinterlacer = Some(f);
                            dynamic
                                .deinterlace_status
                                .store(DEINT_STATUS_ACTIVE, Ordering::Release);
                        }
                        Err(e) => {
                            crate::logger::log(format!(
                                "video deinterlace: bwdif init failed, continuing without deinterlace: {e}"
                            ));
                            deinterlace_failure_logged = true;
                            deinterlacer = None;
                            dynamic
                                .deinterlace_status
                                .store(DEINT_STATUS_FAILED, Ordering::Release);
                        }
                    }
                }
                if let Some(filter) = deinterlacer.as_mut() {
                    match filter.filter_one(frame_for_scaler) {
                        Ok(Some(filtered)) => {
                            if let Some(filtered_pts) = video_frame_timestamp(&filtered) {
                                pts_secs_for_output = timeline.raw_to_media_secs(
                                    (filtered_pts as f64) * video_tb_num / video_tb_den,
                                );
                            }
                            filtered_owned = Some(filtered);
                        }
                        Ok(None) => continue,
                        Err(e) => {
                            crate::logger::log(format!(
                                "video deinterlace: bwdif failed, continuing without deinterlace: {e}"
                            ));
                            deinterlace_failure_logged = true;
                            deinterlacer = None;
                            dynamic
                                .deinterlace_status
                                .store(DEINT_STATUS_FAILED, Ordering::Release);
                        }
                    }
                }
            } else if !filter_output && deinterlace.is_enabled() && !deinterlace_failure_logged {
                // 設定上は ON だが、現在のフレームに bwdif が要らない (= プログレッシブ
                // 判定)。Auto モードの「プログレッシブ素材」ケース。`Failed` はそのまま
                // 維持し、それ以外は Inactive に遷移させる。
                let prev = dynamic.deinterlace_status.load(Ordering::Relaxed);
                if prev != DEINT_STATUS_INACTIVE && prev != DEINT_STATUS_FAILED {
                    dynamic
                        .deinterlace_status
                        .store(DEINT_STATUS_INACTIVE, Ordering::Release);
                }
            }
            if select_after_filter {
                if frame_step_decode.is_some() {
                    let selected_frame = filtered_owned.as_mut().unwrap_or_else(|| {
                        // Only reached if graph initialization failed: preserve the
                        // existing unfiltered fallback and its selected frame owner.
                        sw_owned.as_mut().unwrap_or(&mut frame)
                    });
                    let selection = select_frame_step_output(
                        &mut frame_step_decode,
                        selected_frame,
                        pts_secs_for_output,
                        &mut frame_step_base_this_frame,
                    );
                    match selection {
                        FrameStepSelection::Selected(selected_pts, following) => {
                            following_frame = following
                                .map(|frame| (frame, VideoReceiveOrigin::RetainedFilterOutput));
                            pts_secs_for_output = selected_pts;
                            frame_step_selected_this_frame = true;
                            crate::logger::log(format!(
                                "[video-decode] frame-step selected after bwdif: serial={current_seek_serial} pts={selected_pts:.6} nonref_skip_requested_packets={nonref_skip_requested_packets}"
                            ));
                            log_frame_step_nonref_count(
                                current_seek_serial,
                                selected_pts,
                                nonref_skip_requested_packets,
                            );
                        }
                        FrameStepSelection::Skip => continue,
                    }
                }
                if drop_before_secs
                    .is_some_and(|min| before_preroll_target(pts_secs_for_output, min))
                {
                    continue;
                }
            }
            let frame_for_scaler = filtered_owned
                .as_ref()
                .or(sw_owned.as_ref())
                .unwrap_or(&frame);
            let pts_secs = pts_secs_for_output;
            if frame_step_selected_this_frame && (select_after_filter || filter_output) {
                video_tap.try_publish(frame_for_scaler, pts_secs, current_seek_serial);
            }

            // scaler の lazy 構築 / 入力 (フォーマット|寸法) 変化時の再構築。
            let cur_fmt = frame_for_scaler.format();
            let cur_w = frame_for_scaler.width();
            let cur_h = frame_for_scaler.height();
            let cur_key = (cur_fmt, cur_w, cur_h);
            if !first_frame_event_logged {
                let actual_path = if matches!(frame.format(), Pixel::D3D11) {
                    "hw_d3d11va"
                } else if hw_format_sw_fallback_active {
                    "sw_after_hw_format_refused"
                } else if hw_active_initially {
                    "sw_fallback_after_hw_init"
                } else {
                    "sw"
                };
                if actual_path == "sw_fallback_after_hw_init" {
                    crate::logger::log(format!(
                        "video decode_path: HW init succeeded but first frame is SW (pix_fmt={cur_fmt:?})"
                    ));
                } else if actual_path == "sw_after_hw_format_refused" {
                    crate::logger::log(format!(
                        "video decode_path: get_format refused D3D11, first frame is SW (pix_fmt={cur_fmt:?})"
                    ));
                }
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "video",
                        "first_frame",
                        None,
                        0,
                        &[
                            ("decode_path", serde_json::Value::from(actual_path)),
                            (
                                "frame_pix_fmt",
                                serde_json::Value::from(format!("{cur_fmt:?}")),
                            ),
                            ("frame_w", serde_json::Value::from(cur_w as i64)),
                            ("frame_h", serde_json::Value::from(cur_h as i64)),
                        ],
                    );
                }
                first_frame_event_logged = true;
            }
            if scaler.is_none() || scaler_key != Some(cur_key) {
                // 2026-05-12 crash 解析: swscale_8.dll の sws_init_context (= 本呼出の内部)
                // で av_assert0 → abort() (`0xc0000409`, FAST_FAIL_FATAL_APP_EXIT) が出た。
                // 入力 pix_fmt が不正な値 (= D3D11 のまま etc.) だった場合に発生する。
                // ScaleContext::get 呼出前に入力を log + 不正 fmt なら **abort せず skip** に。
                crate::logger::log(format!(
                    "sws_scale init: -> ScaleContext::get cur_fmt={cur_fmt:?} cur_size={cur_w}x{cur_h} dst_size={dst_w}x{dst_h}"
                ));
                if matches!(cur_fmt, Pixel::D3D11 | Pixel::None) {
                    // HW download が完了していない or format 取得失敗。swscale に渡すと
                    // ネイティブ av_assert0 が abort() を呼んで FAST_FAIL する。
                    // フレーム自体をスキップして次フレームで再試行する (= 表示は 1 枚抜けるが
                    // プロセス死亡よりはるかにマシ)。
                    crate::logger::log(format!(
                        "sws_scale init: SKIP — unsupported input pix_fmt {cur_fmt:?} (would crash swscale av_assert0)"
                    ));
                    if frame_step_selected_this_frame {
                        finish_unresolved_frame_step(
                            &clock,
                            current_seek_serial,
                            frame_step_base_this_frame,
                            FrameStepUnresolvedReason::OutputFailed("unsupported_swscale_input"),
                            &mut frame_step_abort_discard_serial,
                            &cancel,
                            &engine_event_tx,
                        );
                        post_seek_frame_sent = true;
                    }
                    continue;
                }
                match ScaleContext::get(
                    cur_fmt,
                    cur_w,
                    cur_h,
                    Pixel::RGBA,
                    dst_w,
                    dst_h,
                    ScaleFlags::BILINEAR,
                ) {
                    Ok(s) => {
                        scaler = Some(s);
                        scaler_key = Some(cur_key);
                        crate::logger::log("sws_scale init: <- ScaleContext::get ok");
                    }
                    Err(e) => {
                        crate::logger::log(format!("sws_scale init: {e}"));
                        if frame_step_selected_this_frame {
                            finish_unresolved_frame_step(
                                &clock,
                                current_seek_serial,
                                frame_step_base_this_frame,
                                FrameStepUnresolvedReason::OutputFailed("swscale_init_failed"),
                                &mut frame_step_abort_discard_serial,
                                &cancel,
                                &engine_event_tx,
                            );
                            post_seek_frame_sent = true;
                        }
                        continue;
                    }
                }
            }
            let scaler_ref = scaler.as_mut().expect("scaler initialized above");
            let mut rgba = Video::empty();
            if let Err(e) = scaler_ref.run(frame_for_scaler, &mut rgba) {
                crate::logger::log(format!("sws_scale: {e}"));
                if frame_step_selected_this_frame {
                    finish_unresolved_frame_step(
                        &clock,
                        current_seek_serial,
                        frame_step_base_this_frame,
                        FrameStepUnresolvedReason::OutputFailed("swscale_run_failed"),
                        &mut frame_step_abort_discard_serial,
                        &cancel,
                        &engine_event_tx,
                    );
                    post_seek_frame_sent = true;
                }
                continue;
            }
            drop(sw_owned);
            // Plane 0 から bytes を取り出し (RGBA はパッキング 1 plane)
            let stride = rgba.stride(0);
            let needed_stride = (dst_w * 4) as usize;
            let plane = rgba.data(0);
            let bgra: Vec<u8> = if stride == needed_stride {
                plane.to_vec()
            } else {
                // パディング除去
                let mut out = Vec::with_capacity(needed_stride * dst_h as usize);
                for row in 0..dst_h as usize {
                    let start = row * stride;
                    out.extend_from_slice(&plane[start..start + needed_stride]);
                }
                out
            };
            let frame_out = VideoFrame {
                width: dst_w,
                height: dst_h,
                data: VideoFrameData::Cpu(bgra),
                sar_num: video_sar_num,
                sar_den: video_sar_den,
                orientation: video_orientation,
                pts_secs,
                seek_serial: current_seek_serial,
            };
            let scale_ms = send_t0.elapsed().as_secs_f64() * 1000.0 - decode_ms;

            // ── デコーダのペーシング (CPU 経路) ──
            // (詳細コメントは旧 run_decoder CPU 経路コメント + GPU 経路コメント参照)。
            // 微小 frame drop 修正 (2026-05-01、Codex 助言): 詳細は GPU 経路コメント参照。
            const PACE_LEAD_SECS: f64 = 0.30;
            const AUDIO_SAFE_LO: f64 = 0.10; // 旧 0.25 (= 300ms cap 整合)
            const AUDIO_SAFE_HI: f64 = 0.20; // 旧 0.75
            const SEEK_BURST_LEAD_MAX_SECS: f64 = 0.20;
            const AUDIO_CRITICAL_LO: f64 = 0.03; // 旧 0.08 (= 将来 audio 専用 emergency 用に保持)
            let mut in_audio_escape = false;
            let mut new_seek_pending = false;
            // Phase 9.C/D: pause-park (詳細は GPU 経路の同コメント参照)。
            // seek_serial check は park sleep より先。
            loop {
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                if clock.current_seek_serial() != current_seek_serial {
                    new_seek_pending = true;
                    break;
                }
                let engine_st = engine_state.load(Ordering::Acquire);
                if wait_for_post_seek_video_tx_space(
                    post_seek_frame_sent,
                    &video_tx,
                    &video_pkt_rx,
                    current_seek_serial,
                    pts_secs,
                    engine_st,
                    clock.is_seeking(),
                    &mut post_seek_tx_full_last_log,
                ) {
                    continue;
                }
                // Keep this gate in sync with wait_before_gpu_output_allocation().
                if should_bypass_pacing_for_startup_first_frame(first_frame_delivered) {
                    break;
                }
                if should_bypass_pause_park_for_post_seek_first_frame(
                    clock.is_seeking(),
                    post_seek_frame_sent,
                ) {
                    break;
                }
                if engine_state_parks_decode(engine_st) {
                    let now = std::time::Instant::now();
                    if pause_park_last_log.is_none_or(|last| {
                        now.duration_since(last) >= std::time::Duration::from_secs(2)
                    }) {
                        crate::logger::log(format!(
                            "[video-decode] pause park: serial={current_seek_serial} frame_pts={pts_secs:.3} state={} pkt_rx_len={} video_tx_len={} clock_playing={} clock_seeking={}",
                            engine_state_code_name(engine_st),
                            video_pkt_rx.len(),
                            video_tx.len(),
                            clock.is_playing(),
                            clock.is_seeking()
                        ));
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "video",
                                "pause_park",
                                None,
                                0,
                                &[
                                    (
                                        "serial",
                                        serde_json::Value::from(current_seek_serial as i64),
                                    ),
                                    ("frame_pts", serde_json::Value::from(pts_secs)),
                                    (
                                        "engine_state",
                                        serde_json::Value::from(engine_state_code_name(engine_st)),
                                    ),
                                    (
                                        "pkt_rx_len",
                                        serde_json::Value::from(video_pkt_rx.len() as i64),
                                    ),
                                    (
                                        "video_tx_len",
                                        serde_json::Value::from(video_tx.len() as i64),
                                    ),
                                    ("clock_playing", serde_json::Value::from(clock.is_playing())),
                                    ("clock_seeking", serde_json::Value::from(clock.is_seeking())),
                                ],
                            );
                        }
                        pause_park_last_log = Some(now);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    continue;
                }
                if pause_park_last_log.take().is_some() {
                    crate::logger::log(format!(
                        "[video-decode] pause park exit: serial={current_seek_serial} frame_pts={pts_secs:.3} state={} pkt_rx_len={} video_tx_len={} clock_playing={} clock_seeking={}",
                        engine_state_code_name(engine_st),
                        video_pkt_rx.len(),
                        video_tx.len(),
                        clock.is_playing(),
                        clock.is_seeking()
                    ));
                }
                let audio_buf = clock.total_audio_buffer_secs();
                let audio_active = clock.is_audio_active();
                // Phase 9.D (2026-04-30): Buffering 中も PACE_LEAD で lookahead 許可
                // (詳細は GPU 経路の同コメント参照)。
                let engine_playing = engine_st == crate::video::engine::actor::state_code::PLAYING;
                let allow_pace_lead = engine_playing
                    || engine_st == crate::video::engine::actor::state_code::BUFFERING;
                if audio_active {
                    if audio_buf < AUDIO_SAFE_LO {
                        in_audio_escape = true;
                    } else if audio_buf >= AUDIO_SAFE_HI {
                        in_audio_escape = false;
                    }
                }
                let ahead = pts_secs - clock.video_pacing_now_secs();
                // Phase 9.E: post-seek 1 枚目は audio_buf 不問で必ず送出
                // (詳細は GPU 経路の同コメント参照、forward seek deadlock 修正)。
                const VIDEO_QUEUE_LEAD_CAP_SECS: f64 = 0.60;
                let playback_speed = clock.playback_speed();
                let seek_burst_lead =
                    (SEEK_BURST_LEAD_MAX_SECS * playback_speed).min(VIDEO_QUEUE_LEAD_CAP_SECS);
                if clock.is_seeking() && !in_audio_escape && audio_buf < AUDIO_SAFE_HI {
                    if ahead < seek_burst_lead {
                        break;
                    }
                    if audio_active && audio_buf < AUDIO_SAFE_LO {
                        break;
                    }
                }
                // PDC-aware pace_lead with queue-cap (= GPU 経路と同じ理屈、Codex 助言改訂版)。
                // 詳細コメントは GPU 経路を参照。
                #[cfg(windows)]
                let pdc_latency = clock
                    .vst3_pdc_latency_secs()
                    .min(crate::video::dsp::MAX_PDC_LATENCY_SECS);
                #[cfg(not(windows))]
                let pdc_latency: f64 = 0.0;
                let pace_lead = if allow_pace_lead {
                    (PACE_LEAD_SECS * playback_speed + pdc_latency).min(VIDEO_QUEUE_LEAD_CAP_SECS)
                } else {
                    0.0
                };
                if ahead <= pace_lead {
                    break;
                }
                // audio_escape bypass: GPU 経路と同じ理屈で `audio_buf < CRITICAL` 単独 bypass を撤去。
                let _ = AUDIO_CRITICAL_LO; // 将来 audio 専用 emergency 用に定数保持
                if in_audio_escape && ahead < seek_burst_lead {
                    break;
                }
                sleep_video_pacing();
            }
            if new_seek_pending {
                continue 'outer;
            }

            let pts_gap = pts_secs - last_enqueued_pts;
            use crossbeam_channel::TrySendError;
            // 2026-05 root fix: GPU 経路と同じ理屈で、非 PLAYING (= Loading/Buffering/
            // Seeking) では queue 満杯時に drop せず cancel / seek-aware で短く wait。
            // Playing 中の drop は意図的な backpressure として温存する。
            let mut dropped_full = false;
            let mut send_disconnected = false;
            let mut frame_holder: Option<VideoFrame> = Some(frame_out);
            while let Some(item) = frame_holder.take() {
                match video_tx.try_send(item) {
                    Ok(()) => {
                        last_enqueued_pts = pts_secs;
                        post_seek_frame_sent = true;
                        first_frame_delivered = true;
                        break;
                    }
                    Err(TrySendError::Full(returned)) => {
                        let engine_st_inner = engine_state.load(Ordering::Acquire);
                        let is_playing =
                            engine_st_inner == crate::video::engine::actor::state_code::PLAYING;
                        if is_playing {
                            dropped_full = true;
                            skipped_frame_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            // CPU 経路は GPU shared output を持たないので reset 不要。
                            drop(returned);
                            break;
                        }
                        if cancel.load(Ordering::Acquire) {
                            send_disconnected = true;
                            drop(returned);
                            break;
                        }
                        if clock.current_seek_serial() != current_seek_serial {
                            new_seek_pending = true;
                            drop(returned);
                            break;
                        }
                        frame_holder = Some(returned);
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    Err(TrySendError::Disconnected(_)) => {
                        send_disconnected = true;
                        break;
                    }
                }
            }
            if dropped_full && frame_step_selected_this_frame {
                finish_unresolved_frame_step(
                    &clock,
                    current_seek_serial,
                    frame_step_base_this_frame,
                    FrameStepUnresolvedReason::OutputFailed("video_tx_full_cpu"),
                    &mut frame_step_abort_discard_serial,
                    &cancel,
                    &engine_event_tx,
                );
                post_seek_frame_sent = true;
            }
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "video",
                    "decode",
                    None,
                    0,
                    &[
                        ("pts", serde_json::Value::from(pts_secs)),
                        (
                            "decode_ms",
                            serde_json::Value::from(decode_ms.round() / 1.0),
                        ),
                        ("scale_ms", serde_json::Value::from(scale_ms.round() / 1.0)),
                        ("dropped_full", serde_json::Value::from(dropped_full)),
                        ("pts_gap_ms", serde_json::Value::from(pts_gap * 1000.0)),
                        (
                            "audio_buf_secs",
                            serde_json::Value::from(clock.total_audio_buffer_secs()),
                        ),
                        // 診断用: raw/processed/tx を分離して記録
                        // (Codex 助言、2026-05-01)
                        (
                            "audio_processed_secs",
                            serde_json::Value::from(clock.audio_processed_secs()),
                        ),
                        (
                            "audio_raw_pending_secs",
                            serde_json::Value::from(clock.audio_raw_pending_secs()),
                        ),
                        (
                            "audio_tx_queued_secs",
                            serde_json::Value::from(clock.audio_tx_queued_secs()),
                        ),
                        (
                            "pace_now",
                            serde_json::Value::from(clock.video_pacing_now_secs()),
                        ),
                    ],
                );
            }
            if send_disconnected {
                break 'outer;
            }
            // GPU 経路と同じく、送出 retry 中に新世代 seek を観測した場合は次の
            // outer iteration で再 dispatch する。
            if new_seek_pending {
                continue 'outer;
            }
        }
        if draining_eof && !cancel.load(Ordering::Acquire) {
            if let Some(step) = frame_step_decode.take() {
                finish_unresolved_frame_step(
                    &clock,
                    current_seek_serial,
                    step.base_secs,
                    FrameStepUnresolvedReason::NoCandidateEos,
                    &mut frame_step_abort_discard_serial,
                    &cancel,
                    &engine_event_tx,
                );
            }
            clock.note_video_decoded_eos(current_seek_serial);
            engine_event_tx.wake_ui();
        }
    }

    let hw_device_present_before_drop = hw_device.is_some();
    let should_trace_hw_teardown =
        hw_active_initially || hw_device_present_before_drop || !observed_hw_frames_ctx.is_empty();
    let hwframes_tracker = if should_trace_hw_teardown {
        D3d11vaHwFramesRefTracker::from_decoder(&video_decoder)
    } else {
        None
    };
    let teardown_snapshot = if should_trace_hw_teardown {
        hwframes_tracker
            .as_ref()
            .and_then(D3d11vaHwFramesRefTracker::snapshot)
            .or_else(|| d3d11va_hwframes_snapshot_from_decoder(&video_decoder))
    } else {
        None
    };
    let tracking_ref_held = hwframes_tracker.is_some();
    if should_trace_hw_teardown {
        let extras = d3d11va_teardown_extras(
            codec_id.name(),
            hw_device_present_before_drop,
            observed_hw_frames_ctx.len(),
            tracking_ref_held,
            false,
            teardown_snapshot.as_ref(),
        );
        emit_d3d11va_hwframes_event(
            "teardown_begin",
            "before_video_decoder_drop",
            current_seek_serial,
            teardown_snapshot.as_ref(),
            &extras,
        );
        emit_d3d11va_decoder_teardown_vram(
            "before_video_decoder_drop",
            teardown_snapshot.as_ref(),
            &extras,
        );
    }
    drop(video_decoder);
    if should_trace_hw_teardown {
        let after_decoder_snapshot = hwframes_tracker
            .as_ref()
            .and_then(D3d11vaHwFramesRefTracker::snapshot)
            .or_else(|| teardown_snapshot.clone());
        let extras = d3d11va_teardown_extras(
            codec_id.name(),
            hw_device_present_before_drop,
            observed_hw_frames_ctx.len(),
            tracking_ref_held,
            false,
            after_decoder_snapshot.as_ref(),
        );
        emit_d3d11va_decoder_teardown_vram(
            "after_video_decoder_drop_before_hw_device_drop",
            after_decoder_snapshot.as_ref(),
            &extras,
        );
    }
    drop(hw_device);
    if should_trace_hw_teardown {
        let after_hw_device_snapshot = hwframes_tracker
            .as_ref()
            .and_then(D3d11vaHwFramesRefTracker::snapshot)
            .or_else(|| teardown_snapshot.clone());
        let extras = d3d11va_teardown_extras(
            codec_id.name(),
            false,
            observed_hw_frames_ctx.len(),
            tracking_ref_held,
            false,
            after_hw_device_snapshot.as_ref(),
        );
        emit_d3d11va_decoder_teardown_vram(
            "after_video_decoder_and_hw_device_drop_before_tracking_ref_drop",
            after_hw_device_snapshot.as_ref(),
            &extras,
        );
        let after_hw_device_static_snapshot = after_hw_device_snapshot
            .as_ref()
            .map(D3d11vaHwFramesSnapshot::without_ref_count);
        drop(hwframes_tracker);
        let extras = d3d11va_teardown_extras(
            codec_id.name(),
            false,
            observed_hw_frames_ctx.len(),
            false,
            tracking_ref_held,
            after_hw_device_static_snapshot.as_ref(),
        );
        emit_d3d11va_decoder_teardown_vram(
            "after_hw_frames_tracking_ref_drop",
            after_hw_device_static_snapshot.as_ref(),
            &extras,
        );
        #[cfg(windows)]
        if crate::perf::is_enabled() {
            let trim_result = gpu_video_device
                .as_ref()
                .map(|gpu| gpu.trim_dxgi_memory())
                .unwrap_or_else(|| Err("gpu_video_device_absent".to_string()));
            let mut trim_extras = d3d11va_teardown_extras(
                codec_id.name(),
                false,
                observed_hw_frames_ctx.len(),
                false,
                tracking_ref_held,
                after_hw_device_static_snapshot.as_ref(),
            );
            trim_extras.push(("trim_ok", serde_json::Value::from(trim_result.is_ok())));
            if let Err(err) = trim_result {
                trim_extras.push(("trim_error", serde_json::Value::from(err)));
            }
            crate::gpu_info::emit_vram_trace_with_options(
                "idxgi_trim_invoked",
                "after_hw_frames_tracking_ref_drop",
                &trim_extras,
                false,
            );
        }
    }
    drop(hw_format_probe);
}

/// Phase A: 音声 decode + resample + AudioFrame 送出を担う独立スレッド。
///
/// 旧 `run_decoder` の音声 packet 処理ブロック (avcodec decode + swresample +
/// `audio_tx.send`) と post-seek preroll trim (packet 段階 + sample 段階) を、
/// `audio_pkt_rx` / `audio_ctl_rx` から受け取った [`AudioPacketMsg`] /
/// [`AudioControlMsg`] を処理する形に再構成したもの。
///
/// 呼び出し元 (= demux + video decode thread) は音声 packet を `audio_pkt_tx` に
/// enqueue するだけで、`audio_tx` (bounded=32) が満杯のときも自スレッドはブロック
/// しない。`audio_pkt_rx` (small bounded queue) は両 thread 間の逆圧経路として機能する。
///
/// シーク時は呼び出し元が `AudioControlMsg::Flush { serial, seek_target_secs,
/// trim_before_secs }` を control channel に送る。この thread は `Flush` 受領で内部 decoder を
/// `flush()` し、`current_seek_serial` / `drop_before_secs` /
/// `current_seek_target_secs` をリセットする。
///
/// **`trim_before_secs` の値**:
/// - 成功時: demux 側で常に `Some(target)` が送られる。
///   audio 側は target まで preroll trim する。
/// - 失敗時: `None` (= demux 位置が動いていないので trim せず通常 pacing に戻す)。
///
/// `seek_target_secs` は世代単位で保持し、emit する全 AudioFrame に焼き付けて pump
/// へ伝搬する (= pump が BufferReady の audio_anchor pts に target を反映するため)。
///
/// EOF 時は `AudioPacketMsg::Eof` を受けて内部 decoder を flush + 残フレーム drain。
/// その後は次の `Flush` か `Packet` か channel disconnect (= run_decoder 終了) を待つ。
fn run_audio_decode(
    mut setup: AudioSetup,
    audio_pkt_rx: Receiver<AudioPacketMsg>,
    audio_ctl_rx: Receiver<AudioControlMsg>,
    audio_tx: Sender<AudioFrame>,
    clock: Arc<AvClock>,
    cancel: Arc<AtomicBool>,
    engine_state: Arc<std::sync::atomic::AtomicU8>,
) {
    use ffmpeg_the_third::util::frame::audio::Audio;

    // run_decoder と同じ thread-local state。Flush で reset する。
    let mut current_seek_serial: u64 = 0;
    let mut drop_before_secs: Option<f64> = None;
    // BufferReady の audio_anchor を user-requested target に維持するため、
    // Flush から受け取った `seek_target_secs` を世代単位で保持し、emit する全 AudioFrame
    // に焼き付ける (= pump がどのタイミングで観測しても target を取り出せる)。
    let mut current_seek_target_secs: Option<f64> = None;
    // Some codecs, notably WMA Pro in ASF/WMV, emit one correctly timestamped
    // frame followed by several decoded frames with pts/best_effort_timestamp
    // reset to 0. Track accepted input separately from emitted samples so swr
    // delay cannot leak into a new seek or create gaps between output frames.
    let mut resample_timeline = AudioResampleTimeline::default();
    log_audio_resample_boundary("open", &setup, current_seek_serial, &resample_timeline, 0);
    let mut held = None;
    let mut pause_park_last_log: Option<std::time::Instant> = None;

    'outer: loop {
        if cancel.load(Ordering::Acquire)
            || clock.audio_output_request.get().is_some_and(|r| r.ended())
        {
            break;
        }
        loop {
            if cancel.load(Ordering::Acquire)
                || clock.audio_output_request.get().is_some_and(|r| r.ended())
            {
                break 'outer;
            }
            let live_seek_serial = clock.current_seek_serial();
            if live_seek_serial != current_seek_serial {
                if pause_park_last_log.take().is_some() {
                    let engine_st = engine_state.load(Ordering::Acquire);
                    crate::logger::log(format!(
                        "[audio-decode] pause park exit: reason=seek_serial_changed serial={current_seek_serial} live_serial={live_seek_serial} state={} pkt_rx_len={} audio_tx_len={} clock_playing={} clock_seeking={}",
                        engine_state_code_name(engine_st),
                        audio_pkt_rx.len(),
                        audio_tx.len(),
                        clock.is_playing(),
                        clock.is_seeking()
                    ));
                }
                break;
            }
            let engine_st = engine_state.load(Ordering::Acquire);
            if !engine_state_parks_decode(engine_st) {
                if pause_park_last_log.take().is_some() {
                    crate::logger::log(format!(
                        "[audio-decode] pause park exit: serial={current_seek_serial} state={} pkt_rx_len={} audio_tx_len={} clock_playing={} clock_seeking={}",
                        engine_state_code_name(engine_st),
                        audio_pkt_rx.len(),
                        audio_tx.len(),
                        clock.is_playing(),
                        clock.is_seeking()
                    ));
                }
                break;
            }
            let now = std::time::Instant::now();
            if pause_park_last_log
                .is_none_or(|last| now.duration_since(last) >= std::time::Duration::from_secs(2))
            {
                crate::logger::log(format!(
                    "[audio-decode] pause park: serial={current_seek_serial} state={} pkt_rx_len={} audio_tx_len={} clock_playing={} clock_seeking={}",
                    engine_state_code_name(engine_st),
                    audio_pkt_rx.len(),
                    audio_tx.len(),
                    clock.is_playing(),
                    clock.is_seeking()
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "audio",
                        "pause_park",
                        None,
                        0,
                        &[
                            (
                                "serial",
                                serde_json::Value::from(current_seek_serial as i64),
                            ),
                            (
                                "engine_state",
                                serde_json::Value::from(engine_state_code_name(engine_st)),
                            ),
                            (
                                "pkt_rx_len",
                                serde_json::Value::from(audio_pkt_rx.len() as i64),
                            ),
                            (
                                "audio_tx_len",
                                serde_json::Value::from(audio_tx.len() as i64),
                            ),
                            ("clock_playing", serde_json::Value::from(clock.is_playing())),
                            ("clock_seeking", serde_json::Value::from(clock.is_seeking())),
                        ],
                    );
                }
                pause_park_last_log = Some(now);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let msg = match recv_audio_decode_input_with_output(
            &audio_ctl_rx,
            &audio_pkt_rx,
            &clock,
            &mut held,
        ) {
            Some(m) => m,
            // demux 側が exit (= run_decoder 終了 / cancel) → channel sender drop →
            // 自スレッドも exit。
            None => break,
        };
        match msg {
            AudioDecodeInput::Control(AudioControlMsg::Flush {
                serial,
                seek_target_secs,
                trim_before_secs,
                replace_setup,
            }) => {
                log_audio_resample_boundary(
                    "seek_flush_before",
                    &setup,
                    current_seek_serial,
                    &resample_timeline,
                    0,
                );
                if let Some(new_setup) = replace_setup {
                    let old_setup = std::mem::replace(&mut setup, *new_setup);
                    drop(old_setup);
                }
                setup.decoder.flush();
                current_seek_serial = serial;
                drop_before_secs = trim_before_secs;
                current_seek_target_secs = seek_target_secs;
                if let Err(error) = reset_audio_resampler(&mut setup) {
                    crate::logger::log(format!(
                        "[audio-decode] resampler seek reset failed: serial={serial} error={error}"
                    ));
                    break 'outer;
                }
                resample_timeline = AudioResampleTimeline::default();
                log_audio_resample_boundary(
                    "seek_reset_codec_swr",
                    &setup,
                    serial,
                    &resample_timeline,
                    0,
                );
            }
            AudioDecodeInput::Packet(AudioPacketMsg::Eof { serial }) => {
                if !packet_matches_seek(serial, current_seek_serial, &clock) {
                    continue;
                }
                // 残フレーム drain: send_eof + receive_frame ループで decoder 内の
                // 残サンプルを最後まで取り出して送る。これにより末尾の数十 ms が
                // 抜けない。FFmpeg の API では NULL packet で EOF flush を伝える。
                //
                use ffmpeg_the_third::ffi::avcodec_send_packet;
                unsafe {
                    let _ = avcodec_send_packet(setup.decoder.as_mut_ptr(), std::ptr::null());
                }
                let mut frame = Audio::empty();
                while setup.decoder.receive_frame(&mut frame).is_ok() {
                    if cancel.load(Ordering::Acquire)
                        || clock.audio_output_request.get().is_some_and(|r| r.ended())
                    {
                        break 'outer;
                    }
                    if !emit_audio_frame(
                        &mut setup,
                        &mut frame,
                        &mut drop_before_secs,
                        current_seek_serial,
                        current_seek_target_secs,
                        None,
                        &mut resample_timeline,
                        &clock,
                        &audio_tx,
                        &engine_state,
                        &cancel,
                    ) {
                        break 'outer;
                    }
                }
                if !drain_audio_resampler(
                    &mut setup,
                    &mut resample_timeline,
                    &mut drop_before_secs,
                    current_seek_serial,
                    current_seek_target_secs,
                    &clock,
                    &audio_tx,
                    &engine_state,
                    &cancel,
                    "eos",
                ) {
                    break 'outer;
                }
                // Decoded EOS includes codec and resampler output committed to the pump channel.
                clock.note_audio_decoded_eos(serial);
                // EOF 後 decoder を flush して次回の Packet/Flush に備える。
                setup.decoder.flush();
            }
            AudioDecodeInput::Packet(AudioPacketMsg::Packet { serial, packet }) => {
                let live_seek_serial = clock.current_seek_serial();
                if !packet_matches_seek(serial, current_seek_serial, &clock) {
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "audio",
                            "stale_packet_drop",
                            None,
                            0,
                            &[
                                ("packet_serial", serde_json::Value::from(serial as i64)),
                                (
                                    "decoder_serial",
                                    serde_json::Value::from(current_seek_serial as i64),
                                ),
                                (
                                    "live_serial",
                                    serde_json::Value::from(live_seek_serial as i64),
                                ),
                                (
                                    "reason",
                                    serde_json::Value::from(if serial != live_seek_serial {
                                        "live_seek_advanced"
                                    } else {
                                        "decoder_serial_mismatch"
                                    }),
                                ),
                            ],
                        );
                    }
                    continue;
                }
                // Phase 8.E: post-seek audio preroll を packet 段階で **decode せず**
                // 切り捨てる。avformat は seek backward 後 keyframe 直前から packets
                // を返すため、音声 stream は target から数百 ms 前の packets が連続
                // して届く。旧コードはそれらを send_packet → receive_frame → resample
                // → drop_before_secs でドロップしていたが、デコード + resample が
                // 1 packet ~5ms かかり 50 packets で 250ms 分 demux ループが詰まり、
                // 結果として post-seek の音声出力が ~1 秒途切れる現象に直結していた。
                // packet の pts + duration が target より明確に前なら decode をスキップ。
                // (packet boundary 上では target を跨ぐもののみデコードして
                //  drop_before_secs の sample-level trim 経路で正確に切り出す。)
                if let Some(min) = drop_before_secs {
                    let pkt_pts = packet_timestamp(&packet).unwrap_or(i64::MIN);
                    if pkt_pts != i64::MIN {
                        let pkt_pts_secs = setup.timeline.raw_to_media_secs(
                            (pkt_pts as f64) * setup.time_base_num / setup.time_base_den,
                        );
                        let pkt_dur_secs = (packet.duration().max(0) as f64) * setup.time_base_num
                            / setup.time_base_den;
                        if pkt_pts_secs + pkt_dur_secs < min - 0.020 {
                            continue;
                        }
                    }
                }
                let packet_decode_t0 = std::time::Instant::now();
                if let Err(e) = setup.decoder.send_packet(&packet) {
                    crate::logger::log(format!("audio send_packet: {e}"));
                    continue;
                }
                let mut frame = Audio::empty();
                while setup.decoder.receive_frame(&mut frame).is_ok() {
                    if cancel.load(Ordering::Acquire)
                        || clock.audio_output_request.get().is_some_and(|r| r.ended())
                    {
                        break 'outer;
                    }
                    if clock.current_seek_serial() != current_seek_serial {
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "audio",
                                "stale_frame_drop",
                                None,
                                0,
                                &[
                                    (
                                        "decoder_serial",
                                        serde_json::Value::from(current_seek_serial as i64),
                                    ),
                                    (
                                        "live_serial",
                                        serde_json::Value::from(clock.current_seek_serial() as i64),
                                    ),
                                    ("reason", serde_json::Value::from("live_seek_advanced")),
                                ],
                            );
                        }
                        break;
                    }
                    if !emit_audio_frame(
                        &mut setup,
                        &mut frame,
                        &mut drop_before_secs,
                        current_seek_serial,
                        current_seek_target_secs,
                        Some(packet_decode_t0.elapsed().as_secs_f64() * 1000.0),
                        &mut resample_timeline,
                        &clock,
                        &audio_tx,
                        &engine_state,
                        &cancel,
                    ) {
                        break 'outer;
                    }
                }
            }
        }
    }
}

/// 1 audio frame を resample → trim → AudioFrame 化 → audio_tx に送出。
///
/// 戻り値: false なら audio_tx が disconnected なので呼び出し元はスレッド終了する。
/// drop_before_secs は preroll trim で drain した結果ここで `None` に戻ることがある。

/// swr resample 出力 frame 用のバッファサイズ (samples) を計算する。
/// 標準 FFmpeg パターン (av_rescale_rnd 相当):
///
/// ```text
/// out_samples = ceil(in_samples * out_rate / in_rate) + delay_output + safety
/// ```
///
/// ⚠️ `delay_out_samples` は **出力サンプル単位** (= `Delay::output`) で渡すこと。
/// レート換算 (`* out_rate / in_rate`) は入力サンプル数のみに適用し、delay には
/// 適用しない。delay にもレート換算をかけてしまうと downsample (例: 96k→44.1k) で
/// 既存 delay 分を過小見積もりし、swr 内部 delay にサンプルが残る。
///
/// `safety` は swr 位相補間の丸め誤差吸収用 (典型 32 sample = 0.7ms @ 44.1kHz)。
fn resample_output_buffer_samples(
    in_samples: u64,
    in_rate: u32,
    out_rate: u32,
    delay_out_samples: u64,
    safety: u64,
) -> usize {
    let rate_converted = (in_samples * out_rate as u64).div_ceil(in_rate as u64);
    (rate_converted + delay_out_samples + safety) as usize
}

fn reset_audio_resampler(setup: &mut AudioSetup) -> Result<(), ffmpeg_the_third::Error> {
    // The audio worker exclusively owns this initialized context. FFmpeg permits
    // close/init with the same configured layouts/rates, discarding sample history.
    let result = unsafe {
        let context = setup.resampler.as_mut_ptr();
        ffmpeg_the_third::ffi::swr_close(context);
        ffmpeg_the_third::ffi::swr_init(context)
    };
    if result < 0 {
        Err(ffmpeg_the_third::Error::from(result))
    } else {
        Ok(())
    }
}

fn audio_resampler_delay_frames(setup: &AudioSetup, rate: u32) -> i64 {
    // Context::delay() queries with base=1 and rounds a subsecond delay to zero.
    // Read in sample units for allocation and diagnostics instead.
    unsafe {
        ffmpeg_the_third::ffi::swr_get_delay(setup.resampler.as_ptr() as *mut _, i64::from(rate))
    }
}

fn log_audio_resample_boundary(
    event: &'static str,
    setup: &AudioSetup,
    serial: u64,
    timeline: &AudioResampleTimeline,
    flushed_frames: usize,
) {
    let input_end = timeline.0.as_ref().map(|position| {
        setup
            .timeline
            .raw_to_media_secs(position.expected_input_end)
    });
    let output_end = timeline
        .output_pts()
        .map(|pts| setup.timeline.raw_to_media_secs(pts));
    let input_delay = audio_resampler_delay_frames(setup, setup.input_rate);
    let output_delay = audio_resampler_delay_frames(setup, setup.out_rate);
    crate::logger::log(format!(
        "[audio-decode] resampler {event}: serial={serial} stream={} input_rate={} output_rate={} flushed_frames={flushed_frames} input_end={input_end:?} output_end={output_end:?} filter_delay_input_frames={input_delay} filter_delay_output_frames={output_delay}",
        setup.stream_idx, setup.input_rate, setup.out_rate,
    ));
    if crate::perf::is_enabled() {
        crate::perf::event(
            "audio",
            event,
            None,
            serial,
            &[
                ("serial", serde_json::Value::from(serial)),
                ("stream_index", serde_json::Value::from(setup.stream_idx)),
                ("input_rate", serde_json::Value::from(setup.input_rate)),
                ("output_rate", serde_json::Value::from(setup.out_rate)),
                ("flushed_frames", serde_json::Value::from(flushed_frames)),
                (
                    "input_end",
                    input_end
                        .map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                ),
                (
                    "output_end",
                    output_end
                        .map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                ),
                (
                    "filter_delay_input_frames",
                    serde_json::Value::from(input_delay),
                ),
                (
                    "filter_delay_output_frames",
                    serde_json::Value::from(output_delay),
                ),
            ],
        );
    }
}

fn drain_audio_resampler(
    setup: &mut AudioSetup,
    timeline: &mut AudioResampleTimeline,
    drop_before_secs: &mut Option<f64>,
    serial: u64,
    seek_target_secs: Option<f64>,
    clock: &AvClock,
    audio_tx: &Sender<AudioFrame>,
    engine_state: &std::sync::atomic::AtomicU8,
    cancel: &AtomicBool,
    boundary: &'static str,
) -> bool {
    use ffmpeg_the_third::format::sample::{Sample, Type as SampleType};
    use ffmpeg_the_third::util::frame::audio::Audio;
    if cancel.load(Ordering::Acquire) || clock.audio_output_request.get().is_some_and(|r| r.ended())
    {
        return false;
    }
    let mut flushed_frames = 0;
    // The same-rate multichannel fast path never sends input to swr.
    if setup.fast_downmix.is_none() && timeline.output_pts().is_some() {
        loop {
            if cancel.load(Ordering::Acquire)
                || clock.audio_output_request.get().is_some_and(|r| r.ended())
            {
                return false;
            }
            if clock.current_seek_serial() != serial {
                return true;
            }
            let emit_t0 = std::time::Instant::now();
            let capacity = audio_resampler_delay_frames(setup, setup.out_rate).max(0) as usize + 32;
            let mut output = Audio::empty();
            unsafe {
                output.alloc(
                    Sample::F32(SampleType::Packed),
                    capacity,
                    ffmpeg_the_third::ChannelLayoutMask::STEREO,
                );
                output.set_rate(setup.out_rate);
            }
            if let Err(error) = setup.resampler.flush(&mut output) {
                crate::logger::log(format!(
                    "[audio-decode] resampler {boundary} drain failed: serial={serial} error={error}"
                ));
                return false;
            }
            let frames = output.samples();
            if frames == 0 {
                break;
            }
            // Packed stereo f32 contains exactly frames*2 elements; omit alignment padding.
            let samples = unsafe {
                let data = (*output.as_ptr()).data[0] as *const f32;
                std::slice::from_raw_parts(data, frames * 2).to_vec()
            };
            let pts_secs = timeline.output_pts().expect("resampler has accepted input");
            timeline.advance_output(frames, setup.out_rate);
            flushed_frames += frames;
            let convert_ms = emit_t0.elapsed().as_secs_f64() * 1000.0;
            if !emit_audio_samples(
                setup,
                ConvertedAudio {
                    samples,
                    pts_secs,
                    raw_pts_secs: None,
                    pts_synthesized: true,
                    audio_path: "swr_flush",
                    decode_wait_ms: None,
                    convert_ms,
                    emit_t0,
                },
                drop_before_secs,
                serial,
                seek_target_secs,
                clock,
                audio_tx,
                engine_state,
                cancel,
            ) {
                return false;
            }
        }
    }
    log_audio_resample_boundary(boundary, setup, serial, timeline, flushed_frames);
    true
}

fn emit_audio_frame(
    setup: &mut AudioSetup,
    frame: &mut ffmpeg_the_third::util::frame::audio::Audio,
    drop_before_secs: &mut Option<f64>,
    current_seek_serial: u64,
    current_seek_target_secs: Option<f64>,
    decode_wait_ms: Option<f64>,
    resample_timeline: &mut AudioResampleTimeline,
    clock: &AvClock,
    audio_tx: &Sender<AudioFrame>,
    engine_state: &std::sync::atomic::AtomicU8,
    cancel: &AtomicBool,
) -> bool {
    use ffmpeg::format::sample::{Sample, Type as SampleType};
    use ffmpeg::util::frame::audio::Audio;
    use ffmpeg_the_third as ffmpeg;

    if cancel.load(Ordering::Acquire) || clock.audio_output_request.get().is_some_and(|r| r.ended())
    {
        return false;
    }
    let emit_t0 = std::time::Instant::now();
    let raw_pts_secs = audio_frame_timestamp(frame)
        .map(|pts| (pts as f64) * setup.time_base_num / setup.time_base_den);
    let input_timing =
        resample_timeline.input_timing(raw_pts_secs, setup.time_base_num / setup.time_base_den);
    if input_timing.discontinuity {
        // Old filter history belongs before the source gap. Emit it there, then
        // start the new input segment with a clean converter and timeline.
        if !drain_audio_resampler(
            setup,
            resample_timeline,
            drop_before_secs,
            current_seek_serial,
            current_seek_target_secs,
            clock,
            audio_tx,
            engine_state,
            cancel,
            "source_gap",
        ) {
            return false;
        }
        if let Err(error) = reset_audio_resampler(setup) {
            crate::logger::log(format!(
                "[audio-decode] resampler source-gap reset failed: serial={current_seek_serial} error={error}"
            ));
            return false;
        }
        *resample_timeline = AudioResampleTimeline::default();
    }
    const CHANNELS: usize = 2;
    let convert_t0 = std::time::Instant::now();
    let (samples, audio_path): (Vec<f32>, &'static str) = if let Some(downmix) = &setup.fast_downmix
    {
        match downmix.run(frame) {
            Some(samples) => (samples, "fast_downmix"),
            None => return true,
        }
    } else {
        // resampler は `setup` 構築時に正規化済みレイアウトで作られている。
        // 各 frame の `ch_layout` も未指定なら同じ正規化を適用し、resampler が
        // 期待する入力レイアウトと一致させる (mono を stereo 扱いするとチャンネル
        // 解釈ミス / swr_convert_frame エラーになる)。
        let (frame_layout, frame_layout_substituted) =
            normalize_audio_input_layout(frame.ch_layout());
        if frame_layout_substituted {
            frame.set_ch_layout(frame_layout);
        }
        // ⚠️ output frame を **正しいサイズ**で pre-allocate する。
        //
        // ffmpeg-the-third 3.0.2 の `Context::run()` は `output.is_empty()` の
        // ときに `output.alloc(format, input.samples(), layout)` で確保するが、
        // これは入力サンプル数を出力サンプル数として使っており、サンプル
        // レート変換 (例: 32kHz AAC → 44.1kHz) で不足する。32k→44.1k の
        // 場合、本来 1024 * 44100 / 32000 ≈ 1411 samples 必要だが 1024 しか
        // 確保されず、約 27% (= 1 - in_rate/out_rate) のサンプルが swr
        // 内部 delay に取り残される。これが累積し audio buffer が想定より
        // 早く尽きて、動画末尾が無音になる。
        //
        // ここで標準 FFmpeg パターン (av_rescale_rnd 相当) で
        //   out_samples = ceil(in_samples * out_rate / in_rate) + delay_output + safety
        // を計算し、`av_frame_get_buffer` 済みの output を渡すことで
        // `Context::run()` の誤った alloc 経路をスキップする。
        //
        // ⚠️ `Delay::output` は **既に出力サンプル単位** なので、レート換算
        // (`* out_rate / in_rate`) を**かけずに**そのまま加算する。
        // 過去の実装で `(in_samples + delay_output) * out_rate / in_rate` と
        // していたが、これは delay を out_rate/in_rate 倍してしまう誤りで、
        // upsample (32k→44.1k) では過大確保で偶然安全側、downsample
        // (96k→44.1k) では過小見積もりとなり swr 内部 delay にサンプルが
        // 残る危険があった (Codex 指摘)。
        let in_samples = frame.samples();
        if in_samples == 0 {
            // No input is accepted by swr for an empty frame.
            return true;
        }
        let delay_out_samples = audio_resampler_delay_frames(setup, setup.out_rate).max(0) as u64;
        // SAFETY margin: swr 位相補間の丸め誤差吸収用。32 sample / 44.1kHz
        // = 0.7ms 相当で十分なバッファ。
        const SWR_OUTPUT_SAFETY_SAMPLES: u64 = 32;
        let out_samples = resample_output_buffer_samples(
            in_samples as u64,
            setup.input_rate,
            setup.out_rate,
            delay_out_samples,
            SWR_OUTPUT_SAFETY_SAMPLES,
        );
        let mut resampled = Audio::empty();
        unsafe {
            resampled.alloc(
                Sample::F32(SampleType::Packed),
                out_samples,
                ffmpeg::ChannelLayoutMask::STEREO,
            );
            resampled.set_rate(setup.out_rate);
        }
        if let Err(e) = setup.resampler.run(frame, &mut resampled) {
            crate::logger::log(format!("swr resample: {e}"));
            return true; // 1 frame 失敗は致命的でない
        }
        // 1 plane (packed) の f32 を取り出す。
        //
        // ⚠️ **`data(0)` は使わない**。`data(0)` が返すスライスは
        // ffmpeg-the-third の `linesize[0]` ベースで、SIMD アラインメント
        // のため **実サンプル数より大きいバイト列を返す**。
        // `chunks_exact(4)` で f32 化すると末尾のパディング
        // (未初期化メモリ or 0) も f32 として再生してしまい、
        // 強い "ブチブチ" ノイズの原因になる。
        //
        // door_player と同じく `(*frame.as_ptr()).data[0]` を直接 `*const f32`
        // としてキャストし、要素数 = `samples * channels` (= 実サンプル数)
        // を指定して `from_raw_parts` でスライス化する。これにより
        // FFmpeg の linesize パディングを完全にスキップできる。
        //
        // SAFETY:
        //   - resampled は packed format (Sample::F32(Type::Packed))
        //   - data[0] は frame の生存中有効
        //   - samples * channels * sizeof(f32) バイトは確実にアロケート済み
        //   - resampler.run() の出力なので i32 オーバーフローは起きない
        let nb_samples = resampled.samples();
        if nb_samples == 0 {
            resample_timeline.accept_input(input_timing, frame.samples(), setup.input_rate);
            return true;
        }
        // ランタイム不変条件チェック (Codex P3): resampler の出力が
        // 期待通り f32 packed であること。デバッグ時に format/layout
        // を取り違えていれば即座に panic で気付ける。
        debug_assert_eq!(resampled.format(), Sample::F32(SampleType::Packed));
        debug_assert!(resampled.is_packed());
        let element_count = nb_samples * CHANNELS;
        let samples = unsafe {
            let raw_ptr = (*resampled.as_ptr()).data[0] as *const f32;
            debug_assert!(!raw_ptr.is_null());
            std::slice::from_raw_parts(raw_ptr, element_count).to_vec()
        };
        (samples, "swr")
    };
    let convert_ms = convert_t0.elapsed().as_secs_f64() * 1000.0;
    resample_timeline.accept_input(input_timing, frame.samples(), setup.input_rate);
    let pts_secs = resample_timeline
        .output_pts()
        .expect("accepted audio input");
    resample_timeline.advance_output(samples.len() / CHANNELS, setup.out_rate);
    emit_audio_samples(
        setup,
        ConvertedAudio {
            samples,
            pts_secs,
            raw_pts_secs,
            pts_synthesized: input_timing.synthesized,
            audio_path,
            decode_wait_ms,
            convert_ms,
            emit_t0,
        },
        drop_before_secs,
        current_seek_serial,
        current_seek_target_secs,
        clock,
        audio_tx,
        engine_state,
        cancel,
    )
}

struct ConvertedAudio {
    samples: Vec<f32>,
    pts_secs: f64,
    raw_pts_secs: Option<f64>,
    pts_synthesized: bool,
    audio_path: &'static str,
    decode_wait_ms: Option<f64>,
    convert_ms: f64,
    emit_t0: std::time::Instant,
}

/// Both ordinary conversion and EOS use the same trim, generation and channel accounting.
fn emit_audio_samples(
    setup: &AudioSetup,
    converted: ConvertedAudio,
    drop_before_secs: &mut Option<f64>,
    current_seek_serial: u64,
    current_seek_target_secs: Option<f64>,
    clock: &AvClock,
    audio_tx: &Sender<AudioFrame>,
    engine_state: &std::sync::atomic::AtomicU8,
    cancel: &AtomicBool,
) -> bool {
    if cancel.load(Ordering::Acquire) || clock.audio_output_request.get().is_some_and(|r| r.ended())
    {
        return false;
    }
    let ConvertedAudio {
        mut samples,
        mut pts_secs,
        raw_pts_secs,
        pts_synthesized,
        audio_path,
        decode_wait_ms,
        convert_ms,
        emit_t0,
    } = converted;
    // The resampler keeps its raw source timeline; trim, clocks and diagnostics
    // leave this lane exclusively in media seconds, including the EOF tail.
    pts_secs = setup.timeline.raw_to_media_secs(pts_secs);
    let raw_pts_secs = raw_pts_secs.map(|pts| setup.timeline.raw_to_media_secs(pts));
    const CHANNELS: usize = 2;
    // post-seek preroll の trim:
    // avformat_seek は keyframe に戻るので、target_secs 未満の
    // 音声フレームが届く。完全に target 前ならフレーム破棄、
    // 跨ぐなら先頭 N サンプルを drain して target ぴったりから始める。
    if let Some(min) = *drop_before_secs {
        let frame_secs = (samples.len() / CHANNELS) as f64 / setup.out_rate as f64;
        if pts_secs + frame_secs <= min {
            // 完全に target 前 → 捨てる
            return true;
        }
        if pts_secs < min {
            let skip_pairs = ((min - pts_secs) * setup.out_rate as f64).ceil() as usize;
            let skip = (skip_pairs * CHANNELS).min(samples.len());
            samples.drain(..skip);
            pts_secs = min;
            if samples.is_empty() {
                return true;
            }
        } else {
            // target に到達 → preroll guard 解除
            *drop_before_secs = None;
        }
    }

    // 1 stereo pair = 2 float (samples_per_sec stereo = setup.out_rate * 2)
    let frame_sample_pairs = samples.len() / CHANNELS;
    let duration_secs = frame_sample_pairs as f64 / setup.out_rate as f64;
    if cancel.load(Ordering::Acquire) || clock.audio_output_request.get().is_some_and(|r| r.ended())
    {
        return false;
    }
    if clock.current_seek_serial() != current_seek_serial {
        if crate::perf::is_enabled() {
            crate::perf::event(
                "audio",
                "stale_frame_drop",
                None,
                0,
                &[
                    ("pts", serde_json::Value::from(pts_secs)),
                    (
                        "decoder_serial",
                        serde_json::Value::from(current_seek_serial as i64),
                    ),
                    (
                        "live_serial",
                        serde_json::Value::from(clock.current_seek_serial() as i64),
                    ),
                    (
                        "reason",
                        serde_json::Value::from("pre_send_live_seek_advanced"),
                    ),
                ],
            );
        }
        return true;
    }
    let (speed_at_enqueue, audio_tx_accounting_epoch) = clock.audio_tx_accounting_snapshot();
    let queued_wall_secs =
        duration_secs / speed_at_enqueue.max(crate::video::clock::MIN_PLAYBACK_SPEED);
    let frame_out = AudioFrame {
        samples,
        pts_secs,
        seek_serial: current_seek_serial,
        stream_index: setup.stream_idx,
        duration_secs,
        queued_wall_secs,
        audio_tx_accounting_epoch,
        seek_target_secs: current_seek_target_secs,
    };
    // tx queued 合計を **send 前に加算**。pump.recv 後の減算と
    // 競合しないよう順序を保つ。失敗時はロールバック。
    clock.add_audio_tx_queued_secs_for_epoch(queued_wall_secs, audio_tx_accounting_epoch);
    let send_t0 = std::time::Instant::now();
    let mut wait_diagnostics = SendWaitDiagnostics::new(
        clock,
        engine_state,
        cancel,
        500,
        "audio",
        "frame",
        audio_tx.capacity().unwrap_or(0),
    );
    let mut pending_frame = Some(frame_out);
    loop {
        if cancel.load(Ordering::Acquire)
            || clock.audio_output_request.get().is_some_and(|r| r.ended())
        {
            clock.add_audio_tx_queued_secs_for_epoch(-queued_wall_secs, audio_tx_accounting_epoch);
            return false;
        }
        if clock.current_seek_serial() != current_seek_serial {
            clock.add_audio_tx_queued_secs_for_epoch(-queued_wall_secs, audio_tx_accounting_epoch);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "audio",
                    "stale_frame_drop",
                    None,
                    0,
                    &[
                        ("pts", serde_json::Value::from(pts_secs)),
                        (
                            "decoder_serial",
                            serde_json::Value::from(current_seek_serial as i64),
                        ),
                        (
                            "live_serial",
                            serde_json::Value::from(clock.current_seek_serial() as i64),
                        ),
                        (
                            "reason",
                            serde_json::Value::from("send_wait_live_seek_advanced"),
                        ),
                    ],
                );
            }
            return true;
        }
        let engine_st = engine_state.load(Ordering::Acquire);
        // Pause/EOF parks future decode work, but this already converted frame
        // still owns real PCM. Retain its single bounded pending send until the
        // consumer resumes; only cancellation or a new seek discards it.
        let send_wait = if engine_state_parks_decode(engine_st) {
            std::time::Duration::from_millis(50)
        } else {
            std::time::Duration::from_millis(2)
        };
        let frame = pending_frame
            .take()
            .expect("pending audio frame should exist before send_timeout");
        #[cfg(test)]
        clock.wait_before_audio_output_for_test();
        #[cfg(test)]
        if audio_tx.is_full() {
            clock.wait_at_full_audio_output_for_test();
        }
        match audio_tx.send_timeout(frame, send_wait) {
            Ok(()) => break,
            Err(crossbeam_channel::SendTimeoutError::Timeout(frame)) => {
                pending_frame = Some(frame);
                let now = std::time::Instant::now();
                let waited = now.duration_since(send_t0);
                if wait_diagnostics.periodic(audio_tx.len()) {
                    crate::logger::log(format!(
                        "[audio-decode] audio_tx send blocked {:.1}ms: serial={current_seek_serial} pts={pts_secs:.3} audio_tx_len={} engine_state={} clock_playing={} clock_seeking={}",
                        waited.as_secs_f64() * 1000.0,
                        audio_tx.len(),
                        engine_state_code_name(engine_st),
                        clock.is_playing(),
                        clock.is_seeking()
                    ));
                    if crate::perf::is_enabled() {
                        crate::perf::event(
                            "audio",
                            "frame_send_waiting",
                            None,
                            0,
                            &[
                                ("pts", serde_json::Value::from(pts_secs)),
                                (
                                    "wait_ms",
                                    serde_json::Value::from(waited.as_secs_f64() * 1000.0),
                                ),
                                (
                                    "serial",
                                    serde_json::Value::from(current_seek_serial as i64),
                                ),
                                (
                                    "audio_tx_len",
                                    serde_json::Value::from(audio_tx.len() as i64),
                                ),
                                (
                                    "engine_state",
                                    serde_json::Value::from(engine_state_code_name(engine_st)),
                                ),
                                ("clock_playing", serde_json::Value::from(clock.is_playing())),
                                ("clock_seeking", serde_json::Value::from(clock.is_seeking())),
                            ],
                        );
                    }
                }
            }
            Err(crossbeam_channel::SendTimeoutError::Disconnected(_)) => {
                wait_diagnostics.end_reason = "disconnected";
                clock.add_audio_tx_queued_secs_for_epoch(
                    -queued_wall_secs,
                    audio_tx_accounting_epoch,
                );
                return false;
            }
        }
    }
    drop(wait_diagnostics);
    let send_wait_ms = send_t0.elapsed().as_secs_f64() * 1000.0;
    if crate::perf::is_enabled() {
        crate::perf::event(
            "audio",
            "frame",
            None,
            0,
            &[
                ("pts", serde_json::Value::from(pts_secs)),
                ("duration_secs", serde_json::Value::from(duration_secs)),
                (
                    "sample_pairs",
                    serde_json::Value::from(frame_sample_pairs as i64),
                ),
                ("path", serde_json::Value::from(audio_path)),
                (
                    "raw_pts",
                    raw_pts_secs
                        .map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                ),
                ("pts_synthesized", serde_json::Value::from(pts_synthesized)),
                (
                    "input_format",
                    serde_json::Value::from(setup.input_format.as_str()),
                ),
                (
                    "decode_wait_ms",
                    decode_wait_ms
                        .map(serde_json::Value::from)
                        .unwrap_or(serde_json::Value::Null),
                ),
                ("convert_ms", serde_json::Value::from(convert_ms)),
                ("send_wait_ms", serde_json::Value::from(send_wait_ms)),
                (
                    "total_ms",
                    serde_json::Value::from(emit_t0.elapsed().as_secs_f64() * 1000.0),
                ),
                (
                    "input_channels",
                    serde_json::Value::from(setup.input_channels as i64),
                ),
                (
                    "audio_tx_queued_secs",
                    serde_json::Value::from(clock.audio_tx_queued_secs()),
                ),
                (
                    "seek_serial",
                    serde_json::Value::from(i64::try_from(current_seek_serial).unwrap_or(i64::MAX)),
                ),
            ],
        );
    }
    true
}

pub(crate) fn normalize_audio_input_layout(
    layout: ffmpeg_the_third::ChannelLayout<'_>,
) -> (ffmpeg_the_third::ChannelLayout<'static>, bool) {
    // ffmpeg-the-third の `ResampleContext::get2` は入力レイアウトに対して
    // `ChannelLayout::mask().unwrap()` を呼ぶ。古い WMV/WMA など一部のファイルは
    // チャンネル数だけ判明していてレイアウト順が AV_CHANNEL_ORDER_UNSPEC になり、
    // その場合 `mask()` が `None` を返して get2 内で panic する。panic はデコーダー
    // スレッドを巻き込んで死なせるため、再生が「デコード開始中」のまま固まる。
    // mask を持たないレイアウトは、チャンネル数に応じた既定レイアウト (mono/stereo
    // /5.1 等、いずれも native order で mask あり) へ差し替えてから渡す。
    if layout.mask().is_some() {
        return (
            ffmpeg_the_third::ChannelLayout::from(layout.into_owned()),
            false,
        );
    }
    let channels = layout.channels();
    let substitute = ffmpeg_the_third::ChannelLayout::default_for_channels(channels);
    if substitute.mask().is_some() {
        return (substitute, true);
    }
    // channels==0 など default_for_channels でも mask が取れない場合の最終手段。
    let fallback = if channels >= 2 {
        ffmpeg_the_third::ChannelLayout::STEREO
    } else {
        ffmpeg_the_third::ChannelLayout::MONO
    };
    (fallback, true)
}

fn audio_context_layout_summary(ctx: &ffmpeg_the_third::codec::context::Context) -> (u32, String) {
    unsafe {
        let avctx = ffmpeg_the_third::AsPtr::as_ptr(ctx);
        let layout = ffmpeg_the_third::ChannelLayout::from(&(*avctx).ch_layout);
        let desc = layout.description();
        (
            layout.channels(),
            if desc.is_empty() {
                "unknown".to_string()
            } else {
                desc
            },
        )
    }
}

fn request_stereo_audio_decoder_output(
    ctx: &mut ffmpeg_the_third::codec::context::Context,
    codec_name: &str,
    input_channels: u32,
    input_layout_desc: &str,
) -> bool {
    // mIV の audio output / VST chain は stereo 固定なので、multichannel decoder には
    // 可能なら最初から stereo 出力を要求する。WMA Pro 5.1ch などで、重い
    // 6ch decode + swresample downmix 経路を避けるための互換ワークアラウンド。
    let _ = ctx;
    if input_channels <= 2 {
        return false;
    }

    crate::logger::log(format!(
        "audio decoder stereo request unavailable: codec={codec_name} input_layout=\"{input_layout_desc}\" input_channels={input_channels}"
    ));
    false
}

#[derive(Clone, Debug)]
struct DownmixEntry {
    plane: usize,
    left: f32,
    right: f32,
    name: String,
}

#[derive(Clone, Debug)]
pub(crate) struct FastDownmixToStereo {
    channels: usize,
    format: ffmpeg_the_third::format::sample::Sample,
    entries: Vec<DownmixEntry>,
}

impl FastDownmixToStereo {
    pub(crate) fn new(
        input_format: ffmpeg_the_third::format::sample::Sample,
        input_layout: &ffmpeg_the_third::ChannelLayout<'_>,
        input_rate: u32,
        output_rate: u32,
    ) -> Option<Self> {
        use ffmpeg_the_third as ffmpeg;

        let channels = input_layout.channels() as usize;
        if !Self::supports_format(input_format) || channels <= 2 || input_rate != output_rate {
            return None;
        }

        let mut entries = Self::entries_for_layout(input_layout, channels);
        if entries.is_empty() {
            // Some legacy files only expose the channel count. Fall back to
            // FFmpeg's default ordering for that count so 5.1/7.1 material can
            // still use the fast path without assuming every file is 5.1.
            let fallback = ffmpeg::ChannelLayout::default_for_channels(channels as u32);
            entries = Self::entries_for_layout(&fallback, channels);
        }
        if entries.is_empty() {
            return None;
        }

        let this = Self {
            channels,
            format: input_format,
            entries,
        };

        let map = this
            .entries
            .iter()
            .map(|entry| {
                format!(
                    "{}:{}:{:.3}/{:.3}",
                    entry.plane, entry.name, entry.left, entry.right
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        crate::logger::log(format!(
            "audio fast downmix enabled: layout=\"{}\" format={} channels={} map={map}",
            input_layout.description(),
            input_format.name(),
            channels,
        ));
        Some(this)
    }

    fn supports_format(format: ffmpeg_the_third::format::sample::Sample) -> bool {
        use ffmpeg::format::sample::{Sample, Type as SampleType};
        use ffmpeg_the_third as ffmpeg;

        matches!(
            format,
            Sample::F32(SampleType::Planar)
                | Sample::F32(SampleType::Packed)
                | Sample::I32(SampleType::Planar)
                | Sample::I32(SampleType::Packed)
                | Sample::I16(SampleType::Planar)
                | Sample::I16(SampleType::Packed)
        )
    }

    fn entries_for_layout(
        layout: &ffmpeg_the_third::ChannelLayout<'_>,
        channels: usize,
    ) -> Vec<DownmixEntry> {
        // Keep multichannel fold-down below the limiter in dense 5.1/7.1
        // material. This is intentionally conservative; users can still raise
        // gain downstream, while clipping before VST/CPAL is much harder to fix.
        const HEADROOM: f32 = 0.6;

        let mut entries = Vec::new();
        for plane in 0..channels {
            let channel = layout.channel_from_index(plane as u32);
            let (left, right) = Self::stereo_coeffs(channel);
            if left == 0.0 && right == 0.0 {
                continue;
            }
            entries.push(DownmixEntry {
                plane,
                left: left * HEADROOM,
                right: right * HEADROOM,
                name: channel.name(),
            });
        }
        entries
    }

    fn stereo_coeffs(channel: ffmpeg_the_third::Channel) -> (f32, f32) {
        use ffmpeg_the_third::Channel::*;

        const CENTER: f32 = 0.707_106_77;
        const SURROUND: f32 = 0.707_106_77;
        const HEIGHT_SIDE: f32 = 0.707_106_77;
        const HEIGHT_CENTER: f32 = 0.5;

        match channel {
            FrontLeft | StereoLeft => (1.0, 0.0),
            FrontRight | StereoRight => (0.0, 1.0),
            FrontCenter | TopCenter | TopFrontCenter | TopBackCenter | BottomFrontCenter
            | BackCenter => (CENTER, CENTER),
            LowFrequency | LowFrequency2 | Unused | Unknown | None => (0.0, 0.0),
            BackLeft | SideLeft | FrontLeftOfCenter | WideLeft | SurroundDirectLeft => {
                (SURROUND, 0.0)
            }
            BackRight | SideRight | FrontRightOfCenter | WideRight | SurroundDirectRight => {
                (0.0, SURROUND)
            }
            TopFrontLeft | TopBackLeft | TopSideLeft | BottomFrontLeft => (HEIGHT_SIDE, 0.0),
            TopFrontRight | TopBackRight | TopSideRight | BottomFrontRight => (0.0, HEIGHT_SIDE),
            SideSurroundLeft | TopSurroundLeft => (HEIGHT_SIDE, 0.0),
            SideSurroundRight | TopSurroundRight => (0.0, HEIGHT_SIDE),
            AmbisonicBase | AmbisonicEnd => (HEIGHT_CENTER, HEIGHT_CENTER),
        }
    }

    pub(crate) fn run(
        &self,
        frame: &ffmpeg_the_third::util::frame::audio::Audio,
    ) -> Option<Vec<f32>> {
        // setup 時の channels/format を前提に raw pointer を読む (mix_packed の
        // i*self.channels stride, sample_at の型解釈)。途中で layout / sample format が
        // 変わったフレーム (adaptive / broadcast / 連結 AAC・AC-3・E-AC-3 等) が来ると
        // OOB read = native crash (panic hook では捕捉不可) になる。ライブフレームを
        // 毎回検証し、不一致なら None を返して安全な resampler 経路へ落とす
        // (呼び出し側は None を既にハンドルしている。v1.0.0 安定性レビュー P3-3)。
        if frame.ch_layout().channels() as usize != self.channels || frame.format() != self.format {
            static LOGGED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                crate::logger::log(format!(
                    "audio fast downmix: frame params changed mid-stream \
                     (setup ch={} fmt={:?}, frame ch={} fmt={:?}) — falling back to resampler",
                    self.channels,
                    self.format,
                    frame.ch_layout().channels(),
                    frame.format(),
                ));
            }
            return None;
        }

        let nb_samples = frame.samples();
        if nb_samples == 0 {
            return None;
        }

        use ffmpeg::format::sample::{Sample, Type as SampleType};
        use ffmpeg_the_third as ffmpeg;

        match self.format {
            Sample::F32(SampleType::Planar) => {
                self.mix_planar(frame, |ptr, i| unsafe { *(ptr as *const f32).add(i) })
            }
            Sample::F32(SampleType::Packed) => {
                self.mix_packed(frame, |ptr, i| unsafe { *(ptr as *const f32).add(i) })
            }
            Sample::I32(SampleType::Planar) => self.mix_planar(frame, |ptr, i| unsafe {
                *(ptr as *const i32).add(i) as f32 / 2_147_483_648.0
            }),
            Sample::I32(SampleType::Packed) => self.mix_packed(frame, |ptr, i| unsafe {
                *(ptr as *const i32).add(i) as f32 / 2_147_483_648.0
            }),
            Sample::I16(SampleType::Planar) => self.mix_planar(frame, |ptr, i| unsafe {
                *(ptr as *const i16).add(i) as f32 / 32_768.0
            }),
            Sample::I16(SampleType::Packed) => self.mix_packed(frame, |ptr, i| unsafe {
                *(ptr as *const i16).add(i) as f32 / 32_768.0
            }),
            _ => None,
        }
    }

    fn mix_planar<F>(
        &self,
        frame: &ffmpeg_the_third::util::frame::audio::Audio,
        mut sample_at: F,
    ) -> Option<Vec<f32>>
    where
        F: FnMut(*const u8, usize) -> f32,
    {
        let nb_samples = frame.samples();
        let mut out = vec![0.0; nb_samples * 2];
        for entry in &self.entries {
            let plane = self.plane_ptr(frame, entry.plane)?;
            for i in 0..nb_samples {
                let sample = sample_at(plane, i);
                let out_idx = i * 2;
                out[out_idx] += sample * entry.left;
                out[out_idx + 1] += sample * entry.right;
            }
        }
        Some(out)
    }

    fn mix_packed<F>(
        &self,
        frame: &ffmpeg_the_third::util::frame::audio::Audio,
        mut sample_at: F,
    ) -> Option<Vec<f32>>
    where
        F: FnMut(*const u8, usize) -> f32,
    {
        let nb_samples = frame.samples();
        let base = self.packed_ptr(frame)?;
        let mut out = vec![0.0; nb_samples * 2];
        for i in 0..nb_samples {
            let frame_base = i * self.channels;
            let out_idx = i * 2;
            for entry in &self.entries {
                let sample = sample_at(base, frame_base + entry.plane);
                out[out_idx] += sample * entry.left;
                out[out_idx + 1] += sample * entry.right;
            }
        }
        Some(out)
    }

    fn plane_ptr(
        &self,
        frame: &ffmpeg_the_third::util::frame::audio::Audio,
        plane: usize,
    ) -> Option<*const u8> {
        unsafe {
            let av = frame.as_ptr();
            let data = if !(*av).extended_data.is_null() {
                (*av).extended_data
            } else {
                (*av).data.as_ptr() as *mut *mut u8
            };
            if data.is_null() {
                return None;
            }
            let ptr = *data.add(plane) as *const u8;
            if ptr.is_null() {
                return None;
            }
            Some(ptr)
        }
    }

    fn packed_ptr(&self, frame: &ffmpeg_the_third::util::frame::audio::Audio) -> Option<*const u8> {
        unsafe {
            let av = frame.as_ptr();
            let ptr = (*av).data[0] as *const u8;
            if ptr.is_null() { None } else { Some(ptr) }
        }
    }
}

struct AudioSetup {
    timeline: MediaTimeline,
    stream_idx: usize,
    out_rate: u32,
    input_rate: u32,
    input_channels: u32,
    input_layout_desc: String,
    input_format: String,
    output_channels: u32,
    decoder_stereo_requested: bool,
    decoder_stereo_effective: bool,
    fast_downmix: Option<FastDownmixToStereo>,
    time_base_num: f64,
    time_base_den: f64,
    decoder: ffmpeg_the_third::decoder::Audio,
    resampler: ffmpeg_the_third::software::resampling::Context,
    codec_name: String,
    bit_rate_bps: i64,
}

/// Used at open and at track replacement. No routing state changes until the
/// caller has also completed seek and delivered the replacement Flush.
fn build_audio_setup(
    input: &ffmpeg_the_third::format::context::Input,
    stream_index: usize,
    target_audio_sample_rate: u32,
    timeline: MediaTimeline,
) -> Result<AudioSetup, String> {
    use ffmpeg::format::sample::{Sample, Type as SampleType};
    use ffmpeg::software::resampling::Context as ResampleContext;
    use ffmpeg_the_third as ffmpeg;

    let stream = input
        .stream(stream_index)
        .ok_or_else(|| format!("audio stream {stream_index} unavailable"))?;
    let tb = stream.time_base();
    let params = stream.parameters();
    let bit_rate_bps = params.bit_rate();
    crate::logger::log(format!(
        "audio setup: -> Context::from_parameters (stream_idx={stream_index})"
    ));
    let mut ctx = ffmpeg::codec::context::Context::from_parameters(params)
        .map_err(|e| format!("audio codec context failed: {e}"))?;
    let codec_name = ctx.id().name().to_string();
    let (container_channels, container_layout_desc) = audio_context_layout_summary(&ctx);
    let stereo_requested = request_stereo_audio_decoder_output(
        &mut ctx,
        &codec_name,
        container_channels,
        &container_layout_desc,
    );
    crate::logger::log(format!(
        "audio setup: -> ctx.decoder().audio() (codec={codec_name})"
    ));
    let mut decoder = ctx
        .decoder()
        .audio()
        .map_err(|e| format!("audio decoder open failed: {e}"))?;
    let in_fmt = decoder.format();
    let input_rate = decoder.rate();
    let (in_layout, layout_substituted) = normalize_audio_input_layout(decoder.ch_layout());
    if layout_substituted {
        crate::logger::log(format!(
            "audio channel layout unspecified ({} ch); substituting default layout \"{}\"",
            in_layout.channels(),
            in_layout.description(),
        ));
        decoder.set_ch_layout(in_layout.clone());
    }
    let out_rate = target_audio_sample_rate;
    let input_channels = in_layout.channels();
    let input_layout_desc = in_layout.description();
    let input_format = format!("{in_fmt:?}");
    let stereo_effective = input_channels <= 2;
    let fast_downmix = FastDownmixToStereo::new(in_fmt, &in_layout, input_rate, out_rate);
    crate::logger::log(format!(
        "audio setup: codec={codec_name} container_layout=\"{container_layout_desc}\" container_channels={container_channels} decoder_layout=\"{input_layout_desc}\" decoder_channels={input_channels} in_fmt={input_format} in_rate={input_rate} out_layout=stereo out_rate={out_rate} request_stereo={stereo_requested} request_effective={stereo_effective} fast_downmix={}",
        fast_downmix.is_some()
    ));
    crate::logger::log(format!(
        "audio setup: -> ResampleContext::get2 (in_fmt={input_format} in_rate={input_rate} out_rate={out_rate})"
    ));
    let result = ResampleContext::get2(
        in_fmt,
        in_layout,
        input_rate,
        Sample::F32(SampleType::Packed),
        ffmpeg::ChannelLayout::STEREO,
        out_rate,
    );
    crate::logger::log(format!(
        "audio setup: <- ResampleContext::get2 ok={}",
        result.is_ok()
    ));
    let resampler = result.map_err(|e| format!("audio resampler init failed: {e}"))?;
    Ok(AudioSetup {
        timeline,
        stream_idx: stream_index,
        out_rate,
        input_rate,
        input_channels,
        input_layout_desc,
        input_format,
        output_channels: 2,
        decoder_stereo_requested: stereo_requested,
        decoder_stereo_effective: stereo_effective,
        fast_downmix,
        time_base_num: tb.numerator() as f64,
        time_base_den: tb.denominator() as f64,
        decoder,
        resampler,
        codec_name,
        bit_rate_bps,
    })
}

/// FFmpeg の `get_format` callback が D3D11 を候補に出したかどうかを記録する。
/// callback は FFmpeg 内部 thread ではなく decode thread から呼ばれる想定だが、
/// `AVCodecContext.opaque` 経由の共有参照なので atomic にしておく。
struct HwFormatProbeState {
    callback_count: AtomicU32,
    d3d11_offered_count: AtomicU32,
    d3d11_refused_count: AtomicU32,
    #[cfg(windows)]
    gpu_video_device: Option<std::sync::Weak<crate::video::gpu_renderer::GpuVideoDevice>>,
}

impl Default for HwFormatProbeState {
    fn default() -> Self {
        Self {
            callback_count: AtomicU32::new(0),
            d3d11_offered_count: AtomicU32::new(0),
            d3d11_refused_count: AtomicU32::new(0),
            #[cfg(windows)]
            gpu_video_device: None,
        }
    }
}

impl HwFormatProbeState {
    #[cfg(windows)]
    fn with_gpu_video_device(
        gpu_video_device: Option<&Arc<crate::video::gpu_renderer::GpuVideoDevice>>,
    ) -> Self {
        Self {
            gpu_video_device: gpu_video_device.map(Arc::downgrade),
            ..Self::default()
        }
    }

    fn record_d3d11_offered(&self) {
        self.callback_count.fetch_add(1, Ordering::Relaxed);
        self.d3d11_offered_count.fetch_add(1, Ordering::Relaxed);
    }

    fn record_d3d11_refused(&self) {
        self.callback_count.fetch_add(1, Ordering::Relaxed);
        self.d3d11_refused_count.fetch_add(1, Ordering::Relaxed);
    }

    fn d3d11_refused(&self) -> bool {
        self.d3d11_refused_count.load(Ordering::Relaxed) > 0
    }

    fn callback_count(&self) -> u32 {
        self.callback_count.load(Ordering::Relaxed)
    }

    fn d3d11_offered_count(&self) -> u32 {
        self.d3d11_offered_count.load(Ordering::Relaxed)
    }

    fn d3d11_refused_count(&self) -> u32 {
        self.d3d11_refused_count.load(Ordering::Relaxed)
    }

    #[cfg(windows)]
    unsafe fn attach_cached_hw_frames_ctx(
        &self,
        avctx: *mut ffmpeg_the_third::ffi::AVCodecContext,
        hw_pix_fmt: ffmpeg_the_third::ffi::AVPixelFormat,
    ) -> Result<(), String> {
        let Some(gpu_video_device) = self
            .gpu_video_device
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
        else {
            return Err("shared GpuVideoDevice unavailable".to_string());
        };
        if avctx.is_null() {
            return Err("null AVCodecContext".to_string());
        }
        let device_ref = unsafe { (*avctx).hw_device_ctx };
        if device_ref.is_null() {
            return Err("AVCodecContext.hw_device_ctx is null".to_string());
        }
        let frames_ref = unsafe {
            gpu_video_device.acquire_cached_d3d11va_hw_frames_ctx(avctx, device_ref, hw_pix_fmt)
        }?;
        let old_ref = unsafe { (*avctx).hw_frames_ctx };
        if !old_ref.is_null() {
            let mut old_ref = old_ref;
            unsafe { ffmpeg_the_third::ffi::av_buffer_unref(&mut old_ref) };
        }
        unsafe { (*avctx).hw_frames_ctx = frames_ref };
        Ok(())
    }
}

fn should_retry_sw_after_hw_format_refusal(
    hw_active_initially: bool,
    first_frame_delivered: bool,
    fallback_attempted: bool,
    probe: Option<&HwFormatProbeState>,
) -> bool {
    hw_active_initially
        && !first_frame_delivered
        && !fallback_attempted
        && probe.map_or(false, HwFormatProbeState::d3d11_refused)
}

fn is_recoverable_send_packet_invalid_data(
    err: &ffmpeg_the_third::Error,
    first_frame_delivered: bool,
) -> bool {
    first_frame_delivered && matches!(err, ffmpeg_the_third::Error::InvalidData)
}

#[derive(Clone, Debug)]
struct D3d11vaHwFramesSnapshot {
    ref_ptr: usize,
    ctx_ptr: usize,
    ref_count: Option<i32>,
    initial_pool_size: i32,
    format: String,
    sw_format: String,
    width: i32,
    height: i32,
    estimated_pool_bytes: Option<u64>,
}

impl D3d11vaHwFramesSnapshot {
    fn without_ref_count(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.ref_count = None;
        snapshot
    }

    fn fields(&self) -> Vec<(&'static str, serde_json::Value)> {
        let mut fields = vec![
            (
                "hw_frames_ctx_ref",
                serde_json::Value::from(self.ref_ptr as u64),
            ),
            (
                "hw_frames_ctx",
                serde_json::Value::from(self.ctx_ptr as u64),
            ),
            (
                "initial_pool_size",
                serde_json::Value::from(self.initial_pool_size as i64),
            ),
            ("format", serde_json::Value::from(self.format.clone())),
            ("sw_format", serde_json::Value::from(self.sw_format.clone())),
            ("width", serde_json::Value::from(self.width as i64)),
            ("height", serde_json::Value::from(self.height as i64)),
        ];
        if let Some(ref_count) = self.ref_count {
            fields.push(("ref_count", serde_json::Value::from(ref_count as i64)));
        }
        if let Some(bytes) = self.estimated_pool_bytes {
            fields.push(("estimated_pool_bytes", serde_json::Value::from(bytes)));
            fields.push((
                "estimated_pool_mib",
                serde_json::Value::from(bytes / (1024 * 1024)),
            ));
        }
        fields
    }
}

fn d3d11va_surface_bytes_per_pixel_ratio(
    pix_fmt: ffmpeg_the_third::ffi::AVPixelFormat,
) -> Option<(u64, u64)> {
    use ffmpeg_the_third::ffi::AVPixelFormat;
    match pix_fmt {
        AVPixelFormat::AV_PIX_FMT_NV12 => Some((3, 2)),
        AVPixelFormat::AV_PIX_FMT_P010LE
        | AVPixelFormat::AV_PIX_FMT_P010BE
        | AVPixelFormat::AV_PIX_FMT_P016LE
        | AVPixelFormat::AV_PIX_FMT_P016BE => Some((3, 1)),
        _ => None,
    }
}

fn d3d11va_hwframes_snapshot_from_ref(
    hw_frames_ref: *mut ffmpeg_the_third::ffi::AVBufferRef,
) -> Option<D3d11vaHwFramesSnapshot> {
    if hw_frames_ref.is_null() {
        return None;
    }
    let ctx = unsafe { (*hw_frames_ref).data as *const ffmpeg_the_third::ffi::AVHWFramesContext };
    if ctx.is_null() {
        return None;
    }
    let ctx_ptr = ctx as usize;
    let ctx = unsafe { &*ctx };
    let estimated_pool_bytes = if ctx.initial_pool_size > 0 && ctx.width > 0 && ctx.height > 0 {
        d3d11va_surface_bytes_per_pixel_ratio(ctx.sw_format).map(|(num, den)| {
            (ctx.width as u64)
                .saturating_mul(ctx.height as u64)
                .saturating_mul(num)
                .saturating_mul(ctx.initial_pool_size as u64)
                / den
        })
    } else {
        None
    };
    Some(D3d11vaHwFramesSnapshot {
        ref_ptr: hw_frames_ref as usize,
        ctx_ptr,
        ref_count: Some(unsafe { ffmpeg_the_third::ffi::av_buffer_get_ref_count(hw_frames_ref) }),
        initial_pool_size: ctx.initial_pool_size,
        format: format!("{:?}", ctx.format),
        sw_format: format!("{:?}", ctx.sw_format),
        width: ctx.width,
        height: ctx.height,
        estimated_pool_bytes,
    })
}

fn d3d11va_hwframes_snapshot_from_decoder(
    decoder: &ffmpeg_the_third::decoder::Video,
) -> Option<D3d11vaHwFramesSnapshot> {
    let avctx = unsafe { decoder.as_ptr() };
    if avctx.is_null() {
        return None;
    }
    d3d11va_hwframes_snapshot_from_ref(unsafe { (*avctx).hw_frames_ctx })
}

fn d3d11va_hwframes_snapshot_from_frame(
    frame: &ffmpeg_the_third::util::frame::video::Video,
) -> Option<D3d11vaHwFramesSnapshot> {
    let avframe = unsafe { frame.as_ptr() };
    if avframe.is_null() {
        return None;
    }
    d3d11va_hwframes_snapshot_from_ref(unsafe { (*avframe).hw_frames_ctx })
}

struct D3d11vaHwFramesRefTracker {
    buf_ref: *mut ffmpeg_the_third::ffi::AVBufferRef,
}

impl D3d11vaHwFramesRefTracker {
    fn from_decoder(decoder: &ffmpeg_the_third::decoder::Video) -> Option<Self> {
        let avctx = unsafe { decoder.as_ptr() };
        if avctx.is_null() {
            return None;
        }
        let src = unsafe { (*avctx).hw_frames_ctx };
        if src.is_null() {
            return None;
        }
        let buf_ref = unsafe { ffmpeg_the_third::ffi::av_buffer_ref(src) };
        if buf_ref.is_null() {
            None
        } else {
            Some(Self { buf_ref })
        }
    }

    fn snapshot(&self) -> Option<D3d11vaHwFramesSnapshot> {
        d3d11va_hwframes_snapshot_from_ref(self.buf_ref)
    }
}

impl Drop for D3d11vaHwFramesRefTracker {
    fn drop(&mut self) {
        unsafe {
            ffmpeg_the_third::ffi::av_buffer_unref(&mut self.buf_ref);
        }
    }
}

fn emit_d3d11va_hwframes_event(
    event: &'static str,
    reason: &'static str,
    seek_serial: u64,
    snapshot: Option<&D3d11vaHwFramesSnapshot>,
    extras: &[(&'static str, serde_json::Value)],
) {
    if !crate::perf::is_enabled() {
        return;
    }
    let mut fields = Vec::with_capacity(8 + extras.len());
    fields.push(("reason", serde_json::Value::from(reason)));
    fields.push(("present", serde_json::Value::from(snapshot.is_some())));
    if let Some(snapshot) = snapshot {
        fields.extend(snapshot.fields());
    }
    for (key, value) in extras {
        fields.push((*key, value.clone()));
    }
    crate::perf::event("d3d11va_hwframes", event, None, seek_serial, &fields);
}

fn d3d11va_teardown_extras(
    codec: &str,
    hw_device_present: bool,
    observed_hw_frames_ctx_count: usize,
    tracking_ref_held: bool,
    tracking_ref_released: bool,
    snapshot: Option<&D3d11vaHwFramesSnapshot>,
) -> Vec<(&'static str, serde_json::Value)> {
    let mut extras = vec![
        ("codec", serde_json::Value::from(codec)),
        (
            "hw_device_present",
            serde_json::Value::from(hw_device_present),
        ),
        (
            "observed_hw_frames_ctx_count",
            serde_json::Value::from(observed_hw_frames_ctx_count as i64),
        ),
        (
            "tracking_ref_held",
            serde_json::Value::from(tracking_ref_held),
        ),
        (
            "tracking_ref_released",
            serde_json::Value::from(tracking_ref_released),
        ),
    ];
    if tracking_ref_held {
        if let Some(ref_count) = snapshot.and_then(|s| s.ref_count) {
            extras.push((
                "ref_count_excluding_tracking_ref",
                serde_json::Value::from(ref_count.saturating_sub(1) as i64),
            ));
        }
    }
    extras
}

#[cfg(windows)]
fn emit_d3d11va_decoder_teardown_vram(
    reason: &'static str,
    snapshot: Option<&D3d11vaHwFramesSnapshot>,
    extras: &[(&'static str, serde_json::Value)],
) {
    if !crate::perf::is_enabled() {
        return;
    }
    let mut fields = Vec::with_capacity(8 + extras.len());
    fields.push((
        "hw_frames_ctx_present",
        serde_json::Value::from(snapshot.is_some()),
    ));
    if let Some(snapshot) = snapshot {
        fields.extend(snapshot.fields());
    }
    for (key, value) in extras {
        fields.push((*key, value.clone()));
    }
    crate::gpu_info::emit_vram_trace_with_options(
        "d3d11va_decoder_teardown",
        reason,
        &fields,
        false,
    );
}

#[cfg(not(windows))]
fn emit_d3d11va_decoder_teardown_vram(
    _reason: &'static str,
    _snapshot: Option<&D3d11vaHwFramesSnapshot>,
    _extras: &[(&'static str, serde_json::Value)],
) {
}

/// `av_hwdevice_ctx_create` で確保した AVBufferRef を保持し、Drop で `av_buffer_unref`
/// する RAII ラッパー。AVCodecContext は内部で別途 `av_buffer_ref` するので、ここで
/// drop しても codec 側のライフタイムには影響しない (refcount 管理)。
struct HwDevice {
    #[cfg(windows)]
    _gpu_use: Option<crate::idle_release::UseLease>,
    buf_ref: *mut ffmpeg_the_third::ffi::AVBufferRef,
    format_probe: Option<Arc<HwFormatProbeState>>,
}

impl Drop for HwDevice {
    fn drop(&mut self) {
        unsafe {
            ffmpeg_the_third::ffi::av_buffer_unref(&mut self.buf_ref);
        }
    }
}

// HwDevice は `OpenedVideoDecoder` / `AuxVideoDecoder` と一緒に decoder thread へ
// move される。所有者は常に 1 thread なので Send のみ実装し、Sync は持たせない。

struct OpenedVideoDecoder {
    // Drop decoder before the probe Arc and HW helper ref if this wrapper is
    // dropped intact. AVCodecContext.opaque points at the probe allocation.
    decoder: ffmpeg_the_third::decoder::Video,
    hw_format_probe: Option<Arc<HwFormatProbeState>>,
    hw_device: Option<HwDevice>,
    decoder_name: String,
    hw_probe: D3d11vaProbe,
}

#[derive(Clone)]
struct D3d11vaProbe {
    d3d11va_supported: bool,
    d3d11va_config: String,
}

/// Hover seek thumbnails and similar auxiliary extraction paths need the same
/// D3D11VA setup as playback, but they are not part of playback fast-swap
/// lifecycle accounting. This wrapper keeps the FFmpeg decoder and the
/// optional HW device reference together without exposing `HwDevice` outside
/// this module.
pub(crate) struct AuxVideoDecoder {
    // Struct fields are dropped in declaration order. Drop the decoder before
    // the probe Arc and helper AVBufferRef so FFmpeg tears down its AVCodecContext
    // while AVCodecContext.opaque and the original HW device ref are still alive.
    decoder: ffmpeg_the_third::decoder::Video,
    _hw_format_probe: Option<Arc<HwFormatProbeState>>,
    _hw_device: Option<HwDevice>,
    decoder_name: String,
    hw_decode_active: bool,
    d3d11va_supported: bool,
    d3d11va_config: String,
}

impl AuxVideoDecoder {
    fn from_opened(opened: OpenedVideoDecoder) -> Self {
        let OpenedVideoDecoder {
            decoder,
            hw_format_probe,
            hw_device,
            decoder_name,
            hw_probe,
        } = opened;
        let hw_decode_active = hw_device.is_some();
        Self {
            decoder,
            _hw_format_probe: hw_format_probe,
            _hw_device: hw_device,
            decoder_name,
            hw_decode_active,
            d3d11va_supported: hw_probe.d3d11va_supported,
            d3d11va_config: hw_probe.d3d11va_config,
        }
    }

    pub(crate) fn decoder_mut(&mut self) -> &mut ffmpeg_the_third::decoder::Video {
        &mut self.decoder
    }

    pub(crate) fn width(&self) -> u32 {
        self.decoder.width()
    }

    pub(crate) fn height(&self) -> u32 {
        self.decoder.height()
    }

    pub(crate) fn decoder_name(&self) -> &str {
        &self.decoder_name
    }

    pub(crate) fn hw_decode_active(&self) -> bool {
        self.hw_decode_active
    }

    pub(crate) fn d3d11va_supported(&self) -> bool {
        self.d3d11va_supported
    }

    pub(crate) fn d3d11va_config(&self) -> &str {
        &self.d3d11va_config
    }
}

const D3D11VA_DECODE_PROBE_MAX_CONSECUTIVE_SEND_PACKET_ERRORS: u32 = 5;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum D3d11vaDecodeProbeMode {
    Shared,
    Owned,
    Software,
}

impl D3d11vaDecodeProbeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Shared => "shared",
            Self::Owned => "owned",
            Self::Software => "sw",
        }
    }
}

#[derive(Debug)]
pub struct D3d11vaDecodeProbeReport {
    pub mode: D3d11vaDecodeProbeMode,
    pub path: PathBuf,
    pub codec_name: String,
    pub decoder_name: String,
    pub width: u32,
    pub height: u32,
    pub field_order: String,
    pub stream_interlaced: bool,
    pub d3d11va_supported: bool,
    pub d3d11va_config: String,
    pub hw_decode_active: bool,
    pub packets: u64,
    pub frames: u64,
    pub hw_frames: u64,
    pub sw_frames: u64,
    pub readback_failures: u64,
    pub packet_read_errors: u64,
    pub send_packet_errors: u64,
    pub first_send_packet_error: Option<String>,
    pub first_send_packet_error_at_packet: Option<u64>,
    pub first_send_packet_error_at_frame: Option<u64>,
    pub first_send_packet_error_elapsed_ms: Option<f64>,
    pub elapsed_ms: f64,
    pub exit_reason: String,
}

impl D3d11vaDecodeProbeReport {
    pub fn ok(&self) -> bool {
        self.send_packet_errors == 0 && self.readback_failures == 0
    }
}

pub fn run_d3d11va_decode_probe(
    path: &Path,
    mode: D3d11vaDecodeProbeMode,
    max_frames: Option<u64>,
    max_packets: Option<u64>,
) -> Result<D3d11vaDecodeProbeReport, String> {
    use ffmpeg::media::Type as MediaType;
    use ffmpeg_the_third as ffmpeg;

    ffmpeg::init().map_err(|e| format!("ffmpeg::init failed: {e}"))?;
    let started = std::time::Instant::now();
    let mut input =
        ffmpeg::format::input(path).map_err(|e| format!("format::input failed: {e}"))?;
    let video_stream = input
        .streams()
        .best(MediaType::Video)
        .ok_or_else(|| "no video stream".to_string())?;
    let video_stream_idx = video_stream.index();
    let video_params = video_stream.parameters();
    let video_params_owned = clone_codec_parameters(&video_params)?;
    let codec_id = video_params_owned.id();
    let field_order = video_params_owned.field_order();

    #[cfg(windows)]
    let shared_gpu_video_device = if mode == D3d11vaDecodeProbeMode::Shared {
        Some(
            crate::video::gpu_renderer::GpuVideoDevice::new()
                .map_err(|e| format!("GpuVideoDevice::new failed: {e}"))?,
        )
    } else {
        None
    };

    let opened = match mode {
        D3d11vaDecodeProbeMode::Shared => {
            #[cfg(windows)]
            {
                open_video_decoder_with_candidates(
                    &video_params_owned,
                    codec_id,
                    true,
                    shared_gpu_video_device.as_ref(),
                )
            }
            #[cfg(not(windows))]
            {
                return Err("shared D3D11VA probe is Windows-only".to_string());
            }
        }
        D3d11vaDecodeProbeMode::Owned => {
            #[cfg(windows)]
            {
                open_video_decoder_with_candidates(&video_params_owned, codec_id, true, None)
            }
            #[cfg(not(windows))]
            {
                open_video_decoder_with_candidates(&video_params_owned, codec_id, true)
            }
        }
        D3d11vaDecodeProbeMode::Software => {
            #[cfg(windows)]
            {
                open_video_decoder_with_candidates(&video_params_owned, codec_id, false, None)
            }
            #[cfg(not(windows))]
            {
                open_video_decoder_with_candidates(&video_params_owned, codec_id, false)
            }
        }
    }?;

    let hw_decode_active = opened.hw_device.is_some();
    let mut report = D3d11vaDecodeProbeReport {
        mode,
        path: path.to_path_buf(),
        codec_name: codec_id.name().to_string(),
        decoder_name: opened.decoder_name.clone(),
        width: video_params_owned.width(),
        height: video_params_owned.height(),
        field_order: format!("{field_order:?}"),
        stream_interlaced: field_order_is_interlaced(field_order),
        d3d11va_supported: opened.hw_probe.d3d11va_supported,
        d3d11va_config: opened.hw_probe.d3d11va_config.clone(),
        hw_decode_active,
        packets: 0,
        frames: 0,
        hw_frames: 0,
        sw_frames: 0,
        readback_failures: 0,
        packet_read_errors: 0,
        send_packet_errors: 0,
        first_send_packet_error: None,
        first_send_packet_error_at_packet: None,
        first_send_packet_error_at_frame: None,
        first_send_packet_error_elapsed_ms: None,
        elapsed_ms: 0.0,
        exit_reason: "completed".to_string(),
    };
    let mut opened = opened;
    let mut consecutive_send_packet_errors = 0_u32;

    for item in input.packets() {
        let (stream, packet) = match item {
            Ok(sp) => sp,
            Err(e) => {
                report.packet_read_errors = report.packet_read_errors.saturating_add(1);
                if report.packet_read_errors <= 5 {
                    crate::logger::log(format!("d3d11va probe packet read error: {e}"));
                }
                continue;
            }
        };
        if stream.index() != video_stream_idx {
            continue;
        }
        if max_packets.is_some_and(|limit| report.packets >= limit) {
            report.exit_reason = format!("max_packets:{limit}", limit = max_packets.unwrap());
            break;
        }
        report.packets = report.packets.saturating_add(1);
        if let Err(e) = opened.decoder.send_packet(&packet) {
            report.send_packet_errors = report.send_packet_errors.saturating_add(1);
            consecutive_send_packet_errors = consecutive_send_packet_errors.saturating_add(1);
            if report.first_send_packet_error.is_none() {
                report.first_send_packet_error = Some(e.to_string());
                report.first_send_packet_error_at_packet = Some(report.packets);
                report.first_send_packet_error_at_frame = Some(report.frames);
                report.first_send_packet_error_elapsed_ms =
                    Some(started.elapsed().as_secs_f64() * 1000.0);
            }
            crate::logger::log(format!(
                "d3d11va probe send_packet error: {e} \
                 mode={} packets={} frames={} consecutive={consecutive_send_packet_errors}",
                mode.label(),
                report.packets,
                report.frames
            ));
            if consecutive_send_packet_errors
                >= D3D11VA_DECODE_PROBE_MAX_CONSECUTIVE_SEND_PACKET_ERRORS
            {
                report.exit_reason =
                    format!("send_packet_exhausted:{consecutive_send_packet_errors}");
                break;
            }
        } else {
            consecutive_send_packet_errors = 0;
        }

        drain_d3d11va_probe_frames(&mut opened.decoder, &mut report, max_frames);
        if max_frames.is_some_and(|limit| report.frames >= limit) {
            report.exit_reason = format!("max_frames:{limit}", limit = max_frames.unwrap());
            break;
        }
    }

    if report.exit_reason == "completed" {
        unsafe {
            use ffmpeg_the_third::ffi::avcodec_send_packet;
            let _ = avcodec_send_packet(opened.decoder.as_mut_ptr(), std::ptr::null());
        }
        drain_d3d11va_probe_frames(&mut opened.decoder, &mut report, max_frames);
        if max_frames.is_some_and(|limit| report.frames >= limit) {
            report.exit_reason = format!("max_frames:{limit}", limit = max_frames.unwrap());
        }
    }

    report.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(report)
}

fn drain_d3d11va_probe_frames(
    decoder: &mut ffmpeg_the_third::decoder::Video,
    report: &mut D3d11vaDecodeProbeReport,
    max_frames: Option<u64>,
) {
    use ffmpeg::format::Pixel;
    use ffmpeg::util::frame::video::Video;
    use ffmpeg_the_third as ffmpeg;

    let mut frame = Video::empty();
    while decoder.receive_frame(&mut frame).is_ok() {
        report.frames = report.frames.saturating_add(1);
        if matches!(frame.format(), Pixel::D3D11) {
            report.hw_frames = report.hw_frames.saturating_add(1);
        } else {
            report.sw_frames = report.sw_frames.saturating_add(1);
        }
        let mut sw_holder = None;
        if let Err(e) =
            crate::video::swscale_helpers::prepare_frame_for_swscale(&frame, &mut sw_holder)
        {
            report.readback_failures = report.readback_failures.saturating_add(1);
            if report.readback_failures <= 5 {
                crate::logger::log(format!(
                    "d3d11va probe readback failed: {e} frames={}",
                    report.frames
                ));
            }
        }
        if max_frames.is_some_and(|limit| report.frames >= limit) {
            break;
        }
        frame = Video::empty();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DecoderChoice {
    Default,
    ByName(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct VideoDecoderCandidate {
    choice: DecoderChoice,
    reason: &'static str,
    /// Whether this candidate may be opened as a software decoder when the
    /// global policy permits SW decode. AV1's native decoder is inserted only
    /// as an HW-preferred candidate, so keep it HW-only and leave SW decode to
    /// other candidates when policy permits it.
    allow_sw_decode: bool,
}

fn preferred_video_decoders(
    codec_id: ffmpeg_the_third::codec::Id,
    hw_decode_requested: bool,
) -> Vec<VideoDecoderCandidate> {
    let mut candidates = Vec::new();
    if hw_decode_requested && codec_id == ffmpeg_the_third::codec::Id::AV1 {
        candidates.push(VideoDecoderCandidate {
            choice: DecoderChoice::ByName("av1"),
            reason: "av1_hw_preferred",
            allow_sw_decode: false,
        });
    }
    candidates.push(VideoDecoderCandidate {
        choice: DecoderChoice::Default,
        reason: "default",
        // Default decoder は SW でも開ける。ただし HW 要求時に実際の SW 試行を許すかは、
        // 解決済み候補の D3D11VA 対応有無を見て open_video_decoder_with_candidates で決める。
        allow_sw_decode: true,
    });
    candidates
}

fn candidate_allows_sw_decode(
    candidate: VideoDecoderCandidate,
    hw_decode_requested: bool,
    any_d3d11va_candidate: bool,
) -> bool {
    candidate.allow_sw_decode && (!hw_decode_requested || !any_d3d11va_candidate)
}

pub(crate) fn clone_codec_parameters(
    params: &ffmpeg_the_third::codec::ParametersRef<'_>,
) -> Result<ffmpeg_the_third::codec::Parameters, String> {
    let mut cloned = ffmpeg_the_third::codec::Parameters::new();
    let ret = unsafe {
        ffmpeg_the_third::ffi::avcodec_parameters_copy(cloned.as_mut_ptr(), params.as_ptr())
    };
    if ret < 0 {
        Err(format!("avcodec_parameters_copy failed: {ret}"))
    } else {
        Ok(cloned)
    }
}

fn resolve_video_decoder_candidate(
    codec_id: ffmpeg_the_third::codec::Id,
    candidate: VideoDecoderCandidate,
) -> Option<ffmpeg_the_third::Codec> {
    let codec = match candidate.choice {
        DecoderChoice::Default => ffmpeg_the_third::codec::decoder::find(codec_id),
        DecoderChoice::ByName(name) => ffmpeg_the_third::codec::decoder::find_by_name(name),
    }?;
    if codec.id() != codec_id {
        crate::logger::log(format!(
            "video decoder candidate skipped: codec={} candidate={} reason={} stage=id_mismatch candidate_id={}",
            codec_id.name(),
            codec.name(),
            candidate.reason,
            codec.id().name(),
        ));
        return None;
    }
    Some(codec)
}

fn open_video_decoder_with_candidates(
    video_params: &ffmpeg_the_third::codec::Parameters,
    codec_id: ffmpeg_the_third::codec::Id,
    hw_decode_requested: bool,
    #[cfg(windows)] gpu_video_device: Option<
        &std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    >,
) -> Result<OpenedVideoDecoder, String> {
    open_video_decoder_with_candidates_and_sw_threads(
        video_params,
        codec_id,
        hw_decode_requested,
        #[cfg(windows)]
        gpu_video_device,
        None,
    )
}

fn open_video_decoder_with_candidates_and_sw_threads(
    video_params: &ffmpeg_the_third::codec::Parameters,
    codec_id: ffmpeg_the_third::codec::Id,
    hw_decode_requested: bool,
    #[cfg(windows)] gpu_video_device: Option<
        &std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    >,
    sw_threads: Option<usize>,
) -> Result<OpenedVideoDecoder, String> {
    let candidates = preferred_video_decoders(codec_id, hw_decode_requested);
    let mut errors = Vec::<String>::new();
    let mut resolved_candidates = Vec::<ResolvedVideoDecoderCandidate>::new();

    for candidate in candidates {
        let Some(codec) = resolve_video_decoder_candidate(codec_id, candidate) else {
            let label = match candidate.choice {
                DecoderChoice::Default => "default".to_string(),
                DecoderChoice::ByName(name) => name.to_string(),
            };
            errors.push(format!("{label}: decoder not found"));
            continue;
        };
        let decoder_name = codec.name().to_string();
        let hw_probe = probe_d3d11va_for_codec(codec);
        resolved_candidates.push(ResolvedVideoDecoderCandidate {
            candidate,
            codec,
            decoder_name,
            hw_probe,
        });
    }

    let any_d3d11va_candidate = hw_decode_requested
        && resolved_candidates
            .iter()
            .any(|resolved| resolved.hw_probe.d3d11va_supported);

    for resolved in resolved_candidates {
        let ResolvedVideoDecoderCandidate {
            candidate,
            codec,
            decoder_name,
            hw_probe,
        } = resolved;
        let allow_sw_decode =
            candidate_allows_sw_decode(candidate, hw_decode_requested, any_d3d11va_candidate);
        // Keep the legacy log key for existing log searches and parsers; the
        // value now reports the final SW decode allowance for this candidate.
        crate::logger::log(format!(
            "video decoder candidate: codec={} decoder={decoder_name} reason={} allow_sw_fallback={} hw_requested={hw_decode_requested} d3d11va_supported={} d3d11va_config={}",
            codec_id.name(),
            candidate.reason,
            allow_sw_decode,
            hw_probe.d3d11va_supported,
            hw_probe.d3d11va_config,
        ));

        let should_try_hw = hw_decode_requested && hw_probe.d3d11va_supported;
        if should_try_hw {
            let mut ctx =
                ffmpeg_the_third::codec::context::Context::from_parameters(video_params.clone())
                    .map_err(|e| format!("{decoder_name}: context: {e}"))?;
            let hw_device = {
                #[cfg(windows)]
                {
                    try_init_d3d11va_for_codec(&decoder_name, codec, &mut ctx, gpu_video_device)
                }
                #[cfg(not(windows))]
                {
                    try_init_d3d11va_for_codec(&decoder_name, codec, &mut ctx)
                }
            };
            if let Some(hw_device) = hw_device {
                let hw_format_probe = hw_device.format_probe.clone();
                match ctx.decoder().open_as(codec).and_then(|o| o.video()) {
                    Ok(decoder) => {
                        crate::logger::log(format!(
                            "video decoder selected: codec={} decoder={decoder_name} reason={} decode_path=hw_d3d11va",
                            codec_id.name(),
                            candidate.reason
                        ));
                        return Ok(OpenedVideoDecoder {
                            decoder,
                            hw_format_probe,
                            hw_device: Some(hw_device),
                            decoder_name,
                            hw_probe,
                        });
                    }
                    Err(e) => {
                        crate::logger::log(format!(
                            "video decoder candidate failed: codec={} decoder={decoder_name} reason={} stage=open_hw err={e}",
                            codec_id.name(),
                            candidate.reason
                        ));
                        errors.push(format!("{decoder_name}: open_hw: {e}"));
                        if !allow_sw_decode {
                            continue;
                        }
                    }
                }
            } else {
                crate::logger::log(format!(
                    "video decoder candidate failed: codec={} decoder={decoder_name} reason={} stage=hw_init",
                    codec_id.name(),
                    candidate.reason
                ));
                if !allow_sw_decode {
                    errors.push(format!("{decoder_name}: hw_init"));
                    continue;
                }
            }
        } else if hw_decode_requested && any_d3d11va_candidate {
            crate::logger::log(format!(
                "video decoder candidate skipped: codec={} decoder={decoder_name} reason={} stage=hw_probe_no_d3d11va",
                codec_id.name(),
                candidate.reason
            ));
            continue;
        }

        if allow_sw_decode {
            let mut ctx =
                ffmpeg_the_third::codec::context::Context::from_parameters(video_params.clone())
                    .map_err(|e| format!("{decoder_name}: context_sw: {e}"))?;
            configure_aux_sw_threads(&mut ctx, sw_threads);
            match ctx.decoder().open_as(codec).and_then(|o| o.video()) {
                Ok(decoder) => {
                    crate::logger::log(format!(
                        "video decoder selected: codec={} decoder={decoder_name} reason={} decode_path=sw",
                        codec_id.name(),
                        candidate.reason
                    ));
                    return Ok(OpenedVideoDecoder {
                        decoder,
                        hw_format_probe: None,
                        hw_device: None,
                        decoder_name,
                        hw_probe,
                    });
                }
                Err(e) => {
                    crate::logger::log(format!(
                        "video decoder candidate failed: codec={} decoder={decoder_name} reason={} stage=open_sw err={e}",
                        codec_id.name(),
                        candidate.reason
                    ));
                    errors.push(format!("{decoder_name}: open_sw: {e}"));
                }
            }
        }
    }

    Err(errors.join("; "))
}

/// Open a video decoder for auxiliary extraction paths such as seek hover
/// thumbnails. Unlike playback, auxiliary output is best-effort UI metadata:
/// prefer D3D11VA when available, but fall back to SW decode if HW setup/open
/// fails so thumbnails still appear.
pub(crate) fn open_aux_video_decoder_with_fallback(
    video_params: &ffmpeg_the_third::codec::Parameters,
    codec_id: ffmpeg_the_third::codec::Id,
    hw_preferred: bool,
    log_label: &str,
) -> Result<AuxVideoDecoder, String> {
    open_aux_video_decoder_with_sw_threads(video_params, codec_id, hw_preferred, log_label, None)
}

/// Same candidate/fallback policy, with opt-in software frame threading.
/// Existing auxiliary callers leave FFmpeg's default threading untouched.
pub(crate) fn open_aux_video_decoder_with_sw_threads(
    video_params: &ffmpeg_the_third::codec::Parameters,
    codec_id: ffmpeg_the_third::codec::Id,
    hw_preferred: bool,
    log_label: &str,
    sw_threads: Option<usize>,
) -> Result<AuxVideoDecoder, String> {
    if hw_preferred {
        #[cfg(windows)]
        let hw_result = open_video_decoder_with_candidates_and_sw_threads(
            video_params,
            codec_id,
            true,
            None,
            sw_threads,
        );
        #[cfg(not(windows))]
        let hw_result: Result<OpenedVideoDecoder, String> =
            Err("D3D11VA auxiliary decode is only available on Windows".to_string());

        match hw_result {
            Ok(opened) => {
                let decode_path = if opened.hw_device.is_some() {
                    "hw_d3d11va"
                } else {
                    "sw"
                };
                crate::logger::log(format!(
                    "{log_label}: auxiliary decoder selected: codec={} decoder={} decode_path={decode_path} d3d11va_supported={} d3d11va_config={}",
                    codec_id.name(),
                    opened.decoder_name,
                    opened.hw_probe.d3d11va_supported,
                    opened.hw_probe.d3d11va_config,
                ));
                return Ok(AuxVideoDecoder::from_opened(opened));
            }
            Err(hw_err) => {
                crate::logger::log(format!(
                    "{log_label}: auxiliary HW decoder failed; falling back to SW: codec={} err={hw_err}",
                    codec_id.name()
                ));
            }
        }
    }

    #[cfg(windows)]
    let opened = open_video_decoder_with_candidates_and_sw_threads(
        video_params,
        codec_id,
        false,
        None,
        sw_threads,
    )?;
    #[cfg(not(windows))]
    let opened = open_video_decoder_with_candidates_and_sw_threads(
        video_params,
        codec_id,
        false,
        sw_threads,
    )?;
    crate::logger::log(format!(
        "{log_label}: auxiliary decoder selected: codec={} decoder={} decode_path=sw d3d11va_supported={} d3d11va_config={}",
        codec_id.name(),
        opened.decoder_name,
        opened.hw_probe.d3d11va_supported,
        opened.hw_probe.d3d11va_config,
    ));
    Ok(AuxVideoDecoder::from_opened(opened))
}

fn configure_aux_sw_threads(
    ctx: &mut ffmpeg_the_third::codec::context::Context,
    threads: Option<usize>,
) {
    if let Some(threads) = threads {
        // SAFETY: this context is exclusively borrowed and has not been opened.
        unsafe {
            (*ctx.as_mut_ptr()).thread_count = threads.clamp(1, i32::MAX as usize) as i32;
            (*ctx.as_mut_ptr()).thread_type = ffmpeg_the_third::ffi::FF_THREAD_FRAME as i32;
        }
    }
}

struct ResolvedVideoDecoderCandidate {
    candidate: VideoDecoderCandidate,
    codec: ffmpeg_the_third::Codec,
    decoder_name: String,
    hw_probe: D3d11vaProbe,
}

/// 指定 decoder について、D3D11VA の候補を列挙する。
/// 実際に HW が使われるかは device 作成と get_format の結果で確定するため、
/// ここでは「この decoder が D3D11VA を宣言しているか」だけを記録する。
fn probe_d3d11va_for_codec(codec: ffmpeg_the_third::Codec) -> D3d11vaProbe {
    use ffmpeg_the_third::ffi::*;

    unsafe {
        let mut configs = Vec::new();
        let mut d3d11va_supported = false;
        for i in 0_i32.. {
            let cfg = avcodec_get_hw_config(codec.as_ptr(), i);
            if cfg.is_null() {
                break;
            }
            let cfg = &*cfg;
            if cfg.device_type == AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA {
                let has_device_ctx =
                    (cfg.methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX as i32) != 0;
                let has_d3d11_pix_fmt = cfg.pix_fmt == AVPixelFormat::AV_PIX_FMT_D3D11;
                if has_device_ctx && has_d3d11_pix_fmt {
                    d3d11va_supported = true;
                }
                configs.push(format!(
                    "idx={i},pix_fmt={:?},methods=0x{:x},device_ctx={has_device_ctx}",
                    cfg.pix_fmt, cfg.methods
                ));
            }
        }

        D3d11vaProbe {
            d3d11va_supported,
            d3d11va_config: if configs.is_empty() {
                "none".to_string()
            } else {
                configs.join(";")
            },
        }
    }
}

/// D3D11VA HW デコードを試みる。サポート確認 → デバイス作成 → AVCodecContext へ装着
/// までを行い、成功時は `Some(HwDevice)` を返す。失敗 (codec 非対応 / device 作成失敗)
/// 時は `None` を返し、SW で続行する。
///
/// `gpu_video_device` が `Some` の場合は **そのデバイスを FFmpeg と共有** する
/// (= mIV の VideoProcessor が同じデバイスで動作可能、CreateVideoProcessorInputView
/// の前提)。`None` の場合は FFmpeg が独自デバイスを作る (旧経路)。
fn try_init_d3d11va_for_codec(
    codec_name_for_log: &str,
    codec: ffmpeg_the_third::Codec,
    ctx: &mut ffmpeg_the_third::codec::context::Context,
    #[cfg(windows)] gpu_video_device: Option<
        &std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    >,
) -> Option<HwDevice> {
    use ffmpeg_the_third::ffi::*;

    unsafe {
        let probe = probe_d3d11va_for_codec(codec);
        if !probe.d3d11va_supported {
            crate::logger::log(format!(
                "HW: decoder {codec_name_for_log} does not support D3D11VA HW_DEVICE_CTX"
            ));
            return None;
        }

        #[cfg(test)]
        crate::test_gpu_group::assert_gpu_test_group();
        // HW デバイスコンテキスト作成。
        //    gpu_video_device があれば mIV の D3D11 デバイスを共有、なければ FFmpeg
        //    が新デバイスを作る (= 旧経路)。
        #[cfg(windows)]
        let (buf_ref, hw_frames_cache_gpu, gpu_use): (
            *mut AVBufferRef,
            Option<&std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>>,
            Option<crate::idle_release::UseLease>,
        ) = if let Some(gpu_dev) = gpu_video_device {
            let gpu_use = gpu_dev.begin_use();
            match crate::video::gpu_renderer::create_ffmpeg_hw_device_ctx(gpu_dev) {
                Ok(b) => {
                    crate::logger::log(format!(
                        "HW: D3D11VA shared with GpuVideoDevice for decoder {codec_name_for_log}"
                    ));
                    (b, Some(gpu_dev), Some(gpu_use))
                }
                Err(e) => {
                    drop(gpu_use);
                    crate::logger::log(format!(
                        "HW: shared D3D11 setup failed ({e}), falling back to ffmpeg-owned device"
                    ));
                    let mut buf: *mut AVBufferRef = std::ptr::null_mut();
                    let ret = av_hwdevice_ctx_create(
                        &mut buf,
                        AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        0,
                    );
                    if ret < 0 || buf.is_null() {
                        crate::logger::log(format!(
                            "HW: av_hwdevice_ctx_create(D3D11VA) failed: {ret}"
                        ));
                        return None;
                    }
                    (buf, None, None)
                }
            }
        } else {
            let mut buf: *mut AVBufferRef = std::ptr::null_mut();
            let ret = av_hwdevice_ctx_create(
                &mut buf,
                AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            );
            if ret < 0 || buf.is_null() {
                crate::logger::log(format!("HW: av_hwdevice_ctx_create(D3D11VA) failed: {ret}"));
                return None;
            }
            (buf, None, None)
        };
        #[cfg(not(windows))]
        let buf_ref: *mut AVBufferRef = {
            let mut buf: *mut AVBufferRef = std::ptr::null_mut();
            let ret = av_hwdevice_ctx_create(
                &mut buf,
                AVHWDeviceType::AV_HWDEVICE_TYPE_D3D11VA,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            );
            if ret < 0 || buf.is_null() {
                crate::logger::log(format!("HW: av_hwdevice_ctx_create(D3D11VA) failed: {ret}"));
                return None;
            }
            buf
        };

        // AVCodecContext にぶら下げる + get_format コールバック
        let avctx = ctx.as_mut_ptr();
        let new_ref = av_buffer_ref(buf_ref);
        if new_ref.is_null() {
            let mut to_free = buf_ref;
            av_buffer_unref(&mut to_free);
            crate::logger::log("HW: av_buffer_ref returned null".to_string());
            return None;
        }
        (*avctx).hw_device_ctx = new_ref;
        #[cfg(windows)]
        let format_probe = Arc::new(HwFormatProbeState::with_gpu_video_device(
            hw_frames_cache_gpu,
        ));
        #[cfg(not(windows))]
        let format_probe = Arc::new(HwFormatProbeState::default());
        (*avctx).opaque = Arc::as_ptr(&format_probe) as *mut std::ffi::c_void;
        (*avctx).get_format = Some(get_hw_format);

        crate::logger::log(format!(
            "HW: D3D11VA initialized for decoder {codec_name_for_log}"
        ));
        Some(HwDevice {
            #[cfg(windows)]
            _gpu_use: gpu_use,
            buf_ref,
            format_probe: Some(format_probe),
        })
    }
}

/// `AVCodecContext.get_format` コールバック。D3D11 のみ受け入れる。
///
/// **重要** (Codex 解析 2026-05-15): 旧実装は D3D11 が候補に無いとき「先頭候補」に
/// fallback していたが、その先頭は `DXVA2_VLD` / `CUDA` / `VAAPI` / `VULKAN` のような
/// **別の HW pixel format** のことがある。それを返すと FFmpeg は「対応する
/// hw_device_ctx が無い HW format を選んだ」状態になり、以降の `avcodec_send_packet`
/// が AVERROR(ENOSYS) (= "Function not implemented") を**無限に**返し続ける
/// (実測: 1 再生で 4158 回ログ)。これは hard-stuck と見分けが付かず、UI が固まる原因。
///
/// 本実装は D3D11 が無ければ `AV_PIX_FMT_NONE` を返して FFmpeg に decode 失敗を
/// 伝えつつ、`AVCodecContext.opaque` の [`HwFormatProbeState`] に拒否を記録する。
/// 上位は「最初のフレーム前に D3D11 が候補に出なかった `get_format` があった」
/// 場合だけ、FFmpeg がストリーム単位で HW 非対応と判断したものとして SW で 1 回
/// 開き直す。最初のフレーム表示後の失敗は runtime HW 失敗として扱い、
/// フォールバックしない。
unsafe extern "C" fn get_hw_format(
    ctx: *mut ffmpeg_the_third::ffi::AVCodecContext,
    fmt_list: *const ffmpeg_the_third::ffi::AVPixelFormat,
) -> ffmpeg_the_third::ffi::AVPixelFormat {
    use ffmpeg_the_third::ffi::AVPixelFormat;
    let probe = unsafe { hw_format_probe_from_context(ctx) };
    if fmt_list.is_null() {
        if let Some(probe) = probe {
            probe.record_d3d11_refused();
        }
        crate::logger::log("HW: get_format: null candidate list; refusing HW decode".to_string());
        return AVPixelFormat::AV_PIX_FMT_NONE;
    }
    let mut formats = Vec::new();
    unsafe {
        let mut p = fmt_list;
        while *p != AVPixelFormat::AV_PIX_FMT_NONE {
            formats.push(format!("{:?}", *p));
            if *p == AVPixelFormat::AV_PIX_FMT_D3D11 {
                if let Some(probe) = probe {
                    probe.record_d3d11_offered();
                    #[cfg(windows)]
                    if let Err(err) = probe.attach_cached_hw_frames_ctx(ctx, *p) {
                        crate::logger::log(format!(
                            "HW: get_format: cached D3D11VA hwframes unavailable; using FFmpeg auto setup: {err}"
                        ));
                        if crate::perf::is_enabled() {
                            crate::perf::event(
                                "hwframes_pool",
                                "attach_fallback",
                                None,
                                0,
                                &[("error", serde_json::Value::from(err))],
                            );
                        }
                    }
                }
                return AVPixelFormat::AV_PIX_FMT_D3D11;
            }
            p = p.add(1);
        }
    }
    if let Some(probe) = probe {
        probe.record_d3d11_refused();
    }
    let formats = if formats.is_empty() {
        "empty".to_string()
    } else {
        formats.join(",")
    };
    crate::logger::log(format!(
        "HW: get_format: D3D11 not in candidate list; refusing HW decode formats={formats}"
    ));
    if crate::perf::is_enabled() {
        crate::perf::event(
            "video_decode",
            "hw_format_refused",
            None,
            0,
            &[("formats", serde_json::Value::from(formats))],
        );
    }
    AVPixelFormat::AV_PIX_FMT_NONE
}

unsafe fn hw_format_probe_from_context(
    ctx: *mut ffmpeg_the_third::ffi::AVCodecContext,
) -> Option<&'static HwFormatProbeState> {
    if ctx.is_null() {
        return None;
    }
    let ptr = unsafe { (*ctx).opaque as *const HwFormatProbeState };
    unsafe { ptr.as_ref() }
}

fn clamp_dims(w: u32, h: u32, max_dim: u32) -> (u32, u32) {
    if w <= max_dim && h <= max_dim {
        return (w, h);
    }
    let scale = max_dim as f64 / w.max(h) as f64;
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    (nw, nh)
}

fn duration_to_secs(dur: i64) -> f64 {
    // FFmpeg の duration は AV_TIME_BASE (= 1_000_000) 単位
    if dur <= 0 {
        return 0.0;
    }
    dur as f64 / 1_000_000.0
}

/// AVFormatContext のグローバル metadata から、与えられたキー候補を順番に試して
/// 最初に値が取れたもの (空文字でない) を返す。Phase 5.4 の埋め込みメタ抽出用。
fn read_embedded_lyrics(input: &ffmpeg_the_third::format::context::Input) -> Option<String> {
    let started = std::time::Instant::now();
    let file_text = crate::media_tag_text::FileTagText::from_input(input);
    let result = file_text
        .dict(&input.metadata())
        .iter()
        .find_map(|(key, value)| {
            ((key.to_ascii_lowercase().starts_with("lyrics")
                || key.eq_ignore_ascii_case("UNSYNCEDLYRICS"))
                && !value.is_empty())
            .then(|| crate::effetune::now_playing::lyrics::prefix(&value).to_owned())
        })
        .filter(|text| !text.is_empty());
    if crate::perf::is_enabled() {
        crate::perf::event(
            "effetune",
            "lyrics_embedded",
            None,
            0,
            &[("ms", (started.elapsed().as_secs_f64() * 1000.0).into())],
        );
    }
    result
}

/// AV_PIX_FMT_D3D11 の AVFrame を mIV 側 D3D11 デバイス上で NV12→RGBA blit して
/// `VideoFrame::Gpu(D3d11Frame)` を作る (CPU readback + swscale を完全に省略する経路)。
///
/// `AVFrame.data[0]` = `*mut ID3D11Texture2D`、`data[1]` = subresource index (intptr) が
/// AV_PIX_FMT_D3D11 の規約 ([ffmpeg-sys-the-third bindings.rs] AV_PIX_FMT_D3D11 の
/// rustdoc 参照)。これらをそのまま `GpuVideoDevice::blit_nv12_to_rgba` に渡す。
///
/// Drop 後の AVFrame は input texture を Release するので、blit 完了 (= GPU 命令が
/// キューに積まれる) 後に AVFrame を解放するだけで安全 (D3D11 driver 内部で
/// テクスチャの寿命管理がされる)。
#[cfg(windows)]
fn try_gpu_blit_path(
    gpu_dev: &std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
    frame: &ffmpeg_the_third::util::frame::Video,
    dst_w: u32,
    dst_h: u32,
    sar_num: u32,
    sar_den: u32,
    orientation: VideoOrientation,
    pts_secs: f64,
    current_seek_serial: u64,
    first_frame_event_logged: &mut bool,
    hw_active_initially: bool,
    fps_num: u32,
    fps_den: u32,
) -> Result<VideoFrame, crate::video::gpu_renderer::GpuVideoError> {
    use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
    use windows::core::Interface;

    // SAFETY: AV_PIX_FMT_D3D11 の data[0] は ID3D11Texture2D* で、AVFrame の生存中有効。
    // data[1] は intptr_t としての subresource index。
    let (texture_raw, subresource) = unsafe {
        let raw = frame.as_ptr();
        let data0 = (*raw).data[0];
        let data1 = (*raw).data[1] as usize;
        (data0 as *mut std::ffi::c_void, data1 as u32)
    };
    if texture_raw.is_null() {
        return Err(crate::video::gpu_renderer::GpuVideoError::Blt(
            "AVFrame.data[0] is null".into(),
        ));
    }

    // ID3D11Texture2D を `windows` 0.61 系の COM インタフェースとして包む (AddRef)。
    // SAFETY: COM のキャスト規約に従い、IUnknown 互換 vtable を持つ raw ポインタを
    // 安全な COM ハンドルに昇格させる。
    let texture: ID3D11Texture2D = unsafe {
        // from_raw_borrowed は Option<&Self> を返すが、追加 ref を取るために
        // clone() してから .map(...).unwrap() で値化する。
        let opt: Option<&ID3D11Texture2D> = ID3D11Texture2D::from_raw_borrowed(&texture_raw);
        match opt {
            Some(t) => t.clone(),
            None => {
                return Err(crate::video::gpu_renderer::GpuVideoError::Blt(
                    "from_raw_borrowed null".into(),
                ));
            }
        }
    };

    // 入力 D3D11 フォーマットから 10-bit を判定 (P010 / P016 → 10-bit、NV12 → 8-bit)。
    let in_desc = unsafe {
        let mut d = windows::Win32::Graphics::Direct3D11::D3D11_TEXTURE2D_DESC::default();
        texture.GetDesc(&mut d);
        d
    };
    let source_ten_bit = matches!(
        in_desc.Format,
        windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_P010
            | windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_P016
    );

    let (final_w, final_h) = (dst_w, dst_h);

    // GPU で NV12→RGBA 変換、出力は NT 共有テクスチャ。
    // active_w/active_h は AVFrame の論理寸法 (= 実画像領域)。FFmpeg HW frames は
    // 16 アライン由来で texture 寸法が大きい場合があるので、ここで active 領域を渡す。
    let active_w = frame.width();
    let active_h = frame.height();
    // 色空間ヒント: FFmpeg の transfer characteristic から HDR PQ / HDR HLG / SDR を判定。
    // 多くの SDR 動画は transfer 未指定 (UNSPECIFIED) で来るが、その場合は SDR にフォール
    // バック。VPP は色空間情報なしより、何か明示された方が良い結果になる。
    let color_hint = {
        use ffmpeg_the_third::util::color::TransferCharacteristic as Trc;
        match frame.color_transfer_characteristic() {
            Trc::SMPTE2084 => crate::video::gpu_renderer::VideoColorHint::HdrPq,
            Trc::ARIB_STD_B67 => crate::video::gpu_renderer::VideoColorHint::HdrHlg,
            _ => crate::video::gpu_renderer::VideoColorHint::Sdr,
        }
    };
    let blit = unsafe {
        gpu_dev.blit_nv12_to_rgba(
            &texture,
            subresource,
            active_w,
            active_h,
            final_w,
            final_h,
            source_ten_bit,
            color_hint,
            fps_num,
            fps_den,
            pts_secs,
        )?
    };
    // `output_texture` は producer 側の COM 参照。pool の参照または NT shared HANDLE が
    // 共有出力を保持するため、この参照はここで drop できる。native presenter は
    // OpenSharedResource1 で別の COM 参照を得る。
    let _ = blit.output_texture;
    let shared_handle = blit.shared_handle;
    let fence_value = blit.fence_value;
    let shared_texture_gen = blit.shared_texture_gen;
    let fence_shared_handle = gpu_dev.fence_shared_handle();
    let fence_gen = gpu_dev.fence_gen();

    // perf: 初回フレームは GPU 経路を明示
    if !*first_frame_event_logged && crate::perf::is_enabled() {
        crate::perf::event(
            "video",
            "first_frame",
            None,
            0,
            &[
                (
                    "decode_path",
                    serde_json::Value::from("hw_d3d11va_gpu_blit"),
                ),
                (
                    "frame_pix_fmt",
                    serde_json::Value::from(format!("{:?}", in_desc.Format)),
                ),
                ("frame_w", serde_json::Value::from(in_desc.Width as i64)),
                ("frame_h", serde_json::Value::from(in_desc.Height as i64)),
                ("hw_active", serde_json::Value::from(hw_active_initially)),
            ],
        );
        *first_frame_event_logged = true;
    }

    let d3d11_frame = crate::video::gpu_renderer::D3d11Frame {
        width: final_w,
        height: final_h,
        pts_secs,
        seek_serial: current_seek_serial,
        shared_handle,
        close_shared_handle_on_drop: blit.close_shared_handle_on_drop,
        shared_output_in_use: blit.shared_output_in_use,
        shared_output_notify: blit.shared_output_notify,
        shared_output_keyed_mutex: blit.shared_output_keyed_mutex,
        shared_output_released_to_reader: blit.shared_output_released_to_reader,
        // Display output is normalized to BGRA8. The source bit depth is used
        // only while configuring the D3D11 video processor input/color space.
        ten_bit: false,
        fence_value,
        fence_shared_handle,
        fence_gen,
        shared_texture_gen,
    };
    Ok(VideoFrame {
        width: final_w,
        height: final_h,
        data: VideoFrameData::Gpu(d3d11_frame),
        sar_num,
        sar_den,
        orientation,
        pts_secs,
        seek_serial: current_seek_serial,
    })
}

#[cfg(test)]
mod audio_tail_seek_fixture_tests {
    use super::{AudioResampleTimeline, DecodeHandles, MediaTimeline, VideoDynamicState, spawn};
    use crate::video::clock::AvClock;
    use crate::video::engine::actor::state_code;
    use crate::video::{EngineEventSender, VideoUiWake};
    use crossbeam_channel::{Receiver, bounded};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    struct DecoderSession {
        handles: DecodeHandles,
        clock: Arc<AvClock>,
        cancel: Arc<AtomicBool>,
        events: Receiver<crate::video::engine::EngineEvent>,
        output_rate: u32,
    }

    impl Drop for DecoderSession {
        fn drop(&mut self) {
            self.cancel.store(true, Ordering::Release);
        }
    }

    impl DecoderSession {
        fn open(name: &str, output_rate: u32) -> Self {
            let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
            clock.set_playing(true);
            let cancel = Arc::new(AtomicBool::new(false));
            let (events_tx, events) = bounded(64);
            let handles = spawn(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("testdata/audio-tail")
                    .join(name),
                clock.clone(),
                cancel.clone(),
                output_rate,
                false,
                crate::settings::VideoDeinterlaceMode::Off,
                #[cfg(windows)]
                None,
                Arc::new(AtomicU8::new(state_code::PLAYING)),
                EngineEventSender::new(events_tx, Arc::new(VideoUiWake::default())),
                Arc::new(AtomicU64::new(0)),
                Arc::new(VideoDynamicState::default()),
            );
            let info = handles
                .info_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("fixture metadata")
                .expect("fixture open");
            assert!(info.has_audio);
            Self {
                handles,
                clock,
                cancel,
                events,
                output_rate,
            }
        }

        fn drain_generation(&self, serial: u64) -> Vec<f32> {
            let deadline = Instant::now() + Duration::from_secs(10);
            let mut samples = Vec::new();
            let mut expected_pts = 0.0;
            loop {
                for frame in self.handles.video_rx.try_iter() {
                    self.clock.clear_seek_target_override(frame.seek_serial);
                }
                for _ in self.events.try_iter() {}
                for frame in self.handles.audio_rx.try_iter() {
                    self.clock.add_audio_tx_queued_secs_for_epoch(
                        -frame.queued_wall_secs,
                        frame.audio_tx_accounting_epoch,
                    );
                    assert_eq!(frame.seek_serial, serial, "stale decoded AudioFrame");
                    assert!(
                        (frame.pts_secs - expected_pts).abs() < 1e-9,
                        "resampled output gap/overlap: serial={serial} pts={} expected={expected_pts}",
                        frame.pts_secs,
                    );
                    expected_pts = frame.pts_secs + frame.duration_secs;
                    self.clock.clear_seek_target_override(serial);
                    // This test isolates decoder output. Its consumer acknowledges source
                    // progress directly instead of opening an audio device or presenter.
                    self.clock
                        .set_audio_pts_jump(frame.pts_secs + frame.duration_secs, 1.0);
                    samples.extend(frame.samples);
                }
                if self.clock.audio_decoded_eos(serial) && self.handles.audio_rx.is_empty() {
                    assert!(!samples.is_empty());
                    assert_eq!(
                        samples.len() / 2,
                        self.output_rate as usize * 2,
                        "complete two-second PCM"
                    );
                    assert!(
                        (expected_pts - 2.0).abs() < 1e-9,
                        "resampled end PTS={expected_pts}"
                    );
                    return samples;
                }
                assert!(
                    Instant::now() < deadline,
                    "decoder EOS missing: serial={serial}"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn audio_resample_timeline_uses_declared_timestamp_precision_and_output_counts() {
        let mut timeline = AudioResampleTimeline::default();
        // AAC-sized frames in a container with millisecond timestamps. The
        // converter initially holds 16 output frames; input rounding must not
        // create gaps in the output sample timeline.
        for index in 0..8 {
            let raw = (index as f64 * 1024.0 / 48_000.0 * 1000.0).round() / 1000.0;
            let timing = timeline.input_timing(Some(raw), 0.001);
            assert!(!timing.discontinuity);
            assert!(!timing.synthesized);
            timeline.accept_input(timing, 1024, 48_000);
            let frames = if index == 0 { 925 } else { 941 };
            let expected = if index == 0 {
                0
            } else {
                925 + (index - 1) * 941
            };
            assert!((timeline.output_pts().unwrap() - expected as f64 / 44_100.0).abs() < 1e-12);
            timeline.advance_output(frames, 44_100);
        }
        let gap = timeline.input_timing(Some(1.0), 0.001);
        assert!(gap.discontinuity);
        assert_eq!(gap.pts_secs, 1.0);
        for raw in [None, Some(0.0)] {
            let missing = timeline.input_timing(raw, 0.001);
            assert!(!missing.discontinuity);
            assert!(missing.synthesized);
            assert!((missing.pts_secs - 8192.0 / 48_000.0).abs() < 1e-12);
        }
    }

    fn audio_resample_frames_for_test(
        chunks: &[(i64, Vec<i16>)],
        output_rate: u32,
        drain_at_end: bool,
    ) -> Vec<super::AudioFrame> {
        use ffmpeg_the_third::format::sample::{Sample, Type as SampleType};
        use ffmpeg_the_third::util::frame::audio::Audio;
        ffmpeg_the_third::init().unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tail/tail4ms.wav");
        let input = ffmpeg_the_third::format::input(&path).unwrap();
        let mut setup =
            super::build_audio_setup(&input, 0, output_rate, MediaTimeline::from_input(&input))
                .unwrap();
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.set_playing(true);
        let state = AtomicU8::new(state_code::PLAYING);
        let cancel = AtomicBool::new(false);
        let (tx, rx) = bounded(32);
        let mut timeline = AudioResampleTimeline::default();
        let mut trim = None;
        for (pts, samples) in chunks {
            let mut frame = Audio::empty();
            unsafe {
                frame.alloc(
                    Sample::I16(SampleType::Packed),
                    samples.len() / 2,
                    ffmpeg_the_third::ChannelLayoutMask::STEREO,
                );
                frame.set_rate(48_000);
                (*frame.as_mut_ptr()).pts = *pts;
                let data = (*frame.as_mut_ptr()).data[0] as *mut i16;
                std::slice::from_raw_parts_mut(data, samples.len()).copy_from_slice(samples);
            }
            assert!(super::emit_audio_frame(
                &mut setup,
                &mut frame,
                &mut trim,
                0,
                None,
                None,
                &mut timeline,
                &clock,
                &tx,
                &state,
                &cancel
            ));
        }
        if drain_at_end {
            assert!(super::drain_audio_resampler(
                &mut setup,
                &mut timeline,
                &mut trim,
                0,
                None,
                &clock,
                &tx,
                &state,
                &cancel,
                "test_eos"
            ));
        }
        rx.try_iter().collect()
    }

    #[test]
    fn audio_resample_forward_gap_drains_old_tail_before_reanchoring() {
        let burst: Vec<i16> = (0..192)
            .flat_map(|index| {
                let sample =
                    ((index as f64 * std::f64::consts::TAU / 48.0).sin() * 20_000.0) as i16;
                [sample, sample]
            })
            .collect();
        let fresh = audio_resample_frames_for_test(&[(0, burst.clone())], 44_100, true);
        let gapped = audio_resample_frames_for_test(
            &[(0, burst), (48_000, vec![0; 4800 * 2])],
            44_100,
            true,
        );
        let reference: Vec<f32> = fresh
            .iter()
            .flat_map(|frame| frame.samples.iter().copied())
            .collect();
        let old_segment: Vec<f32> = gapped
            .iter()
            .filter(|frame| frame.pts_secs < 1.0)
            .flat_map(|frame| frame.samples.iter().copied())
            .collect();
        assert_eq!(
            old_segment, reference,
            "old filter tail must remain at its original source position"
        );
        let mut old_end = 0.0;
        let mut new_end = 1.0;
        let mut new_frames = 0;
        for frame in gapped {
            let end = if frame.pts_secs < 1.0 {
                &mut old_end
            } else {
                &mut new_end
            };
            assert!((frame.pts_secs - *end).abs() < 1e-12);
            *end += frame.duration_secs;
            if frame.pts_secs >= 1.0 {
                assert!(
                    frame.samples.iter().all(|sample| *sample == 0.0),
                    "old filter history entered new segment"
                );
                new_frames += frame.samples.len() / 2;
            }
        }
        assert_eq!(new_frames, 4410);
        assert!((new_end - 1.1).abs() < 1e-12);
    }

    #[test]
    fn short_head_audio_1377_decoded_forward_gap_pump_ready_before_eof() {
        use crate::video::audio::ShortHeadAudioPumpForTest;
        use crate::video::engine::{EngineEvent, state::AudioEvent};
        // Use the real decoder emission/resampler path at equal rates. The PCM
        // input frames have a genuine 10ms gap, with no final resampler drain.
        let frames = audio_resample_frames_for_test(
            &[(0, vec![8192; 96 * 2]), (576, vec![8192; 4848 * 2])],
            48_000,
            false,
        );
        assert_eq!(
            frames
                .iter()
                .filter(|f| f.pts_secs < 0.012 - 1e-9)
                .map(|f| f.samples.len() / 2)
                .sum::<usize>(),
            96
        );
        assert_eq!(
            frames.iter().map(|f| f.samples.len() / 2).sum::<usize>(),
            4944
        );
        assert!(frames.iter().any(|f| (f.pts_secs - 0.012).abs() < 1e-9));

        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (tx, rx) = bounded(32);
        let (event_tx, event_rx) = bounded(16);
        let pump = ShortHeadAudioPumpForTest::start(
            rx,
            clock.clone(),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU8::new(state_code::LOADING)),
            EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default())),
        );
        for frame in frames {
            tx.send(frame).unwrap();
        }
        assert!(matches!(
            event_rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            EngineEvent::Audio(AudioEvent::BufferReady { epoch: 0, .. })
        ));
        assert!(!clock.is_demux_exhausted());
        assert!(!clock.audio_decoded_eos(0));
        pump.finish();
        drop(tx);
    }

    #[test]
    fn audio_resample_cancel_discards_drain_and_releases_sender_backpressure() {
        ffmpeg_the_third::init().unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tail/tail4ms.wav");
        let input = ffmpeg_the_third::format::input(&path).unwrap();
        let mut setup =
            super::build_audio_setup(&input, 0, 44_100, MediaTimeline::from_input(&input)).unwrap();
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.set_playing(true);
        let state = Arc::new(AtomicU8::new(state_code::PLAYING));
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = bounded(1);
        let converted = |pts_secs| super::ConvertedAudio {
            samples: vec![0.25; 882],
            pts_secs,
            raw_pts_secs: Some(pts_secs),
            pts_synthesized: false,
            audio_path: "test",
            decode_wait_ms: None,
            convert_ms: 0.0,
            emit_t0: Instant::now(),
        };
        assert!(super::emit_audio_samples(
            &setup,
            converted(0.0),
            &mut None,
            0,
            None,
            &clock,
            &tx,
            &state,
            &cancel
        ));
        let worker = {
            let clock = clock.clone();
            let state = state.clone();
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                let sent = super::emit_audio_samples(
                    &setup,
                    converted(0.01),
                    &mut None,
                    0,
                    None,
                    &clock,
                    &tx,
                    &state,
                    &cancel,
                );
                let mut timeline = AudioResampleTimeline::default();
                assert!(!super::drain_audio_resampler(
                    &mut setup,
                    &mut timeline,
                    &mut None,
                    0,
                    None,
                    &clock,
                    &tx,
                    &state,
                    &cancel,
                    "cancelled_eos"
                ));
                sent
            })
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        while clock.audio_tx_queued_secs() < 0.019 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        let entered_send_wait = clock.audio_tx_queued_secs() > 0.019;
        cancel.store(true, Ordering::Release);
        assert!(!worker.join().unwrap());
        assert!(entered_send_wait, "second frame did not enter send wait");
        assert_eq!(rx.len(), 1);
        assert!(
            (clock.audio_tx_queued_secs() - 0.01).abs() < 1e-12,
            "cancelled sender accounting must roll back"
        );
    }

    #[test]
    fn audio_resample_pause_preserves_tail_until_resume_seek_or_cancel() {
        use ffmpeg_the_third::format::sample::{Sample, Type as SampleType};
        use ffmpeg_the_third::util::frame::audio::Audio;
        ffmpeg_the_third::init().unwrap();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tail/tail4ms.wav");
        let input = ffmpeg_the_third::format::input(&path).unwrap();
        let make_frame = || {
            let mut frame = Audio::empty();
            unsafe {
                frame.alloc(
                    Sample::I16(SampleType::Packed),
                    192,
                    ffmpeg_the_third::ChannelLayoutMask::STEREO,
                );
                frame.set_rate(48_000);
                (*frame.as_mut_ptr()).pts = 0;
                let data = (*frame.as_mut_ptr()).data[0] as *mut i16;
                let samples = std::slice::from_raw_parts_mut(data, 384);
                for (index, pair) in samples.chunks_exact_mut(2).enumerate() {
                    let sample =
                        ((index as f64 * std::f64::consts::TAU / 48.0).sin() * 20_000.0) as i16;
                    pair.fill(sample);
                }
            }
            frame
        };
        let reference = {
            let mut setup =
                super::build_audio_setup(&input, 0, 44_100, MediaTimeline::from_input(&input))
                    .unwrap();
            let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
            clock.set_playing(true);
            let state = AtomicU8::new(state_code::PLAYING);
            let cancel = AtomicBool::new(false);
            let (tx, rx) = bounded(8);
            let mut timeline = AudioResampleTimeline::default();
            assert!(super::emit_audio_frame(
                &mut setup,
                &mut make_frame(),
                &mut None,
                0,
                None,
                None,
                &mut timeline,
                &clock,
                &tx,
                &state,
                &cancel
            ));
            assert!(super::drain_audio_resampler(
                &mut setup,
                &mut timeline,
                &mut None,
                0,
                None,
                &clock,
                &tx,
                &state,
                &cancel,
                "pause_reference_eos"
            ));
            rx.try_iter()
                .flat_map(|frame| frame.samples)
                .collect::<Vec<_>>()
        };
        for action in ["resume", "seek", "cancel"] {
            let mut setup =
                super::build_audio_setup(&input, 0, 44_100, MediaTimeline::from_input(&input))
                    .unwrap();
            let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
            clock.set_playing(true);
            let state = Arc::new(AtomicU8::new(state_code::PLAYING));
            let cancel = Arc::new(AtomicBool::new(false));
            let (tx, rx) = bounded(1);
            let mut timeline = AudioResampleTimeline::default();
            assert!(super::emit_audio_frame(
                &mut setup,
                &mut make_frame(),
                &mut None,
                0,
                None,
                None,
                &mut timeline,
                &clock,
                &tx,
                &state,
                &cancel
            ));
            let initial_queued = clock.audio_tx_queued_secs();
            assert_eq!(rx.len(), 1, "initial PCM fills the decoder-to-pump channel");
            state.store(state_code::PAUSED, Ordering::Release);
            clock.set_playing(false);
            let (started_tx, started_rx) = bounded(1);
            let (done_tx, done_rx) = bounded(1);
            let worker = {
                let clock = clock.clone();
                let state = state.clone();
                let cancel = cancel.clone();
                std::thread::spawn(move || {
                    started_tx.send(()).unwrap();
                    let result = super::drain_audio_resampler(
                        &mut setup,
                        &mut timeline,
                        &mut None,
                        0,
                        None,
                        &clock,
                        &tx,
                        &state,
                        &cancel,
                        "paused_eos",
                    );
                    done_tx.send(result).unwrap();
                })
            };
            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            if let Ok(result) = done_rx.recv_timeout(Duration::from_millis(100)) {
                cancel.store(true, Ordering::Release);
                worker.join().unwrap();
                panic!(
                    "paused resampler drain discarded pending PCM before {action}: result={result}"
                );
            }
            assert!(
                clock.audio_tx_queued_secs() > initial_queued,
                "paused pending tail retains its channel accounting"
            );
            match action {
                "resume" => {
                    state.store(state_code::PLAYING, Ordering::Release);
                    clock.set_playing(true);
                    let first = rx.recv_timeout(Duration::from_secs(2)).unwrap();
                    clock.add_audio_tx_queued_secs_for_epoch(
                        -first.queued_wall_secs,
                        first.audio_tx_accounting_epoch,
                    );
                    let tail = rx.recv_timeout(Duration::from_secs(2)).unwrap();
                    clock.add_audio_tx_queued_secs_for_epoch(
                        -tail.queued_wall_secs,
                        tail.audio_tx_accounting_epoch,
                    );
                    assert!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap());
                    let output: Vec<_> = first.samples.into_iter().chain(tail.samples).collect();
                    assert_eq!(
                        output, reference,
                        "pause/resume lost or repeated the real swr tail"
                    );
                    assert!(clock.audio_tx_queued_secs().abs() < 1e-12);
                }
                "seek" => {
                    clock.request_seek(0.0);
                    assert!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap());
                    assert_eq!(rx.len(), 1, "old pending tail must not commit after seek");
                    assert!((clock.audio_tx_queued_secs() - initial_queued).abs() < 1e-12);
                    clock.note_audio_decoded_eos(0);
                    assert!(
                        !clock.audio_decoded_eos(1),
                        "retired EOS cannot finish the new generation"
                    );
                }
                "cancel" => {
                    cancel.store(true, Ordering::Release);
                    assert!(!done_rx.recv_timeout(Duration::from_secs(2)).unwrap());
                    assert_eq!(rx.len(), 1);
                    assert!((clock.audio_tx_queued_secs() - initial_queued).abs() < 1e-12);
                    assert!(!clock.audio_decoded_eos(0));
                }
                _ => unreachable!(),
            }
            worker.join().unwrap();
        }
    }

    #[test]
    fn audio_resample_successful_zero_output_retains_tiny_input_until_eos() {
        fn convert(rate: u32, chunks: &[usize]) -> Vec<super::AudioFrame> {
            use ffmpeg_the_third::format::sample::{Sample, Type as SampleType};
            use ffmpeg_the_third::util::frame::audio::Audio;
            let path =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tail/tail4ms.wav");
            let input = ffmpeg_the_third::format::input(&path).unwrap();
            let mut setup =
                super::build_audio_setup(&input, 0, rate, MediaTimeline::from_input(&input))
                    .unwrap();
            let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
            clock.set_playing(true);
            let state = AtomicU8::new(state_code::PLAYING);
            let cancel = AtomicBool::new(false);
            let (tx, rx) = bounded(8);
            let mut timeline = AudioResampleTimeline::default();
            let mut offset = 0;
            for frames in chunks {
                let mut frame = Audio::empty();
                unsafe {
                    frame.alloc(
                        Sample::I16(SampleType::Packed),
                        *frames,
                        ffmpeg_the_third::ChannelLayoutMask::STEREO,
                    );
                    frame.set_rate(48_000);
                    (*frame.as_mut_ptr()).pts = offset as i64;
                    let data = (*frame.as_mut_ptr()).data[0] as *mut i16;
                    std::slice::from_raw_parts_mut(data, frames * 2).fill(8192);
                }
                assert!(super::emit_audio_frame(
                    &mut setup,
                    &mut frame,
                    &mut None,
                    0,
                    None,
                    None,
                    &mut timeline,
                    &clock,
                    &tx,
                    &state,
                    &cancel
                ));
                if rate == 44_100 && offset == 0 && *frames <= 3 {
                    assert!(
                        rx.is_empty(),
                        "test must exercise accepted input with zero emitted output"
                    );
                }
                offset += frames;
                assert!(
                    (timeline.0.as_ref().unwrap().expected_input_end - offset as f64 / 48_000.0)
                        .abs()
                        < 1e-12
                );
            }
            assert!(super::drain_audio_resampler(
                &mut setup,
                &mut timeline,
                &mut None,
                0,
                None,
                &clock,
                &tx,
                &state,
                &cancel,
                "tiny_then_normal_eos"
            ));
            let output: Vec<_> = rx.try_iter().collect();
            let output_frames: usize = output.iter().map(|frame| frame.samples.len() / 2).sum();
            let expected = (offset * rate as usize).div_ceil(48_000);
            assert_eq!(
                output_frames, expected,
                "accepted tiny input lost: input={offset} rate={rate}"
            );
            assert!((timeline.output_pts().unwrap() - expected as f64 / rate as f64).abs() < 1e-12);
            cancel.store(true, Ordering::Release);
            assert!(!super::drain_audio_resampler(
                &mut setup,
                &mut timeline,
                &mut None,
                0,
                None,
                &clock,
                &tx,
                &state,
                &cancel,
                "cancelled_tiny_eos"
            ));
            assert!(rx.is_empty());
            assert!(!clock.audio_decoded_eos(0));
            output
        }
        ffmpeg_the_third::init().unwrap();
        for rate in [44_100, 48_000] {
            for first in [1, 3] {
                // Whole media shorter than swr's initial filter needs additional
                // upstream support. Here tiny packets precede ordinary input.
                let split = convert(rate, &[first, 256]);
                let fresh = convert(rate, &[first + 256]);
                let split_pcm: Vec<f32> = split
                    .iter()
                    .flat_map(|frame| frame.samples.iter().copied())
                    .collect();
                let fresh_pcm: Vec<f32> = fresh
                    .iter()
                    .flat_map(|frame| frame.samples.iter().copied())
                    .collect();
                assert_eq!(
                    split_pcm, fresh_pcm,
                    "tiny/normal packet split changed PCM: first={first} rate={rate}"
                );
                for output in [split, fresh] {
                    let mut end = 0.0;
                    for frame in output {
                        assert!((frame.pts_secs - end).abs() < 1e-12);
                        end += frame.duration_secs;
                    }
                    assert!(
                        (end - ((first + 256) * rate as usize).div_ceil(48_000) as f64
                            / rate as f64)
                            .abs()
                            < 1e-12
                    );
                }
            }
        }
    }

    #[test]
    fn real_audio_tail_seek_matches_fresh_decode_without_loop_head_replay() {
        for output_rate in [48_000, 44_100] {
            for name in [
                "tail4ms.wav",
                "tail4ms.mkv",
                "tail10ms.wav",
                "tail10ms.mkv",
                "mid4ms.wav",
                "mid4ms.mkv",
            ] {
                let session = DecoderSession::open(name, output_rate);
                let fresh = session.drain_generation(0);
                assert!(fresh.iter().any(|sample| sample.abs() > 0.1));
                let head_samples = output_rate as usize / 20 * 2;
                assert!(
                    fresh[..head_samples]
                        .iter()
                        .all(|sample| sample.abs() < 1e-6)
                );
                for pass in 1..=2 {
                    session.clock.request_seek(0.0);
                    let serial = session.clock.current_seek_serial();
                    let replay = session.drain_generation(serial);
                    let peak_at_head = replay[..head_samples]
                        .iter()
                        .fold(0.0_f32, |peak, sample| peak.max(sample.abs()));
                    assert!(
                        peak_at_head < 1e-6,
                        "previous tail replayed at loop head: {name} rate={output_rate} pass={pass} peak={peak_at_head}"
                    );
                    assert_eq!(
                        replay.len(),
                        fresh.len(),
                        "resampler history changed decoded length: {name} rate={output_rate} pass={pass}"
                    );
                    let first_difference = replay
                        .iter()
                        .zip(&fresh)
                        .position(|(actual, expected)| actual != expected);
                    assert!(
                        first_difference.is_none(),
                        "fresh/seek PCM mismatch: {name} rate={output_rate} pass={pass} first_difference={first_difference:?}"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
pub(in crate::video) mod audio_track_fixture_tests {
    use super::{
        AudioTrackInfo, DecodeHandles, VideoInfo, enumerate_audio_tracks,
        enumerate_audio_tracks_with_decoder, spawn, spawn_with_initial_audio_track,
    };
    use crate::video::audio_track_selection::{
        AudioTrackRequestOutcome, AudioTrackSelection, AudioTrackSwitchFailureReason,
    };
    use crate::video::clock::AvClock;
    use crate::video::engine::EngineEvent;
    use crate::video::engine::actor::{EngineActor, OpenOptions, state_code};
    use crate::video::engine::state::{AudioEvent, DecoderEvent};
    use crate::video::{EngineEventSender, VideoUiWake};
    use crossbeam_channel::bounded;
    use ffmpeg_the_third::media::Type as MediaType;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
    use std::time::Duration;

    fn fake_output(
        clock: &Arc<AvClock>,
        events: EngineEventSender,
    ) -> Arc<crate::video::audio_device::AudioOutputRequest> {
        use crate::video::audio_device::*;
        struct Stream;
        impl PhysicalOutput for Stream {}
        let request = AudioOutputRequest::new(events, false);
        request.arm(
            Box::new(SharedCpal(|| {
                Ok((
                    Box::new(Stream) as PhysicalStream,
                    OpenedFormat::shared(48_000, "fake".into(), "fake".into()),
                ))
            })),
            Box::new(|| {}),
        );
        assert!(matches!(request.begin(true), OutputState::Ready { .. }));
        assert!(clock.audio_output_request.set(Arc::clone(&request)).is_ok());
        request
    }

    #[test]
    fn output_loss_wakes_packet_receiver_without_dropping_producer() {
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (events, _) = bounded(4);
        let output = fake_output(
            &clock,
            EngineEventSender::new(events, Arc::new(VideoUiWake::default())),
        );
        let (_control, controls) = bounded(1);
        let (_packet, packets) = bounded(1);
        let worker = std::thread::spawn(move || {
            super::recv_audio_decode_input_with_output(&controls, &packets, &clock, &mut None)
                .is_none()
        });
        output.lost(crate::video::audio_device::OutputFailure::DeviceLost(
            "removed".into(),
        ));
        assert!(worker.join().unwrap());
        output.close();
    }

    #[test]
    fn unavailable_selected_output_is_output_failure_instead_of_decode_failure() {
        use crate::video::audio_device::*;
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (events, _) = bounded(1);
        let request = AudioOutputRequest::new(
            EngineEventSender::new(events, Arc::new(VideoUiWake::default())),
            false,
        );
        request.fail_initial(OutputFailure::Unavailable("missing device".into()));
        assert!(clock.audio_output_request.set(request).is_ok());
        assert_eq!(
            super::output_failure_kind(&clock),
            crate::video::engine::state::AudioLaneFailure::Output
        );
    }
    #[test]
    fn timeout_closed_and_no_track_never_wait_for_running_rate() {
        use crate::video::audio_device::*;
        for reason in [OutputFailure::Timeout, OutputFailure::NoTrack] {
            assert_eq!(
                super::initial_lane_rate(OutputState::NoAudio(reason), 48_000, || None, false),
                Some(48_000)
            );
        }
        assert_eq!(
            super::initial_lane_rate(
                OutputState::Closed,
                48_000,
                || panic!("closed must not read R"),
                false
            ),
            None
        );
        assert_eq!(
            super::initial_lane_rate(
                OutputState::NoAudio(OutputFailure::Timeout),
                48_000,
                || Some(96_000),
                false
            ),
            Some(96_000)
        );
    }
    #[test]
    fn no_track_closed_and_cancelled_video_do_not_publish_audio_loss() {
        use crate::video::audio_device::*;
        for closed in [false, true] {
            let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
            let (tx, rx) = bounded(8);
            let request = AudioOutputRequest::new(
                EngineEventSender::new(tx, Arc::new(VideoUiWake::default())),
                false,
            );
            request.has_video.set(true).unwrap();
            if closed {
                request.close();
            } else {
                request.begin(false);
            }
            assert!(clock.audio_output_request.set(request).is_ok());
            for _ in 0..3 {
                assert!(!super::observe_output_lane_end(
                    &clock,
                    &AtomicBool::new(false)
                ));
            }
            assert!(!super::observe_output_lane_end(
                &clock,
                &AtomicBool::new(true)
            ));
            assert!(!clock.audio_lane_lost());
            assert!(rx.try_recv().is_err());
        }
    }

    #[test]
    fn input_error_before_begin_releases_output_waiter_without_ui_tick() {
        use crate::video::audio_device::*;
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let cancel = Arc::new(AtomicBool::new(false));
        let (events, _received) = bounded(64);
        let output = AudioOutputRequest::new(
            EngineEventSender::new(events.clone(), Arc::new(VideoUiWake::default())),
            false,
        );
        output.arm(
            Box::new(SharedCpal(
                || -> Result<(PhysicalStream, OpenedFormat), String> {
                    panic!("input probing failed before requesting a device")
                },
            )),
            Box::new(|| {}),
        );
        assert!(clock.audio_output_request.set(Arc::clone(&output)).is_ok());
        let (entered, started) = bounded(0);
        let (finished, result) = bounded(1);
        let waiter = {
            let output = Arc::clone(&output);
            std::thread::spawn(move || {
                entered.send(()).unwrap();
                finished.send(output.wait_for_begin()).unwrap();
            })
        };
        started.recv_timeout(Duration::from_secs(3)).unwrap();
        // A fresh directory guarantees a missing input without using fixture media.
        let directory = tempfile::tempdir().unwrap();
        let handles = spawn(
            directory.path().join("missing.mkv"),
            clock,
            cancel,
            48_000,
            false,
            crate::settings::VideoDeinterlaceMode::Off,
            #[cfg(windows)]
            None,
            Arc::new(AtomicU8::new(state_code::LOADING)),
            EngineEventSender::new(events, Arc::new(VideoUiWake::default())),
            Arc::new(AtomicU64::new(0)),
            Arc::new(super::VideoDynamicState::default()),
        );
        assert!(
            handles
                .info_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .is_err()
        );
        assert_eq!(
            result.recv_timeout(Duration::from_secs(3)).unwrap(),
            OutputState::NoAudio(OutputFailure::DecodeEnded)
        );
        assert_eq!(
            output.lane_end().recv_timeout(Duration::from_secs(3)),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected)
        );
        waiter.join().unwrap();
        output.close();
    }

    #[test]
    fn initial_output_failure_keeps_audio_metadata_for_video_and_audio_only() {
        use crate::video::audio_device::*;
        for name in ["multi.mkv", "multi-audio.m4a"] {
            let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
            let cancel = Arc::new(AtomicBool::new(false));
            let (events, _received) = bounded(64);
            let output = AudioOutputRequest::new(
                EngineEventSender::new(events.clone(), Arc::new(VideoUiWake::default())),
                false,
            );
            output.arm(
                Box::new(SharedCpal(
                    || -> Result<(PhysicalStream, OpenedFormat), String> {
                        Err("unavailable".into())
                    },
                )),
                Box::new(|| {}),
            );
            assert!(matches!(output.begin(true), OutputState::NoAudio(_)));
            assert!(clock.audio_output_request.set(Arc::clone(&output)).is_ok());
            let handles = spawn_headless(
                name,
                Arc::clone(&clock),
                Arc::clone(&cancel),
                Arc::new(AtomicU8::new(state_code::BUFFERING)),
                events,
            );
            let info = handles
                .info_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            assert!(info.has_audio);
            assert!(info.opened_audio_stream_index.is_some());
            assert!(!info.audio_tracks.is_empty());
            cancel.store(true, Ordering::Release);
            output.close();
        }
    }

    #[test]
    fn setup_failure_after_ready_retires_output_and_keeps_video() {
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.fail_next_audio_setup_for_test();
        let cancel = Arc::new(AtomicBool::new(false));
        let (events, _received) = bounded(64);
        let output = fake_output(
            &clock,
            EngineEventSender::new(events.clone(), Arc::new(VideoUiWake::default())),
        );
        let handles = spawn_headless(
            "multi.mkv",
            Arc::clone(&clock),
            Arc::clone(&cancel),
            Arc::new(AtomicU8::new(state_code::BUFFERING)),
            events,
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(info.has_video);
        assert!(!info.has_audio);
        assert_eq!(
            output.state(),
            crate::video::audio_device::OutputState::Lost(
                crate::video::audio_device::OutputFailure::SetupFailed
            )
        );
        assert!(
            output
                .lane_end()
                .recv_timeout(Duration::from_secs(1))
                .is_err()
        );
        cancel.store(true, Ordering::Release);
        output.close();
    }

    #[test]
    fn output_loss_with_full_engine_and_video_queues_preserves_video_message() {
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (events, received) = bounded(1);
        let output = fake_output(
            &clock,
            EngineEventSender::new(events.clone(), Arc::new(VideoUiWake::default())),
        );
        let _ = output.has_video.set(true);
        events
            .send(EngineEvent::Decoder(DecoderEvent::FirstFrameReady {
                epoch: 0,
                pts: 0.0,
            }))
            .unwrap();
        let (video, queued) = bounded(1);
        video.send(8_u8).unwrap();
        let (entered, started) = bounded(0);
        let (finished, done) = bounded(1);
        let worker_clock = Arc::clone(&clock);
        let worker = std::thread::spawn(move || {
            entered.send(()).unwrap();
            let result = super::send_demux_packet_seek_aware(
                &video,
                17,
                &worker_clock,
                &AtomicU8::new(state_code::BUFFERING),
                &AtomicBool::new(false),
                "video",
                1,
            );
            finished.send(result).unwrap();
        });
        started.recv().unwrap();
        output.lost(crate::video::audio_device::OutputFailure::DeviceLost(
            "removed".into(),
        ));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while !clock.audio_lane_lost() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(clock.audio_lane_lost());
        assert_eq!(queued.recv().unwrap(), 8);
        assert!(matches!(
            done.recv_timeout(Duration::from_secs(2)).unwrap(),
            super::DemuxPacketSend::Sent
        ));
        assert_eq!(queued.recv().unwrap(), 17);
        received.recv().unwrap();
        super::observe_output_lane_end(&clock, &AtomicBool::new(false));
        assert!(matches!(
            received.recv_timeout(Duration::from_secs(2)).unwrap(),
            EngineEvent::Audio(AudioEvent::AudioInactive)
        ));
        worker.join().unwrap();
        output.close();
    }

    #[test]
    fn output_loss_in_play_pause_seek_buffering_eos_and_track_switch_detaches_lane() {
        for state in [
            state_code::PLAYING,
            state_code::PAUSED,
            state_code::SEEKING,
            state_code::BUFFERING,
            state_code::EOF,
        ] {
            let serial = Arc::new(AtomicU64::new(0));
            let clock = Arc::new(AvClock::new(1.0, serial.clone()));
            let cancel = Arc::new(AtomicBool::new(false));
            let (events, received) = bounded(1);
            let output = fake_output(
                &clock,
                EngineEventSender::new(events.clone(), Arc::new(VideoUiWake::default())),
            );
            let handles = spawn_headless(
                "multi.mkv",
                Arc::clone(&clock),
                Arc::clone(&cancel),
                Arc::new(AtomicU8::new(state)),
                events,
            );
            let info = handles
                .info_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            assert!(info.has_audio && info.has_video);
            let mut actor = EngineActor::new(
                OpenOptions {
                    autoplay: state != state_code::PAUSED,
                    ..Default::default()
                },
                serial,
                Arc::clone(&clock),
            );
            actor.begin_loading();
            actor.handle_decoder_event(DecoderEvent::InfoReceived {
                epoch: 0,
                duration_secs: info.duration_secs,
                has_video: info.has_video,
                has_audio: info.has_audio,
            });
            actor.handle_decoder_event(DecoderEvent::FirstFrameReady { epoch: 0, pts: 0.0 });
            if state == state_code::PLAYING || state == state_code::PAUSED {
                actor.handle_audio_event(AudioEvent::BufferReady {
                    epoch: 0,
                    pts: 0.0,
                    wall_now: std::time::Instant::now(),
                });
                assert_eq!(
                    actor.published_state_handle().load(Ordering::Acquire),
                    state
                );
            }

            let selection = handles
                .audio_track_selection_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            if state == state_code::PLAYING {
                clock.set_fallback_anchor(100.0);
                clock.set_playing(true);
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                while !handles.audio_rx.is_full() && std::time::Instant::now() < deadline {
                    while handles.video_rx.try_recv().is_ok() {}
                    while received.try_recv().is_ok() {}
                    std::thread::yield_now();
                }
                assert!(handles.audio_rx.is_full());
            }
            if state == state_code::SEEKING {
                actor.handle_seek_request(1.0);
                actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
                    epoch: clock.current_seek_serial(),
                    pts: 1.0,
                });
            }
            if state == state_code::EOF {
                clock.note_audio_decoded_eos(0);
                assert!(clock.begin_audio_tail(0));
            }
            selection.request(1);
            output.lost(crate::video::audio_device::OutputFailure::DeviceLost(
                "removed".into(),
            ));

            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let expected = if state == state_code::PAUSED {
                state_code::PAUSED
            } else {
                state_code::PLAYING
            };
            let mut inactive_received = false;
            while std::time::Instant::now() < deadline {
                for event in received.try_iter() {
                    match event {
                        EngineEvent::Audio(event) => {
                            inactive_received |= matches!(event, AudioEvent::AudioInactive);
                            actor.handle_audio_event(event);
                        }
                        EngineEvent::Decoder(event) => actor.handle_decoder_event(event),
                    }
                }
                while handles.video_rx.try_recv().is_ok() {}
                if inactive_received
                    && clock.audio_lane_lost()
                    && actor.published_state_handle().load(Ordering::Acquire) == expected
                {
                    break;
                }
                std::thread::yield_now();
            }
            assert!(
                inactive_received,
                "demux must deliver AudioInactive, state={state}"
            );
            assert!(clock.audio_lane_lost(), "state={state}");
            assert_eq!(
                actor.published_state_handle().load(Ordering::Acquire),
                expected,
                "state={state}"
            );
            assert!(matches!(
                output.state(),
                crate::video::audio_device::OutputState::Lost(_)
            ));
            assert!(selection.active_snapshot().is_none());
            assert_eq!(
                selection.request(selection.snapshot().applied.stream_index),
                AudioTrackRequestOutcome::Rejected
            );
            cancel.store(true, Ordering::Release);
            output.close();
        }
    }

    fn fixture_path(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/audio-tracks")
            .join(name)
    }

    fn spawn_headless(
        name: &str,
        clock: Arc<AvClock>,
        cancel: Arc<AtomicBool>,
        state: Arc<AtomicU8>,
        event_tx: crossbeam_channel::Sender<EngineEvent>,
    ) -> DecodeHandles {
        spawn(
            fixture_path(name),
            clock,
            cancel,
            48_000,
            false,
            crate::settings::VideoDeinterlaceMode::Off,
            #[cfg(windows)]
            None,
            state,
            EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default())),
            Arc::new(AtomicU64::new(0)),
            Arc::new(super::VideoDynamicState::default()),
        )
    }

    fn spawn_with_saved_track(
        name: &str,
        clock: Arc<AvClock>,
        cancel: Arc<AtomicBool>,
        saved: crate::video::SavedAudioTrackChoice,
    ) -> DecodeHandles {
        let (event_tx, _event_rx) = bounded(64);
        spawn_with_initial_audio_track(
            fixture_path(name),
            clock,
            cancel,
            48_000,
            false,
            Arc::new(super::super::DeinterlaceControl::new(
                crate::settings::VideoDeinterlaceMode::Off,
            )),
            #[cfg(windows)]
            None,
            Arc::new(AtomicU8::new(state_code::LOADING)),
            EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default())),
            Arc::new(AtomicU64::new(0)),
            Arc::new(super::VideoDynamicState::default()),
            Some(saved),
        )
    }

    #[test]
    fn enumerate_audio_track_end_survives_a_genuinely_negative_start() {
        let mut input = ffmpeg_the_third::format::input(&fixture_path("multi.mkv")).unwrap();
        let audio_index = input.streams().best(MediaType::Audio).unwrap().index();
        let time_base = input.stream(audio_index).unwrap().time_base();
        assert_eq!((time_base.numerator(), time_base.denominator()), (1, 1000));
        // SAFETY: this test exclusively owns Input, and no borrowed stream is
        // retained. Model known stream metadata spanning media time -1..1.
        unsafe {
            let stream = *(*input.as_mut_ptr()).streams.add(audio_index);
            (*stream).start_time = -1000;
            (*stream).duration = 2000;
        }
        let tracks = enumerate_audio_tracks(&input);
        let track = tracks
            .iter()
            .find(|track| track.stream_index == audio_index)
            .unwrap();
        assert_eq!(track.start_secs, None);
        assert_eq!(track.end_secs, Some(1.0));
    }

    #[test]
    fn saved_nondefault_opens_in_video_and_audio_only_files() {
        for (name, index) in [("multi.mkv", 3), ("multi-audio.m4a", 0)] {
            let input = ffmpeg_the_third::format::input(&fixture_path(name)).unwrap();
            let tracks = enumerate_audio_tracks(&input);
            let saved = crate::video::SavedAudioTrackChoice::from(
                tracks
                    .iter()
                    .find(|track| track.stream_index == index)
                    .unwrap(),
            );
            let cancel = Arc::new(AtomicBool::new(false));
            let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
            let handles = spawn_with_saved_track(name, clock, Arc::clone(&cancel), saved);
            let info = handles
                .info_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            assert_eq!(info.opened_audio_stream_index, Some(index));
            assert_ne!(
                info.opened_audio_stream_index,
                info.default_audio_stream_index
            );
            assert_eq!(info.has_video, name == "multi.mkv");
            assert_eq!(
                handles
                    .audio_track_selection_rx
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap()
                    .snapshot()
                    .applied
                    .stream_index,
                index
            );
            cancel.store(true, Ordering::Release);
        }
    }

    #[test]
    fn saved_setup_failure_reopens_default_and_notifies_once() {
        let input = ffmpeg_the_third::format::input(&fixture_path("multi.mkv")).unwrap();
        let tracks = enumerate_audio_tracks(&input);
        let saved = crate::video::SavedAudioTrackChoice::from(&tracks[2]);
        let cancel = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.fail_next_audio_setup_for_test();
        let handles = spawn_with_saved_track("multi.mkv", clock, Arc::clone(&cancel), saved);
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(
            info.opened_audio_stream_index,
            info.default_audio_stream_index
        );
        let selection = handles
            .audio_track_selection_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        let snapshot = selection.snapshot();
        assert_eq!(snapshot.desired, snapshot.applied);
        assert!(snapshot.last_failure.is_none());
        assert_eq!(
            info.open_notice,
            Some(crate::video::audio_track_selection::AudioTrackOpenNotice::SavedTrackUnavailable)
        );
        cancel.store(true, Ordering::Release);
    }

    fn wait_video_frame(
        video_rx: &crossbeam_channel::Receiver<super::VideoFrame>,
        serial: u64,
        min_pts: f64,
    ) -> super::VideoFrame {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            match video_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(frame) if frame.seek_serial == serial && frame.pts_secs >= min_pts => {
                    return frame;
                }
                Ok(_) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    panic!("video lane disconnected before serial={serial} pts={min_pts}")
                }
            }
        }
        panic!("video frame missing: serial={serial} pts={min_pts}");
    }

    fn start_actor_playing(actor: &mut EngineActor, info: &VideoInfo, handles: &DecodeHandles) {
        actor.handle_decoder_event(DecoderEvent::InfoReceived {
            epoch: 0,
            duration_secs: info.duration_secs,
            has_audio: info.has_audio,
            has_video: info.has_video,
        });
        let video = info
            .has_video
            .then(|| wait_video_frame(&handles.video_rx, 0, 0.0));
        let audio = handles
            .audio_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("initial audio frame");
        actor.handle_audio_event(AudioEvent::BufferReady {
            epoch: 0,
            pts: audio.pts_secs.max(0.0),
            wall_now: std::time::Instant::now(),
        });
        if let Some(video) = video {
            actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
                epoch: 0,
                pts: video.pts_secs,
            });
        }
        assert_eq!(actor.published_state_code(), state_code::PLAYING);
    }

    struct SwitchSession {
        handles: DecodeHandles,
        info: VideoInfo,
        selection: Arc<AudioTrackSelection>,
        clock: Arc<AvClock>,
        actor: EngineActor,
        cancel: Arc<AtomicBool>,
        event_rx: crossbeam_channel::Receiver<EngineEvent>,
    }

    impl SwitchSession {
        fn new() -> Self {
            Self::new_for("multi.mkv", 2)
        }

        fn new_for(name: &str, initial_stream: usize) -> Self {
            Self::new_at(fixture_path(name), initial_stream)
        }

        fn new_at(path: PathBuf, initial_stream: usize) -> Self {
            let cancel = Arc::new(AtomicBool::new(false));
            let serial = Arc::new(AtomicU64::new(0));
            let clock = Arc::new(AvClock::new(1.0, Arc::clone(&serial)));
            let mut actor = EngineActor::new(OpenOptions::default(), serial, Arc::clone(&clock));
            actor.begin_loading();
            let (event_tx, event_rx) = bounded(64);
            let handles = spawn(
                path,
                Arc::clone(&clock),
                Arc::clone(&cancel),
                48_000,
                false,
                crate::settings::VideoDeinterlaceMode::Off,
                #[cfg(windows)]
                None,
                actor.published_state_handle(),
                EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default())),
                Arc::new(AtomicU64::new(0)),
                Arc::new(super::VideoDynamicState::default()),
            );
            let info = handles
                .info_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            assert_eq!(info.opened_audio_stream_index, Some(initial_stream));
            let selection = handles
                .audio_track_selection_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap();
            start_actor_playing(&mut actor, &info, &handles);
            Self {
                handles,
                info,
                selection,
                clock,
                actor,
                cancel,
                event_rx,
            }
        }

        fn request(&self, stream_index: usize, target_secs: f64) {
            assert_eq!(
                self.selection.request(stream_index),
                AudioTrackRequestOutcome::Accepted
            );
            self.clock.request_seek(target_secs);
        }

        fn wait_failure(&self, reason: AudioTrackSwitchFailureReason) {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while std::time::Instant::now() < deadline {
                let snapshot = self.selection.snapshot();
                if let Some(failure) = snapshot.last_failure
                    && failure.choice.generation == snapshot.desired.generation
                {
                    assert_eq!(failure.reason, reason);
                    return;
                }
                while self.handles.video_rx.try_recv().is_ok() {}
                let _ = self.handles.audio_rx.try_recv();
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("switch failure missing: {reason:?}");
        }

        fn wait_display_state(
            &self,
            wanted: crate::video::audio_track_selection::AudioTrackSelectionDisplayState,
        ) {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while std::time::Instant::now() < deadline {
                if self.selection.snapshot().display_state(false) == wanted {
                    return;
                }
                while self.handles.video_rx.try_recv().is_ok() {}
                while self.handles.audio_rx.try_recv().is_ok() {}
                std::thread::sleep(Duration::from_millis(2));
            }
            panic!(
                "selection did not reach {wanted:?}: {:?}",
                self.selection.snapshot()
            );
        }

        fn wait_pcm(&self, serial: u64, stream_index: usize, hz: f64, count: usize) -> Vec<f64> {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            let mut pts = Vec::new();
            while std::time::Instant::now() < deadline && pts.len() < count {
                while self.handles.video_rx.try_recv().is_ok() {}
                let frame = match self
                    .handles
                    .audio_rx
                    .recv_timeout(Duration::from_millis(100))
                {
                    Ok(frame) => frame,
                    Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                    Err(error) => panic!("audio disconnected: {error}"),
                };
                if frame.seek_serial != serial {
                    continue;
                }
                assert_eq!(frame.stream_index, stream_index);
                if frame.duration_secs < 0.015
                    || frame.samples.iter().all(|sample| sample.abs() < 0.02)
                {
                    continue;
                }
                let mut rising = 0usize;
                let mut previous = frame.samples[0];
                for sample in frame.samples.chunks_exact(2).skip(1).map(|pair| pair[0]) {
                    if previous <= 0.0 && sample > 0.0 {
                        rising += 1;
                    }
                    previous = sample;
                }
                let measured = rising as f64 / frame.duration_secs;
                assert!(
                    (measured - hz).abs() < 110.0,
                    "stream={stream_index} serial={serial} measured={measured:.1}Hz expected={hz:.1}Hz pts={}",
                    frame.pts_secs
                );
                pts.push(frame.pts_secs);
            }
            assert_eq!(
                pts.len(),
                count,
                "PCM frames missing for stream={stream_index}"
            );
            pts
        }
    }

    impl Drop for SwitchSession {
        fn drop(&mut self) {
            self.cancel.store(true, Ordering::Release);
        }
    }

    fn open_fixture_info(name: &str) -> VideoInfo {
        open_fixture_info_path(fixture_path(name))
    }

    #[test]
    fn now_playing_demux_publishes_album_title_and_artist_from_wav_info() {
        fn chunk(id: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
            let mut result = id.to_vec();
            result.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            result.extend_from_slice(bytes);
            if bytes.len() % 2 == 1 {
                result.push(0);
            }
            result
        }
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("metadata.wav");
        let mut format = Vec::new();
        format.extend_from_slice(&1u16.to_le_bytes()); // PCM
        format.extend_from_slice(&1u16.to_le_bytes()); // mono
        format.extend_from_slice(&8000u32.to_le_bytes());
        format.extend_from_slice(&16000u32.to_le_bytes());
        format.extend_from_slice(&2u16.to_le_bytes());
        format.extend_from_slice(&16u16.to_le_bytes());
        let mut info = b"INFO".to_vec();
        info.extend(chunk(b"INAM", b"Track title\0"));
        info.extend(chunk(b"IPRD", b"Album name\0"));
        info.extend(chunk(b"IART", b"Artist name\0"));
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"fmt ", &format));
        body.extend(chunk(b"LIST", &info));
        body.extend(chunk(b"data", &[0; 1600]));
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(body.len() as u32).to_le_bytes());
        wav.extend(body);
        std::fs::write(&path, wav).unwrap();
        let info = open_fixture_info_path(path);
        assert_eq!(info.title.as_deref(), Some("Track title"));
        assert_eq!(info.album.as_deref(), Some("Album name"));
        assert_eq!(info.artist.as_deref(), Some("Artist name"));
    }

    #[test]
    fn lyrics_ffmpeg_uslt_flac_and_m4a_metadata_keys_and_video_info() {
        // Committed fixtures (testdata/audio-tracks/lyrics-*), generated by
        // scripts/ui-smoke/generate_audio_tracks_fixture.py with the system ffmpeg. The test
        // used to create them with the PATH ffmpeg/ffprobe, which made it fail on PCs without
        // the CLI (section 1.973); the linked FFmpeg is what this contract is about.
        for (extension, tag, marker) in [
            ("mp3", "lyrics", b"USLT".as_slice()),
            ("flac", "LYRICS", b"LYRICS".as_slice()),
            ("m4a", "lyrics", b"\xa9lyr".as_slice()),
        ] {
            for (name, text) in [
                ("timed", "[00:00.00]trial lyrics"),
                ("plain", "trial lyrics"),
            ] {
                let path = fixture_path(&format!("lyrics-{name}.{extension}"));
                let bytes = std::fs::read(&path).expect("committed lyrics fixture");
                assert!(
                    bytes.windows(marker.len()).any(|bytes| bytes == marker),
                    "missing native lyrics tag: {extension}"
                );
                let input = ffmpeg_the_third::format::input(&path).unwrap();
                let keys: Vec<_> = crate::media_tag_text::FileTagText::from_input(&input)
                    .dict(&input.metadata())
                    .iter()
                    .map(|(key, _)| key.to_owned())
                    .collect();
                eprintln!("lyrics {extension} ({tag}): linked FFmpeg keys={keys:?}");
                assert_eq!(super::read_embedded_lyrics(&input).as_deref(), Some(text));
                drop(input);
                assert_eq!(
                    open_fixture_info_path(path).lyrics_embedded.as_deref(),
                    Some(text)
                );
            }
        }
    }

    pub(in crate::video) fn open_fixture_info_path(path: PathBuf) -> VideoInfo {
        let input = ffmpeg_the_third::format::input(&path).expect("open committed fixture");
        let tracks = enumerate_audio_tracks(&input);
        let default_index = input.streams().best(MediaType::Audio).map(|s| s.index());

        let cancel = Arc::new(AtomicBool::new(false));
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, seek_serial));
        let (event_tx, _event_rx) = bounded(64);
        let engine_event_tx = EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default()));
        let handles = spawn(
            path,
            clock,
            Arc::clone(&cancel),
            48_000,
            false,
            crate::settings::VideoDeinterlaceMode::Off,
            #[cfg(windows)]
            None,
            Arc::new(AtomicU8::new(state_code::LOADING)),
            engine_event_tx,
            Arc::new(AtomicU64::new(0)),
            Arc::new(super::VideoDynamicState::default()),
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("demux info timeout")
            .expect("demux open failed");
        cancel.store(true, Ordering::Release);
        drop(handles);

        // Both the isolated Input reader and demux's published VideoInfo must agree.
        assert_eq!(info.audio_tracks, tracks);
        assert_eq!(info.default_audio_stream_index, default_index);
        info
    }

    #[test]
    fn transcript_media_time_is_unchanged_across_real_audio_track_switches() {
        use crate::video::audio_track_selection::AudioTrackSelectionDisplayState as Display;
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ai/transcript_audio/offset_tracks.mka");
        let session = SwitchSession::new_at(path, 0);
        assert_eq!(session.info.timeline_origin_secs, 0.0);
        let delayed = session
            .info
            .audio_tracks
            .iter()
            .find(|track| track.stream_index == 1)
            .unwrap();
        assert_eq!(delayed.start_secs, Some(13.0));
        let saved_start_secs = 13_000_u64 as f64 / 1000.0;
        session.request(1, saved_start_secs);
        session.wait_display_state(Display::Applied);
        assert_eq!(session.selection.snapshot().applied.stream_index, 1);
        assert_eq!(session.info.timeline_origin_secs, 0.0);
        session.request(0, 10.0);
        session.wait_display_state(Display::Applied);
        assert_eq!(session.selection.snapshot().applied.stream_index, 0);
        assert_eq!(saved_start_secs, 13.0);
    }

    #[test]
    fn multi_mkv_lists_three_audio_tracks_and_opens_best() {
        let info = open_fixture_info("multi.mkv");
        assert_eq!(
            info.audio_tracks,
            vec![
                AudioTrackInfo {
                    stream_index: 1,
                    ordinal: 1,
                    language: Some("jpn".into()),
                    title: Some("日本語 440Hz".into()),
                    codec: "aac".into(),
                    channels: Some(2),
                    sample_rate: Some(48_000),
                    disposition_default: false,
                    start_secs: None,
                    end_secs: None,
                },
                AudioTrackInfo {
                    stream_index: 2,
                    ordinal: 2,
                    language: Some("eng".into()),
                    title: Some("English 880Hz".into()),
                    codec: "ac3".into(),
                    channels: Some(6),
                    sample_rate: Some(44_100),
                    disposition_default: true,
                    start_secs: None,
                    end_secs: None,
                },
                AudioTrackInfo {
                    stream_index: 3,
                    ordinal: 3,
                    language: None,
                    title: None,
                    codec: "flac".into(),
                    channels: Some(1),
                    sample_rate: Some(32_000),
                    disposition_default: false,
                    start_secs: Some(0.0),
                    end_secs: Some(6.0),
                },
            ]
        );
        assert_eq!(info.default_audio_stream_index, Some(2));
        assert_eq!(info.opened_audio_stream_index, Some(2));
        assert_eq!(info.audio_codec.as_deref(), Some("ac3"));
        assert!(info.has_audio);
    }

    #[test]
    fn range_mp4_reads_each_stream_start_and_duration() {
        let info = open_fixture_info("range-mp4.mp4");
        assert_eq!(info.audio_tracks.len(), 2);
        let a = &info.audio_tracks[0];
        let b = &info.audio_tracks[1];
        assert_eq!(a.start_secs, Some(0.0));
        assert!((a.end_secs.unwrap() - 20.0).abs() < 0.01);
        assert!((b.start_secs.unwrap() - 3.976).abs() < 0.01);
        assert!((b.end_secs.unwrap() - 9.999).abs() < 0.01);
    }

    #[test]
    fn range_mkv_uses_duration_tag_only_at_zero_start() {
        let info = open_fixture_info("range-mkv.mkv");
        assert_eq!(info.audio_tracks.len(), 3);
        let b = &info.audio_tracks[1];
        let late = &info.audio_tracks[2];
        assert_eq!(b.start_secs, Some(0.0), "b={b:?} late={late:?}");
        assert!((b.end_secs.unwrap() - 6.0).abs() < 0.01);
        assert_eq!(late.start_secs, Some(4.0));
        assert_eq!(late.end_secs, None);
    }

    #[test]
    fn stream_duration_tag_rejects_invalid_values() {
        use super::parse_stream_duration_tag;
        assert_eq!(parse_stream_duration_tag("00:00:06.023000000"), Some(6.023));
        for value in [
            "",
            "6",
            "00:60:00",
            "00:00:60",
            "-1:00:00",
            "00:00:NaN",
            "00:00:inf",
        ] {
            assert_eq!(parse_stream_duration_tag(value), None, "{value}");
        }
    }

    #[test]
    fn unavailable_short_track_stays_on_long_audio_until_in_range_seek() {
        use crate::video::audio_track_selection::AudioTrackSelectionDisplayState as Display;
        for (name, target) in [
            ("range-mp4.mp4", 3.0),
            ("range-mp4.mp4", 9.7),
            ("range-mp4.mp4", 11.0),
            ("range-mkv.mkv", 5.7),
            ("range-mkv.mkv", 8.0),
        ] {
            let session = SwitchSession::new_for(name, 1);
            session.request(2, target);
            session.wait_display_state(Display::Deferred);
            let deferred = session.selection.snapshot();
            assert_eq!(deferred.applied.stream_index, 1, "{name} at {target}");
            assert_eq!(deferred.deferred_gen, Some(deferred.desired.generation));
            assert!(deferred.last_failure.is_none());
            session.wait_pcm(1, 1, 440.0, 1);
            // This is a plain later seek, not a new selection. Demux must
            // consume the pending choice when it reaches the short track.
            session.clock.request_seek(5.0);
            session.wait_pcm(2, 2, 880.0, 2);
            session.wait_display_state(Display::Applied);
        }
    }

    #[test]
    fn frame_step_past_short_track_end_keeps_selection_deferred() {
        use crate::video::audio_track_selection::AudioTrackSelectionDisplayState as Display;
        let session = SwitchSession::new_for("range-mkv.mkv", 1);
        session.request(2, 6.5);
        session.wait_display_state(Display::Deferred);
        session.wait_pcm(1, 1, 440.0, 1);

        // Demux starts at 5.5 s, where B's end at 6.0 s looks available.
        // Audio Flush trims before 6.5 s, where B has no samples.
        session.clock.request_frame_step_seek(5.5, 6.5, 1);
        let pts = session.wait_pcm(2, 1, 440.0, 2);
        assert!(pts.into_iter().all(|pts| pts >= 6.5));
        let snapshot = session.selection.snapshot();
        assert_eq!(snapshot.applied.stream_index, 1);
        assert_eq!(snapshot.display_state(false), Display::Deferred);
        assert_eq!(snapshot.deferred_gen, Some(snapshot.desired.generation));
    }

    #[test]
    fn frame_step_into_late_track_applies_at_audio_trim_base() {
        use crate::video::audio_track_selection::AudioTrackSelectionDisplayState as Display;
        let session = SwitchSession::new_for("range-mkv.mkv", 1);
        session.request(3, 3.0);
        session.wait_display_state(Display::Deferred);
        session.wait_pcm(1, 1, 440.0, 1);

        // C starts at 4.0 s. The demux seek start is before it, but audio
        // begins at the frame-step base inside the stream's available range.
        session.clock.request_frame_step_seek(3.5, 4.5, 1);
        let pts = session.wait_pcm(2, 3, 1320.0, 2);
        assert!(pts.into_iter().all(|pts| pts >= 4.5));
        let snapshot = session.selection.snapshot();
        assert_eq!(snapshot.applied, snapshot.desired);
        assert_eq!(snapshot.display_state(false), Display::Applied);
    }

    #[test]
    fn deferred_choice_survives_failed_ordinary_seek_and_retries_in_range() {
        use crate::video::audio_track_selection::AudioTrackSelectionDisplayState as Display;
        let session = SwitchSession::new_for("range-mp4.mp4", 1);
        let (entered, release) = session.clock.gate_next_demux_packet_for_test();
        session.clock.request_seek(1.0);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut blocked = false;
        while std::time::Instant::now() < deadline {
            if entered.try_recv().is_ok() {
                blocked = true;
                break;
            }
            while session.handles.video_rx.try_recv().is_ok() {}
            while session.handles.audio_rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(blocked, "demux did not reach packet gate");
        // The gate is in the actual demux packet path, before its next seek
        // request. Publish both requests while demux is held there.
        assert_eq!(
            session.selection.request(2),
            AudioTrackRequestOutcome::Accepted
        );
        session.clock.request_seek(5.0); // choice's position
        session.clock.fail_next_demux_seek_for_test();
        session.clock.request_seek(11.0); // ordinary seek supersedes it
        release.send(()).unwrap();
        session.wait_display_state(Display::Deferred);
        assert!(session.selection.snapshot().last_failure.is_none());
        let serial = session.clock.current_seek_serial();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !session.clock.seek_was_interrupted(serial) && std::time::Instant::now() < deadline {
            while session.handles.video_rx.try_recv().is_ok() {}
            while session.handles.audio_rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(session.clock.seek_was_interrupted(serial));
        assert_eq!(
            session.selection.snapshot().display_state(false),
            Display::Deferred
        );
        session.clock.request_seek(5.0);
        session.wait_pcm(serial + 1, 2, 880.0, 2);
        session.wait_display_state(Display::Applied);
    }

    #[test]
    fn deferred_choice_applies_once_on_loop_seek_after_audio_clears_override() {
        use crate::video::audio_track_selection::AudioTrackSelectionDisplayState as Display;
        let session = SwitchSession::new_for("range-mp4.mp4", 1);
        session.request(2, 11.0);
        session.wait_display_state(Display::Deferred);
        let choice = session.selection.snapshot().desired;
        // Simulate the loop target being published before its video frame and
        // audio output clearing the override first.
        session.clock.request_seek(5.0);
        let loop_serial = session.clock.current_seek_serial();
        session.clock.clear_seek_target_override(loop_serial);
        session.wait_pcm(loop_serial, 2, 880.0, 2);
        session.wait_display_state(Display::Applied);
        assert_eq!(session.selection.snapshot().applied, choice);
        session.clock.request_seek(5.0);
        session.wait_pcm(loop_serial + 1, 2, 880.0, 1);
        assert_eq!(session.selection.snapshot().applied, choice);
    }

    #[test]
    fn deferred_choice_becomes_switching_then_failure_on_in_range_attempt() {
        use crate::video::audio_track_selection::AudioTrackSelectionDisplayState as Display;
        let session = SwitchSession::new_for("range-mp4.mp4", 1);
        session.request(2, 11.0);
        session.wait_display_state(Display::Deferred);
        session.clock.fail_next_audio_setup_for_test();
        session.clock.request_seek(5.0);
        session.wait_failure(AudioTrackSwitchFailureReason::SetupFailed);
        let snapshot = session.selection.snapshot();
        assert_eq!(snapshot.deferred_gen, None);
        assert_eq!(
            snapshot.display_state(false),
            Display::Failed(AudioTrackSwitchFailureReason::SetupFailed)
        );
        assert_eq!(snapshot.applied.stream_index, 1);
        session.clock.request_seek(5.25);
        session.wait_pcm(3, 1, 440.0, 1);
        assert_eq!(session.selection.snapshot().applied.stream_index, 1);
        session.request(2, 5.0);
        session.wait_pcm(4, 2, 880.0, 1);
        session.wait_display_state(Display::Applied);
    }

    #[test]
    fn single_mp4_lists_and_opens_its_only_audio_track() {
        let info = open_fixture_info("single.mp4");
        assert_eq!(info.audio_tracks.len(), 1);
        let track = &info.audio_tracks[0];
        assert_eq!(track.stream_index, 1);
        assert_eq!(track.ordinal, 1);
        assert_eq!(track.language, None);
        assert_eq!(track.title, None);
        assert_eq!(track.codec, "aac");
        assert_eq!(track.channels, Some(1));
        assert_eq!(track.sample_rate, Some(48_000));
        assert!(track.disposition_default);
        assert_eq!(info.default_audio_stream_index, Some(1));
        assert_eq!(info.opened_audio_stream_index, Some(1));
        assert!(info.has_audio);
    }

    #[test]
    fn multi_timebase_mp4_name_tags_are_not_inferred_as_titles() {
        let input = ffmpeg_the_third::format::input(&fixture_path("multi-timebase.mp4")).unwrap();
        let tracks = enumerate_audio_tracks(&input);
        assert_eq!(tracks.len(), 3);
        assert_eq!(tracks[0].language.as_deref(), Some("jpn"));
        assert_eq!(tracks[1].language.as_deref(), Some("eng"));
        assert!(tracks.iter().all(|track| track.title.is_none()));
    }

    #[test]
    fn unavailable_decoder_keeps_audio_ordinal_gap() {
        let input = ffmpeg_the_third::format::input(&fixture_path("multi.mkv")).unwrap();
        let tracks = enumerate_audio_tracks_with_decoder(&input, |id| id.name() != "aac");
        assert_eq!(tracks.len(), 2);
        assert_eq!((tracks[0].stream_index, tracks[0].ordinal), (2, 2));
        assert_eq!((tracks[1].stream_index, tracks[1].ordinal), (3, 3));
    }

    #[test]
    fn failed_open_preserves_default_but_not_opened_audio_index() {
        let cancel = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.fail_next_audio_setup_for_test();
        let (event_tx, _event_rx) = bounded(64);
        let handles = spawn_headless(
            "single.mp4",
            Arc::clone(&clock),
            Arc::clone(&cancel),
            Arc::new(AtomicU8::new(state_code::LOADING)),
            event_tx,
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(info.default_audio_stream_index, Some(1));
        assert_eq!(info.opened_audio_stream_index, None);
        assert!(!info.has_audio);
        assert!(handles.audio_track_selection_rx.try_recv().is_err());
        cancel.store(true, Ordering::Release);
    }

    #[test]
    fn track_switch_pcm_has_only_new_frequency_and_preserves_clock_controls() {
        let session = SwitchSession::new();
        session.clock.set_playback_speed(1.25);
        session.clock.set_volume(0.6);
        session.clock.set_muted(true);
        session.request(1, 2.0);
        let first = session.wait_pcm(1, 1, 440.0, 12);
        assert!(first[0] >= 1.97 && first[0] < 2.2, "PTS={}", first[0]);
        assert_eq!(session.selection.snapshot().applied.stream_index, 1);
        assert!((session.clock.now_secs() - 2.0).abs() < 0.5);

        session.request(3, 3.0);
        let second = session.wait_pcm(2, 3, 1320.0, 12);
        assert!(second[0] >= 2.97 && second[0] < 3.2, "PTS={}", second[0]);
        assert_eq!(session.selection.snapshot().applied.stream_index, 3);
        assert!((session.clock.now_secs() - 3.0).abs() < 0.5);
        assert!((session.clock.playback_speed() - 1.25).abs() < 1e-9);
        assert!((session.clock.volume() - 0.6).abs() < 1e-9);
        assert!(session.clock.is_muted());

        session.request(2, 4.0);
        let third = session.wait_pcm(3, 2, 880.0, 12);
        assert!(third[0] >= 3.97 && third[0] < 4.2, "PTS={}", third[0]);
        assert_eq!(session.selection.snapshot().applied.stream_index, 2);
    }

    #[test]
    fn paused_switch_decodes_new_track_and_returns_to_paused() {
        use crate::video::engine::actor::TransportCommand;
        let mut session = SwitchSession::new();
        session.actor.apply_command(TransportCommand::Pause);
        assert_eq!(session.actor.published_state_code(), state_code::PAUSED);
        assert_eq!(
            session.selection.request(1),
            AudioTrackRequestOutcome::Accepted
        );
        session.actor.handle_seek_request(2.0);
        session.actor.apply_command(TransportCommand::Pause);
        let pts = session.wait_pcm(1, 1, 440.0, 5)[0];
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let completed_pts = loop {
            assert!(std::time::Instant::now() < deadline);
            match session.event_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(EngineEvent::Decoder(DecoderEvent::SeekCompleted {
                    epoch: 1,
                    actual_pts,
                })) => break actual_pts,
                Ok(_) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(error) => panic!("event lane disconnected: {error}"),
            }
        };
        session
            .actor
            .handle_decoder_event(DecoderEvent::SeekCompleted {
                epoch: 1,
                actual_pts: completed_pts,
            });
        session.actor.handle_audio_event(AudioEvent::BufferReady {
            epoch: 1,
            pts,
            wall_now: std::time::Instant::now(),
        });
        session
            .actor
            .handle_decoder_event(DecoderEvent::FirstFrameReady { epoch: 1, pts });
        assert_eq!(session.actor.published_state_code(), state_code::PAUSED);
        assert!(!session.clock.is_playing());
        assert_eq!(session.selection.snapshot().applied.stream_index, 1);
    }

    #[test]
    fn most_recent_choice_wins_and_later_seek_kinds_keep_its_stream() {
        let session = SwitchSession::new();
        assert_eq!(
            session.selection.request(1),
            AudioTrackRequestOutcome::Accepted
        );
        assert_eq!(
            session.selection.request(2),
            AudioTrackRequestOutcome::Accepted
        );
        assert_eq!(
            session.selection.request(3),
            AudioTrackRequestOutcome::Accepted
        );
        session.clock.request_seek(2.0);
        session.wait_pcm(1, 3, 1320.0, 8);
        let snapshot = session.selection.snapshot();
        assert_eq!(snapshot.desired.generation, 3);
        assert_eq!(snapshot.applied, snapshot.desired);

        session.clock.request_seek(3.0);
        session.wait_pcm(2, 3, 1320.0, 5);
        session.clock.request_frame_step_seek(3.5, 3.5, 1);
        session.wait_pcm(3, 3, 1320.0, 5);
        session.clock.request_seek(0.0); // loop head uses the ordinary seek path
        session.wait_pcm(4, 3, 1320.0, 5);
    }

    #[test]
    fn ordinary_seek_overwriting_switch_seek_still_applies_desired_track() {
        let session = SwitchSession::new();
        assert_eq!(
            session.selection.request(1),
            AudioTrackRequestOutcome::Accepted
        );
        session.clock.request_seek(2.0);
        session.clock.request_seek(3.0);
        let pts = session.wait_pcm(2, 1, 440.0, 5);
        assert!(pts[0] >= 2.97 && pts[0] < 3.2);
        assert_eq!(session.selection.snapshot().applied.stream_index, 1);
    }

    #[test]
    fn failed_setup_is_not_retried_by_ordinary_seek_but_reselect_retries() {
        let session = SwitchSession::new();
        session.clock.fail_next_audio_setup_for_test();
        session.request(1, 2.0);
        session.wait_failure(AudioTrackSwitchFailureReason::SetupFailed);
        assert_eq!(session.selection.snapshot().applied.stream_index, 2);
        session.clock.request_seek(3.0);
        session.wait_pcm(2, 2, 880.0, 5);
        assert_eq!(session.selection.snapshot().applied.stream_index, 2);
        session.request(1, 4.0);
        session.wait_pcm(3, 1, 440.0, 5);
        assert_eq!(session.selection.snapshot().applied.stream_index, 1);
    }

    #[test]
    fn failed_seek_keeps_old_track_and_failure_generation() {
        let session = SwitchSession::new();
        session.clock.fail_next_demux_seek_for_test();
        session.request(1, 2.0);
        session.wait_failure(AudioTrackSwitchFailureReason::SeekFailed);
        assert_eq!(session.selection.snapshot().applied.stream_index, 2);
        session.clock.request_seek(2.5);
        session.wait_pcm(2, 2, 880.0, 5);
        assert_eq!(session.selection.snapshot().applied.stream_index, 2);
    }

    #[test]
    fn failed_audio_flush_detaches_lane_and_records_worker_gone() {
        let session = SwitchSession::new();
        session.clock.fail_next_audio_flush_for_test();
        session.request(1, 2.0);
        session.wait_failure(AudioTrackSwitchFailureReason::WorkerGone);
        assert!(session.clock.audio_lane_lost());
        assert_eq!(session.selection.snapshot().applied.stream_index, 2);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut inactive = false;
        while std::time::Instant::now() < deadline {
            if let Ok(EngineEvent::Audio(AudioEvent::AudioInactive)) =
                session.event_rx.recv_timeout(Duration::from_millis(100))
            {
                inactive = true;
                break;
            }
        }
        assert!(inactive);
        session.clock.request_seek(3.0);
        wait_video_frame(&session.handles.video_rx, 2, 2.99);
    }

    #[test]
    fn exited_audio_worker_rejects_pending_switch_and_keeps_video_seek_alive() {
        let cancel = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (packet_sent, release) = clock.gate_after_audio_packet_for_test();
        let (frame_ready, release_audio) = clock.gate_before_audio_output_for_test();
        let (event_tx, _event_rx) = bounded(64);
        let handles = spawn_headless(
            "multi.mkv",
            Arc::clone(&clock),
            Arc::clone(&cancel),
            Arc::new(AtomicU8::new(state_code::LOADING)),
            event_tx,
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(info.opened_audio_stream_index, Some(2));
        let selection = handles
            .audio_track_selection_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        packet_sent.recv_timeout(Duration::from_secs(10)).unwrap();
        frame_ready.recv_timeout(Duration::from_secs(10)).unwrap();
        // Demux cannot send another packet; make this frame observe the closed output.
        drop(handles.audio_rx);
        release_audio.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !clock.audio_worker_exited() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(clock.audio_worker_exited());
        assert_eq!(selection.request(1), AudioTrackRequestOutcome::Accepted);
        clock.request_seek(2.0);
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !clock.audio_lane_lost() && std::time::Instant::now() < deadline {
            while handles.video_rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(clock.audio_lane_lost());
        let snapshot = selection.snapshot();
        assert_eq!(snapshot.applied.stream_index, 2);
        assert_eq!(
            snapshot.last_failure.unwrap().reason,
            AudioTrackSwitchFailureReason::WorkerGone
        );
        assert_eq!(selection.request(3), AudioTrackRequestOutcome::Rejected);
        wait_video_frame(&handles.video_rx, 1, 1.99);
        cancel.store(true, Ordering::Release);
    }

    /// Run separately with `--ignored --exact` to keep the global perf logger
    /// isolated from the parallel full library suite.
    #[test]
    #[ignore]
    fn measure_audio_setup_for_all_three_fixture_tracks() {
        let log = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/audio-track-setup-perf.jsonl");
        crate::perf::init_with_path(true, None, Some(log.clone()));
        let session = SwitchSession::new();
        for (serial, stream_index, hz, target) in
            [(1, 1, 440.0, 1.0), (2, 3, 1320.0, 2.0), (3, 2, 880.0, 3.0)]
        {
            session.request(stream_index, target);
            session.wait_pcm(serial, stream_index, hz, 5);
        }
        crate::perf::flush();
        let lines = std::fs::read_to_string(log).unwrap();
        let mut measured = std::collections::BTreeMap::new();
        for line in lines.lines() {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            if value["cat"] == "audio" && value["kind"] == "audio_setup_build" {
                measured.insert(
                    value["stream_index"].as_u64().unwrap(),
                    value["ms"].as_f64().unwrap(),
                );
            }
        }
        assert_eq!(measured.len(), 3);
        for (stream_index, ms) in measured {
            println!("AudioSetup stream={stream_index} ms={ms:.3}");
        }
    }

    #[test]
    fn silent_mp4_has_no_audio_tracks_or_opened_audio() {
        let info = open_fixture_info("silent.mp4");
        assert!(info.audio_tracks.is_empty());
        assert_eq!(info.default_audio_stream_index, None);
        assert_eq!(info.opened_audio_stream_index, None);
        assert!(!info.has_audio);
    }

    #[test]
    fn audio_only_decoder_seek_delivers_new_serial_pcm() {
        let cancel = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (event_tx, _event_rx) = bounded(64);
        let handles = spawn(
            fixture_path("audio-only.flac"),
            Arc::clone(&clock),
            Arc::clone(&cancel),
            48_000,
            false,
            crate::settings::VideoDeinterlaceMode::Off,
            #[cfg(windows)]
            None,
            Arc::new(AtomicU8::new(state_code::LOADING)),
            EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default())),
            Arc::new(AtomicU64::new(0)),
            Arc::new(super::VideoDynamicState::default()),
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(!info.has_video);
        assert!(info.has_audio);
        clock.request_seek(2.0);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut first_post_seek = None;
        while std::time::Instant::now() < deadline {
            let frame = match handles.audio_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(frame) => frame,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    panic!("audio decoder disconnected during seek")
                }
            };
            if frame.seek_serial == 1 {
                first_post_seek = Some(frame);
                break;
            }
        }
        let frame = first_post_seek.expect("audio-only seek did not yield post-seek PCM");
        assert!(frame.pts_secs >= 1.99, "unexpected PTS: {}", frame.pts_secs);
        assert!(!frame.samples.is_empty());
        cancel.store(true, Ordering::Release);
        drop(handles);
    }

    #[test]
    fn audio_loss_retries_inactive_on_full_lane_then_seek_returns_to_playing() {
        let cancel = Arc::new(AtomicBool::new(false));
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, Arc::clone(&seek_serial)));
        let mut actor = EngineActor::new(OpenOptions::default(), seek_serial, Arc::clone(&clock));
        actor.begin_loading();
        let (event_tx, event_rx) = bounded(1);
        let handles = spawn_headless(
            "single.mp4",
            Arc::clone(&clock),
            Arc::clone(&cancel),
            actor.published_state_handle(),
            event_tx.clone(),
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(info.has_video && info.has_audio);
        start_actor_playing(&mut actor, &info, &handles);
        event_tx
            .try_send(EngineEvent::Decoder(DecoderEvent::FirstFrameReady {
                epoch: 0,
                pts: 0.0,
            }))
            .unwrap();
        drop(handles.audio_rx);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !clock.audio_lane_lost() && std::time::Instant::now() < deadline {
            while handles.video_rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(clock.audio_lane_lost(), "demux did not detach audio lane");
        assert!(matches!(
            event_rx.recv().unwrap(),
            EngineEvent::Decoder(DecoderEvent::FirstFrameReady { epoch: 0, .. })
        ));
        let inactive = event_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(matches!(
            inactive,
            EngineEvent::Audio(AudioEvent::AudioInactive)
        ));
        actor.handle_audio_event(AudioEvent::AudioInactive);
        assert!(!actor.readiness_snapshot().audio_required);
        assert_eq!(actor.published_state_code(), state_code::PLAYING);

        actor.handle_seek_request(2.0);
        assert_eq!(actor.published_state_code(), state_code::SEEKING);
        let completed = event_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let EngineEvent::Decoder(DecoderEvent::SeekCompleted {
            epoch: 1,
            actual_pts,
        }) = completed
        else {
            panic!("expected actual seek completion");
        };
        actor.handle_decoder_event(DecoderEvent::SeekCompleted {
            epoch: 1,
            actual_pts,
        });
        assert_eq!(actor.published_state_code(), state_code::BUFFERING);
        let frame = wait_video_frame(&handles.video_rx, 1, 1.99);
        actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
            epoch: 1,
            pts: frame.pts_secs,
        });
        assert_eq!(actor.published_state_code(), state_code::PLAYING);
        cancel.store(true, Ordering::Release);
    }

    #[test]
    fn audio_output_loss_with_short_audio_seeks_after_video_reaches_tail() {
        let cancel = Arc::new(AtomicBool::new(false));
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, Arc::clone(&seek_serial)));
        let mut actor = EngineActor::new(OpenOptions::default(), seek_serial, Arc::clone(&clock));
        actor.begin_loading();
        let (event_tx, event_rx) = bounded(64);
        let handles = spawn_headless(
            "short-audio.mp4",
            Arc::clone(&clock),
            Arc::clone(&cancel),
            actor.published_state_handle(),
            event_tx,
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        start_actor_playing(&mut actor, &info, &handles);
        drop(handles.audio_rx);
        assert!(matches!(
            event_rx.recv_timeout(Duration::from_secs(10)).unwrap(),
            EngineEvent::Audio(AudioEvent::AudioInactive)
        ));
        actor.handle_audio_event(AudioEvent::AudioInactive);
        wait_video_frame(&handles.video_rx, 0, 4.5);
        actor.handle_seek_request(0.5);
        let completed = event_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let EngineEvent::Decoder(DecoderEvent::SeekCompleted {
            epoch: 1,
            actual_pts,
        }) = completed
        else {
            panic!("expected seek completion after short audio");
        };
        actor.handle_decoder_event(DecoderEvent::SeekCompleted {
            epoch: 1,
            actual_pts,
        });
        let frame = wait_video_frame(&handles.video_rx, 1, 0.49);
        actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
            epoch: 1,
            pts: frame.pts_secs,
        });
        assert_eq!(actor.published_state_code(), state_code::PLAYING);
        cancel.store(true, Ordering::Release);
    }

    #[test]
    fn short_head_audio_1377_decoder_pump_actor_ready_before_demux_eof() {
        use crate::video::audio::ShortHeadAudioPumpForTest;
        use std::time::Instant;

        let cancel = Arc::new(AtomicBool::new(false));
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, Arc::clone(&seek_serial)));
        let mut actor = EngineActor::new(OpenOptions::default(), seek_serial, Arc::clone(&clock));
        actor.begin_loading();

        std::thread::scope(|scope| {
            // Cancel before the scope joins even if setup or an assertion fails.
            struct CancelOnDrop(Arc<AtomicBool>);
            impl Drop for CancelOnDrop {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Release);
                }
            }
            let stop = CancelOnDrop(Arc::clone(&cancel));

            // Match spawn_with_initial_audio_track's channel capacities, but own
            // the demux JoinHandle here. run_decoder joins its two decode lanes.
            let (video_tx, video_rx) = bounded::<super::VideoFrame>(8);
            let (audio_tx, audio_rx) = bounded::<super::AudioFrame>(32);
            let (info_tx, info_rx) = bounded(1);
            let (selection_tx, _selection_rx) = bounded(1);
            let (_video_tap, video_tap_producer) = super::video_tap_channel();
            let (event_tx, event_rx) = bounded(64);
            let events = EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default()));
            let decoder_clock = Arc::clone(&clock);
            let decoder_cancel = Arc::clone(&cancel);
            let decoder_state = actor.published_state_handle();
            let decoder_events = events.clone();
            let decoder = scope.spawn(move || {
                super::run_decoder(
                    fixture_path("head-audio.mkv"),
                    decoder_clock,
                    decoder_cancel,
                    48_000,
                    false,
                    Arc::new(crate::video::DeinterlaceControl::new(
                        crate::settings::VideoDeinterlaceMode::Off,
                    )),
                    #[cfg(windows)]
                    None,
                    decoder_state,
                    decoder_events,
                    video_tx,
                    video_tap_producer,
                    audio_tx,
                    info_tx,
                    selection_tx,
                    Arc::new(AtomicU64::new(0)),
                    Arc::new(super::VideoDynamicState::default()),
                    crate::video::avio_progress::PreparingProgress::new(),
                    None,
                );
            });
            let pump = ShortHeadAudioPumpForTest::start(
                audio_rx,
                Arc::clone(&clock),
                Arc::clone(&cancel),
                actor.published_state_handle(),
                events,
            );

            let info = info_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            assert!(info.has_audio && info.has_video);
            assert!((info.duration_secs - 60.0).abs() < 0.01);
            actor.handle_decoder_event(DecoderEvent::InfoReceived {
                epoch: 0,
                duration_secs: info.duration_secs,
                has_audio: info.has_audio,
                has_video: info.has_video,
            });
            assert!(actor.readiness_snapshot().audio_required);

            // Simulate presenting the first frame. Keep the receiver connected
            // but never consume a second frame or any audio output.
            let first = video_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("first video frame");
            assert_eq!(first.seek_serial, 0);
            assert!(first.pts_secs.abs() < 0.001);
            actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
                epoch: 0,
                pts: first.pts_secs,
            });
            assert_eq!(actor.published_state_code(), state_code::BUFFERING);

            let event = event_rx
                .recv_timeout(Duration::from_secs(3))
                .expect("real pump must publish BufferReady for the short head before demux EOF");
            let ready = match event {
                EngineEvent::Audio(ready @ AudioEvent::BufferReady { epoch: 0, .. }) => ready,
                other => panic!("expected real pump BufferReady, got {other:?}"),
            };
            assert!(!clock.is_demux_exhausted());
            actor.handle_audio_event(ready);
            assert_eq!(actor.published_state_code(), state_code::PLAYING);
            assert!(!clock.is_demux_exhausted());

            // 1,800 video packets are much more than the 32-packet lane and
            // eight decoded-frame slots. With only the first frame consumed,
            // verify the lane actually fills and EOF stays withheld over time.
            let assert_before_eof = || {
                assert!(
                    !clock.is_demux_exhausted(),
                    "demux reached EOF despite video backpressure"
                );
                assert!(!clock.decode_failed());
                assert!(!clock.audio_worker_exited());
                assert!(!clock.audio_decoded_eos(0));
                assert!(!clock.audio_tail_complete());
            };
            let fill_deadline = Instant::now() + Duration::from_secs(3);
            while !video_rx.is_full() {
                assert_before_eof();
                assert!(
                    Instant::now() < fill_deadline,
                    "test did not fill the decoded-video queue"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            let deadline = Instant::now() + Duration::from_millis(600);
            loop {
                assert_before_eof();
                assert!(video_rx.is_full());
                if Instant::now() >= deadline {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }

            drop(stop);
            pump.finish();
            decoder.join().unwrap();
        });
    }

    fn assert_audio_only_loss_fails_actor(seek_before_closure: bool, full_event_lane: bool) {
        let cancel = Arc::new(AtomicBool::new(false));
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, Arc::clone(&seek_serial)));
        let mut actor = EngineActor::new(OpenOptions::default(), seek_serial, Arc::clone(&clock));
        actor.begin_loading();
        let (packet_sent, release) = clock.gate_after_audio_packet_for_test();
        let (frame_ready, release_audio) = clock.gate_before_audio_output_for_test();
        let (event_tx, event_rx) = bounded(if full_event_lane { 1 } else { 64 });
        let handles = spawn_headless(
            "audio-only.flac",
            Arc::clone(&clock),
            Arc::clone(&cancel),
            actor.published_state_handle(),
            event_tx.clone(),
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(!info.has_video && info.has_audio);
        actor.handle_decoder_event(DecoderEvent::InfoReceived {
            epoch: 0,
            duration_secs: info.duration_secs,
            has_audio: true,
            has_video: false,
        });
        assert_eq!(actor.published_state_code(), state_code::BUFFERING);
        let selection = handles
            .audio_track_selection_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        packet_sent.recv_timeout(Duration::from_secs(10)).unwrap();
        frame_ready.recv_timeout(Duration::from_secs(10)).unwrap();
        // Close before the first PCM send, even if the worker ran ahead of this test.
        drop(handles.audio_rx);
        release_audio.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !clock.audio_worker_exited() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(clock.audio_worker_exited());
        assert_eq!(selection.request(1), AudioTrackRequestOutcome::Accepted);
        let pending = selection.snapshot().desired;
        if seek_before_closure {
            actor.handle_seek_request(0.5);
            assert_eq!(actor.published_state_code(), state_code::SEEKING);
        }
        if full_event_lane {
            event_tx
                .try_send(EngineEvent::Decoder(DecoderEvent::FirstFrameReady {
                    epoch: 0,
                    pts: 0.0,
                }))
                .unwrap();
        }
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !clock.audio_lane_lost() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(clock.audio_lane_lost());
        if !seek_before_closure {
            // Demux has closed the selection and may have exited before the UI
            // publishes the seek accepted above.
            actor.handle_seek_request(0.5);
            assert_eq!(actor.published_state_code(), state_code::SEEKING);
        }
        if full_event_lane {
            // The terminal notification must hold demux alive until there is
            // room; the one-shot AudioInactive retry would be lost at exit.
            assert!(matches!(
                handles.info_rx.recv_timeout(Duration::from_millis(50)),
                Err(crossbeam_channel::RecvTimeoutError::Timeout)
            ));
        }
        let mut failed = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            let event = match event_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(event) => event,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    panic!("engine event lane disconnected before decoder Failed")
                }
            };
            match event {
                EngineEvent::Decoder(event @ DecoderEvent::AudioLaneFailed { .. }) => {
                    actor.handle_decoder_event(event);
                    failed = true;
                    break;
                }
                EngineEvent::Decoder(event) => actor.handle_decoder_event(event),
                EngineEvent::Audio(AudioEvent::AudioInactive) => {
                    panic!("audio-only loss must send decoder Failed, not AudioInactive")
                }
                EngineEvent::Audio(event) => actor.handle_audio_event(event),
            }
        }
        assert!(failed, "audio-only terminal decoder event was lost");
        assert_eq!(actor.published_state_code(), state_code::IDLE);
        assert!(matches!(
            handles.info_rx.recv_timeout(Duration::from_secs(10)),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected)
        ));
        assert_eq!(selection.snapshot().applied.stream_index, 0);
        assert_eq!(
            selection.snapshot().last_failure,
            Some(
                crate::video::audio_track_selection::AudioTrackSwitchFailure {
                    choice: pending,
                    reason: AudioTrackSwitchFailureReason::WorkerGone,
                }
            )
        );
        assert_eq!(selection.request(0), AudioTrackRequestOutcome::Rejected);
        assert!(!cancel.load(Ordering::Acquire));
        cancel.store(true, Ordering::Release);
    }

    #[test]
    fn audio_only_selection_then_closure_then_seek_reaches_failed() {
        assert_audio_only_loss_fails_actor(false, false);
    }

    #[test]
    fn audio_only_selection_then_seek_then_closure_reaches_failed() {
        assert_audio_only_loss_fails_actor(true, false);
    }

    #[test]
    fn audio_only_failed_event_waits_for_full_engine_lane() {
        assert_audio_only_loss_fails_actor(false, true);
    }

    #[test]
    fn audio_only_terminal_send_stops_waiting_when_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (event_tx, _event_rx) = bounded(1);
        event_tx
            .try_send(EngineEvent::Decoder(DecoderEvent::FirstFrameReady {
                epoch: 0,
                pts: 0.0,
            }))
            .unwrap();
        let sender = EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default()));
        let worker_cancel = Arc::clone(&cancel);
        let (started_tx, started_rx) = bounded(0);
        let (done_tx, done_rx) = bounded(1);
        let worker = std::thread::spawn(move || {
            started_tx.send(()).unwrap();
            super::send_audio_only_lane_failed(
                crate::video::engine::state::AudioLaneFailure::Decode,
                &worker_cancel,
                &sender,
            );
            done_tx.send(()).unwrap();
        });
        started_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(matches!(
            done_rx.recv_timeout(Duration::from_millis(50)),
            Err(crossbeam_channel::RecvTimeoutError::Timeout)
        ));
        cancel.store(true, Ordering::Release);
        done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn failed_seek_flush_packet_and_seek_completed_retry_use_real_demux() {
        let cancel = Arc::new(AtomicBool::new(false));
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        let (entered, release) = clock.gate_next_demux_packet_for_test();
        let (event_tx, event_rx) = bounded(1);
        let handles = spawn_headless(
            "audio-only.flac",
            Arc::clone(&clock),
            Arc::clone(&cancel),
            Arc::new(AtomicU8::new(state_code::LOADING)),
            event_tx.clone(),
        );
        handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        entered.recv_timeout(Duration::from_secs(10)).unwrap();
        let (packet_sent, resume_demux) = clock.gate_after_audio_packet_for_test();
        event_tx
            .try_send(EngineEvent::Decoder(DecoderEvent::SeekCompleted {
                epoch: 0,
                actual_pts: 0.0,
            }))
            .unwrap();
        clock.fail_next_demux_seek_for_test();
        clock.request_seek(2.0);
        release.send(()).unwrap();
        packet_sent.recv_timeout(Duration::from_secs(10)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let frame = loop {
            assert!(
                std::time::Instant::now() < deadline,
                "new-serial PCM missing after failed seek"
            );
            let frame = match handles.audio_rx.recv_timeout(Duration::from_millis(250)) {
                Ok(frame) => frame,
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    panic!("audio decoder disconnected after failed seek")
                }
            };
            if frame.seek_serial == 1 {
                break frame;
            }
        };
        assert!(
            frame.pts_secs < 1.0,
            "failed seek moved demux: {}",
            frame.pts_secs
        );
        assert_eq!(frame.seek_target_secs, None);
        assert!(matches!(
            event_rx.recv().unwrap(),
            EngineEvent::Decoder(DecoderEvent::SeekCompleted { epoch: 0, .. })
        ));
        resume_demux.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let retried = loop {
            assert!(
                std::time::Instant::now() < deadline,
                "SeekCompleted was not retried"
            );
            while handles.audio_rx.try_recv().is_ok() {}
            match event_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(EngineEvent::Decoder(DecoderEvent::SeekCompleted { epoch: 1, .. })) => {
                    break true;
                }
                Ok(_) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break false,
            }
        };
        assert!(retried);
        cancel.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod demux_serial_tests {
    use super::{
        AudioControlMsg, AudioDecodeInput, AudioPacketMsg, DemuxSerial, SeekFlushResult,
        VideoControlMsg, VideoDecodeInput, VideoPacketMsg, audio_packet_msg, packet_matches_seek,
        recv_audio_decode_input, recv_video_decode_input_with_timeout, video_packet_msg,
    };
    use crate::video::clock::AvClock;
    use crossbeam_channel::bounded;
    use ffmpeg_the_third::media::Type as MediaType;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64};
    use std::time::Duration;

    fn clock() -> AvClock {
        AvClock::new(1.0, Arc::new(AtomicU64::new(0)))
    }

    fn audio_flush(serial: u64, trim: Option<f64>) -> AudioControlMsg {
        AudioControlMsg::Flush {
            serial,
            seek_target_secs: trim,
            trim_before_secs: trim,
            replace_setup: None,
        }
    }

    #[test]
    fn eos_packet_queued_before_prioritized_seek_flush_remains_stale() {
        let clock = clock();
        let (pkt_tx, pkt_rx) = bounded(1);
        let (ctl_tx, ctl_rx) = bounded(1);
        let demux_serial = DemuxSerial(0);
        pkt_tx
            .send(AudioPacketMsg::Eof {
                serial: demux_serial.packet_serial(&clock),
            })
            .unwrap();
        clock.request_seek(1.0);
        ctl_tx.send(audio_flush(1, Some(1.0))).unwrap();
        let mut held = None;
        let input = recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut held).unwrap();
        let AudioDecodeInput::Control(AudioControlMsg::Flush {
            serial: decoder_serial,
            ..
        }) = input
        else {
            panic!("control must have priority")
        };
        let input = recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut held).unwrap();
        let AudioDecodeInput::Packet(AudioPacketMsg::Eof { serial }) = input else {
            panic!("queued EOS")
        };
        assert!(!packet_matches_seek(serial, decoder_serial, &clock));
        clock.note_audio_decoded_eos(serial);
        assert!(!clock.audio_decoded_eos(1));
    }

    // The hook runs after the packet branch of select has won. This places
    // Flush in the control queue at exactly the receiver-visible race point,
    // even though a real demux sends Flush before the packet.
    #[test]
    fn stem_1406_decode_recv_rechecks_flush_before_new_eof_and_packet() {
        let clock = clock();
        clock.request_seek(1.0);
        for eof in [true, false] {
            let (pkt_tx, pkt_rx) = bounded(1);
            let (ctl_tx, ctl_rx) = bounded(1);
            let mut held = None;
            let packet = if eof {
                AudioPacketMsg::Eof { serial: 1 }
            } else {
                AudioPacketMsg::Packet {
                    serial: 1,
                    packet: ffmpeg_the_third::Packet::empty(),
                }
            };
            pkt_tx.send(packet).unwrap();
            let input = super::recv_audio_decode_input_inner(
                &ctl_rx,
                &pkt_rx,
                &crossbeam_channel::never(),
                &mut held,
                || ctl_tx.send(audio_flush(1, Some(1.0))).unwrap(),
            );
            let Some(AudioDecodeInput::Control(AudioControlMsg::Flush {
                serial: decoder_serial,
                ..
            })) = input
            else {
                panic!("Flush must precede the selected packet");
            };
            assert_eq!(decoder_serial, 1);
            assert!(held.is_some());
            let input = recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut held);
            let serial = match (eof, input) {
                (true, Some(AudioDecodeInput::Packet(AudioPacketMsg::Eof { serial })))
                | (false, Some(AudioDecodeInput::Packet(AudioPacketMsg::Packet { serial, .. }))) => {
                    serial
                }
                _ => panic!("selected packet must be returned exactly once"),
            };
            assert_eq!(serial, 1);
            assert!(packet_matches_seek(serial, decoder_serial, &clock));
            assert!(held.is_none());
            assert!(pkt_rx.is_empty());
        }
    }

    #[test]
    fn stem_1406_decode_recv_next_flush_precedes_held_packet() {
        let clock = clock();
        clock.request_seek(1.0);
        let (pkt_tx, pkt_rx) = bounded(1);
        let (ctl_tx, ctl_rx) = bounded(1);
        let mut held = None;
        pkt_tx.send(AudioPacketMsg::Eof { serial: 1 }).unwrap();
        assert!(matches!(
            super::recv_audio_decode_input_inner(
                &ctl_rx,
                &pkt_rx,
                &crossbeam_channel::never(),
                &mut held,
                || ctl_tx.send(audio_flush(1, Some(1.0))).unwrap(),
            ),
            Some(AudioDecodeInput::Control(AudioControlMsg::Flush {
                serial: 1,
                ..
            }))
        ));
        clock.request_seek(2.0);
        ctl_tx.send(audio_flush(2, Some(2.0))).unwrap();
        assert!(matches!(
            recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut held),
            Some(AudioDecodeInput::Control(AudioControlMsg::Flush {
                serial: 2,
                ..
            }))
        ));
        assert!(held.is_some());
        assert!(matches!(
            recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut held),
            Some(AudioDecodeInput::Packet(AudioPacketMsg::Eof { serial: 1 }))
        ));
        assert!(!packet_matches_seek(1, 2, &clock));
        assert!(held.is_none());
    }

    #[test]
    fn stem_1406_decode_recv_held_precedes_channel_disconnect() {
        for disconnect_control in [false, true] {
            let (pkt_tx, pkt_rx) = bounded(1);
            let (ctl_tx, ctl_rx) = bounded(1);
            let mut held = None;
            pkt_tx.send(AudioPacketMsg::Eof { serial: 1 }).unwrap();
            assert!(matches!(
                super::recv_audio_decode_input_inner(
                    &ctl_rx,
                    &pkt_rx,
                    &crossbeam_channel::never(),
                    &mut held,
                    || ctl_tx.send(audio_flush(1, Some(1.0))).unwrap(),
                ),
                Some(AudioDecodeInput::Control(AudioControlMsg::Flush {
                    serial: 1,
                    ..
                }))
            ));
            // Exercise either disconnected lane, while the other remains open.
            let mut pkt_tx = Some(pkt_tx);
            let mut ctl_tx = Some(ctl_tx);
            if disconnect_control {
                drop(ctl_tx.take());
            } else {
                drop(pkt_tx.take());
            }
            assert!(matches!(
                recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut held),
                Some(AudioDecodeInput::Packet(AudioPacketMsg::Eof { serial: 1 }))
            ));
            assert!(held.is_none());
            assert!(recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut held).is_none());
        }
    }

    #[test]
    fn stem_1406_decode_recv_lane_end_precedes_held_and_control() {
        let (_pkt_tx, pkt_rx) = bounded(1);
        let (ctl_tx, ctl_rx) = bounded(1);
        let (end_tx, end_rx) = bounded::<()>(1);
        let mut held = Some(AudioPacketMsg::Eof { serial: 1 });
        ctl_tx.send(audio_flush(2, Some(2.0))).unwrap();
        // The actual output request signals lane end by disconnecting.
        drop(end_tx);
        let result =
            super::recv_audio_decode_input_inner(&ctl_rx, &pkt_rx, &end_rx, &mut held, || {
                panic!("lane has ended")
            });
        assert!(result.is_none());
        assert!(held.is_some());
        assert!(matches!(
            ctl_rx.try_recv(),
            Ok(AudioControlMsg::Flush { serial: 2, .. })
        ));
    }

    #[test]
    fn packet_read_between_live_serial_and_seek_publication_stays_stale() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tracks/multi.mkv");
        let mut input = ffmpeg_the_third::format::input(&path).unwrap();
        let clock = clock();
        let cancel = AtomicBool::new(false);
        let mut demux_serial = DemuxSerial(0);
        let (video_pkt_tx, video_pkt_rx) = bounded(1);
        let (audio_pkt_tx, audio_pkt_rx) = bounded(1);
        let (video_ctl_tx, video_ctl_rx) = bounded(1);
        let (audio_ctl_tx, audio_ctl_rx) = bounded(1);

        // The hook fixes the actual interleaving: the live serial is 1, the
        // request is still unpublished, and demux reads old-position packets.
        clock.request_seek_before_publish_for_test(2.0, || {
            assert_eq!(clock.current_seek_serial(), 1);
            assert!(!clock.peek_seek_request_pending());
            let mut saw_video = false;
            let mut saw_audio = false;
            for item in input.packets() {
                let (stream, packet) = item.unwrap();
                match stream.parameters().medium() {
                    MediaType::Video if !saw_video => {
                        video_pkt_tx
                            .send(video_packet_msg(packet, &demux_serial, &clock))
                            .unwrap();
                        saw_video = true;
                    }
                    MediaType::Audio if !saw_audio => {
                        audio_pkt_tx
                            .send(audio_packet_msg(packet, &demux_serial, &clock))
                            .unwrap();
                        saw_audio = true;
                    }
                    _ => {}
                }
                if saw_video && saw_audio {
                    break;
                }
            }
            assert!(saw_video && saw_audio);
        });
        let req = clock.take_seek_request().unwrap();
        assert_eq!(req.serial, 1);
        assert_eq!(
            demux_serial.send_seek_flushes(
                req.serial,
                Some((
                    &video_ctl_tx,
                    VideoControlMsg::Flush {
                        serial: req.serial,
                        trim_before_secs: Some(2.0),
                        frame_step: None,
                    },
                )),
                Some((&audio_ctl_tx, audio_flush(req.serial, Some(2.0)))),
                &cancel,
                false,
                (
                    &clock,
                    &std::sync::atomic::AtomicU8::new(
                        crate::video::engine::actor::state_code::PAUSED
                    )
                ),
            ),
            SeekFlushResult::Accepted
        );

        assert!(matches!(
            recv_video_decode_input_with_timeout(
                &video_ctl_rx,
                &video_pkt_rx,
                Duration::from_millis(100)
            )
            .unwrap()
            .unwrap(),
            VideoDecodeInput::Control(VideoControlMsg::Flush { serial: 1, .. })
        ));
        assert!(matches!(
            recv_audio_decode_input(&audio_ctl_rx, &audio_pkt_rx, &mut None).unwrap(),
            AudioDecodeInput::Control(AudioControlMsg::Flush { serial: 1, .. })
        ));
        let VideoPacketMsg::Packet {
            serial: video_serial,
            ..
        } = video_pkt_rx.recv().unwrap()
        else {
            panic!("expected video packet");
        };
        let AudioPacketMsg::Packet {
            serial: audio_serial,
            ..
        } = audio_pkt_rx.recv().unwrap()
        else {
            panic!("expected audio packet");
        };
        assert_eq!((video_serial, audio_serial), (0, 0));
        assert!(!packet_matches_seek(video_serial, 1, &clock));
        assert!(!packet_matches_seek(audio_serial, 1, &clock));
        assert_eq!(demux_serial.packet_serial(&clock), 1);
    }

    #[test]
    fn audio_only_seek_advances_after_audio_flush() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/audio-tracks/audio-only.flac");
        let mut input = ffmpeg_the_third::format::input(&path).unwrap();
        assert!(input.streams().best(MediaType::Video).is_none());
        assert!(input.streams().best(MediaType::Audio).is_some());
        let clock = clock();
        let cancel = AtomicBool::new(false);
        let mut demux_serial = DemuxSerial(0);
        let (audio_ctl_tx, audio_ctl_rx) = bounded(2);

        clock.request_seek(2.0);
        let req = clock.take_seek_request().unwrap();
        input.seek(2_000_000, 2_000_000..).unwrap();
        assert_eq!(
            demux_serial.send_seek_flushes(
                req.serial,
                None,
                Some((&audio_ctl_tx, audio_flush(req.serial, Some(2.0)))),
                &cancel,
                false,
                (
                    &clock,
                    &std::sync::atomic::AtomicU8::new(
                        crate::video::engine::actor::state_code::PAUSED
                    )
                ),
            ),
            SeekFlushResult::Accepted
        );
        assert_eq!(demux_serial.packet_serial(&clock), 1);
        assert!(matches!(
            audio_ctl_rx.recv().unwrap(),
            AudioControlMsg::Flush { serial: 1, .. }
        ));
        let (stream, _) = input.packets().next().unwrap().unwrap();
        assert_eq!(stream.parameters().medium(), MediaType::Audio);
        assert!(packet_matches_seek(
            demux_serial.packet_serial(&clock),
            1,
            &clock
        ));
    }

    #[test]
    fn audio_flush_disconnect_keeps_video_seek_and_advances_serial() {
        let clock = clock();
        let cancel = AtomicBool::new(false);
        let mut demux_serial = DemuxSerial(0);
        let (video_ctl_tx, video_ctl_rx) = bounded(1);
        let (audio_ctl_tx, audio_ctl_rx) = bounded(1);
        drop(audio_ctl_rx);
        clock.request_seek(1.0);
        let req = clock.take_seek_request().unwrap();
        assert_eq!(
            demux_serial.send_seek_flushes(
                req.serial,
                Some((
                    &video_ctl_tx,
                    VideoControlMsg::Flush {
                        serial: req.serial,
                        trim_before_secs: Some(1.0),
                        frame_step: None,
                    },
                )),
                Some((&audio_ctl_tx, audio_flush(req.serial, Some(1.0)))),
                &cancel,
                false,
                (
                    &clock,
                    &std::sync::atomic::AtomicU8::new(
                        crate::video::engine::actor::state_code::PAUSED
                    )
                ),
            ),
            SeekFlushResult::AudioLost
        );
        assert!(matches!(
            video_ctl_rx.recv().unwrap(),
            VideoControlMsg::Flush { serial: 1, .. }
        ));
        assert_eq!(demux_serial.packet_serial(&clock), 1);
    }

    #[test]
    fn audio_only_flush_disconnect_reports_lane_loss_but_cancel_still_terminates() {
        let clock = clock();
        let (audio_ctl_tx, audio_ctl_rx) = bounded(1);
        drop(audio_ctl_rx);
        let mut serial = DemuxSerial(0);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            serial.send_seek_flushes(
                1,
                None,
                Some((&audio_ctl_tx, audio_flush(1, Some(1.0)))),
                &cancel,
                false,
                (
                    &clock,
                    &std::sync::atomic::AtomicU8::new(
                        crate::video::engine::actor::state_code::PAUSED
                    )
                ),
            ),
            SeekFlushResult::AudioLost
        );
        assert_eq!(serial.packet_serial(&clock), 0);

        let (video_ctl_tx, video_ctl_rx) = bounded(1);
        cancel.store(true, std::sync::atomic::Ordering::Release);
        assert_eq!(
            serial.send_seek_flushes(
                1,
                Some((
                    &video_ctl_tx,
                    VideoControlMsg::Flush {
                        serial: 1,
                        trim_before_secs: Some(1.0),
                        frame_step: None,
                    },
                )),
                Some((&audio_ctl_tx, audio_flush(1, Some(1.0)))),
                &cancel,
                false,
                (
                    &clock,
                    &std::sync::atomic::AtomicU8::new(
                        crate::video::engine::actor::state_code::PAUSED
                    )
                ),
            ),
            SeekFlushResult::Terminated
        );
        assert!(video_ctl_rx.is_empty());
        assert_eq!(serial.packet_serial(&clock), 0);
    }
}

#[cfg(test)]
mod deinterlace_fixture_tests {
    use super::*;
    use crate::settings::VideoDeinterlaceMode;
    use crate::video::engine::actor::state_code;
    use crate::video::{EngineEventSender, VideoUiWake};
    use std::sync::atomic::AtomicU64;
    use std::time::Duration;

    struct CancelOnDrop(Arc<AtomicBool>);
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    fn start(
        step: Option<(f64, i32)>,
        mode: VideoDeinterlaceMode,
    ) -> (DecodeHandles, Arc<AvClock>, Arc<AtomicU8>, CancelOnDrop) {
        ffmpeg_the_third::init().unwrap();
        let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
        clock.set_playing(true);
        // Keep this noninteractive decoder test independent of wall-clock pacing.
        clock.set_audio_pts_jump(3.0, 1.0);
        if let Some((base, direction)) = step {
            clock.set_playing(false);
            clock.request_frame_step_seek(0.0, base, direction);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, _rx) = bounded(64);
        let engine_state = Arc::new(AtomicU8::new(if step.is_some() {
            state_code::PAUSED
        } else {
            state_code::PLAYING
        }));
        let handles = spawn(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("testdata/video-deinterlace/interlaced-six.mkv"),
            Arc::clone(&clock),
            Arc::clone(&cancel),
            48_000,
            false,
            mode,
            #[cfg(windows)]
            None,
            Arc::clone(&engine_state),
            EngineEventSender::new(tx, Arc::new(VideoUiWake::default())),
            Arc::new(AtomicU64::new(0)),
            Arc::new(VideoDynamicState::default()),
        );
        let info = handles
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert!(info.has_video);
        assert!(!info.has_audio);
        assert!(info.dynamic.interlace_detected.load(Ordering::Acquire));
        (handles, clock, engine_state, CancelOnDrop(cancel))
    }

    #[test]
    fn auto_bwdif_mixed_frame_flags_keep_graph_history_pts_and_frame_step() {
        use ffmpeg::util::frame::video::Video;
        use ffmpeg_the_third as ffmpeg;
        ffmpeg::init().unwrap();
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/video-deinterlace/interlaced-six.mkv");
        let mut input = ffmpeg::format::input(&path).unwrap();
        let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
        let stream_index = stream.index();
        let tb = stream.time_base();
        let mut decoder = ffmpeg::codec::context::Context::from_parameters(stream.parameters())
            .unwrap()
            .decoder()
            .video()
            .unwrap();
        let mut frames = Vec::new();
        fn collect(decoder: &mut ffmpeg::decoder::Video, frames: &mut Vec<Video>) {
            loop {
                let mut frame = Video::empty();
                if decoder.receive_frame(&mut frame).is_err() {
                    break;
                }
                frames.push(frame);
            }
        }
        for packet in input.packets() {
            let (stream, packet) = packet.unwrap();
            if stream.index() == stream_index {
                decoder.send_packet(&packet).unwrap();
                collect(&mut decoder, &mut frames);
            }
        }
        decoder.send_eof().unwrap();
        collect(&mut decoder, &mut frames);
        assert_eq!(frames.len(), 6);
        for stream_interlaced in [true, false] {
            let mut filter: Option<BwdifFilter> = None;
            let mut outputs = Vec::new();
            let mut graph_creations = 0;
            for (index, source) in frames.iter().enumerate() {
                let mut frame = source.clone();
                let interlaced = index % 2 == 0;
                // Set both the compatibility fields read by ffmpeg-the-third and
                // the modern AVFrame flags consumed by libavfilter.
                unsafe {
                    let raw = &mut *frame.as_mut_ptr();
                    raw.interlaced_frame = i32::from(interlaced);
                    raw.top_field_first = i32::from(interlaced);
                    raw.flags &= !(ffmpeg::ffi::AV_FRAME_FLAG_INTERLACED as i32
                        | ffmpeg::ffi::AV_FRAME_FLAG_TOP_FIELD_FIRST as i32);
                    if interlaced {
                        raw.flags |= ffmpeg::ffi::AV_FRAME_FLAG_INTERLACED as i32
                            | ffmpeg::ffi::AV_FRAME_FLAG_TOP_FIELD_FIRST as i32;
                    }
                }
                assert_eq!(frame.is_interlaced(), interlaced);
                // This is the production admission rule: once started, even a
                // progressive input supplies the filter's temporal lookahead.
                assert!(
                    filter.is_some()
                        || should_try_deinterlace(
                            VideoDeinterlaceMode::Auto,
                            frame.is_interlaced(),
                            stream_interlaced,
                            false,
                        )
                );
                let key = bwdif_filter_key(&frame, tb.numerator(), tb.denominator());
                let force_all =
                    bwdif_force_all_frames(VideoDeinterlaceMode::Auto, stream_interlaced);
                if let Some(graph) = filter.as_ref() {
                    assert!(
                        graph.matches(key, force_all),
                        "mixed frame flags discarded temporal history"
                    );
                } else {
                    filter = Some(BwdifFilter::new(key, force_all).unwrap());
                    graph_creations += 1;
                }
                outputs.extend(filter.as_mut().unwrap().filter_one(&frame).unwrap());
            }
            let filter = filter.as_mut().unwrap();
            filter.flush().unwrap();
            while let Some(frame) = filter.receive().unwrap() {
                outputs.push(frame);
            }
            assert_eq!(graph_creations, 1);
            assert_eq!(outputs.len(), 6, "mixed flags lost a temporal output");
            let mut forward = FrameStepDecodeState::new(FrameStepDecodeSpec {
                base_secs: 0.2,
                direction: 1,
            });
            let mut backward = FrameStepDecodeState::new(FrameStepDecodeSpec {
                base_secs: 0.6,
                direction: -1,
            });
            let mut selected_forward = None;
            let mut selected_backward = None;
            for (index, frame) in outputs.iter().enumerate() {
                let pts_secs = video_frame_timestamp(frame).unwrap() as f64 * tb.numerator() as f64
                    / tb.denominator() as f64;
                assert!((pts_secs - index as f64 * 0.2).abs() < 0.001);
                if selected_forward.is_none() {
                    if let FrameStepSelection::Selected(pts, _) =
                        forward.select(&mut frame.clone(), pts_secs)
                    {
                        selected_forward = Some(pts);
                    }
                }
                if selected_backward.is_none() {
                    if let FrameStepSelection::Selected(pts, _) =
                        backward.select(&mut frame.clone(), pts_secs)
                    {
                        selected_backward = Some(pts);
                    }
                }
            }
            assert!((selected_forward.unwrap() - 0.4).abs() < 0.001);
            assert!((selected_backward.unwrap() - 0.4).abs() < 0.001);
        }
    }

    #[test]
    fn bwdif_real_decode_drains_codec_and_filter_last_frame() {
        let (handles, clock, _state, _cancel) = start(None, VideoDeinterlaceMode::On);
        for index in 0..6 {
            let frame = handles
                .video_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap_or_else(|error| panic!("missing real bwdif output {index}: {error}"));
            assert_eq!(frame.seek_serial, 0);
            assert!(
                (frame.pts_secs - index as f64 * 0.2).abs() < 0.001,
                "frame {index} PTS {}",
                frame.pts_secs
            );
            assert!(matches!(frame.data, VideoFrameData::Cpu(_)));
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !clock.video_decoded_eos(0) {
            assert!(
                std::time::Instant::now() < deadline,
                "video EOF drain was not acknowledged"
            );
            match handles.video_rx.recv_timeout(Duration::from_millis(10)) {
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Ok(frame) => panic!(
                    "unexpected output after the six real frames: {}",
                    frame.pts_secs
                ),
                Err(error) => panic!("video output disconnected before drain ACK: {error}"),
            }
        }
        assert!(
            !clock.video_tail_complete(),
            "decoder cannot acknowledge output consumption"
        );
    }

    fn receive_step_sequence(
        handles: &DecodeHandles,
        clock: &AvClock,
        state: &AtomicU8,
        expected_index: usize,
    ) {
        let serial = clock.current_seek_serial();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        for index in expected_index..6 {
            let frame = handles
                .video_rx
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap_or_else(|error| panic!("missing frame {index}: {error}"));
            assert_eq!(frame.seek_serial, serial);
            assert!(
                (frame.pts_secs - index as f64 * 0.2).abs() < 0.001,
                "frame {index} PTS {}",
                frame.pts_secs
            );
            if index == expected_index {
                // First output bypasses pause park. Resume only after observing it.
                clock.clear_seek_target_override(serial);
                clock.set_playing(true);
                clock.set_paused_position(3.0);
                state.store(state_code::PLAYING, Ordering::Release);
            }
        }
        while !clock.video_decoded_eos(serial) {
            assert!(
                std::time::Instant::now() < deadline,
                "missing EOF acknowledgement"
            );
            match handles.video_rx.recv_timeout(Duration::from_millis(10)) {
                Ok(frame) => panic!("duplicate or extra frame: {}", frame.pts_secs),
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(error) => panic!("video output disconnected: {error}"),
            }
        }
        assert!(handles.video_rx.is_empty());
    }

    #[test]
    fn bwdif_real_decode_frame_step_uses_filtered_pts_and_reaches_last_frame() {
        for (base, direction, expected_index) in [
            (0.0, 1, 1),
            (0.2, 1, 2),
            (0.6, -1, 2),
            (0.8, 1, 5),
            (1.0, -1, 4),
            (0.0, -1, 0),
        ] {
            let (handles, clock, state, _cancel) =
                start(Some((base, direction)), VideoDeinterlaceMode::On);
            receive_step_sequence(&handles, &clock, &state, expected_index);
        }
    }

    #[test]
    fn unfiltered_real_decode_frame_step_retains_crossing_and_following_frames() {
        for (base, direction, expected_index) in
            [(0.2, 1, 2), (0.6, -1, 2), (1.0, -1, 4), (0.0, -1, 0)]
        {
            let (handles, clock, state, _cancel) =
                start(Some((base, direction)), VideoDeinterlaceMode::Off);
            receive_step_sequence(&handles, &clock, &state, expected_index);
        }
    }

    #[test]
    fn frame_step_real_decode_following_frame_does_not_survive_new_seek() {
        for mode in [VideoDeinterlaceMode::On, VideoDeinterlaceMode::Off] {
            for next in ["precise", "step", "loop"] {
                let (handles, clock, state, _cancel) = start(Some((0.6, -1)), mode);
                let selected = handles
                    .video_rx
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap();
                let old_serial = clock.current_seek_serial();
                assert_eq!(selected.seek_serial, old_serial);
                assert!((selected.pts_secs - 0.4).abs() < 0.001);
                clock.clear_seek_target_override(old_serial);
                // The crossing frame is either about to park or already parked.
                // The next generation must retire it before any more output.
                let expected_index = match next {
                    "step" => {
                        clock.request_frame_step_seek(0.0, 0.4, 1);
                        3
                    }
                    "precise" => {
                        clock.request_seek(0.8);
                        4
                    }
                    _ => {
                        // A-B loop return uses the same precise request with a new serial.
                        clock.request_seek(0.0);
                        0
                    }
                };
                assert_eq!(clock.current_seek_serial(), old_serial + 1);
                receive_step_sequence(&handles, &clock, &state, expected_index);
            }
        }
    }
}

#[cfg(all(test, windows))]
mod gpu_tests {
    use super::*;
    use ffmpeg_the_third as ffmpeg;

    #[test]
    fn video_idle_1311_shared_hw_decoder_tracks_use_and_cpu_does_not() {
        crate::test_gpu_group::assert_gpu_test_group();
        ffmpeg::init().unwrap();
        let device = crate::video::gpu_renderer::GpuVideoDevice::new().expect("D3D11 video device");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/mpeg-keyframe-seek/control.mp4");
        let mut input = ffmpeg::format::input(&path).unwrap();
        let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
        let stream_index = stream.index();
        let params = clone_codec_parameters(&stream.parameters()).unwrap();
        let codec_id = params.id();
        assert_eq!(codec_id, ffmpeg::codec::Id::H264);
        assert_eq!(device.active_use_count_for_test(), 0);
        let mut hw = open_video_decoder_with_candidates(&params, codec_id, true, Some(&device))
            .expect("shared HW decoder");
        assert_eq!(device.active_use_count_for_test(), 1);
        assert!(hw.hw_device.as_ref().unwrap()._gpu_use.is_some());

        let mut frame = ffmpeg::util::frame::video::Video::empty();
        for packet in input.packets() {
            let (stream, packet) = packet.unwrap();
            if stream.index() != stream_index {
                continue;
            }
            hw.decoder.send_packet(&packet).unwrap();
            if hw.decoder.receive_frame(&mut frame).is_ok() {
                break;
            }
        }
        assert_eq!(frame.format(), ffmpeg::format::Pixel::D3D11);
        // The cache and the decoded frame keep separate references to the surfaces.
        let frames_ref = unsafe { (*frame.as_ptr()).hw_frames_ctx };
        assert!(!frames_ref.is_null());
        drop(hw);
        assert_eq!(device.active_use_count_for_test(), 0);
        let before = unsafe { ffmpeg::ffi::av_buffer_get_ref_count(frames_ref) };
        assert!(before > 1);
        assert!(device.consume_idle_release_for_test());
        let new_use = device.begin_use();
        device.release_unused(crate::video::gpu_renderer::ReleaseReason::Idle5Min);
        assert_eq!(
            unsafe { ffmpeg::ffi::av_buffer_get_ref_count(frames_ref) },
            before
        );
        drop(new_use);
        assert!(device.consume_idle_release_for_test());
        device.release_unused(crate::video::gpu_renderer::ReleaseReason::Idle5Min);
        assert_eq!(
            unsafe { ffmpeg::ffi::av_buffer_get_ref_count(frames_ref) },
            before - 1
        );
        drop(frame);

        let cpu = open_video_decoder_with_candidates(&params, codec_id, false, Some(&device))
            .expect("CPU decoder");
        assert!(cpu.hw_device.is_none());
        assert_eq!(device.active_use_count_for_test(), 0);
        drop(cpu);
        assert_eq!(device.active_use_count_for_test(), 0);
    }
}

#[cfg(test)]
mod decoder_candidate_tests {
    use super::{
        AudioControlMsg, AudioDecodeInput, AudioPacketMsg, BwdifFilterKey, DecoderChoice,
        FrameStepDecodeSpec, FrameStepDecodeState, FrameStepSelection, HwFormatProbeState,
        VideoControlMsg, VideoDecodeInput, VideoPacketMsg, bwdif_filter_key,
        bwdif_force_all_frames, candidate_allows_sw_decode, field_order_is_interlaced,
        is_recoverable_send_packet_invalid_data, normalize_audio_input_layout, normalize_sar,
        preferred_video_decoders, recv_audio_decode_input, recv_video_decode_input_with_timeout,
        select_frame_step_output, selected_video_rate,
        should_bypass_pacing_for_startup_first_frame,
        should_bypass_pause_park_for_post_seek_first_frame,
        should_retry_sw_after_hw_format_refusal, should_try_deinterlace,
    };
    use crate::settings::VideoDeinterlaceMode;
    use crossbeam_channel::bounded;
    use ffmpeg_the_third::ChannelLayout;
    use ffmpeg_the_third::FieldOrder;
    use ffmpeg_the_third::codec::Id;
    use ffmpeg_the_third::format::Pixel;
    use ffmpeg_the_third::util::frame::video::Video;

    #[test]
    fn deinterlace_mode_change_discards_history_and_retries_failed_filter() {
        use VideoDeinterlaceMode::{Auto, Off, On};
        for previous in [Auto, On, Off] {
            for current in [Auto, On, Off] {
                let mut observed = previous;
                let mut filter = Some(());
                let mut failed = true;
                let status = super::reconcile_deinterlace_mode(
                    &mut observed,
                    current,
                    &mut filter,
                    &mut failed,
                );
                if previous == current {
                    assert_eq!(status, None);
                    assert!(filter.is_some());
                    assert!(failed);
                } else {
                    assert_eq!(
                        status,
                        Some(if current == Off {
                            super::DEINT_STATUS_INACTIVE
                        } else {
                            super::DEINT_STATUS_PENDING
                        })
                    );
                    assert!(filter.is_none());
                    assert!(!failed);
                    assert_eq!(observed, current);
                    assert_eq!(
                        should_try_deinterlace(observed, false, false, failed),
                        current == On
                    );
                    assert_eq!(
                        should_try_deinterlace(observed, true, false, failed),
                        current != Off
                    );
                }
            }
        }
    }

    fn select_frame_step_pts(state: &mut FrameStepDecodeState, pts_secs: f64) -> Option<f64> {
        let mut frame = Video::empty();
        match state.select(&mut frame, pts_secs) {
            FrameStepSelection::Selected(pts, _) => Some(pts),
            FrameStepSelection::Skip => None,
        }
    }

    fn assert_pts_eq(actual: Option<f64>, expected: f64) {
        let actual = actual.expect("expected selected frame");
        assert!((actual - expected).abs() < 1.0e-9, "{actual} != {expected}");
    }

    #[test]
    fn frame_step_selects_next_frame_after_base() {
        let mut state = FrameStepDecodeState::new(FrameStepDecodeSpec {
            base_secs: 5.0,
            direction: 1,
        });
        assert!(select_frame_step_pts(&mut state, 4.97).is_none());
        assert!(select_frame_step_pts(&mut state, 5.0).is_none());
        assert_pts_eq(select_frame_step_pts(&mut state, 5.03), 5.03);
    }

    #[test]
    fn frame_step_forward_skips_epsilon_equivalent_frame() {
        let mut state = FrameStepDecodeState::new(FrameStepDecodeSpec {
            base_secs: 5.0,
            direction: 1,
        });
        assert!(select_frame_step_pts(&mut state, 5.0001).is_none());
        assert_pts_eq(select_frame_step_pts(&mut state, 5.03), 5.03);
    }

    #[test]
    fn frame_step_selects_previous_frame_when_crossing_base() {
        let mut state = FrameStepDecodeState::new(FrameStepDecodeSpec {
            base_secs: 5.0,
            direction: -1,
        });
        assert!(select_frame_step_pts(&mut state, 4.97).is_none());
        assert_pts_eq(select_frame_step_pts(&mut state, 5.03), 4.97);
    }

    #[test]
    fn frame_step_backward_at_start_selects_current_frame() {
        let mut state = FrameStepDecodeState::new(FrameStepDecodeSpec {
            base_secs: 0.0,
            direction: -1,
        });
        assert_pts_eq(select_frame_step_pts(&mut state, 0.0), 0.0);
    }

    #[test]
    fn frame_step_backward_moves_previous_frame_without_clone() {
        let mut state = FrameStepDecodeState::new(FrameStepDecodeSpec {
            base_secs: 5.0,
            direction: -1,
        });
        let mut previous = Video::empty();
        let previous_ptr = unsafe { previous.as_ptr() };
        assert!(matches!(
            state.select(&mut previous, 4.97),
            FrameStepSelection::Skip
        ));

        let mut crossing = Video::empty();
        let crossing_ptr = unsafe { crossing.as_ptr() };
        assert_ne!(previous_ptr, crossing_ptr);
        let FrameStepSelection::Selected(pts, Some(following)) = state.select(&mut crossing, 5.03)
        else {
            panic!("expected previous and crossing frame");
        };
        assert!((pts - 4.97).abs() < 1.0e-9);
        assert_eq!(unsafe { crossing.as_ptr() }, previous_ptr);
        assert_eq!(unsafe { following.as_ptr() }, crossing_ptr);
    }

    #[test]
    fn frame_step_output_handoff_retains_only_backward_crossing() {
        for (base, direction, input, expected) in [
            (5.0, 1, 5.03, 5.03),
            (0.0, -1, 0.0, 0.0),
            (5.0, -1, 5.03, 4.97),
        ] {
            let mut state = Some(FrameStepDecodeState::new(FrameStepDecodeSpec {
                base_secs: base,
                direction,
            }));
            let mut frame = Video::empty();
            let mut base_for_output = f64::NAN;
            if base == 5.0 && direction < 0 {
                assert!(matches!(
                    select_frame_step_output(&mut state, &mut frame, 4.97, &mut base_for_output),
                    FrameStepSelection::Skip
                ));
            }
            let crossing = unsafe { frame.as_ptr() };
            let FrameStepSelection::Selected(pts, following) =
                select_frame_step_output(&mut state, &mut frame, input, &mut base_for_output)
            else {
                panic!("expected selection");
            };
            assert_eq!(pts, expected);
            assert_eq!(base_for_output, base);
            assert!(state.is_none());
            if base == 5.0 && direction < 0 {
                assert_eq!(unsafe { following.unwrap().as_ptr() }, crossing);
            } else {
                assert!(following.is_none());
                assert_eq!(unsafe { frame.as_ptr() }, crossing);
            }
        }
    }

    #[test]
    fn frame_step_post_seek_first_frame_bypasses_pause_park() {
        assert!(should_bypass_pause_park_for_post_seek_first_frame(
            true, false
        ));
        assert!(!should_bypass_pause_park_for_post_seek_first_frame(
            true, true
        ));
        assert!(!should_bypass_pause_park_for_post_seek_first_frame(
            false, false
        ));
    }

    #[test]
    fn startup_first_frame_bypasses_pacing() {
        assert!(should_bypass_pacing_for_startup_first_frame(false));
        assert!(!should_bypass_pacing_for_startup_first_frame(true));
    }

    #[test]
    fn video_decode_recv_prioritizes_control_over_queued_packet() {
        let (pkt_tx, pkt_rx) = bounded::<VideoPacketMsg>(1);
        let (ctl_tx, ctl_rx) = bounded::<VideoControlMsg>(1);
        pkt_tx
            .send(VideoPacketMsg::Packet {
                serial: 0,
                packet: ffmpeg_the_third::Packet::empty(),
            })
            .unwrap();
        ctl_tx
            .send(VideoControlMsg::Flush {
                serial: 7,
                trim_before_secs: Some(7.0),
                frame_step: None,
            })
            .unwrap();

        match recv_video_decode_input_with_timeout(
            &ctl_rx,
            &pkt_rx,
            std::time::Duration::from_millis(100),
        )
        .unwrap()
        .unwrap()
        {
            VideoDecodeInput::Control(VideoControlMsg::Flush { serial, .. }) => {
                assert_eq!(serial, 7);
            }
            VideoDecodeInput::Packet(_) => panic!("packet was received before pending control"),
        }
    }

    #[test]
    fn audio_decode_recv_prioritizes_control_over_queued_packet() {
        let (pkt_tx, pkt_rx) = bounded::<AudioPacketMsg>(1);
        let (ctl_tx, ctl_rx) = bounded::<AudioControlMsg>(1);
        pkt_tx
            .send(AudioPacketMsg::Packet {
                serial: 0,
                packet: ffmpeg_the_third::Packet::empty(),
            })
            .unwrap();
        ctl_tx
            .send(AudioControlMsg::Flush {
                serial: 9,
                seek_target_secs: Some(9.0),
                trim_before_secs: Some(9.0),
                replace_setup: None,
            })
            .unwrap();

        match recv_audio_decode_input(&ctl_rx, &pkt_rx, &mut None).unwrap() {
            AudioDecodeInput::Control(AudioControlMsg::Flush { serial, .. }) => {
                assert_eq!(serial, 9);
            }
            AudioDecodeInput::Packet(_) => panic!("packet was received before pending control"),
        }
    }

    #[test]
    fn unspecified_mono_audio_layout_is_substituted_with_mono() {
        // 1ch 未指定レイアウト (古い WMV/WMA で頻出) を生で ResampleContext::get2 に
        // 渡すと ffmpeg-the-third 内の `mask().unwrap()` で panic する回帰防止。
        let (layout, substituted) = normalize_audio_input_layout(ChannelLayout::unspecified(1));
        assert!(substituted);
        assert!(layout.mask().is_some());
        assert_eq!(layout.mask(), ChannelLayout::MONO.mask());
        assert_eq!(layout.channels(), 1);
    }

    #[test]
    fn unspecified_two_channel_audio_layout_is_substituted_with_stereo() {
        let (layout, substituted) = normalize_audio_input_layout(ChannelLayout::unspecified(2));
        assert!(substituted);
        assert_eq!(layout.mask(), ChannelLayout::STEREO.mask());
    }

    #[test]
    fn specified_stereo_audio_layout_is_left_unchanged() {
        let (layout, substituted) = normalize_audio_input_layout(ChannelLayout::STEREO);
        assert!(!substituted);
        assert_eq!(layout.mask(), ChannelLayout::STEREO.mask());
    }

    #[test]
    fn unspecified_non_stereo_audio_layout_is_substituted_with_default_layout() {
        // 6ch 未指定も mask 付きの既定レイアウト (5.1) に差し替えられ、
        // get2 に渡しても panic しないこと。
        let (layout, substituted) = normalize_audio_input_layout(ChannelLayout::unspecified(6));
        assert!(substituted);
        assert!(layout.mask().is_some());
        assert_eq!(layout.channels(), 6);
    }

    #[test]
    fn h264_hevc_have_single_default_candidate_even_with_hw() {
        for id in [Id::H264, Id::HEVC] {
            let candidates = preferred_video_decoders(id, true);
            assert_eq!(candidates.len(), 1, "{id:?}");
            assert_eq!(candidates[0].choice, DecoderChoice::Default);
            assert!(candidates[0].allow_sw_decode, "{id:?}");
            assert!(
                !candidate_allows_sw_decode(candidates[0], true, true),
                "{id:?}"
            );
        }
    }

    #[test]
    fn h264_hevc_allow_sw_fallback_when_hw_not_requested() {
        for id in [Id::H264, Id::HEVC] {
            let candidates = preferred_video_decoders(id, false);
            assert_eq!(candidates.len(), 1, "{id:?}");
            assert_eq!(candidates[0].choice, DecoderChoice::Default);
            assert!(
                candidate_allows_sw_decode(candidates[0], false, false),
                "{id:?}"
            );
        }
    }

    #[test]
    fn hw_requested_allows_sw_when_no_d3d11va_candidate_exists() {
        let candidates = preferred_video_decoders(Id::MSMPEG4V2, true);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].choice, DecoderChoice::Default);
        assert!(candidates[0].allow_sw_decode);
        assert!(candidate_allows_sw_decode(candidates[0], true, false));
    }

    #[test]
    fn hw_format_refusal_retries_sw_only_before_first_frame() {
        let probe = HwFormatProbeState::default();
        assert!(!should_retry_sw_after_hw_format_refusal(
            true,
            false,
            false,
            Some(&probe)
        ));

        probe.record_d3d11_refused();
        assert!(should_retry_sw_after_hw_format_refusal(
            true,
            false,
            false,
            Some(&probe)
        ));
        assert!(!should_retry_sw_after_hw_format_refusal(
            true,
            true,
            false,
            Some(&probe)
        ));
        assert!(!should_retry_sw_after_hw_format_refusal(
            true,
            false,
            true,
            Some(&probe)
        ));
        assert!(!should_retry_sw_after_hw_format_refusal(
            false,
            false,
            false,
            Some(&probe)
        ));
    }

    #[test]
    fn hw_format_refusal_retries_even_after_prior_d3d11_offer_before_first_frame() {
        let probe = HwFormatProbeState::default();
        probe.record_d3d11_offered();
        probe.record_d3d11_refused();

        assert_eq!(probe.callback_count(), 2);
        assert_eq!(probe.d3d11_offered_count(), 1);
        assert_eq!(probe.d3d11_refused_count(), 1);
        assert!(should_retry_sw_after_hw_format_refusal(
            true,
            false,
            false,
            Some(&probe)
        ));
    }

    #[test]
    fn invalid_data_send_packet_is_recoverable_only_after_first_frame() {
        assert!(!is_recoverable_send_packet_invalid_data(
            &ffmpeg_the_third::Error::InvalidData,
            false
        ));
        assert!(is_recoverable_send_packet_invalid_data(
            &ffmpeg_the_third::Error::InvalidData,
            true
        ));
        assert!(!is_recoverable_send_packet_invalid_data(
            &ffmpeg_the_third::Error::External,
            true
        ));
        assert!(!is_recoverable_send_packet_invalid_data(
            &ffmpeg_the_third::Error::Other {
                errno: super::EAGAIN_ERRNO
            },
            true
        ));
    }

    #[test]
    fn normalize_sar_keeps_valid_values() {
        assert_eq!(normalize_sar(1, 1), (1, 1));
        assert_eq!(normalize_sar(97, 80), (97, 80));
        assert_eq!(normalize_sar(59, 54), (59, 54)); // PAL 4:3 anamorphic
        assert_eq!(normalize_sar(2, 1), (2, 1));
    }

    #[test]
    fn normalize_sar_falls_back_for_invalid_or_unspecified() {
        // FFmpeg の "未指定" sentinel
        assert_eq!(normalize_sar(0, 1), (1, 1));
        assert_eq!(normalize_sar(0, 0), (1, 1));
        assert_eq!(normalize_sar(1, 0), (1, 1));
        // 負値 (= 不正、defensive)
        assert_eq!(normalize_sar(-1, 1), (1, 1));
        assert_eq!(normalize_sar(1, -1), (1, 1));
        assert_eq!(normalize_sar(-97, -80), (1, 1));
    }

    #[test]
    fn av1_hw_prefers_native_then_default() {
        let candidates = preferred_video_decoders(Id::AV1, true);
        assert_eq!(candidates.len(), 2);
        assert_eq!(candidates[0].choice, DecoderChoice::ByName("av1"));
        assert!(!candidates[0].allow_sw_decode);
        assert_eq!(candidates[1].choice, DecoderChoice::Default);
        assert!(candidates[1].allow_sw_decode);
        assert!(!candidate_allows_sw_decode(candidates[0], true, false));
        assert!(!candidate_allows_sw_decode(candidates[1], true, true));
    }

    #[test]
    fn av1_without_hw_uses_default_only() {
        let candidates = preferred_video_decoders(Id::AV1, false);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].choice, DecoderChoice::Default);
        assert!(candidate_allows_sw_decode(candidates[0], false, false));
    }

    #[test]
    fn vp9_uses_default_only_even_with_hw() {
        let candidates = preferred_video_decoders(Id::VP9, true);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].choice, DecoderChoice::Default);
        assert!(!candidate_allows_sw_decode(candidates[0], true, true));
    }

    #[test]
    fn vp9_without_hw_uses_default_only_with_sw_allowed() {
        let candidates = preferred_video_decoders(Id::VP9, false);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].choice, DecoderChoice::Default);
        assert!(candidate_allows_sw_decode(candidates[0], false, false));
    }

    #[test]
    fn video_rate_falls_back_to_stream_rate_when_average_is_missing() {
        let rate = selected_video_rate(
            ffmpeg_the_third::Rational(0, 0),
            ffmpeg_the_third::Rational(24, 1),
        );
        assert_eq!(rate, Some((24, 1)));
    }

    #[test]
    fn field_order_marks_interlaced_streams() {
        for order in [
            FieldOrder::TT,
            FieldOrder::BB,
            FieldOrder::TB,
            FieldOrder::BT,
        ] {
            assert!(field_order_is_interlaced(order), "{order:?}");
        }
        assert!(!field_order_is_interlaced(FieldOrder::Progressive));
        assert!(!field_order_is_interlaced(FieldOrder::Unknown));
    }

    #[test]
    fn auto_deinterlace_uses_stream_field_order_hint() {
        assert!(should_try_deinterlace(
            VideoDeinterlaceMode::Auto,
            false,
            true,
            false
        ));
        assert!(bwdif_force_all_frames(VideoDeinterlaceMode::Auto, true));
    }

    #[test]
    fn auto_deinterlace_graph_policy_uses_only_the_stream_hint() {
        assert!(should_try_deinterlace(
            VideoDeinterlaceMode::Auto,
            true,
            false,
            false
        ));
        assert!(!bwdif_force_all_frames(VideoDeinterlaceMode::Auto, false));
    }

    #[test]
    fn off_and_failure_disable_deinterlace() {
        assert!(!should_try_deinterlace(
            VideoDeinterlaceMode::Off,
            true,
            true,
            false
        ));
        assert!(!should_try_deinterlace(
            VideoDeinterlaceMode::Auto,
            true,
            true,
            true
        ));
    }

    #[test]
    fn bwdif_filter_key_normalizes_missing_sar_and_time_base() {
        let mut frame = Video::empty();
        frame.set_format(Pixel::YUV420P);
        frame.set_width(720);
        frame.set_height(480);

        let key = bwdif_filter_key(&frame, 0, 0);
        assert_eq!(
            key,
            BwdifFilterKey {
                pix_fmt: Pixel::YUV420P,
                width: 720,
                height: 480,
                sar_num: 1,
                sar_den: 1,
                time_base_num: 1,
                time_base_den: 1,
            }
        );
    }

    #[test]
    fn bwdif_filter_reports_missing_filter() {
        let key = BwdifFilterKey {
            pix_fmt: Pixel::None,
            width: 0,
            height: 0,
            sar_num: 1,
            sar_den: 1,
            time_base_num: 1,
            time_base_den: 1,
        };
        let err = match super::BwdifFilter::new(key, false) {
            Ok(_) => panic!("invalid bwdif key unexpectedly created a filter graph"),
            Err(err) => err,
        };
        assert!(
            err.contains("buffer init") || err.contains("graph"),
            "unexpected error: {err}"
        );
    }

    // ── resample_output_buffer_samples の formula 単体テスト ──
    //
    // helper の純粋計算部分を ffmpeg を呼ばずにカバーする。formula を間違えると
    // ここで即 fail するので、formula 改修時の安全網として機能する。

    #[test]
    fn resample_buffer_size_upsample_32k_to_44p1k() {
        // ceil(1024 * 44100 / 32000) = ceil(1411.2) = 1412
        // + delay 0 + safety 32 = 1444
        let n = super::resample_output_buffer_samples(1024, 32_000, 44_100, 0, 32);
        assert_eq!(n, 1412 + 32);
    }

    #[test]
    fn resample_buffer_size_downsample_96k_to_44p1k() {
        // ceil(1024 * 44100 / 96000) = ceil(470.4) = 471
        // + delay 0 + safety 32 = 503
        let n = super::resample_output_buffer_samples(1024, 96_000, 44_100, 0, 32);
        assert_eq!(n, 471 + 32);
    }

    #[test]
    fn resample_buffer_size_same_rate_passthrough() {
        // ceil(1024 * 44100 / 44100) = 1024 (= in_samples)
        // + delay 0 + safety 32 = 1056
        let n = super::resample_output_buffer_samples(1024, 44_100, 44_100, 0, 32);
        assert_eq!(n, 1024 + 32);
    }

    #[test]
    fn resample_buffer_size_adds_delay_in_output_units_unchanged() {
        // ⚠️ Codex 指摘ケース。delay は出力サンプル単位なのでレート換算しない。
        //
        // downsample で delay=100 (output units) なら、buffer は ceil(1024 *
        // 44100/96000) + 100 + 32 = 471 + 100 + 32 = 603 必要。
        //
        // 旧 buggy formula は (1024 + 100) * 44100/96000 = 516.4 → 517 + 32 = 549
        // しか確保せず、delay 100 sample のうち 86 sample 分が swr に
        // 残ってしまう。本テストはこの過小見積もりを検知する。
        let with_delay = super::resample_output_buffer_samples(1024, 96_000, 44_100, 100, 32);
        let without_delay = super::resample_output_buffer_samples(1024, 96_000, 44_100, 0, 32);
        assert_eq!(with_delay, without_delay + 100);
    }

    /// emit_audio_frame の resample pre-allocation ロジックの回帰テスト
    /// (upsample 32kHz → 44.1kHz)。
    ///
    /// `ffmpeg-the-third 3.0.2` の `Context::run()` は output frame を
    /// `input.samples()` で確保するバグがある (input rate を使うべきではない)。
    /// emit_audio_frame では `resample_output_buffer_samples` で正しいサイズを
    /// pre-alloc して回避している。本テストはその振る舞いを固定する。
    ///
    /// 32kHz mono → 44.1kHz stereo の場合、1024 入力サンプル → 約 1411
    /// 出力サンプルが期待値。pre-alloc が外れると 1024 になり sync ズレが
    /// 再発するので即座に検知できる。
    #[test]
    fn resample_run_with_preallocated_output_returns_full_output_samples_upsample() {
        use ffmpeg::ChannelLayout;
        use ffmpeg::ChannelLayoutMask;
        use ffmpeg::format::sample::{Sample, Type as SampleType};
        use ffmpeg::software::resampling::Context as ResampleContext;
        use ffmpeg::util::frame::audio::Audio;
        use ffmpeg_the_third as ffmpeg;

        ffmpeg::init().expect("ffmpeg init");

        const IN_RATE: u32 = 32_000;
        const OUT_RATE: u32 = 44_100;
        const IN_SAMPLES: usize = 1024;
        // 標準 FFmpeg 期待値 (av_rescale_rnd の AV_ROUND_UP):
        //   ceil(1024 * 44100 / 32000) = ceil(1411.2) = 1412
        // ただし polyphase filter の warm-up により初回 call は数十サンプル
        // 少なめに返る (~1390)。下限はバグ値 (1024) と明確に区別できる程度に
        // 広く取り、回帰検知だけ確実にする。
        const EXPECTED_OUT_LO: usize = 1300;
        const EXPECTED_OUT_HI: usize = 1420;

        let mut resampler = ResampleContext::get2(
            Sample::F32(SampleType::Packed),
            ChannelLayout::MONO,
            IN_RATE,
            Sample::F32(SampleType::Packed),
            ChannelLayout::STEREO,
            OUT_RATE,
        )
        .expect("resampler init");

        let mut input = Audio::empty();
        unsafe {
            input.alloc(
                Sample::F32(SampleType::Packed),
                IN_SAMPLES,
                ChannelLayoutMask::FRONT_CENTER,
            );
            input.set_rate(IN_RATE);
        }

        let delay_out_samples = resampler
            .delay()
            .map(|d| d.output.max(0) as u64)
            .unwrap_or(0);
        let out_samples = super::resample_output_buffer_samples(
            input.samples() as u64,
            IN_RATE,
            OUT_RATE,
            delay_out_samples,
            32,
        );

        let mut output = Audio::empty();
        unsafe {
            output.alloc(
                Sample::F32(SampleType::Packed),
                out_samples,
                ChannelLayoutMask::STEREO,
            );
            output.set_rate(OUT_RATE);
        }

        resampler.run(&input, &mut output).expect("resampler.run");

        let actual = output.samples();
        assert!(
            (EXPECTED_OUT_LO..=EXPECTED_OUT_HI).contains(&actual),
            "expected output samples ~1411 (got {actual}); pre-alloc may be broken (would yield {IN_SAMPLES})"
        );
        // バグ検知: もし output.samples() == input.samples() なら
        // pre-alloc 経路が外れて Context::run() の自前 alloc に
        // fallback している = sync ズレ再発。
        assert_ne!(
            actual, IN_SAMPLES,
            "output samples == input samples — Context::run() の buggy auto-alloc が発動している"
        );
    }

    /// P3-3 回帰: `FastDownmixToStereo` は setup 時の channels/format を前提に raw
    /// pointer を読むので、途中で channel 数が減ったフレームを渡すと OOB read
    /// (native crash) になる。修正後は read 前に channel/format を検証し、不一致なら
    /// None を返して安全な resampler 経路へ落とすこと。
    #[test]
    fn fast_downmix_returns_none_on_frame_channel_mismatch() {
        use ffmpeg::ChannelLayoutMask;
        use ffmpeg::format::sample::{Sample, Type as SampleType};
        use ffmpeg::util::frame::audio::Audio;
        use ffmpeg_the_third as ffmpeg;

        ffmpeg::init().expect("ffmpeg init");

        // 5.1 (6ch) packed F32, 48k→48k で fast path を構築。
        let layout6 = ffmpeg::ChannelLayout::default_for_channels(6);
        let downmix = super::FastDownmixToStereo::new(
            Sample::F32(SampleType::Packed),
            &layout6,
            48_000,
            48_000,
        )
        .expect("fast downmix should init for 6ch packed F32 at equal rates");

        // 途中で 2ch (STEREO) に変わったフレーム。setup は 6ch 前提なので
        // mix_packed の i*6 stride は 2ch buffer を OOB read してしまう。
        let mut stereo_frame = Audio::empty();
        unsafe {
            stereo_frame.alloc(
                Sample::F32(SampleType::Packed),
                256,
                ChannelLayoutMask::STEREO,
            );
            stereo_frame.set_rate(48_000);
        }
        assert_eq!(stereo_frame.ch_layout().channels() as usize, 2);
        assert!(
            downmix.run(&stereo_frame).is_none(),
            "channel-count mismatch must fall back to None, not OOB-read"
        );
    }

    /// downsample (96kHz → 44.1kHz) で複数 iteration 回しても sync drift が
    /// 発生しないことを検証する。Codex 指摘ケース: `Delay::output` を出力単位
    /// として正しく扱わずレート換算してしまうと、downsample で delay 分が
    /// 過小見積もりとなり swr 内部に残留して累積する。
    ///
    /// 8 iteration 回した時点での **累積出力サンプル数** が理論値に近いことを
    /// 確認する。バグ formula なら毎回 sample が delay buffer に取り残されて
    /// 累積出力が不足する。
    #[test]
    fn resample_run_downsample_no_cumulative_drift() {
        use ffmpeg::ChannelLayout;
        use ffmpeg::ChannelLayoutMask;
        use ffmpeg::format::sample::{Sample, Type as SampleType};
        use ffmpeg::software::resampling::Context as ResampleContext;
        use ffmpeg::util::frame::audio::Audio;
        use ffmpeg_the_third as ffmpeg;

        ffmpeg::init().expect("ffmpeg init");

        const IN_RATE: u32 = 96_000;
        const OUT_RATE: u32 = 44_100;
        const IN_SAMPLES: usize = 1024;
        const ITERATIONS: usize = 8;
        // 8 frame 分の累積入力 8192 sample を 44.1kHz に変換すると
        //   ceil(8192 * 44100 / 96000) ≈ 3763 sample
        // polyphase filter の delay があるので実出力はやや少なめになるが、
        // バグ式 (delay にレート換算をかける誤り) なら毎回 ~14 sample ずつ
        // 取り残されて累計で 100 sample 以上の drift が発生する。
        const EXPECTED_TOTAL_LO: usize = 3500;
        const EXPECTED_TOTAL_HI: usize = 3800;

        let mut resampler = ResampleContext::get2(
            Sample::F32(SampleType::Packed),
            ChannelLayout::MONO,
            IN_RATE,
            Sample::F32(SampleType::Packed),
            ChannelLayout::STEREO,
            OUT_RATE,
        )
        .expect("resampler init");

        let mut total_out: usize = 0;
        for _ in 0..ITERATIONS {
            let mut input = Audio::empty();
            unsafe {
                input.alloc(
                    Sample::F32(SampleType::Packed),
                    IN_SAMPLES,
                    ChannelLayoutMask::FRONT_CENTER,
                );
                input.set_rate(IN_RATE);
            }

            let delay_out_samples = resampler
                .delay()
                .map(|d| d.output.max(0) as u64)
                .unwrap_or(0);
            let out_samples = super::resample_output_buffer_samples(
                input.samples() as u64,
                IN_RATE,
                OUT_RATE,
                delay_out_samples,
                32,
            );

            let mut output = Audio::empty();
            unsafe {
                output.alloc(
                    Sample::F32(SampleType::Packed),
                    out_samples,
                    ChannelLayoutMask::STEREO,
                );
                output.set_rate(OUT_RATE);
            }

            resampler.run(&input, &mut output).expect("resampler.run");
            total_out += output.samples();
        }

        assert!(
            (EXPECTED_TOTAL_LO..=EXPECTED_TOTAL_HI).contains(&total_out),
            "downsample drift detected: cumulative output {total_out} samples after {ITERATIONS} \
             iterations (expected {EXPECTED_TOTAL_LO}..{EXPECTED_TOTAL_HI}). \
             buggy formula 過小見積もりで delay 残留が発生していないか確認すること"
        );
    }
}

#[cfg(test)]
#[path = "nonref_skip_decoder_tests.rs"]
mod nonref_skip_decoder_tests;

#[cfg(test)]
mod frame_step_unresolved_tests {
    use super::*;
    use crate::video::engine::{EngineEvent, state::DecoderEvent};
    use crate::video::{EngineEventSender, VideoUiWake};
    use std::sync::atomic::AtomicU64;
    use std::time::Duration;

    #[test]
    fn frame_step_output_failure_preserves_clock_and_delivers_base_when_lane_full() {
        for reason in [
            "video_tx_full_cpu",
            "gpu_resource_pressure",
            "av_frame_copy_props",
        ] {
            let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
            clock.set_paused_position(7.0);
            clock.request_frame_step_seek(0.0, 10.0, -1);
            let serial = clock.current_seek_serial();
            // The selected picture's PTS differs from base. The decode state may
            // be dropped before output fails; only its copied base is delivered.
            let mut step = FrameStepDecodeState {
                base_secs: 10.0,
                direction: -1,
                previous: None,
            };
            let mut frame = ffmpeg_the_third::util::frame::video::Video::empty();
            assert!(matches!(
                step.select(&mut frame, 8.0),
                FrameStepSelection::Skip
            ));
            let FrameStepSelection::Selected(8.0, Some(following)) = step.select(&mut frame, 10.0)
            else {
                panic!("expected crossing frame");
            };
            let base = step.base_secs;
            drop(step);
            let (tx, rx) = bounded(1);
            tx.send(EngineEvent::Decoder(DecoderEvent::FirstFrameReady {
                epoch: 0,
                pts: 0.0,
            }))
            .unwrap();
            let sender = EngineEventSender::new(tx, Arc::new(VideoUiWake::default()));
            let worker_clock = Arc::clone(&clock);
            let (done_tx, done_rx) = bounded(1);
            let worker = std::thread::spawn(move || {
                let mut discard = None;
                finish_unresolved_frame_step(
                    &worker_clock,
                    serial,
                    base,
                    FrameStepUnresolvedReason::OutputFailed(reason),
                    &mut discard,
                    &AtomicBool::new(false),
                    &sender,
                );
                done_tx.send(discard).unwrap();
            });
            // Remains pending while full, rather than dropping the terminal event.
            assert!(done_rx.recv_timeout(Duration::from_millis(50)).is_err());
            rx.recv().unwrap();
            assert!(
                matches!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), EngineEvent::Decoder(DecoderEvent::FrameStepUnresolved { epoch, base: 10.0 }) if epoch == serial)
            );
            let discard = done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            assert_eq!(discard, Some(serial));
            assert!(discard_aborted_frame_step_output(following, discard, serial).is_none());
            worker.join().unwrap();
            assert!(!clock.is_seeking());
            assert_eq!(clock.now_secs(), 7.0);
            assert!(clock.seek_was_interrupted(serial));
        }
    }

    #[test]
    fn frame_step_no_candidate_terminal_preserves_clock_without_interrupting() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.set_paused_position(7.0);
        clock.request_frame_step_seek(0.0, 10.0, 1);
        let serial = clock.current_seek_serial();
        let (tx, rx) = bounded(1);
        let sender = EngineEventSender::new(tx, Arc::new(VideoUiWake::default()));
        let mut discard = None;
        finish_unresolved_frame_step(
            &clock,
            serial,
            10.0,
            FrameStepUnresolvedReason::NoCandidateEos,
            &mut discard,
            &AtomicBool::new(false),
            &sender,
        );
        assert!(!clock.is_seeking());
        assert_eq!(clock.now_secs(), 7.0);
        assert!(!clock.seek_was_interrupted(serial));
        assert_eq!(discard, None);
        assert!(
            matches!(rx.try_recv().unwrap(), EngineEvent::Decoder(DecoderEvent::FrameStepUnresolved { epoch, base: 10.0 }) if epoch == serial)
        );
    }

    #[test]
    fn selected_frame_step_gpu_pressure_and_copy_props_failures_deliver_original_base() {
        for gpu in [true, false] {
            let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
            clock.set_paused_position(7.0);
            clock.request_frame_step_seek(0.0, 10.0, -1);
            let serial = clock.current_seek_serial();
            let mut state = Some(FrameStepDecodeState::new(FrameStepDecodeSpec {
                base_secs: 10.0,
                direction: -1,
            }));
            let mut frame = ffmpeg_the_third::util::frame::video::Video::empty();
            let mut base = 0.0;
            let selection = select_frame_step_output(&mut state, &mut frame, 8.0, &mut base);
            assert!(matches!(selection, FrameStepSelection::Skip));
            // The same handoff is used before GPU output and after filtering.
            // 10.2 keeps base (10.0), the selected PTS (8.0) and the input PTS apart.
            let selection = select_frame_step_output(&mut state, &mut frame, 10.2, &mut base);
            let FrameStepSelection::Selected(8.0, Some(following)) = selection else {
                panic!("expected crossing frame");
            };
            assert!(state.is_none());
            let selected = true;
            let (tx, rx) = bounded(1);
            let events = EngineEventSender::new(tx, Arc::new(VideoUiWake::default()));
            let mut discard = None;
            let mut post_seek_sent = false;
            // Inject operation results through the production operation wrappers;
            // no D3D11 resource exhaustion or FFmpeg allocation failure is needed.
            if gpu {
                assert!(
                    run_frame_step_gpu_output(
                        || Err::<(), _>(()),
                        |_| true,
                        selected,
                        base,
                        &clock,
                        serial,
                        &mut discard,
                        &mut post_seek_sent,
                        &AtomicBool::new(false),
                        &events
                    )
                    .is_err()
                );
            } else {
                assert_eq!(
                    run_frame_step_copy_props(
                        || -1,
                        selected,
                        base,
                        &clock,
                        serial,
                        &mut discard,
                        &mut post_seek_sent,
                        &AtomicBool::new(false),
                        &events
                    ),
                    -1
                );
            }
            assert!(
                matches!(rx.try_recv().unwrap(), EngineEvent::Decoder(DecoderEvent::FrameStepUnresolved { epoch, base: 10.0 }) if epoch == serial)
            );
            assert!(!clock.is_seeking());
            assert_eq!(clock.now_secs(), 7.0);
            assert_eq!(discard, Some(serial));
            assert!(discard_aborted_frame_step_output(following, discard, serial).is_none());
            assert!(post_seek_sent);
            assert!(clock.seek_was_interrupted(serial));
        }
    }

    #[test]
    fn frame_step_no_candidate_eos_resolves_forward_and_held_reverse() {
        ffmpeg_the_third::init().unwrap();
        for direction in [1, -1] {
            let clock = Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0))));
            clock.set_paused_position(7.0);
            clock.request_frame_step_seek(0.0, 10.0, direction);
            let serial = clock.current_seek_serial();
            let cancel = Arc::new(AtomicBool::new(false));
            struct Cancel(Arc<AtomicBool>);
            impl Drop for Cancel {
                fn drop(&mut self) {
                    self.0.store(true, Ordering::Release);
                }
            }
            let _cancel = Cancel(Arc::clone(&cancel));
            let (tx, rx) = bounded(64);
            let handles = spawn(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("testdata/video-deinterlace/interlaced-six.mkv"),
                Arc::clone(&clock),
                Arc::clone(&cancel),
                48_000,
                false,
                crate::settings::VideoDeinterlaceMode::Off,
                #[cfg(windows)]
                None,
                Arc::new(AtomicU8::new(
                    crate::video::engine::actor::state_code::SEEKING,
                )),
                EngineEventSender::new(tx, Arc::new(VideoUiWake::default())),
                Arc::new(AtomicU64::new(0)),
                Arc::new(VideoDynamicState::default()),
            );
            handles
                .info_rx
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            loop {
                let event = rx
                    .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                    .unwrap();
                if let EngineEvent::Decoder(DecoderEvent::FrameStepUnresolved { epoch, base }) =
                    event
                {
                    assert_eq!((epoch, base), (serial, 10.0));
                    break;
                }
            }
            assert!(!clock.is_seeking());
            assert_eq!(clock.now_secs(), 10.0);
            assert!(!clock.seek_was_interrupted(serial));
            assert!(handles.video_rx.is_empty());
        }
    }
}

#[cfg(test)]
mod grid_preview_aux_thread_tests {
    use super::*;

    #[test]
    fn grid_preview_aux_default_threading_unchanged_and_opt_in_frame_threads() {
        let mut context = ffmpeg_the_third::codec::context::Context::new();
        // SAFETY: this unopened context is exclusively owned by the test.
        let before = unsafe {
            (
                (*context.as_ptr()).thread_count,
                (*context.as_ptr()).thread_type,
            )
        };
        configure_aux_sw_threads(&mut context, None);
        assert_eq!(
            unsafe {
                (
                    (*context.as_ptr()).thread_count,
                    (*context.as_ptr()).thread_type,
                )
            },
            before
        );
        configure_aux_sw_threads(&mut context, Some(2));
        assert_eq!(unsafe { (*context.as_ptr()).thread_count }, 2);
        assert_eq!(
            unsafe { (*context.as_ptr()).thread_type },
            ffmpeg_the_third::ffi::FF_THREAD_FRAME as i32
        );
    }
}
