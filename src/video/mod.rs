//! 動画インライン再生 (FFmpeg LGPL DLL バックエンド)。
//!
//! `GridItem::Video` をフルスクリーンで開いたときに [`VideoPlayer`] を生成し、
//! 1 動画 = 1 プレイヤーとして所有する。プレイヤーは内部に:
//!
//! - **デコーダワーカー** (`std::thread`、bounded mpsc で UI に video/audio フレーム送出)
//! - **音声出力** (`cpal` Stream)
//! - **AV マスタークロック** ([`clock::AvClock`])
//!
//! を持つ。UI スレッドは [`VideoPlayer::tick`] を毎フレーム呼ぶが、フレームの実体描画は
//! native presenter (`crate::video::native_presenter`、独立 Win32 HWND + D3D11 swap chain) が
//! デコーダ出力を直接受け取って行う。`tick` は再生制御ステート / ホバーサムネイル要求 /
//! repaint hint だけを扱う。
//!
//! ## 配布要件
//! `vendor/ffmpeg/bin/*.dll` (BtbN LGPL shared build、6 DLL) は配布用 launcher
//! (`crates/launcher/`) が `include_bytes!` で内包し、初回起動時に
//! `%APPDATA%/mimageviewer/runtime/<version>/` へ展開してから本体 (`mimageviewer-core.exe`)
//! を spawn する。本モジュールの [`ffmpeg_loader::init`] は exe と同じディレクトリに
//! DLL が存在するかをログで確認するだけで、ロード自体は Windows ローダが行う
//! (詳細は CLAUDE.md「FFmpeg LGPL DLL 管理」節)。VC++ 再頒布可能パッケージ非依存。
//!
//! ## ライセンス
//! FFmpeg LGPLv3-or-later build。動的リンク + ソフトウェア情報への通知 + ソース提供
//! (mikage.to に tarball 配置) で MIT ライセンスの mIV と共存可能。詳細は
//! CLAUDE.md の「FFmpeg ライセンス対応」節を参照。

pub mod ab_repeat;
pub use ab_repeat::{AbRepeatAdvance, AbRepeatState};

pub mod anime4k_policy;
pub mod audio;
pub mod audio_device;
pub mod audio_diagnostics;
pub mod audio_stretch;
pub mod audio_track_selection;
pub mod audio_track_ui;
pub mod avio_progress;
pub mod clock;
pub mod clockless_transcode;
#[cfg(windows)]
pub(crate) mod cursor_debug;
pub mod decoder;
pub mod display_metadata;
#[cfg(windows)]
pub mod dsp;
pub mod engine;
pub mod ffmpeg_loader;
mod frame_jump;
#[cfg(test)]
pub(crate) mod frame_jump_player_tests;
#[cfg(windows)]
mod frame_refresh;
mod frame_selection;
pub(crate) mod grid_preview;
#[cfg(windows)]
use frame_refresh::NativeFrameRefreshPresenter;
#[cfg(windows)]
pub mod gpu_renderer;
pub(crate) mod keyframe_seek;
#[cfg(test)]
pub(crate) mod keyframe_seek_test_support;
pub(crate) mod media_timeline;
pub mod mvexport;
#[cfg(windows)]
pub(crate) mod native_channel_fault;
pub(crate) mod playback_moves;
#[cfg(windows)]
use native_channel_fault::{NativeChannelFaultKind, NativeChannelFaults, NativeChannelRoute};
#[cfg(windows)]
pub(crate) mod native_cursor;
#[cfg(windows)]
pub(crate) mod native_diagnostics;
#[cfg(windows)]
pub mod native_presenter;
#[cfg(windows)]
mod native_startup_timeline;
pub(crate) mod native_touch;
#[cfg(all(windows, feature = "test-script"))]
pub(crate) mod native_ui_smoke;
#[cfg(windows)]
pub mod native_window;
#[cfg(windows)]
pub(crate) mod native_window_health;
#[cfg(windows)]
pub(crate) mod native_window_host;
#[cfg(windows)]
mod native_window_pump;
#[cfg(all(test, windows))]
mod native_window_thread_spike;
pub(crate) mod normalize_gain;
pub mod normalize_scanner;
pub mod normalize_types;
pub mod screenshot;
pub(crate) mod seek_strip;
#[cfg(feature = "dev-tools")]
pub mod seek_strip_batch;
pub mod seek_strip_layout;
pub(crate) mod seek_strip_thumbs;

/// `bench_seek_decode` 用の公開口。デコーダーを開いたままの hw / sw 比較にだけ使う。
#[cfg(feature = "dev-tools")]
pub mod seek_strip_bench {
    pub use super::seek_strip_thumbs::{SeekDecodeSample, bench_persistent_decoder};
}
pub(crate) mod seek_strip_wave;
pub mod spherical_metadata;
pub(crate) mod stream;
pub mod swscale_helpers;
pub mod thumbnail;
pub mod tile_thumb_cache;
pub mod tile_thumbnails;
#[cfg(all(windows, test))]
mod transcript_display_tests;
pub mod upscale;
#[allow(dead_code)]
pub(crate) mod window_host_contract;
pub mod zoom_view;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use audio_track_selection::{AudioTrackRequestOutcome, AudioTrackSelection};
pub use audio_track_selection::{
    AudioTrackSelectOutcome, AudioTrackSelectResult, AudioTrackSelectionDisplayState,
    AudioTrackSelectionSnapshot, AudioTrackSwitchFailureReason, SavedAudioTrackChoice,
};
use clock::AvClock;
use decoder::{DecodeHandles, VideoFrame, VideoFrameData, VideoInfo};
use thumbnail::{Thumbnail, ThumbnailWorker};

use std::sync::{Mutex, OnceLock};

use engine::EngineEvent;
use engine::actor::{EngineActor, OpenOptions};
pub use engine::actor::{
    InternalContinuation, PlaybackStartContext, PlaybackStartOrigin, PlaybackSuccess,
};

/// Every seek caller classifies its transport request; there is no inferred user default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekOrigin {
    User,
    Internal(InternalContinuation),
}

/// Position changes preserve transport intent; explicit play commands start playback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekPlayback {
    PreserveIntent,
    StartPlayback,
}

/// Worker/native-window notifications share one root-viewport wake owner per player.
///
/// A player can be constructed before the first egui pass that owns it, so the callback is
/// installed lazily by [`VideoPlayer::tick`]. Producers may publish before installation; the
/// current/opening pass still observes those values, and every later publication wakes ROOT.
#[derive(Default)]
pub(crate) struct VideoUiWake {
    wake: OnceLock<Arc<dyn Fn() + Send + Sync>>,
}

impl VideoUiWake {
    fn bind_egui_context(&self, ctx: &egui::Context) {
        let wake_ctx = ctx.clone();
        let _ = self.wake.set(Arc::new(move || {
            wake_ctx.request_repaint_of(egui::ViewportId::ROOT);
        }));
    }

    pub(crate) fn wake(&self) {
        if let Some(wake) = self.wake.get() {
            wake();
        }
    }
}

/// Engine events are worker completions, not display-frame cadence. Waking at successful
/// publication lets the UI drain the bounded lane without periodically polling it.
#[derive(Clone)]
pub(crate) struct EngineEventSender {
    tx: crossbeam_channel::Sender<EngineEvent>,
    ui_wake: Arc<VideoUiWake>,
}

impl EngineEventSender {
    pub(crate) fn new(
        tx: crossbeam_channel::Sender<EngineEvent>,
        ui_wake: Arc<VideoUiWake>,
    ) -> Self {
        Self { tx, ui_wake }
    }

    pub(crate) fn try_send(
        &self,
        event: EngineEvent,
    ) -> Result<(), crossbeam_channel::TrySendError<EngineEvent>> {
        let result = self.try_send_without_wake(event);
        if result.is_ok() {
            self.ui_wake.wake();
        }
        result
    }

    pub(crate) fn try_send_without_wake(
        &self,
        event: EngineEvent,
    ) -> Result<(), crossbeam_channel::TrySendError<EngineEvent>> {
        self.tx.try_send(event)
    }

    pub(crate) fn send_timeout(
        &self,
        event: EngineEvent,
        timeout: std::time::Duration,
    ) -> Result<(), crossbeam_channel::SendTimeoutError<EngineEvent>> {
        let result = self.tx.send_timeout(event, timeout);
        if result.is_ok() {
            self.ui_wake.wake();
        }
        result
    }

    #[allow(dead_code)]
    pub(crate) fn send(
        &self,
        event: EngineEvent,
    ) -> Result<(), crossbeam_channel::SendError<EngineEvent>> {
        let result = self.tx.send(event);
        if result.is_ok() {
            self.ui_wake.wake();
        }
        result
    }

    pub(crate) fn wake_ui(&self) {
        self.ui_wake.wake();
    }
}

/// Selects the owner that consumes the decoder's normal video output.
/// Remote-only players do not own a display, so a dedicated worker drains their queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoOutputConsumer {
    Presentation,
    RemoteHeadless,
}

/// Inputs frozen at the boundary between the paused remote metadata player and a clockless
/// streaming generation.
///
/// The generation must use this snapshot rather than consulting the player's transport later:
/// the browser owns play intent, while the metadata player deliberately remains paused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RemoteStreamStartInputs {
    pub(crate) duration_secs: f64,
    pub(crate) has_video: bool,
    pub(crate) has_audio: bool,
    pub(crate) source_origin_secs: f64,
    pub(crate) audio_stream_index: usize,
    pub(crate) default_audio_stream_index: Option<usize>,
}

fn engine_state_code_name(code: u8) -> &'static str {
    match code {
        engine::actor::state_code::IDLE => "Idle",
        engine::actor::state_code::LOADING => "Loading",
        engine::actor::state_code::BUFFERING => "Buffering",
        engine::actor::state_code::PLAYING => "Playing",
        engine::actor::state_code::PAUSED => "Paused",
        engine::actor::state_code::SEEKING => "Seeking",
        engine::actor::state_code::EOF => "Eof",
        _ => "Unknown",
    }
}

/// duration が判明した時点で open-time resume を安全な途中位置だけに絞る。
/// コンテナ情報到着後に呼び、末端 guard 内なら先頭から再生する。
pub(crate) fn sanitize_resume_for_duration(resume: Option<f64>, duration: f64) -> Option<f64> {
    let resume = resume?;
    let near_end = duration > 0.0 && resume >= duration - crate::app::VIDEO_RESUME_END_GUARD_SECS;
    (resume.is_finite() && resume >= crate::app::VIDEO_RESUME_MIN_POSITION_SECS && !near_end)
        .then_some(resume)
}

/// Resolve released raw resume values only once metadata supplies the source origin.
fn resolve_resume_for_info(
    resume: Option<crate::settings::VideoResumePosition>,
    info: &VideoInfo,
) -> Option<f64> {
    let position = match resume? {
        crate::settings::VideoResumePosition::LegacyRaw(raw) => {
            let timeline =
                media_timeline::MediaTimeline::for_resume_migration(info.timeline_origin_secs);
            let media = timeline.raw_to_media_secs(raw);
            if media < 0.0 {
                return None;
            }
            media
        }
        crate::settings::VideoResumePosition::Media(media) => media,
    };
    sanitize_resume_for_duration(Some(position), info.duration_secs)
}

/// Known media values can freeze loading immediately; legacy raw values need VideoInfo first.
fn initial_position_for_resume(resume: Option<crate::settings::VideoResumePosition>) -> f64 {
    match resume {
        Some(crate::settings::VideoResumePosition::Media(secs))
            if secs.is_finite() && secs >= 0.0 =>
        {
            secs
        }
        _ => 0.0,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum VideoContinuousMode {
    #[default]
    Off,
    Continuous,
    ContinuousLoop,
}

impl VideoContinuousMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::Continuous,
            Self::Continuous => Self::ContinuousLoop,
            Self::ContinuousLoop => Self::Off,
        }
    }

    pub fn is_enabled(self) -> bool {
        !matches!(self, Self::Off)
    }

    pub fn wraps(self) -> bool {
        matches!(self, Self::ContinuousLoop)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "連続再生: OFF",
            Self::Continuous => "連続再生",
            Self::ContinuousLoop => "連続再生 + ループ",
        }
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum LocalDspPosition {
    CurrentAfterMetadata,
    Exact(f64),
}

#[cfg(windows)]
impl LocalDspPosition {
    fn resolve(self, current_position_secs: f64) -> f64 {
        match self {
            Self::CurrentAfterMetadata => current_position_secs,
            Self::Exact(position_secs) => position_secs,
        }
    }
}

#[cfg(windows)]
struct PendingLocalDspHandoff {
    handoff: audio::LocalDspHandoff,
    requested_position: LocalDspPosition,
}

#[cfg(windows)]
enum LocalDspAcquisition {
    Idle,
    AwaitingMetadata(LocalDspPosition),
    Waiting(PendingLocalDspHandoff),
}

static NEXT_MEDIA_IDENTITY: AtomicU64 = AtomicU64::new(1);

/// One video's transient mode; the immutable opening value also defines manual status.
pub(crate) struct DeinterlaceControl {
    current: AtomicU8,
    opened: crate::settings::VideoDeinterlaceMode,
}

impl DeinterlaceControl {
    pub(crate) fn new(mode: crate::settings::VideoDeinterlaceMode) -> Self {
        Self {
            current: AtomicU8::new(Self::encode(mode)),
            opened: mode,
        }
    }

    fn encode(mode: crate::settings::VideoDeinterlaceMode) -> u8 {
        use crate::settings::VideoDeinterlaceMode;
        match mode {
            VideoDeinterlaceMode::Auto => 0,
            VideoDeinterlaceMode::On => 1,
            VideoDeinterlaceMode::Off => 2,
        }
    }

    pub(crate) fn mode(&self) -> crate::settings::VideoDeinterlaceMode {
        use crate::settings::VideoDeinterlaceMode;
        match self.current.load(Ordering::Relaxed) {
            1 => VideoDeinterlaceMode::On,
            2 => VideoDeinterlaceMode::Off,
            _ => VideoDeinterlaceMode::Auto,
        }
    }

    fn set(&self, mode: crate::settings::VideoDeinterlaceMode) -> bool {
        self.current.swap(Self::encode(mode), Ordering::Relaxed) != Self::encode(mode)
    }
}

pub struct VideoPlayer {
    /// Lifetime identity travels with the player across viewer-context moves.
    media_identity: u64,
    deinterlace_control: Arc<DeinterlaceControl>,
    path: PathBuf,
    /// All player-owned workers and the native event funnel wake the same egui root.
    ui_wake: Arc<VideoUiWake>,
    clock: Arc<AvClock>,
    /// 動画再生の state machine actor。state (Loading / Buffering / Playing / Paused /
    /// EOF) の source of truth は本 actor。tick で `engine_event_rx` を drain して
    /// `apply_command` を呼ぶ。再生クロック (current_secs / wall extrapolation) は
    /// 引き続き `AvClock` 側が持つ。
    engine: Arc<Mutex<EngineActor>>,
    /// EngineActor の `published_state` を Mutex なしで読むための clone。perf overlay
    /// が warmup 区間 (= state ≠ Playing) を表示するときに使う。
    engine_state_atomic: Arc<AtomicU8>,
    /// decoder/audio thread から push される events を tick で drain して engine に
    /// dispatch する。capacity 64 (= burst tolerance、drop 不可なので unbounded 寄りの bounded)。
    engine_event_rx: crossbeam_channel::Receiver<EngineEvent>,
    /// 同 channel の sender (decoder/audio に clone して渡す)。
    /// VideoPlayer 自身が `tick` 内で UI thread からも push する経路で保持。
    engine_event_tx: EngineEventSender,
    /// `InfoReceived` を engine に 1 度だけ流すためのフラグ。tick で info_rx から
    /// info を取り出した直後に発火し、以降は false で抑止する。
    info_event_emitted: bool,
    /// `FirstFrameReady` を engine に 1 度だけ流すためのフラグ (= 現 epoch 内)。
    /// 共有 `seek_serial` が新世代に進む (= 外部 `clock.request_seek` または engine
    /// 内部経路の `av_clock.request_seek` 経由) と engine の latch が reset されるので、
    /// tick 側では「engine.current_seek_epoch() (= seek_serial.load()) を読み取って
    /// 自分の last_seen_epoch と比べる」方式で再発火する。
    first_frame_event_last_epoch: Option<engine::state::SeekEpoch>,
    /// 表示したフレーム数の累積カウンタ。tick で latest_renderable を採用するたびに
    /// +1。GPU/CPU 両経路で更新するので、UI 側の perf overlay が経路に依存せず
    /// 「新フレーム到着」を検知できる (Phase 8.I 修正)。
    displayed_frame_seq: Arc<AtomicU64>,
    /// 最後に実際へ表示したフレームの source pts。スクリーンショットとフレーム送りは
    /// 再生クロックではなく「見えているフレーム」を基準にする。
    last_displayed_pts_bits: Arc<AtomicU64>,
    /// フレーム送りで最後に基準にした表示 PTS。repeat で次 target を出すとき、
    /// 表示済み PTS がまだ追いついていなくても発行済み base を基準にできる。
    frame_step_base_bits: AtomicU64,
    /// フレーム送り操作による一時停止中なら true。通常 pause の中央再生 UI と分ける。
    frame_step_active: Arc<AtomicBool>,
    /// 最後の frame-step seek 発行時点での表示済みフレーム sequence。
    /// 長押し repeat はこの値から `displayed_frame_seq` が進むまで次 target を出さない。
    frame_step_issued_display_seq: AtomicU64,
    frame_jump: Mutex<Option<frame_jump::Pending>>,
    /// Native overlay HUD が UI thread を経由せず duration を読めるように共有する。
    /// f64::to_bits() / from_bits() で保持し、InfoReceived 時に一度更新する。
    #[cfg(windows)]
    duration_secs_bits: Arc<AtomicU64>,
    /// Per-source strip preflight result. Unknown is optimistic until the index-only
    /// worker resolves; an unavailable result then gates every input surface.
    #[cfg(windows)]
    seek_strip_material_availability: AtomicU8,
    /// decoder の video_tx try_send が Full で送信できず捨てた累積数。
    /// decoder thread と共有し、perf overlay では UI 側 dropped_past と色分けする。
    decoder_dropped_full_count: Arc<AtomicU64>,
    /// tick で latest_renderable を上書きし、古い候補を表示前に捨てた累積数。
    ui_dropped_past_count: AtomicU64,
    cancel: Arc<AtomicBool>,
    decode: DecodeHandles,
    /// Owns the selected decoder output consumer lifecycle as one typed state.
    video_output: VideoOutputState,
    /// ローカル音声出力の stream・buffer・pump の寿命を所有する。
    audio: Option<audio::AudioOutput>,
    #[cfg(windows)]
    dsp_handoff: Mutex<LocalDspAcquisition>,
    info: Option<VideoInfo>,
    /// Created by demux only after audio setup succeeds and accepted here only
    /// when the output device is active.
    audio_track_selection: Option<Arc<AudioTrackSelection>>,
    /// InfoReceived から 1 回だけ UI へ渡す。音声出力 lane とは独立。
    audio_track_open_notice: Mutex<Option<audio_track_selection::AudioTrackOpenNotice>>,
    last_saved_audio_track_generation: AtomicU64,
    /// open 失敗 / DLL ロード失敗のメッセージ。Some なら UI は赤字エラー表示する。
    error: Option<String>,
    /// シーク先サムネ抽出ワーカー。Drop で停止する。
    thumb_worker: Option<ThumbnailWorker>,
    /// Remote seek/drag preview currently requested by the browser. Marker warmup shares the
    /// thumbnail worker, so it must not replace an unsatisfied interactive remote request.
    remote_seek_thumbnail_request: Mutex<Option<SeekThumbnailRequest>>,
    /// 未来フレーム (pts > clock now) のキュー。channel から pull した順に末尾に push、
    /// front から `pts <= now + small_margin` のものを取り出して表示。FIFO 連続性を保つことで
    /// 高 fps コンテンツでも display が channel head の far-future にジャンプしない。
    future_frames: std::collections::VecDeque<VideoFrame>,
    /// 起動時 resume 用の保留シーク target (秒)。info 到着後に 1 度だけ実行する。
    pending_resume_secs: Option<crate::settings::VideoResumePosition>,
    /// 直前 tick で観測した seek_serial。新世代に変わったら future_frames を一掃する。
    last_seen_seek_serial: u64,
    /// EOF 到達時に先頭から再生し直すか (= 設定の video_loop_mode != Off の effective)。
    /// App が `set_loop_enabled` で更新する。`true` のとき EOF 経路は
    /// `loop_target_bits` を seek 先として使う。
    loop_enabled: AtomicBool,
    /// EOF 到達時 (および将来的にチャプター/ブックマーク境界 tick から要求された seek 用)
    /// の seek 先 (秒、`f64::to_bits`)。Full ループでは `0.0` 固定だが、CH/BM ループでは
    /// app 側で「現区間の開始秒」を書き戻す。
    loop_target_bits: AtomicU64,
    playback_moves: Mutex<playback_moves::PlaybackMoves>,
    ab_repeat: Mutex<AbRepeatState>,
    /// EOF ループ発火前に drain 条件が連続して成立し始めた時刻。
    ///
    /// 旧実装の「3 UI tick」は 16ms pump があることを前提に約48msを表していた。UI cadence
    /// から意味を切り離し、同じ48msの quiet durationをこのownerが直接測る。
    eof_loop_quiet_since: Option<std::time::Instant>,
    /// 現在進行中のシークが開始された壁時計時刻。シーク中は UI tick が短周期で
    /// repaint を予約してデコーダ完成を polling 待ちする。長引いたら back off する。
    /// シーク完了 (override が 1 度クリア) で None に戻す。
    seek_inflight_since: Option<std::time::Instant>,
    /// 「seek が EOF に達したまま完了しない」状態を最初に観測した壁時計時刻。
    /// `is_seeking() && is_demux_exhausted()` が継続して true の間だけ `Some`。
    /// `info.duration_secs` (コンテナ尺) が最終フレーム PTS より後ろのことが多く、
    /// その付近を target にした seek は backward seek 自体は成功する (= seek 失敗
    /// 経路の override clear が走らない) のに、video decoder が target 以降の
    /// フレームを 1 枚も返せず post-seek frame / 音声による override clear 経路も
    /// 発火しない。結果 `seek_target_override` が固着して「シーク中...」が出続ける。
    /// この時刻から一定時間 (`SEEK_STUCK_EOF_TIMEOUT`) 経過しても解除されなければ、
    /// tick 側の保険として override を強制クリアする。`is_demux_exhausted()` は demux が
    /// ファイル全体を読み切ったときだけ true (request_seek で一旦クリア) なので、
    /// 進行中の通常 seek を誤検出しない。
    /// (詳細は [docs/video-architecture.md] の seek HUD 節を参照。)
    seek_eof_stuck_since: Option<std::time::Instant>,
    /// キーリピート / seekbar drag のような連続ユーザー seek を coalesce する。
    /// frame-step は専用の latest-wins gate を持つのでここには混ぜない。
    user_seek_coalesce: Arc<Mutex<UserSeekCoalesceState>>,
    /// GPU 経路で最新表示フレームの **所有** (= D3d11Frame)。`ui_fullscreen` は
    /// `gpu_latest_info()` 経由で view-only 情報 (handle, dims) を得る。
    /// 次の GPU フレームが到着して置き換わるまで本フィールドが保持し、
    /// 置換時に旧 D3d11Frame::Drop で HANDLE を CloseHandle する (= UI が同 handle を
    /// 描画している期間は HANDLE が valid であることを保証する)。
    #[cfg(windows)]
    gpu_latest: Option<crate::video::gpu_renderer::D3d11Frame>,
    #[cfg(windows)]
    native_output: Option<NativeVideoOutput>,
    #[cfg(windows)]
    native_hover_thumbnail_request: Mutex<Option<SeekThumbnailRequest>>,
    #[cfg(windows)]
    native_hover_thumbnail_sent_key: Mutex<Option<NativeHoverThumbnailKey>>,
    /// decoder thread / native presenter thread / UI と共有する動的状態。
    /// `open` で 1 度生成し、`build_switch_source_payload` で fast-swap 経路に
    /// 渡すために保持する (= 新ソース open 時に作った Arc を旧 presenter に
    /// 引き継ぐ)。
    #[cfg(windows)]
    dynamic: Arc<crate::video::decoder::VideoDynamicState>,
    /// A/V sync drift デバッグ用の atomic bundle。audio.rs (cpal callback / pump) と
    /// native presenter (present 経路 + overlay 描画) で同じ Arc を共有する。
    /// fast-swap でも `build_switch_source_payload` で同じ Arc が引き継がれる。
    /// 詳細は `src/video/audio_diagnostics.rs` の doc コメント参照。
    audio_diagnostics: Arc<crate::video::audio_diagnostics::AudioDiagnostics>,
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct NativeHoverThumbnailKey {
    target_bits: u64,
    width: u32,
    height: u32,
    rgba_ptr: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SeekThumbnailRequest {
    target_secs: f64,
    tolerance_secs: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeVideoPlacement {
    MainWindowChild,
    FullscreenBorderless,
    DetachedViewerChild,
    DetachedWindow,
}

impl NativeVideoPlacement {
    pub fn is_main_window_child(&self) -> bool {
        matches!(self, Self::MainWindowChild)
    }

    pub fn is_child_window(&self) -> bool {
        matches!(self, Self::MainWindowChild | Self::DetachedViewerChild)
    }

    pub fn is_fullscreen_borderless(&self) -> bool {
        matches!(self, Self::FullscreenBorderless)
    }

    /// detached viewer (F12 別ウィンドウ) の子として重ねる placement か。
    /// pump はこの分類を parent/client rect と host registry の選択に使う。window 単位の
    /// destroy は pump lifetime を終わらせず、終了は typed Shutdown が所有する。
    pub fn is_detached_viewer_child(&self) -> bool {
        matches!(self, Self::DetachedViewerChild)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::MainWindowChild => "main-window-child",
            Self::FullscreenBorderless => "fullscreen-borderless",
            Self::DetachedViewerChild => "detached-viewer-child",
            Self::DetachedWindow => "detached-window",
        }
    }
}

#[cfg(windows)]
fn native_child_should_set_focus(placement: NativeVideoPlacement, activate_on_show: bool) -> bool {
    placement.is_child_window() && activate_on_show
}

/// 上下バーの固定表示状態を 1 つの値として扱う。presenter の生成時に渡す初期値と、
/// 後からの変更 (`SetChromeSnapshot`) の両方が同じ型を通ることで、「生まれたときだけ固定を
/// 知らない」状態を作らない。
///
/// シークストリップの高さも同じ値に含める。**帯が場所を取るかどうかは snapshot の有無で
/// 変わるが、取るときにいくつ取るかは設定でしか変わらない**ので、snapshot と一緒に運ぶと
/// 動画の切替中に予約高さだけ消える (§1.162 と同型)。presenter を作り直しても
/// `cur_chrome_policy.bars` として保たれる、この経路が高さの正本になる。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeBarLockState {
    pub top_locked: bool,
    pub bottom_lock: crate::settings::BottomBarLock,
    pub fixed_bar_gap_px: u32,
    pub seek_strip_height: crate::video::seek_strip_layout::SeekStripHeight,
    pub seek_strip_height_values: crate::video::seek_strip_layout::SeekStripHeightValues,
    pub seek_preview_size: crate::settings::VideoSeekPreviewSize,
    pub seek_preview_size_values: crate::settings::VideoSeekPreviewSizeValues,
    pub seek_hover_preview_mode: crate::settings::VideoSeekHoverPreviewMode,
    pub seek_bar_with_strip: crate::settings::VideoSeekBarWithStrip,
}

impl NativeBarLockState {
    /// 隙間 px の上限クランプはここだけが所有する (初期値も後からの変更も同じ上限)。
    pub fn clamped(self) -> Self {
        Self {
            fixed_bar_gap_px: self
                .fixed_bar_gap_px
                .min(crate::settings::FULLSCREEN_FIXED_BAR_GAP_MAX_PX),
            ..self
        }
    }
}

/// Raw policy owned by the source's viewer context. Resolve at the render destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeChromePolicy {
    pub video_time_show_millis: bool,
    pub seekbar_wheel_reverse: bool,
    pub seekbar_wheel_pixels: u32,
    pub progress_style: crate::settings::FullscreenProgressStyle,
    pub bars: NativeBarLockState,
    pub side_panel_mode: crate::settings::FsSidePanelMode,
    pub(crate) info_open: crate::ui_helpers::MetadataPanelOpenState,
    pub info_locked: bool,
    pub left_locked: bool,
    pub suppression: crate::settings::FullscreenChromeSuppression,
    pub notification_duration: crate::settings::NotificationDuration,
}

impl Default for NativeChromePolicy {
    fn default() -> Self {
        Self {
            video_time_show_millis: false,
            seekbar_wheel_reverse: crate::ring_shortcut::default_seekbar_wheel_reverse(),
            seekbar_wheel_pixels: crate::ring_shortcut::SEEKBAR_WHEEL_DEFAULT_PIXELS,
            progress_style: Default::default(),
            bars: Default::default(),
            side_panel_mode: Default::default(),
            info_open: Default::default(),
            info_locked: false,
            left_locked: false,
            suppression: Default::default(),
            notification_duration: Default::default(),
        }
    }
}

/// Exact existing window lease/host incarnation, carried across the prepare boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeDetachedChromeHost {
    pub window_id: u64,
    pub incarnation: u64,
    pub hwnd: u64,
    pub borderless_applied: bool,
}

impl NativeDetachedChromeHost {
    fn same_host(self, other: Self) -> bool {
        self.window_id == other.window_id
            && self.incarnation == other.incarnation
            && self.hwnd == other.hwnd
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeDetachedChromeFact {
    pub host: NativeDetachedChromeHost,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NativeChromeSnapshot {
    pub policy: NativeChromePolicy,
    pub detached: Option<NativeDetachedChromeFact>,
}

/// Target-local facts live with the core, so rollback restores them with that core.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeChromeState {
    pub(crate) policy: NativeChromePolicy,
    pub(crate) placement: NativeVideoPlacement,
    pub(crate) generation: u64,
    pub(crate) detached: Option<NativeDetachedChromeHost>,
}

#[cfg(windows)]
impl NativeChromeState {
    pub(crate) fn apply(&mut self, snapshot: NativeChromeSnapshot) {
        self.policy = snapshot.policy;
        self.policy.bars = self.policy.bars.clamped();
        if let (Some(current), Some(fact)) = (self.detached, snapshot.detached)
            && fact.generation == self.generation
            && current.same_host(fact.host)
        {
            self.detached = Some(fact.host);
        }
    }

    pub(crate) fn surface(self) -> crate::ui_helpers::ViewerChromeSurface {
        use crate::ui_helpers::ViewerChromeSurface;
        match self.placement {
            NativeVideoPlacement::FullscreenBorderless => ViewerChromeSurface::Fullscreen,
            NativeVideoPlacement::DetachedViewerChild => {
                self.detached
                    .map_or(ViewerChromeSurface::MainEmbedded, |host| {
                        ViewerChromeSurface::Detached {
                            window_id: host.window_id,
                            borderless_applied: host.borderless_applied,
                        }
                    })
            }
            _ => ViewerChromeSurface::MainEmbedded,
        }
    }

    pub(crate) fn resolved(self) -> crate::ui_helpers::ResolvedViewerChrome {
        crate::ui_helpers::ResolvedViewerChrome::resolve(
            self.surface(),
            self.policy.suppression,
            self.policy.bars.top_locked,
            self.policy.bars.bottom_lock,
            self.policy.info_locked,
            false,
        )
    }
}

#[cfg(all(windows, test))]
mod chrome_suppression_transport_tests {
    use super::*;
    use crate::settings::{BottomBarLock, FullscreenChromeSuppression};

    fn policy() -> NativeChromePolicy {
        NativeChromePolicy {
            progress_style: crate::settings::FullscreenProgressStyle::Subtle,
            bars: NativeBarLockState {
                top_locked: true,
                bottom_lock: BottomBarLock::BarAndStrip,
                ..Default::default()
            },
            info_locked: true,
            notification_duration: crate::settings::NotificationDuration::Long,
            suppression: FullscreenChromeSuppression {
                top: true,
                bottom: true,
                info: true,
                navigator: true,
            },
            ..Default::default()
        }
    }

    #[test]
    fn chrome_suppression_command_bus_defers_one_latest_policy_across_commit_and_abort() {
        for (abort, retire_phase) in [(false, false), (true, false), (true, true)] {
            let (tx, rx) = native_command_bus(
                8,
                Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
            );
            let mut first = policy();
            first.info_locked = false;
            tx.send(NativeVideoOutputCommand::SetChromeSnapshot {
                snapshot: NativeChromeSnapshot {
                    policy: first,
                    detached: None,
                },
                source_epoch: 3,
            })
            .unwrap();
            let mut latest = policy();
            latest.bars.fixed_bar_gap_px = 17;
            latest.info_open = crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
            tx.send(NativeVideoOutputCommand::SetChromeSnapshot {
                snapshot: NativeChromeSnapshot {
                    policy: latest,
                    detached: None,
                },
                source_epoch: 3,
            })
            .unwrap();
            tx.send(if abort {
                NativeVideoOutputCommand::AbortPlacement { request_id: 41 }
            } else {
                NativeVideoOutputCommand::CommitPlacement {
                    request_id: 41,
                    generation: 2,
                }
            })
            .unwrap();
            let mut deferred = std::collections::VecDeque::new();
            let control =
                consume_placement_transition_batch(rx.drain(), &mut deferred, 41, 2, retire_phase);
            assert!(matches!(control, Some(PlacementTransitionControl::Abort)) == abort);
            assert_eq!(
                deferred.len(),
                1,
                "the bar/panel latest slot must retain one coherent policy"
            );
            let NativeVideoOutputCommand::SetChromeSnapshot {
                snapshot,
                source_epoch,
            } = deferred.pop_front().unwrap()
            else {
                panic!("normal chrome command must survive placement waiting");
            };
            assert_eq!(source_epoch, 3);
            let mut applied = NativeChromeState {
                policy: first,
                placement: if abort {
                    NativeVideoPlacement::MainWindowChild
                } else {
                    NativeVideoPlacement::FullscreenBorderless
                },
                generation: if abort { 1 } else { 2 },
                detached: None,
            };
            applied.apply(snapshot);
            assert_eq!(applied.policy, latest);
            assert_eq!(applied.resolved().top_locked, abort);
            assert_eq!(applied.resolved().info_locked, abort);
        }
    }

    #[test]
    fn chrome_suppression_delayed_raw_update_uses_committed_target_and_abort_restores_old_surface()
    {
        let mut old = NativeChromeState {
            policy: policy(),
            placement: NativeVideoPlacement::MainWindowChild,
            generation: 1,
            detached: None,
        };
        let snapshot = NativeChromeSnapshot {
            policy: policy(),
            detached: None,
        };
        let mut candidate = NativeChromeState {
            placement: NativeVideoPlacement::FullscreenBorderless,
            generation: 2,
            ..old
        };
        candidate.apply(snapshot); // A pre-commit App snapshot deferred until after commit.
        assert!(!candidate.resolved().top_locked);
        assert_eq!(candidate.resolved().bottom_lock, BottomBarLock::None);
        assert!(!candidate.resolved().info_locked);
        // Both pre-commit rejection and post-commit rollback retain this original core's facts.
        old.apply(snapshot);
        assert!(old.resolved().top_locked && old.resolved().info_locked);
        assert_eq!(old.resolved().bottom_lock, BottomBarLock::BarAndStrip);
        let mut changed = snapshot;
        changed.policy.bars.top_locked = false;
        old.apply(changed);
        assert!(!old.resolved().top_locked); // Raw changes are retained, not backed up/restored.
    }

    #[test]
    fn chrome_suppression_host_updates_require_exact_identity_and_generation_without_losing_raw_policy()
     {
        let host = NativeDetachedChromeHost {
            window_id: 9,
            incarnation: 3,
            hwnd: 44,
            borderless_applied: true,
        };
        let mut target = NativeChromeState {
            policy: policy(),
            placement: NativeVideoPlacement::DetachedViewerChild,
            generation: 8,
            detached: Some(host),
        };
        for stale in [
            None,
            Some(NativeDetachedChromeFact {
                host: NativeDetachedChromeHost {
                    borderless_applied: false,
                    ..host
                },
                generation: 7,
            }),
            Some(NativeDetachedChromeFact {
                host: NativeDetachedChromeHost {
                    incarnation: 2,
                    borderless_applied: false,
                    ..host
                },
                generation: 8,
            }),
            Some(NativeDetachedChromeFact {
                host: NativeDetachedChromeHost {
                    window_id: 10,
                    borderless_applied: false,
                    ..host
                },
                generation: 8,
            }),
        ] {
            let mut update = policy();
            update.bars.fixed_bar_gap_px = 17;
            target.apply(NativeChromeSnapshot {
                policy: update,
                detached: stale,
            });
            assert!(!target.resolved().top_locked);
            assert_eq!(target.policy.bars.fixed_bar_gap_px, 17);
            assert_eq!(target.detached, Some(host));
        }
        target.apply(NativeChromeSnapshot {
            policy: policy(),
            detached: Some(NativeDetachedChromeFact {
                host: NativeDetachedChromeHost {
                    borderless_applied: false,
                    ..host
                },
                generation: 8,
            }),
        });
        assert!(target.resolved().top_locked && target.resolved().info_locked);
    }
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq)]
pub struct NativeDisplayColorSnapshot {
    pub transform: egui_wgpu::DisplayColorTransform,
    pub label: String,
}

#[cfg(windows)]
#[derive(Clone, Debug)]
pub struct NativeVideoOutputConfig {
    pub rect: windows::Win32::Foundation::RECT,
    pub owner_hwnd: u64,
    pub fallback_file_name: String,
    pub sync_interval: u32,
    pub perf_overlay_visible: bool,
    pub initial_tile_overlay: bool,
    pub vst3_available: bool,
    pub checked: bool,
    pub cursor_hide_delay_secs: f32,
    /// main egui Context の zoom_factor を native overlay にミラーする倍率。
    pub ui_scale: f32,
    /// main egui Context と native HUD で共有する文字コントラスト。
    pub text_contrast: crate::settings::TextContrast,
    /// main egui Context と native HUD で共有する UI フォント。
    pub ui_font: crate::settings::UiFontSettings,
    /// Viewer-wide tone controls and registered Creative LUT snapshot.
    pub video_grade: crate::creative_lut::VideoGradeSnapshot,
    /// Startup-selected native video scaling owner.
    pub scale_filter: crate::settings::VideoScaleFilter,
    /// Video-only Lanczos3 downscale smoothness (0..=100, step 10).
    pub downscale_smoothing_percent: u32,
    /// Prepared Anime4K model. None means the honest Lanczos path until a valid measurement exists.
    pub anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    pub anime4k_budget: anime4k_policy::VideoAnime4kBudgetPreset,
    /// CP7: HUD raise の allowlist 判定 (`foreground_allows_hud_raise`) で参照する
    /// VST editor container HWND/PID の snapshot。App が `dsp_bridge.editor_ui_snapshot()` を
    /// 渡す。`None` のとき HUD HWND を作っても raise 判定で常に false (= raise 起動しない)
    /// になるが、`SetWindowRgn` 経由の click-through は機能する。
    pub(crate) editor_ui_snapshot: Option<dsp::SharedEditorUiSnapshot>,
    /// CP7: `foreground_allows_hud_raise` 判定用の main HWND (mIV メインウィンドウ)。
    /// 0 だと「mIV 既知 HWND」判定で main HWND が許可されなくなる (= presenter / HUD のみ
    /// 許可)。App が `self.main_hwnd` を渡す。
    pub main_hwnd_for_raise: u64,
    /// CP7: HUD overlay HWND を有効化するか。`false` のとき従来の presenter HWND DComp tree
    /// に egui overlay を載せるフォールバック経路 (= CP4-6 の動作と等価)。
    /// `true` で HUD HWND を作成し、VST より前面に bars を出す。万が一の regression に備えて
    /// 環境変数 `MIV_HUD_OVERLAY=0` で強制 off できるよう App 側で配線する。
    pub hud_overlay_enabled: bool,
    pub placement: NativeVideoPlacement,
    pub activate_on_show: bool,
    /// The presenter starts in the same visibility state as its owning app surface.
    /// Tray residency can create or reattach an output while the root window is hidden;
    /// creating that HWND visible would briefly escape the tray lifecycle before the App
    /// can enqueue a follow-up command.
    pub initial_visibility: NativeVideoInitialVisibility,
    /// Phase 0 spike: `true` のとき presenter HWND を `owner_hwnd` の子
    /// (`WS_CHILD`) として生成し、owner のクライアント領域に重ねて in-window
    /// 再生する。`false` のとき従来どおりモニタ全面の borderless popup。
    pub in_main_window: bool,
    /// 音声のみ (映像トラック無し) のプレイヤーに native presenter を attach する
    /// モード (music VST シェル、Inc 6 ②-1)。`true` のとき present ループは
    /// **フレームが永久に来ない前提**で回る:
    /// - `first_presented` を startup 直後に立てて `native_presenter_pending()` が
    ///   「準備中」で永久固着しないようにする (映像 first frame を待たない)。
    /// - `waiting_for_first_frame` を常に false 扱いにする。
    /// - フレーム待ちアイドルの sleep を frame pacing 用 1ms でなく HUD periodic
    ///   tick に十分な間隔にして無駄なスピンを避ける。
    /// `false` のとき従来の動画経路と**バイト等価**。
    pub audio_only: bool,
    /// Opaque sRGB-byte color for the video canvas outside decoded pixels.
    /// Audio-only presenters always receive black from the App boundary.
    pub video_canvas_color: [u8; 3],
    /// Global display-only request, applied before the first native frame.
    pub display_mirror: bool,
    /// Persisted source rotation, available before its first frame.
    pub user_rotation: crate::rotation_db::Rotation,
    pub display_color_transform: Option<NativeDisplayColorSnapshot>,
    /// presenter が最初のフレームを出す前から使う上下バー固定状態。
    /// これを渡さないと presenter は「固定なし」で生まれ、App の次フレームの
    /// `sync_native_video_metadata` が届くまで全域に描いてから縮む。
    pub chrome: NativeChromeSnapshot,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeVideoInitialVisibility {
    Visible,
    Hidden,
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeVideoBar {
    Top,
    Seek,
}

#[cfg(any(windows, test))]
impl NativeVideoInitialVisibility {
    fn is_visible(self) -> bool {
        matches!(self, Self::Visible)
    }
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoScaleChangeOrigin {
    Panel,
    Key,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoScaleFallbackNotice {
    DisplaySizeLimitExceeded {
        requested_width: u32,
        requested_height: u32,
        max_dimension: u32,
        max_pixels: u64,
    },
    Anime4kStandard(VideoAnime4kFallbackNotice),
    Other,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoAnime4kFallbackNotice {
    Waiting,
    Measuring,
    Fallback(anime4k_policy::VideoAnime4kFallbackReason),
    Failed,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VideoScaleFeedbackTransition {
    Requested,
    Committed {
        filter: crate::settings::VideoScaleFilter,
        fallback: Option<VideoScaleFallbackNotice>,
    },
    Rejected,
}

#[cfg(windows)]
fn format_video_scale_feedback_label(shortcut: Option<&str>, label: &str) -> String {
    shortcut
        .map(|key| crate::keymap::format_shortcut_key_token_with(key, &format!("{key}: {label}")))
        .unwrap_or_else(|| label.to_owned())
}

#[cfg(windows)]
fn video_scale_feedback_toast(
    shortcut: Option<&str>,
    origin: VideoScaleChangeOrigin,
    transition: VideoScaleFeedbackTransition,
) -> Option<String> {
    if origin != VideoScaleChangeOrigin::Key {
        return None;
    }
    match transition {
        VideoScaleFeedbackTransition::Requested => None,
        VideoScaleFeedbackTransition::Committed { filter, fallback } => {
            let mut toast = format_video_scale_feedback_label(shortcut, filter.label());
            match fallback {
                Some(VideoScaleFallbackNotice::DisplaySizeLimitExceeded {
                    requested_width,
                    requested_height,
                    max_dimension,
                    max_pixels,
                }) => {
                    toast.push('\n');
                    toast.push_str(&format!(
                        "(解像度が高いため動画フィルタ処理無効: {requested_width}×{requested_height} は上限 長辺 {max_dimension}px 以下・総画素数 {max_pixels}px 以下の範囲外。「OS に任せる」で表示します)"
                    ));
                }
                Some(VideoScaleFallbackNotice::Other) => {
                    toast.push_str("\n(動画フィルタを適用できないため「OS に任せる」で表示します)");
                }
                Some(VideoScaleFallbackNotice::Anime4kStandard(reason)) => {
                    toast.push('\n');
                    toast.push_str(match reason {
                        VideoAnime4kFallbackNotice::Waiting => {
                            "(測定待ちのため現在は「標準」で表示します)"
                        }
                        VideoAnime4kFallbackNotice::Measuring => {
                            "(測定中のため現在は「標準」で表示します)"
                        }
                        VideoAnime4kFallbackNotice::Fallback(
                            anime4k_policy::VideoAnime4kFallbackReason::SourceTooLarge { .. },
                        ) => "(この動画は処理対象サイズの範囲外なので「標準」で表示します)",
                        VideoAnime4kFallbackNotice::Fallback(
                            anime4k_policy::VideoAnime4kFallbackReason::InsufficientVideoMemory {
                                ..
                            },
                        ) => "(必要な余裕を確保できないため「標準」で表示します)",
                        VideoAnime4kFallbackNotice::Fallback(
                            anime4k_policy::VideoAnime4kFallbackReason::MeasuredTooSlow { .. },
                        ) => "(再生の余裕を確保するため「標準」で表示します)",
                        VideoAnime4kFallbackNotice::Fallback(
                            anime4k_policy::VideoAnime4kFallbackReason::MeasurementUnavailable,
                        ) => "(測定結果がないため「標準」で表示します)",
                        VideoAnime4kFallbackNotice::Fallback(
                            anime4k_policy::VideoAnime4kFallbackReason::MeasurementFailed,
                        )
                        | VideoAnime4kFallbackNotice::Failed => {
                            "(測定できなかったため「標準」で表示します)"
                        }
                    });
                }
                None => {}
            }
            Some(toast)
        }
        VideoScaleFeedbackTransition::Rejected => Some(format_video_scale_feedback_label(
            shortcut,
            "切り替えを適用できませんでした",
        )),
    }
}

#[cfg(windows)]
#[derive(Clone, Debug)]
pub enum NativeVideoOutputEvent {
    SetDeinterlaceMode {
        mode: crate::settings::VideoDeinterlaceMode,
    },
    SelectAudioTrack {
        stream_index: usize,
    },
    Window(native_window::NativeVideoWindowEvent),
    /// Latest presenter-side input ownership snapshot. This is observation
    /// state, not an App command, so `NativeVideoOutput::drain_events` consumes
    /// it into the output-local snapshot before returning semantic events.
    OverlayInputRouting(native_presenter::NativeOverlayInputRouting),
    Anime4kAdapterReady(anime4k_policy::VideoAnime4kAdapterKey),
    Anime4kMeasurementProgress {
        completed: u32,
        point: anime4k_policy::VideoAnime4kMeasurementPoint,
    },
    Anime4kMeasurementCompleted(Result<anime4k_policy::VideoAnime4kMeasurementCache, String>),
    Seek {
        target_secs: f64,
    },
    SeekRelative {
        delta_secs: f64,
    },
    SeekMedium {
        forward: bool,
    },
    TouchChromeLearned,
    PanoramaDrag {
        delta_points: egui::Vec2,
        viewport_height_points: f32,
    },
    PanoramaWheel {
        delta: i32,
    },
    VideoZoomWheel {
        delta: i32,
        pointer_points: [f32; 2],
    },
    TogglePanorama,
    CyclePanoramaProjection,
    SetPanoramaProjection(crate::panorama::PanoProjection),
    ResetPanorama,
    ResetVideoZoom,
    TileSeek {
        target_secs: f64,
    },
    NavigateItem {
        delta: i32,
        via_wheel: bool,
    },
    NormalWheel {
        delta: i32,
        alt: bool,
    },
    TileColumnsDelta {
        delta: i32,
    },
    RequestSeekThumbnail {
        target_secs: f64,
        bar_width_points: f64,
        pixels_per_point: f64,
    },
    /// hover が外れて hover thumbnail 要求がもう不要 (T35)。
    ClearSeekThumbnail,
    OpenSeekStrip {
        generation: u64,
    },
    CloseSeekStrip {
        cause: seek_strip::SeekStripCloseCause,
        stamp: seek_strip::SeekStripSessionEventStamp,
    },
    MoveSeekStrip {
        center: seek_strip::SeekStripCenter,
        stamp: seek_strip::SeekStripEventStamp,
    },
    CommitSeekStrip {
        center: seek_strip::SeekStripCenter,
        stamp: seek_strip::SeekStripEventStamp,
    },
    SetSeekStripView {
        view: seek_strip_layout::SeekStripView,
        generation: u64,
        expected: Option<seek_strip::SeekStripEventStamp>,
    },
    SetSeekStripHeight {
        height: seek_strip_layout::SeekStripHeight,
        generation: u64,
        expected: Option<seek_strip::SeekStripEventStamp>,
    },
    SetSeekPreviewSize {
        size: crate::settings::VideoSeekPreviewSize,
        generation: u64,
        expected: Option<seek_strip::SeekStripEventStamp>,
    },
    StepSeekStripRange {
        steps: Vec<seek_strip::SeekStripRangeStep>,
        stamp: seek_strip::SeekStripEventStamp,
    },
    ToggleTileMode,
    TogglePerfOverlay,
    ToggleSidePanelMode,
    ToggleBarLock {
        bar: NativeVideoBar,
    },
    ToggleSeekStripLock {
        generation: u64,
        expected: Option<seek_strip::SeekStripEventStamp>,
    },
    SeekStripPresentation(seek_strip::SeekStripPresentationEvent),
    ToggleClickInfoOpen,
    CloseInfoPanel,
    ToggleInfoPanelLock,
    ToggleLeftPanelLock,
    OpenTouchInfoPanel,
    DismissTouchSidePanels,
    ToggleVst3Gui,
    /// 動画 HUD の「音声モード」ボタン (Inc 7、動画→音声モード)。App が `enter_video_audio_mode`
    /// を呼ぶ (映像を切って音楽ビューへ、音声無中断)。
    ToggleAudioMode,
    /// フルスクリーン終了要求。`generation` は要求を出した presenter placement 世代。
    /// placement switch 直後に旧世代由来で遅れて届く close を App 側が棄却するために使う。
    CloseFullscreen {
        generation: u64,
    },
    /// 動画 HUD のトグルボタン: ウィンドウ内再生 ⇔ 全画面 を切り替える。
    ToggleWindowMode,
    ToggleDetachedViewerMode,
    ToggleDisplayMirror,
    PlacementReady {
        request_id: u64,
        placement: NativeVideoPlacement,
        generation: u64,
        presenter_hwnd: u64,
        host_hwnd: u64,
        requires_retire: bool,
    },
    PlacementCommitted {
        request_id: u64,
        placement: NativeVideoPlacement,
        generation: u64,
    },
    PlacementRetired {
        request_id: u64,
        generation: u64,
    },
    PlacementAborted {
        request_id: u64,
    },
    PlacementSwitchFailed {
        request_id: u64,
    },
    SetVst3PanelVisible {
        visible: bool,
    },
    SetVst3VideoCompact {
        compact: bool,
    },
    SetVst3PanelPos {
        pos: [f32; 2],
    },
    Vst3ShowSlotGui {
        idx: usize,
        path: String,
    },
    Vst3HideSlotGui {
        idx: usize,
        path: String,
    },
    Vst3SetBypass {
        idx: usize,
        path: String,
        bypass: bool,
    },
    Vst3LoadChainSlot {
        slot_idx: usize,
    },
    Vst3SaveChainSlot {
        slot_idx: usize,
    },
    VideoAdjustLoadSlot {
        slot_idx: usize,
    },
    VideoAdjustSaveSlot {
        slot_idx: usize,
    },
    SeekToStartAndPlay,
    TogglePlay,
    ToggleMute,
    ToggleLoop,
    AdvanceAbRepeat,
    ToggleContinuous,
    FinishVolumeDrag {
        volume: f64,
    },
    SetVolume {
        volume: f64,
        persist: bool,
    },
    SetVideoAdjustments {
        adjustments: crate::creative_lut::VideoAdjustments,
        persist: bool,
    },
    RequestVideoScaleSettings {
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
    },
    SetVideoAnime4kBudget {
        budget: anime4k_policy::VideoAnime4kBudgetPreset,
    },
    RemeasureVideoAnime4k,
    VideoScaleSettingsCommitted {
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
        toast: Option<String>,
    },
    SetPlaybackSpeed {
        speed: f64,
    },
    StepPlaybackSpeed {
        delta: i32,
    },
    CopyFrameToClipboard,
    FrameStep {
        direction: i32,
    },
    AddBookmarkCurrent,
    AddBookmarkAt {
        target_secs: f64,
    },
    SetPinCurrent {
        clicked_secs: f64,
    },
    SetPinAt {
        target_secs: f64,
    },
    /// 動画 HUD 2 段化リデザイン (Phase 4): 前/次マーカーへジャンプ。
    /// `next=true` で次マーカー (= K キー)、`false` で前マーカー (= J キー)。
    JumpMarker {
        next: bool,
    },
    /// 動画 HUD 2 段化リデザイン (Phase 5): 現在フレームをキャプチャ保存フォルダへ保存
    /// (= Ctrl+S と等価)。
    SaveFrameToFile,
    SetBookmarkTitle {
        id: i64,
        title: String,
    },
    DeleteBookmark {
        id: i64,
    },
    DeletePin,
    /// 一括ブックマーク登録 (YouTube コメント形式のチャプター列)。
    /// 時刻の表記精度を含む解析結果。タイトルが空文字なら NULL 保存。
    BulkAddBookmarks {
        entries: Vec<crate::video_bookmarks_parser::ParsedEntry>,
    },
    /// 現在再生中の動画のブックマーク一覧をクリップボードへコピー。
    /// `seconds_only` が true なら整数秒へ floor、false なら小数 3 桁 (ms 精度) で出力。
    ExportBookmarksToClipboard {
        seconds_only: bool,
    },
    /// 現在再生中の動画のブックマークを全削除。
    ClearAllBookmarksForCurrent,
    OpenExternalUrl {
        url: String,
    },
    /// 右パネル先頭の★行クリック。解決済みの新レーティング (0..=5)。
    SetRating {
        stars: u8,
    },
    ToggleTag {
        name: String,
    },
    AddTag {
        name: String,
    },
    RemoveTag {
        name: String,
    },
    OpenTagViewForTag {
        name: String,
    },
    /// 音量ノーマライズボタン左クリック (3 状態モデル: Off → ON 化 / OnApplied → OFF 化 /
    /// OnUnmeasured → スキャン起動)。詳細は `App::handle_toggle_normalize`。
    ToggleNormalize,
    ToggleAudioEffects,
    /// 音量ノーマライズボタン右クリック (どの状態からでもグローバル OFF 化、救済経路)。
    DisableNormalize,
    /// スキャン中の進捗パネル × ボタン or ESC でキャンセル。
    CancelNormalizeScan,
}

#[cfg(windows)]
const OUTPUT_EVENT_LATEST_MOUSE_MOVE: usize = 0;
#[cfg(windows)]
const OUTPUT_EVENT_LATEST_SEEK_THUMBNAIL: usize = 1;
#[cfg(windows)]
const OUTPUT_EVENT_LATEST_VST_PANEL_POS: usize = 2;
#[cfg(windows)]
const OUTPUT_EVENT_LATEST_OVERLAY_INPUT_ROUTING: usize = 3;
#[cfg(windows)]
const OUTPUT_EVENT_LATEST_SEEK_STRIP_MOVE: usize = 4;
#[cfg(windows)]
const OUTPUT_EVENT_LATEST_SEEK_STRIP_PRESENTATION: usize = 5;
#[cfg(windows)]
const OUTPUT_EVENT_LATEST_SLOTS: usize = 6;

#[cfg(windows)]
fn native_output_event_latest_slot(event: &NativeVideoOutputEvent) -> Option<usize> {
    match event {
        NativeVideoOutputEvent::Window(native_window::NativeVideoWindowEvent::MouseMove(_)) => {
            Some(OUTPUT_EVENT_LATEST_MOUSE_MOVE)
        }
        NativeVideoOutputEvent::RequestSeekThumbnail { .. } => {
            Some(OUTPUT_EVENT_LATEST_SEEK_THUMBNAIL)
        }
        NativeVideoOutputEvent::SetVst3PanelPos { .. } => Some(OUTPUT_EVENT_LATEST_VST_PANEL_POS),
        NativeVideoOutputEvent::OverlayInputRouting(_) => {
            Some(OUTPUT_EVENT_LATEST_OVERLAY_INPUT_ROUTING)
        }
        NativeVideoOutputEvent::MoveSeekStrip { .. } => Some(OUTPUT_EVENT_LATEST_SEEK_STRIP_MOVE),
        NativeVideoOutputEvent::SeekStripPresentation(_) => {
            Some(OUTPUT_EVENT_LATEST_SEEK_STRIP_PRESENTATION)
        }
        _ => None,
    }
}

#[cfg(windows)]
struct SequencedNativeOutputEvent {
    sequence: u64,
    source_epoch: u64,
    event: NativeVideoOutputEvent,
    #[cfg(feature = "test-script")]
    ui_smoke_button_dispatch: Option<native_ui_smoke::NativeUiSmokeButtonDispatchMetadata>,
}

#[cfg(windows)]
pub(crate) struct NativeVideoOutputEventEnvelope {
    pub(crate) source_epoch: u64,
    pub(crate) event: NativeVideoOutputEvent,
    #[cfg(feature = "test-script")]
    pub(crate) ui_smoke_button_dispatch:
        Option<native_ui_smoke::NativeUiSmokeButtonDispatchMetadata>,
}

#[cfg(windows)]
struct NativeOutputEventBusShared {
    next_sequence: AtomicU64,
    latest: Mutex<Vec<Option<SequencedNativeOutputEvent>>>,
    channel_fault: Arc<NativeChannelFaults>,
    ui_wake: Arc<VideoUiWake>,
}

#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct NativeOutputEventSender {
    lossless_tx: crossbeam_channel::Sender<SequencedNativeOutputEvent>,
    shared: Arc<NativeOutputEventBusShared>,
}

#[cfg(windows)]
struct NativeOutputEventReceiver {
    lossless_rx: crossbeam_channel::Receiver<SequencedNativeOutputEvent>,
    shared: Arc<NativeOutputEventBusShared>,
}

#[cfg(windows)]
fn native_output_event_bus(
    capacity: usize,
    channel_fault: Arc<NativeChannelFaults>,
    ui_wake: Arc<VideoUiWake>,
) -> (NativeOutputEventSender, NativeOutputEventReceiver) {
    let (lossless_tx, lossless_rx) = crossbeam_channel::bounded(capacity);
    let shared = Arc::new(NativeOutputEventBusShared {
        next_sequence: AtomicU64::new(1),
        latest: Mutex::new((0..OUTPUT_EVENT_LATEST_SLOTS).map(|_| None).collect()),
        channel_fault,
        ui_wake,
    });
    (
        NativeOutputEventSender {
            lossless_tx,
            shared: Arc::clone(&shared),
        },
        NativeOutputEventReceiver {
            lossless_rx,
            shared,
        },
    )
}

#[cfg(windows)]
impl NativeOutputEventSender {
    pub(crate) fn send(&self, source_epoch: u64, event: NativeVideoOutputEvent) {
        self.send_inner(
            source_epoch,
            event,
            #[cfg(feature = "test-script")]
            None,
        );
    }

    #[cfg(feature = "test-script")]
    pub(crate) fn send_with_ui_smoke_button_dispatch(
        &self,
        source_epoch: u64,
        event: NativeVideoOutputEvent,
        dispatch: native_ui_smoke::NativeUiSmokeButtonDispatchMetadata,
    ) {
        self.send_inner(source_epoch, event, Some(dispatch));
    }

    fn send_inner(
        &self,
        source_epoch: u64,
        event: NativeVideoOutputEvent,
        #[cfg(feature = "test-script")] ui_smoke_button_dispatch: Option<
            native_ui_smoke::NativeUiSmokeButtonDispatchMetadata,
        >,
    ) {
        let sequence = self.shared.next_sequence.fetch_add(1, Ordering::Relaxed);
        let queued = SequencedNativeOutputEvent {
            sequence,
            source_epoch,
            event,
            #[cfg(feature = "test-script")]
            ui_smoke_button_dispatch,
        };
        if let Some(slot) = native_output_event_latest_slot(&queued.event) {
            match self.shared.latest.lock() {
                Ok(mut latest) => latest[slot] = Some(queued),
                Err(_) => self.shared.channel_fault.record(
                    NativeChannelRoute::OutputEvent,
                    NativeChannelFaultKind::Poisoned,
                ),
            }
            self.shared.ui_wake.wake();
            return;
        }
        match self.lossless_tx.try_send(queued) {
            Ok(()) => {}
            Err(crossbeam_channel::TrySendError::Full(_)) => self.shared.channel_fault.record(
                NativeChannelRoute::OutputEvent,
                NativeChannelFaultKind::Overflow,
            ),
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                self.shared.channel_fault.record(
                    NativeChannelRoute::OutputEvent,
                    NativeChannelFaultKind::Disconnected,
                )
            }
        }
        self.shared.ui_wake.wake();
    }

    pub(crate) fn wake_ui(&self) {
        self.shared.ui_wake.wake();
    }

    fn publish_seek_strip_presentation(
        &self,
        source_epoch: u64,
        event: seek_strip::SeekStripPresentationEvent,
    ) -> Result<(), ()> {
        let sequence = self.shared.next_sequence.fetch_add(1, Ordering::Relaxed);
        let queued = SequencedNativeOutputEvent {
            sequence,
            source_epoch,
            event: NativeVideoOutputEvent::SeekStripPresentation(event),
            #[cfg(feature = "test-script")]
            ui_smoke_button_dispatch: None,
        };
        match self.shared.latest.lock() {
            Ok(mut latest) => {
                latest[OUTPUT_EVENT_LATEST_SEEK_STRIP_PRESENTATION] = Some(queued);
                self.shared.ui_wake.wake();
                Ok(())
            }
            Err(_) => {
                self.shared.channel_fault.record(
                    NativeChannelRoute::OutputEvent,
                    NativeChannelFaultKind::Poisoned,
                );
                self.shared.ui_wake.wake();
                Err(())
            }
        }
    }
}

#[cfg(windows)]
impl NativeOutputEventReceiver {
    fn drain(&self) -> Vec<NativeVideoOutputEventEnvelope> {
        let mut events: Vec<_> = self.lossless_rx.try_iter().collect();
        match self.shared.latest.lock() {
            Ok(mut latest) => events.extend(latest.iter_mut().filter_map(Option::take)),
            Err(_) => self.shared.channel_fault.record(
                NativeChannelRoute::OutputEvent,
                NativeChannelFaultKind::Poisoned,
            ),
        }
        events.sort_unstable_by_key(|event| event.sequence);
        events
            .into_iter()
            .map(|event| NativeVideoOutputEventEnvelope {
                source_epoch: event.source_epoch,
                event: event.event,
                #[cfg(feature = "test-script")]
                ui_smoke_button_dispatch: event.ui_smoke_button_dispatch,
            })
            .collect()
    }
}

/// [`VideoPlayer::seek_relative`] の結果。
/// 境界 (先頭 / 末尾) に達して実シークを発行しなかったケースを呼び出し側が
/// 検出し、トースト表示に振り替えるために使う。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelativeSeekOutcome {
    /// 実シークを発行した (通常)。
    Seeked,
    /// 既に動画先頭に居て、これ以上戻れなかった。
    AtStart,
    /// 既に動画末尾に居て、これ以上進めなかった。
    AtEnd,
}

#[cfg(windows)]
pub(crate) struct SwitchSourcePayload {
    video_rx: crossbeam_channel::Receiver<VideoFrame>,
    clock: Arc<AvClock>,
    user_seek_coalesce: Arc<Mutex<UserSeekCoalesceState>>,
    engine_event_tx: EngineEventSender,
    displayed_frame_seq: Arc<AtomicU64>,
    last_displayed_pts_bits: Arc<AtomicU64>,
    frame_step_active: Arc<AtomicBool>,
    duration_secs_bits: Arc<AtomicU64>,
    /// 新ソースの decoder/UI と共有する動的状態 (per-frame プレゼン経路 /
    /// デインターレース)。fast-swap 経路でも presenter の present_stats が
    /// 同じ Arc を握り直す。
    dynamic: Arc<crate::video::decoder::VideoDynamicState>,
    /// A/V sync drift デバッグ用 atomic bundle。`VideoPlayer.audio_diagnostics` と
    /// 同じ Arc を渡す (fast-swap 経路でも引き継がれる)。
    audio_diagnostics: Arc<crate::video::audio_diagnostics::AudioDiagnostics>,
    source_epoch: u64,
    user_rotation: crate::rotation_db::Rotation,
    fallback_file_name: String,
    show_preparing_overlay: bool,
}

/// Queue acceptance is distinct from presenter rendering and HWND visibility.
#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NativeOverlayToastDelivery {
    Queued,
    NoNativeOutput,
    QueueFull,
    OutputClosed,
}

#[cfg(windows)]
enum NativeVideoOutputCommand {
    SetHoverThumbnail {
        thumbnail: Option<native_presenter::NativeOverlayThumbnail>,
    },
    SetHoverPreviewPinned {
        pinned: bool,
    },
    SetTimelineMarkers {
        markers: Vec<native_presenter::NativeOverlayTimelineMarker>,
    },
    SetJumpEntries {
        entries: Vec<native_presenter::NativeOverlayJumpEntry>,
    },
    SetTranscriptSnapshot {
        snapshot: crate::transcript_display::TranscriptSnapshot,
    },
    SetVideoGrade {
        grade: crate::creative_lut::VideoGradeSnapshot,
    },
    SetPanoramaPose {
        panorama_pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
    },
    SetVideoSourceRotation {
        source_epoch: u64,
        rotation: crate::rotation_db::Rotation,
    },
    SetVideoDisplayMirror {
        mirror_x: bool,
    },
    SetVideoZoomState {
        state: Option<crate::video::zoom_view::VideoZoomState>,
    },
    SetDisplayColorTransform {
        snapshot: Option<NativeDisplayColorSnapshot>,
    },
    SetVideoCanvasColor {
        color: [u8; 3],
    },
    StartAnime4kMeasurement,
    SetAnime4kState {
        budget: anime4k_policy::VideoAnime4kBudgetPreset,
        status: native_presenter::NativeVideoAnime4kStatus,
    },
    RequestVideoScaleSettings {
        identity: VideoScaleRequestIdentity,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
        origin: VideoScaleChangeOrigin,
    },
    SetMetadata {
        metadata: Option<native_presenter::NativeOverlayMetadata>,
    },
    SetChromeSnapshot {
        snapshot: NativeChromeSnapshot,
        source_epoch: u64,
    },
    ResetSidePanelSession,
    SetLoopEnabled {
        enabled: bool,
    },
    /// 一時的な A-B の表示状態。render core が同値更新を抑制する。
    SetAbRepeat {
        state: AbRepeatState,
    },
    /// HUD ボタン表示用のループモード (= ユーザー設定の video_loop_mode、display mode)。
    /// 再生挙動には `SetLoopEnabled` の bool を使う (= effective mode から導出)。
    /// 「BM モード設定 + BM 無し動画」のとき、ボタン表示は BM のまま、挙動は Full と等価。
    SetLoopMode {
        mode: crate::settings::VideoLoopMode,
    },
    SetContinuousMode {
        mode: VideoContinuousMode,
    },
    SetVst3Available {
        available: bool,
    },
    SetHudDimmed {
        dimmed: bool,
    },
    SetTextContrast {
        contrast: crate::settings::TextContrast,
    },
    SetChecked {
        checked: bool,
    },
    SetVideoCompact {
        compact: bool,
    },
    SetVideoGeometry {
        num: u32,
        den: u32,
        orientation: display_metadata::VideoOrientation,
    },
    SetVst3Panel {
        panel: Option<native_presenter::NativeOverlayVst3Panel>,
    },
    SetPlaybackStatus {
        first_frame_presented: bool,
        error: Option<String>,
        /// 動画オープン中の進捗 (`first_frame_presented = false` の間だけ HUD に出る)。
        prep_status: avio_progress::PreparingStatus,
    },
    ShowToast {
        text: String,
        kind: crate::feedback::FeedbackKind,
        centered: bool,
        /// App-resolved lifetime/fade, or None for native-origin default timing.
        /// Immediate seek feedback carries resolved timing without preference scaling.
        linger: Option<crate::feedback::ResolvedFeedbackTiming>,
    },
    SetTileOverlay {
        tile_overlay: Option<native_presenter::NativeOverlayTileOverlay>,
    },
    SetSeekStrip {
        seek_strip: Option<native_presenter::NativeOverlaySeekStrip>,
        material_availability: seek_strip::SeekStripMaterialState,
    },
    SetRingPickerOverlay {
        overlay: Option<native_presenter::NativeOverlayRingPicker>,
    },
    OpenShortcutHelp,
    SetRingGuideOverlay {
        overlay: Option<native_presenter::NativeOverlayRingGuide>,
    },
    // SetNavigationPreview/SwitchSource は `app/` 経由でのみ構築される (= bin 専属の
    // `app` 経路。lib.rs では `app` が stub のため lib 視点では dead variant)。
    #[allow(dead_code)]
    SetNavigationPreview {
        preview: Option<native_presenter::NativeOverlayNavigationPreview>,
    },
    #[allow(dead_code)]
    SwitchSource {
        payload: Box<SwitchSourcePayload>,
    },
    #[allow(dead_code)]
    PreparePlacement {
        request_id: u64,
        placement: NativeVideoPlacement,
        owner_hwnd: u64,
        rect: windows::Win32::Foundation::RECT,
        activate_on_show: bool,
        visible: bool,
        chrome_host: Option<NativeDetachedChromeHost>,
    },
    CommitPlacement {
        request_id: u64,
        generation: u64,
    },
    RetirePlacement {
        request_id: u64,
        generation: u64,
    },
    AbortPlacement {
        request_id: u64,
    },
    SetZOrderRecoveryPermit {
        permitted: bool,
    },
    /// native presenter HWND の `push_native_event` を経由しない pointer 活動を
    /// 伝搬する。NativeEguiOverlay の cursor auto-hide タイマをリセットして
    /// 即時にカーソルを再表示するため。
    MarkCursorActivity,
    /// キー操作後の HUD 更新など、カーソル auto-hide タイマには触れずに
    /// native overlay の再描画だけを要求する。
    RequestOverlayRender,
    /// 音量ノーマライズの UI 状態 + 進捗 snapshot を native overlay に配信する。
    /// App 側 `update` で normalize_ui_states と normalize_state.progress を読んで
    /// `NormalizeOverlayState` を作り、毎フレーム送る。overlay 側はボタン色 +
    /// (Scanning 中) 進捗パネルの描画に使う。
    SetNormalizeOverlayState {
        state: crate::video::normalize_types::NormalizeOverlayState,
    },
    /// HUD overlay HWND を VST GUI より前面に上げ直す。VST z-order 操作後の hook、
    /// render の cursor observation 評価 (activation zone 検知)、HUD wndproc の
    /// `WM_WINDOWPOSCHANGING` などから発火される。pump が pop して
    /// 即時 → 16ms → 64ms の short retry burst で `SetWindowPos(hud, HWND_TOPMOST, ...)`
    /// を呼ぶ (VST IPC が非同期で z-order を動かしても拾えるように)。
    RaiseHudToTop {
        diagnostic: Option<native_window::NativeRaiseSample>,
    },
    /// native presenter HWND を pump thread 側で前面・foreground に戻す。
    ///
    /// PrintScreen / Snipping Tool などで一度 foreground が外部プロセスへ移ったあと、
    /// egui 側の黒 backdrop が presenter HWND より前に残ることがある。UI thread から
    /// `SetWindowPos` / `SetForegroundWindow` すると DWM / HWND owner 待ちで
    /// 固まるリスクがあるため、command 経由で HWND 所有スレッドに再アサートさせる。
    RaisePresenterToFront,
    /// Hidden presenter lifecycle (動画→音声モード / tray residency): presenter
    /// ウィンドウと HUD overlay を
    /// 表示 / 非表示にする。`visible=false` = presenter ループが「consume-and-hold」モードに
    /// 入り、present() を呼ばず drain + frame selection + present 成功時 bookkeeping だけを
    /// 続けて最新フレームを hold する (音声は無改変 = 無中断)。`visible=true` = hold して
    /// いたフレームを 1 回 present してから show_and_raise で復帰する。処理後に presenter
    /// pump が typed `WindowHostState` 適用後に output-lifetime の
    /// `NativePresenterVisibility` を更新し、render と App が同じ状態を参照できるようにする。
    // App (bin 専属) からのみ構築される。lib build では app が stub のため dead に見える。
    #[allow(dead_code)]
    SetWindowVisible {
        visible: bool,
    },
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct VideoScaleRequestIdentity {
    source_epoch: u64,
    revision: u64,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VideoScaleSettingsRequest {
    identity: VideoScaleRequestIdentity,
    filter: crate::settings::VideoScaleFilter,
    smoothing_percent: u32,
    anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
    origin: VideoScaleChangeOrigin,
}

#[cfg(windows)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum VideoScaleApplyRejectReason {
    NoFrame,
    NoPrepared,
    RequestMismatch {
        prepared_revision: u64,
        current_revision: u64,
    },
    SourceChanged {
        prepared_source_epoch: u64,
        current_source_epoch: u64,
    },
    SignatureChanged {
        fields: Vec<&'static str>,
    },
}

#[cfg(windows)]
impl VideoScaleApplyRejectReason {
    fn code(&self) -> &'static str {
        match self {
            Self::NoFrame => "no_frame",
            Self::NoPrepared => "no_prepared",
            Self::RequestMismatch { .. } => "request_mismatch",
            Self::SourceChanged { .. } => "source_changed",
            Self::SignatureChanged { .. } => "signature_changed",
        }
    }
}

/// The renderer source's single owner of an unapplied scale selection.
/// Prepared D3D resources are subordinate to the `Prepared` state and are
/// discarded whenever this owner is replaced or its source is torn down.
#[cfg(windows)]
#[derive(Debug, Default)]
enum SourceVideoScaleState {
    #[default]
    Idle,
    AwaitingFrame(VideoScaleSettingsRequest),
    Preparing(VideoScaleSettingsRequest),
    Prepared(VideoScaleSettingsRequest),
}

#[cfg(windows)]
impl SourceVideoScaleState {
    fn has_desired(&self) -> bool {
        !matches!(self, Self::Idle)
    }

    fn replace_desired(&mut self, request: VideoScaleSettingsRequest) {
        *self = Self::AwaitingFrame(request);
    }

    fn begin_preparing(
        &mut self,
        source_epoch: u64,
        frame_available: bool,
    ) -> Result<Option<VideoScaleSettingsRequest>, VideoScaleApplyRejectReason> {
        if !frame_available {
            return Err(VideoScaleApplyRejectReason::NoFrame);
        }
        match std::mem::take(self) {
            Self::Idle => Ok(None),
            Self::AwaitingFrame(request) => {
                if request.identity.source_epoch != source_epoch {
                    return Err(VideoScaleApplyRejectReason::SourceChanged {
                        prepared_source_epoch: request.identity.source_epoch,
                        current_source_epoch: source_epoch,
                    });
                }
                *self = Self::Preparing(request);
                Ok(Some(request))
            }
            state @ (Self::Preparing(_) | Self::Prepared(_)) => {
                *self = state;
                Err(VideoScaleApplyRejectReason::NoPrepared)
            }
        }
    }

    fn mark_prepared(
        &mut self,
        identity: VideoScaleRequestIdentity,
    ) -> Result<VideoScaleSettingsRequest, VideoScaleApplyRejectReason> {
        let state = std::mem::take(self);
        let request = match state {
            Self::Preparing(request) => request,
            other => {
                *self = other;
                return Err(VideoScaleApplyRejectReason::NoPrepared);
            }
        };
        if request.identity.source_epoch != identity.source_epoch {
            return Err(VideoScaleApplyRejectReason::SourceChanged {
                prepared_source_epoch: request.identity.source_epoch,
                current_source_epoch: identity.source_epoch,
            });
        }
        if request.identity.revision != identity.revision {
            return Err(VideoScaleApplyRejectReason::RequestMismatch {
                prepared_revision: request.identity.revision,
                current_revision: identity.revision,
            });
        }
        *self = Self::Prepared(request);
        Ok(request)
    }

    fn complete_prepared(
        &mut self,
        identity: VideoScaleRequestIdentity,
    ) -> Result<VideoScaleSettingsRequest, VideoScaleApplyRejectReason> {
        let state = std::mem::take(self);
        let request = match state {
            Self::Prepared(request) => request,
            other => {
                *self = other;
                return Err(VideoScaleApplyRejectReason::NoPrepared);
            }
        };
        if request.identity.source_epoch != identity.source_epoch {
            return Err(VideoScaleApplyRejectReason::SourceChanged {
                prepared_source_epoch: request.identity.source_epoch,
                current_source_epoch: identity.source_epoch,
            });
        }
        if request.identity.revision != identity.revision {
            return Err(VideoScaleApplyRejectReason::RequestMismatch {
                prepared_revision: request.identity.revision,
                current_revision: identity.revision,
            });
        }
        Ok(request)
    }

    fn discard_current(&mut self) -> Option<VideoScaleSettingsRequest> {
        match std::mem::take(self) {
            Self::Idle => None,
            Self::AwaitingFrame(request) | Self::Preparing(request) | Self::Prepared(request) => {
                Some(request)
            }
        }
    }

    fn restore_desired(&mut self, request: VideoScaleSettingsRequest) {
        *self = Self::AwaitingFrame(request);
    }

    /// A geometry event invalidates only dimension-dependent preparation. The
    /// user's desired selection remains owned by this source and is evaluated
    /// again against the new frame/target signature.
    fn invalidate_preparation_and_keep_desired(&mut self) -> bool {
        let request = match std::mem::take(self) {
            Self::Idle => return false,
            Self::AwaitingFrame(request) | Self::Preparing(request) | Self::Prepared(request) => {
                request
            }
        };
        *self = Self::AwaitingFrame(request);
        true
    }

    fn discard_source(&mut self, source_epoch: u64) {
        if let Self::AwaitingFrame(request) | Self::Preparing(request) | Self::Prepared(request) =
            self
        {
            debug_assert_eq!(request.identity.source_epoch, source_epoch);
        }
        *self = Self::Idle;
    }
}

/// The native output context's single owner of the most recent frame.
///
/// A successfully presented GPU frame is released back to reader key 1 by
/// `NativeRenderCore`, so both `Hidden` and `Visible` frames can be presented
/// again without a render-thread re-arm acquire. `Visible::fence` belongs to
/// the core that last copied the frame and is used only after that frame is
/// displaced into the disposal-only retire queue.
#[cfg(any(windows, test))]
enum FramePresentationState<F> {
    Empty,
    Hidden { frame: F },
    Visible { frame: F, fence: u64 },
}

/// Pump-published native presenter visibility.
///
/// `WindowHostState` on the window-pump thread is the authority. Both the App and
/// render loop keep a clone of this projection; neither maintains an independent
/// hidden/visible flag. In particular, replacing `PresenterSourceState` must not
/// replace or reset this output-lifetime state.
#[cfg(any(windows, test))]
#[derive(Clone)]
struct NativePresenterVisibility {
    hidden: Arc<AtomicBool>,
}

#[cfg(any(windows, test))]
impl NativePresenterVisibility {
    fn new(initial_visibility: NativeVideoInitialVisibility) -> Self {
        Self {
            hidden: Arc::new(AtomicBool::new(!initial_visibility.is_visible())),
        }
    }

    fn is_hidden(&self) -> bool {
        self.hidden.load(Ordering::Acquire)
    }

    /// Publish the visibility after the pump has applied the matching typed
    /// `WindowHostState` transition.
    fn publish_hidden(&self, hidden: bool) {
        self.hidden.store(hidden, Ordering::Release);
    }
}

#[cfg(any(windows, test))]
enum DisplacedPresentation<F> {
    Hidden { frame: F },
    Visible { frame: F, fence: u64 },
}

#[cfg(any(windows, test))]
impl<F> FramePresentationState<F> {
    fn replace_hidden(&mut self, frame: F) -> Option<DisplacedPresentation<F>> {
        let previous = std::mem::replace(self, Self::Hidden { frame });
        Self::into_displaced(previous)
    }

    fn replace_visible(&mut self, frame: F, fence: u64) -> Option<DisplacedPresentation<F>> {
        let previous = std::mem::replace(self, Self::Visible { frame, fence });
        Self::into_displaced(previous)
    }

    fn hide(&mut self) {
        let previous = std::mem::replace(self, Self::Empty);
        *self = match previous {
            Self::Visible { frame, .. } | Self::Hidden { frame } => Self::Hidden { frame },
            Self::Empty => Self::Empty,
        };
    }

    fn frame(&self) -> Option<&F> {
        match self {
            Self::Empty => None,
            Self::Hidden { frame } | Self::Visible { frame, .. } => Some(frame),
        }
    }

    fn visible_frame(&self) -> Option<&F> {
        match self {
            Self::Visible { frame, .. } => Some(frame),
            Self::Empty | Self::Hidden { .. } => None,
        }
    }

    fn mark_current_visible(&mut self, fence: u64) -> bool {
        let previous = std::mem::replace(self, Self::Empty);
        match previous {
            Self::Empty => false,
            Self::Hidden { frame } | Self::Visible { frame, .. } => {
                *self = Self::Visible { frame, fence };
                true
            }
        }
    }

    fn take_displaced(&mut self) -> Option<DisplacedPresentation<F>> {
        let previous = std::mem::replace(self, Self::Empty);
        Self::into_displaced(previous)
    }

    fn should_represent_for_visual_change(&self, changed: bool) -> bool {
        changed && matches!(self, Self::Visible { .. })
    }

    fn is_hidden(&self) -> bool {
        matches!(self, Self::Hidden { .. })
    }

    #[cfg(test)]
    fn is_visible(&self) -> bool {
        matches!(self, Self::Visible { .. })
    }

    fn into_displaced(state: Self) -> Option<DisplacedPresentation<F>> {
        match state {
            Self::Empty => None,
            Self::Hidden { frame } => Some(DisplacedPresentation::Hidden { frame }),
            Self::Visible { frame, fence } => Some(DisplacedPresentation::Visible { frame, fence }),
        }
    }
}

#[cfg(windows)]
const NATIVE_COMMAND_LATEST_SLOTS: usize = 39;

#[cfg(all(windows, test))]
mod cvd_transport_tests {
    use super::*;

    fn snapshot(kind: crate::cvd_sim::CvdSimKind) -> NativeDisplayColorSnapshot {
        NativeDisplayColorSnapshot {
            transform: crate::cvd_sim::transform(kind, 100),
            label: crate::cvd_sim::label(kind, 100),
        }
    }

    #[test]
    fn native_cvd_transport_uses_latest_slot_and_exact_deduplication() {
        let mut output = NativeVideoOutput::disconnected_for_test();
        let fault = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = native_command_bus(8, Arc::clone(&fault));
        output.command_tx = tx;
        assert!(
            output
                .last_display_color_transform
                .lock()
                .unwrap()
                .is_none()
        );
        let selected = snapshot(crate::cvd_sim::CvdSimKind::Tritan);
        let command = NativeVideoOutputCommand::SetDisplayColorTransform {
            snapshot: Some(selected.clone()),
        };
        assert_eq!(native_command_latest_slot(&command), Some(35));
        assert_eq!(NATIVE_COMMAND_LATEST_SLOTS, 39);
        output.set_display_color_transform(Some(selected.clone()));
        let first = rx.drain();
        assert!(
            matches!(&first[..], [NativeVideoOutputCommand::SetDisplayColorTransform { snapshot: Some(actual) }] if actual == &selected)
        );
        output.set_display_color_transform(Some(selected.clone()));
        assert!(
            rx.drain().is_empty(),
            "identical snapshots must not wake/render again"
        );
        let mut changed_label = selected.clone();
        changed_label.label.push_str(" label");
        output.set_display_color_transform(Some(changed_label));
        assert_eq!(
            rx.drain().len(),
            1,
            "indicator metadata shares the snapshot owner"
        );
        output.set_display_color_transform(Some(selected));
        output.set_display_color_transform(None);
        assert!(matches!(
            &rx.drain()[..],
            [NativeVideoOutputCommand::SetDisplayColorTransform { snapshot: None }]
        ));
        assert!(fault.snapshot().is_empty());
    }

    #[test]
    fn native_cvd_latest_slot_assignments_are_unique_and_in_bounds() {
        // The exhaustive command match is the allowlist. Check every numeric
        // slot, including the existing reserved gap, when a command is added.
        let source = include_str!("mod.rs");
        let body = source
            .split_once("\nfn native_command_latest_slot(")
            .unwrap()
            .1
            .split_once("struct SequencedNativeCommand")
            .unwrap()
            .0;
        let slots: Vec<usize> = body
            .split("=> Some(")
            .skip(1)
            .map(|tail| tail.split_once(')').unwrap().0.parse().unwrap())
            .collect();
        let unique: std::collections::HashSet<_> = slots.iter().copied().collect();
        assert_eq!(slots.len(), unique.len());
        assert!(slots.iter().all(|slot| *slot < NATIVE_COMMAND_LATEST_SLOTS));
        assert!(unique.contains(&35));
        assert_eq!(
            unique.len(),
            NATIVE_COMMAND_LATEST_SLOTS - 1,
            "slot 29 remains reserved"
        );
    }

    fn frame(pts_secs: f64) -> VideoFrame {
        VideoFrame {
            width: 1,
            height: 1,
            data: VideoFrameData::Cpu(vec![25, 110, 190, 255]),
            sar_num: 1,
            sar_den: 1,
            pts_secs,
            seek_serial: 0,
            orientation: display_metadata::VideoOrientation::IDENTITY,
        }
    }

    #[derive(Default)]
    struct RecordingDisplayColorPresenter {
        updates: Vec<Option<NativeDisplayColorSnapshot>>,
        presents: Vec<(f64, u32)>,
        last_fence: u64,
        update_error: Option<&'static str>,
        present_error: Option<&'static str>,
    }

    impl NativeDisplayColorCommandPresenter for RecordingDisplayColorPresenter {
        fn update_display_color(
            &mut self,
            snapshot: Option<NativeDisplayColorSnapshot>,
        ) -> Result<(), String> {
            self.updates.push(snapshot);
            self.update_error.map_or(Ok(()), |error| Err(error.into()))
        }

        fn present_display_color_frame(
            &mut self,
            frame: &VideoFrame,
            sync_interval: u32,
        ) -> Result<u64, String> {
            self.presents.push((frame.pts_secs, sync_interval));
            if let Some(error) = self.present_error {
                return Err(error.into());
            }
            self.last_fence += 1;
            Ok(self.last_fence)
        }

        fn display_color_completed_copy_fence(&self) -> Option<u64> {
            Some(self.last_fence)
        }
    }

    fn scale_request() -> VideoScaleSettingsRequest {
        VideoScaleSettingsRequest {
            identity: VideoScaleRequestIdentity {
                source_epoch: 7,
                revision: 11,
            },
            filter: crate::settings::VideoScaleFilter::Standard,
            smoothing_percent: 70,
            anime4k_variant: None,
            origin: VideoScaleChangeOrigin::Panel,
        }
    }

    fn scale_state_snapshot(
        state: &SourceVideoScaleState,
    ) -> (&'static str, Option<VideoScaleSettingsRequest>) {
        match state {
            SourceVideoScaleState::Idle => ("idle", None),
            SourceVideoScaleState::AwaitingFrame(request) => ("awaiting", Some(*request)),
            SourceVideoScaleState::Preparing(request) => ("preparing", Some(*request)),
            SourceVideoScaleState::Prepared(request) => ("prepared", Some(*request)),
        }
    }

    struct DisplayColorCommandFixture {
        current: Option<NativeDisplayColorSnapshot>,
        presenter: RecordingDisplayColorPresenter,
        frames: NativeFrameOutputContext,
        scale_state: SourceVideoScaleState,
        clock: AvClock,
    }

    impl DisplayColorCommandFixture {
        fn dispatch(&mut self, command: NativeVideoOutputCommand) -> Result<bool, String> {
            handle_native_display_color_command(
                command,
                &mut self.current,
                &mut self.presenter,
                &mut self.frames,
                1,
            )
        }
    }

    #[test]
    fn native_cvd_command_repaints_visible_frames_without_consuming_scale_preparation() {
        let selected = snapshot(crate::cvd_sim::CvdSimKind::Tritan);
        let reduced = NativeDisplayColorSnapshot {
            transform: crate::cvd_sim::transform(crate::cvd_sim::CvdSimKind::Tritan, 40),
            label: crate::cvd_sim::label(crate::cvd_sim::CvdSimKind::Tritan, 40),
        };
        let request = scale_request();
        for scale_phase in 0..4 {
            for paused in [true, false] {
                for visibility in ["empty", "hidden", "visible"] {
                    let mut frames = NativeFrameOutputContext::new();
                    frames.present_retire.push_back((frame(1.0), 8));
                    frames.present_retire.push_back((frame(2.0), 100));
                    match visibility {
                        "hidden" => frames.hold_hidden(frame(3.0)),
                        "visible" => frames.commit_presented(frame(3.0), 9),
                        _ => {}
                    }
                    let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
                    clock.set_playing(!paused);
                    let mut fixture = DisplayColorCommandFixture {
                        current: None,
                        presenter: RecordingDisplayColorPresenter {
                            last_fence: 9,
                            ..Default::default()
                        },
                        frames,
                        scale_state: match scale_phase {
                            0 => SourceVideoScaleState::Idle,
                            1 => SourceVideoScaleState::AwaitingFrame(request),
                            2 => SourceVideoScaleState::Preparing(request),
                            _ => SourceVideoScaleState::Prepared(request),
                        },
                        clock,
                    };
                    let scale_before = scale_state_snapshot(&fixture.scale_state);
                    // Exercise the actual command variant through the same dispatch
                    // and bookkeeping used by the production output thread. Scale
                    // state is deliberately outside the handler's ownership boundary.
                    let mut expected_presents = 0;
                    for (next, changed) in [
                        (Some(selected.clone()), true),
                        (Some(selected.clone()), false),
                        (Some(reduced.clone()), true),
                        (Some(reduced.clone()), false),
                        (None, true),
                        (None, false),
                    ] {
                        assert_eq!(
                            fixture.dispatch(NativeVideoOutputCommand::SetDisplayColorTransform {
                                snapshot: next.clone(),
                            },),
                            Ok(true)
                        );
                        if visibility == "visible" && changed {
                            expected_presents += 1;
                        }
                        assert_eq!(fixture.current, next);
                        assert_eq!(fixture.presenter.updates.last(), Some(&fixture.current));
                        assert_eq!(fixture.presenter.presents.len(), expected_presents);
                        assert!(
                            fixture
                                .presenter
                                .presents
                                .iter()
                                .all(|item| *item == (3.0, 1))
                        );
                        assert_eq!(scale_state_snapshot(&fixture.scale_state), scale_before);
                        assert_eq!(fixture.clock.is_playing(), !paused);
                        match &fixture.frames.presentation {
                            FramePresentationState::Visible { frame, fence } => {
                                assert_eq!(frame.pts_secs, 3.0);
                                assert_eq!(*fence, 9 + expected_presents as u64);
                                assert_eq!(fixture.frames.retire_len(), 1);
                                assert_eq!(fixture.frames.present_retire.front().unwrap().1, 100);
                            }
                            FramePresentationState::Hidden { frame } => {
                                assert_eq!(frame.pts_secs, 3.0);
                                assert_eq!(fixture.frames.retire_len(), 2);
                            }
                            FramePresentationState::Empty => {
                                assert_eq!(fixture.frames.retire_len(), 2);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn native_cvd_command_keeps_initial_snapshot_and_ignores_other_variants() {
        let initial = snapshot(crate::cvd_sim::CvdSimKind::Deutan);
        let mut current = Some(initial.clone());
        let mut presenter = RecordingDisplayColorPresenter::default();
        let mut frames = NativeFrameOutputContext::new();
        frames.commit_presented(frame(3.0), 9);
        assert_eq!(
            handle_native_display_color_command(
                NativeVideoOutputCommand::SetDisplayColorTransform {
                    snapshot: Some(initial.clone()),
                },
                &mut current,
                &mut presenter,
                &mut frames,
                1,
            ),
            Ok(true)
        );
        assert_eq!(current, Some(initial));
        assert!(presenter.presents.is_empty());
        assert_eq!(
            handle_native_display_color_command(
                NativeVideoOutputCommand::SetVideoCanvasColor {
                    color: [20, 30, 40]
                },
                &mut current,
                &mut presenter,
                &mut frames,
                1,
            ),
            Ok(false)
        );
        assert_eq!(presenter.updates.len(), 1);
        assert!(presenter.presents.is_empty());
        assert!(matches!(
            frames.presentation,
            FramePresentationState::Visible { fence: 9, .. }
        ));
    }

    #[test]
    fn native_cvd_command_failures_keep_frame_fences_and_retirement_unchanged() {
        let selected = snapshot(crate::cvd_sim::CvdSimKind::Tritan);
        for update_fails in [true, false] {
            let mut presenter = RecordingDisplayColorPresenter {
                update_error: update_fails.then_some("update failed"),
                present_error: Some("present failed"),
                ..Default::default()
            };
            let mut frames = NativeFrameOutputContext::new();
            frames.commit_presented(frame(3.0), 9);
            frames.present_retire.push_back((frame(1.0), 8));
            let mut current = None;
            let result = handle_native_display_color_command(
                NativeVideoOutputCommand::SetDisplayColorTransform {
                    snapshot: Some(selected.clone()),
                },
                &mut current,
                &mut presenter,
                &mut frames,
                1,
            );
            assert_eq!(
                result,
                if update_fails {
                    Err("update failed".into())
                } else {
                    Ok(true)
                }
            );
            assert_eq!(current, Some(selected.clone()));
            assert_eq!(presenter.presents.len(), usize::from(!update_fails));
            assert!(matches!(
                frames.presentation,
                FramePresentationState::Visible { fence: 9, .. }
            ));
            assert_eq!(frames.retire_len(), 1);
            assert_eq!(frames.present_retire.front().unwrap().1, 8);
        }
    }

    #[test]
    fn native_cvd_failure_mailbox_is_output_owned_and_drained_once() {
        let first = NativeVideoOutput::disconnected_for_test();
        let sibling = NativeVideoOutput::disconnected_for_test();
        publish_native_display_color_failure(&first.display_color_failure, "first pass".into());
        publish_native_display_color_failure(&first.display_color_failure, "later pass".into());
        // A source switch must neither reset nor invalidate this output failure.
        first.source_epoch.store(9, Ordering::Release);
        assert_eq!(
            first
                .display_color_failure
                .lock()
                .unwrap()
                .take()
                .as_deref(),
            Some("first pass")
        );
        assert!(first.display_color_failure.lock().unwrap().take().is_none());
        assert!(sibling.display_color_failure.lock().unwrap().is_none());
    }

    #[test]
    fn native_cvd_player_diagnostic_drain_is_one_shot_and_context_local() {
        let player = VideoPlayer::stream_ready_disconnected_for_test(std::path::PathBuf::from(
            "C:/cvd-mailbox/first.mp4",
        ));
        let sibling = VideoPlayer::stream_ready_disconnected_for_test(std::path::PathBuf::from(
            "C:/cvd-mailbox/sibling.mp4",
        ));
        player.inject_native_display_color_failure_for_test("intermediate allocation".into());
        assert_eq!(
            player.take_native_display_color_failure().as_deref(),
            Some("intermediate allocation")
        );
        assert!(player.take_native_display_color_failure().is_none());
        assert!(sibling.take_native_display_color_failure().is_none());
        // A later independent renderer failure is observable; the App's enabled
        // gate, rather than source epochs or a recovery state, suppresses its toast.
        player.inject_native_display_color_failure_for_test("late overlay failure".into());
        assert_eq!(
            player.take_native_display_color_failure().as_deref(),
            Some("late overlay failure")
        );
    }

    #[test]
    fn native_cvd_initial_snapshot_and_placement_recreation_wiring_are_complete() {
        // These constructors require real HWNDs. Guard their noninteractive
        // config contract here; live placement scenarios stay with release QA.
        let source = include_str!("mod.rs");
        let body = source
            .split_once("\nfn run_native_video_output(")
            .unwrap()
            .1
            .split_once("\nfn ")
            .unwrap()
            .0;
        assert!(body.contains("display_color_transform: config.display_color_transform.clone()"));
        assert!(body.contains("display_color_transform: cur_display_color_transform.clone()"));
        let constructor = source
            .split_once("\n        let initial_display_color_transform =")
            .unwrap()
            .1;
        assert!(constructor.contains("Mutex::new(initial_display_color_transform)"));
    }
}

#[cfg(windows)]
fn native_command_latest_slot(command: &NativeVideoOutputCommand) -> Option<usize> {
    match command {
        NativeVideoOutputCommand::SetHoverThumbnail { .. } => Some(0),
        NativeVideoOutputCommand::SetHoverPreviewPinned { .. } => Some(1),
        NativeVideoOutputCommand::SetTimelineMarkers { .. } => Some(2),
        NativeVideoOutputCommand::SetJumpEntries { .. } => Some(3),
        NativeVideoOutputCommand::SetVideoGrade { .. } => Some(4),
        NativeVideoOutputCommand::SetMetadata { .. } => Some(5),
        NativeVideoOutputCommand::SetChromeSnapshot { .. } => Some(6),
        NativeVideoOutputCommand::SetLoopEnabled { .. } => Some(7),
        NativeVideoOutputCommand::SetLoopMode { .. } => Some(8),
        NativeVideoOutputCommand::SetAbRepeat { .. } => Some(38),
        NativeVideoOutputCommand::SetContinuousMode { .. } => Some(9),
        NativeVideoOutputCommand::SetVst3Available { .. } => Some(10),
        NativeVideoOutputCommand::SetHudDimmed { .. } => Some(11),
        NativeVideoOutputCommand::SetTextContrast { .. } => Some(12),
        NativeVideoOutputCommand::SetChecked { .. } => Some(13),
        NativeVideoOutputCommand::SetVideoCompact { .. } => Some(14),
        NativeVideoOutputCommand::SetVideoGeometry { .. } => Some(15),
        NativeVideoOutputCommand::SetVst3Panel { .. } => Some(16),
        NativeVideoOutputCommand::SetPlaybackStatus { .. } => Some(17),
        NativeVideoOutputCommand::SetTileOverlay { .. } => Some(18),
        NativeVideoOutputCommand::SetRingPickerOverlay { .. } => Some(19),
        NativeVideoOutputCommand::SetRingGuideOverlay { .. } => Some(20),
        NativeVideoOutputCommand::SetNavigationPreview { .. } => Some(21),
        NativeVideoOutputCommand::MarkCursorActivity => Some(22),
        NativeVideoOutputCommand::RequestOverlayRender => Some(23),
        NativeVideoOutputCommand::SetNormalizeOverlayState { .. } => Some(24),
        NativeVideoOutputCommand::RaiseHudToTop { .. } => Some(25),
        NativeVideoOutputCommand::RaisePresenterToFront => Some(26),
        NativeVideoOutputCommand::RequestVideoScaleSettings { .. } => Some(27),
        NativeVideoOutputCommand::SetAnime4kState { .. } => Some(28),
        NativeVideoOutputCommand::SetSeekStrip { .. } => Some(30),
        NativeVideoOutputCommand::SetPanoramaPose { .. } => Some(31),
        NativeVideoOutputCommand::SetVideoDisplayMirror { .. } => Some(36),
        NativeVideoOutputCommand::SetVideoSourceRotation { .. } => Some(37),
        NativeVideoOutputCommand::SetVideoZoomState { .. } => Some(32),
        NativeVideoOutputCommand::SetVideoCanvasColor { .. } => Some(33),
        NativeVideoOutputCommand::SetTranscriptSnapshot { .. } => Some(34),
        NativeVideoOutputCommand::SetDisplayColorTransform { .. } => Some(35),
        NativeVideoOutputCommand::OpenShortcutHelp
        | NativeVideoOutputCommand::ResetSidePanelSession
        | NativeVideoOutputCommand::StartAnime4kMeasurement
        | NativeVideoOutputCommand::ShowToast { .. }
        | NativeVideoOutputCommand::SwitchSource { .. }
        | NativeVideoOutputCommand::PreparePlacement { .. }
        | NativeVideoOutputCommand::CommitPlacement { .. }
        | NativeVideoOutputCommand::RetirePlacement { .. }
        | NativeVideoOutputCommand::AbortPlacement { .. }
        | NativeVideoOutputCommand::SetZOrderRecoveryPermit { .. }
        | NativeVideoOutputCommand::SetWindowVisible { .. } => None,
    }
}

#[cfg(windows)]
struct SequencedNativeCommand {
    sequence: u64,
    command: NativeVideoOutputCommand,
}

#[cfg(windows)]
struct NativeCommandBusShared {
    raise_diagnostics: Option<NativeRaiseCommandDiagnostics>,
    next_sequence: AtomicU64,
    latest: Mutex<Vec<Option<SequencedNativeCommand>>>,
    channel_fault: Arc<NativeChannelFaults>,
}

#[cfg(windows)]
struct NativeRaiseCommandDiagnostics {
    tx: crossbeam_channel::Sender<(native_window::NativeRaiseSample, bool)>,
    rx: crossbeam_channel::Receiver<(native_window::NativeRaiseSample, bool)>,
    dropped: AtomicU64,
}
#[cfg(windows)]
impl NativeRaiseCommandDiagnostics {
    fn record(&self, sample: native_window::NativeRaiseSample, replaced: bool) {
        if self.tx.try_send((sample, replaced)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[cfg(windows)]
#[derive(Clone)]
struct NativeCommandSender {
    lossless_tx: crossbeam_channel::Sender<SequencedNativeCommand>,
    shared: Arc<NativeCommandBusShared>,
}

#[cfg(windows)]
struct NativeCommandReceiver {
    lossless_rx: crossbeam_channel::Receiver<SequencedNativeCommand>,
    shared: Arc<NativeCommandBusShared>,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NativeCommandSendFailure {
    QueueFull,
    OutputClosed,
}

#[cfg(all(windows, test))]
pub(crate) struct NativeUiProbeForTest {
    event_tx: NativeOutputEventSender,
    command_rx: NativeCommandReceiver,
}

#[cfg(all(windows, test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NativeSwitchSourceSnapshotForTest {
    pub source_epoch: u64,
    pub user_rotation: crate::rotation_db::Rotation,
    pub fallback_file_name: String,
    pub show_preparing_overlay: bool,
}

#[cfg(all(windows, test))]
#[derive(Debug, PartialEq)]
pub(crate) enum NativeUiCommandForTest {
    Compact(bool),
    Panel(Option<native_presenter::NativeOverlayVst3Panel>),
    Available(bool),
}

#[cfg(all(windows, test))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum NativeRingOverlayCommandForTest {
    Picker(Option<native_presenter::NativeOverlayRingPicker>),
    Guide(Option<native_presenter::NativeOverlayRingGuide>),
    Render,
}

#[cfg(all(windows, test))]
impl NativeUiProbeForTest {
    pub(crate) fn drain_sparse_1291_strip_policies(
        &self,
    ) -> Vec<(bool, seek_strip::SeekStripMaterialState)> {
        self.command_rx
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                NativeVideoOutputCommand::SetSeekStrip {
                    seek_strip,
                    material_availability,
                } => Some((seek_strip.is_some(), material_availability)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn drain_chrome_snapshots(&self) -> Vec<NativeChromeSnapshot> {
        self.command_rx
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                NativeVideoOutputCommand::SetChromeSnapshot { snapshot, .. } => Some(snapshot),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn drain_assigned_feedback_requests(&self) -> (usize, usize) {
        self.command_rx
            .drain()
            .into_iter()
            .fold((0, 0), |(help, repaint), command| match command {
                NativeVideoOutputCommand::OpenShortcutHelp => (help + 1, repaint),
                NativeVideoOutputCommand::RequestOverlayRender => (help, repaint + 1),
                _ => (help, repaint),
            })
    }
    pub(crate) fn drain_ring_overlay_commands(&self) -> Vec<NativeRingOverlayCommandForTest> {
        self.command_rx
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                NativeVideoOutputCommand::SetRingPickerOverlay { overlay } => {
                    Some(NativeRingOverlayCommandForTest::Picker(overlay))
                }
                NativeVideoOutputCommand::SetRingGuideOverlay { overlay } => {
                    Some(NativeRingOverlayCommandForTest::Guide(overlay))
                }
                NativeVideoOutputCommand::RequestOverlayRender => {
                    Some(NativeRingOverlayCommandForTest::Render)
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn drain_switch_sources(&self) -> Vec<NativeSwitchSourceSnapshotForTest> {
        self.command_rx
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                NativeVideoOutputCommand::SwitchSource { payload } => {
                    Some(NativeSwitchSourceSnapshotForTest {
                        source_epoch: payload.source_epoch,
                        user_rotation: payload.user_rotation,
                        fallback_file_name: payload.fallback_file_name,
                        show_preparing_overlay: payload.show_preparing_overlay,
                    })
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn drain_toasts(&self) -> Vec<(String, Option<std::time::Duration>)> {
        self.drain_toast_timings()
            .into_iter()
            .map(|(text, timing)| (text, timing.map(|timing| timing.native_linger())))
            .collect()
    }

    pub(crate) fn drain_toast_timings(
        &self,
    ) -> Vec<(String, Option<crate::feedback::ResolvedFeedbackTiming>)> {
        self.command_rx
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                NativeVideoOutputCommand::ShowToast { text, linger, .. } => Some((text, linger)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn drain_raise_requests_for_test(&self) -> usize {
        self.command_rx
            .drain()
            .into_iter()
            .filter(|command| {
                matches!(
                    command,
                    NativeVideoOutputCommand::RaiseHudToTop { .. }
                        | NativeVideoOutputCommand::RaisePresenterToFront
                )
            })
            .count()
    }

    pub(crate) fn send_event(&self, event: NativeVideoOutputEvent) {
        self.event_tx.send(0, event);
    }

    pub(crate) fn send_overlay_command(&self, command: native_presenter::NativeOverlayCommand) {
        send_native_overlay_command(&self.event_tx, 0, 0, command);
    }

    pub(crate) fn drain_video_rotation_commands(&self) -> Vec<(u64, crate::rotation_db::Rotation)> {
        self.command_rx
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                NativeVideoOutputCommand::SetVideoSourceRotation {
                    source_epoch,
                    rotation,
                } => Some((source_epoch, rotation)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn drain_ui_commands(&self) -> Vec<NativeUiCommandForTest> {
        self.command_rx
            .drain()
            .into_iter()
            .filter_map(|command| match command {
                NativeVideoOutputCommand::SetVideoCompact { compact } => {
                    Some(NativeUiCommandForTest::Compact(compact))
                }
                NativeVideoOutputCommand::SetVst3Panel { panel } => {
                    Some(NativeUiCommandForTest::Panel(panel))
                }
                NativeVideoOutputCommand::SetVst3Available { available } => {
                    Some(NativeUiCommandForTest::Available(available))
                }
                _ => None,
            })
            .collect()
    }
}

#[cfg(windows)]
fn native_command_bus(
    capacity: usize,
    channel_fault: Arc<NativeChannelFaults>,
) -> (NativeCommandSender, NativeCommandReceiver) {
    native_command_bus_with_diagnostics(capacity, channel_fault, crate::perf::is_enabled())
}

#[cfg(windows)]
fn native_command_bus_with_diagnostics(
    capacity: usize,
    channel_fault: Arc<NativeChannelFaults>,
    diagnostics_enabled: bool,
) -> (NativeCommandSender, NativeCommandReceiver) {
    let (lossless_tx, lossless_rx) = crossbeam_channel::bounded(capacity);
    let shared = Arc::new(NativeCommandBusShared {
        raise_diagnostics: diagnostics_enabled.then(|| {
            let (tx, rx) = crossbeam_channel::bounded(256);
            NativeRaiseCommandDiagnostics {
                tx,
                rx,
                dropped: AtomicU64::new(0),
            }
        }),
        next_sequence: AtomicU64::new(1),
        latest: Mutex::new((0..NATIVE_COMMAND_LATEST_SLOTS).map(|_| None).collect()),
        channel_fault,
    });
    (
        NativeCommandSender {
            lossless_tx,
            shared: Arc::clone(&shared),
        },
        NativeCommandReceiver {
            lossless_rx,
            shared,
        },
    )
}

#[cfg(windows)]
impl NativeCommandSender {
    fn send(&self, command: NativeVideoOutputCommand) -> Result<(), ()> {
        self.send_with_failure(command).map_err(|_| ())
    }

    fn send_with_failure(
        &self,
        mut command: NativeVideoOutputCommand,
    ) -> Result<(), NativeCommandSendFailure> {
        let sequence = self.shared.next_sequence.fetch_add(1, Ordering::Relaxed);
        if let NativeVideoOutputCommand::RaiseHudToTop {
            diagnostic: Some(sample),
        } = &mut command
        {
            sample.sequence = sequence;
            if let Some(diagnostics) = &self.shared.raise_diagnostics {
                diagnostics.record(*sample, false);
            }
        }
        let queued = SequencedNativeCommand { sequence, command };
        if let Some(slot) = native_command_latest_slot(&queued.command) {
            match self.shared.latest.lock() {
                Ok(mut latest) => {
                    if let Some(SequencedNativeCommand {
                        command:
                            NativeVideoOutputCommand::RaiseHudToTop {
                                diagnostic: Some(sample),
                            },
                        ..
                    }) = &latest[slot]
                        && let Some(diagnostics) = &self.shared.raise_diagnostics
                    {
                        diagnostics.record(*sample, true);
                    }
                    latest[slot] = Some(queued);
                }
                Err(_) => self.shared.channel_fault.record(
                    NativeChannelRoute::Command,
                    NativeChannelFaultKind::Poisoned,
                ),
            }
            return Ok(());
        }
        match self.lossless_tx.try_send(queued) {
            Ok(()) => Ok(()),
            Err(crossbeam_channel::TrySendError::Full(_)) => {
                self.shared.channel_fault.record(
                    NativeChannelRoute::Command,
                    NativeChannelFaultKind::Overflow,
                );
                Err(NativeCommandSendFailure::QueueFull)
            }
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                self.shared.channel_fault.record(
                    NativeChannelRoute::Command,
                    NativeChannelFaultKind::Disconnected,
                );
                Err(NativeCommandSendFailure::OutputClosed)
            }
        }
    }
}

#[cfg(windows)]
impl NativeCommandReceiver {
    fn publish_raise_diagnostics(&self, pump: &native_window_pump::NativeWindowPumpRenderClient) {
        if let Some(diagnostics) = &self.shared.raise_diagnostics {
            for (sample, replaced) in diagnostics.rx.try_iter() {
                pump.record_upstream_hud_raise(sample, replaced);
            }
            let dropped = diagnostics.dropped.swap(0, Ordering::Relaxed);
            if dropped != 0 {
                pump.record_upstream_hud_raise_dropped(dropped);
            }
        }
    }

    fn drain(&self) -> Vec<NativeVideoOutputCommand> {
        let mut commands: Vec<_> = self.lossless_rx.try_iter().collect();
        match self.shared.latest.lock() {
            Ok(mut latest) => commands.extend(latest.iter_mut().filter_map(Option::take)),
            Err(_) => self.shared.channel_fault.record(
                NativeChannelRoute::Command,
                NativeChannelFaultKind::Poisoned,
            ),
        }
        commands.sort_unstable_by_key(|command| command.sequence);
        commands.into_iter().map(|queued| queued.command).collect()
    }
}

#[cfg(windows)]
enum PlacementTransitionControl {
    Commit,
    Retire,
    Abort,
}

#[cfg(windows)]
fn placement_control_releases_candidate_seek_strip_passive(
    control: &PlacementTransitionControl,
) -> bool {
    matches!(control, PlacementTransitionControl::Retire)
}

#[cfg(windows)]
fn presentation_prepare_must_wait_for_frame(
    placement_changes: bool,
    has_frame: bool,
    audio_only: bool,
) -> bool {
    placement_changes && !has_frame && !audio_only
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn wait_for_placement_transition_control(
    receiver: &NativeCommandReceiver,
    pump: &native_window_pump::NativeWindowPumpRenderClient,
    deferred_lifecycle: &mut std::collections::VecDeque<native_window_pump::PumpLifecycleEvent>,
    deferred: &mut std::collections::VecDeque<NativeVideoOutputCommand>,
    request_id: u64,
    generation: u64,
    retire_phase: bool,
    cancel: &AtomicBool,
) -> Result<PlacementTransitionControl, NativeOutputExit> {
    wait_for_placement_transition_control_with(
        || receiver.drain(),
        |timeout| pump.recv_lifecycle_timeout(timeout),
        deferred_lifecycle,
        deferred,
        request_id,
        generation,
        retire_phase,
        cancel,
    )
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn wait_for_placement_transition_control_with(
    mut drain: impl FnMut() -> Vec<NativeVideoOutputCommand>,
    mut recv: impl FnMut(std::time::Duration) -> NativeLifecycleReceive,
    deferred_lifecycle: &mut std::collections::VecDeque<native_window_pump::PumpLifecycleEvent>,
    deferred: &mut std::collections::VecDeque<NativeVideoOutputCommand>,
    request_id: u64,
    generation: u64,
    retire_phase: bool,
    cancel: &AtomicBool,
) -> Result<PlacementTransitionControl, NativeOutputExit> {
    loop {
        while let Some(event) =
            receive_native_output_lifecycle(cancel, || recv(std::time::Duration::ZERO))?
        {
            // This command wait used to leave lifecycle events for the loop.
            // Preserve nonterminals (especially Detached) for that same consumer.
            deferred_lifecycle.push_back(event);
        }
        // 先に手元の保留分を見る。同じ batch の後半がここへ回っていることがあり、
        // receiver だけを見ていると、既に届いている control を待ち続ける。
        if let Some(control) =
            take_placement_transition_control(deferred, request_id, generation, retire_phase)
        {
            return Ok(control);
        }
        if let Some(control) = consume_placement_transition_batch(
            drain(),
            deferred,
            request_id,
            generation,
            retire_phase,
        ) {
            return Ok(control);
        }
        std::thread::park_timeout(std::time::Duration::from_millis(1));
    }
}

#[cfg(all(test, windows))]
mod placement_transition_batch_tests {
    use super::*;

    const REQ: u64 = 41;
    const GEN: u64 = 7;

    fn is_abort_for(command: &NativeVideoOutputCommand, request_id: u64) -> bool {
        matches!(
            command,
            NativeVideoOutputCommand::AbortPlacement { request_id: actual } if *actual == request_id
        )
    }

    /// 一致した control より後ろの command も、必ず誰かの手元に残る。
    ///
    /// `drain` は queue と latest slot から全件外すので、ここで取りこぼすと消える。
    /// 元の実装は最初の一致で `return` しており、retire 中に届いた `[Retire, Abort]` は
    /// Retire を返して Abort を落とし、Abort を待っている遷移が永久に止まっていた。
    #[test]
    fn the_rest_of_a_drained_batch_is_never_dropped() {
        let mut deferred = std::collections::VecDeque::new();
        let control = consume_placement_transition_batch(
            vec![
                NativeVideoOutputCommand::RetirePlacement {
                    request_id: REQ,
                    generation: GEN,
                },
                NativeVideoOutputCommand::AbortPlacement { request_id: REQ },
            ],
            &mut deferred,
            REQ,
            GEN,
            true,
        );

        assert!(
            matches!(control, Some(PlacementTransitionControl::Retire)),
            "retire 中なので Retire が返る"
        );
        assert_eq!(
            deferred.len(),
            1,
            "batch の後半が消えた: {}",
            deferred.len()
        );
        assert!(is_abort_for(&deferred[0], REQ), "残ったのが Abort ではない");
    }

    /// 一致より前の非 control も、順序を保ったまま残る。
    #[test]
    fn commands_around_the_match_keep_their_order() {
        let mut deferred = std::collections::VecDeque::new();
        let control = consume_placement_transition_batch(
            vec![
                NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: true },
                NativeVideoOutputCommand::AbortPlacement { request_id: REQ },
                NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: false },
            ],
            &mut deferred,
            REQ,
            GEN,
            false,
        );

        assert!(matches!(control, Some(PlacementTransitionControl::Abort)));
        assert_eq!(deferred.len(), 2);
        assert!(matches!(
            deferred[0],
            NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: true }
        ));
        assert!(matches!(
            deferred[1],
            NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: false }
        ));
    }

    /// 既に保留になっている control は、receiver を待たずに拾う。
    ///
    /// 直前の待機が同じ batch の後半をここへ返すことがある。receiver だけを見ていると、
    /// 既に届いているものを待ち続けることになる。
    #[test]
    fn a_control_already_waiting_in_the_pending_queue_is_picked_up() {
        let mut deferred = std::collections::VecDeque::from(vec![
            NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: true },
            NativeVideoOutputCommand::AbortPlacement { request_id: REQ },
            NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: false },
        ]);

        let control = take_placement_transition_control(&mut deferred, REQ, GEN, true);

        assert!(matches!(control, Some(PlacementTransitionControl::Abort)));
        assert_eq!(deferred.len(), 2, "control 以外まで消費した");
        assert!(matches!(
            deferred[0],
            NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: true }
        ));
        assert!(matches!(
            deferred[1],
            NativeVideoOutputCommand::SetHoverPreviewPinned { pinned: false }
        ));
    }

    /// 別 request / 別 generation の control は、この待機のものではないので消費しない。
    #[test]
    fn another_requests_control_stays_where_it_is() {
        let mut deferred = std::collections::VecDeque::from(vec![
            NativeVideoOutputCommand::RetirePlacement {
                request_id: REQ + 1,
                generation: GEN,
            },
            NativeVideoOutputCommand::RetirePlacement {
                request_id: REQ,
                generation: GEN + 1,
            },
        ]);

        assert!(take_placement_transition_control(&mut deferred, REQ, GEN, true).is_none());
        assert_eq!(deferred.len(), 2, "他の request の control を食べた");
    }
}

/// drain 済みの batch から control を 1 つ取り出し、**残りは必ず `deferred` へ返す**。
///
/// `drain` は queue と latest slot から全件外すので、ここで取りこぼした分は誰の所有でも
/// なくなって消える。元の実装は最初の一致で `return` しており、同じ batch の
/// `[Retire, Abort]` は Retire を返して Abort を落としていた。落とされた側を待っている
/// 遷移は永久に進まない (2026-08-29 レビュー R-17)。
#[cfg(windows)]
fn consume_placement_transition_batch(
    batch: Vec<NativeVideoOutputCommand>,
    deferred: &mut std::collections::VecDeque<NativeVideoOutputCommand>,
    request_id: u64,
    generation: u64,
    retire_phase: bool,
) -> Option<PlacementTransitionControl> {
    let mut control = None;
    for command in batch {
        if control.is_some() {
            deferred.push_back(command);
            continue;
        }
        control =
            placement_transition_control(command, deferred, request_id, generation, retire_phase);
    }
    control
}

/// 保留分の中から、この待機が待っている control を 1 つだけ取り出す。
///
/// 一致判定は [`placement_transition_control`] が唯一の所有者なので、保留分もそこへ
/// 通す。順序は保つ (一致より後ろは、そのまま後ろに残す)。
#[cfg(windows)]
fn take_placement_transition_control(
    deferred: &mut std::collections::VecDeque<NativeVideoOutputCommand>,
    request_id: u64,
    generation: u64,
    retire_phase: bool,
) -> Option<PlacementTransitionControl> {
    if deferred.is_empty() {
        return None;
    }
    let mut kept = std::collections::VecDeque::with_capacity(deferred.len());
    let mut control = None;
    while let Some(command) = deferred.pop_front() {
        if control.is_some() {
            kept.push_back(command);
            continue;
        }
        control =
            placement_transition_control(command, &mut kept, request_id, generation, retire_phase);
    }
    *deferred = kept;
    control
}

#[cfg(windows)]
fn placement_transition_control(
    command: NativeVideoOutputCommand,
    deferred: &mut std::collections::VecDeque<NativeVideoOutputCommand>,
    request_id: u64,
    generation: u64,
    retire_phase: bool,
) -> Option<PlacementTransitionControl> {
    match command {
        NativeVideoOutputCommand::CommitPlacement {
            request_id: actual,
            generation: actual_generation,
        } if !retire_phase && actual == request_id && actual_generation == generation => {
            Some(PlacementTransitionControl::Commit)
        }
        NativeVideoOutputCommand::RetirePlacement {
            request_id: actual,
            generation: actual_generation,
        } if retire_phase && actual == request_id && actual_generation == generation => {
            Some(PlacementTransitionControl::Retire)
        }
        NativeVideoOutputCommand::AbortPlacement { request_id: actual } if actual == request_id => {
            Some(PlacementTransitionControl::Abort)
        }
        command => {
            deferred.push_back(command);
            None
        }
    }
}

fn loop_selection_position(clock: &AvClock, state: &UserSeekCoalesceState) -> f64 {
    let position = clock.now_secs();
    state
        .last_issued
        .filter(|issued| {
            issued.serial == clock.current_seek_serial()
                && !clock.seek_was_interrupted(issued.serial)
        })
        .map_or(position, |issued| position.max(issued.target_secs))
}

#[cfg(windows)]
fn native_marker_selection_position(
    clock: &AvClock,
    user_seek_coalesce: &Mutex<UserSeekCoalesceState>,
) -> f64 {
    let state = user_seek_coalesce.lock().unwrap();
    state
        .pending_target_secs
        .unwrap_or_else(|| loop_selection_position(clock, &state))
}

#[cfg(windows)]
struct PresenterSourceState {
    video_rx: crossbeam_channel::Receiver<VideoFrame>,
    clock: Arc<AvClock>,
    user_seek_coalesce: Arc<Mutex<UserSeekCoalesceState>>,
    engine_event_tx: EngineEventSender,
    displayed_frame_seq: Arc<AtomicU64>,
    last_displayed_pts_bits: Arc<AtomicU64>,
    frame_step_active: Arc<AtomicBool>,
    duration_secs_bits: Arc<AtomicU64>,
    /// A/V sync drift デバッグ用。fast-swap で旧 source から新 source に payload を
    /// 切り替えるときも同じ Arc を引き継ぎ、grafana 的な時系列が分断されないようにする。
    audio_diagnostics: Arc<crate::video::audio_diagnostics::AudioDiagnostics>,
    source_epoch: u64,
    user_rotation: crate::rotation_db::Rotation,
    video_scale_state: SourceVideoScaleState,
    queue: std::collections::VecDeque<VideoFrame>,
    last_seen_serial: u64,
    first_frame_event_last_epoch: Option<u64>,
    pending_first_frame_event: Option<(u64, f64)>,
    present_stats: NativeFullscreenPresentStats,
    last_present_wall: Option<std::time::Instant>,
    last_present_source_pts: Option<f64>,
    /// drift サンプリングの 1Hz 刻み。
    last_drift_log_at: std::time::Instant,
    /// 大ジャンプ閾値跨ぎ edge の連打を抑える 100ms rate limit。
    last_big_drift_emit_at: std::time::Instant,
    /// 直前 sample が big_drift だったか (edge 検出用)。
    last_av_drift_was_big: bool,
}

#[cfg(windows)]
impl PresenterSourceState {
    fn new(payload: SwitchSourcePayload) -> Self {
        let last_seen_serial = payload.clock.current_seek_serial();
        // 新ソースに切り替わったので present_path は Pending に戻す (= 旧ソースの
        // 直近フレーム経路が UI に残らないように)。deinterlace_status / interlace_detected
        // は decoder thread (新ソース) が独自に書き込むため、ここでは触らない。
        payload.dynamic.present_path.store(
            crate::video::decoder::PRESENT_PATH_PENDING,
            std::sync::atomic::Ordering::Release,
        );
        let now = std::time::Instant::now();
        Self {
            video_rx: payload.video_rx,
            clock: payload.clock,
            user_seek_coalesce: payload.user_seek_coalesce,
            engine_event_tx: payload.engine_event_tx,
            displayed_frame_seq: payload.displayed_frame_seq,
            last_displayed_pts_bits: payload.last_displayed_pts_bits,
            frame_step_active: payload.frame_step_active,
            duration_secs_bits: payload.duration_secs_bits,
            audio_diagnostics: payload.audio_diagnostics,
            source_epoch: payload.source_epoch,
            user_rotation: payload.user_rotation,
            video_scale_state: SourceVideoScaleState::default(),
            queue: std::collections::VecDeque::new(),
            last_seen_serial,
            first_frame_event_last_epoch: None,
            pending_first_frame_event: None,
            present_stats: NativeFullscreenPresentStats::new(payload.dynamic),
            last_present_wall: None,
            last_present_source_pts: None,
            last_drift_log_at: now,
            last_big_drift_emit_at: now,
            last_av_drift_was_big: false,
        }
    }
}

#[cfg(windows)]
fn adopt_native_video_source(
    presenter: &mut impl NativeFrameRefreshPresenter,
    payload: SwitchSourcePayload,
) -> PresenterSourceState {
    presenter.adopt_video_source_rotation(payload.user_rotation);
    PresenterSourceState::new(payload)
}

#[cfg(windows)]
fn pack_native_video_canvas_color(color: [u8; 3]) -> u32 {
    u32::from(color[0]) | (u32::from(color[1]) << 8) | (u32::from(color[2]) << 16)
}

#[cfg(all(windows, test))]
fn unpack_native_video_canvas_color(packed: u32) -> [u8; 3] {
    [packed as u8, (packed >> 8) as u8, (packed >> 16) as u8]
}

#[cfg(windows)]
const NATIVE_VIDEO_FAULT_MESSAGE: &str = "動画の表示処理でエラーが起きました。もう一度開くと再生できる場合があります。繰り返すときは mIV を再起動してください。";

#[cfg(windows)]
fn native_video_panic_detail(payload: &(dyn std::any::Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<&str>() {
        message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.as_str()
    } else {
        "non-string panic payload"
    }
}

#[cfg(all(test, windows))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NativeOpenSnapshotForTest {
    pub user_rotation: crate::rotation_db::Rotation,
    pub display_mirror: bool,
    pub initial_tile_overlay: bool,
}

#[cfg(all(test, windows))]
pub(crate) struct VideoOpenSnapshotForTest {
    pub path: PathBuf,
    pub resume: Option<crate::settings::VideoResumePosition>,
    pub autoplay: bool,
    pub native_output: Option<NativeOpenSnapshotForTest>,
    /// Receiver for the output installed before open returns, including initial toasts.
    pub native_probe: Option<NativeUiProbeForTest>,
}

#[cfg(all(test, windows))]
thread_local! {
    // App lifecycle tests record the real open arguments without starting decoder/audio/HWNDs.
    static DISCONNECTED_VIDEO_OPENS: std::cell::RefCell<Option<Vec<VideoOpenSnapshotForTest>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(all(test, windows))]
mod native_video_fault_tests {
    use super::*;

    #[test]
    fn native_video_panic_payload_preserves_str_string_and_handles_other_payloads() {
        assert_eq!(
            native_video_panic_detail(&"borrowed panic detail"),
            "borrowed panic detail"
        );
        assert_eq!(
            native_video_panic_detail(&String::from("owned panic detail")),
            "owned panic detail"
        );
        assert_eq!(
            native_video_panic_detail(&42_u32),
            "non-string panic payload"
        );
    }

    #[test]
    fn native_video_swap_reuse_requires_live_unfaulted_output_and_survives_error_take() {
        let output = NativeVideoOutput::disconnected_for_test();
        assert!(output.reusable_for_swap());
        output.mark_faulted_for_test();
        *output.init_error.lock().unwrap() = Some(NATIVE_VIDEO_FAULT_MESSAGE.to_string());
        assert!(!output.is_closed());
        assert!(!output.reusable_for_swap());
        assert_eq!(
            output.take_init_error().as_deref(),
            Some(NATIVE_VIDEO_FAULT_MESSAGE)
        );
        assert!(output.take_init_error().is_none());
        assert!(output.faulted.load(Ordering::Acquire));
        assert!(!output.reusable_for_swap());

        let closed = NativeVideoOutput::disconnected_for_test();
        closed.mark_closed_for_test();
        assert!(!closed.faulted.load(Ordering::Acquire));
        assert!(!closed.reusable_for_swap());
        assert!(closed.take_init_error().is_none());
    }

    #[test]
    fn native_video_fault_message_contains_no_internal_fault_detail() {
        for internal in ["native", "render", "panic", "quarantin", "thread"] {
            assert!(!NATIVE_VIDEO_FAULT_MESSAGE.contains(internal));
        }
        assert!(NATIVE_VIDEO_FAULT_MESSAGE.contains("もう一度開く"));
        assert!(NATIVE_VIDEO_FAULT_MESSAGE.contains("再起動"));
    }
}

#[cfg(windows)]
pub(crate) struct NativeVideoOutput {
    #[cfg(feature = "test-script")]
    ui_smoke_output_id: native_ui_smoke::NativeUiSmokeOutputId,
    cancel: Arc<AtomicBool>,
    hwnd: Arc<AtomicU64>,
    /// HUD overlay HWND (= bars / interactive UI 用の独立 top-level)。
    /// pump thread が `HudOverlayWindow::create` 成功後に store、
    /// fullscreen 終了 / 失敗時は 0 に戻す。App が `dsp_bridge.set_hud_hwnd(...)`
    /// で bridge にも教える経路で参照する (= raise allowlist の「mIV 既知 HWND」判定)。
    hud_hwnd: Arc<AtomicU64>,
    first_presented: Arc<AtomicBool>,
    closed: Arc<AtomicBool>,
    /// Output-lifetime latch: faults forbid source reuse before shutdown publishes closed.
    /// Taking the one-shot init_error never clears this flag.
    faulted: Arc<AtomicBool>,
    /// Inc 7 hidden presenter: pump の typed `WindowHostState` が所有する実際の可視状態を
    /// output lifetime で公開する projection。render の consume policy と App
    /// (`exit_video_audio_mode` の async 待ち) は同じ値を読み、source switch では交換しない。
    /// 初期値 visible。
    /// App (bin 専属) からのみ読まれる。lib build では app が stub のため dead に見える。
    #[allow(dead_code)]
    presenter_visibility: NativePresenterVisibility,
    perf_overlay_visible: Arc<AtomicBool>,
    /// app/native_video.rs (bin 専属) からのみ参照されるため lib build では dead に見える。
    #[allow(dead_code)]
    source_epoch: Arc<AtomicU64>,
    /// App 側が「信頼する」現在の presenter placement 世代。`PlacementCommitted` を
    /// 受けるたびに単調非減少で進め、これより古い世代の close を stale として棄却する。
    /// pump/render threads とは共有しない (App = UI thread 専用) が、fast-swap の
    /// `take/attach_native_output` で presenter と一緒に運ばれるため lifetime 正しい。
    #[allow(dead_code)]
    committed_generation: AtomicU64,
    /// UI-thread projection of the transition reducer's z-order recovery permit. This travels
    /// with the context-owned output and is updated before the command is forwarded to the pump.
    z_order_recovery_permitted: AtomicBool,
    /// Output-lifetime monotonic revision paired with the owning source epoch.
    video_scale_request_revision: AtomicU64,
    last_vst3_available: AtomicBool,
    last_checked: AtomicBool,
    last_text_contrast_strong: AtomicBool,
    last_video_canvas_color: AtomicU32,
    last_display_mirror: AtomicBool,
    last_display_color_transform: Mutex<Option<NativeDisplayColorSnapshot>>,
    // Output-lifetime diagnostics, independent of source epochs and input events.
    display_color_failure: Arc<Mutex<Option<String>>>,
    // 新しい output は未配信から始まるため、presenter 再生成後も同じ本文を再配信する。
    last_transcript_snapshot: Mutex<Option<crate::transcript_display::TranscriptSnapshot>>,
    // Notification history belongs to the output, including take/attach and context swaps.
    // New presenters start with no guides; placement recreation restores the render snapshots.
    last_ring_picker_overlay: Mutex<Option<native_presenter::NativeOverlayRingPicker>>,
    last_ring_guide_overlay: Mutex<Option<native_presenter::NativeOverlayRingGuide>>,
    visibility_gate: Arc<NativeVideoOutputVisibilityGate>,
    command_tx: NativeCommandSender,
    event_rx: std::sync::Mutex<NativeOutputEventReceiver>,
    /// Latest presenter-published input ownership snapshot. The UI thread
    /// refreshes it while draining the existing output event bus; gamepad
    /// polling reads it without reaching into the presenter thread.
    overlay_input_routing: std::sync::Mutex<native_presenter::NativeOverlayInputRouting>,
    /// Presenter thread 内で起きた fatal init error (`CoInitializeEx` /
    /// `NativeWindowHost::create` / `NativeRenderCore::new` 失敗) を
    /// VideoPlayer に伝えるための one-shot ストレージ。
    /// `take_init_error` で 1 度だけ取り出し、`VideoPlayer.error` に転写する。
    init_error: Arc<Mutex<Option<String>>>,
    threads: Option<NativeVideoOutputThreads>,
}

#[cfg(windows)]
struct NativeVideoOutputVisibilityGate {
    base_visible: AtomicBool,
    command_tx: NativeCommandSender,
    hwnd: Arc<AtomicU64>,
}

#[cfg(windows)]
impl NativeVideoOutputVisibilityGate {
    fn new(initial_visible: bool, command_tx: NativeCommandSender, hwnd: Arc<AtomicU64>) -> Self {
        Self {
            base_visible: AtomicBool::new(initial_visible),
            command_tx,
            hwnd,
        }
    }

    fn set_base_visible(&self, visible: bool) {
        self.base_visible.store(visible, Ordering::Release);
        self.publish();
    }

    fn publish(&self) {
        let visible = self.effective_visible();
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetWindowVisible { visible });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    fn effective_visible(&self) -> bool {
        self.base_visible.load(Ordering::Acquire)
    }
}

#[cfg(windows)]
struct NativeVideoOutputThreads {
    render: std::thread::JoinHandle<()>,
    pump: std::thread::JoinHandle<()>,
}

#[cfg(windows)]
impl NativeVideoOutput {
    #[cfg(feature = "test-script")]
    pub(crate) fn ui_smoke_output_id(&self) -> native_ui_smoke::NativeUiSmokeOutputId {
        self.ui_smoke_output_id
    }

    #[cfg(test)]
    pub(crate) fn disconnected_for_test() -> Self {
        Self::disconnected_for_test_with_event_sender(Arc::new(VideoUiWake::default())).0
    }

    #[cfg(test)]
    fn disconnected_for_test_with_event_sender(
        ui_wake: Arc<VideoUiWake>,
    ) -> (Self, NativeOutputEventSender) {
        let channel_fault =
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (command_tx, _command_rx) = native_command_bus(8, Arc::clone(&channel_fault));
        let (event_tx, event_rx) = native_output_event_bus(8, channel_fault, ui_wake);
        let hwnd = Arc::new(AtomicU64::new(0));
        let visibility_gate = Arc::new(NativeVideoOutputVisibilityGate::new(
            true,
            command_tx.clone(),
            Arc::clone(&hwnd),
        ));
        let output = Self {
            #[cfg(feature = "test-script")]
            ui_smoke_output_id: native_ui_smoke::allocate_output_id(),
            cancel: Arc::new(AtomicBool::new(false)),
            hwnd,
            hud_hwnd: Arc::new(AtomicU64::new(0)),
            first_presented: Arc::new(AtomicBool::new(false)),
            closed: Arc::new(AtomicBool::new(false)),
            faulted: Arc::new(AtomicBool::new(false)),
            presenter_visibility: NativePresenterVisibility::new(
                NativeVideoInitialVisibility::Visible,
            ),
            perf_overlay_visible: Arc::new(AtomicBool::new(false)),
            source_epoch: Arc::new(AtomicU64::new(0)),
            committed_generation: AtomicU64::new(0),
            z_order_recovery_permitted: AtomicBool::new(true),
            video_scale_request_revision: AtomicU64::new(0),
            last_vst3_available: AtomicBool::new(false),
            last_checked: AtomicBool::new(false),
            last_text_contrast_strong: AtomicBool::new(false),
            last_video_canvas_color: AtomicU32::new(pack_native_video_canvas_color([0, 0, 0])),
            last_display_mirror: AtomicBool::new(false),
            last_display_color_transform: Mutex::new(None),
            display_color_failure: Arc::new(Mutex::new(None)),
            last_transcript_snapshot: Mutex::new(None),
            last_ring_picker_overlay: Mutex::new(None),
            last_ring_guide_overlay: Mutex::new(None),
            visibility_gate,
            command_tx,
            event_rx: std::sync::Mutex::new(event_rx),
            overlay_input_routing: std::sync::Mutex::new(
                native_presenter::NativeOverlayInputRouting::default(),
            ),
            init_error: Arc::new(Mutex::new(None)),
            threads: None,
        };
        (output, event_tx)
    }

    #[cfg(test)]
    pub(crate) fn mark_closed_for_test(&self) {
        self.closed.store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn mark_faulted_for_test(&self) {
        self.faulted.store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn identity_for_test(&self) -> usize {
        Arc::as_ptr(&self.faulted) as usize
    }

    fn spawn(
        video_rx: crossbeam_channel::Receiver<VideoFrame>,
        clock: Arc<AvClock>,
        user_seek_coalesce: Arc<Mutex<UserSeekCoalesceState>>,
        engine_event_tx: EngineEventSender,
        displayed_frame_seq: Arc<AtomicU64>,
        last_displayed_pts_bits: Arc<AtomicU64>,
        frame_step_active: Arc<AtomicBool>,
        duration_secs_bits: Arc<AtomicU64>,
        config: NativeVideoOutputConfig,
        dynamic: Arc<crate::video::decoder::VideoDynamicState>,
        audio_diagnostics: Arc<crate::video::audio_diagnostics::AudioDiagnostics>,
        ui_wake: Arc<VideoUiWake>,
    ) -> Option<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let hwnd = Arc::new(AtomicU64::new(0));
        let hud_hwnd = Arc::new(AtomicU64::new(0));
        let first_presented = Arc::new(AtomicBool::new(false));
        let closed = Arc::new(AtomicBool::new(false));
        let faulted = Arc::new(AtomicBool::new(false));
        let presenter_visibility = NativePresenterVisibility::new(config.initial_visibility);
        let perf_overlay_visible = Arc::new(AtomicBool::new(config.perf_overlay_visible));
        let source_epoch = Arc::new(AtomicU64::new(0));
        #[cfg(feature = "test-script")]
        let native_ui_smoke_output_id = native_ui_smoke::allocate_output_id();
        let render_requested_source_epoch = Arc::clone(&source_epoch);
        let initial_vst3_available = config.vst3_available;
        let initial_checked = config.checked;
        let initial_text_contrast_strong =
            matches!(config.text_contrast, crate::settings::TextContrast::Strong);
        let initial_video_canvas_color = config.video_canvas_color;
        let initial_display_mirror = config.display_mirror;
        let initial_display_color_transform = config.display_color_transform.clone();
        let display_color_failure = Arc::new(Mutex::new(None));
        let thread_display_color_failure = Arc::clone(&display_color_failure);
        let channel_fault =
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let health = native_window_health::NativeWindowHealth::new_registered();
        let (event_tx, event_rx) =
            native_output_event_bus(512, Arc::clone(&channel_fault), ui_wake);
        let (command_tx, command_rx) = native_command_bus(512, Arc::clone(&channel_fault));
        let visibility_gate = Arc::new(NativeVideoOutputVisibilityGate::new(
            config.initial_visibility.is_visible(),
            command_tx.clone(),
            Arc::clone(&hwnd),
        ));
        let init_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let thread_cancel = Arc::clone(&cancel);
        let thread_first_presented = Arc::clone(&first_presented);
        let thread_perf_overlay_visible = Arc::clone(&perf_overlay_visible);
        let thread_init_error = Arc::clone(&init_error);
        let thread_faulted = Arc::clone(&faulted);
        let thread_presenter_visibility = presenter_visibility.clone();
        let thread_health = Arc::clone(&health);
        let pump = match native_window_pump::spawn_native_window_pump(
            native_window_pump::NativeWindowPumpSpawn {
                config: config.clone(),
                cancel: Arc::clone(&cancel),
                hwnd_out: Arc::clone(&hwnd),
                hud_hwnd_out: Arc::clone(&hud_hwnd),
                closed: Arc::clone(&closed),
                faulted: Arc::clone(&faulted),
                presenter_visibility: presenter_visibility.clone(),
                source_epoch: Arc::clone(&source_epoch),
                ui_event_tx: event_tx.clone(),
                init_error: Arc::clone(&init_error),
                channel_fault: Arc::clone(&channel_fault),
                health: Arc::clone(&health),
                #[cfg(feature = "test-script")]
                ui_smoke_output_id: native_ui_smoke_output_id,
            },
        ) {
            Ok(pump) => pump,
            Err(err) => {
                crate::logger::log(format!("[native-video] failed to spawn window pump: {err}"));
                return None;
            }
        };
        let native_window_pump::NativeWindowPumpThread {
            render: pump_render,
            join: pump_join,
        } = pump;
        let render = match std::thread::Builder::new()
            .name("native-video-render".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_native_video_output(
                        video_rx,
                        clock,
                        user_seek_coalesce,
                        engine_event_tx,
                        displayed_frame_seq,
                        last_displayed_pts_bits,
                        frame_step_active,
                        duration_secs_bits,
                        config,
                        command_rx,
                        event_tx,
                        thread_display_color_failure,
                        thread_cancel,
                        thread_first_presented,
                        thread_perf_overlay_visible,
                        thread_presenter_visibility,
                        dynamic,
                        audio_diagnostics,
                        &pump_render,
                        thread_health,
                        #[cfg(feature = "test-script")]
                        native_ui_smoke_output_id,
                        render_requested_source_epoch,
                    )
                }));
                finish_native_render_thread(result, |err| {
                    thread_faulted.store(true, Ordering::Release);
                    crate::logger::log(format!("[native-video] presenter stopped: {err}"));
                    if let Ok(mut slot) = thread_init_error.lock() {
                        if slot.is_none() {
                            *slot = Some(NATIVE_VIDEO_FAULT_MESSAGE.to_string());
                        }
                    }
                    pump_render.render_fault(u64::MAX - 1, err);
                });
            }) {
            Ok(render) => render,
            Err(err) => {
                cancel.store(true, Ordering::Release);
                crate::logger::log(format!(
                    "[native-video] failed to spawn render thread: {err}"
                ));
                return None;
            }
        };
        Some(Self {
            #[cfg(feature = "test-script")]
            ui_smoke_output_id: native_ui_smoke_output_id,
            cancel,
            hwnd,
            hud_hwnd,
            first_presented,
            closed,
            faulted,
            presenter_visibility,
            perf_overlay_visible,
            source_epoch,
            committed_generation: AtomicU64::new(0),
            z_order_recovery_permitted: AtomicBool::new(true),
            video_scale_request_revision: AtomicU64::new(0),
            last_vst3_available: AtomicBool::new(initial_vst3_available),
            last_checked: AtomicBool::new(initial_checked),
            last_text_contrast_strong: AtomicBool::new(initial_text_contrast_strong),
            last_video_canvas_color: AtomicU32::new(pack_native_video_canvas_color(
                initial_video_canvas_color,
            )),
            last_display_mirror: AtomicBool::new(initial_display_mirror),
            last_display_color_transform: Mutex::new(initial_display_color_transform),
            display_color_failure,
            last_transcript_snapshot: Mutex::new(None),
            last_ring_picker_overlay: Mutex::new(None),
            last_ring_guide_overlay: Mutex::new(None),
            visibility_gate,
            command_tx,
            event_rx: std::sync::Mutex::new(event_rx),
            overlay_input_routing: std::sync::Mutex::new(
                native_presenter::NativeOverlayInputRouting::default(),
            ),
            init_error,
            threads: Some(NativeVideoOutputThreads {
                render,
                pump: pump_join,
            }),
        })
    }

    pub(crate) fn hwnd(&self) -> u64 {
        self.hwnd.load(Ordering::Acquire)
    }

    /// HUD overlay HWND (= bars / interactive UI 用の独立 top-level)。
    /// pump thread が `HudOverlayWindow::create` 成功時に store する。
    /// HUD HWND が生成されていない (フォールバック経路) なら 0。
    pub(crate) fn hud_hwnd(&self) -> u64 {
        self.hud_hwnd.load(Ordering::Acquire)
    }

    fn first_presented(&self) -> bool {
        self.first_presented.load(Ordering::Acquire)
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn reusable_for_swap(&self) -> bool {
        !self.is_closed() && !self.faulted.load(Ordering::Acquire)
    }

    /// Hidden presenter lifecycle: presenter ウィンドウ (+ HUD overlay) の表示 / 非表示を
    /// 要求する。App は `is_presenter_hidden` で pump の typed visibility ack 反映完了
    /// (= show 済み) をポーリングする。
    /// App (bin 専属) からのみ呼ばれる。lib build では app が stub のため dead に見える。
    #[allow(dead_code)]
    pub(crate) fn set_window_visible(&self, visible: bool) {
        self.visibility_gate.set_base_visible(visible);
    }

    /// presenter ウィンドウが現在 hide (consume-and-hold) 中か。exit の async 待ちで
    /// 「show コマンドが反映されて再表示済みか」を検知するのに使う。
    /// App (bin 専属) からのみ呼ばれる。lib build では app が stub のため dead に見える。
    #[allow(dead_code)]
    pub(crate) fn is_presenter_hidden(&self) -> bool {
        self.presenter_visibility.is_hidden()
    }

    /// pump/render thread 内で起きた fatal init error を 1 度だけ取り出す。
    /// VideoPlayer::tick が毎フレーム pull し、Some なら `self.error` に転写して
    /// UI に赤字エラーを表示させる。
    fn take_init_error(&self) -> Option<String> {
        self.init_error.lock().ok().and_then(|mut g| g.take())
    }

    #[allow(dead_code)]
    pub(crate) fn source_epoch(&self) -> u64 {
        self.source_epoch.load(Ordering::Acquire)
    }

    #[allow(dead_code)]
    pub(crate) fn committed_generation(&self) -> u64 {
        self.committed_generation.load(Ordering::Acquire)
    }

    /// reducer が `PlacementCommitted` を受けたときに App が呼ぶ。世代は単調非減少で進める。
    #[allow(dead_code)]
    pub(crate) fn bump_committed_generation(&self, generation: u64) {
        let cur = self.committed_generation.load(Ordering::Acquire);
        if generation > cur {
            self.committed_generation
                .store(generation, Ordering::Release);
        }
    }

    fn set_perf_overlay_visible(&self, visible: bool) {
        self.perf_overlay_visible.store(visible, Ordering::Release);
    }

    fn set_hover_thumbnail(&self, thumbnail: Option<native_presenter::NativeOverlayThumbnail>) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetHoverThumbnail { thumbnail });
    }

    fn set_hover_preview_pinned(&self, pinned: bool) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetHoverPreviewPinned { pinned });
    }

    fn set_timeline_markers(&self, markers: Vec<native_presenter::NativeOverlayTimelineMarker>) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetTimelineMarkers { markers });
    }

    fn set_jump_entries(&self, entries: Vec<native_presenter::NativeOverlayJumpEntry>) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetJumpEntries { entries });
    }

    fn set_transcript_snapshot(&self, snapshot: crate::transcript_display::TranscriptSnapshot) {
        let mut previous = self.last_transcript_snapshot.lock().unwrap();
        if previous
            .as_ref()
            .is_some_and(|old| old.same_presentation(&snapshot))
        {
            return;
        }
        *previous = Some(snapshot.clone());
        drop(previous);
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetTranscriptSnapshot { snapshot });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    fn set_video_grade(&self, grade: crate::creative_lut::VideoGradeSnapshot) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVideoGrade { grade });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    fn set_panorama_pose(
        &self,
        panorama_pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetPanoramaPose { panorama_pose });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    pub(crate) fn set_video_source_rotation(
        &self,
        source_epoch: u64,
        rotation: crate::rotation_db::Rotation,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVideoSourceRotation {
                source_epoch,
                rotation,
            });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    pub(crate) fn set_video_display_mirror(&self, mirror_x: bool) {
        if self.last_display_mirror.swap(mirror_x, Ordering::AcqRel) == mirror_x {
            return;
        }
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVideoDisplayMirror { mirror_x });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    #[cfg(test)]
    pub(crate) fn video_display_mirror_for_test(&self) -> bool {
        self.last_display_mirror.load(Ordering::Acquire)
    }

    pub(crate) fn set_video_zoom_state(&self, state: Option<zoom_view::VideoZoomState>) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVideoZoomState { state });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    fn set_display_color_transform(&self, snapshot: Option<NativeDisplayColorSnapshot>) {
        let mut last = self
            .last_display_color_transform
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if *last == snapshot {
            return;
        }
        if self
            .command_tx
            .send(NativeVideoOutputCommand::SetDisplayColorTransform {
                snapshot: snapshot.clone(),
            })
            .is_ok()
        {
            *last = snapshot;
            crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
        }
    }

    fn set_video_canvas_color(&self, color: [u8; 3]) {
        let packed = pack_native_video_canvas_color(color);
        if self.last_video_canvas_color.load(Ordering::Acquire) == packed {
            return;
        }
        if self
            .command_tx
            .send(NativeVideoOutputCommand::SetVideoCanvasColor { color })
            .is_ok()
        {
            self.last_video_canvas_color
                .store(packed, Ordering::Release);
            crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
        }
    }

    #[cfg(test)]
    fn video_canvas_color_for_test(&self) -> [u8; 3] {
        unpack_native_video_canvas_color(self.last_video_canvas_color.load(Ordering::Acquire))
    }

    fn start_anime4k_measurement(&self) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::StartAnime4kMeasurement);
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    fn set_anime4k_state(
        &self,
        budget: anime4k_policy::VideoAnime4kBudgetPreset,
        status: native_presenter::NativeVideoAnime4kStatus,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetAnime4kState { budget, status });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    fn request_video_scale_settings(
        &self,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
        origin: VideoScaleChangeOrigin,
    ) {
        if let Some(toast) =
            video_scale_feedback_toast(None, origin, VideoScaleFeedbackTransition::Requested)
        {
            let _ = self.show_toast(toast, false, crate::feedback::FeedbackKind::Info, None);
        }
        let revision = self
            .video_scale_request_revision
            .fetch_add(1, Ordering::AcqRel)
            .saturating_add(1);
        let identity = VideoScaleRequestIdentity {
            source_epoch: self.source_epoch.load(Ordering::Acquire),
            revision,
        };
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::RequestVideoScaleSettings {
                identity,
                filter,
                smoothing_percent,
                anime4k_variant,
                origin,
            });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }
    fn set_metadata(&self, metadata: Option<native_presenter::NativeOverlayMetadata>) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetMetadata { metadata });
    }

    pub(crate) fn set_chrome_snapshot(&self, snapshot: NativeChromeSnapshot) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetChromeSnapshot {
                snapshot,
                source_epoch: self.source_epoch(),
            });
    }

    fn reset_side_panel_session(&self) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::ResetSidePanelSession);
    }

    fn set_loop_enabled(&self, enabled: bool) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetLoopEnabled { enabled });
    }

    fn set_ab_repeat(&self, state: AbRepeatState) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetAbRepeat { state });
    }

    fn set_loop_mode(&self, mode: crate::settings::VideoLoopMode) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetLoopMode { mode });
    }

    fn set_continuous_mode(&self, mode: VideoContinuousMode) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetContinuousMode { mode });
    }

    fn set_vst3_available(&self, available: bool) {
        if self.last_vst3_available.swap(available, Ordering::AcqRel) == available {
            return;
        }
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVst3Available { available });
    }

    fn set_hud_dimmed(&self, dimmed: bool) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetHudDimmed { dimmed });
    }

    fn set_text_contrast(&self, contrast: crate::settings::TextContrast) {
        let strong = matches!(contrast, crate::settings::TextContrast::Strong);
        if self
            .last_text_contrast_strong
            .swap(strong, Ordering::AcqRel)
            == strong
        {
            return;
        }
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetTextContrast { contrast });
        crate::video::native_window::post_wake(self.hwnd.load(Ordering::Acquire));
    }

    fn set_checked(&self, checked: bool) {
        if self.last_checked.swap(checked, Ordering::AcqRel) == checked {
            return;
        }
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetChecked { checked });
    }

    fn set_video_compact(&self, compact: bool) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVideoCompact { compact });
    }

    fn set_video_geometry(
        &self,
        num: u32,
        den: u32,
        orientation: display_metadata::VideoOrientation,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVideoGeometry {
                num,
                den,
                orientation,
            });
    }

    fn set_vst3_panel(&self, panel: Option<native_presenter::NativeOverlayVst3Panel>) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetVst3Panel { panel });
    }

    fn set_tile_overlay(&self, tile_overlay: Option<native_presenter::NativeOverlayTileOverlay>) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetTileOverlay { tile_overlay });
    }

    fn set_seek_strip(
        &self,
        seek_strip: Option<native_presenter::NativeOverlaySeekStrip>,
        material_availability: seek_strip::SeekStripMaterialState,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetSeekStrip {
                seek_strip,
                material_availability,
            });
    }

    pub(crate) fn set_ring_picker_overlay(
        &self,
        overlay: Option<native_presenter::NativeOverlayRingPicker>,
    ) -> bool {
        let mut previous = self.last_ring_picker_overlay.lock().unwrap();
        if *previous == overlay {
            return false;
        }
        if self
            .command_tx
            .send(NativeVideoOutputCommand::SetRingPickerOverlay {
                overlay: overlay.clone(),
            })
            .is_err()
        {
            return false;
        }
        *previous = overlay;
        true
    }

    pub(crate) fn open_shortcut_help(&self) -> bool {
        self.command_tx
            .send(NativeVideoOutputCommand::OpenShortcutHelp)
            .is_ok()
    }

    pub(crate) fn set_ring_guide_overlay(
        &self,
        overlay: Option<native_presenter::NativeOverlayRingGuide>,
    ) -> bool {
        let mut previous = self.last_ring_guide_overlay.lock().unwrap();
        if *previous == overlay {
            return false;
        }
        if self
            .command_tx
            .send(NativeVideoOutputCommand::SetRingGuideOverlay {
                overlay: overlay.clone(),
            })
            .is_err()
        {
            return false;
        }
        *previous = overlay;
        true
    }

    #[allow(dead_code)]
    pub(crate) fn set_navigation_preview(
        &self,
        preview: Option<native_presenter::NativeOverlayNavigationPreview>,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetNavigationPreview { preview });
    }

    #[allow(dead_code)]
    fn switch_source(&self, payload: SwitchSourcePayload) {
        // render 側の既存 source reset と対になる。次の同期を同じキーでも省略しない。
        *self.last_transcript_snapshot.lock().unwrap() = None;
        self.first_presented.store(false, Ordering::Release);
        self.source_epoch
            .store(payload.source_epoch, Ordering::Release);
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SwitchSource {
                payload: Box::new(payload),
            });
    }

    #[allow(dead_code)]
    pub(crate) fn prepare_placement(
        &self,
        request_id: u64,
        placement: NativeVideoPlacement,
        owner_hwnd: u64,
        rect: windows::Win32::Foundation::RECT,
        activate_on_show: bool,
        chrome_host: Option<NativeDetachedChromeHost>,
    ) {
        let visible = self.visibility_gate.effective_visible();
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::PreparePlacement {
                request_id,
                placement,
                owner_hwnd,
                rect,
                activate_on_show,
                visible,
                chrome_host,
            });
    }

    pub(crate) fn commit_placement(&self, request_id: u64, generation: u64) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::CommitPlacement {
                request_id,
                generation,
            });
    }

    pub(crate) fn retire_placement(&self, request_id: u64, generation: u64) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::RetirePlacement {
                request_id,
                generation,
            });
    }

    pub(crate) fn abort_placement(&self, request_id: u64) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::AbortPlacement { request_id });
    }

    pub(crate) fn set_z_order_recovery_permit(&self, permitted: bool) {
        self.z_order_recovery_permitted
            .store(permitted, Ordering::Release);
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetZOrderRecoveryPermit { permitted });
    }

    pub(crate) fn z_order_recovery_permitted(&self) -> bool {
        self.z_order_recovery_permitted.load(Ordering::Acquire)
    }

    fn set_playback_status(
        &self,
        first_frame_presented: bool,
        error: Option<String>,
        prep_status: avio_progress::PreparingStatus,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetPlaybackStatus {
                first_frame_presented,
                error,
                prep_status,
            });
    }

    fn show_toast(
        &self,
        text: String,
        centered: bool,
        kind: crate::feedback::FeedbackKind,
        linger: Option<crate::feedback::ResolvedFeedbackTiming>,
    ) -> Result<(), NativeCommandSendFailure> {
        self.command_tx
            .send_with_failure(NativeVideoOutputCommand::ShowToast {
                text,
                kind,
                centered,
                linger,
            })
    }

    fn mark_cursor_activity(&self) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::MarkCursorActivity);
    }

    fn request_overlay_render(&self) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::RequestOverlayRender);
    }

    /// CP7: HUD overlay HWND を最前面に上げ直す要求を render orchestration に送る。
    /// `DspBridge::hud_raise_hook` 経由で発火された全 z-order 変更操作に対する応答。
    /// pump 側で retry burst (即時/16ms/50ms) として処理される。
    fn request_hud_raise(&self) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::RaiseHudToTop {
                diagnostic: crate::perf::is_enabled().then(|| native_window::NativeRaiseSample {
                    epoch: self.committed_generation.load(Ordering::Acquire),
                    observed_us: crate::perf::program_start().map_or(0, |start| {
                        start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
                    }),
                    ..Default::default()
                }),
            });
    }

    pub(crate) fn request_presenter_raise(&self) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::RaisePresenterToFront);
    }

    fn set_normalize_overlay_state(
        &self,
        state: crate::video::normalize_types::NormalizeOverlayState,
    ) {
        let _ = self
            .command_tx
            .send(NativeVideoOutputCommand::SetNormalizeOverlayState { state });
    }

    pub(crate) fn drain_events(&self) -> Vec<NativeVideoOutputEventEnvelope> {
        let Ok(rx) = self.event_rx.lock() else {
            return Vec::new();
        };
        let mut events = rx.drain();
        let mut latest_routing = None;
        events.retain(|envelope| match &envelope.event {
            NativeVideoOutputEvent::OverlayInputRouting(routing) => {
                latest_routing = Some(*routing);
                false
            }
            _ => true,
        });
        if let Some(routing) = latest_routing
            && let Ok(mut published) = self.overlay_input_routing.lock()
        {
            *published = routing;
        }
        events
    }

    pub(crate) fn overlay_input_routing_snapshot(
        &self,
    ) -> native_presenter::NativeOverlayInputRouting {
        if self.is_closed() || self.is_presenter_hidden() {
            return native_presenter::NativeOverlayInputRouting::default();
        }
        self.overlay_input_routing
            .lock()
            .map(|routing| *routing)
            .unwrap_or_default()
    }
}

#[cfg(windows)]
impl Drop for NativeVideoOutput {
    fn drop(&mut self) {
        crate::gpu_info::emit_vram_trace_with_options(
            "native_output_drop",
            "before_cancel",
            &[],
            false,
        );
        self.cancel.store(true, Ordering::Release);
        if let Some(threads) = self.threads.take() {
            match std::thread::Builder::new()
                .name("native-video-output-drop-join".to_string())
                .spawn(move || {
                    let pump_join_ok = threads.pump.join().is_ok();
                    let render_join_ok = threads.render.join().is_ok();
                    crate::gpu_info::emit_vram_trace(
                        "native_output_drop_join",
                        "after_native_video_threads_join",
                        &[
                            ("pump_join_ok", serde_json::Value::from(pump_join_ok)),
                            ("render_join_ok", serde_json::Value::from(render_join_ok)),
                        ],
                    );
                }) {
                Ok(_) => {}
                Err(e) => {
                    crate::logger::log(format!(
                        "native video output drop join spawn failed: {e:?}"
                    ));
                }
            }
        }
    }
}

#[cfg(windows)]
struct NativeComApartment;

#[cfg(windows)]
impl NativeComApartment {
    fn init() -> Result<Self, String> {
        unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            )
            .ok()
            .map_err(|e| format!("CoInitializeEx: {e:?}"))?;
        }
        Ok(Self)
    }
}

#[cfg(windows)]
impl Drop for NativeComApartment {
    fn drop(&mut self) {
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    }
}

#[cfg(windows)]
struct NativeFullscreenPresentStats {
    presented: u64,
    gpu: u64,
    cpu: u64,
    late_drop: u64,
    wait_timeout: u64,
    max_late_ms: f64,
    max_total_ms: f64,
    max_interval_ms: f64,
    /// Per-frame プレゼン経路を UI に動的公開するための共有 atomic。
    /// `record_present` で `present_path` を都度更新する。
    dynamic: Arc<crate::video::decoder::VideoDynamicState>,
}

#[cfg(windows)]
impl NativeFullscreenPresentStats {
    fn new(dynamic: Arc<crate::video::decoder::VideoDynamicState>) -> Self {
        Self {
            presented: 0,
            gpu: 0,
            cpu: 0,
            late_drop: 0,
            wait_timeout: 0,
            max_late_ms: 0.0,
            max_total_ms: 0.0,
            max_interval_ms: 0.0,
            dynamic,
        }
    }

    fn record_present(
        &mut self,
        outcome: &crate::video::native_presenter::NativePresentOutcome,
        late_ms: f64,
        total_ms: f64,
        interval_ms: f64,
    ) {
        self.presented += 1;
        match outcome.path {
            "d3d11_shared" => {
                self.gpu += 1;
                self.dynamic
                    .present_path
                    .store(crate::video::decoder::PRESENT_PATH_GPU, Ordering::Release);
            }
            "cpu_upload" => {
                self.cpu += 1;
                self.dynamic
                    .present_path
                    .store(crate::video::decoder::PRESENT_PATH_CPU, Ordering::Release);
            }
            _ => {}
        }
        if outcome.wait_timed_out {
            self.wait_timeout += 1;
        }
        self.max_late_ms = self.max_late_ms.max(late_ms);
        self.max_total_ms = self.max_total_ms.max(total_ms);
        self.max_interval_ms = self.max_interval_ms.max(interval_ms);
    }

    fn record_late_drop(&mut self, pts: f64, late_ms: f64, queue_len: usize) {
        self.late_drop += 1;
        crate::perf::event(
            "native_presenter",
            "late_drop",
            None,
            0,
            &[
                ("pts", serde_json::Value::from(pts)),
                ("late_ms", serde_json::Value::from(late_ms)),
                ("queue_len", serde_json::Value::from(queue_len as i64)),
            ],
        );
    }

    fn emit_summary(&self, duration: std::time::Duration) {
        let actual_fps = if duration.as_secs_f64() > 0.0 {
            self.presented as f64 / duration.as_secs_f64()
        } else {
            0.0
        };
        crate::perf::event(
            "native_presenter",
            "summary",
            None,
            0,
            &[
                ("presented", serde_json::Value::from(self.presented as i64)),
                ("gpu_frames", serde_json::Value::from(self.gpu as i64)),
                ("cpu_frames", serde_json::Value::from(self.cpu as i64)),
                ("late_drop", serde_json::Value::from(self.late_drop as i64)),
                (
                    "wait_timeout",
                    serde_json::Value::from(self.wait_timeout as i64),
                ),
                ("actual_fps", serde_json::Value::from(actual_fps)),
                ("max_late_ms", serde_json::Value::from(self.max_late_ms)),
                ("max_total_ms", serde_json::Value::from(self.max_total_ms)),
                (
                    "max_interval_ms",
                    serde_json::Value::from(self.max_interval_ms),
                ),
            ],
        );
        crate::logger::log(format!(
            "[native-video] fullscreen presenter summary: presented={} fps={:.1} gpu={} cpu={} late_drop={} max_late_ms={:.1} max_interval_ms={:.1}",
            self.presented,
            actual_fps,
            self.gpu,
            self.cpu,
            self.late_drop,
            self.max_late_ms,
            self.max_interval_ms
        ));
    }

    /// Per-frame snapshot for the P-key overlay header text. `diag_view` carries the
    /// drift / underrun state from `AudioDiagnostics` (callers atomic-load the values
    /// before invoking; this struct stays decoupled from `Source` / `VideoPlayer`).
    fn overlay_snapshot(
        &self,
        duration: std::time::Duration,
        diag_view: crate::video::audio_diagnostics::OverlayDiagnostics,
    ) -> crate::video::native_presenter::NativeOverlayPerfSnapshot {
        let elapsed_secs = duration.as_secs_f64();
        let actual_fps = if elapsed_secs > 0.0 {
            self.presented as f64 / elapsed_secs
        } else {
            0.0
        };
        crate::video::native_presenter::NativeOverlayPerfSnapshot {
            elapsed_secs,
            presented: self.presented,
            gpu: self.gpu,
            cpu: self.cpu,
            late_drop: self.late_drop,
            wait_timeout: self.wait_timeout,
            actual_fps,
            max_late_ms: self.max_late_ms,
            max_total_ms: self.max_total_ms,
            max_interval_ms: self.max_interval_ms,
            av_drift_ms: diag_view.av_drift_ms,
            av_offset_ms: diag_view.av_offset_ms.unwrap_or(f32::NAN),
            audio_active: diag_view.audio_active,
            audio_lead_ms: diag_view.audio_lead_ms,
            audio_underrun_active: diag_view.audio_underrun_active,
        }
    }
}

#[cfg(windows)]
fn native_reset_unpresented_frame(mut frame: VideoFrame) {
    if let VideoFrameData::Gpu(gpu) = &mut frame.data {
        gpu.reset_unpresented_shared_output();
    }
}

#[cfg(not(windows))]
fn native_reset_unpresented_frame(_frame: VideoFrame) {}

#[cfg(windows)]
fn native_drain_unpresented_queue(queue: &mut std::collections::VecDeque<VideoFrame>) {
    while let Some(frame) = queue.pop_front() {
        native_reset_unpresented_frame(frame);
    }
}

#[cfg(not(windows))]
fn native_drain_unpresented_queue(queue: &mut std::collections::VecDeque<VideoFrame>) {
    queue.clear();
}

struct HeadlessVideoOutput {
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl HeadlessVideoOutput {
    fn spawn(
        video_rx: crossbeam_channel::Receiver<VideoFrame>,
        player_cancel: Arc<AtomicBool>,
        clock: Arc<AvClock>,
        engine_event_tx: EngineEventSender,
        displayed_frame_seq: Arc<AtomicU64>,
        last_displayed_pts_bits: Arc<AtomicU64>,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let worker = std::thread::Builder::new()
            .name("remote-headless-video-output".to_owned())
            .spawn(move || {
                run_headless_video_output(
                    video_rx,
                    worker_stop,
                    player_cancel,
                    clock,
                    engine_event_tx,
                    displayed_frame_seq,
                    last_displayed_pts_bits,
                );
            })
            .map_err(|err| err.to_string())?;
        Ok(Self {
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for HeadlessVideoOutput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

enum VideoOutputState {
    Presentation,
    RemoteHeadless(HeadlessVideoOutput),
    Inactive,
}

#[derive(Default)]
struct HeadlessReadyState {
    ready_epoch: Option<u64>,
    pending: Option<(u64, f64)>,
}

impl HeadlessReadyState {
    fn follow_epoch(&mut self, live_epoch: u64) {
        if self
            .pending
            .is_some_and(|(pending_epoch, _)| pending_epoch != live_epoch)
        {
            self.pending = None;
        }
    }

    fn retry(&mut self, clock: &AvClock, engine_event_tx: &EngineEventSender) {
        let Some((epoch, pts)) = self.pending else {
            return;
        };
        if clock.current_seek_serial() != epoch {
            self.pending = None;
        } else {
            match try_send_headless_first_frame_ready(engine_event_tx, epoch, pts) {
                HeadlessReadySend::Sent => {
                    log_headless_first_frame_ready(epoch, pts);
                    self.ready_epoch = Some(epoch);
                    self.pending = None;
                }
                HeadlessReadySend::Full => {}
                HeadlessReadySend::Disconnected => {
                    self.ready_epoch = Some(epoch);
                    self.pending = None;
                }
            }
        }
    }

    fn observe(&mut self, epoch: u64, pts: f64) -> bool {
        if self.ready_epoch != Some(epoch)
            && self.pending.map(|(pending_epoch, _)| pending_epoch) != Some(epoch)
        {
            self.pending = Some((epoch, pts));
            true
        } else {
            false
        }
    }
}

/// The producer publishes Decoded only after its last enqueue. Read that
/// publication before testing both consumer-owned and channel-owned queues.
fn complete_video_output_tail(
    clock: &AvClock,
    video_rx: &crossbeam_channel::Receiver<VideoFrame>,
    queued_frames: usize,
    frame_in_flight: bool,
) -> bool {
    let serial = clock.current_seek_serial();
    clock.video_decoded_eos(serial)
        && queued_frames == 0
        && !frame_in_flight
        && video_rx.is_empty()
        && clock.complete_video_tail(serial)
}

fn run_headless_video_output(
    video_rx: crossbeam_channel::Receiver<VideoFrame>,
    stop: Arc<AtomicBool>,
    player_cancel: Arc<AtomicBool>,
    clock: Arc<AvClock>,
    engine_event_tx: EngineEventSender,
    displayed_frame_seq: Arc<AtomicU64>,
    last_displayed_pts_bits: Arc<AtomicU64>,
) {
    let mut live_epoch = clock.current_seek_serial();
    crate::logger::log(format!(
        "[remote-headless-video] consumer started: live_epoch={}",
        live_epoch
    ));
    let mut ready = HeadlessReadyState::default();
    let mut drained_frames = 0_u64;
    while !stop.load(Ordering::Acquire) && !player_cancel.load(Ordering::Acquire) {
        let current_epoch = clock.current_seek_serial();
        if current_epoch != live_epoch {
            crate::logger::log(format!(
                "[remote-headless-video] consumer epoch changed: previous_epoch={live_epoch} live_epoch={current_epoch}"
            ));
            live_epoch = current_epoch;
            ready.follow_epoch(live_epoch);
        }
        ready.retry(&clock, &engine_event_tx);
        match video_rx.recv_timeout(std::time::Duration::from_millis(5)) {
            Ok(frame) => {
                let epoch = frame.seek_serial;
                let pts = frame.pts_secs;
                let current_epoch = clock.current_seek_serial();
                if current_epoch != live_epoch {
                    crate::logger::log(format!(
                        "[remote-headless-video] consumer epoch changed: previous_epoch={live_epoch} live_epoch={current_epoch}"
                    ));
                    live_epoch = current_epoch;
                    ready.follow_epoch(live_epoch);
                }
                if epoch == live_epoch {
                    if ready.observe(epoch, pts) {
                        crate::logger::log(format!(
                            "[remote-headless-video] consumer active: epoch={epoch} first_pts={pts:.3} remaining_video_rx_len={}",
                            video_rx.len()
                        ));
                    }
                    last_displayed_pts_bits.store(pts.to_bits(), Ordering::Release);
                    displayed_frame_seq.fetch_add(1, Ordering::AcqRel);
                }
                drained_frames = drained_frames.saturating_add(1);
                native_reset_unpresented_frame(frame);
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
        if complete_video_output_tail(&clock, &video_rx, 0, false) {
            engine_event_tx.wake_ui();
        }
    }

    while let Ok(frame) = video_rx.try_recv() {
        drained_frames = drained_frames.saturating_add(1);
        native_reset_unpresented_frame(frame);
    }
    crate::logger::log(format!(
        "[remote-headless-video] consumer stopped: drained_frames={drained_frames}"
    ));
}

struct VideoOutputRoute {
    player_rx: crossbeam_channel::Receiver<VideoFrame>,
    state: VideoOutputState,
    init_error: Option<String>,
}

fn route_video_output(
    consumer: VideoOutputConsumer,
    video_rx: crossbeam_channel::Receiver<VideoFrame>,
    player_cancel: Arc<AtomicBool>,
    clock: Arc<AvClock>,
    engine_event_tx: EngineEventSender,
    displayed_frame_seq: Arc<AtomicU64>,
    last_displayed_pts_bits: Arc<AtomicU64>,
) -> VideoOutputRoute {
    match consumer {
        VideoOutputConsumer::Presentation => {
            return VideoOutputRoute {
                player_rx: video_rx,
                state: VideoOutputState::Presentation,
                init_error: None,
            };
        }
        VideoOutputConsumer::RemoteHeadless => {}
    }

    let player_rx = dummy_video_rx();
    match HeadlessVideoOutput::spawn(
        video_rx,
        player_cancel,
        clock,
        engine_event_tx,
        displayed_frame_seq,
        last_displayed_pts_bits,
    ) {
        Ok(headless) => VideoOutputRoute {
            player_rx,
            state: VideoOutputState::RemoteHeadless(headless),
            init_error: None,
        },
        Err(error) => VideoOutputRoute {
            player_rx,
            state: VideoOutputState::Inactive,
            init_error: Some(error),
        },
    }
}

enum HeadlessReadySend {
    Sent,
    Full,
    Disconnected,
}

fn log_headless_first_frame_ready(epoch: u64, pts: f64) {
    crate::logger::log(format!(
        "[remote-headless-video] FirstFrameReady emitted: epoch={epoch} pts={pts:.3}"
    ));
}

fn try_send_headless_first_frame_ready(
    engine_event_tx: &EngineEventSender,
    epoch: u64,
    pts: f64,
) -> HeadlessReadySend {
    let event = EngineEvent::Decoder(engine::state::DecoderEvent::FirstFrameReady { epoch, pts });
    match engine_event_tx.try_send(event) {
        Ok(()) => HeadlessReadySend::Sent,
        Err(crossbeam_channel::TrySendError::Full(_)) => HeadlessReadySend::Full,
        Err(crossbeam_channel::TrySendError::Disconnected(_)) => HeadlessReadySend::Disconnected,
    }
}

/// Hidden native presenters do not pace frames against the display clock. Drain both the
/// already-paced queue and the decoder channel so the decoder can continue through demux EOF.
///
/// `drained` is caller-owned scratch storage; production reuses it for the lifetime of the
/// presenter thread. The caller still validates seek serials and reduces the batch to the one
/// latest `FramePresentationState::Hidden` owner.
#[cfg(any(windows, test))]
fn drain_hidden_available_frames<F>(
    queue: &mut std::collections::VecDeque<F>,
    receiver: &crossbeam_channel::Receiver<F>,
    drained: &mut Vec<F>,
) -> usize {
    drained.clear();
    drained.extend(queue.drain(..));
    while let Ok(frame) = receiver.try_recv() {
        drained.push(frame);
    }
    drained.len()
}

// Fence-stall fallback cap. The shared pool also retains at most one typed
// Visible/Hidden frame, so retire stays bounded independently of the current
// presentation owner.
#[cfg(windows)]
const NATIVE_PRESENT_RETIRE_CAP: usize = 4;

/// Native-output-local ownership for the current frame and frames whose
/// asynchronous presenter copy is awaiting disposal.
///
/// `presentation` is the only recent-frame source. `present_retire` never
/// supplies a frame for presentation; it only delays drop until the copy fence
/// completes (or the bounded fallback cap is reached).
#[cfg(windows)]
struct NativeFrameOutputContext {
    presentation: FramePresentationState<VideoFrame>,
    present_retire: std::collections::VecDeque<(VideoFrame, u64)>,
}

#[cfg(windows)]
impl NativeFrameOutputContext {
    fn new() -> Self {
        Self {
            presentation: FramePresentationState::Empty,
            present_retire: std::collections::VecDeque::new(),
        }
    }

    fn retire_len(&self) -> usize {
        self.present_retire.len()
    }

    fn should_represent_for_grade_change(&self, render_grade_changed: bool) -> bool {
        self.presentation
            .should_represent_for_visual_change(render_grade_changed)
    }

    fn should_represent_for_visual_change(&self, changed: bool) -> bool {
        self.presentation
            .should_represent_for_visual_change(changed)
    }

    fn hide(&mut self) {
        self.presentation.hide();
    }

    fn is_hidden(&self) -> bool {
        self.presentation.is_hidden()
    }

    fn frame(&self) -> Option<&VideoFrame> {
        self.presentation.frame()
    }

    fn visible_frame(&self) -> Option<&VideoFrame> {
        self.presentation.visible_frame()
    }

    /// Presentation already succeeded. Keep the visibility/fence update outside
    /// the assertion so optimized builds execute the same transition.
    fn did_present_current_frame(&mut self, fence: u64) {
        let marked_visible = self.presentation.mark_current_visible(fence);
        debug_assert!(marked_visible);
    }

    fn hold_hidden(&mut self, frame: VideoFrame) {
        let displaced = self.presentation.replace_hidden(frame);
        self.dispose_displaced(displaced);
    }

    fn commit_presented(&mut self, frame: VideoFrame, fence: u64) {
        let displaced = self.presentation.replace_visible(frame, fence);
        self.dispose_displaced(displaced);
    }

    fn clear_current(&mut self) {
        let displaced = self.presentation.take_displaced();
        self.dispose_displaced(displaced);
    }

    fn retire_completed(&mut self, completed: Option<u64>) {
        if let Some(completed) = completed {
            while self
                .present_retire
                .front()
                .is_some_and(|(_, value)| *value != 0 && *value <= completed)
            {
                self.present_retire.pop_front();
            }
        }
        self.enforce_retire_cap();
    }

    fn invalidate_retire_fence_prefix(&mut self, count: usize) {
        for entry in self.present_retire.iter_mut().take(count) {
            entry.1 = 0;
        }
    }

    fn dispose_displaced(&mut self, displaced: Option<DisplacedPresentation<VideoFrame>>) {
        match displaced {
            Some(DisplacedPresentation::Hidden { frame }) => {
                native_reset_unpresented_frame(frame);
            }
            Some(DisplacedPresentation::Visible { frame, fence }) => {
                self.present_retire.push_back((frame, fence));
                self.enforce_retire_cap();
            }
            None => {}
        }
    }

    fn enforce_retire_cap(&mut self) {
        while self.present_retire.len() > NATIVE_PRESENT_RETIRE_CAP {
            self.present_retire.pop_front();
        }
    }
}

/// Only the GPU-facing operations of the display-color command are replaceable.
/// Command dispatch, snapshot ownership, visible-frame selection and fence/retire
/// bookkeeping stay shared with the output thread. Scale preparation is outside
/// this boundary: a display-only update must not invalidate or consume it.
#[cfg(windows)]
trait NativeDisplayColorCommandPresenter {
    fn update_display_color(
        &mut self,
        snapshot: Option<NativeDisplayColorSnapshot>,
    ) -> Result<(), String>;
    fn present_display_color_frame(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
    ) -> Result<u64, String>;
    fn display_color_completed_copy_fence(&self) -> Option<u64>;
}

#[cfg(windows)]
impl NativeDisplayColorCommandPresenter for native_presenter::NativeRenderCore {
    fn update_display_color(
        &mut self,
        snapshot: Option<NativeDisplayColorSnapshot>,
    ) -> Result<(), String> {
        self.set_display_color_transform(snapshot)
    }

    fn present_display_color_frame(
        &mut self,
        frame: &VideoFrame,
        sync_interval: u32,
    ) -> Result<u64, String> {
        self.present(frame, sync_interval)
            .map(|outcome| outcome.copy_fence_value)
    }

    fn display_color_completed_copy_fence(&self) -> Option<u64> {
        self.copy_fence_completed_value()
    }
}

#[cfg(windows)]
fn handle_native_display_color_command(
    command: NativeVideoOutputCommand,
    current: &mut Option<NativeDisplayColorSnapshot>,
    presenter: &mut impl NativeDisplayColorCommandPresenter,
    frame_output: &mut NativeFrameOutputContext,
    sync_interval: u32,
) -> Result<bool, String> {
    let NativeVideoOutputCommand::SetDisplayColorTransform { snapshot } = command else {
        return Ok(false);
    };
    let changed = *current != snapshot;
    // The canonical snapshot also supplies placement reconstruction after a GPU
    // update failure, just as it did in the output-thread command arm.
    *current = snapshot.clone();
    presenter.update_display_color(snapshot)?;
    if frame_output.should_represent_for_visual_change(changed) {
        let refresh = frame_output
            .visible_frame()
            .map(|frame| presenter.present_display_color_frame(frame, sync_interval));
        match refresh {
            Some(Ok(fence)) => {
                frame_output.did_present_current_frame(fence);
                frame_output.retire_completed(presenter.display_color_completed_copy_fence());
            }
            Some(Err(error)) => crate::logger::log(format!(
                "[native-video] display color refresh failed: {error}"
            )),
            None => {}
        }
    }
    Ok(true)
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VisibleVideoLoopAction {
    ProcessFrames,
    RefreshSettledResizeThenIdle,
}

#[cfg(any(windows, test))]
fn visible_video_loop_action(
    presenter_hidden: bool,
    is_playing: bool,
    is_seeking: bool,
    waiting_for_first_frame: bool,
) -> VisibleVideoLoopAction {
    if !presenter_hidden && !is_playing && !is_seeking && !waiting_for_first_frame {
        VisibleVideoLoopAction::RefreshSettledResizeThenIdle
    } else {
        VisibleVideoLoopAction::ProcessFrames
    }
}

#[cfg(windows)]
fn refresh_settled_resize_if_due(
    presenter: &mut impl NativeFrameRefreshPresenter,
    frame_output: &mut NativeFrameOutputContext,
    sync_interval: u32,
) {
    if !presenter.take_settled_resize_refresh_due(std::time::Instant::now()) {
        return;
    }

    let refresh = frame_output
        .visible_frame()
        .map(|frame| presenter.present(frame, sync_interval));
    match refresh {
        Some(Ok(outcome)) => {
            frame_output.did_present_current_frame(outcome.copy_fence_value);
            frame_output.retire_completed(presenter.copy_fence_completed_value());
        }
        Some(Err(error)) => crate::logger::log(format!(
            "[native-video] settled resize refresh present failed: {error}"
        )),
        None => {}
    }
}

#[cfg(any(windows, test))]
fn video_grade_render_changed(
    previous: &crate::creative_lut::VideoGradeSnapshot,
    next: &crate::creative_lut::VideoGradeSnapshot,
) -> bool {
    if previous.adjustments != next.adjustments {
        return true;
    }
    if next.adjustments.creative_lut.is_identity() {
        return false;
    }
    match (&previous.lut, &next.lut) {
        (Some(previous), Some(next)) => !std::sync::Arc::ptr_eq(previous, next),
        (None, None) => false,
        _ => true,
    }
}

#[cfg(windows)]
fn emit_native_vram_trace(
    kind: &str,
    reason: &str,
    source: &PresenterSourceState,
    presenter: &native_presenter::NativeRenderCore,
    present_retire_len: usize,
) {
    if !crate::perf::is_enabled() {
        return;
    }
    let (surface_width, surface_height) = presenter.surface_size();
    let (grade_intermediate_bytes, resample_intermediate_bytes) =
        presenter.intermediate_vram_bytes();
    crate::gpu_info::emit_vram_trace(
        kind,
        reason,
        &[
            (
                "source_epoch",
                serde_json::Value::from(source.source_epoch as i64),
            ),
            (
                "source_queue_len",
                serde_json::Value::from(source.queue.len() as i64),
            ),
            (
                "video_rx_len",
                serde_json::Value::from(source.video_rx.len() as i64),
            ),
            (
                "present_retire_len",
                serde_json::Value::from(present_retire_len as i64),
            ),
            (
                "shared_texture_cache_len",
                serde_json::Value::from(presenter.shared_texture_cache_len() as i64),
            ),
            (
                "retired_video_surfaces_len",
                serde_json::Value::from(presenter.retired_video_surface_len() as i64),
            ),
            (
                "surface_width",
                serde_json::Value::from(surface_width as i64),
            ),
            (
                "surface_height",
                serde_json::Value::from(surface_height as i64),
            ),
            (
                "grade_intermediate_bytes",
                serde_json::Value::from(grade_intermediate_bytes),
            ),
            (
                "resample_intermediate_bytes",
                serde_json::Value::from(resample_intermediate_bytes),
            ),
        ],
    );
}

/// 環境変数を「真偽値」として読む。`""`/`"0"`/`"false"`/`"off"`/`"no"`
/// (大小無視) を false、未設定時は `default` を返す。
#[cfg(windows)]
fn native_video_env_flag_enabled(name: &str, default: bool) -> bool {
    std::env::var(name)
        .map(|v| {
            let v = v.trim();
            !(v.is_empty()
                || v == "0"
                || v.eq_ignore_ascii_case("false")
                || v.eq_ignore_ascii_case("off")
                || v.eq_ignore_ascii_case("no"))
        })
        .unwrap_or(default)
}

/// CP7: 環境変数で「明示的に off にされているか」を判定。
/// 値が `0` / `false` / `off` / `no` のとき true、それ以外は false (= 未設定 / その他)。
/// 「default off で 1/true/on/yes で有効化」する `native_video_env_flag_enabled` と異なり、
/// 「default on で 0/false/off/no で無効化」する用途に使う。
fn native_video_env_flag_disabled(name: &str) -> bool {
    std::env::var(name)
        .map(|v| {
            let v = v.trim();
            v == "0"
                || v.eq_ignore_ascii_case("false")
                || v.eq_ignore_ascii_case("off")
                || v.eq_ignore_ascii_case("no")
        })
        .unwrap_or(false)
}

#[cfg(windows)]
fn try_send_native_first_frame_ready(
    engine_event_tx: &EngineEventSender,
    epoch: u64,
    pts: f64,
) -> bool {
    let event = EngineEvent::Decoder(engine::state::DecoderEvent::FirstFrameReady { epoch, pts });
    match engine_event_tx.try_send(event) {
        Ok(()) => {
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_presenter",
                    "first_frame_ready_send",
                    None,
                    0,
                    &[
                        ("result", serde_json::Value::from("sent")),
                        ("epoch", serde_json::Value::from(epoch as i64)),
                        ("pts", serde_json::Value::from(pts)),
                    ],
                );
            }
            true
        }
        Err(crossbeam_channel::TrySendError::Full(_)) => {
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_presenter",
                    "first_frame_ready_send",
                    None,
                    0,
                    &[
                        ("result", serde_json::Value::from("pending")),
                        ("epoch", serde_json::Value::from(epoch as i64)),
                        ("pts", serde_json::Value::from(pts)),
                    ],
                );
            }
            false
        }
        Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "native_presenter",
                    "first_frame_ready_send",
                    None,
                    0,
                    &[
                        ("result", serde_json::Value::from("disconnected")),
                        ("epoch", serde_json::Value::from(epoch as i64)),
                        ("pts", serde_json::Value::from(pts)),
                    ],
                );
            }
            true
        }
    }
}

#[cfg(windows)]
fn send_native_output_event(
    tx: &NativeOutputEventSender,
    source_epoch: u64,
    event: NativeVideoOutputEvent,
) {
    tx.send(source_epoch, event);
}

#[cfg(windows)]
enum DesiredVideoScalePresent {
    None,
    Presented {
        request: VideoScaleSettingsRequest,
        outcome: native_presenter::NativePresentOutcome,
    },
    Rejected,
}

#[cfg(windows)]
fn begin_desired_video_scale_prepare(
    presenter: &mut impl NativeFrameRefreshPresenter,
    state: &mut SourceVideoScaleState,
    frame: &VideoFrame,
    source_epoch: u64,
) -> Result<Option<VideoScaleSettingsRequest>, VideoScaleApplyRejectReason> {
    let Some(request) = state.begin_preparing(source_epoch, true)? else {
        return Ok(None);
    };
    if let Err(error) = presenter.prepare_video_scale_settings(
        frame,
        request.identity,
        request.filter,
        request.smoothing_percent,
        request.anime4k_variant,
    ) {
        return finish_failed_video_scale_prepare(presenter, state, request, error);
    }
    if let Err(reason) = state.mark_prepared(request.identity) {
        state.discard_current();
        presenter.discard_prepared_video_scale_settings();
        return Err(reason);
    }
    Ok(Some(request))
}

#[cfg(windows)]
fn finish_failed_video_scale_prepare(
    presenter: &mut impl NativeFrameRefreshPresenter,
    state: &mut SourceVideoScaleState,
    request: VideoScaleSettingsRequest,
    error: String,
) -> Result<Option<VideoScaleSettingsRequest>, VideoScaleApplyRejectReason> {
    state.discard_current();
    presenter.discard_prepared_video_scale_settings();
    log_failed_video_scale_prepare(request, &error);
    show_rejected_video_scale_toast(presenter, request.origin);
    Ok(None)
}

#[cfg(windows)]
fn log_failed_video_scale_prepare(request: VideoScaleSettingsRequest, error: &str) {
    crate::logger::log(format!(
        "[native-video] scale-filter preparation failed source_epoch={} revision={} error={error}",
        request.identity.source_epoch, request.identity.revision
    ));
}

#[cfg(windows)]
fn show_rejected_video_scale_toast(
    presenter: &mut impl NativeFrameRefreshPresenter,
    origin: VideoScaleChangeOrigin,
) {
    if let Some(toast) = video_scale_feedback_toast(
        presenter.video_scale_shortcut_label().as_deref(),
        origin,
        VideoScaleFeedbackTransition::Rejected,
    ) {
        presenter.show_overlay_toast(toast, false, crate::feedback::FeedbackKind::Warning, None);
    }
}

#[cfg(windows)]
fn present_desired_video_scale_for_frame(
    presenter: &mut impl NativeFrameRefreshPresenter,
    state: &mut SourceVideoScaleState,
    frame: &VideoFrame,
    source_epoch: u64,
    sync_interval: u32,
) -> DesiredVideoScalePresent {
    let request = match begin_desired_video_scale_prepare(presenter, state, frame, source_epoch) {
        Ok(Some(request)) => request,
        Ok(None) => return DesiredVideoScalePresent::None,
        Err(reason) => {
            log_video_scale_apply_reject(None, &reason);
            return DesiredVideoScalePresent::Rejected;
        }
    };
    finish_desired_video_scale_present(presenter, state, frame, request, sync_interval)
}

#[cfg(windows)]
fn finish_desired_video_scale_present(
    presenter: &mut impl NativeFrameRefreshPresenter,
    state: &mut SourceVideoScaleState,
    frame: &VideoFrame,
    request: VideoScaleSettingsRequest,
    sync_interval: u32,
) -> DesiredVideoScalePresent {
    match presenter.present_prepared_video_scale_settings(
        frame,
        sync_interval,
        request.identity,
        request.filter,
        request.smoothing_percent,
        request.anime4k_variant,
    ) {
        Ok(outcome) => {
            let completed = state
                .complete_prepared(request.identity)
                .expect("prepared scale request must remain source-owned through present");
            DesiredVideoScalePresent::Presented {
                request: completed,
                outcome,
            }
        }
        Err(error) => finish_rejected_video_scale_present(presenter, state, request, error),
    }
}

#[cfg(windows)]
fn finish_rejected_video_scale_present(
    presenter: &mut impl NativeFrameRefreshPresenter,
    state: &mut SourceVideoScaleState,
    request: VideoScaleSettingsRequest,
    error: native_presenter::VideoScalePreparedPresentError,
) -> DesiredVideoScalePresent {
    match error {
        native_presenter::VideoScalePreparedPresentError::Rejected(reason) => {
            let completed = state.complete_prepared(request.identity).unwrap_or(request);
            if matches!(reason, VideoScaleApplyRejectReason::SignatureChanged { .. }) {
                state.restore_desired(completed);
            } else if matches!(
                reason,
                VideoScaleApplyRejectReason::NoPrepared
                    | VideoScaleApplyRejectReason::RequestMismatch { .. }
            ) {
                show_rejected_video_scale_toast(presenter, request.origin);
            }
            log_video_scale_apply_reject(Some(request.identity), &reason);
        }
        native_presenter::VideoScalePreparedPresentError::Present(error) => {
            state.discard_current();
            crate::logger::log(format!(
                "[native-video] scale-filter present failed source_epoch={} revision={} error={error}",
                request.identity.source_epoch, request.identity.revision
            ));
            show_rejected_video_scale_toast(presenter, request.origin);
        }
    }
    DesiredVideoScalePresent::Rejected
}

#[cfg(windows)]
fn log_video_scale_apply_reject(
    identity: Option<VideoScaleRequestIdentity>,
    reason: &VideoScaleApplyRejectReason,
) {
    let identity = identity
        .map(|identity| {
            format!(
                "source_epoch={} revision={}",
                identity.source_epoch, identity.revision
            )
        })
        .unwrap_or_else(|| "source_epoch=unknown revision=unknown".to_string());
    crate::logger::log(format!(
        "[native-video] scale-filter apply rejected {identity} reason={} detail={reason:?}",
        reason.code()
    ));
    if crate::perf::is_enabled() {
        let changed_fields = match reason {
            VideoScaleApplyRejectReason::SignatureChanged { fields } => fields.join(","),
            _ => String::new(),
        };
        crate::perf::event(
            "native_presenter",
            "video_scale_apply_rejected",
            None,
            0,
            &[
                ("identity", serde_json::Value::from(identity)),
                ("reason", serde_json::Value::from(reason.code())),
                ("signature_fields", serde_json::Value::from(changed_fields)),
            ],
        );
    }
}

#[cfg(windows)]
fn publish_video_scale_settings_committed(
    presenter: &impl NativeFrameRefreshPresenter,
    ui_event_tx: &NativeOutputEventSender,
    source_epoch: u64,
    request: VideoScaleSettingsRequest,
) {
    let toast = video_scale_feedback_toast(
        presenter.video_scale_shortcut_label().as_deref(),
        request.origin,
        VideoScaleFeedbackTransition::Committed {
            filter: request.filter,
            fallback: presenter.video_scale_fallback_notice(),
        },
    );
    send_native_output_event(
        ui_event_tx,
        source_epoch,
        NativeVideoOutputEvent::VideoScaleSettingsCommitted {
            filter: request.filter,
            smoothing_percent: request.smoothing_percent,
            anime4k_variant: request.anime4k_variant,
            toast,
        },
    );
}

#[cfg(windows)]
fn handle_video_scale_request_command(
    presenter: &mut impl NativeFrameRefreshPresenter,
    source: &mut PresenterSourceState,
    request: VideoScaleSettingsRequest,
) -> bool {
    if request.identity.source_epoch != source.source_epoch {
        log_video_scale_apply_reject(
            Some(request.identity),
            &VideoScaleApplyRejectReason::SourceChanged {
                prepared_source_epoch: request.identity.source_epoch,
                current_source_epoch: source.source_epoch,
            },
        );
        return false;
    }
    presenter.discard_prepared_video_scale_settings();
    source.video_scale_state.replace_desired(request);
    true
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn apply_desired_video_scale_to_held_frame(
    presenter: &mut impl NativeFrameRefreshPresenter,
    source: &mut PresenterSourceState,
    frame_output: &mut NativeFrameOutputContext,
    sync_interval: u32,
    ui_event_tx: &NativeOutputEventSender,
    cur_filter: &mut crate::settings::VideoScaleFilter,
    cur_smoothing: &mut u32,
    cur_variant: &mut Option<anime4k_policy::VideoAnime4kVariant>,
    keep_hidden_after_present: bool,
) -> Option<native_presenter::NativePresentOutcome> {
    if !source.video_scale_state.has_desired() {
        return None;
    }
    let Some(frame) = frame_output.frame() else {
        crate::logger::log(format!(
            "[native-video] scale-filter awaiting displayable frame source_epoch={} reason={}",
            source.source_epoch,
            VideoScaleApplyRejectReason::NoFrame.code()
        ));
        return None;
    };
    let was_hidden = frame_output.is_hidden();
    let result = present_desired_video_scale_for_frame(
        presenter,
        &mut source.video_scale_state,
        frame,
        source.source_epoch,
        sync_interval,
    );
    if let DesiredVideoScalePresent::Presented { request, outcome } = result {
        frame_output.did_present_current_frame(outcome.copy_fence_value);
        if was_hidden && keep_hidden_after_present {
            frame_output.hide();
        }
        frame_output.retire_completed(presenter.copy_fence_completed_value());
        finish_video_scale_commit(
            presenter,
            ui_event_tx,
            source.source_epoch,
            request,
            cur_filter,
            cur_smoothing,
            cur_variant,
        );
        return Some(outcome);
    }
    None
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn finish_video_scale_commit(
    presenter: &impl NativeFrameRefreshPresenter,
    ui_event_tx: &NativeOutputEventSender,
    source_epoch: u64,
    request: VideoScaleSettingsRequest,
    cur_filter: &mut crate::settings::VideoScaleFilter,
    cur_smoothing: &mut u32,
    cur_variant: &mut Option<anime4k_policy::VideoAnime4kVariant>,
) {
    *cur_filter = request.filter;
    *cur_smoothing = request.smoothing_percent;
    *cur_variant = request.anime4k_variant;
    publish_video_scale_settings_committed(presenter, ui_event_tx, source_epoch, request);
}

#[cfg(windows)]
fn publish_native_overlay_input_routing(
    tx: &NativeOutputEventSender,
    source_epoch: u64,
    published: &mut native_presenter::NativeOverlayInputRouting,
    routing: native_presenter::NativeOverlayInputRouting,
) {
    if *published == routing {
        return;
    }
    *published = routing;
    send_native_output_event(
        tx,
        source_epoch,
        NativeVideoOutputEvent::OverlayInputRouting(routing),
    );
}

#[cfg(windows)]
fn publish_pending_seek_strip_presentation(
    presenter: &mut native_presenter::NativeRenderCore,
    tx: &NativeOutputEventSender,
    source_epoch: u64,
    generation: u64,
) {
    let Some(update) = presenter.pending_seek_strip_presentation() else {
        return;
    };
    let event = match update {
        seek_strip::SeekStripPresentedUpdate::Hidden(stamp) => {
            seek_strip::SeekStripPresentationEvent::Hidden(stamp.session_at_generation(generation))
        }
        seek_strip::SeekStripPresentedUpdate::Visible { stamp, window } => {
            seek_strip::SeekStripPresentationEvent::Visible {
                stamp: stamp.session_at_generation(generation),
                window: window.map(|window| window.at_generation(generation)),
            }
        }
    };
    if tx
        .publish_seek_strip_presentation(source_epoch, event)
        .is_ok()
    {
        match event {
            seek_strip::SeekStripPresentationEvent::Hidden(stamp) => crate::logger::log(format!(
                "[native-video] seek-strip presented update published: source_epoch={source_epoch} session={} generation={} visible=false",
                stamp.session_id.0, stamp.generation
            )),
            seek_strip::SeekStripPresentationEvent::Visible { stamp, window } => {
                crate::logger::log(format!(
                    "[native-video] seek-strip presented update published: source_epoch={source_epoch} session={} generation={} visible=true revision={:?} reported_count={:?}",
                    stamp.session_id.0,
                    stamp.generation,
                    window.map(|window| window.stamp.layout_revision.0),
                    window.map(|window| window.visible_count)
                ));
            }
        }
        presenter.acknowledge_seek_strip_presentation(update);
    }
}

#[cfg(windows)]
fn native_window_event_should_forward_to_app(
    event: &native_window::NativeVideoWindowEvent,
    overlay_forwards: bool,
) -> bool {
    overlay_forwards
        || matches!(
            event,
            native_window::NativeVideoWindowEvent::MouseActivationEaten(_)
        )
        || native_window::native_video_mouse_seek_hold_terminal(event)
}

#[cfg(windows)]
fn send_native_overlay_command(
    tx: &NativeOutputEventSender,
    source_epoch: u64,
    generation: u64,
    command: crate::video::native_presenter::NativeOverlayCommand,
) {
    use crate::video::native_presenter::NativeOverlayCommand as Command;
    let event = match command {
        Command::SetDeinterlaceMode { mode } => NativeVideoOutputEvent::SetDeinterlaceMode { mode },
        Command::SelectAudioTrack { stream_index } => {
            NativeVideoOutputEvent::SelectAudioTrack { stream_index }
        }
        Command::Seek { target_secs } => NativeVideoOutputEvent::Seek { target_secs },
        Command::SeekRelative { delta_secs } => NativeVideoOutputEvent::SeekRelative { delta_secs },
        Command::SeekMedium { forward } => NativeVideoOutputEvent::SeekMedium { forward },
        Command::TouchChromeLearned => NativeVideoOutputEvent::TouchChromeLearned,
        Command::PanoramaDrag {
            delta_points,
            viewport_height_points,
        } => NativeVideoOutputEvent::PanoramaDrag {
            delta_points,
            viewport_height_points,
        },
        Command::PanoramaWheel { delta } => NativeVideoOutputEvent::PanoramaWheel { delta },
        Command::VideoZoomWheel {
            delta,
            pointer_points,
        } => NativeVideoOutputEvent::VideoZoomWheel {
            delta,
            pointer_points,
        },
        Command::TogglePanorama => NativeVideoOutputEvent::TogglePanorama,
        Command::CyclePanoramaProjection => NativeVideoOutputEvent::CyclePanoramaProjection,
        Command::SetPanoramaProjection(projection) => {
            NativeVideoOutputEvent::SetPanoramaProjection(projection)
        }
        Command::ResetPanorama => NativeVideoOutputEvent::ResetPanorama,
        Command::ResetVideoZoom => NativeVideoOutputEvent::ResetVideoZoom,
        Command::TileSeek { target_secs } => NativeVideoOutputEvent::TileSeek { target_secs },
        Command::NavigateItem { delta, via_wheel } => {
            NativeVideoOutputEvent::NavigateItem { delta, via_wheel }
        }
        Command::NormalWheel { delta, alt } => NativeVideoOutputEvent::NormalWheel { delta, alt },
        Command::TileColumnsDelta { delta } => NativeVideoOutputEvent::TileColumnsDelta { delta },
        Command::RequestSeekThumbnail {
            target_secs,
            bar_width_points,
            pixels_per_point,
        } => NativeVideoOutputEvent::RequestSeekThumbnail {
            target_secs,
            bar_width_points,
            pixels_per_point,
        },
        Command::ClearSeekThumbnail => NativeVideoOutputEvent::ClearSeekThumbnail,
        Command::OpenSeekStrip => NativeVideoOutputEvent::OpenSeekStrip { generation },
        Command::CloseSeekStrip { cause, stamp } => NativeVideoOutputEvent::CloseSeekStrip {
            cause,
            stamp: stamp.session_at_generation(generation),
        },
        Command::MoveSeekStrip { center, stamp } => NativeVideoOutputEvent::MoveSeekStrip {
            center,
            stamp: stamp.at_generation(generation),
        },
        Command::CommitSeekStrip { center, stamp } => NativeVideoOutputEvent::CommitSeekStrip {
            center,
            stamp: stamp.at_generation(generation),
        },
        Command::RequestSeekStripWindow { .. } => {
            debug_assert!(
                false,
                "RequestSeekStripWindow must be attached to the presented snapshot"
            );
            return;
        }
        Command::SetSeekStripView { view, expected } => NativeVideoOutputEvent::SetSeekStripView {
            view,
            generation,
            expected: expected.map(|stamp| stamp.at_generation(generation)),
        },
        Command::SetSeekStripHeight { height, expected } => {
            NativeVideoOutputEvent::SetSeekStripHeight {
                height,
                generation,
                expected: expected.map(|stamp| stamp.at_generation(generation)),
            }
        }
        Command::SetSeekPreviewSize { size, expected } => {
            NativeVideoOutputEvent::SetSeekPreviewSize {
                size,
                generation,
                expected: expected.map(|stamp| stamp.at_generation(generation)),
            }
        }
        Command::StepSeekStripRange { steps, stamp } => {
            NativeVideoOutputEvent::StepSeekStripRange {
                steps,
                stamp: stamp.at_generation(generation),
            }
        }
        Command::ToggleTileMode => NativeVideoOutputEvent::ToggleTileMode,
        Command::TogglePerfOverlay => NativeVideoOutputEvent::TogglePerfOverlay,
        Command::ToggleSidePanelMode => NativeVideoOutputEvent::ToggleSidePanelMode,
        Command::ToggleBarLock { bar } => NativeVideoOutputEvent::ToggleBarLock { bar },
        Command::ToggleSeekStripLock { expected } => NativeVideoOutputEvent::ToggleSeekStripLock {
            generation,
            expected: expected.map(|stamp| stamp.at_generation(generation)),
        },
        Command::ToggleClickInfoOpen => NativeVideoOutputEvent::ToggleClickInfoOpen,
        Command::CloseInfoPanel => NativeVideoOutputEvent::CloseInfoPanel,
        Command::ToggleLeftPanelLock => NativeVideoOutputEvent::ToggleLeftPanelLock,
        Command::ToggleInfoPanelLock => NativeVideoOutputEvent::ToggleInfoPanelLock,
        Command::OpenTouchInfoPanel => NativeVideoOutputEvent::OpenTouchInfoPanel,
        Command::DismissTouchSidePanels => NativeVideoOutputEvent::DismissTouchSidePanels,
        Command::ToggleVst3Gui => NativeVideoOutputEvent::ToggleVst3Gui,
        Command::ToggleAudioMode => NativeVideoOutputEvent::ToggleAudioMode,
        Command::CloseFullscreen => NativeVideoOutputEvent::CloseFullscreen { generation },
        Command::ToggleWindowMode => NativeVideoOutputEvent::ToggleWindowMode,
        Command::ToggleDetachedViewerMode => NativeVideoOutputEvent::ToggleDetachedViewerMode,
        Command::ToggleDisplayMirror => NativeVideoOutputEvent::ToggleDisplayMirror,
        Command::SetVst3PanelVisible { visible } => {
            NativeVideoOutputEvent::SetVst3PanelVisible { visible }
        }
        Command::SetVst3VideoCompact { compact } => {
            NativeVideoOutputEvent::SetVst3VideoCompact { compact }
        }
        Command::SetVst3PanelPos { pos } => NativeVideoOutputEvent::SetVst3PanelPos { pos },
        Command::Vst3ShowSlotGui { idx, path } => {
            NativeVideoOutputEvent::Vst3ShowSlotGui { idx, path }
        }
        Command::Vst3HideSlotGui { idx, path } => {
            NativeVideoOutputEvent::Vst3HideSlotGui { idx, path }
        }
        Command::Vst3SetBypass { idx, path, bypass } => {
            NativeVideoOutputEvent::Vst3SetBypass { idx, path, bypass }
        }
        Command::VideoAdjustLoadSlot { slot_idx } => {
            NativeVideoOutputEvent::VideoAdjustLoadSlot { slot_idx }
        }
        Command::VideoAdjustSaveSlot { slot_idx } => {
            NativeVideoOutputEvent::VideoAdjustSaveSlot { slot_idx }
        }
        Command::Vst3LoadChainSlot { slot_idx } => {
            NativeVideoOutputEvent::Vst3LoadChainSlot { slot_idx }
        }
        Command::Vst3SaveChainSlot { slot_idx } => {
            NativeVideoOutputEvent::Vst3SaveChainSlot { slot_idx }
        }
        Command::SeekToStartAndPlay => NativeVideoOutputEvent::SeekToStartAndPlay,
        Command::TogglePlay => NativeVideoOutputEvent::TogglePlay,
        Command::ToggleMute => NativeVideoOutputEvent::ToggleMute,
        Command::FinishVolumeDrag {
            volume,
            source_epoch: origin,
        } => {
            send_native_output_event(
                tx,
                origin,
                NativeVideoOutputEvent::FinishVolumeDrag { volume },
            );
            return;
        }
        Command::SetVolume { volume, persist } => {
            NativeVideoOutputEvent::SetVolume { volume, persist }
        }
        Command::SetVideoAdjustments {
            adjustments,
            persist,
        } => NativeVideoOutputEvent::SetVideoAdjustments {
            adjustments,
            persist,
        },
        Command::RequestVideoScaleSettings {
            filter,
            smoothing_percent,
        } => NativeVideoOutputEvent::RequestVideoScaleSettings {
            filter,
            smoothing_percent,
        },
        Command::SetVideoAnime4kBudget { budget } => {
            NativeVideoOutputEvent::SetVideoAnime4kBudget { budget }
        }
        Command::RemeasureVideoAnime4k => NativeVideoOutputEvent::RemeasureVideoAnime4k,
        Command::SetPlaybackSpeed { speed } => NativeVideoOutputEvent::SetPlaybackSpeed { speed },
        Command::StepPlaybackSpeed { delta } => NativeVideoOutputEvent::StepPlaybackSpeed { delta },
        Command::CopyFrameToClipboard => NativeVideoOutputEvent::CopyFrameToClipboard,
        Command::FrameStep { direction } => NativeVideoOutputEvent::FrameStep { direction },
        Command::ToggleLoop => NativeVideoOutputEvent::ToggleLoop,
        Command::AdvanceAbRepeat => NativeVideoOutputEvent::AdvanceAbRepeat,
        Command::ToggleContinuous => NativeVideoOutputEvent::ToggleContinuous,
        Command::AddBookmarkCurrent => NativeVideoOutputEvent::AddBookmarkCurrent,
        Command::AddBookmarkAt { target_secs } => {
            NativeVideoOutputEvent::AddBookmarkAt { target_secs }
        }
        Command::SetPinCurrent { clicked_secs } => {
            NativeVideoOutputEvent::SetPinCurrent { clicked_secs }
        }
        Command::SetPinAt { target_secs } => NativeVideoOutputEvent::SetPinAt { target_secs },
        Command::JumpMarker { next } => NativeVideoOutputEvent::JumpMarker { next },
        Command::SaveFrameToFile => NativeVideoOutputEvent::SaveFrameToFile,
        Command::SetBookmarkTitle { id, title } => {
            NativeVideoOutputEvent::SetBookmarkTitle { id, title }
        }
        Command::DeleteBookmark { id } => NativeVideoOutputEvent::DeleteBookmark { id },
        Command::DeletePin => NativeVideoOutputEvent::DeletePin,
        Command::BulkAddBookmarks { entries } => {
            NativeVideoOutputEvent::BulkAddBookmarks { entries }
        }
        Command::ExportBookmarksToClipboard { seconds_only } => {
            NativeVideoOutputEvent::ExportBookmarksToClipboard { seconds_only }
        }
        Command::ClearAllBookmarksForCurrent => NativeVideoOutputEvent::ClearAllBookmarksForCurrent,
        Command::OpenExternalUrl { url } => NativeVideoOutputEvent::OpenExternalUrl { url },
        Command::SetRating { stars } => NativeVideoOutputEvent::SetRating { stars },
        Command::ToggleTag { name } => NativeVideoOutputEvent::ToggleTag { name },
        Command::AddTag { name } => NativeVideoOutputEvent::AddTag { name },
        Command::RemoveTag { name } => NativeVideoOutputEvent::RemoveTag { name },
        Command::OpenTagViewForTag { name } => NativeVideoOutputEvent::OpenTagViewForTag { name },
        Command::ToggleNormalize => NativeVideoOutputEvent::ToggleNormalize,
        Command::ToggleAudioEffects => NativeVideoOutputEvent::ToggleAudioEffects,
        Command::DisableNormalize => NativeVideoOutputEvent::DisableNormalize,
        Command::CancelNormalizeScan => NativeVideoOutputEvent::CancelNormalizeScan,
    };
    send_native_output_event(tx, source_epoch, event);
}

#[cfg(windows)]
fn native_window_mode_for_placement(
    placement: NativeVideoPlacement,
    rect: windows::Win32::Foundation::RECT,
) -> crate::video::native_window::NativeVideoWindowMode {
    match placement {
        NativeVideoPlacement::MainWindowChild => {
            crate::video::native_window::NativeVideoWindowMode::Child { rect }
        }
        NativeVideoPlacement::DetachedViewerChild => {
            crate::video::native_window::NativeVideoWindowMode::Child { rect }
        }
        NativeVideoPlacement::FullscreenBorderless => {
            crate::video::native_window::NativeVideoWindowMode::Borderless { rect }
        }
        NativeVideoPlacement::DetachedWindow => {
            crate::video::native_window::NativeVideoWindowMode::WindowedAt { rect }
        }
    }
}

#[cfg(windows)]
fn native_window_owner_for_placement(owner_hwnd: u64, placement: NativeVideoPlacement) -> u64 {
    match placement {
        NativeVideoPlacement::DetachedWindow => 0,
        NativeVideoPlacement::MainWindowChild
        | NativeVideoPlacement::DetachedViewerChild
        | NativeVideoPlacement::FullscreenBorderless => owner_hwnd,
    }
}

#[cfg(windows)]
fn native_hud_overlay_enabled_for_placement(
    config: &NativeVideoOutputConfig,
    placement: NativeVideoPlacement,
) -> bool {
    native_hud_overlay_enabled_for_values(
        config.hud_overlay_enabled,
        placement,
        native_video_env_flag_disabled("MIV_HUD_OVERLAY"),
    )
}

#[cfg(windows)]
fn native_hud_overlay_enabled_for_values(
    hud_overlay_enabled: bool,
    placement: NativeVideoPlacement,
    env_disabled: bool,
) -> bool {
    let placement_supports_hud = match placement {
        NativeVideoPlacement::MainWindowChild
        | NativeVideoPlacement::DetachedViewerChild
        | NativeVideoPlacement::DetachedWindow => false,
        NativeVideoPlacement::FullscreenBorderless => true,
    };
    hud_overlay_enabled && placement_supports_hud && !env_disabled
}

#[cfg(windows)]
struct NativeWindowAttach {
    targets: crate::video::native_window_host::NativeRenderTargets,
    width: u32,
    height: u32,
    pixels_per_point: f32,
    observation: crate::video::native_window_host::NativeWindowObservation,
    presenter_hwnd: u64,
}

/// この window event が、いま描画している presenter 世代のものか。
///
/// 各 host window の `NativeVideoWindowEventEnvelope` は、その window の epoch を
/// **生成時に焼き付けて**いる (`NativeVideoWindowEventSink` は host ごとに作られる)。
/// placement 切替で presenter を作り直すと世代が進むので、旧 window の wndproc が出した
/// event はこの述語で落ちる。**キー入力の stale 判定はこの 1 か所が担っている** ——
/// App 側は裸の `NativeVideoWindowEvent` を受け取るため、ここを通った後では
/// 「どの世代の window が出したか」を問い直せない (backlog §1.124)。
///
/// 旧 `GetAsyncKeyState` による物理レベル問い合わせは、この述語が入る前 (2026-07-01) の
/// 代用判定だった。処理時点の押下状態は、既に配送された離散 `KeyDown` の識別子にならない。
#[cfg(windows)]
fn window_event_belongs_to_generation(
    envelope: &crate::video::native_window::NativeVideoWindowEventEnvelope,
    cur_generation: u64,
) -> bool {
    envelope.epoch == cur_generation && envelope.generation == cur_generation
}

#[cfg(windows)]
fn wait_for_native_window_attach(
    mut recv: impl FnMut(std::time::Duration) -> NativeLifecycleReceive,
    request: u64,
    epoch: u64,
    cancel: &AtomicBool,
) -> Result<NativeWindowAttach, NativeOutputExit> {
    loop {
        match receive_native_output_lifecycle(cancel, || {
            recv(std::time::Duration::from_millis(10))
        })? {
            Some(native_window_pump::PumpLifecycleEvent::Attach {
                request: actual_request,
                epoch: actual_epoch,
                targets,
                width,
                height,
                pixels_per_point,
                observation,
                presenter_hwnd,
            }) if actual_request == request && actual_epoch == epoch => {
                return Ok(NativeWindowAttach {
                    targets: targets.into_targets(),
                    width,
                    height,
                    pixels_per_point,
                    observation,
                    presenter_hwnd,
                });
            }
            Some(_) | None => {}
        }
    }
}

#[cfg(windows)]
fn wait_for_native_window_published(
    mut recv: impl FnMut(std::time::Duration) -> NativeLifecycleReceive,
    request: u64,
    epoch: u64,
    cancel: &AtomicBool,
    mut startup_timeline: Option<&mut native_startup_timeline::NativeStartupTimeline>,
) -> Result<(), NativeOutputExit> {
    loop {
        match receive_native_output_lifecycle(cancel, || {
            recv(std::time::Duration::from_millis(10))
        })? {
            Some(native_window_pump::PumpLifecycleEvent::Published {
                request: actual_request,
                epoch: actual_epoch,
            }) if actual_request == request && actual_epoch == epoch => return Ok(()),
            Some(_) => {}
            None => {
                if let Some(timeline) = startup_timeline.as_deref_mut() {
                    timeline.checkpoint();
                }
            }
        }
    }
}

#[cfg(windows)]
fn wait_for_native_window_resize(
    mut recv: impl FnMut(std::time::Duration) -> NativeLifecycleReceive,
    epoch: u64,
    cancel: &AtomicBool,
) -> Result<(u32, u32), NativeOutputExit> {
    loop {
        match receive_native_output_lifecycle(cancel, || {
            recv(std::time::Duration::from_millis(10))
        })? {
            Some(native_window_pump::PumpLifecycleEvent::Resized {
                epoch: actual_epoch,
                width,
                height,
            }) if actual_epoch == epoch => return Ok((width, height)),
            Some(_) | None => {}
        }
    }
}

#[cfg(windows)]
fn wait_for_native_window_visibility(
    mut recv: impl FnMut(std::time::Duration) -> NativeLifecycleReceive,
    epoch: u64,
    visible: bool,
    cancel: &AtomicBool,
) -> Result<(), NativeOutputExit> {
    loop {
        match receive_native_output_lifecycle(cancel, || {
            recv(std::time::Duration::from_millis(10))
        })? {
            Some(native_window_pump::PumpLifecycleEvent::VisibilityApplied {
                epoch: actual_epoch,
                visible: actual_visible,
            }) if actual_epoch == epoch && actual_visible == visible => return Ok(()),
            Some(_) | None => {}
        }
    }
}

#[cfg(windows)]
fn publish_native_display_color_failure(slot: &Mutex<Option<String>>, error: String) {
    let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
    slot.get_or_insert(error);
}

/// Bound only the initial frame wait. Broken/slow videos must still expose
/// their preparing/error overlay and real HWND input path. Before publication
/// the App's black startup cover already fills the screen, so waiting up to
/// this deadline does not worsen the visible startup surface.
#[cfg(any(windows, test))]
const NATIVE_INITIAL_PRIME_LIMIT: std::time::Duration = std::time::Duration::from_millis(750);

#[cfg(windows)]
const NAVIGATION_PREVIEW_CLEAR_DELAY: std::time::Duration = std::time::Duration::from_millis(40);

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq)]
enum NativeInitialPublishDecision {
    Wait,
    Primed,
    AudioOnly,
    Hidden,
    VideoEnded,
    Deadline,
}

#[cfg(any(windows, test))]
fn native_initial_publish_decision(
    primed: bool,
    audio_only: bool,
    initial_visibility: NativeVideoInitialVisibility,
    video_ended: bool,
    elapsed: std::time::Duration,
) -> NativeInitialPublishDecision {
    if primed {
        NativeInitialPublishDecision::Primed
    } else if audio_only {
        NativeInitialPublishDecision::AudioOnly
    } else if !initial_visibility.is_visible() {
        NativeInitialPublishDecision::Hidden
    } else if video_ended {
        NativeInitialPublishDecision::VideoEnded
    } else if elapsed >= NATIVE_INITIAL_PRIME_LIMIT {
        NativeInitialPublishDecision::Deadline
    } else {
        NativeInitialPublishDecision::Wait
    }
}

#[cfg(windows)]
fn sync_native_source_seek_serial(source: &mut PresenterSourceState) {
    let clock_serial = source.clock.current_seek_serial();
    if clock_serial != source.last_seen_serial {
        native_drain_unpresented_queue(&mut source.queue);
        source.last_seen_serial = clock_serial;
        source.first_frame_event_last_epoch = None;
        source.pending_first_frame_event = None;
        source.last_present_source_pts = None;
    }
}

/// Return whether the decoder channel is disconnected, after draining all
/// available frames up to the ordinary visible pacing queue cap.
#[cfg(windows)]
fn receive_native_visible_frames(
    source: &mut PresenterSourceState,
    startup_timeline: &mut native_startup_timeline::NativeStartupTimeline,
) -> bool {
    use native_startup_timeline::StartupMilestone;

    let clock_serial = source.clock.current_seek_serial();
    // Visible playback remains display-paced. Stop draining when source.queue reaches
    // `MAX_NATIVE_SOURCE_QUEUE`: this bounds shared GPU-frame ownership and lets the
    // decoder's existing full-channel policy provide back-pressure.
    while source.queue.len() < MAX_NATIVE_SOURCE_QUEUE {
        let frame = match source.video_rx.try_recv() {
            Ok(frame) => frame,
            Err(crossbeam_channel::TryRecvError::Empty) => return false,
            Err(crossbeam_channel::TryRecvError::Disconnected) => return true,
        };
        startup_timeline.mark(StartupMilestone::FirstReceive);
        if frame.seek_serial < clock_serial {
            native_reset_unpresented_frame(frame);
            continue;
        }
        if frame.seek_serial > source.last_seen_serial {
            native_drain_unpresented_queue(&mut source.queue);
            source.last_seen_serial = frame.seek_serial;
            source.first_frame_event_last_epoch = None;
            source.pending_first_frame_event = None;
            source.last_present_source_pts = None;
        }
        source.queue.push_back(frame);
    }
    false
}

/// Whether the decoder had already made a later frame when the current one was selected.
/// Call it right after `select_native_frame_candidate`: the present that follows
/// waits for the display, and a frame that arrives during that wait may already be late.
#[cfg(windows)]
fn native_decoder_is_ahead(source: &PresenterSourceState) -> bool {
    // A queued frame may be in the future or held back by the loop picture end. In either case
    // decoding has progressed beyond the selected frame, so the clock should keep advancing.
    // Frames left in the channel by the queue cap do not count: their time is unknown.
    !source.queue.is_empty()
}

#[cfg(windows)]
fn select_native_frame_candidate(
    source: &mut PresenterSourceState,
    presenter_hidden: bool,
    waiting_for_first_frame: bool,
    startup_timeline: &mut native_startup_timeline::NativeStartupTimeline,
) -> (Option<VideoFrame>, u32, f64) {
    use native_startup_timeline::StartupMilestone;

    let now = source.clock.now_secs();
    let candidates: Vec<frame_selection::FrameCandidate> = source
        .queue
        .iter()
        .map(|f| frame_selection::FrameCandidate {
            pts_secs: f.pts_secs,
            seek_serial: f.seek_serial,
        })
        .collect();
    let selection = if presenter_hidden {
        frame_selection::FrameSelection {
            actions: if candidates.is_empty() {
                Vec::new()
            } else {
                debug_assert_eq!(candidates.len(), 1);
                vec![frame_selection::PopAction::Display]
            },
        }
    } else {
        let snapshot = source.clock.frame_selection_snapshot();
        frame_selection::select_frame_for_present(
            &candidates,
            now,
            snapshot.serial,
            source.last_seen_serial,
            waiting_for_first_frame,
            snapshot.is_seeking,
            clock::DISPLAY_LEAD_TOLERANCE_SECS,
            snapshot.loop_picture_end,
        )
    };
    drop(candidates);
    let mut latest_renderable: Option<VideoFrame> = None;
    let mut late_drop_delta = 0u32;
    for action in &selection.actions {
        let frame = source
            .queue
            .pop_front()
            .expect("frame_selection::select_frame_for_present promised this many frames");
        match action {
            frame_selection::PopAction::DiscardStale => {
                native_reset_unpresented_frame(frame);
            }
            frame_selection::PopAction::LateDrop => {
                let late_ms = ((now - frame.pts_secs) * 1000.0).max(0.0);
                source
                    .present_stats
                    .record_late_drop(frame.pts_secs, late_ms, source.queue.len());
                late_drop_delta = late_drop_delta.saturating_add(1);
                native_reset_unpresented_frame(frame);
            }
            frame_selection::PopAction::Display => {
                startup_timeline.mark(StartupMilestone::FirstCandidate);
                debug_assert!(
                    latest_renderable.is_none(),
                    "FrameSelection invariant: at most one Display per tick"
                );
                latest_renderable = Some(frame);
            }
        }
    }
    (latest_renderable, late_drop_delta, now)
}

#[cfg(test)]
mod native_initial_startup_tests {
    use super::*;
    use std::time::Duration;
    #[cfg(windows)]
    use std::time::Instant;

    #[test]
    fn native_initial_publish_conditions_prioritize_prime_audio_and_terminal_before_deadline() {
        use NativeInitialPublishDecision::*;

        for elapsed in [
            Duration::ZERO,
            NATIVE_INITIAL_PRIME_LIMIT,
            Duration::from_secs(1),
        ] {
            for audio_only in [false, true] {
                for video_ended in [false, true] {
                    assert_eq!(
                        native_initial_publish_decision(
                            true,
                            audio_only,
                            NativeVideoInitialVisibility::Visible,
                            video_ended,
                            elapsed,
                        ),
                        Primed
                    );
                }
                assert_eq!(
                    native_initial_publish_decision(
                        false,
                        true,
                        NativeVideoInitialVisibility::Visible,
                        audio_only,
                        elapsed,
                    ),
                    AudioOnly
                );
            }
            assert_eq!(
                native_initial_publish_decision(
                    false,
                    false,
                    NativeVideoInitialVisibility::Visible,
                    true,
                    elapsed,
                ),
                VideoEnded
            );
        }
        assert_eq!(
            native_initial_publish_decision(
                false,
                false,
                NativeVideoInitialVisibility::Visible,
                false,
                NATIVE_INITIAL_PRIME_LIMIT - Duration::from_nanos(1),
            ),
            Wait
        );
        assert_eq!(
            native_initial_publish_decision(
                false,
                false,
                NativeVideoInitialVisibility::Visible,
                false,
                NATIVE_INITIAL_PRIME_LIMIT,
            ),
            Deadline
        );
        assert_eq!(
            native_initial_publish_decision(
                false,
                false,
                NativeVideoInitialVisibility::Visible,
                false,
                Duration::from_millis(751),
            ),
            Deadline
        );
    }

    #[cfg(windows)]
    fn source_fixture() -> (
        PresenterSourceState,
        crossbeam_channel::Sender<VideoFrame>,
        crossbeam_channel::Receiver<EngineEvent>,
    ) {
        let (video_tx, video_rx) = crossbeam_channel::bounded(16);
        let (event_tx, event_rx) = crossbeam_channel::bounded(16);
        let source = PresenterSourceState::new(SwitchSourcePayload {
            video_rx,
            clock: Arc::new(AvClock::new(1.0, Arc::new(AtomicU64::new(0)))),
            user_seek_coalesce: Arc::new(Mutex::new(UserSeekCoalesceState::default())),
            engine_event_tx: EngineEventSender::new(event_tx, Arc::new(VideoUiWake::default())),
            displayed_frame_seq: Arc::new(AtomicU64::new(0)),
            last_displayed_pts_bits: Arc::new(AtomicU64::new(f64::NAN.to_bits())),
            frame_step_active: Arc::new(AtomicBool::new(false)),
            duration_secs_bits: Arc::new(AtomicU64::new(30.0_f64.to_bits())),
            dynamic: Arc::new(decoder::VideoDynamicState::default()),
            audio_diagnostics: Arc::new(audio_diagnostics::AudioDiagnostics::new(Instant::now())),
            source_epoch: 0,
            user_rotation: crate::rotation_db::Rotation::None,
            fallback_file_name: "startup-test.mp4".to_string(),
            show_preparing_overlay: false,
        });
        (source, video_tx, event_rx)
    }

    #[cfg(windows)]
    #[test]
    fn native_marker_selection_prefers_pending_then_valid_issued_target() {
        let (source, _video, _events) = source_fixture();
        source.clock.set_paused_position(100.0);
        source.clock.request_seek(100.0);
        source.user_seek_coalesce.lock().unwrap().last_issued = Some(IssuedUserSeek {
            target_secs: 180.0,
            serial: source.clock.current_seek_serial(),
            at: Instant::now(),
            displayed_seq: source.displayed_frame_seq.load(Ordering::Acquire),
        });
        let selection =
            || native_marker_selection_position(&source.clock, &source.user_seek_coalesce);
        assert_eq!(selection(), 180.0);
        source
            .user_seek_coalesce
            .lock()
            .unwrap()
            .pending_target_secs = Some(20.0);
        assert_eq!(
            selection(),
            20.0,
            "pending backward seek wins over issued target"
        );
        source
            .user_seek_coalesce
            .lock()
            .unwrap()
            .pending_target_secs = None;
        source
            .clock
            .mark_seek_interrupted(source.clock.current_seek_serial());
        assert_eq!(selection(), 100.0);
        source.clock.request_seek(60.0);
        assert_eq!(
            selection(),
            60.0,
            "a different serial retires the old issued target"
        );
        source.user_seek_coalesce.lock().unwrap().last_issued = Some(IssuedUserSeek {
            target_secs: 59.9997,
            serial: source.clock.current_seek_serial(),
            at: Instant::now(),
            displayed_seq: source.displayed_frame_seq.load(Ordering::Acquire),
        });
        assert_eq!(
            selection(),
            60.0,
            "clock advancement wins over its earlier target"
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_marker_selection_reads_only_the_current_source_owner() {
        let (source, _video, _events) = source_fixture();
        let (sibling, _sibling_video, _sibling_events) = source_fixture();
        let shared_pending = Arc::clone(&source.user_seek_coalesce);
        shared_pending.lock().unwrap().pending_target_secs = Some(12.0);
        assert_eq!(
            native_marker_selection_position(&source.clock, &source.user_seek_coalesce),
            12.0
        );
        assert_eq!(
            native_marker_selection_position(&sibling.clock, &sibling.user_seek_coalesce),
            0.0
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_frame_step_long_reverse_clears_only_own_override_without_clock_write() {
        for newer_seek in [false, true] {
            let (mut source, _video, _events) = source_fixture();
            source.clock.set_paused_position(10.0);
            source.clock.request_frame_step_seek(0.0, 10.0, -1);
            source.frame_step_active.store(true, Ordering::Release);
            let serial = source.clock.current_seek_serial();
            if newer_seek {
                source.clock.request_seek(20.0);
            }
            publish_native_frame_readiness(
                &mut source,
                serial,
                8.0,
                false,
                &AtomicBool::new(false),
            );
            assert_eq!(source.clock.is_seeking(), newer_seek);
            assert_eq!(
                source.clock.now_secs(),
                if newer_seek { 20.0 } else { 10.0 }
            );
            if newer_seek {
                source
                    .clock
                    .clear_seek_target_override(source.clock.current_seek_serial());
                assert_eq!(source.clock.now_secs(), 10.0);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_frame_step_retired_serial_allows_silent_fallback() {
        let (mut source, _video, _events) = source_fixture();
        source.clock.request_frame_step_seek(0.0, 10.0, -1);
        let serial = source.clock.current_seek_serial();
        source.clock.clear_seek_target_override(serial);
        source.clock.set_playing(true);
        source.clock.set_fallback_anchor(10.0);
        source.first_frame_event_last_epoch = Some(serial);
        publish_native_frame_readiness(&mut source, serial, 9.8, false, &AtomicBool::new(true));
        assert_eq!(source.clock.anchor_pts_for_test(), 9.8);
        source.clock.request_seek(20.0);
        let serial = source.clock.current_seek_serial();
        publish_native_frame_readiness(&mut source, serial, 8.0, false, &AtomicBool::new(true));
        assert!(source.clock.is_seeking());
    }

    #[cfg(windows)]
    #[test]
    fn hidden_readiness_does_not_advance_silent_or_lost_audio_clock() {
        for lost in [false, true] {
            let (mut source, _video, events) = source_fixture();
            if lost {
                source.clock.notify_audio_active();
                source.clock.mark_audio_lane_lost();
            }
            source.clock.set_playing(true);
            let first = AtomicBool::new(false);
            publish_native_frame_readiness(&mut source, 0, 2.0, false, &first);
            assert!((source.clock.now_secs() - 2.0).abs() < 0.05);
            assert!(matches!(
                events.try_recv(),
                Ok(EngineEvent::Decoder(
                    engine::state::DecoderEvent::FirstFrameReady { epoch: 0, .. }
                ))
            ));
            let start = Instant::now();
            let before = source.clock.now_secs();
            for _ in 0..500 {
                let pts = source.clock.now_secs() + 0.3;
                publish_native_frame_readiness(&mut source, 0, pts, false, &first);
            }
            assert!(
                (source.clock.now_secs() - before - start.elapsed().as_secs_f64()).abs() < 0.01
            );
            // Late frames still reset the wall anchor, as in released playback.
            let late = source.clock.now_secs() - 0.2;
            publish_native_frame_readiness(&mut source, 0, late, false, &first);
            assert!((source.clock.now_secs() - late).abs() < 0.05);
            source.clock.notify_audio_active();
            let before = source.clock.now_secs();
            // A late frame would reset a silent clock, so this distinguishes the audio gate.
            publish_native_frame_readiness(&mut source, 0, before - 0.2, false, &first);
            assert!((source.clock.now_secs() - before).abs() < 0.05);
        }
    }

    /// §1.1362: sends `frames` through the production receive / select / publish steps of a silent
    /// video playing at 5.0, and returns the frame shown and the clock anchor after it.
    #[cfg(windows)]
    fn silent_anchor_after_present(frames: &[f64]) -> (f64, f64) {
        let (mut source, tx, _events) = source_fixture();
        source.clock.set_playing(true);
        source.clock.set_fallback_anchor(5.0);
        source.first_frame_event_last_epoch = Some(0);
        for pts in frames {
            tx.send(frame(0, *pts)).unwrap();
        }
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
        receive_native_visible_frames(&mut source, &mut timeline);
        let (shown, _, _) = select_native_frame_candidate(&mut source, false, false, &mut timeline);
        let ahead = native_decoder_is_ahead(&source);
        let shown = shown.unwrap().pts_secs;
        publish_native_frame_readiness(&mut source, 0, shown, ahead, &AtomicBool::new(true));
        (shown, source.clock.anchor_pts_for_test())
    }

    #[cfg(windows)]
    #[test]
    fn silent_speed_1362_waiting_for_the_display_does_not_pull_the_clock_back() {
        assert_eq!(silent_anchor_after_present(&[4.7, 4.8, 60.0]), (4.8, 5.0));
    }

    #[cfg(windows)]
    #[test]
    fn silent_speed_1362_slow_decoder_still_pulls_the_clock_back() {
        assert_eq!(silent_anchor_after_present(&[4.8]), (4.8, 4.8));
        assert_eq!(silent_anchor_after_present(&[4.7, 4.8]), (4.8, 4.8));
        // The queue cap leaves late frames in the channel. They are not a lead.
        let late: Vec<f64> = (0..MAX_NATIVE_SOURCE_QUEUE + 2)
            .map(|index| 4.8 + index as f64 * 0.01)
            .collect();
        let shown = late[MAX_NATIVE_SOURCE_QUEUE - 1];
        assert_eq!(silent_anchor_after_present(&late), (shown, shown));
    }

    #[cfg(windows)]
    #[test]
    fn loop_end_1389_held_due_frame_does_not_pull_silent_clock_back() {
        let (mut source, tx, _events) = source_fixture();
        source.clock.set_playing(true);
        source.clock.set_paused_position(20.2);
        source.clock.set_loop_picture_end(0, Some(19.999));
        source.first_frame_event_last_epoch = Some(0);
        for pts in [19.95, 19.98, 20.0] {
            tx.send(frame(0, pts)).unwrap();
        }
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
        receive_native_visible_frames(&mut source, &mut timeline);
        let (shown, drops, _) =
            select_native_frame_candidate(&mut source, false, false, &mut timeline);
        let pts = shown.unwrap().pts_secs;
        assert_eq!(pts, 19.98);
        assert_eq!(drops, 1);
        assert_eq!(source.queue.front().unwrap().pts_secs, 20.0);
        let ahead = native_decoder_is_ahead(&source);
        assert!(ahead);
        publish_native_frame_readiness(&mut source, 0, pts, ahead, &AtomicBool::new(true));
        assert_eq!(source.clock.anchor_pts_for_test(), 20.2);
        let (shown, drops, _) =
            select_native_frame_candidate(&mut source, false, false, &mut timeline);
        assert!(shown.is_none());
        assert_eq!(drops, 0);
        assert_eq!(source.queue.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn loop_end_1389_serial_context_and_hidden_selection() {
        let (mut source, _tx, _events) = source_fixture();
        let (mut other, _other_tx, _other_events) = source_fixture();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
        for state in [&mut source, &mut other] {
            state.clock.set_paused_position(21.0);
            state.queue.push_back(frame(0, 20.0));
        }
        source.clock.set_loop_picture_end(0, Some(19.999));
        let (shown, _, _) = select_native_frame_candidate(&mut source, false, false, &mut timeline);
        assert!(shown.is_none());
        let (shown, _, _) = select_native_frame_candidate(&mut other, false, false, &mut timeline);
        assert_eq!(shown.unwrap().pts_secs, 20.0);
        let (shown, _, _) = select_native_frame_candidate(&mut source, true, false, &mut timeline);
        assert_eq!(shown.unwrap().pts_secs, 20.0);

        source.queue.push_back(frame(0, 20.0));
        source.clock.request_seek(21.0);
        sync_native_source_seek_serial(&mut source);
        assert!(source.queue.is_empty());
        let serial = source.clock.current_seek_serial();
        source.clock.clear_seek_target_override(serial);
        source.clock.set_paused_position(21.0);
        source.queue.push_back(frame(serial, 21.0));
        let (shown, _, _) = select_native_frame_candidate(&mut source, false, false, &mut timeline);
        assert_eq!(shown.unwrap().pts_secs, 21.0);
    }

    #[cfg(windows)]
    #[test]
    fn loop_end_1389_first_seek_picture_publishes_readiness_even_past_limit() {
        for playing in [false, true] {
            for waiting in [false, true] {
                let (mut source, tx, events) = source_fixture();
                source.clock.set_playing(playing);
                source.clock.request_seek(19.99);
                sync_native_source_seek_serial(&mut source);
                let serial = source.clock.current_seek_serial();
                source.clock.set_loop_picture_end(serial, Some(19.999));
                tx.send(frame(serial, 20.1)).unwrap();
                tx.send(frame(serial, 20.14)).unwrap();
                let mut timeline =
                    native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
                receive_native_visible_frames(&mut source, &mut timeline);
                let (shown, drops, _) =
                    select_native_frame_candidate(&mut source, false, waiting, &mut timeline);
                assert_eq!(shown.unwrap().pts_secs, 20.1);
                assert_eq!(drops, 0);
                assert_eq!(source.queue.len(), 1);
                publish_native_frame_readiness(
                    &mut source,
                    serial,
                    20.1,
                    true,
                    &AtomicBool::new(true),
                );
                assert!(
                    matches!(events.try_recv(), Ok(EngineEvent::Decoder(engine::state::DecoderEvent::FirstFrameReady { epoch, pts })) if epoch == serial && pts == 20.1)
                );
                assert!(!source.clock.is_seeking());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn hidden_readiness_pending_notification_does_not_repeat_first_anchor_exception() {
        let (mut source, _video, _) = source_fixture();
        let (tx, rx) = crossbeam_channel::bounded(1);
        let event = EngineEvent::Decoder(engine::state::DecoderEvent::FirstFrameReady {
            epoch: 99,
            pts: 0.0,
        });
        tx.send(event).unwrap();
        source.engine_event_tx = EngineEventSender::new(tx, Arc::new(VideoUiWake::default()));
        source.clock.set_playing(true);
        let first = AtomicBool::new(false);
        publish_native_frame_readiness(&mut source, 0, 2.0, false, &first);
        assert!(source.pending_first_frame_event.is_some());
        for _ in 0..100 {
            publish_native_frame_readiness(&mut source, 0, 2.5, false, &first);
        }
        assert!(source.clock.now_secs() < 2.1);
        rx.try_recv().unwrap();
        publish_native_frame_readiness(&mut source, 0, 2.5, false, &first);
        assert!(rx.try_recv().is_ok());
        assert!(source.clock.now_secs() < 2.1);
        source.clock.request_seek(10.0);
        let serial = source.clock.current_seek_serial();
        publish_native_frame_readiness(&mut source, serial, 10.5, false, &first);
        assert!(!source.clock.is_seeking());
        assert!((source.clock.now_secs() - 10.5).abs() < 0.05);
    }
    #[cfg(windows)]
    fn frame(serial: u64, pts: f64) -> VideoFrame {
        VideoFrame {
            width: 1,
            height: 1,
            data: VideoFrameData::Cpu(vec![0; 4]),
            sar_num: 1,
            sar_den: 1,
            pts_secs: pts,
            seek_serial: serial,
            orientation: display_metadata::VideoOrientation::IDENTITY,
        }
    }

    #[cfg(windows)]
    fn prime_outcome() -> native_presenter::NativePresentOutcome {
        native_presenter::NativePresentOutcome {
            path: "test",
            shared_handle: 0,
            shared_cache_hit: false,
            shared_texture_gen: 0,
            fence_value: 0,
            copy_fence_value: 7,
            surface_width: 1,
            surface_height: 1,
            geometry_changed: false,
            surface_swapped: false,
            commit_sync_ms: 0.0,
            wait_ms: 0.0,
            wait_timed_out: false,
            fence_wait_ms: 0.0,
            open_shared_ms: 0.0,
            keyed_mutex_ms: 0.0,
            keyed_mutex_cast_ms: 0.0,
            keyed_mutex_acquire_ms: 0.0,
            copy_call_ms: 0.0,
            copy_ms: 0.0,
            present_waitable_ms: 0.0,
            present_call_ms: 0.0,
            present_ms: 0.0,
        }
    }

    #[cfg(windows)]
    #[derive(Default)]
    struct PublicationSink {
        samples: usize,
        probes: Vec<(f64, u64)>,
    }

    #[cfg(windows)]
    impl NativePresentPublicationSink for PublicationSink {
        fn push_overlay_perf_sample(
            &mut self,
            _sample: native_presenter::NativeOverlayPerfSample,
            _snapshot: native_presenter::NativeOverlayPerfSnapshot,
        ) {
            self.samples += 1;
        }
        fn first_present_probe(&mut self, pts: f64, serial: u64, _elapsed_ms: f64) {
            self.probes.push((pts, serial));
        }
    }

    #[cfg(windows)]
    struct Publication {
        sink: PublicationSink,
        first: AtomicBool,
        requested_epoch: AtomicU64,
        preview_clear: Option<Instant>,
        probe_logged: bool,
        summary_at: Instant,
        present_at: Instant,
        started: Instant,
    }

    #[cfg(windows)]
    impl Publication {
        fn new() -> Self {
            let started = Instant::now();
            Self {
                sink: PublicationSink::default(),
                first: AtomicBool::new(false),
                requested_epoch: AtomicU64::new(0),
                preview_clear: None,
                probe_logged: false,
                summary_at: started,
                present_at: started,
                started,
            }
        }
        fn publish(
            &mut self,
            completion: NativePresentCompletion,
            source: &mut PresenterSourceState,
            frames: &NativeFrameOutputContext,
            timeline: &mut native_startup_timeline::NativeStartupTimeline,
        ) {
            completion.publish(
                frames.frame().unwrap(),
                source,
                &mut self.sink,
                timeline,
                &self.requested_epoch,
                &self.first,
                &mut self.preview_clear,
                &mut self.probe_logged,
                &mut self.summary_at,
                &mut self.present_at,
                self.started,
                false,
                1,
                frames.retire_len(),
            );
        }
        fn assert_unpublished(&self) {
            assert!(!self.first.load(Ordering::Acquire));
            assert_eq!(self.sink.samples, 0);
            assert!(self.sink.probes.is_empty());
            assert!(!self.probe_logged);
            assert!(self.preview_clear.is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_keeps_frame_and_defers_readiness_until_publication_once() {
        let (mut source, tx, events) = source_fixture();
        source.clock.request_seek(12.0);
        sync_native_source_seek_serial(&mut source);
        let serial = source.clock.current_seek_serial();
        tx.send(frame(serial - 1, 0.0)).unwrap();
        tx.send(frame(serial, 12.0)).unwrap();
        tx.send(frame(serial, 12.5)).unwrap();
        let mut publication = Publication::new();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(publication.started, true);
        let mut frames = NativeFrameOutputContext::new();
        let mut submitted = Vec::new();
        let completion = prime_initial_native_frame(
            &mut source,
            &mut frames,
            &mut timeline,
            &AtomicBool::new(false),
            false,
            NativeVideoInitialVisibility::Visible,
            publication.started,
            |_, _, frame| {
                submitted.push(frame.pts_secs);
                Ok((prime_outcome(), Some(0)))
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(submitted, vec![12.0]);
        assert_eq!(completion.outcome.copy_fence_value, 7);
        assert_eq!(frames.frame().unwrap().pts_secs, 12.0);
        assert!(matches!(
            frames.presentation,
            FramePresentationState::Visible { fence: 7, .. }
        ));
        publication.assert_unpublished();
        assert!(timeline.is_pending_for_test());
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 0);
        assert!(f64::from_bits(source.last_displayed_pts_bits.load(Ordering::Acquire)).is_nan());
        assert!(events.is_empty());
        assert!(source.clock.is_seeking());
        assert_eq!(source.queue.front().unwrap().pts_secs, 12.5);

        publication.publish(completion, &mut source, &frames, &mut timeline);
        assert!(publication.first.load(Ordering::Acquire));
        assert_eq!(publication.sink.samples, 1);
        assert_eq!(publication.sink.probes, vec![(12.0, serial)]);
        assert!(publication.probe_logged);
        let preview_clear = publication.preview_clear.unwrap();
        assert!(source.last_present_wall.is_some());
        assert_eq!(source.last_present_source_pts, Some(12.0));
        assert_eq!(source.present_stats.presented, 1);
        assert!(!timeline.is_pending_for_test());
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 1);
        assert_eq!(
            f64::from_bits(source.last_displayed_pts_bits.load(Ordering::Acquire)),
            12.0
        );
        assert!(!source.clock.is_seeking());
        assert!(matches!(
            events.try_recv(),
            Ok(EngineEvent::Decoder(engine::state::DecoderEvent::FirstFrameReady { epoch, pts }))
                if epoch == serial && pts == 12.0
        ));
        assert!(events.is_empty());
        let (candidate, drops, _) =
            select_native_frame_candidate(&mut source, false, false, &mut timeline);
        assert!(candidate.is_none());
        assert_eq!(drops, 0);
        assert_eq!(source.queue.front().unwrap().pts_secs, 12.5);
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 1);
        assert_eq!(frames.frame().unwrap().pts_secs, 12.0);
        assert!(events.is_empty());
        source.clock.set_paused_position(12.5);
        let (candidate, drops, _) =
            select_native_frame_candidate(&mut source, false, false, &mut timeline);
        let frame = candidate.unwrap();
        assert_eq!(frame.pts_secs, 12.5);
        assert_eq!(drops, 0);
        let mut outcome = prime_outcome();
        outcome.copy_fence_value = 8;
        let completion = NativePresentCompletion::new(
            outcome,
            Instant::now(),
            drops,
            false,
            source.source_epoch,
            frame.seek_serial,
        );
        frames.commit_presented(frame, 8);
        publication.publish(completion, &mut source, &frames, &mut timeline);
        assert_eq!(publication.sink.samples, 2);
        assert_eq!(publication.sink.probes.len(), 1);
        assert_eq!(publication.preview_clear, Some(preview_clear));
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 2);
        assert_eq!(frames.frame().unwrap().pts_secs, 12.5);
        assert_eq!(frames.retire_len(), 1);
        assert!(events.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_abandoned_before_publication_sends_no_readiness() {
        struct FrameLease {
            frames: NativeFrameOutputContext,
            detached: Arc<AtomicBool>,
            in_use: Arc<AtomicBool>,
            order: Arc<Mutex<Vec<&'static str>>>,
        }
        impl Drop for FrameLease {
            fn drop(&mut self) {
                let event = if self.detached.load(Ordering::Acquire) {
                    "frame_release"
                } else {
                    "frame_release_before_detach"
                };
                self.order.lock().unwrap().push(event);
                self.in_use.store(false, Ordering::Release);
            }
        }
        let (mut source, tx, events) = source_fixture();
        tx.send(frame(0, 1.0)).unwrap();
        let detached = Arc::new(AtomicBool::new(false));
        let in_use = Arc::new(AtomicBool::new(true));
        let order = Arc::new(Mutex::new(Vec::new()));
        let mut lease = FrameLease {
            frames: NativeFrameOutputContext::new(),
            detached: Arc::clone(&detached),
            in_use: Arc::clone(&in_use),
            order: Arc::clone(&order),
        };
        let publication = Publication::new();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(publication.started, true);
        let cancel = AtomicBool::new(false);
        let completion = prime_initial_native_frame(
            &mut source,
            &mut lease.frames,
            &mut timeline,
            &cancel,
            false,
            NativeVideoInitialVisibility::Visible,
            publication.started,
            |_, _, _| Ok((prime_outcome(), None)),
        )
        .unwrap();
        assert!(completion.is_some());
        assert!(matches!(
            lease.frames.presentation,
            FramePresentationState::Visible { fence: 7, .. }
        ));
        // Cancel inside the actual Published receive, before any readiness is
        // published and while the submitted frame's copy lease is still owned.
        timeline.enter(native_startup_timeline::StartupStage::WindowPublished);
        let result = wait_for_native_window_published(
            |_| {
                cancel.store(true, Ordering::Release);
                Err(crossbeam_channel::RecvTimeoutError::Timeout)
            },
            1,
            1,
            &cancel,
            Some(&mut timeline),
        );
        drop(completion);
        let result = finish_native_initial_startup(
            (),
            result,
            || order.lock().unwrap().push("shutdown"),
            |_| {
                assert!(in_use.load(Ordering::Acquire));
                assert_eq!(lease.frames.frame().unwrap().pts_secs, 1.0);
                order.lock().unwrap().push("detach");
                detached.store(true, Ordering::Release);
            },
        );
        assert!(result.unwrap().is_none());
        assert!(in_use.load(Ordering::Acquire));
        drop(lease);
        assert!(!in_use.load(Ordering::Acquire));
        assert_eq!(
            *order.lock().unwrap(),
            vec!["shutdown", "detach", "frame_release"]
        );
        publication.assert_unpublished();
        assert!(timeline.is_pending_for_test());
        timeline.finish_stopped_for_test(|result, reason| {
            assert_eq!((result, reason), ("stopped", "wait_window_published"));
        });
        assert!(!timeline.is_pending_for_test());
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 0);
        assert!(f64::from_bits(source.last_displayed_pts_bits.load(Ordering::Acquire)).is_nan());
        assert!(source.first_frame_event_last_epoch.is_none());
        assert!(events.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_discards_failed_candidate_then_publishes_second_once() {
        let (mut source, tx, events) = source_fixture();
        tx.send(frame(0, 1.0)).unwrap();
        tx.send(frame(0, 2.0)).unwrap();
        let mut frames = NativeFrameOutputContext::new();
        let mut publication = Publication::new();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(publication.started, true);
        let mut attempts = Vec::new();
        let completion = prime_initial_native_frame(
            &mut source,
            &mut frames,
            &mut timeline,
            &AtomicBool::new(false),
            false,
            NativeVideoInitialVisibility::Visible,
            publication.started,
            |_, _, frame| {
                attempts.push(frame.pts_secs);
                if attempts.len() == 1 {
                    Err("injected first-frame failure".to_string())
                } else {
                    Ok((prime_outcome(), None))
                }
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(attempts, vec![1.0, 2.0]);
        assert_eq!(frames.frame().unwrap().pts_secs, 2.0);
        assert!(source.queue.is_empty());
        publication.assert_unpublished();
        assert!(events.is_empty());
        publication.publish(completion, &mut source, &frames, &mut timeline);
        assert_eq!(publication.sink.samples, 1);
        assert_eq!(publication.sink.probes, vec![(2.0, 0)]);
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 1);
        assert_eq!(source.present_stats.presented, 1);
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events.try_recv(),
            Ok(EngineEvent::Decoder(engine::state::DecoderEvent::FirstFrameReady { epoch: 0, pts }))
                if pts == 2.0
        ));
        assert!(!timeline.is_pending_for_test());
    }

    #[cfg(windows)]
    fn assert_superseded_prime_does_not_publish(seek: bool) {
        let (mut source, tx, events) = source_fixture();
        // The old PTS is beyond the new target, so the old publication would
        // overwrite a paused anchor even though the old serial cannot clear it.
        tx.send(frame(0, 30.0)).unwrap();
        let mut frames = NativeFrameOutputContext::new();
        let mut publication = Publication::new();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(publication.started, true);
        let completion = prime_initial_native_frame(
            &mut source,
            &mut frames,
            &mut timeline,
            &AtomicBool::new(false),
            false,
            NativeVideoInitialVisibility::Visible,
            publication.started,
            |_, _, _| Ok((prime_outcome(), None)),
        )
        .unwrap()
        .unwrap();
        publication.assert_unpublished();
        if seek {
            source.clock.request_seek(10.0);
            source.clock.set_paused_position(10.0);
        } else {
            // The render owner still holds source A while B is queued.
            publication.requested_epoch.store(1, Ordering::Release);
        }
        publication.publish(completion, &mut source, &frames, &mut timeline);
        publication.assert_unpublished();
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 0);
        assert!(f64::from_bits(source.last_displayed_pts_bits.load(Ordering::Acquire)).is_nan());
        assert_eq!(source.present_stats.presented, 0);
        assert!(source.last_present_wall.is_none());
        assert!(source.last_present_source_pts.is_none());
        assert!(source.first_frame_event_last_epoch.is_none());
        assert!(source.pending_first_frame_event.is_none());
        assert!(events.is_empty());
        assert!(timeline.is_pending_for_test());
        assert_eq!(frames.frame().unwrap().pts_secs, 30.0);
        assert!(matches!(
            frames.presentation,
            FramePresentationState::Visible { fence: 7, .. }
        ));
        assert_eq!(frames.retire_len(), 0);
        if seek {
            assert!(source.clock.is_seeking());
            assert_eq!(source.clock.now_secs(), 10.0);
            // Remove only the current override to observe the underlying anchor.
            source
                .clock
                .clear_seek_target_override(source.clock.current_seek_serial());
            assert_eq!(source.clock.now_secs(), 10.0);
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_stale_source_does_not_publish_readiness() {
        assert_superseded_prime_does_not_publish(false);
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_stale_seek_preserves_new_anchor_and_readiness() {
        assert_superseded_prime_does_not_publish(true);
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_hidden_open_does_not_submit_or_own_visible_frame() {
        let (mut source, tx, events) = source_fixture();
        tx.send(frame(0, 1.0)).unwrap();
        let mut frames = NativeFrameOutputContext::new();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(Instant::now(), true);
        let completion = prime_initial_native_frame(
            &mut source,
            &mut frames,
            &mut timeline,
            &AtomicBool::new(false),
            false,
            NativeVideoInitialVisibility::Hidden,
            Instant::now(),
            |_, _, _| panic!("hidden initial open must use the ordinary hidden-hold loop"),
        )
        .unwrap();
        assert!(completion.is_none());
        assert!(frames.frame().is_none());
        assert!(source.queue.is_empty());
        assert_eq!(source.video_rx.len(), 1);
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 0);
        assert!(events.is_empty());
        assert_eq!(
            native_initial_publish_decision(
                false,
                false,
                NativeVideoInitialVisibility::Hidden,
                true,
                NATIVE_INITIAL_PRIME_LIMIT,
            ),
            NativeInitialPublishDecision::Hidden
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_cancel_is_successful_shutdown_without_publication() {
        let (mut source, tx, events) = source_fixture();
        tx.send(frame(0, 1.0)).unwrap();
        let mut frames = NativeFrameOutputContext::new();
        let publication = Publication::new();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(publication.started, true);
        let cancel = AtomicBool::new(false);
        let mut attempts = 0;
        let result = prime_initial_native_frame(
            &mut source,
            &mut frames,
            &mut timeline,
            &cancel,
            false,
            NativeVideoInitialVisibility::Visible,
            publication.started,
            |_, _, _| {
                attempts += 1;
                cancel.store(true, Ordering::Release);
                Ok((prime_outcome(), None))
            },
        );
        assert!(matches!(&result, Err(NativeOutputExit::Stopped)));
        assert_eq!(frames.frame().unwrap().pts_secs, 1.0);
        let order = Mutex::new(Vec::new());
        let run_result = finish_native_initial_startup(
            (),
            result,
            || {
                publication.first.store(false, Ordering::Release);
                order.lock().unwrap().push("shutdown");
            },
            |_| {
                assert!(!publication.first.load(Ordering::Acquire));
                assert!(frames.frame().is_some());
                order.lock().unwrap().push("detach");
            },
        )
        .map(|completed| assert!(completed.is_none()));
        drop(frames);
        assert_eq!(run_result, Ok(()));
        assert_eq!(*order.lock().unwrap(), vec!["shutdown", "detach"]);
        assert_eq!(attempts, 1);
        publication.assert_unpublished();
        assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 0);
        assert_eq!(source.present_stats.presented, 0);
        assert!(source.first_frame_event_last_epoch.is_none());
        assert!(events.is_empty());
        assert!(timeline.is_pending_for_test());
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_startup_pump_wait_error_is_not_cancellation() {
        let error = "actual pump failure".to_string();
        let result = wait_for_native_window_published(
            |_| {
                Ok(native_window_pump::PumpLifecycleEvent::Fault {
                    request: 1,
                    message: error.clone(),
                })
            },
            1,
            1,
            &AtomicBool::new(false),
            None,
        );
        let order = Mutex::new(Vec::new());
        let result = finish_native_initial_startup(
            (),
            result,
            || order.lock().unwrap().push("shutdown"),
            |_| order.lock().unwrap().push("detach"),
        );
        assert_eq!(
            result,
            Err(NativeOutputExit::Failed(format!(
                "window request 1 failed: {error}"
            )))
        );
        assert_eq!(*order.lock().unwrap(), vec!["detach"]);
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_prime_audio_deadline_terminal_and_cancel_do_not_submit() {
        for reason in ["audio", "deadline", "terminal", "cancel"] {
            let (mut source, _tx, events) = source_fixture();
            let mut frames = NativeFrameOutputContext::new();
            let mut timeline =
                native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
            if reason == "terminal" {
                source.clock.note_video_decoded_eos(0);
            }
            let started = if reason == "deadline" {
                Instant::now() - NATIVE_INITIAL_PRIME_LIMIT
            } else {
                Instant::now()
            };
            let result = prime_initial_native_frame(
                &mut source,
                &mut frames,
                &mut timeline,
                &AtomicBool::new(reason == "cancel"),
                reason == "audio",
                NativeVideoInitialVisibility::Visible,
                started,
                |_, _, _| panic!("early publication/cancel must not submit a frame"),
            );
            if reason == "cancel" {
                assert!(result.is_err());
            } else {
                assert!(result.unwrap().is_none());
            }
            assert!(frames.frame().is_none());
            assert_eq!(source.displayed_frame_seq.load(Ordering::Acquire), 0);
            assert!(events.is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_selection_uses_shared_serial_late_drop_and_resume_rules() {
        let (mut source, tx, _events) = source_fixture();
        source.clock.request_seek(20.0);
        sync_native_source_seek_serial(&mut source);
        let serial = source.clock.current_seek_serial();
        tx.send(frame(serial - 1, 0.0)).unwrap();
        tx.send(frame(serial, 20.5)).unwrap();
        tx.send(frame(serial, 21.0)).unwrap();
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
        receive_native_visible_frames(&mut source, &mut timeline);
        let (candidate, drops, _) =
            select_native_frame_candidate(&mut source, false, true, &mut timeline);
        assert_eq!(candidate.unwrap().pts_secs, 20.5);
        assert_eq!(drops, 0);
        assert_eq!(source.queue.len(), 1);
        source.clock.set_paused_position(22.0);
        source.clock.clear_seek_target_override(serial);
        let (candidate, drops, _) =
            select_native_frame_candidate(&mut source, false, false, &mut timeline);
        assert_eq!(candidate.unwrap().pts_secs, 21.0);
        assert_eq!(drops, 0);
        source.queue.push_back(frame(serial, 21.1));
        source.queue.push_back(frame(serial, 21.2));
        let (candidate, drops, _) =
            select_native_frame_candidate(&mut source, false, false, &mut timeline);
        assert_eq!(candidate.unwrap().pts_secs, 21.2);
        assert_eq!(drops, 1);
        assert!(source.queue.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_terminal_signals_wait_for_channel_and_source_queue_drain() {
        let (mut source, tx, _events) = source_fixture();
        assert!(!native_initial_video_ended(&source, false));
        source.clock.note_video_decoded_eos(0);
        assert!(native_initial_video_ended(&source, false));
        tx.send(frame(0, 0.0)).unwrap();
        assert!(!native_initial_video_ended(&source, false));
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
        receive_native_visible_frames(&mut source, &mut timeline);
        assert!(!native_initial_video_ended(&source, false));
        let (candidate, _, _) =
            select_native_frame_candidate(&mut source, false, true, &mut timeline);
        assert!(candidate.is_some());
        assert!(native_initial_video_ended(&source, false));
        source.clock.request_seek(1.0);
        assert!(!native_initial_video_ended(&source, false));
        source.clock.set_decode_failed(true);
        assert!(native_initial_video_ended(&source, false));
        source.clock.set_decode_failed(false);
        assert!(native_initial_video_ended(&source, true));
    }

    #[cfg(windows)]
    #[test]
    fn native_initial_receive_observes_decoder_disconnect_after_queued_frames() {
        let (mut source, tx, _events) = source_fixture();
        tx.send(frame(0, 0.0)).unwrap();
        drop(tx);
        let mut timeline =
            native_startup_timeline::NativeStartupTimeline::new(Instant::now(), false);
        assert!(receive_native_visible_frames(&mut source, &mut timeline));
        assert_eq!(source.queue.len(), 1);
        // Disconnection must not bypass the last available frame.
        let (candidate, _, _) =
            select_native_frame_candidate(&mut source, false, true, &mut timeline);
        assert!(candidate.is_some());
    }
}

/// The only transport-facing publication for a newly displayed/held frame.
/// Initial prime calls this only after Published, through its consumed receipt.
#[cfg(windows)]
fn publish_native_frame_readiness(
    source: &mut PresenterSourceState,
    serial: u64,
    pts: f64,
    decoder_ahead: bool,
    first_presented_out: &AtomicBool,
) -> bool {
    source
        .last_displayed_pts_bits
        .store(pts.to_bits(), Ordering::Release);
    source.displayed_frame_seq.fetch_add(1, Ordering::Release);
    let first_present_for_source = !first_presented_out.swap(true, Ordering::AcqRel);
    let first_of_serial = source.first_frame_event_last_epoch != Some(serial)
        && !matches!(source.pending_first_frame_event, Some((epoch, _)) if epoch == serial);
    let should_emit_first_frame_ready = source.first_frame_event_last_epoch != Some(serial);
    if should_emit_first_frame_ready {
        if try_send_native_first_frame_ready(&source.engine_event_tx, serial, pts) {
            source.first_frame_event_last_epoch = Some(serial);
            source.pending_first_frame_event = None;
        } else {
            source.pending_first_frame_event = Some((serial, pts));
        }
    }
    let now_for_clear = source.clock.now_secs();
    let frame_step_active = source.frame_step_active.load(Ordering::Acquire);
    if source.clock.is_seeking()
        && clock::pts_clears_seek_override(pts, now_for_clear)
        && (frame_step_active || !source.clock.is_playing())
    {
        source.clock.set_paused_position(pts);
        source.clock.clear_seek_target_override(serial);
    } else if source.clock.is_pending_frame_step(serial) {
        source.clock.clear_seek_target_override(serial);
    } else if clock::fallback_anchor_allowed(
        pts,
        now_for_clear,
        source.clock.is_seeking(),
        first_of_serial,
        decoder_ahead,
    ) && !frame_step_active
        && !source.clock.is_audio_active()
    {
        source.clock.set_fallback_anchor(pts);
        source.clock.clear_seek_target_override(serial);
    }
    first_present_for_source
}

/// Additional GPU setters for the shared initial/normal visual-command router.
#[cfg(windows)]
trait NativeFrameVisualCommandPresenter:
    NativeFrameRefreshPresenter + NativeDisplayColorCommandPresenter
{
    fn set_overlay_metadata(&mut self, metadata: Option<native_presenter::NativeOverlayMetadata>);
    fn set_overlay_vst3_panel(&mut self, panel: Option<native_presenter::NativeOverlayVst3Panel>);
    fn set_overlay_tile_overlay(
        &mut self,
        overlay: Option<native_presenter::NativeOverlayTileOverlay>,
    );
    fn prepare_initial_visual_layout(&mut self) -> Result<(), String>;
    fn set_video_geometry(
        &mut self,
        num: u32,
        den: u32,
        orientation: display_metadata::VideoOrientation,
    ) -> Result<(), String>;
    fn set_video_compact(&mut self, compact: bool) -> Result<(), String>;
    fn set_overlay_chrome_snapshot(&mut self, snapshot: NativeChromeSnapshot)
    -> Result<(), String>;
    fn set_overlay_seek_strip(
        &mut self,
        strip: Option<native_presenter::NativeOverlaySeekStrip>,
        availability: seek_strip::SeekStripMaterialState,
    ) -> Result<bool, String>;
    fn set_overlay_video_anime4k_state(
        &mut self,
        budget: anime4k_policy::VideoAnime4kBudgetPreset,
        status: native_presenter::NativeVideoAnime4kStatus,
    );
}

#[cfg(windows)]
impl NativeFrameVisualCommandPresenter for native_presenter::NativeRenderCore {
    fn set_overlay_metadata(&mut self, metadata: Option<native_presenter::NativeOverlayMetadata>) {
        native_presenter::NativeRenderCore::set_overlay_metadata(self, metadata);
    }
    fn set_overlay_vst3_panel(&mut self, panel: Option<native_presenter::NativeOverlayVst3Panel>) {
        native_presenter::NativeRenderCore::set_overlay_vst3_panel(self, panel);
    }
    fn set_overlay_tile_overlay(
        &mut self,
        overlay: Option<native_presenter::NativeOverlayTileOverlay>,
    ) {
        native_presenter::NativeRenderCore::set_overlay_tile_overlay(self, overlay);
    }
    fn prepare_initial_visual_layout(&mut self) -> Result<(), String> {
        native_presenter::NativeRenderCore::prepare_initial_visual_layout(self)
    }
    fn set_video_geometry(
        &mut self,
        num: u32,
        den: u32,
        orientation: display_metadata::VideoOrientation,
    ) -> Result<(), String> {
        native_presenter::NativeRenderCore::set_video_geometry(self, num, den, orientation)
    }
    fn set_video_compact(&mut self, compact: bool) -> Result<(), String> {
        native_presenter::NativeRenderCore::set_video_compact(self, compact)
    }
    fn set_overlay_chrome_snapshot(
        &mut self,
        snapshot: NativeChromeSnapshot,
    ) -> Result<(), String> {
        native_presenter::NativeRenderCore::set_overlay_chrome_snapshot(self, snapshot)
    }
    fn set_overlay_seek_strip(
        &mut self,
        strip: Option<native_presenter::NativeOverlaySeekStrip>,
        availability: seek_strip::SeekStripMaterialState,
    ) -> Result<bool, String> {
        native_presenter::NativeRenderCore::set_overlay_seek_strip(self, strip, availability)
    }
    fn set_overlay_video_anime4k_state(
        &mut self,
        budget: anime4k_policy::VideoAnime4kBudgetPreset,
        status: native_presenter::NativeVideoAnime4kStatus,
    ) {
        native_presenter::NativeRenderCore::set_overlay_video_anime4k_state(self, budget, status);
    }
}

/// Borrow the existing reconstruction snapshots; do not create another owner.
#[cfg(windows)]
struct NativeFrameVisualCommandState<'a> {
    grade: &'a mut crate::creative_lut::VideoGradeSnapshot,
    pose: &'a mut Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
    zoom: &'a mut Option<zoom_view::VideoZoomState>,
    display_mirror: &'a mut bool,
    canvas: &'a mut [u8; 3],
    display_color: &'a mut Option<NativeDisplayColorSnapshot>,
    geometry: &'a mut Option<(u32, u32, display_metadata::VideoOrientation)>,
    chrome: &'a mut NativeChromePolicy,
    compact: &'a mut Option<bool>,
    anime4k_status: &'a mut native_presenter::NativeVideoAnime4kStatus,
    strip: &'a mut Option<native_presenter::NativeOverlaySeekStrip>,
    strip_availability: &'a mut seek_strip::SeekStripMaterialState,
    scale_due: &'a mut bool,
}

// Prime may only apply renderer-local state. Display color can wake the App on
// failure; scale commits notify it, and Anime4K budget/status accompanies scale
// requests. Leave all three in order for the published render loop.
#[cfg(windows)]
fn native_initial_frame_visual_command(command: &NativeVideoOutputCommand) -> bool {
    matches!(
        command,
        NativeVideoOutputCommand::SetVideoGrade { .. }
            | NativeVideoOutputCommand::SetPanoramaPose { .. }
            | NativeVideoOutputCommand::SetVideoZoomState { .. }
            | NativeVideoOutputCommand::SetVideoDisplayMirror { .. }
            | NativeVideoOutputCommand::SetVideoSourceRotation { .. }
            | NativeVideoOutputCommand::SetVideoCanvasColor { .. }
            | NativeVideoOutputCommand::SetChromeSnapshot { .. }
            | NativeVideoOutputCommand::SetVideoCompact { .. }
            | NativeVideoOutputCommand::SetVideoGeometry { .. }
            | NativeVideoOutputCommand::SetMetadata { .. }
            | NativeVideoOutputCommand::SetVst3Panel { .. }
            | NativeVideoOutputCommand::SetTileOverlay { .. }
            | NativeVideoOutputCommand::SetSeekStrip { .. }
    )
}

/// Stop at the first ordered command, including on later prime attempts.
/// Nonvisual latest values keep their original order for the normal loop.
#[cfg(windows)]
fn take_native_initial_visual_commands(
    receiver: &NativeCommandReceiver,
    pending: &mut std::collections::VecDeque<NativeVideoOutputCommand>,
) -> Vec<NativeVideoOutputCommand> {
    if pending
        .iter()
        .any(|command| native_command_latest_slot(command).is_none())
    {
        return Vec::new();
    }
    let mut commands = receiver.drain().into_iter();
    let mut visual = Vec::new();
    while let Some(command) = commands.next() {
        if native_command_latest_slot(&command).is_none() {
            pending.push_back(command);
            pending.extend(commands);
            break;
        }
        if native_initial_frame_visual_command(&command) {
            visual.push(command);
        } else {
            pending.push_back(command);
        }
    }
    visual
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn handle_native_frame_visual_state_command(
    command: NativeVideoOutputCommand,
    presenter: &mut impl NativeFrameVisualCommandPresenter,
    source: &mut PresenterSourceState,
    frame_output: &mut NativeFrameOutputContext,
    sync_interval: u32,
    state: &mut NativeFrameVisualCommandState<'_>,
    display_color_failure: &Mutex<Option<String>>,
    ui_event_tx: &NativeOutputEventSender,
) {
    match command {
        command @ (NativeVideoOutputCommand::SetVideoGrade { .. }
        | NativeVideoOutputCommand::SetPanoramaPose { .. }
        | NativeVideoOutputCommand::SetVideoZoomState { .. }
        | NativeVideoOutputCommand::SetVideoDisplayMirror { .. }
        | NativeVideoOutputCommand::SetVideoSourceRotation { .. }
        | NativeVideoOutputCommand::SetVideoCanvasColor { .. }) => {
            frame_refresh::handle_native_frame_visual_command(
                command,
                presenter,
                source,
                frame_output,
                sync_interval,
                state.grade,
                state.pose,
                state.zoom,
                state.display_mirror,
                state.canvas,
                state.scale_due,
            );
        }
        command @ NativeVideoOutputCommand::SetDisplayColorTransform { .. } => {
            match handle_native_display_color_command(
                command,
                state.display_color,
                presenter,
                frame_output,
                sync_interval,
            ) {
                Ok(handled) => debug_assert!(handled),
                Err(error) => {
                    crate::logger::log(format!(
                        "[native-video] display color update failed: {error}"
                    ));
                    publish_native_display_color_failure(display_color_failure, error);
                    ui_event_tx.wake_ui();
                }
            }
        }
        NativeVideoOutputCommand::SetAnime4kState { budget, status } => {
            *state.anime4k_status = status.clone();
            presenter.set_overlay_video_anime4k_state(budget, status);
        }
        NativeVideoOutputCommand::RequestVideoScaleSettings {
            identity,
            filter,
            smoothing_percent,
            anime4k_variant,
            origin,
        } => {
            let request = VideoScaleSettingsRequest {
                identity,
                filter,
                smoothing_percent: crate::settings::sanitize_downscale_smoothing_percent(
                    smoothing_percent,
                ),
                anime4k_variant,
                origin,
            };
            *state.scale_due |= handle_video_scale_request_command(presenter, source, request);
        }
        NativeVideoOutputCommand::SetChromeSnapshot {
            snapshot,
            source_epoch,
        } => {
            if source_epoch != source.source_epoch {
                return;
            }
            *state.chrome = snapshot.policy;
            if let Err(err) = presenter.set_overlay_chrome_snapshot(snapshot) {
                crate::logger::log(format!("[native-video] set chrome transform failed: {err}"));
            } else if source
                .video_scale_state
                .invalidate_preparation_and_keep_desired()
            {
                presenter.discard_prepared_video_scale_settings();
                *state.scale_due = true;
            }
        }
        NativeVideoOutputCommand::SetVideoCompact { compact } => {
            *state.compact = Some(compact);
            if let Err(err) = presenter.set_video_compact(compact) {
                crate::logger::log(format!(
                    "[native-video] set compact transform failed: {err}"
                ));
            } else if source
                .video_scale_state
                .invalidate_preparation_and_keep_desired()
            {
                presenter.discard_prepared_video_scale_settings();
                *state.scale_due = true;
            }
        }
        NativeVideoOutputCommand::SetVideoGeometry {
            num,
            den,
            orientation,
        } => {
            *state.geometry = Some((num, den, orientation));
            if let Err(err) = presenter.set_video_geometry(num, den, orientation) {
                crate::logger::log(format!("[native-video] set display geometry failed: {err}"));
            } else if source
                .video_scale_state
                .invalidate_preparation_and_keep_desired()
            {
                presenter.discard_prepared_video_scale_settings();
                *state.scale_due = true;
            }
        }
        NativeVideoOutputCommand::SetSeekStrip {
            seek_strip,
            material_availability,
        } => {
            *state.strip = seek_strip.clone();
            *state.strip_availability = material_availability;
            match presenter.set_overlay_seek_strip(seek_strip, material_availability) {
                Ok(true) => {
                    if source
                        .video_scale_state
                        .invalidate_preparation_and_keep_desired()
                    {
                        presenter.discard_prepared_video_scale_settings();
                        *state.scale_due = true;
                    }
                }
                Ok(false) => {}
                Err(err) => crate::logger::log(format!(
                    "[native-video] set seek-strip transform failed: {err}"
                )),
            }
        }
        NativeVideoOutputCommand::SetMetadata { metadata } => {
            presenter.set_overlay_metadata(metadata);
        }
        NativeVideoOutputCommand::SetVst3Panel { panel } => {
            presenter.set_overlay_vst3_panel(panel);
        }
        NativeVideoOutputCommand::SetTileOverlay { tile_overlay } => {
            presenter.set_overlay_tile_overlay(tile_overlay);
        }
        _ => unreachable!("only initial-frame visual commands are routed here"),
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn prepare_native_initial_frame_visuals(
    receiver: &NativeCommandReceiver,
    pending: &mut std::collections::VecDeque<NativeVideoOutputCommand>,
    presenter: &mut impl NativeFrameVisualCommandPresenter,
    source: &mut PresenterSourceState,
    frames: &mut NativeFrameOutputContext,
    sync_interval: u32,
    mut state: NativeFrameVisualCommandState<'_>,
    display_color_failure: &Mutex<Option<String>>,
    ui_event_tx: &NativeOutputEventSender,
) -> Result<(), String> {
    let commands = take_native_initial_visual_commands(receiver, pending);
    if !commands.is_empty() {
        let reconcile_layout = commands.iter().any(|command| {
            matches!(
                command,
                NativeVideoOutputCommand::SetMetadata { .. }
                    | NativeVideoOutputCommand::SetVst3Panel { .. }
                    | NativeVideoOutputCommand::SetTileOverlay { .. }
                    | NativeVideoOutputCommand::SetSeekStrip { .. }
            )
        });
        for command in commands {
            handle_native_frame_visual_state_command(
                command,
                presenter,
                source,
                frames,
                sync_interval,
                &mut state,
                display_color_failure,
                ui_event_tx,
            );
        }
        if reconcile_layout {
            presenter.prepare_initial_visual_layout()?;
        }
    }
    Ok(())
}

/// Submit using the config's active scale selection. Desired scale requests
/// belong to the published loop: applying them here could notify the App even
/// when this prime's publication receipt is later cancelled or superseded.
#[cfg(windows)]
fn submit_native_initial_frame(
    presenter: &mut impl NativeFrameRefreshPresenter,
    frame: &VideoFrame,
    sync_interval: u32,
) -> Result<(native_presenter::NativePresentOutcome, Option<u64>), String> {
    let outcome = presenter.present(frame, sync_interval)?;
    Ok((outcome, presenter.copy_fence_completed_value()))
}

/// GPU/UI sinks used by the shared publication procedure. Tests substitute
/// these destinations; source statistics, clock, engine and timeline stay real.
#[cfg(windows)]
trait NativePresentPublicationSink {
    fn push_overlay_perf_sample(
        &mut self,
        sample: native_presenter::NativeOverlayPerfSample,
        snapshot: native_presenter::NativeOverlayPerfSnapshot,
    );
    fn first_present_probe(&mut self, pts: f64, serial: u64, elapsed_ms: f64);
}

#[cfg(windows)]
impl NativePresentPublicationSink for native_presenter::NativeRenderCore {
    fn push_overlay_perf_sample(
        &mut self,
        sample: native_presenter::NativeOverlayPerfSample,
        snapshot: native_presenter::NativeOverlayPerfSnapshot,
    ) {
        native_presenter::NativeRenderCore::push_overlay_perf_sample(self, sample, snapshot);
    }

    fn first_present_probe(&mut self, pts: f64, serial: u64, elapsed_ms: f64) {
        crate::logger::log(format!(
            "[native-video] first present probe: pts={:.3} serial={} elapsed_ms={:.1}",
            pts, serial, elapsed_ms
        ));
    }
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct NativeFramePublicationIdentity {
    source_epoch: u64,
    seek_serial: u64,
}

#[cfg(windows)]
fn native_frame_publication_is_current(
    identity: NativeFramePublicationIdentity,
    requested_source_epoch: &AtomicU64,
    clock: &AvClock,
) -> bool {
    identity.source_epoch == requested_source_epoch.load(Ordering::Acquire)
        && identity.seek_serial == clock.current_seek_serial()
}

/// A successful submission awaiting its transport-facing publication. The
/// frame/fence owner is already in NativeFrameOutputContext. Initial open
/// consumes this receipt after Published; normal playback consumes it at once.
#[cfg(windows)]
struct NativePresentCompletion {
    identity: NativeFramePublicationIdentity,
    outcome: native_presenter::NativePresentOutcome,
    started: std::time::Instant,
    total_ms: f64,
    late_drop_delta: u32,
    decoder_ahead: bool,
}

#[cfg(windows)]
impl NativePresentCompletion {
    fn new(
        outcome: native_presenter::NativePresentOutcome,
        started: std::time::Instant,
        late_drop_delta: u32,
        decoder_ahead: bool,
        source_epoch: u64,
        seek_serial: u64,
    ) -> Self {
        Self {
            identity: NativeFramePublicationIdentity {
                source_epoch,
                seek_serial,
            },
            outcome,
            started,
            total_ms: started.elapsed().as_secs_f64() * 1000.0,
            late_drop_delta,
            decoder_ahead,
        }
    }

    /// Consume the successful GPU submission exactly once. An initial hidden
    /// prime retains this receipt until Published; dropping it on cancel/error
    /// never publishes readiness or advances the transport clock.
    #[allow(clippy::too_many_arguments)]
    fn publish(
        self,
        frame: &VideoFrame,
        source: &mut PresenterSourceState,
        presenter: &mut impl NativePresentPublicationSink,
        startup_timeline: &mut native_startup_timeline::NativeStartupTimeline,
        requested_source_epoch: &AtomicU64,
        first_presented_out: &AtomicBool,
        pending_navigation_preview_clear_at: &mut Option<std::time::Instant>,
        first_present_probe_logged: &mut bool,
        last_summary_log: &mut std::time::Instant,
        last_present_log: &mut std::time::Instant,
        run_started: std::time::Instant,
        trace_every_present: bool,
        sync_interval: u32,
        retire_len: usize,
    ) {
        use std::time::{Duration, Instant};

        let Self {
            identity,
            outcome,
            started: present_t0,
            total_ms,
            late_drop_delta,
            decoder_ahead,
        } = self;
        // A completed hidden submission may have been superseded while the
        // pump showed/published the window. No readiness, clock or diagnostic
        // publication may escape for that older source/seek.
        if !native_frame_publication_is_current(identity, requested_source_epoch, &source.clock) {
            return;
        }
        let pts = frame.pts_secs;
        let serial = frame.seek_serial;
        startup_timeline.presented(&outcome);
        let late_ms = ((source.clock.now_secs() - pts) * 1000.0).max(0.0);
        let source_delta_ms = source
            .last_present_source_pts
            .map(|last| (pts - last) * 1000.0)
            .unwrap_or(0.0);
        let interval_ms = source
            .last_present_wall
            .map(|last| present_t0.saturating_duration_since(last).as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        source.last_present_wall = Some(present_t0);
        source.last_present_source_pts = Some(pts);
        // ── A/V drift instrumentation ──
        // 2 つのメトリクスを書く:
        //   (1) av_drift_ms = video_pts − master_clock (= video pacing health。
        //       通常 ≈ 0、video frame が clock に追従できていれば値は小さい)
        //   (2) av_offset_ms = video_pts − audio_audible_pts (= **ユーザー体感の
        //       音映像差**。Norm clear で audio が clock から乖離すると、こちらだけ
        //       数秒級に飛ぶ。今回の調査で発見した経路を直接値で見るため)
        // late_ms は max(0,...) で正方向に clamp 済みなので drift とは別物。
        let now_for_drift = source.clock.now_secs();
        let av_drift_ms = ((pts - now_for_drift) * 1000.0) as f32;
        source
            .audio_diagnostics
            .av_drift_ms_bits
            .store((av_drift_ms as f64).to_bits(), Ordering::Release);

        // av_offset_ms: audio inactive (動画 only / 音声起動失敗) または
        // seek / buffer clear 直後の offset 未確定時は None。
        let av_offset_ms_opt = source
            .audio_diagnostics
            .load_audio_audible_pts()
            .map(|aud| ((pts - aud) * 1000.0) as f32);
        source.audio_diagnostics.av_offset_ms_bits.store(
            match av_offset_ms_opt {
                Some(v) => (v as f64).to_bits(),
                None => f64::NAN.to_bits(),
            },
            Ordering::Release,
        );
        let audio_lead_ms = source.audio_diagnostics.load_audio_lead_ms();
        let audio_active = source.clock.is_audio_active();

        if crate::perf::is_enabled() {
            let log_now = Instant::now();
            // 「big」判定は av_offset (= 体感ズレ) を主とする。audio inactive
            // なら旧 av_drift_ms にフォールバックするが、seek / buffer clear
            // 直後の offset 未確定中は edge 判定を出さない。
            let cur_big_value = match av_offset_ms_opt {
                Some(v) => v.abs(),
                None if !audio_active => av_drift_ms.abs(),
                None => 0.0,
            };
            let big = cur_big_value > 30.0;
            let big_edge = big && !source.last_av_drift_was_big;
            source.last_av_drift_was_big = big;
            let regular =
                log_now.duration_since(source.last_drift_log_at) >= Duration::from_secs(1);
            let big_emit_ok = big_edge
                && log_now.duration_since(source.last_big_drift_emit_at)
                    >= Duration::from_millis(100);
            if regular || big_emit_ok {
                let av_offset_for_log = av_offset_ms_opt
                    .map(|v| serde_json::Value::from(v as f64))
                    .unwrap_or(serde_json::Value::Null);
                crate::perf::event(
                    "video",
                    "av_drift",
                    None,
                    0,
                    &[
                        ("video_pts", serde_json::Value::from(pts)),
                        ("now_secs", serde_json::Value::from(now_for_drift)),
                        ("drift_ms", serde_json::Value::from(av_drift_ms as f64)),
                        ("av_offset_ms", av_offset_for_log),
                        (
                            "audio_lead_ms",
                            serde_json::Value::from(audio_lead_ms as f64),
                        ),
                        ("audio_active", serde_json::Value::from(audio_active)),
                        ("big_edge", serde_json::Value::from(big_edge)),
                    ],
                );
                if regular {
                    source.last_drift_log_at = log_now;
                }
                if big_emit_ok {
                    source.last_big_drift_emit_at = log_now;
                }
            }
        }
        let underrun_active = source.audio_diagnostics.load_underrun_active();

        source
            .present_stats
            .record_present(&outcome, late_ms, total_ms, interval_ms);
        let diag_view = crate::video::audio_diagnostics::OverlayDiagnostics {
            av_drift_ms,
            av_offset_ms: av_offset_ms_opt,
            audio_active,
            audio_lead_ms,
            audio_underrun_active: underrun_active,
        };
        presenter.push_overlay_perf_sample(
            crate::video::native_presenter::NativeOverlayPerfSample {
                arrival: present_t0,
                interval_ms: interval_ms as f32,
                total_ms: total_ms as f32,
                copy_ms: outcome.copy_ms as f32,
                present_waitable_ms: outcome.present_waitable_ms as f32,
                present_call_ms: outcome.present_call_ms as f32,
                late_ms: late_ms as f32,
                late_drop_delta,
                source_delta_ms: source_delta_ms as f32,
                playback_speed: source.clock.playback_speed() as f32,
                av_drift_ms,
                av_offset_ms: av_offset_ms_opt.unwrap_or(f32::NAN),
                audio_active,
                audio_lead_ms,
                audio_underrun_active: underrun_active,
            },
            source
                .present_stats
                .overlay_snapshot(run_started.elapsed(), diag_view),
        );
        if last_summary_log.elapsed() >= Duration::from_secs(1) {
            source.present_stats.emit_summary(run_started.elapsed());
            *last_summary_log = Instant::now();
        }
        let first_present_for_source =
            publish_native_frame_readiness(source, serial, pts, decoder_ahead, first_presented_out);
        // Keep the deferred-navigation preview covering the old source until
        // the first frame from the new source has actually reached the
        // presenter and has had a short compositor window to latch.
        // Clearing it at SwitchSource time or immediately after Present can
        // expose the previous source for one compositor pass.
        if first_present_for_source {
            *pending_navigation_preview_clear_at =
                Some(Instant::now() + NAVIGATION_PREVIEW_CLEAR_DELAY);
        }
        if !*first_present_probe_logged {
            *first_present_probe_logged = true;
            presenter.first_present_probe(
                pts,
                serial,
                present_t0.duration_since(run_started).as_secs_f64() * 1000.0,
            );
        }
        if crate::perf::is_enabled() {
            // geometry 変更 (= swap chain 差し替え) の present は毎回出す。
            // 左上ずれ / 別フレーム混入はこのタイミングで起きるため、推測でなく
            // ログで切り分けられるようにする (Codex 助言)。
            if trace_every_present
                || outcome.geometry_changed
                || total_ms > 4.0
                || last_present_log.elapsed() > Duration::from_secs(1)
            {
                *last_present_log = Instant::now();
                crate::perf::event(
                    "native_presenter",
                    "fullscreen_present",
                    None,
                    0,
                    &[
                        ("pts", serde_json::Value::from(pts)),
                        ("clock_now", serde_json::Value::from(now_for_drift)),
                        (
                            "audio_audible_pts",
                            serde_json::json!(source.audio_diagnostics.load_audio_audible_pts()),
                        ),
                        (
                            "playing",
                            serde_json::Value::from(source.clock.is_playing()),
                        ),
                        (
                            "source_epoch",
                            serde_json::Value::from(source.source_epoch as i64),
                        ),
                        ("seek_serial", serde_json::Value::from(serial as i64)),
                        ("frame_width", serde_json::Value::from(frame.width as i64)),
                        ("frame_height", serde_json::Value::from(frame.height as i64)),
                        (
                            "surface_width",
                            serde_json::Value::from(outcome.surface_width as i64),
                        ),
                        (
                            "surface_height",
                            serde_json::Value::from(outcome.surface_height as i64),
                        ),
                        (
                            "shared_texture_gen",
                            serde_json::Value::from(outcome.shared_texture_gen),
                        ),
                        ("fence_value", serde_json::Value::from(outcome.fence_value)),
                        (
                            "geometry_changed",
                            serde_json::Value::from(outcome.geometry_changed),
                        ),
                        (
                            "surface_swapped",
                            serde_json::Value::from(outcome.surface_swapped),
                        ),
                        (
                            "commit_sync_ms",
                            serde_json::Value::from(outcome.commit_sync_ms),
                        ),
                        (
                            "retire_queue_len",
                            serde_json::Value::from(retire_len as i64),
                        ),
                        (
                            "queue_len",
                            serde_json::Value::from(source.queue.len() as i64),
                        ),
                        ("path", serde_json::Value::from(outcome.path)),
                        (
                            "shared_handle",
                            serde_json::Value::from(outcome.shared_handle),
                        ),
                        (
                            "shared_cache_hit",
                            serde_json::Value::from(outcome.shared_cache_hit),
                        ),
                        ("wait_ms", serde_json::Value::from(outcome.wait_ms)),
                        (
                            "fence_wait_ms",
                            serde_json::Value::from(outcome.fence_wait_ms),
                        ),
                        (
                            "open_shared_ms",
                            serde_json::Value::from(outcome.open_shared_ms),
                        ),
                        (
                            "keyed_mutex_ms",
                            serde_json::Value::from(outcome.keyed_mutex_ms),
                        ),
                        (
                            "keyed_mutex_cast_ms",
                            serde_json::Value::from(outcome.keyed_mutex_cast_ms),
                        ),
                        (
                            "keyed_mutex_acquire_ms",
                            serde_json::Value::from(outcome.keyed_mutex_acquire_ms),
                        ),
                        (
                            "copy_call_ms",
                            serde_json::Value::from(outcome.copy_call_ms),
                        ),
                        ("copy_ms", serde_json::Value::from(outcome.copy_ms)),
                        (
                            "present_waitable_ms",
                            serde_json::Value::from(outcome.present_waitable_ms),
                        ),
                        (
                            "present_call_ms",
                            serde_json::Value::from(outcome.present_call_ms),
                        ),
                        ("present_ms", serde_json::Value::from(outcome.present_ms)),
                        (
                            "sync_interval",
                            serde_json::Value::from(sync_interval as i64),
                        ),
                        ("total_ms", serde_json::Value::from(total_ms)),
                        ("source_delta_ms", serde_json::Value::from(source_delta_ms)),
                    ],
                );
            }
        }
    }
}

#[cfg(windows)]
fn native_initial_video_ended(source: &PresenterSourceState, disconnected: bool) -> bool {
    (source
        .clock
        .video_decoded_eos(source.clock.current_seek_serial())
        || source.clock.decode_failed()
        || disconnected)
        && source.queue.is_empty()
        && source.video_rx.is_empty()
}

#[cfg(windows)]
fn discard_failed_native_present(frame: VideoFrame, error: &str) {
    crate::logger::log(format!("[native-video] present failed: {error}"));
    native_reset_unpresented_frame(frame);
}

#[cfg(windows)]
#[derive(Debug, PartialEq, Eq)]
enum NativeOutputExit {
    Stopped,
    Failed(String),
}

#[cfg(windows)]
impl From<String> for NativeOutputExit {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

/// The single output-exit classification for every pump termination boundary.
#[cfg(windows)]
impl From<native_window_pump::PumpBoundaryError> for NativeOutputExit {
    fn from(error: native_window_pump::PumpBoundaryError) -> Self {
        match error {
            native_window_pump::PumpBoundaryError::PumpTerminated => Self::Stopped,
            native_window_pump::PumpBoundaryError::ControlQueueFull => {
                Self::Failed("native window pump control queue unavailable".to_string())
            }
        }
    }
}

#[cfg(windows)]
type NativeLifecycleReceive =
    Result<native_window_pump::PumpLifecycleEvent, crossbeam_channel::RecvTimeoutError>;

#[cfg(windows)]
fn check_native_output_cancel(cancel: &AtomicBool) -> Result<(), NativeOutputExit> {
    if cancel.load(Ordering::Acquire) {
        Err(NativeOutputExit::Stopped)
    } else {
        Ok(())
    }
}

#[cfg(all(test, windows))]
mod native_output_cancel_tests;

/// Used by every wait and the loop drain. No error text participates in classification.
#[cfg(windows)]
fn receive_native_output_lifecycle(
    cancel: &AtomicBool,
    recv: impl FnOnce() -> NativeLifecycleReceive,
) -> Result<Option<native_window_pump::PumpLifecycleEvent>, NativeOutputExit> {
    check_native_output_cancel(cancel)?;
    let received = recv();
    check_native_output_cancel(cancel)?;
    match received {
        Ok(native_window_pump::PumpLifecycleEvent::Shutdown)
        | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
            Err(native_window_pump::PumpBoundaryError::PumpTerminated.into())
        }
        Ok(native_window_pump::PumpLifecycleEvent::Fault { request, message }) => {
            Err(format!("window request {request} failed: {message}").into())
        }
        Ok(event) => Ok(Some(event)),
        Err(crossbeam_channel::RecvTimeoutError::Timeout) => Ok(None),
    }
}

/// Only normal stops enter the original loop tail. Failed keeps its old Drop path.
#[cfg(windows)]
fn finish_native_output_loop(
    result: Result<(), NativeOutputExit>,
    cleanup: impl FnOnce(),
) -> Result<(), NativeOutputExit> {
    match result {
        Ok(()) | Err(NativeOutputExit::Stopped) => {
            cleanup();
            Ok(())
        }
        Err(error @ NativeOutputExit::Failed(_)) => Err(error),
    }
}

#[cfg(windows)]
fn finish_native_render_thread(
    result: std::thread::Result<Result<(), NativeOutputExit>>,
    report_fault: impl FnOnce(String),
) {
    let error = match result {
        Ok(Ok(())) | Ok(Err(NativeOutputExit::Stopped)) => return,
        Ok(Err(NativeOutputExit::Failed(error))) => error,
        Err(payload) => format!(
            "native video render thread panicked: {}",
            native_video_panic_detail(payload.as_ref())
        ),
    };
    report_fault(error);
}

/// Initial boundaries share this cleanup, including a unit owner before core creation.
/// On early exit the core is detached while the caller owns all copy leases.
/// Explicit cancellation shuts down normally; existing pump errors stay errors.
#[cfg(windows)]
fn finish_native_initial_startup<P, T>(
    presenter: P,
    result: Result<T, NativeOutputExit>,
    shutdown: impl FnOnce(),
    detach: impl FnOnce(P),
) -> Result<Option<(P, T)>, NativeOutputExit> {
    match result {
        Ok(value) => Ok(Some((presenter, value))),
        Err(NativeOutputExit::Stopped) => {
            shutdown();
            detach(presenter);
            Ok(None)
        }
        Err(error @ NativeOutputExit::Failed(_)) => {
            detach(presenter);
            Err(error)
        }
    }
}

/// Initial open defers ordered commands and input until publication. The
/// prepare/submit boundary is injected for CPU-only ownership/readiness tests.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn prime_initial_native_frame(
    source: &mut PresenterSourceState,
    frame_output: &mut NativeFrameOutputContext,
    startup_timeline: &mut native_startup_timeline::NativeStartupTimeline,
    cancel: &AtomicBool,
    audio_only: bool,
    initial_visibility: NativeVideoInitialVisibility,
    run_started: std::time::Instant,
    mut submit: impl FnMut(
        &mut PresenterSourceState,
        &mut NativeFrameOutputContext,
        &VideoFrame,
    ) -> Result<(native_presenter::NativePresentOutcome, Option<u64>), String>,
) -> Result<Option<NativePresentCompletion>, NativeOutputExit> {
    use native_startup_timeline::StartupMilestone;
    use std::time::{Duration, Instant};

    loop {
        check_native_output_cancel(cancel)?;
        if native_initial_publish_decision(
            false,
            audio_only,
            initial_visibility,
            false,
            run_started.elapsed(),
        ) != NativeInitialPublishDecision::Wait
        {
            return Ok(None);
        }
        sync_native_source_seek_serial(source);
        let disconnected = receive_native_visible_frames(source, startup_timeline);
        let waiting_for_first_frame =
            source.first_frame_event_last_epoch != Some(source.last_seen_serial);
        let (frame, late_drop_delta, _) =
            select_native_frame_candidate(source, false, waiting_for_first_frame, startup_timeline);
        let decoder_ahead = native_decoder_is_ahead(source);
        let completion = if let Some(frame) = frame {
            startup_timeline.mark(StartupMilestone::FirstPresentCall);
            let started = Instant::now();
            match submit(source, frame_output, &frame) {
                Ok((outcome, completed_fence)) => {
                    let completion = NativePresentCompletion::new(
                        outcome,
                        started,
                        late_drop_delta,
                        decoder_ahead,
                        source.source_epoch,
                        frame.seek_serial,
                    );
                    frame_output.commit_presented(frame, completion.outcome.copy_fence_value);
                    frame_output.retire_completed(completed_fence);
                    Some(completion)
                }
                Err(error) => {
                    discard_failed_native_present(frame, &error);
                    None
                }
            }
        } else {
            None
        };
        check_native_output_cancel(cancel)?;
        // Decoded EOS is published after the final enqueue. A disconnected
        // channel also covers decoder errors already visible to this consumer.
        let video_ended = native_initial_video_ended(source, disconnected);
        if native_initial_publish_decision(
            completion.is_some(),
            audio_only,
            initial_visibility,
            video_ended,
            run_started.elapsed(),
        ) != NativeInitialPublishDecision::Wait
        {
            return Ok(completion);
        }
        std::thread::sleep(
            Duration::from_millis(10)
                .min(NATIVE_INITIAL_PRIME_LIMIT.saturating_sub(run_started.elapsed())),
        );
    }
}

/// Build the replacement core's actual config from its current source. Window creation
/// and DComp initialization stay outside this boundary.
#[cfg(windows)]
fn recreated_native_render_config(
    config: &NativeVideoOutputConfig,
    source: &PresenterSourceState,
    attach: &NativeWindowAttach,
    chrome: NativeChromeState,
    health: &Arc<native_window_health::NativeWindowHealth>,
) -> native_presenter::NativeRenderConfig {
    native_presenter::NativeRenderConfig {
        targets: attach.targets,
        width: attach.width,
        height: attach.height,
        os_pixels_per_point: attach.pixels_per_point,
        initial_observation: attach.observation,
        editor_ui_snapshot: config.editor_ui_snapshot.clone(),
        test_overlay: std::env::var_os("MIV_NATIVE_VIDEO_TEST_OVERLAY").is_some(),
        egui_overlay: native_video_env_flag_enabled("MIV_NATIVE_VIDEO_EGUI_OVERLAY", true),
        cursor_hide_delay_secs: config.cursor_hide_delay_secs,
        ui_scale: config.ui_scale,
        text_contrast: config.text_contrast,
        ui_font: config.ui_font.clone(),
        window_epoch: chrome.generation,
        chrome,
        video_canvas_color: config.video_canvas_color,
        user_rotation: source.user_rotation,
        display_color_transform: config.display_color_transform.clone(),
        scale_filter: config.scale_filter,
        downscale_smoothing_percent: config.downscale_smoothing_percent,
        anime4k_variant: config.anime4k_variant,
        anime4k_budget: config.anime4k_budget,
        anime4k_status: native_presenter::NativeVideoAnime4kStatus::Waiting,
        health: Arc::clone(health),
    }
}

// A reused output must discard transient display state before the new player is installed.
fn reset_ab_repeat_on_source_switch(current: &mut Option<AbRepeatState>) -> AbRepeatState {
    *current = Some(AbRepeatState::Off);
    AbRepeatState::Off
}

#[cfg(test)]
mod ab_repeat_source_switch_tests {
    use super::*;
    #[test]
    fn source_switch_discards_pending_and_active_ab_display() {
        for old in [
            AbRepeatState::APending { a: 2.0 },
            AbRepeatState::Active { a: 2.0, b: 8.0 },
        ] {
            let mut current = Some(old);
            assert_ne!(current, Some(AbRepeatState::Off));
            let display = reset_ab_repeat_on_source_switch(&mut current);
            assert_eq!(display, AbRepeatState::Off);
            assert_eq!(current, Some(AbRepeatState::Off));
        }
        let source = include_str!("mod.rs");
        let arm = source
            .split("NativeVideoOutputCommand::SwitchSource { payload } => {")
            .last()
            .unwrap()
            .split_once("NativeVideoOutputCommand::SetZOrderRecoveryPermit")
            .expect("the next command must bound the SwitchSource arm")
            .0;
        assert!(arm.contains("reset_ab_repeat_on_source_switch(&mut cur_ab_repeat)"));
        assert!(arm.contains("presenter.set_overlay_ab_repeat(ab_repeat)"));
    }
}

#[cfg(windows)]
fn run_native_video_output(
    video_rx: crossbeam_channel::Receiver<VideoFrame>,
    clock: Arc<AvClock>,
    user_seek_coalesce: Arc<Mutex<UserSeekCoalesceState>>,
    engine_event_tx: EngineEventSender,
    displayed_frame_seq: Arc<AtomicU64>,
    last_displayed_pts_bits: Arc<AtomicU64>,
    frame_step_active: Arc<AtomicBool>,
    duration_secs_bits: Arc<AtomicU64>,
    config: NativeVideoOutputConfig,
    command_rx: NativeCommandReceiver,
    ui_event_tx: NativeOutputEventSender,
    display_color_failure: Arc<Mutex<Option<String>>>,
    cancel: Arc<AtomicBool>,
    first_presented_out: Arc<AtomicBool>,
    perf_overlay_visible: Arc<AtomicBool>,
    presenter_visibility: NativePresenterVisibility,
    dynamic: Arc<crate::video::decoder::VideoDynamicState>,
    audio_diagnostics: Arc<crate::video::audio_diagnostics::AudioDiagnostics>,
    window_pump: &native_window_pump::NativeWindowPumpRenderClient,
    health: Arc<native_window_health::NativeWindowHealth>,
    #[cfg(feature = "test-script")] ui_smoke_output_id: native_ui_smoke::NativeUiSmokeOutputId,
    requested_source_epoch: Arc<AtomicU64>,
) -> Result<(), NativeOutputExit> {
    use std::time::{Duration, Instant};

    let _com = NativeComApartment::init()?;
    let width = (config.rect.right - config.rect.left).max(1) as u32;
    let height = (config.rect.bottom - config.rect.top).max(1) as u32;
    let mut cur_generation: u64 = 1;
    let mut next_window_epoch = cur_generation;
    let mut cur_window_request: u64 = 1;
    let initial_attach = (|| -> Result<_, NativeOutputExit> {
        check_native_output_cancel(&cancel)?;
        window_pump.open(native_window_pump::PumpPlacementRequest {
            request: cur_window_request,
            epoch: cur_generation,
            placement: config.placement,
            owner_hwnd: config.owner_hwnd,
            rect: config.rect,
            activate_on_show: config.activate_on_show,
            initially_visible: config.initial_visibility.is_visible(),
        })?;
        let egui_overlay = native_video_env_flag_enabled("MIV_NATIVE_VIDEO_EGUI_OVERLAY", true);
        let preparation = native_presenter::NativeRenderPreparation::new(egui_overlay)?;
        check_native_output_cancel(&cancel)?;
        let attach_started = Instant::now();
        let initial_attach = wait_for_native_window_attach(
            |timeout| window_pump.recv_lifecycle_timeout(timeout),
            cur_window_request,
            cur_generation,
            &cancel,
        )?;
        Ok((egui_overlay, preparation, initial_attach, attach_started))
    })();
    let Some(((), (egui_overlay, preparation, initial_attach, attach_started))) =
        finish_native_initial_startup(
            (),
            initial_attach,
            || window_pump.shutdown(cur_window_request.saturating_add(1)),
            |()| {},
        )?
    else {
        return Ok(());
    };
    let (new_presenter, topology, startup_window_intents) =
        crate::video::native_presenter::NativeRenderCore::new_with_preparation(
            crate::video::native_presenter::NativeRenderConfig {
                targets: initial_attach.targets,
                width: initial_attach.width,
                height: initial_attach.height,
                os_pixels_per_point: initial_attach.pixels_per_point,
                initial_observation: initial_attach.observation,
                editor_ui_snapshot: config.editor_ui_snapshot.clone(),
                test_overlay: std::env::var_os("MIV_NATIVE_VIDEO_TEST_OVERLAY").is_some(),
                egui_overlay,
                cursor_hide_delay_secs: config.cursor_hide_delay_secs,
                ui_scale: config.ui_scale,
                text_contrast: config.text_contrast,
                ui_font: config.ui_font.clone(),
                chrome: NativeChromeState {
                    policy: config.chrome.policy,
                    placement: config.placement,
                    generation: cur_generation,
                    detached: config.chrome.detached.map(|fact| fact.host),
                },
                video_canvas_color: config.video_canvas_color,
                user_rotation: config.user_rotation,
                display_color_transform: config.display_color_transform.clone(),
                scale_filter: config.scale_filter,
                downscale_smoothing_percent: config.downscale_smoothing_percent,
                anime4k_variant: config.anime4k_variant,
                anime4k_budget: config.anime4k_budget,
                anime4k_status: crate::video::native_presenter::NativeVideoAnime4kStatus::Waiting,
                health: Arc::clone(&health),
                window_epoch: cur_generation,
            },
            Some(preparation),
            attach_started.elapsed().as_secs_f64() * 1000.0,
        )?;
    let Some((mut presenter, ())) = finish_native_initial_startup(
        new_presenter,
        check_native_output_cancel(&cancel),
        || {
            first_presented_out.store(false, Ordering::Release);
            window_pump.shutdown(cur_window_request.saturating_add(1));
        },
        |presenter| {
            presenter.detach();
        },
    )?
    else {
        return Ok(());
    };
    crate::logger::log(format!(
        "[native-video] render initialized placement={} rect=({},{} {}x{}) sync_interval={}",
        config.placement.label(),
        config.rect.left,
        config.rect.top,
        width,
        height,
        config.sync_interval
    ));
    // Plan B: viewer presentation 切替 (`SwitchPlacement`) で presenter を作り直す
    // とき、新 presenter に再適用するための現行状態。`config.*` は初期値しか持たない
    // ため、command で更新されうる値はここで追跡する。
    //   - `cur_checked` / `cur_vst3_available` / `cur_text_contrast`: HUD 状態
    //     (`SetChecked` / `SetVst3Available` / `SetTextContrast` は `NativeVideoOutput` 側で
    //     dedup されるため、再構築後の新 presenter には command が来ない可能性がある
    //     → ここから直接再適用する)。
    //   - `cur_video_geometry`: SAR + display matrix。info 到着時に 1 度だけ送られるので、
    //     再構築後は新 presenter へ手動で再適用する必要がある。
    let mut cur_placement = config.placement;
    let mut cur_owner_hwnd = config.owner_hwnd;
    let mut cur_presenter_hwnd = initial_attach.presenter_hwnd;
    let mut cur_checked = config.checked;
    let mut cur_vst3_available = config.vst3_available;
    let mut cur_text_contrast = config.text_contrast;
    let cur_ui_scale = crate::settings::normalize_ui_scale_factor(config.ui_scale);
    let mut cur_hud_dimmed = false;
    let mut cur_video_geometry: Option<(u32, u32, display_metadata::VideoOrientation)> = None;
    // **review #12 対応**: SwitchPlacement で presenter を作り直したとき再適用が
    // 漏れていた現行値。App 側は loop / continuous / compact を「ユーザー操作時のみ
    // push」するため、これらを presenter 側で覚えておかないと SwitchPlacement 後の
    // 新 presenter が default に戻る。
    let mut cur_loop_enabled: Option<bool> = None;
    let mut cur_ab_repeat: Option<AbRepeatState> = None;
    let mut cur_loop_mode: Option<crate::settings::VideoLoopMode> = None;
    let mut cur_continuous_mode: Option<VideoContinuousMode> = None;
    let mut cur_video_compact: Option<bool> = None;
    let mut cur_fallback_file_name = config.fallback_file_name.clone();
    let mut cur_video_grade = config.video_grade.clone();
    let mut cur_transcript_snapshot = crate::transcript_display::TranscriptSnapshot::default();
    let mut cur_ring_picker_overlay = None;
    let mut cur_ring_guide_overlay = None;
    let mut cur_panorama_pose: Option<(
        crate::panorama::PanoPose,
        crate::panorama::PanoUvTransform,
    )> = None;
    let mut cur_video_zoom_state: Option<zoom_view::VideoZoomState> = None;
    let mut cur_video_display_mirror = config.display_mirror;
    let mut cur_video_canvas_color = config.video_canvas_color;
    let mut cur_display_color_transform = config.display_color_transform.clone();
    let mut cur_scale_filter = config.scale_filter;
    // presenter を作り直す経路 (F12 の placement 切替) でも固定状態を持ち越す。
    // open 時の config 値のまま作ると、切替のたびに固定なしの 1 枚が出る。
    let mut cur_chrome_policy = config.chrome.policy;
    let mut cur_downscale_smoothing_percent = config.downscale_smoothing_percent;
    let mut cur_anime4k_variant = config.anime4k_variant;
    let mut cur_anime4k_status = crate::video::native_presenter::NativeVideoAnime4kStatus::Waiting;
    let mut cur_seek_strip: Option<native_presenter::NativeOverlaySeekStrip> = None;
    let mut cur_seek_strip_material_availability = seek_strip::SeekStripMaterialState::default();
    fn sync_hud_regions(
        window_pump: &native_window_pump::NativeWindowPumpRenderClient,
        epoch: u64,
        presenter: &crate::video::native_presenter::NativeRenderCore,
        outcome: &crate::video::native_presenter::NativeOverlayInputOutcome,
    ) {
        window_pump.publish_visual(native_window_pump::NativeWindowVisualUpdate {
            epoch,
            window_intents: outcome.window_intents.clone(),
            hud_regions: Some(outcome.hud_regions.clone()),
            toast_active: presenter.overlay_toast_active(),
            toast_diagnostic: presenter.overlay_toast_diagnostic(),
            fullscreen_overlay_active: presenter.fullscreen_overlay_active(),
            debug_description: presenter.hud_debug_description(&outcome.hud_regions),
        });
    }

    #[cfg(feature = "test-script")]
    fn publish_ui_smoke_inventory(
        publisher: &native_ui_smoke::NativeUiSmokeRenderPublisher,
        presenter: &crate::video::native_presenter::NativeRenderCore,
        source_epoch: u64,
        generation: u64,
        placement: NativeVideoPlacement,
        owner_hwnd: u64,
        presenter_hwnd: u64,
    ) -> Result<Option<u64>, String> {
        let Some(inventory) = presenter.ui_smoke_committed_inventory() else {
            return Ok(None);
        };
        publisher
            .publish(
                source_epoch,
                generation,
                placement,
                owner_hwnd,
                presenter_hwnd,
                presenter.ui_smoke_canvas_geometry(),
                inventory,
            )
            .map(Some)
    }

    let run_started = Instant::now();
    use native_startup_timeline::{NativeStartupTimeline, StartupMilestone, StartupStage};
    let mut startup_timeline = NativeStartupTimeline::new(run_started, !config.audio_only);
    presenter.set_overlay_vst3_available(config.vst3_available);
    startup_timeline.enter(StartupStage::VideoGrade);
    presenter.set_video_grade(cur_video_grade.clone())?;
    startup_timeline.enter(StartupStage::PanoramaPose);
    presenter.set_panorama_pose(cur_panorama_pose, None)?;
    startup_timeline.enter(StartupStage::VideoZoom);
    presenter.set_video_zoom_state(cur_video_zoom_state)?;
    presenter.set_video_display_mirror(cur_video_display_mirror, None)?;
    startup_timeline.enter(StartupStage::OverlaySetup);
    presenter.set_overlay_audio_only(config.audio_only);
    presenter.set_overlay_checked(config.checked);
    presenter.set_overlay_fallback_file_name(cur_fallback_file_name.clone());
    startup_timeline.enter(StartupStage::InitialOverlay);
    if config.initial_tile_overlay {
        presenter.set_overlay_tile_overlay(Some(
            crate::video::native_presenter::NativeOverlayTileOverlay::preparing_with_filename(
                cur_fallback_file_name.clone(),
            ),
        ));
        match presenter.tick_overlay_video_state(
            clock.now_secs(),
            native_marker_selection_position(&clock, &user_seek_coalesce),
            f64::from_bits(duration_secs_bits.load(Ordering::Acquire)),
            clock.is_playing(),
            clock.volume(),
            clock.is_muted(),
            clock.limiter_ceiling_hit_seq(),
            clock.playback_speed(),
            frame_step_active.load(Ordering::Acquire),
            clock.is_seeking(),
            clock.current_seek_serial(),
        ) {
            Ok(outcome) => sync_hud_regions(&window_pump, cur_generation, &presenter, &outcome),
            Err(err) => {
                return Err(
                    format!("[native-video] initial tile overlay render failed: {err}").into(),
                );
            }
        }
    }
    // Prepare the status overlay before the bounded hidden prime. Audio-only,
    // exhausted and slow/broken sources still publish a usable input/HUD path;
    // a successful prime publishes readiness only after the pump shows the HWND.
    if !config.initial_tile_overlay {
        match presenter.tick_overlay_video_state(
            clock.now_secs(),
            native_marker_selection_position(&clock, &user_seek_coalesce),
            f64::from_bits(duration_secs_bits.load(Ordering::Acquire)),
            clock.is_playing(),
            clock.volume(),
            clock.is_muted(),
            clock.limiter_ceiling_hit_seq(),
            clock.playback_speed(),
            frame_step_active.load(Ordering::Acquire),
            clock.is_seeking(),
            clock.current_seek_serial(),
        ) {
            Ok(outcome) => sync_hud_regions(&window_pump, cur_generation, &presenter, &outcome),
            Err(err) => {
                return Err(format!(
                    "[native-video] initial preparing overlay render failed: {err}"
                )
                .into());
            }
        }
    }
    startup_timeline.enter(StartupStage::SourceSetup);
    let mut source = adopt_native_video_source(
        &mut presenter,
        SwitchSourcePayload {
            video_rx,
            clock,
            user_seek_coalesce,
            engine_event_tx,
            displayed_frame_seq,
            last_displayed_pts_bits,
            frame_step_active,
            duration_secs_bits,
            dynamic,
            audio_diagnostics,
            source_epoch: 0,
            user_rotation: config.user_rotation,
            fallback_file_name: cur_fallback_file_name.clone(),
            show_preparing_overlay: config.initial_tile_overlay,
        },
    );
    let mut last_summary_log = Instant::now();
    let mut last_present_log = Instant::now();
    let mut first_present_probe_logged = false;
    let trace_every_present = std::env::var_os("MIV_NATIVE_VIDEO_PRESENT_TRACE").is_some();
    let mut pending_navigation_preview_clear_at: Option<Instant> = None;
    // The current frame and disposal-only retire queue have one output-local
    // owner. `source.queue` remains an unpresented pacing queue and is never a
    // placement/grade fallback.
    let mut frame_output = NativeFrameOutputContext::new();
    let mut deferred_transition_commands = std::collections::VecDeque::new();
    let mut desired_scale_apply_due = false;
    let initial_setup = (|| -> Result<_, NativeOutputExit> {
        startup_timeline.enter(StartupStage::InitialPrime);
        let initial_completion = prime_initial_native_frame(
            &mut source,
            &mut frame_output,
            &mut startup_timeline,
            &cancel,
            config.audio_only,
            config.initial_visibility,
            run_started,
            |source, frame_output, frame| {
                prepare_native_initial_frame_visuals(
                    &command_rx,
                    &mut deferred_transition_commands,
                    &mut presenter,
                    source,
                    frame_output,
                    config.sync_interval,
                    NativeFrameVisualCommandState {
                        grade: &mut cur_video_grade,
                        pose: &mut cur_panorama_pose,
                        zoom: &mut cur_video_zoom_state,
                        display_mirror: &mut cur_video_display_mirror,
                        canvas: &mut cur_video_canvas_color,
                        display_color: &mut cur_display_color_transform,
                        geometry: &mut cur_video_geometry,
                        chrome: &mut cur_chrome_policy,
                        compact: &mut cur_video_compact,
                        anime4k_status: &mut cur_anime4k_status,
                        strip: &mut cur_seek_strip,
                        strip_availability: &mut cur_seek_strip_material_availability,
                        scale_due: &mut desired_scale_apply_due,
                    },
                    &display_color_failure,
                    &ui_event_tx,
                )?;
                submit_native_initial_frame(&mut presenter, frame, config.sync_interval)
            },
        )?;
        check_native_output_cancel(&cancel)?;
        startup_timeline.enter(StartupStage::PumpReady);
        window_pump.target_ready(
            cur_window_request,
            cur_generation,
            topology,
            startup_window_intents,
        )?;
        startup_timeline.enter(StartupStage::PumpCommit);
        window_pump.target_commit(cur_window_request, cur_generation, None)?;
        startup_timeline.enter(StartupStage::WindowPublished);
        wait_for_native_window_published(
            |timeout| window_pump.recv_lifecycle_timeout(timeout),
            cur_window_request,
            cur_generation,
            &cancel,
            Some(&mut startup_timeline),
        )?;
        check_native_output_cancel(&cancel)?;
        if let Some(completion) = initial_completion {
            let frame = frame_output
                .frame()
                .expect("successful initial prime owns its current frame");
            completion.publish(
                frame,
                &mut source,
                &mut presenter,
                &mut startup_timeline,
                &requested_source_epoch,
                &first_presented_out,
                &mut pending_navigation_preview_clear_at,
                &mut first_present_probe_logged,
                &mut last_summary_log,
                &mut last_present_log,
                run_started,
                trace_every_present,
                config.sync_interval,
                frame_output.retire_len(),
            );
        }
        startup_timeline.enter(StartupStage::PumpRetire);
        window_pump.target_retire(cur_window_request, cur_generation, None)?;
        // 音声のみ native シェル (Inc 6 ②-1): 映像 first frame が永久に来ないので、window を
        // publish できた時点で presenter を「表示準備完了」とみなす。これをしないと
        // `native_presenter_pending()` (= `!first_presented`) が永久に true のままになり、
        // UI 側が「準備中」表示で固着する。動画経路 (audio_only=false) には触れない。
        if config.audio_only {
            first_presented_out.store(true, Ordering::Release);
        }

        startup_timeline.enter(StartupStage::SourceSetup);
        #[cfg(feature = "test-script")]
        let ui_smoke_render_publisher = native_ui_smoke::NativeUiSmokeRenderPublisher::new(
            ui_smoke_output_id,
            &requested_source_epoch,
        );
        #[cfg(feature = "test-script")]
        let _ = publish_ui_smoke_inventory(
            &ui_smoke_render_publisher,
            &presenter,
            source.source_epoch,
            cur_generation,
            cur_placement,
            cur_owner_hwnd,
            cur_presenter_hwnd,
        )?;
        #[cfg(feature = "test-script")]
        return Ok(ui_smoke_render_publisher);
        #[cfg(not(feature = "test-script"))]
        Ok(())
    })();
    let Some((mut presenter, initial_setup)) = finish_native_initial_startup(
        presenter,
        initial_setup,
        || {
            first_presented_out.store(false, Ordering::Release);
            window_pump.shutdown(cur_window_request.saturating_add(1));
        },
        |presenter| {
            presenter.detach();
        },
    )?
    else {
        return Ok(());
    };
    #[cfg(feature = "test-script")]
    let ui_smoke_render_publisher = initial_setup;
    #[cfg(not(feature = "test-script"))]
    let () = initial_setup;
    health.record_source_generation(source.source_epoch);
    let mut last_overlay_tick = Instant::now();
    let mut published_overlay_input_routing =
        crate::video::native_presenter::NativeOverlayInputRouting::default();
    let mut last_source_state_probe = Instant::now();
    let mut last_vram_trace = run_started
        .checked_sub(Duration::from_secs(1))
        .unwrap_or(run_started);
    let mut vram_trace_deadlines: Vec<(Instant, &'static str)> = Vec::new();
    // CP6: cursor polling 用 state。HUD topology があるときだけ
    // 機能する。フォールバック経路では `presenter.cursor_polling_tick` が早期 return。
    let mut last_cursor_poll: Option<Instant> = None;
    let mut last_native_mouse_at: Option<Instant> = None;
    let mut pointer_present_synthetic: bool = false;
    let mut window_observation = initial_attach.observation;
    let startup_probe_until = run_started + Duration::from_secs(5);
    let mut last_startup_probe = run_started
        .checked_sub(Duration::from_millis(250))
        .unwrap_or(run_started);
    let mut startup_probe_count = 0_u32;
    let mut native_events = Vec::new();
    let mut native_event_envelopes = Vec::new();
    let mut deferred_pump_lifecycle = std::collections::VecDeque::new();
    let mouse_seek_trace_enabled = crate::mouse_seek_debug::is_enabled();
    // Inc 7 hidden presenter (動画→音声モード): pump が公開する可視状態を consume policy の
    // 唯一の正本にする。source swap はこの output-lifetime state を交換しない。
    let mut hidden_frame_scratch = Vec::with_capacity(MAX_NATIVE_SOURCE_QUEUE.saturating_mul(2));
    startup_timeline.enter(StartupStage::VramTrace);
    emit_native_vram_trace(
        "native_presenter_started",
        "after_presenter_init",
        &source,
        &presenter,
        frame_output.retire_len(),
    );
    let mut anime4k_measurement: Option<crate::video::native_presenter::NativeAnime4kMeasurement> =
        None;
    startup_timeline.enter(StartupStage::AdapterIdentity);
    match presenter.anime4k_adapter_key() {
        Ok(adapter) => send_native_output_event(
            &ui_event_tx,
            source.source_epoch,
            NativeVideoOutputEvent::Anime4kAdapterReady(adapter),
        ),
        Err(error) => {
            crate::logger::log(format!(
                "[native-video] Anime4K adapter identity unavailable: {error}"
            ));
            send_native_output_event(
                &ui_event_tx,
                source.source_epoch,
                NativeVideoOutputEvent::Anime4kMeasurementCompleted(Err(error)),
            );
        }
    }
    let loop_result = (|| -> Result<(), NativeOutputExit> {
        while !cancel.load(Ordering::Acquire) {
            startup_timeline.enter(StartupStage::LoopPrelude);
            startup_timeline.mark(StartupMilestone::FirstLoop);
            if let Some(error) = presenter.take_display_color_failure() {
                publish_native_display_color_failure(&display_color_failure, error);
                ui_event_tx.wake_ui();
            }
            publish_pending_seek_strip_presentation(
                &mut presenter,
                &ui_event_tx,
                source.source_epoch,
                cur_generation,
            );
            let mut measurement_finished = false;
            if let Some(measurement) = anime4k_measurement.as_ref() {
                loop {
                    match measurement.updates.try_recv() {
                        Ok(
                            crate::video::native_presenter::NativeAnime4kMeasurementUpdate::Progress {
                                completed,
                                point,
                            },
                        ) => send_native_output_event(
                            &ui_event_tx,
                            source.source_epoch,
                            NativeVideoOutputEvent::Anime4kMeasurementProgress { completed, point },
                        ),
                        Ok(
                            crate::video::native_presenter::NativeAnime4kMeasurementUpdate::Completed(
                                result,
                            ),
                        ) => {
                            send_native_output_event(
                                &ui_event_tx,
                                source.source_epoch,
                                NativeVideoOutputEvent::Anime4kMeasurementCompleted(result),
                            );
                            measurement_finished = true;
                            break;
                        }
                        Err(crossbeam_channel::TryRecvError::Empty) => break,
                        Err(crossbeam_channel::TryRecvError::Disconnected) => {
                            send_native_output_event(
                                &ui_event_tx,
                                source.source_epoch,
                                NativeVideoOutputEvent::Anime4kMeasurementCompleted(Err(
                                    "Anime4K measurement worker disconnected".to_string(),
                                )),
                            );
                            measurement_finished = true;
                            break;
                        }
                    }
                }
            }
            if measurement_finished {
                anime4k_measurement = None;
            }
            // `FirstFrameReady` is what lets the engine leave Buffering after a seek.
            // The engine event channel can be temporarily full during seek bursts, so
            // retry instead of treating a failed try_send as delivered.
            if let Some((epoch, pts)) = source.pending_first_frame_event {
                let clock_serial = source.clock.current_seek_serial();
                if epoch < clock_serial {
                    source.pending_first_frame_event = None;
                } else if try_send_native_first_frame_ready(&source.engine_event_tx, epoch, pts) {
                    source.first_frame_event_last_epoch = Some(epoch);
                    source.pending_first_frame_event = None;
                }
            }

            if let Some(observation) = window_pump.take_observation()
                && observation.epoch == cur_generation
            {
                window_observation = observation.value;
                presenter.set_window_observation(window_observation);
            }
            loop {
                match receive_native_output_lifecycle(&cancel, || {
                    if let Some(event) = deferred_pump_lifecycle.pop_front() {
                        return Ok(event);
                    }
                    window_pump
                        .try_recv_lifecycle()
                        .map_err(|error| match error {
                            crossbeam_channel::TryRecvError::Empty => {
                                crossbeam_channel::RecvTimeoutError::Timeout
                            }
                            crossbeam_channel::TryRecvError::Disconnected => {
                                crossbeam_channel::RecvTimeoutError::Disconnected
                            }
                        })
                })? {
                    Some(native_window_pump::PumpLifecycleEvent::Detached { epoch })
                        if epoch == cur_generation =>
                    {
                        // Preserve normal termination, sharing the full stop cleanup.
                        return Err(NativeOutputExit::Stopped);
                    }
                    Some(_) => {}
                    None => break,
                }
            }
            let now = Instant::now();
            presenter.diagnostic_boundary(
                now,
                source.source_epoch,
                source.clock.is_playing(),
                presenter_visibility.is_hidden(),
            );
            if crate::perf::is_enabled() {
                if now.duration_since(last_vram_trace) >= Duration::from_secs(1) {
                    emit_native_vram_trace(
                        "snapshot",
                        "native_loop_1hz",
                        &source,
                        &presenter,
                        frame_output.retire_len(),
                    );
                    last_vram_trace = now;
                }
                let mut i = 0usize;
                while i < vram_trace_deadlines.len() {
                    if now >= vram_trace_deadlines[i].0 {
                        let (_, reason) = vram_trace_deadlines.swap_remove(i);
                        emit_native_vram_trace(
                            "deferred",
                            reason,
                            &source,
                            &presenter,
                            frame_output.retire_len(),
                        );
                    } else {
                        i += 1;
                    }
                }
            }
            if pending_navigation_preview_clear_at.is_some_and(|deadline| now >= deadline) {
                pending_navigation_preview_clear_at = None;
                presenter.set_overlay_navigation_preview(None);
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "native_presenter",
                        "navigation_preview_clear",
                        None,
                        0,
                        &[
                            (
                                "source_epoch",
                                serde_json::Value::from(source.source_epoch as i64),
                            ),
                            (
                                "delay_ms",
                                serde_json::Value::from(
                                    NAVIGATION_PREVIEW_CLEAR_DELAY.as_secs_f64() * 1000.0,
                                ),
                            ),
                        ],
                    );
                }
            }
            if now < startup_probe_until
                && now.duration_since(last_startup_probe) >= Duration::from_millis(250)
            {
                last_startup_probe = now;
                startup_probe_count = startup_probe_count.saturating_add(1);
                let first_presented = first_presented_out.load(Ordering::Acquire);
                let displayed_seq = source.displayed_frame_seq.load(Ordering::Acquire);
                let foreground_current_process =
                    window_observation.focus.foreground_is_current_process;
                let source_queue_len = source.queue.len();
                let source_video_rx_len = source.video_rx.len();
                let source_serial = source.clock.current_seek_serial();
                let source_playing = source.clock.is_playing();
                let source_seeking = source.clock.is_seeking();
                crate::logger::log(format!(
                    "[native-video] startup probe #{} elapsed_ms={:.1} first_presented={} displayed_seq={} foreground_current_process={} source_serial={} playing={} seeking={} source_queue_len={} video_rx_len={}",
                    startup_probe_count,
                    now.duration_since(run_started).as_secs_f64() * 1000.0,
                    first_presented,
                    displayed_seq,
                    foreground_current_process,
                    source_serial,
                    source_playing,
                    source_seeking,
                    source_queue_len,
                    source_video_rx_len
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "native_presenter",
                        "startup_probe",
                        None,
                        0,
                        &[
                            ("probe", serde_json::Value::from(startup_probe_count as i64)),
                            (
                                "elapsed_ms",
                                serde_json::Value::from(
                                    now.duration_since(run_started).as_secs_f64() * 1000.0,
                                ),
                            ),
                            ("first_presented", serde_json::Value::from(first_presented)),
                            (
                                "displayed_seq",
                                serde_json::Value::from(displayed_seq as i64),
                            ),
                            (
                                "foreground_current_process",
                                serde_json::Value::from(foreground_current_process),
                            ),
                            (
                                "source_serial",
                                serde_json::Value::from(source_serial as i64),
                            ),
                            ("playing", serde_json::Value::from(source_playing)),
                            ("seeking", serde_json::Value::from(source_seeking)),
                            (
                                "source_queue_len",
                                serde_json::Value::from(source_queue_len as i64),
                            ),
                            (
                                "video_rx_len",
                                serde_json::Value::from(source_video_rx_len as i64),
                            ),
                        ],
                    );
                }
            }
            let perf_visible = perf_overlay_visible.load(Ordering::Acquire);
            let perf_visibility_changed = presenter.set_overlay_perf_visible(perf_visible);
            let mut desired_scale_apply_due = false;
            // **この frame で処理する分は 1 つの queue が持つ。**入れ子の待機もここを見るので、
            // 待機を始めた時点で残っていた分が、待機からは見えない局所 Vec に取り残されない。
            // 取り残すと、同じ batch の `[Prepare, Abort]` で Prepare が待機に入り、その待機が
            // 待っている Abort が手の届かない場所にあって永久に止まる (Codex Q4-1)。
            // `deferred_transition_commands` は「次の frame へ送る分」専用に残す。
            startup_timeline.enter(StartupStage::Commands);
            let mut pending_commands: std::collections::VecDeque<_> =
                std::mem::take(&mut deferred_transition_commands);
            command_rx.publish_raise_diagnostics(window_pump);
            pending_commands.extend(command_rx.drain());
            while let Some(command) = pending_commands.pop_front() {
                match command {
                    NativeVideoOutputCommand::SetHoverThumbnail { thumbnail } => {
                        presenter.set_overlay_hover_thumbnail(thumbnail);
                    }
                    NativeVideoOutputCommand::SetHoverPreviewPinned { pinned } => {
                        presenter.set_overlay_hover_preview_pinned(pinned);
                    }
                    NativeVideoOutputCommand::SetTimelineMarkers { markers } => {
                        presenter.set_overlay_timeline_markers(markers);
                    }
                    NativeVideoOutputCommand::SetJumpEntries { entries } => {
                        presenter.set_overlay_jump_entries(entries);
                    }
                    NativeVideoOutputCommand::SetTranscriptSnapshot { snapshot } => {
                        cur_transcript_snapshot = snapshot.clone();
                        presenter.set_overlay_transcript_snapshot(snapshot);
                    }
                    command @ (NativeVideoOutputCommand::SetVideoGrade { .. }
                    | NativeVideoOutputCommand::SetPanoramaPose { .. }
                    | NativeVideoOutputCommand::SetVideoZoomState { .. }
                    | NativeVideoOutputCommand::SetVideoDisplayMirror { .. }
                    | NativeVideoOutputCommand::SetVideoSourceRotation { .. }
                    | NativeVideoOutputCommand::SetVideoCanvasColor { .. }
                    | NativeVideoOutputCommand::SetDisplayColorTransform { .. }
                    | NativeVideoOutputCommand::SetAnime4kState { .. }
                    | NativeVideoOutputCommand::RequestVideoScaleSettings { .. }
                    | NativeVideoOutputCommand::SetChromeSnapshot { .. }
                    | NativeVideoOutputCommand::SetVideoCompact { .. }
                    | NativeVideoOutputCommand::SetVideoGeometry { .. }
                    | NativeVideoOutputCommand::SetMetadata { .. }
                    | NativeVideoOutputCommand::SetVst3Panel { .. }
                    | NativeVideoOutputCommand::SetTileOverlay { .. }
                    | NativeVideoOutputCommand::SetSeekStrip { .. }) => {
                        handle_native_frame_visual_state_command(
                            command,
                            &mut presenter,
                            &mut source,
                            &mut frame_output,
                            config.sync_interval,
                            &mut NativeFrameVisualCommandState {
                                grade: &mut cur_video_grade,
                                pose: &mut cur_panorama_pose,
                                zoom: &mut cur_video_zoom_state,
                                display_mirror: &mut cur_video_display_mirror,
                                canvas: &mut cur_video_canvas_color,
                                display_color: &mut cur_display_color_transform,
                                geometry: &mut cur_video_geometry,
                                chrome: &mut cur_chrome_policy,
                                compact: &mut cur_video_compact,
                                anime4k_status: &mut cur_anime4k_status,
                                strip: &mut cur_seek_strip,
                                strip_availability: &mut cur_seek_strip_material_availability,
                                scale_due: &mut desired_scale_apply_due,
                            },
                            &display_color_failure,
                            &ui_event_tx,
                        );
                    }
                    NativeVideoOutputCommand::StartAnime4kMeasurement => {
                        anime4k_measurement = None;
                        match presenter.start_anime4k_measurement() {
                            Ok(measurement) => anime4k_measurement = Some(measurement),
                            Err(error) => {
                                crate::logger::log(format!(
                                    "[native-video] Anime4K measurement start failed: {error}"
                                ));
                                send_native_output_event(
                                    &ui_event_tx,
                                    source.source_epoch,
                                    NativeVideoOutputEvent::Anime4kMeasurementCompleted(Err(error)),
                                );
                            }
                        }
                    }
                    NativeVideoOutputCommand::ResetSidePanelSession => {
                        presenter.reset_overlay_side_panel_session();
                    }
                    NativeVideoOutputCommand::SetLoopEnabled { enabled } => {
                        cur_loop_enabled = Some(enabled);
                        presenter.set_overlay_loop_enabled(enabled);
                    }
                    NativeVideoOutputCommand::SetAbRepeat { state } => {
                        cur_ab_repeat = Some(state);
                        presenter.set_overlay_ab_repeat(state);
                    }
                    NativeVideoOutputCommand::SetLoopMode { mode } => {
                        cur_loop_mode = Some(mode);
                        presenter.set_overlay_loop_mode(mode);
                    }
                    NativeVideoOutputCommand::SetContinuousMode { mode } => {
                        cur_continuous_mode = Some(mode);
                        presenter.set_overlay_continuous_mode(mode);
                    }
                    NativeVideoOutputCommand::SetVst3Available { available } => {
                        cur_vst3_available = available;
                        presenter.set_overlay_vst3_available(available);
                    }
                    NativeVideoOutputCommand::SetHudDimmed { dimmed } => {
                        cur_hud_dimmed = dimmed;
                        presenter.set_overlay_hud_dimmed(dimmed, source.source_epoch);
                    }
                    NativeVideoOutputCommand::SetTextContrast { contrast } => {
                        cur_text_contrast = contrast;
                        presenter.set_overlay_text_contrast(contrast);
                    }
                    NativeVideoOutputCommand::SetChecked { checked } => {
                        cur_checked = checked;
                        presenter.set_overlay_checked(checked);
                    }
                    NativeVideoOutputCommand::SetPlaybackStatus {
                        first_frame_presented,
                        error,
                        prep_status,
                    } => {
                        // Playback status is driven from the UI thread and can lag behind
                        // a queued SwitchSource command. During deferred wheel navigation
                        // the shared NativeVideoOutput may still report the previous
                        // source as presented until the presenter thread consumes
                        // SwitchSource, so clearing the navigation preview here can expose
                        // the previous video frame for one compositor pass. Keep preview
                        // lifetime tied to the actual present path; errors still clear it
                        // so the failure HUD can be seen.
                        if error.is_some() {
                            pending_navigation_preview_clear_at = None;
                            presenter.set_overlay_navigation_preview(None);
                        }
                        presenter.set_overlay_playback_status(
                            first_frame_presented,
                            error,
                            prep_status,
                        );
                    }
                    NativeVideoOutputCommand::ShowToast {
                        text,
                        kind,
                        centered,
                        linger,
                    } => {
                        presenter.show_overlay_toast(text, centered, kind, linger);
                    }
                    NativeVideoOutputCommand::SetRingPickerOverlay { overlay } => {
                        cur_ring_picker_overlay = overlay.clone();
                        presenter.set_overlay_ring_picker(overlay);
                    }
                    NativeVideoOutputCommand::OpenShortcutHelp => {
                        presenter.open_overlay_shortcut_help();
                    }
                    NativeVideoOutputCommand::SetRingGuideOverlay { overlay } => {
                        cur_ring_guide_overlay = overlay.clone();
                        presenter.set_overlay_ring_guide(overlay);
                    }
                    NativeVideoOutputCommand::SetNavigationPreview { preview } => {
                        pending_navigation_preview_clear_at = None;
                        presenter.set_overlay_navigation_preview(preview);
                    }
                    NativeVideoOutputCommand::MarkCursorActivity => {
                        window_pump.mark_cursor_activity(cur_generation)?;
                        presenter.mark_overlay_cursor_activity();
                    }
                    NativeVideoOutputCommand::RequestOverlayRender => {
                        presenter.request_overlay_render();
                    }
                    NativeVideoOutputCommand::SetNormalizeOverlayState { state } => {
                        presenter.set_overlay_normalize_state(state);
                    }
                    NativeVideoOutputCommand::RaiseHudToTop { diagnostic } => {
                        window_pump.raise_hud_from_upstream(cur_generation, diagnostic)?;
                    }
                    NativeVideoOutputCommand::RaisePresenterToFront => {
                        window_pump.raise_presenter(cur_generation)?;
                    }
                    NativeVideoOutputCommand::SetWindowVisible { visible } => {
                        if visible {
                            // Hidden presenter show (音声モード→動画 / tray restore): hold していた最新
                            // フレームを 1 回 present してから再表示する。これで音声モード中に
                            // seek していても正しい位置の映像で復帰し、hide 前の古いフレームが
                            // 一瞬見える flash を防ぐ。present は通常経路と同じ retire 管理を通す。
                            let startup_present_started =
                                startup_timeline.present_attempt_started();
                            let startup_present =
                                frame_refresh::handle_native_frame_visibility_command(
                                    &NativeVideoOutputCommand::SetWindowVisible { visible },
                                    &mut presenter,
                                    &mut source,
                                    &mut frame_output,
                                    config.sync_interval,
                                    &ui_event_tx,
                                    &mut cur_scale_filter,
                                    &mut cur_downscale_smoothing_percent,
                                    &mut cur_anime4k_variant,
                                );
                            startup_timeline
                                .observe_present(startup_present_started, startup_present.as_ref());
                            window_pump.set_visibility(cur_generation, true)?;
                            wait_for_native_window_visibility(
                                |timeout| window_pump.recv_lifecycle_timeout(timeout),
                                cur_generation,
                                true,
                                &cancel,
                            )?;
                            crate::logger::log(
                                "[native-video] presenter show requested (visibility transition)"
                                    .to_string(),
                            );
                        } else {
                            // Hidden presenter hide (動画→音声モード / tray residency):
                            // presenter ウィンドウと
                            // HUD overlay を隠す。以降の present ループは consume-and-hold に入り、
                            // present() を呼ばず最新フレームだけ hold する (音声は無中断)。
                            window_pump.set_visibility(cur_generation, false)?;
                            wait_for_native_window_visibility(
                                |timeout| window_pump.recv_lifecycle_timeout(timeout),
                                cur_generation,
                                false,
                                &cancel,
                            )?;
                            let _ = frame_refresh::handle_native_frame_visibility_command(
                                &NativeVideoOutputCommand::SetWindowVisible { visible },
                                &mut presenter,
                                &mut source,
                                &mut frame_output,
                                config.sync_interval,
                                &ui_event_tx,
                                &mut cur_scale_filter,
                                &mut cur_downscale_smoothing_percent,
                                &mut cur_anime4k_variant,
                            );
                            crate::logger::log(
                                "[native-video] presenter hidden (visibility transition)"
                                    .to_string(),
                            );
                        }
                    }
                    NativeVideoOutputCommand::SwitchSource { payload } => {
                        #[cfg(feature = "test-script")]
                        {
                            ui_smoke_render_publisher.invalidate(
                                "native mouse source changed while the diagnostic target was live",
                            )?;
                            presenter.invalidate_ui_smoke_committed_inventory();
                        }
                        emit_native_vram_trace(
                            "switch_source_begin",
                            "before_drain_old_source",
                            &source,
                            &presenter,
                            frame_output.retire_len(),
                        );
                        native_drain_unpresented_queue(&mut source.queue);
                        // The current typed frame belongs to the old source. Visible frames
                        // move to the disposal queue; Hidden frames return to producer-side
                        // recovery without becoming a fallback for the new source.
                        frame_output.clear_current();
                        source.video_scale_state.discard_source(source.source_epoch);
                        presenter.discard_prepared_video_scale_settings();
                        if cur_scale_filter == crate::settings::VideoScaleFilter::Anime {
                            cur_anime4k_variant = None;
                            cur_anime4k_status =
                                crate::video::native_presenter::NativeVideoAnime4kStatus::Waiting;
                            presenter.reset_anime4k_for_source_change();
                        }
                        // present_retire の OLD source 由来エントリのうち fence が完了したものを
                        // 解放する (rapid swap で旧 slot が retire に滞留して共有出力プールを
                        // 圧迫するのを防ぐ)。fence ゲート付きなので未完コピーは解放しない (安全)。
                        if let Some(completed) = presenter.copy_fence_completed_value() {
                            frame_output.retire_completed(Some(completed));
                        }
                        // 旧 source の `shared_texture_cache` (presenter 側 D3D11 共有 texture
                        // キャッシュ、4K で 32 MB/枚) を即時破棄し adapter memory を解放する
                        // (Codex 助言 2026-05-15、wgpu OOM 対策)。新 source は新 shared_handle で
                        // 再キャッシュされる。
                        presenter.clear_shared_texture_cache();
                        emit_native_vram_trace(
                            "switch_source_after_clear",
                            "after_drain_retire_and_shared_cache_clear",
                            &source,
                            &presenter,
                            frame_output.retire_len(),
                        );
                        let show_preparing_overlay = payload.show_preparing_overlay;
                        cur_fallback_file_name = payload.fallback_file_name.clone();
                        source = adopt_native_video_source(&mut presenter, *payload);
                        presenter.diagnostic_boundary(
                            now,
                            source.source_epoch,
                            source.clock.is_playing(),
                            presenter_visibility.is_hidden(),
                        );
                        health.record_source_generation(source.source_epoch);
                        emit_native_vram_trace(
                            "switch_source_attached",
                            "after_new_source_attached",
                            &source,
                            &presenter,
                            frame_output.retire_len(),
                        );
                        let switch_trace_now = Instant::now();
                        vram_trace_deadlines.push((
                            switch_trace_now + Duration::from_millis(250),
                            "switch_source_250ms",
                        ));
                        vram_trace_deadlines.push((
                            switch_trace_now + Duration::from_secs(1),
                            "switch_source_1s",
                        ));
                        vram_trace_deadlines.push((
                            switch_trace_now + Duration::from_secs(3),
                            "switch_source_3s",
                        ));
                        first_presented_out.store(false, Ordering::Release);
                        pending_navigation_preview_clear_at = None;
                        // ソース切替時は新動画のオープン前なので prep_status は初期値で送る。
                        // 直後に decoder thread が format::input を始めると、次の tick で
                        // 新しい snapshot が押し込まれ、HUD 文言が更新される。
                        presenter.set_overlay_playback_status(
                            false,
                            None,
                            crate::video::avio_progress::PreparingStatus {
                                phase: crate::video::avio_progress::prep_phase::OPENING,
                                bytes_read: 0,
                                file_size: 0,
                            },
                        );
                        presenter.set_overlay_fallback_file_name(cur_fallback_file_name.clone());
                        presenter.set_overlay_metadata(None);
                        let ab_repeat = reset_ab_repeat_on_source_switch(&mut cur_ab_repeat);
                        presenter.set_overlay_ab_repeat(ab_repeat);
                        presenter.set_overlay_timeline_markers(Vec::new());
                        presenter.set_overlay_jump_entries(Vec::new());
                        cur_transcript_snapshot = Default::default();
                        presenter.set_overlay_transcript_snapshot(cur_transcript_snapshot.clone());
                        if let Err(err) = presenter.reset_overlay_source_session() {
                            crate::logger::log(format!(
                                "[native-video] reset seek-strip transform failed: {err}"
                            ));
                        }
                        cur_seek_strip = None;
                        cur_seek_strip_material_availability =
                            seek_strip::SeekStripMaterialState::default();
                        // 前ソースの perf 履歴 (interval_ms / source_delta_ms / av_offset_ms)
                        // が残ったまま新ソースの最初のサンプルが入ると、median ベースの Y 軸が
                        // 古い fps を引きずって新サンプル蓄積後にガクッと切り替わる。新動画は
                        // 解像度 / fps / 同期特性が違う前提なので、ここで明示クリアする。
                        presenter.reset_overlay_perf();
                        // hover preview の transient state も新ソース用にクリアする。
                        // overlay は「直近のサムネ画像を常に描く」ようになったため、
                        // ここでクリアしないと、ソース切替直後の最初の hover preview で
                        // 前の動画のサムネが (場合によっては「シーク中」box も出ずに)
                        // 表示されてしまう。新 player の thumb worker は別 path で
                        // 改めてサムネを生成するので、None 始まりで問題ない。
                        presenter.set_overlay_hover_thumbnail(None);
                        presenter.set_overlay_hover_preview_pinned(false);
                        if source.source_epoch > 0 && source.queue.is_empty() {
                            crate::logger::log(format!(
                                "[native-video] presenter switched source epoch={}",
                                source.source_epoch
                            ));
                        }
                        if source.source_epoch > 0 || source.clock.is_seeking() {
                            last_overlay_tick = Instant::now();
                        }
                        if source.source_epoch > 0 {
                            native_events.clear();
                        }
                        if show_preparing_overlay {
                            // The new player will resend fresh overlay content; keep the
                            // tile surface visible while its VideoInfo and thumbnails load.
                            presenter.set_overlay_tile_overlay(Some(
                                crate::video::native_presenter::NativeOverlayTileOverlay::preparing_with_filename(
                                    cur_fallback_file_name.clone(),
                                ),
                            ));
                        }
                        if !source.clock.is_playing() {
                            source.last_present_wall = None;
                            source.last_present_source_pts = None;
                        }
                    }
                    NativeVideoOutputCommand::SetZOrderRecoveryPermit { permitted } => {
                        window_pump.set_z_order_recovery_permit(permitted)?;
                    }
                    // placement control が、待っている遷移が無い状態でここまで来た。
                    //
                    // 遅れて届く Abort は正当にあり得る (Commit が publish した後に、既に
                    // 発行済みの Abort が届く)。ただし**黙って捨ててはならない** — 元は空の
                    // arm で、どの request が失われたのか後から辿れなかった。無視すること
                    // 自体は変えず、識別子だけ残す (2026-08-29 レビュー R-17 / Codex Q3)。
                    NativeVideoOutputCommand::CommitPlacement {
                        request_id,
                        generation,
                    }
                    | NativeVideoOutputCommand::RetirePlacement {
                        request_id,
                        generation,
                    } => {
                        crate::logger::log(format!(
                            "[native-video] placement control with no active transition: request={request_id} generation={generation}"
                        ));
                    }
                    NativeVideoOutputCommand::AbortPlacement { request_id } => {
                        crate::logger::log(format!(
                            "[native-video] late abort with no active transition: request={request_id}"
                        ));
                    }
                    NativeVideoOutputCommand::PreparePlacement {
                        request_id,
                        placement,
                        owner_hwnd,
                        rect: new_rect,
                        activate_on_show,
                        visible,
                        chrome_host,
                    } => {
                        if presentation_prepare_must_wait_for_frame(
                            placement != cur_placement,
                            frame_output.frame().is_some(),
                            config.audio_only,
                        ) {
                            deferred_transition_commands.push_back(
                                NativeVideoOutputCommand::PreparePlacement {
                                    request_id,
                                    placement,
                                    owner_hwnd,
                                    rect: new_rect,
                                    activate_on_show,
                                    visible,
                                    chrome_host,
                                },
                            );
                            // この Prepare を次の frame へ送るなら、後ろに並んでいる分も
                            // 一緒に送る。追い越させると、同じ request の Abort が Prepare
                            // より先に処理され、待っている相手のいない control になる
                            // (Codex Q5)。順序は queue が持つ。
                            deferred_transition_commands.extend(pending_commands.drain(..));
                            continue;
                        }
                        if placement == cur_placement && owner_hwnd == cur_owner_hwnd {
                            window_pump.resize(cur_generation, placement, new_rect)?;
                            let (new_width, new_height) = wait_for_native_window_resize(
                                |timeout| window_pump.recv_lifecycle_timeout(timeout),
                                cur_generation,
                                &cancel,
                            )?;
                            match presenter.resize(new_width, new_height) {
                                Ok(intents) => {
                                    window_pump.publish_visual(
                                        native_window_pump::NativeWindowVisualUpdate {
                                            epoch: cur_generation,
                                            window_intents: intents,
                                            hud_regions: None,
                                            toast_active: presenter.overlay_toast_active(),
                                            toast_diagnostic: presenter.overlay_toast_diagnostic(),
                                            fullscreen_overlay_active: false,
                                            debug_description: None,
                                        },
                                    );
                                    if source
                                        .video_scale_state
                                        .invalidate_preparation_and_keep_desired()
                                    {
                                        presenter.discard_prepared_video_scale_settings();
                                        desired_scale_apply_due = true;
                                    }
                                }
                                Err(err) => {
                                    return Err(format!(
                                        "[native-video] same placement resize failed: {err}"
                                    )
                                    .into());
                                }
                            }
                            if visible && presenter_visibility.is_hidden() {
                                if frame_output.is_hidden()
                                    && source.video_scale_state.has_desired()
                                {
                                    let startup_present_started =
                                        startup_timeline.present_attempt_started();
                                    let startup_present = apply_desired_video_scale_to_held_frame(
                                        &mut presenter,
                                        &mut source,
                                        &mut frame_output,
                                        config.sync_interval,
                                        &ui_event_tx,
                                        &mut cur_scale_filter,
                                        &mut cur_downscale_smoothing_percent,
                                        &mut cur_anime4k_variant,
                                        false,
                                    );
                                    startup_timeline.observe_present(
                                        startup_present_started,
                                        startup_present.as_ref(),
                                    );
                                }
                                let hidden_present = if frame_output.is_hidden() {
                                    frame_output.frame().map(|frame| {
                                        startup_timeline.mark(StartupMilestone::FirstPresentCall);
                                        presenter.present(frame, config.sync_interval)
                                    })
                                } else {
                                    None
                                };
                                if let Some(result) = hidden_present {
                                    match result {
                                        Ok(outcome) => {
                                            startup_timeline.presented(&outcome);
                                            frame_output.did_present_current_frame(
                                                outcome.copy_fence_value,
                                            );
                                            frame_output.retire_completed(
                                                presenter.copy_fence_completed_value(),
                                            );
                                        }
                                        Err(error) => {
                                            crate::logger::log(format!(
                                                "[native-video] same-placement show present failed: {error}"
                                            ));
                                            frame_output.clear_current();
                                        }
                                    }
                                }
                                window_pump.set_visibility(cur_generation, true)?;
                                wait_for_native_window_visibility(
                                    |timeout| window_pump.recv_lifecycle_timeout(timeout),
                                    cur_generation,
                                    true,
                                    &cancel,
                                )?;
                            } else if !visible && !presenter_visibility.is_hidden() {
                                window_pump.set_visibility(cur_generation, false)?;
                                wait_for_native_window_visibility(
                                    |timeout| window_pump.recv_lifecycle_timeout(timeout),
                                    cur_generation,
                                    false,
                                    &cancel,
                                )?;
                                frame_output.hide();
                            }
                            send_native_output_event(
                                &ui_event_tx,
                                source.source_epoch,
                                NativeVideoOutputEvent::PlacementReady {
                                    request_id,
                                    placement,
                                    generation: cur_generation,
                                    presenter_hwnd: cur_presenter_hwnd,
                                    host_hwnd: owner_hwnd,
                                    requires_retire: false,
                                },
                            );
                            match wait_for_placement_transition_control(
                                &command_rx,
                                &window_pump,
                                &mut deferred_pump_lifecycle,
                                &mut pending_commands,
                                request_id,
                                cur_generation,
                                false,
                                &cancel,
                            )? {
                                PlacementTransitionControl::Commit => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        source.source_epoch,
                                        NativeVideoOutputEvent::PlacementCommitted {
                                            request_id,
                                            placement,
                                            generation: cur_generation,
                                        },
                                    );
                                }
                                PlacementTransitionControl::Abort => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        source.source_epoch,
                                        NativeVideoOutputEvent::PlacementAborted { request_id },
                                    );
                                }
                                PlacementTransitionControl::Retire => unreachable!(),
                            }
                            continue;
                        }

                        // F12 の main ⇄ 別ウィンドウ往復はこの分岐を通る。presenter を丸ごと
                        // 作り直す間フレームを出せないので、体感遅延はこの区間の実時間そのもの。
                        // どの段が支配的かを 1 切替につき 1 行残す (backlog §1.122)。
                        let switch_t0 = std::time::Instant::now();
                        next_window_epoch = next_window_epoch.saturating_add(1);
                        let candidate_epoch = next_window_epoch;
                        cur_window_request = cur_window_request.saturating_add(1);
                        let host_request = cur_window_request;
                        window_pump.switch(native_window_pump::PumpPlacementRequest {
                            request: host_request,
                            epoch: candidate_epoch,
                            placement,
                            owner_hwnd,
                            rect: new_rect,
                            activate_on_show,
                            initially_visible: visible,
                        })?;
                        let attach = wait_for_native_window_attach(
                            |timeout| window_pump.recv_lifecycle_timeout(timeout),
                            host_request,
                            candidate_epoch,
                            &cancel,
                        )?;
                        let attach_ms = switch_t0.elapsed().as_secs_f64() * 1000.0;
                        let core_t0 = std::time::Instant::now();
                        let new_presenter_result =
                            crate::video::native_presenter::NativeRenderCore::new(
                                crate::video::native_presenter::NativeRenderConfig {
                                    ui_scale: cur_ui_scale,
                                    text_contrast: cur_text_contrast,
                                    video_canvas_color: cur_video_canvas_color,
                                    display_color_transform: cur_display_color_transform.clone(),
                                    scale_filter: cur_scale_filter,
                                    downscale_smoothing_percent: cur_downscale_smoothing_percent,
                                    anime4k_variant: cur_anime4k_variant,
                                    anime4k_status: cur_anime4k_status.clone(),
                                    ..recreated_native_render_config(
                                        &config,
                                        &source,
                                        &attach,
                                        NativeChromeState {
                                            policy: cur_chrome_policy,
                                            placement,
                                            generation: candidate_epoch,
                                            detached: chrome_host,
                                        },
                                        &health,
                                    )
                                },
                            );
                        // Local candidate and old cores keep their existing Drop rule
                        // on early exit; the current core uses the common detach tail.
                        let (mut new_presenter, topology, startup_window_intents) =
                            match new_presenter_result {
                                Ok(value) => value,
                                Err(err) => {
                                    window_pump.target_failed(
                                        host_request,
                                        candidate_epoch,
                                        Some(request_id),
                                    )?;
                                    crate::logger::log(format!(
                                        "[native-video] placement switch target failed: {err}"
                                    ));
                                    send_native_output_event(
                                        &ui_event_tx,
                                        source.source_epoch,
                                        NativeVideoOutputEvent::PlacementSwitchFailed {
                                            request_id,
                                        },
                                    );
                                    continue;
                                }
                            };
                        let core_new_ms = core_t0.elapsed().as_secs_f64() * 1000.0;
                        let prepare_t0 = std::time::Instant::now();
                        let prepare_result = (|| -> Result<_, String> {
                            new_presenter.set_overlay_vst3_available(
                                cur_vst3_available && placement.is_fullscreen_borderless(),
                            );
                            new_presenter.set_video_grade(cur_video_grade.clone())?;
                            // 配置の判断・viewport 経路は変えず、同じsourceの表示データだけを復元する。
                            new_presenter
                                .set_overlay_transcript_snapshot(cur_transcript_snapshot.clone());
                            new_presenter.set_overlay_ring_picker(cur_ring_picker_overlay.clone());
                            new_presenter.set_overlay_ring_guide(cur_ring_guide_overlay.clone());
                            new_presenter.set_panorama_pose(cur_panorama_pose, None)?;
                            new_presenter.set_video_zoom_state(cur_video_zoom_state)?;
                            new_presenter
                                .set_video_display_mirror(cur_video_display_mirror, None)?;
                            new_presenter.set_overlay_audio_only(config.audio_only);
                            new_presenter
                                .set_overlay_hud_dimmed(cur_hud_dimmed, source.source_epoch);
                            new_presenter.set_overlay_checked(cur_checked);
                            new_presenter
                                .set_overlay_fallback_file_name(cur_fallback_file_name.clone());
                            if let Some((num, den, orientation)) = cur_video_geometry {
                                new_presenter.set_video_geometry(num, den, orientation)?;
                            }
                            if let Some(enabled) = cur_loop_enabled {
                                new_presenter.set_overlay_loop_enabled(enabled);
                            }
                            if let Some(state) = cur_ab_repeat {
                                new_presenter.set_overlay_ab_repeat(state);
                            }
                            if let Some(mode) = cur_loop_mode {
                                new_presenter.set_overlay_loop_mode(mode);
                            }
                            if let Some(mode) = cur_continuous_mode {
                                new_presenter.set_overlay_continuous_mode(mode);
                            }
                            if let Some(compact) = cur_video_compact {
                                new_presenter.set_video_compact(compact)?;
                            }
                            new_presenter.set_overlay_playback_status(
                                first_presented_out.load(Ordering::Acquire),
                                None,
                                crate::video::avio_progress::PreparingStatus {
                                    phase: crate::video::avio_progress::prep_phase::DONE,
                                    bytes_read: 0,
                                    file_size: 0,
                                },
                            );
                            new_presenter.set_overlay_seek_strip(
                                cur_seek_strip.clone(),
                                cur_seek_strip_material_availability,
                            )?;
                            let overlay_outcome = new_presenter.tick_overlay_video_state(
                                source.clock.now_secs(),
                                native_marker_selection_position(
                                    &source.clock,
                                    &source.user_seek_coalesce,
                                ),
                                f64::from_bits(source.duration_secs_bits.load(Ordering::Acquire)),
                                source.clock.is_playing(),
                                source.clock.volume(),
                                source.clock.is_muted(),
                                source.clock.limiter_ceiling_hit_seq(),
                                source.clock.playback_speed(),
                                source.frame_step_active.load(Ordering::Acquire),
                                source.clock.is_seeking(),
                                source.clock.current_seek_serial(),
                            )?;
                            // The typed presentation state is the only prime source.
                            // On failure it stays owned by the old core/host so a rejected
                            // switch cannot destroy the paused-frame fallback.
                            let frame = frame_output.frame().ok_or_else(|| {
                                "presentation candidate has no frame to prime".to_string()
                            })?;
                            startup_timeline.mark(StartupMilestone::FirstPresentCall);
                            let outcome = new_presenter.present(frame, config.sync_interval)?;
                            startup_timeline.presented(&outcome);
                            frame_output.did_present_current_frame(outcome.copy_fence_value);
                            let primed = true;
                            Ok((primed, overlay_outcome))
                        })();
                        let (primed, overlay_outcome) = match prepare_result {
                            Ok(value) => value,
                            Err(err) => {
                                window_pump.target_failed(
                                    host_request,
                                    candidate_epoch,
                                    Some(request_id),
                                )?;
                                crate::logger::log(format!(
                                    "[native-video] placement switch prime failed; old host retained: {err}"
                                ));
                                send_native_output_event(
                                    &ui_event_tx,
                                    source.source_epoch,
                                    NativeVideoOutputEvent::PlacementSwitchFailed { request_id },
                                );
                                continue;
                            }
                        };
                        let prepare_ms = prepare_t0.elapsed().as_secs_f64() * 1000.0;
                        let publish_t0 = std::time::Instant::now();
                        sync_hud_regions(
                            &window_pump,
                            candidate_epoch,
                            &new_presenter,
                            &overlay_outcome,
                        );
                        // Candidate semantic commands are not delivered: the candidate may still be
                        // aborted. Its passive presentation snapshot already owns the exact final
                        // RequestWindow and is released only after the commit/Retire acknowledgement.
                        let hud_ms = publish_t0.elapsed().as_secs_f64() * 1000.0;
                        let retire_t0 = std::time::Instant::now();
                        frame_output.retire_completed(presenter.copy_fence_completed_value());
                        let old_retire_len = frame_output.retire_len();
                        let retire_ms = retire_t0.elapsed().as_secs_f64() * 1000.0;
                        let wait_t0 = std::time::Instant::now();
                        window_pump.target_ready(
                            host_request,
                            candidate_epoch,
                            topology,
                            startup_window_intents,
                        )?;
                        send_native_output_event(
                            &ui_event_tx,
                            source.source_epoch,
                            NativeVideoOutputEvent::PlacementReady {
                                request_id,
                                placement,
                                generation: candidate_epoch,
                                presenter_hwnd: attach.presenter_hwnd,
                                host_hwnd: owner_hwnd,
                                requires_retire: true,
                            },
                        );
                        match wait_for_placement_transition_control(
                            &command_rx,
                            &window_pump,
                            &mut deferred_pump_lifecycle,
                            &mut pending_commands,
                            request_id,
                            candidate_epoch,
                            false,
                            &cancel,
                        )? {
                            PlacementTransitionControl::Commit => {
                                window_pump.target_commit(
                                    host_request,
                                    candidate_epoch,
                                    Some(request_id),
                                )?;
                            }
                            PlacementTransitionControl::Abort => {
                                window_pump.target_abort(
                                    host_request,
                                    candidate_epoch,
                                    Some(request_id),
                                )?;
                                new_presenter.detach();
                                send_native_output_event(
                                    &ui_event_tx,
                                    source.source_epoch,
                                    NativeVideoOutputEvent::PlacementAborted { request_id },
                                );
                                continue;
                            }
                            PlacementTransitionControl::Retire => unreachable!(),
                        }
                        wait_for_native_window_published(
                            |timeout| window_pump.recv_lifecycle_timeout(timeout),
                            host_request,
                            candidate_epoch,
                            &cancel,
                            None,
                        )?;
                        let wait_ms = wait_t0.elapsed().as_secs_f64() * 1000.0;
                        let publish_ms = publish_t0.elapsed().as_secs_f64() * 1000.0;
                        let old_generation = cur_generation;
                        let old_placement = cur_placement;
                        let old_owner_hwnd = cur_owner_hwnd;
                        let old_presenter_hwnd = cur_presenter_hwnd;
                        let old_observation = window_observation;
                        let old_presenter = std::mem::replace(&mut presenter, new_presenter);
                        if source
                            .video_scale_state
                            .invalidate_preparation_and_keep_desired()
                        {
                            presenter.discard_prepared_video_scale_settings();
                            desired_scale_apply_due = true;
                        }
                        cur_generation = candidate_epoch;
                        cur_placement = placement;
                        cur_owner_hwnd = owner_hwnd;
                        cur_presenter_hwnd = attach.presenter_hwnd;
                        window_observation = attach.observation;
                        presenter.set_window_observation(window_observation);
                        if !visible {
                            frame_output.hide();
                        }
                        native_events.clear();
                        last_cursor_poll = None;
                        last_native_mouse_at = None;
                        pointer_present_synthetic = false;
                        crate::logger::log(format!(
                            "[native-video] placement committed placement={} {}x{} primed={} request={} generation={} total={:.1}ms (host_attach={attach_ms:.1} render_core_new={core_new_ms:.1} prepare={prepare_ms:.1} publish={publish_ms:.1}[hud={hud_ms:.1} retire={retire_ms:.1} wait={wait_ms:.1}])",
                            placement.label(),
                            attach.width,
                            attach.height,
                            primed,
                            request_id,
                            cur_generation,
                            switch_t0.elapsed().as_secs_f64() * 1000.0,
                        ));
                        send_native_output_event(
                            &ui_event_tx,
                            source.source_epoch,
                            NativeVideoOutputEvent::PlacementCommitted {
                                request_id,
                                placement,
                                generation: cur_generation,
                            },
                        );
                        let retire_control = wait_for_placement_transition_control(
                            &command_rx,
                            &window_pump,
                            &mut deferred_pump_lifecycle,
                            &mut pending_commands,
                            request_id,
                            candidate_epoch,
                            true,
                            &cancel,
                        )?;
                        if placement_control_releases_candidate_seek_strip_passive(&retire_control)
                        {
                            // App has accepted PlacementCommitted, applied the transition effect,
                            // and advanced the player's committed generation before it can issue
                            // this Retire. Publish the candidate's passive strip state only past that
                            // acknowledgement boundary; publishing it in the same drain as
                            // PlacementCommitted makes App validate it against the old generation.
                            publish_pending_seek_strip_presentation(
                                &mut presenter,
                                &ui_event_tx,
                                source.source_epoch,
                                cur_generation,
                            );
                        }
                        match retire_control {
                            PlacementTransitionControl::Retire => {
                                window_pump.target_retire(
                                    host_request,
                                    candidate_epoch,
                                    Some(request_id),
                                )?;
                                let detach = old_presenter.detach();
                                crate::logger::log(format!(
                                    "[native-video] placement retired request={} generation={} detach_old={:.1}ms egui_overlay={:.1}ms rest={:.1}ms",
                                    request_id,
                                    cur_generation,
                                    detach.egui_overlay_ms + detach.rest_ms,
                                    detach.egui_overlay_ms,
                                    detach.rest_ms,
                                ));
                                frame_output.invalidate_retire_fence_prefix(old_retire_len);
                                send_native_output_event(
                                    &ui_event_tx,
                                    source.source_epoch,
                                    NativeVideoOutputEvent::PlacementRetired {
                                        request_id,
                                        generation: cur_generation,
                                    },
                                );
                            }
                            PlacementTransitionControl::Abort => {
                                window_pump.target_abort(
                                    host_request,
                                    candidate_epoch,
                                    Some(request_id),
                                )?;
                                let candidate_presenter =
                                    std::mem::replace(&mut presenter, old_presenter);
                                candidate_presenter.detach();
                                cur_generation = old_generation;
                                cur_placement = old_placement;
                                cur_owner_hwnd = old_owner_hwnd;
                                cur_presenter_hwnd = old_presenter_hwnd;
                                window_observation = old_observation;
                                presenter.set_window_observation(window_observation);
                                frame_output.clear_current();
                                send_native_output_event(
                                    &ui_event_tx,
                                    source.source_epoch,
                                    NativeVideoOutputEvent::PlacementAborted { request_id },
                                );
                            }
                            PlacementTransitionControl::Commit => unreachable!(),
                        }
                    }
                }
            }
            startup_timeline.enter(StartupStage::InputAndOverlay);
            #[cfg(feature = "test-script")]
            let _ = publish_ui_smoke_inventory(
                &ui_smoke_render_publisher,
                &presenter,
                source.source_epoch,
                cur_generation,
                cur_placement,
                cur_owner_hwnd,
                cur_presenter_hwnd,
            )?;
            native_events.clear();
            native_event_envelopes.clear();
            for envelope in window_pump.drain_window_events() {
                let accepted = window_event_belongs_to_generation(&envelope, cur_generation);
                crate::mouse_seek_debug::log_render_gate(&envelope, cur_generation, accepted);
                if accepted {
                    #[cfg(feature = "test-script")]
                    {
                        native_events.push(envelope.event.clone());
                        native_event_envelopes.push(envelope);
                    }
                    #[cfg(not(feature = "test-script"))]
                    if mouse_seek_trace_enabled {
                        native_events.push(envelope.event.clone());
                        native_event_envelopes.push(envelope);
                    } else {
                        native_events.push(envelope.event);
                    }
                } else {
                    #[cfg(feature = "test-script")]
                    if let Some(metadata) = envelope.smoke_metadata {
                        native_ui_smoke::record_render_failure(
                            metadata,
                            "native mouse event was stale at the render generation gate",
                        );
                    }
                }
            }

            let now = Instant::now();
            for event in &native_events {
                use crate::video::native_window::NativeVideoWindowEvent as NEvt;
                match event {
                    NEvt::MouseMove(_) => {
                        last_native_mouse_at = Some(now);
                        pointer_present_synthetic = false;
                    }
                    NEvt::MouseLeave => {
                        pointer_present_synthetic = false;
                    }
                    NEvt::GeometryChanged { w, h, .. } => match presenter.resize(*w, *h) {
                        Ok(intents) => {
                            window_pump.publish_visual(
                                native_window_pump::NativeWindowVisualUpdate {
                                    epoch: cur_generation,
                                    window_intents: intents,
                                    hud_regions: None,
                                    toast_active: presenter.overlay_toast_active(),
                                    toast_diagnostic: presenter.overlay_toast_diagnostic(),
                                    fullscreen_overlay_active: false,
                                    debug_description: None,
                                },
                            );
                            if source
                                .video_scale_state
                                .invalidate_preparation_and_keep_desired()
                            {
                                presenter.discard_prepared_video_scale_settings();
                                desired_scale_apply_due = true;
                            }
                        }
                        Err(err) => {
                            return Err(format!(
                                "[native-video] GeometryChanged resize_to({w}x{h}) failed: {err}"
                            )
                            .into());
                        }
                    },
                    NEvt::DpiChanged {
                        dpi,
                        suggested_rect,
                    } => {
                        let ppp = (*dpi as f32 / 96.0).max(0.5);
                        if let Err(err) = presenter.set_overlay_pixels_per_point(ppp) {
                            crate::logger::log(format!(
                                "[native-video] set DPI fixed-bar transform failed: {err}"
                            ));
                        } else if source
                            .video_scale_state
                            .invalidate_preparation_and_keep_desired()
                        {
                            presenter.discard_prepared_video_scale_settings();
                            desired_scale_apply_due = true;
                        }
                        let rect_w = (suggested_rect.right - suggested_rect.left).max(1) as u32;
                        let rect_h = (suggested_rect.bottom - suggested_rect.top).max(1) as u32;
                        match presenter.resize_overlay_surface_only(rect_w, rect_h) {
                            Ok(intents) => window_pump.publish_visual(
                                native_window_pump::NativeWindowVisualUpdate {
                                    epoch: cur_generation,
                                    window_intents: intents,
                                    hud_regions: None,
                                    toast_active: presenter.overlay_toast_active(),
                                    toast_diagnostic: presenter.overlay_toast_diagnostic(),
                                    fullscreen_overlay_active: false,
                                    debug_description: None,
                                },
                            ),
                            Err(err) => {
                                return Err(format!(
                                    "[native-video] DpiChanged overlay resize failed: {err}"
                                )
                                .into());
                            }
                        }
                    }
                    _ => {}
                }
            }

            let presenter_hidden = presenter_visibility.is_hidden();
            // Observe expiry even when the existing hidden path skips overlay drawing.
            // This does not clear the toast or schedule any work.
            presenter.observe_overlay_toast_deadline(!presenter_hidden);
            if desired_scale_apply_due && !presenter_hidden {
                let startup_present_started = startup_timeline.present_attempt_started();
                let startup_present = apply_desired_video_scale_to_held_frame(
                    &mut presenter,
                    &mut source,
                    &mut frame_output,
                    config.sync_interval,
                    &ui_event_tx,
                    &mut cur_scale_filter,
                    &mut cur_downscale_smoothing_percent,
                    &mut cur_anime4k_variant,
                    false,
                );
                startup_timeline.observe_present(startup_present_started, startup_present.as_ref());
            }
            if presenter_hidden {
                publish_native_overlay_input_routing(
                    &ui_event_tx,
                    source.source_epoch,
                    &mut published_overlay_input_routing,
                    crate::video::native_presenter::NativeOverlayInputRouting::default(),
                );
            }
            let cursor_poll_due = !presenter_hidden
                && last_cursor_poll
                    .map(|time| now.duration_since(time) >= Duration::from_millis(50))
                    .unwrap_or(true);
            if cursor_poll_due {
                last_cursor_poll = Some(now);
                let raise_needed = presenter
                    .cursor_polling_tick(last_native_mouse_at, &mut pointer_present_synthetic);
                if raise_needed {
                    window_pump
                        .raise_hud(cur_generation, native_window_pump::HudRaiseOrigin::Hover)?;
                }
            }
            if !native_events.is_empty() {
                #[cfg(feature = "test-script")]
                let ui_smoke_geometry_version;
                presenter.update_overlay_video_state(
                    source.clock.now_secs(),
                    native_marker_selection_position(&source.clock, &source.user_seek_coalesce),
                    f64::from_bits(source.duration_secs_bits.load(Ordering::Acquire)),
                    source.clock.is_playing(),
                    source.clock.volume(),
                    source.clock.is_muted(),
                    source.clock.limiter_ceiling_hit_seq(),
                    source.clock.playback_speed(),
                    source.frame_step_active.load(Ordering::Acquire),
                    source.clock.is_seeking(),
                    source.clock.current_seek_serial(),
                );
                let overlay_outcome = match presenter.handle_window_events(&native_events) {
                    Ok(mut outcome) => {
                        #[cfg(feature = "test-script")]
                        {
                            ui_smoke_geometry_version = publish_ui_smoke_inventory(
                                &ui_smoke_render_publisher,
                                &presenter,
                                source.source_epoch,
                                cur_generation,
                                cur_placement,
                                cur_owner_hwnd,
                                cur_presenter_hwnd,
                            )?;
                        }
                        sync_hud_regions(&window_pump, cur_generation, &presenter, &outcome);
                        #[cfg(feature = "test-script")]
                        let mut ui_smoke_dispatch_by_command = std::collections::HashMap::new();
                        #[cfg(feature = "test-script")]
                        for attribution in &outcome.ui_smoke_command_attributions {
                            let is_exact_producer = outcome
                                .commands
                                .get(attribution.command_index)
                                .is_some_and(|command| {
                                    matches!(
                                        command,
                                        crate::video::native_presenter::NativeOverlayCommand::TogglePanorama
                                    )
                                });
                            if !is_exact_producer {
                                native_ui_smoke::record_render_failure(
                                    attribution.metadata,
                                    "native_top_panorama command attribution did not name its producer command",
                                );
                                continue;
                            }
                            if let Some(dispatch) = native_ui_smoke::claim_presented_button_dispatch(
                                attribution.metadata,
                            ) {
                                if ui_smoke_dispatch_by_command
                                    .insert(attribution.command_index, dispatch)
                                    .is_some()
                                {
                                    native_ui_smoke::record_render_failure(
                                        attribution.metadata,
                                        "native_top_panorama producer command had duplicate attribution",
                                    );
                                }
                            }
                        }
                        for (command_index, command) in std::mem::take(&mut outcome.commands)
                            .into_iter()
                            .enumerate()
                        {
                            #[cfg(not(feature = "test-script"))]
                            let _ = command_index;
                            let event_epoch = source.source_epoch;
                            match command {
                                crate::video::native_presenter::NativeOverlayCommand::SetDeinterlaceMode { mode } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetDeinterlaceMode { mode },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SelectAudioTrack { stream_index } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SelectAudioTrack { stream_index },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::Seek {
                                    target_secs,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::Seek { target_secs },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SeekRelative {
                                    delta_secs,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SeekRelative { delta_secs },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SeekMedium {
                                    forward,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SeekMedium { forward },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::TouchChromeLearned => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::TouchChromeLearned,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::PanoramaDrag {
                                    delta_points,
                                    viewport_height_points,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::PanoramaDrag {
                                            delta_points,
                                            viewport_height_points,
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::PanoramaWheel {
                                    delta,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::PanoramaWheel { delta },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::VideoZoomWheel {
                                    delta,
                                    pointer_points,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::VideoZoomWheel {
                                            delta,
                                            pointer_points,
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::TogglePanorama => {
                                    #[cfg(feature = "test-script")]
                                    if let Some(dispatch) =
                                        ui_smoke_dispatch_by_command.remove(&command_index)
                                    {
                                        ui_event_tx.send_with_ui_smoke_button_dispatch(
                                            event_epoch,
                                            NativeVideoOutputEvent::TogglePanorama,
                                            dispatch,
                                        );
                                        continue;
                                    }
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::TogglePanorama,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::CyclePanoramaProjection => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::CyclePanoramaProjection,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetPanoramaProjection(projection) => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetPanoramaProjection(projection),
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ResetPanorama => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ResetPanorama,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ResetVideoZoom => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ResetVideoZoom,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::TileSeek {
                                    target_secs,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::TileSeek { target_secs },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::NavigateItem {
                                    delta,
                                    via_wheel,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::NavigateItem { delta, via_wheel },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::NormalWheel {
                                    delta,
                                    alt,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::NormalWheel { delta, alt },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::TileColumnsDelta {
                                    delta,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::TileColumnsDelta { delta },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::RequestSeekThumbnail {
                                    target_secs,
                                    bar_width_points,
                                    pixels_per_point,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::RequestSeekThumbnail {
                                            target_secs,
                                            bar_width_points,
                                            pixels_per_point,
                                        },
                                    );
                                }
                                // T35: hover が外れた合図を player に伝える
                                crate::video::native_presenter::NativeOverlayCommand::ClearSeekThumbnail => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ClearSeekThumbnail,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::OpenSeekStrip => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::OpenSeekStrip {
                                            generation: cur_generation,
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::CloseSeekStrip { cause, stamp } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::CloseSeekStrip {
                                            cause,
                                            stamp: stamp.session_at_generation(cur_generation),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::MoveSeekStrip { center, stamp } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::MoveSeekStrip {
                                            center,
                                            stamp: stamp.at_generation(cur_generation),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::CommitSeekStrip { center, stamp } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::CommitSeekStrip {
                                            center,
                                            stamp: stamp.at_generation(cur_generation),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::RequestSeekStripWindow { .. } => {
                                    debug_assert!(false, "RequestSeekStripWindow must be attached to the presented snapshot");
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetSeekStripView { view, expected } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetSeekStripView {
                                            view,
                                            generation: cur_generation,
                                            expected: expected.map(|stamp| stamp.at_generation(cur_generation)),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetSeekStripHeight { height, expected } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetSeekStripHeight {
                                            height,
                                            generation: cur_generation,
                                            expected: expected.map(|stamp| stamp.at_generation(cur_generation)),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetSeekPreviewSize { size, expected } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetSeekPreviewSize {
                                            size,
                                            generation: cur_generation,
                                            expected: expected.map(|stamp| stamp.at_generation(cur_generation)),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::StepSeekStripRange { steps, stamp } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::StepSeekStripRange {
                                            steps,
                                            stamp: stamp.at_generation(cur_generation),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleTileMode => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleTileMode,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::TogglePerfOverlay => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::TogglePerfOverlay,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleSidePanelMode => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleSidePanelMode,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleBarLock { bar } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleBarLock { bar },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleSeekStripLock { expected } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleSeekStripLock {
                                            generation: cur_generation,
                                            expected: expected.map(|stamp| stamp.at_generation(cur_generation)),
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleClickInfoOpen => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleClickInfoOpen,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::CloseInfoPanel => {
                                    send_native_output_event(&ui_event_tx, event_epoch, NativeVideoOutputEvent::CloseInfoPanel);
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleLeftPanelLock => {
                                    send_native_output_event(&ui_event_tx, event_epoch, NativeVideoOutputEvent::ToggleLeftPanelLock);
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleInfoPanelLock => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleInfoPanelLock,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::OpenTouchInfoPanel => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::OpenTouchInfoPanel,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::DismissTouchSidePanels => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::DismissTouchSidePanels,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleVst3Gui => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleVst3Gui,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleAudioMode => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleAudioMode,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::CloseFullscreen => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::CloseFullscreen {
                                            generation: cur_generation,
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleWindowMode => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleWindowMode,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleDetachedViewerMode => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleDetachedViewerMode,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleDisplayMirror => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleDisplayMirror,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetVst3PanelVisible {
                                    visible,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetVst3PanelVisible { visible },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetVst3VideoCompact {
                                    compact,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetVst3VideoCompact { compact },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetVst3PanelPos {
                                    pos,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetVst3PanelPos { pos },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::Vst3ShowSlotGui {
                                    idx,
                                    path,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::Vst3ShowSlotGui { idx, path },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::Vst3HideSlotGui {
                                    idx,
                                    path,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::Vst3HideSlotGui { idx, path },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::Vst3SetBypass {
                                    idx,
                                    path,
                                    bypass,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::Vst3SetBypass { idx, path, bypass },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::Vst3LoadChainSlot {
                                    slot_idx,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::Vst3LoadChainSlot { slot_idx },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::Vst3SaveChainSlot {
                                    slot_idx,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::Vst3SaveChainSlot { slot_idx },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::VideoAdjustLoadSlot {
                                    slot_idx,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::VideoAdjustLoadSlot { slot_idx },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::VideoAdjustSaveSlot {
                                    slot_idx,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::VideoAdjustSaveSlot { slot_idx },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SeekToStartAndPlay => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SeekToStartAndPlay,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::TogglePlay => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::TogglePlay,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleMute => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleMute,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::AdvanceAbRepeat => {
                                    send_native_output_event(&ui_event_tx, event_epoch, NativeVideoOutputEvent::AdvanceAbRepeat);
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleLoop => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleLoop,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleContinuous => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleContinuous,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::FinishVolumeDrag { volume, source_epoch: origin } => {
                                    send_native_output_event(&ui_event_tx, origin, NativeVideoOutputEvent::FinishVolumeDrag { volume });
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetVolume {
                                    volume,
                                    persist,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetVolume { volume, persist },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetVideoAdjustments {
                                    adjustments,
                                    persist,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetVideoAdjustments {
                                            adjustments,
                                            persist,
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::RequestVideoScaleSettings {
                                    filter,
                                    smoothing_percent,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::RequestVideoScaleSettings {
                                            filter,
                                            smoothing_percent,
                                        },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetVideoAnime4kBudget { budget } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetVideoAnime4kBudget { budget },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::RemeasureVideoAnime4k => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::RemeasureVideoAnime4k,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetPlaybackSpeed {
                                    speed,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetPlaybackSpeed { speed },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::StepPlaybackSpeed { delta } => {
                                    send_native_output_event(&ui_event_tx, event_epoch,
                                        NativeVideoOutputEvent::StepPlaybackSpeed { delta });
                                }
                                crate::video::native_presenter::NativeOverlayCommand::CopyFrameToClipboard => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::CopyFrameToClipboard,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::FrameStep {
                                    direction,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::FrameStep { direction },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::AddBookmarkCurrent => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::AddBookmarkCurrent,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::AddBookmarkAt {
                                    target_secs,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::AddBookmarkAt { target_secs },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetPinCurrent { clicked_secs } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetPinCurrent { clicked_secs },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetPinAt {
                                    target_secs,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetPinAt { target_secs },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::JumpMarker {
                                    next,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::JumpMarker { next },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SaveFrameToFile => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SaveFrameToFile,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetBookmarkTitle {
                                    id,
                                    title,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetBookmarkTitle { id, title },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::DeleteBookmark {
                                    id,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::DeleteBookmark { id },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::DeletePin => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::DeletePin,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::BulkAddBookmarks {
                                    entries,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::BulkAddBookmarks { entries },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ExportBookmarksToClipboard {
                                    seconds_only,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ExportBookmarksToClipboard { seconds_only },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ClearAllBookmarksForCurrent => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ClearAllBookmarksForCurrent,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::OpenExternalUrl {
                                    url,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::OpenExternalUrl { url },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::SetRating {
                                    stars,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::SetRating { stars },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleTag {
                                    name,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleTag { name },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::AddTag {
                                    name,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::AddTag { name },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::RemoveTag {
                                    name,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::RemoveTag { name },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::OpenTagViewForTag {
                                    name,
                                } => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::OpenTagViewForTag { name },
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleAudioEffects => {
                                    send_native_output_event(&ui_event_tx, event_epoch, NativeVideoOutputEvent::ToggleAudioEffects);
                                }
                                crate::video::native_presenter::NativeOverlayCommand::ToggleNormalize => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::ToggleNormalize,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::DisableNormalize => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::DisableNormalize,
                                    );
                                }
                                crate::video::native_presenter::NativeOverlayCommand::CancelNormalizeScan => {
                                    send_native_output_event(
                                        &ui_event_tx,
                                        event_epoch,
                                        NativeVideoOutputEvent::CancelNormalizeScan,
                                    );
                                }
                            }
                        }
                        Some(outcome)
                    }
                    Err(err) => {
                        crate::logger::log(format!(
                            "[native-video] overlay input render failed: {err}"
                        ));
                        #[cfg(feature = "test-script")]
                        for envelope in &native_event_envelopes {
                            if let Some(metadata) = envelope.smoke_metadata {
                                native_ui_smoke::record_render_failure(
                                    metadata,
                                    format!("native mouse overlay input failed: {err}"),
                                );
                            }
                        }
                        return Err(err.into());
                    }
                };
                let overlay_routing = overlay_outcome
                    .as_ref()
                    .map_or_else(Default::default, |outcome| outcome.routing);
                publish_native_overlay_input_routing(
                    &ui_event_tx,
                    source.source_epoch,
                    &mut published_overlay_input_routing,
                    overlay_routing,
                );
                for (event_index, event) in native_events.iter().enumerate() {
                    let overlay_forwards = overlay_outcome.as_ref().map_or_else(
                        || overlay_routing.should_forward_to_ui(event),
                        |outcome| outcome.should_forward_to_ui(event_index, event),
                    );
                    // A raw XButton release terminates an App-owned hold. Once its window
                    // generation/epoch passed the render gate it must survive a later overlay
                    // ownership change; an unmatched release is inert in App.
                    let should_forward =
                        native_window_event_should_forward_to_app(event, overlay_forwards);
                    if mouse_seek_trace_enabled
                        && let Some(envelope) = native_event_envelopes.get(event_index)
                    {
                        crate::mouse_seek_debug::log_render_disposition(envelope, should_forward);
                    }
                    if should_forward {
                        send_native_output_event(
                            &ui_event_tx,
                            source.source_epoch,
                            NativeVideoOutputEvent::Window(event.clone()),
                        );
                    }
                }
                #[cfg(feature = "test-script")]
                {
                    let geometry = presenter.ui_smoke_canvas_geometry();
                    let geometry_version = ui_smoke_geometry_version.ok_or_else(|| {
                        "native mouse render completed without a committed UI observation"
                            .to_string()
                    })?;
                    for (event_index, envelope) in native_event_envelopes.iter().enumerate() {
                        if let Some(metadata) = envelope.smoke_metadata {
                            let (input_kind, event_x, event_y) = match &envelope.event {
                                native_window::NativeVideoWindowEvent::MouseMove(mouse) => (
                                    native_ui_smoke::NativeUiSmokeInputKind::MouseMove,
                                    mouse.x,
                                    mouse.y,
                                ),
                                native_window::NativeVideoWindowEvent::MouseButton(button)
                                    if button.button
                                        == native_window::NativeVideoMouseButton::Left =>
                                {
                                    (
                                        if button.down {
                                            native_ui_smoke::NativeUiSmokeInputKind::LeftButtonDown
                                        } else {
                                            native_ui_smoke::NativeUiSmokeInputKind::LeftButtonUp
                                        },
                                        button.x,
                                        button.y,
                                    )
                                }
                                _ => {
                                    native_ui_smoke::record_render_failure(
                                        metadata,
                                        "tagged native mouse event had an unsupported render-tail kind",
                                    );
                                    continue;
                                }
                            };
                            let (pointer_released, drag_latches_released) =
                                presenter.ui_smoke_pointer_release_state();
                            native_ui_smoke::record_render_receipt(
                                metadata,
                                native_ui_smoke::NativeUiSmokeRenderReceipt {
                                    output: ui_smoke_render_publisher.output_id(),
                                    actual_source_epoch: source.source_epoch,
                                    generation: cur_generation,
                                    placement: cur_placement,
                                    owner_hwnd: cur_owner_hwnd,
                                    presenter_hwnd: cur_presenter_hwnd,
                                    geometry,
                                    geometry_version,
                                    raw_forwarded: native_window_event_should_forward_to_app(
                                        &envelope.event,
                                        overlay_outcome.as_ref().map_or_else(
                                            || {
                                                overlay_routing
                                                    .should_forward_to_ui(&envelope.event)
                                            },
                                            |outcome| {
                                                outcome.should_forward_to_ui(
                                                    event_index,
                                                    &envelope.event,
                                                )
                                            },
                                        ),
                                    ),
                                    source: envelope.source,
                                    event_x,
                                    event_y,
                                    input_kind,
                                    event_count: native_event_envelopes.len(),
                                    pointer_released,
                                    drag_latches_released,
                                },
                            );
                        }
                    }
                }
                last_overlay_tick = Instant::now();
            } else if !presenter_hidden
                && (perf_visibility_changed
                    || presenter.overlay_needs_render()
                    || presenter.overlay_repaint_due(Instant::now())
                    || (source.clock.is_seeking()
                        && last_overlay_tick.elapsed() >= Duration::from_millis(50))
                    || (presenter.overlay_wants_periodic_tick()
                        && last_overlay_tick.elapsed() >= Duration::from_millis(250)))
            {
                match presenter.tick_overlay_video_state(
                    source.clock.now_secs(),
                    native_marker_selection_position(&source.clock, &source.user_seek_coalesce),
                    f64::from_bits(source.duration_secs_bits.load(Ordering::Acquire)),
                    source.clock.is_playing(),
                    source.clock.volume(),
                    source.clock.is_muted(),
                    source.clock.limiter_ceiling_hit_seq(),
                    source.clock.playback_speed(),
                    source.frame_step_active.load(Ordering::Acquire),
                    source.clock.is_seeking(),
                    source.clock.current_seek_serial(),
                ) {
                    Ok(outcome) => {
                        #[cfg(feature = "test-script")]
                        let _ = publish_ui_smoke_inventory(
                            &ui_smoke_render_publisher,
                            &presenter,
                            source.source_epoch,
                            cur_generation,
                            cur_placement,
                            cur_owner_hwnd,
                            cur_presenter_hwnd,
                        )?;
                        publish_native_overlay_input_routing(
                            &ui_event_tx,
                            source.source_epoch,
                            &mut published_overlay_input_routing,
                            outcome.routing,
                        );
                        sync_hud_regions(&window_pump, cur_generation, &presenter, &outcome);
                        for command in outcome.commands {
                            send_native_overlay_command(
                                &ui_event_tx,
                                source.source_epoch,
                                cur_generation,
                                command,
                            );
                        }
                    }
                    Err(err) => {
                        return Err(
                            format!("[native-video] overlay tick render failed: {err}").into()
                        );
                    }
                }
                last_overlay_tick = Instant::now();
            }

            startup_timeline.enter(StartupStage::Receive);
            sync_native_source_seek_serial(&mut source);
            let clock_serial = source.clock.current_seek_serial();
            let mut latest_hidden_frame: Option<VideoFrame> = None;
            if presenter_hidden {
                // A hidden presenter has no display pacing consumer. Applying the visible queue cap
                // here fills both source.queue and decoder video_tx, preventing the video decoder
                // from reaching demux EOF while audio and the wall clock keep advancing. Drain every
                // frame already available and reduce the batch to the newest valid frame; the typed
                // Hidden state remains the sole long-lived owner.
                drain_hidden_available_frames(
                    &mut source.queue,
                    &source.video_rx,
                    &mut hidden_frame_scratch,
                );
                for frame in hidden_frame_scratch.drain(..) {
                    startup_timeline.mark(StartupMilestone::FirstReceive);
                    if frame.seek_serial < clock_serial {
                        native_reset_unpresented_frame(frame);
                        continue;
                    }
                    if frame.seek_serial > source.last_seen_serial {
                        if let Some(previous) = latest_hidden_frame.take() {
                            native_reset_unpresented_frame(previous);
                        }
                        source.last_seen_serial = frame.seek_serial;
                        source.first_frame_event_last_epoch = None;
                        source.pending_first_frame_event = None;
                        source.last_present_source_pts = None;
                    }
                    if let Some(previous) = latest_hidden_frame.replace(frame) {
                        native_reset_unpresented_frame(previous);
                    }
                }
            } else {
                receive_native_visible_frames(&mut source, &mut startup_timeline);
            }
            if let Some(frame) = latest_hidden_frame {
                debug_assert!(presenter_hidden);
                debug_assert!(source.queue.is_empty());
                source.queue.push_back(frame);
            }
            if complete_video_output_tail(
                &source.clock,
                &source.video_rx,
                source.queue.len(),
                false,
            ) {
                source.engine_event_tx.wake_ui();
            }

            // 音声のみ native シェル (Inc 6 ②-1): 待つべき映像 first frame が存在しないので
            // 常に false。動画経路は従来どおり first-frame event の到達で判定する。
            let waiting_for_first_frame = !config.audio_only
                && source.first_frame_event_last_epoch != Some(source.last_seen_serial);
            if crate::perf::is_enabled()
                && last_source_state_probe.elapsed() >= Duration::from_secs(1)
            {
                last_source_state_probe = Instant::now();
                crate::perf::event(
                    "native_presenter",
                    "source_state",
                    None,
                    0,
                    &[
                        (
                            "source_epoch",
                            serde_json::Value::from(source.source_epoch as i64),
                        ),
                        (
                            "clock_serial",
                            serde_json::Value::from(source.clock.current_seek_serial() as i64),
                        ),
                        (
                            "last_seen_serial",
                            serde_json::Value::from(source.last_seen_serial as i64),
                        ),
                        (
                            "playing",
                            serde_json::Value::from(source.clock.is_playing()),
                        ),
                        (
                            "seeking",
                            serde_json::Value::from(source.clock.is_seeking()),
                        ),
                        (
                            "waiting_for_first_frame",
                            serde_json::Value::from(waiting_for_first_frame),
                        ),
                        (
                            "presenter_hidden",
                            serde_json::Value::from(presenter_hidden),
                        ),
                        (
                            "source_queue_len",
                            serde_json::Value::from(source.queue.len() as i64),
                        ),
                        (
                            "video_rx_len",
                            serde_json::Value::from(source.video_rx.len() as i64),
                        ),
                        (
                            "displayed_seq",
                            serde_json::Value::from(
                                source.displayed_frame_seq.load(Ordering::Acquire) as i64,
                            ),
                        ),
                    ],
                );
            }
            if visible_video_loop_action(
                presenter_hidden,
                source.clock.is_playing(),
                source.clock.is_seeking(),
                waiting_for_first_frame,
            ) == VisibleVideoLoopAction::RefreshSettledResizeThenIdle
            {
                startup_timeline.enter(if presenter_hidden {
                    StartupStage::WaitHidden
                } else {
                    StartupStage::WaitPaused
                });
                source.last_present_wall = None;
                source.last_present_source_pts = None;
                refresh_settled_resize_if_due(
                    &mut presenter,
                    &mut frame_output,
                    config.sync_interval,
                );
                // message 対応待機: 一時停止中でもリサイズ等のメッセージで即起床する。
                std::thread::sleep(Duration::from_millis(8));
                continue;
            }

            startup_timeline.enter(StartupStage::Select);
            let (latest_renderable, late_drop_delta, now) = select_native_frame_candidate(
                &mut source,
                presenter_hidden,
                waiting_for_first_frame,
                &mut startup_timeline,
            );
            let decoder_ahead = native_decoder_is_ahead(&source);

            // A decoded frame naturally applies a settled resize through present().
            // Otherwise, re-present the one typed Visible frame exactly once.
            if latest_renderable.is_none() && !presenter_hidden {
                refresh_settled_resize_if_due(
                    &mut presenter,
                    &mut frame_output,
                    config.sync_interval,
                );
            }

            let mut desired_scale_present = None;
            if !presenter_hidden && let Some(frame) = latest_renderable.as_ref() {
                startup_timeline.enter(StartupStage::ScalePresent);
                let scale_present_t0 = Instant::now();
                if source.video_scale_state.has_desired() {
                    startup_timeline.mark_at(StartupMilestone::FirstPresentCall, scale_present_t0);
                }
                match present_desired_video_scale_for_frame(
                    &mut presenter,
                    &mut source.video_scale_state,
                    frame,
                    source.source_epoch,
                    config.sync_interval,
                ) {
                    DesiredVideoScalePresent::Presented { request, outcome } => {
                        startup_timeline
                            .mark_at(StartupMilestone::FirstPresentCall, scale_present_t0);
                        startup_timeline.presented(&outcome);
                        finish_video_scale_commit(
                            &presenter,
                            &ui_event_tx,
                            source.source_epoch,
                            request,
                            &mut cur_scale_filter,
                            &mut cur_downscale_smoothing_percent,
                            &mut cur_anime4k_variant,
                        );
                        desired_scale_present = Some((outcome, scale_present_t0));
                    }
                    DesiredVideoScalePresent::None | DesiredVideoScalePresent::Rejected => {}
                }
            }

            if let Some(frame) = latest_renderable {
                let pts = frame.pts_secs;
                let serial = frame.seek_serial;
                if presenter_hidden {
                    startup_timeline.enter(StartupStage::WaitHidden);
                    // Inc 7 hidden presenter (consume-and-hold): present() は呼ばず、選択した
                    // フレームを hold するだけ。ただし **present 成功時と同じ再生状態 bookkeeping**
                    // (last_displayed_pts_bits / displayed_frame_seq / first_presented /
                    // FirstFrameReady / seek override clear) は続ける。でないと音声モード中に
                    // seek すると engine が映像 FirstFrameReady 待ちで Buffering 固着する。
                    // 通常 present / 初回公開と同じ transport 通知 helper を使う。
                    // The hidden path takes every delivered frame, so none is left ahead.
                    let first_hidden_present_for_source = publish_native_frame_readiness(
                        &mut source,
                        serial,
                        pts,
                        false,
                        &first_presented_out,
                    );
                    // Inc 7 (音声モード連続再生 EOF): source-swap 直後は navigation preview
                    // (「プレビュー未保存 - 再生準備中...」+ 最小 HUD) が被さっている。通常 present の
                    // Ok アームは初フレーム present 時にこれの clear を予約するが、hidden 中は present を
                    // 通らないので clear されず、exit で presenter を表示した瞬間に stale な preview が
                    // 見える (実機 FB 2026-07-04: ×ボタンだけ + 「再生準備中」)。hidden では window が
                    // 隠れていて旧 source を一瞬晒す compositor pass の心配が無いので、新 source の初
                    // hold フレームで即クリアする (通常 present 経路の clear 予約はそのまま)。
                    if first_hidden_present_for_source {
                        pending_navigation_preview_clear_at = None;
                        presenter.set_overlay_navigation_preview(None);
                    }
                    // 最新フレームを typed Hidden state が 1 枚だけ所有する。
                    presenter.diagnostic_hidden_hold(&frame, source.source_epoch);
                    frame_output.hold_hidden(frame);
                    if complete_video_output_tail(
                        &source.clock,
                        &source.video_rx,
                        source.queue.len(),
                        false,
                    ) {
                        source.engine_event_tx.wake_ui();
                    }
                    continue;
                }
                let (present_result, present_t0) = match desired_scale_present {
                    Some((outcome, started)) => (Ok(outcome), started),
                    None => {
                        startup_timeline.enter(StartupStage::Present);
                        startup_timeline.mark(StartupMilestone::FirstPresentCall);
                        let started = Instant::now();
                        (presenter.present(&frame, config.sync_interval), started)
                    }
                };
                match present_result {
                    Ok(outcome) => {
                        let completion = NativePresentCompletion::new(
                            outcome,
                            present_t0,
                            late_drop_delta,
                            decoder_ahead,
                            source.source_epoch,
                            serial,
                        );
                        let copy_fence_value = completion.outcome.copy_fence_value;
                        completion.publish(
                            &frame,
                            &mut source,
                            &mut presenter,
                            &mut startup_timeline,
                            &requested_source_epoch,
                            &first_presented_out,
                            &mut pending_navigation_preview_clear_at,
                            &mut first_present_probe_logged,
                            &mut last_summary_log,
                            &mut last_present_log,
                            run_started,
                            trace_every_present,
                            config.sync_interval,
                            frame_output.retire_len(),
                        );
                        // The displayed frame becomes the sole reusable Visible frame.
                        // Its predecessor moves to the disposal-only retire queue.
                        frame_output.commit_presented(frame, copy_fence_value);
                        frame_output.retire_completed(presenter.copy_fence_completed_value());
                    }
                    Err(err) => {
                        discard_failed_native_present(frame, &err);
                        startup_timeline.enter(StartupStage::WaitPresentFailure);
                        std::thread::sleep(Duration::from_millis(16));
                    }
                }
            } else {
                startup_timeline.enter(if source.queue.is_empty() {
                    StartupStage::WaitFrame
                } else {
                    StartupStage::WaitClock
                });
                let wait_ms = if config.audio_only {
                    // 音声のみ native シェル (Inc 6 ②-1): 映像フレームが永久に来ないので、
                    // frame pacing 用の 1ms スピンではなく HUD periodic tick (250ms) に十分な
                    // 16ms で休む。HWND message pump は独立 owner thread が継続するため、
                    // render のこの待機が mouse/resize dispatch を止めることはない。
                    16u64
                } else {
                    let speed = source.clock.playback_speed().max(clock::MIN_PLAYBACK_SPEED);
                    source
                        .queue
                        .front()
                        .map(|front| {
                            (((front.pts_secs - now) / speed) * 500.0).clamp(1.0, 8.0) as u64
                        })
                        .unwrap_or(1)
                };
                // message 対応待機: フレーム待ちのアイドル中でもリサイズ等のメッセージで
                // 即起床し、presenter ループが素早く WM を処理できるようにする。
                std::thread::sleep(Duration::from_millis(wait_ms));
            }
            if complete_video_output_tail(
                &source.clock,
                &source.video_rx,
                source.queue.len(),
                false,
            ) {
                source.engine_event_tx.wake_ui();
            }
        }

        Ok(())
    })();
    finish_native_output_loop(loop_result, || {
        frame_output.clear_current();
        frame_output.retire_completed(presenter.copy_fence_completed_value());
        emit_native_vram_trace(
            "native_presenter_exit_begin",
            "before_exit_drain",
            &source,
            &presenter,
            frame_output.retire_len(),
        );
        native_drain_unpresented_queue(&mut source.queue);
        emit_native_vram_trace(
            "native_presenter_exit_after_drain",
            "after_exit_drain",
            &source,
            &presenter,
            frame_output.retire_len(),
        );
        source.present_stats.emit_summary(run_started.elapsed());
        crate::logger::log(format!(
            "[native-video] startup probe summary: probes={} first_present_logged={}",
            startup_probe_count, first_present_probe_logged
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "native_presenter",
                "startup_probe_summary",
                None,
                0,
                &[
                    (
                        "probes",
                        serde_json::Value::from(startup_probe_count as i64),
                    ),
                    (
                        "first_present_logged",
                        serde_json::Value::from(first_present_probe_logged),
                    ),
                ],
            );
        }
        first_presented_out.store(false, Ordering::Release);
        emit_native_vram_trace(
            "native_presenter_before_destroy",
            "before_render_drop",
            &source,
            &presenter,
            frame_output.retire_len(),
        );
        window_pump.shutdown(cur_window_request.saturating_add(1));
        presenter.detach();
        crate::logger::log("[native-video] fullscreen presenter stopped".to_string());
    })
}

/// `future_frames` キューの最大長。decoder の `video_tx` (= 24) と揃える。
/// 1080p RGBA で 24 × ~8MB = 192MB 程度 (CPU 経路の上限)。GPU 経路では
/// 1 frame ≈ HANDLE+メタのみで実コストは無視できる。decoder の burst-stall
/// パターン (~400ms) + HDD random read (~100-300ms) を ~800ms buffer で
/// 吸収して UI tick の空振りを抑える (Phase 8.J)。
pub(crate) const MAX_RENDER_QUEUE: usize = 24;
/// presenter 側 `source.queue` の最大長 (Codex 助言、2026-05-15)。旧コードは
/// `video_rx.try_recv()` を空になるまで drain して queue に積み込んでいたため、
/// 高負荷 / pool exhausted 時に queue が 23 まで肥大化 → present_retire / shared
/// pool / cache 合算で adapter memory が枯渇し wgpu OOM していた。queue を 8 で
/// cap し、超えたら decoder 側に back-pressure を返す (= video_tx (cap=8) が満杯に
/// なって decoder が `try_send` 失敗 → 古い frame を drop して新 frame に置換)。
/// 30fps で約 270ms 分 = pacing 上は十分。これは visible の display pacing 専用で、
/// hidden は EOF まで decoder を進めるため全件 drain する。
#[cfg(windows)]
const MAX_NATIVE_SOURCE_QUEUE: usize = 8;
const FRAME_STEP_NO_PENDING_SEQ: u64 = u64::MAX;
const USER_SEEK_REISSUE_AFTER: std::time::Duration = std::time::Duration::from_millis(250);
/// Add only the actual Ready device buffer; fallback and lost outputs carry no extra delay.
fn eof_drain_quiet_duration(clock: &AvClock) -> std::time::Duration {
    let device_duration = clock
        .audio_output_request
        .get()
        .map(|request| request.ready_device_buffer_duration())
        .unwrap_or_default();
    EOF_DRAIN_QUIET_DURATION + device_duration
}

/// The former EOF drain rule was three 16 ms UI ticks.
const EOF_DRAIN_QUIET_DURATION: std::time::Duration = std::time::Duration::from_millis(48);
const EOF_DRAIN_AUDIO_QUIET_TOL: f64 = 0.020;

fn merge_next_wake(next: &mut Option<std::time::Duration>, candidate: Option<std::time::Duration>) {
    if let Some(candidate) = candidate {
        *next = Some(next.map_or(candidate, |previous| previous.min(candidate)));
    }
}

fn position_deadline(
    current_secs: f64,
    target_secs: f64,
    playback_speed: f64,
) -> Option<std::time::Duration> {
    let remaining = target_secs - current_secs;
    if !remaining.is_finite() || remaining <= 0.0 {
        return None;
    }
    Some(std::time::Duration::from_secs_f64(
        remaining / playback_speed.max(clock::MIN_PLAYBACK_SPEED),
    ))
}

fn eof_drain_observed_deadline(
    clock: &AvClock,
    known_duration_secs: Option<f64>,
    current_secs: f64,
    video_frames_queued: usize,
    avg_fps: f64,
) -> Option<std::time::Duration> {
    let speed = clock.playback_speed().max(clock::MIN_PLAYBACK_SPEED);
    let media_remaining = known_duration_secs
        .filter(|duration| duration.is_finite())
        .map(|duration| (duration - current_secs).max(0.0))
        .unwrap_or(0.0);
    // processed is already post-time-stretch wall time. raw/tx and media/video positions are
    // still source-media time, so only those components are divided by playback speed.
    let audio_remaining = clock.audio_processed_secs().max(0.0)
        + (clock.audio_raw_pending_secs().max(0.0) + clock.audio_tx_queued_secs().max(0.0)) / speed;
    let fps = if avg_fps.is_finite() && avg_fps > 1.0 {
        avg_fps
    } else {
        30.0
    };
    let queued_video_remaining = video_frames_queued as f64 / fps / speed;
    let remaining = (media_remaining / speed)
        .max(audio_remaining)
        .max(queued_video_remaining);
    (remaining > 0.0).then(|| std::time::Duration::from_secs_f64(remaining))
}

#[derive(Debug, Default)]
struct UserSeekCoalesceState {
    pending_target_secs: Option<f64>,
    last_issued: Option<IssuedUserSeek>,
}

#[derive(Clone, Copy, Debug)]
struct IssuedUserSeek {
    target_secs: f64,
    serial: u64,
    at: std::time::Instant,
    displayed_seq: u64,
}

fn user_seek_ready_to_issue(
    state: &UserSeekCoalesceState,
    is_seeking: bool,
    displayed_seq: u64,
    now: std::time::Instant,
) -> bool {
    !is_seeking
        || displayed_seq > state.last_issued.map_or(0, |issued| issued.displayed_seq)
        || state
            .last_issued
            .is_some_and(|issued| now.duration_since(issued.at) >= USER_SEEK_REISSUE_AFTER)
}

fn frame_step_base_secs(
    pending_step_base: Option<f64>,
    last_displayed_pts: Option<f64>,
    current_position: f64,
) -> f64 {
    pending_step_base
        .or(last_displayed_pts)
        .unwrap_or(current_position)
        .max(0.0)
}

fn frame_step_interval_secs(avg_fps: f64) -> f64 {
    if avg_fps.is_finite() && avg_fps > 1.0 {
        (1.0 / avg_fps).clamp(1.0 / 1000.0, 1.0)
    } else {
        1.0 / 30.0
    }
}

fn frame_step_seek_start_secs(base: f64, avg_fps: f64, direction: i32) -> f64 {
    let frame_interval = frame_step_interval_secs(avg_fps);
    let scan_back_secs = if direction < 0 {
        (frame_interval * 1.25).clamp(0.002, 0.25)
    } else {
        (frame_interval * 8.0).clamp(0.050, 1.0)
    };
    (base - scan_back_secs).max(0.0)
}

fn frame_step_waiting_for_display(
    pending_step_base: Option<f64>,
    issued_display_seq: u64,
    current_display_seq: u64,
) -> bool {
    pending_step_base.is_some()
        && issued_display_seq != FRAME_STEP_NO_PENDING_SEQ
        && issued_display_seq == current_display_seq
}

fn eof_freeze_position(known_duration_secs: Option<f64>, current_secs: f64) -> f64 {
    known_duration_secs
        .filter(|duration| *duration > 0.0)
        .unwrap_or_else(|| current_secs.max(0.0))
}

impl VideoPlayer {
    #[cfg(all(test, windows))]
    pub(crate) fn with_disconnected_opens_for_test<T>(f: impl FnOnce() -> T) -> (T, Vec<bool>) {
        let (result, opens) = Self::with_disconnected_open_snapshots_for_test(f);
        (
            result,
            opens
                .into_iter()
                .map(|open| open.native_output.is_some())
                .collect(),
        )
    }

    #[cfg(all(test, windows))]
    pub(crate) fn with_disconnected_open_snapshots_for_test<T>(
        f: impl FnOnce() -> T,
    ) -> (T, Vec<VideoOpenSnapshotForTest>) {
        struct Reset;
        impl Drop for Reset {
            fn drop(&mut self) {
                DISCONNECTED_VIDEO_OPENS.with(|opens| *opens.borrow_mut() = None);
            }
        }
        DISCONNECTED_VIDEO_OPENS.with(|opens| {
            assert!(opens.borrow().is_none(), "nested disconnected open scope");
            *opens.borrow_mut() = Some(Vec::new());
        });
        let _reset = Reset;
        let result = f();
        let opens = DISCONNECTED_VIDEO_OPENS.with(|opens| opens.borrow_mut().take().unwrap());
        (result, opens)
    }

    #[cfg(all(test, windows))]
    pub(crate) fn mark_native_presenter_closed_for_test(&self) {
        self.native_output
            .as_ref()
            .expect("fixture native output")
            .mark_closed_for_test();
    }

    #[cfg(all(test, windows))]
    pub(crate) fn mark_native_output_faulted_for_test(&self) {
        self.native_output
            .as_ref()
            .expect("fixture native output")
            .mark_faulted_for_test();
    }

    #[cfg(all(test, windows))]
    pub(crate) fn native_output_identity_for_test(&self) -> Option<usize> {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::identity_for_test)
    }

    #[cfg(all(test, windows))]
    pub(crate) fn native_output_lifetime_for_test(&self) -> std::sync::Weak<AtomicBool> {
        Arc::downgrade(&self.native_output.as_ref().expect("fixture output").faulted)
    }
    /// ParkedLive teardown の resume 保存テスト用。worker / native HWND を起動しない。
    #[cfg(test)]
    pub(crate) fn disconnected_for_test(path: PathBuf, position_secs: f64) -> Self {
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new(1.0, seek_serial.clone()));
        clock.set_paused_position(position_secs);
        let engine = Arc::new(Mutex::new(EngineActor::new(
            OpenOptions {
                initial_volume: 1.0,
                autoplay: false,
                ..Default::default()
            },
            seek_serial,
            clock.clone(),
        )));
        let engine_state_atomic = engine.lock().unwrap().published_state_handle();
        let ui_wake = Arc::new(VideoUiWake::default());
        let (raw_engine_event_tx, engine_event_rx) = crossbeam_channel::bounded(8);
        let engine_event_tx = EngineEventSender::new(raw_engine_event_tx, Arc::clone(&ui_wake));
        Self {
            media_identity: NEXT_MEDIA_IDENTITY.fetch_add(1, Ordering::Relaxed),
            deinterlace_control: Arc::new(DeinterlaceControl::new(
                crate::settings::VideoDeinterlaceMode::Auto,
            )),
            path,
            ui_wake,
            clock,
            engine,
            engine_state_atomic,
            engine_event_tx,
            engine_event_rx,
            info_event_emitted: false,
            first_frame_event_last_epoch: None,
            displayed_frame_seq: Arc::new(AtomicU64::new(0)),
            last_displayed_pts_bits: Arc::new(AtomicU64::new(position_secs.to_bits())),
            frame_step_base_bits: AtomicU64::new(f64::NAN.to_bits()),
            frame_step_active: Arc::new(AtomicBool::new(false)),
            frame_step_issued_display_seq: AtomicU64::new(FRAME_STEP_NO_PENDING_SEQ),
            frame_jump: Mutex::new(None),
            #[cfg(windows)]
            duration_secs_bits: Arc::new(AtomicU64::new(0.0_f64.to_bits())),
            #[cfg(windows)]
            seek_strip_material_availability: AtomicU8::new(0),
            decoder_dropped_full_count: Arc::new(AtomicU64::new(0)),
            ui_dropped_past_count: AtomicU64::new(0),
            cancel: Arc::new(AtomicBool::new(true)),
            decode: dummy_decode_handles(),
            video_output: VideoOutputState::Inactive,
            audio: None,
            #[cfg(windows)]
            dsp_handoff: Mutex::new(LocalDspAcquisition::Idle),
            info: None,
            audio_track_selection: None,
            audio_track_open_notice: Mutex::new(None),
            last_saved_audio_track_generation: AtomicU64::new(0),
            error: None,
            thumb_worker: None,
            remote_seek_thumbnail_request: Mutex::new(None),
            future_frames: std::collections::VecDeque::new(),
            pending_resume_secs: None,
            last_seen_seek_serial: 0,
            loop_enabled: AtomicBool::new(false),
            loop_target_bits: AtomicU64::new(0),
            playback_moves: Mutex::new(playback_moves::PlaybackMoves::default()),
            ab_repeat: Mutex::new(AbRepeatState::Off),
            eof_loop_quiet_since: None,
            seek_inflight_since: None,
            seek_eof_stuck_since: None,
            user_seek_coalesce: Arc::new(Mutex::new(UserSeekCoalesceState::default())),
            #[cfg(windows)]
            gpu_latest: None,
            #[cfg(windows)]
            native_output: None,
            #[cfg(windows)]
            native_hover_thumbnail_request: Mutex::new(None),
            #[cfg(windows)]
            native_hover_thumbnail_sent_key: Mutex::new(None),
            #[cfg(windows)]
            dynamic: Arc::new(crate::video::decoder::VideoDynamicState::default()),
            audio_diagnostics: Arc::new(crate::video::audio_diagnostics::AudioDiagnostics::new(
                std::time::Instant::now(),
            )),
        }
    }

    #[cfg(test)]
    pub(crate) fn stream_ready_disconnected_for_test(path: PathBuf) -> Self {
        let mut player = Self::disconnected_for_test(path, 0.0);
        player.decode.video_tap =
            crate::video::stream::video_tap::VideoTapController::connected_without_frames_for_test(
            );
        player.audio =
            Some(crate::video::audio::AudioOutput::connected_without_output_for_test(48_000));
        #[cfg(windows)]
        {
            player.native_output = Some(NativeVideoOutput::disconnected_for_test());
        }
        player.info = Some(VideoInfo {
            lyrics_embedded: None,
            width: 640,
            height: 360,
            duration_secs: 30.0,
            timeline_origin_secs: 0.0,
            video_codec: "h264".to_owned(),
            video_decoder: "test".to_owned(),
            d3d11va_supported: false,
            d3d11va_config: String::new(),
            orientation: crate::video::display_metadata::VideoOrientation::IDENTITY,
            spherical_mapping: None,
            stereo_layout: crate::video::spherical_metadata::VideoStereoLayout::Mono,
            audio_codec: Some("aac".to_owned()),
            audio_bit_rate_bps: 128_000,
            has_audio: true,
            audio_tracks: vec![decoder::AudioTrackInfo {
                stream_index: 1,
                ordinal: 1,
                language: None,
                title: None,
                codec: "aac".to_owned(),
                channels: Some(2),
                sample_rate: Some(48_000),
                disposition_default: true,
                start_secs: None,
                end_secs: None,
            }],
            default_audio_stream_index: Some(1),
            opened_audio_stream_index: Some(1),
            open_notice: None,
            has_video: true,
            hw_decode_active: false,
            gpu_path_active: false,
            dynamic: Arc::new(crate::video::decoder::VideoDynamicState::default()),
            title: None,
            album: None,
            artist: None,
            original_url: None,
            description: None,
            avg_fps: 30.0,
            fps_num: 30,
            fps_den: 1,
            bit_rate_bps: 1_000_000,
            chapters: Vec::new(),
            sar_num: 1,
            sar_den: 1,
        });
        player
    }

    #[cfg(test)]
    pub(crate) fn video_only_disconnected_for_test(path: PathBuf) -> Self {
        let mut player = Self::stream_ready_disconnected_for_test(path);
        player.audio = None;
        player.info.as_mut().unwrap().has_audio = false;
        player
    }

    #[cfg(test)]
    pub(crate) fn loading_resume_disconnected_for_test(
        path: PathBuf,
        resume: crate::settings::VideoResumePosition,
        autoplay: bool,
    ) -> (
        Self,
        crossbeam_channel::Sender<Result<VideoInfo, String>>,
        VideoInfo,
    ) {
        let mut player = Self::stream_ready_disconnected_for_test(path);
        let info = player.info.take().unwrap();
        player.set_last_displayed_pts_for_test(f64::NAN);
        let serial = Arc::new(AtomicU64::new(0));
        player.clock = Arc::new(AvClock::new(1.0, Arc::clone(&serial)));
        player.engine = Arc::new(Mutex::new(EngineActor::new(
            OpenOptions {
                autoplay,
                initial_position_secs: initial_position_for_resume(Some(resume)),
                ..Default::default()
            },
            serial,
            Arc::clone(&player.clock),
        )));
        player.engine_state_atomic = player.engine.lock().unwrap().published_state_handle();
        player.engine.lock().unwrap().begin_loading();
        player.pending_resume_secs = Some(resume);
        let (tx, rx) = crossbeam_channel::bounded(1);
        player.decode.info_rx = rx;
        (player, tx, info)
    }

    #[cfg(test)]
    pub(crate) fn local_ready_disconnected_for_test(path: PathBuf) -> Self {
        let player = Self::stream_ready_disconnected_for_test(path);
        // The generic disconnected fixture is deliberately pre-cancelled. Local
        // ownership tests need a live lifetime token, followed by real shutdown.
        player.cancel.store(false, Ordering::Release);
        player
    }

    #[cfg(all(windows, test))]
    pub(crate) fn install_native_ui_probe_for_test(&mut self) -> NativeUiProbeForTest {
        let (mut output, event_tx) =
            NativeVideoOutput::disconnected_for_test_with_event_sender(Arc::clone(&self.ui_wake));
        let (command_tx, command_rx) = native_command_bus(
            16,
            Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default()),
        );
        output.command_tx = command_tx.clone();
        output.visibility_gate = Arc::new(NativeVideoOutputVisibilityGate::new(
            true,
            command_tx,
            Arc::clone(&output.hwnd),
        ));
        self.native_output = Some(output);
        NativeUiProbeForTest {
            event_tx,
            command_rx,
        }
    }

    /// Publish only the synthetic handle observed by App; no native window is created.
    #[cfg(all(windows, test))]
    pub(crate) fn set_native_presenter_hwnd_for_test(&self, hwnd: u64) {
        self.native_output
            .as_ref()
            .expect("test native output")
            .hwnd
            .store(hwnd, Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn set_opened_audio_stream_for_test(
        &mut self,
        stream_index: usize,
        default_stream_index: usize,
    ) {
        let info = self.info.as_mut().expect("stream-ready test player");
        if !info
            .audio_tracks
            .iter()
            .any(|track| track.stream_index == stream_index)
        {
            info.audio_tracks.push(decoder::AudioTrackInfo {
                stream_index,
                ordinal: info.audio_tracks.len() + 1,
                language: None,
                title: None,
                codec: "aac".to_owned(),
                channels: Some(2),
                sample_rate: Some(48_000),
                disposition_default: false,
                start_secs: None,
                end_secs: None,
            });
        }
        info.opened_audio_stream_index = Some(stream_index);
        info.default_audio_stream_index = Some(default_stream_index);
        self.audio_track_selection = Some(Arc::new(AudioTrackSelection::new(stream_index)));
    }

    #[cfg(test)]
    pub(crate) fn apply_desired_audio_track_for_test(&self) {
        let selection = self
            .audio_track_selection
            .as_ref()
            .expect("audio selection");
        selection.apply(selection.snapshot().desired);
    }

    #[cfg(test)]
    pub(crate) fn fail_desired_audio_track_for_test(&self) {
        let selection = self
            .audio_track_selection
            .as_ref()
            .expect("audio selection");
        selection.fail(
            selection.snapshot().desired,
            AudioTrackSwitchFailureReason::SetupFailed,
        );
    }

    #[cfg(test)]
    pub(crate) fn set_saved_audio_track_open_notice_for_test(&self) {
        *self.audio_track_open_notice.lock().unwrap() =
            Some(audio_track_selection::AudioTrackOpenNotice::SavedTrackUnavailable);
    }

    #[cfg(test)]
    pub(crate) fn set_panorama_metadata_for_test(
        &mut self,
        width: u32,
        height: u32,
        sar_num: u32,
        sar_den: u32,
        orientation: crate::video::display_metadata::VideoOrientation,
        spherical_mapping: Option<crate::video::spherical_metadata::VideoSphericalMapping>,
        stereo_layout: crate::video::spherical_metadata::VideoStereoLayout,
    ) {
        let info = self
            .info
            .as_mut()
            .expect("stream-ready test player must have VideoInfo");
        info.width = width;
        info.height = height;
        info.sar_num = sar_num;
        info.sar_den = sar_den;
        info.orientation = orientation;
        info.spherical_mapping = spherical_mapping;
        info.stereo_layout = stereo_layout;
    }

    #[cfg(test)]
    pub(crate) fn install_marker_thumbnail_worker_for_test(&mut self) {
        self.thumb_worker = Some(thumbnail::ThumbnailWorker::idle_for_marker_test());
    }

    #[cfg(test)]
    pub(crate) fn pending_marker_thumbnail_target_for_test(&self) -> Option<f64> {
        self.thumb_worker
            .as_ref()
            .unwrap()
            .pending_target_for_test()
    }

    #[cfg(test)]
    pub(crate) fn settle_marker_thumbnail_for_test(&self, target: f64, actual: Option<f64>) {
        self.thumb_worker
            .as_ref()
            .unwrap()
            .settle_for_marker_test(target, 0.0, actual);
    }

    #[cfg(test)]
    pub(crate) fn set_last_displayed_pts_for_test(&self, position_secs: f64) {
        self.last_displayed_pts_bits
            .store(position_secs.to_bits(), Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn set_now_playing_metadata_for_test(
        &mut self,
        title: Option<&str>,
        album: Option<&str>,
        artist: Option<&str>,
    ) {
        let info = self
            .info
            .as_mut()
            .expect("metadata test player must be ready");
        info.title = title.map(str::to_owned);
        info.album = album.map(str::to_owned);
        info.artist = artist.map(str::to_owned);
    }

    #[cfg(test)]
    pub(crate) fn mark_eof_for_test(&self, duration_secs: f64) {
        let mut engine = self.engine.lock().unwrap();
        let epoch = engine.current_seek_epoch();
        engine.handle_decoder_event(engine::state::DecoderEvent::EofReached {
            epoch,
            duration_secs,
        });
    }

    #[cfg(test)]
    pub(crate) fn complete_seek_for_test(&self, target_secs: f64) {
        let mut actor = self.engine.lock().unwrap();
        let epoch = actor.current_seek_epoch();
        actor.handle_decoder_event(engine::state::DecoderEvent::SeekCompleted {
            epoch,
            actual_pts: target_secs,
        });
        actor.handle_decoder_event(engine::state::DecoderEvent::FirstFrameReady {
            epoch,
            pts: target_secs,
        });
        actor.handle_audio_event(engine::state::AudioEvent::BufferReady {
            epoch,
            pts: target_secs,
            wall_now: std::time::Instant::now(),
        });
    }

    #[cfg(test)]
    pub(crate) fn consume_post_seek_output_for_test(&self) {
        // Readiness alone does not retire a playing seek's override. Model the
        // first output consumption separately, without a device or presenter.
        self.clock
            .clear_seek_target_override(self.clock.current_seek_serial());
    }

    #[cfg(test)]
    pub(crate) fn complete_frame_step_for_test(&self, base_secs: f64, picture_secs: f64) {
        let info = self
            .info
            .as_ref()
            .expect("frame-step fixture needs metadata");
        let mut actor = self.engine.lock().unwrap();
        let request = self
            .clock
            .take_seek_request()
            .expect("frame-step request must be pending");
        let clock::SeekRequestKind::FrameStep {
            base_secs: requested_base,
            ..
        } = request.kind
        else {
            panic!("expected frame-step request, got {:?}", request.kind);
        };
        assert_eq!(requested_base, base_secs);
        assert_eq!(request.serial, actor.current_seek_epoch());
        let epoch = request.serial;
        actor.handle_decoder_event(engine::state::DecoderEvent::InfoReceived {
            epoch,
            duration_secs: info.duration_secs,
            has_audio: info.has_audio,
            has_video: info.has_video,
        });
        self.set_last_displayed_pts_for_test(picture_secs);
        self.displayed_frame_seq.fetch_add(1, Ordering::Release);
        self.clock.set_paused_position(picture_secs);
        // Simulate presenter publication with the override manually retired.
        // §1.1150's settled-position invariant assumes this; §1.1151 owns
        // reverse steps whose override does not clear.
        self.clock.clear_seek_target_override(epoch);
        actor.handle_decoder_event(engine::state::DecoderEvent::SeekCompleted {
            epoch,
            actual_pts: base_secs,
        });
        actor.handle_decoder_event(engine::state::DecoderEvent::FirstFrameReady {
            epoch,
            pts: picture_secs,
        });
        if info.has_audio {
            actor.handle_audio_event(engine::state::AudioEvent::BufferReady {
                epoch,
                pts: base_secs,
                wall_now: std::time::Instant::now(),
            });
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn configure_native_timing_for_test(
        &mut self,
        position_secs: f64,
        duration_secs: f64,
        playing: bool,
        preparing: bool,
    ) {
        if self.info.is_none() {
            *self = Self::stream_ready_disconnected_for_test(self.path.clone());
        }
        self.native_output = Some(
            NativeVideoOutput::disconnected_for_test_with_event_sender(Arc::clone(&self.ui_wake)).0,
        );
        if let Some(output) = self.native_output.as_ref() {
            output.hwnd.store(0x1234, Ordering::Release);
        }
        if let Some(info) = self.info.as_mut() {
            info.duration_secs = duration_secs;
        }
        self.displayed_frame_seq
            .store((!preparing) as u64, Ordering::Release);
        self.clock.set_playing(false);
        self.clock.set_paused_position(position_secs);
        self.clock.set_playing(playing);
        self.engine_state_atomic.store(
            if preparing {
                engine::actor::state_code::LOADING
            } else if playing {
                engine::actor::state_code::PLAYING
            } else {
                engine::actor::state_code::PAUSED
            },
            Ordering::Release,
        );
    }

    #[cfg(test)]
    pub(crate) fn set_error_for_test(&mut self, error: String) {
        self.error = Some(error);
    }

    #[cfg(test)]
    pub(crate) fn set_position_for_test(&self, position_secs: f64) {
        let was_playing = self.clock.is_playing();
        self.clock.set_playing(false);
        self.clock.set_paused_position(position_secs);
        self.clock.set_playing(was_playing);
    }

    #[cfg(test)]
    pub(crate) fn user_seek_base_secs_for_test(&self) -> f64 {
        self.user_seek_base_secs()
    }

    #[cfg(test)]
    pub(crate) fn freeze_playback_position_for_test(&self) {
        self.clock.freeze_anchor_for_test();
    }

    #[cfg(test)]
    pub(crate) fn set_frozen_position_for_test(&self, position_secs: f64) {
        // set_paused_position replaces the anchor without changing is_playing.
        self.clock.set_paused_position(position_secs);
    }

    /// How many frames of `queued` the presenter takes on this pass, and the one it shows.
    #[cfg(test)]
    pub(crate) fn select_picture_for_test(&self, queued: &[f64]) -> (usize, Option<f64>) {
        let snapshot = self.clock.frame_selection_snapshot();
        let serial = snapshot.serial;
        let candidates: Vec<_> = queued
            .iter()
            .map(|pts_secs| frame_selection::FrameCandidate {
                pts_secs: *pts_secs,
                seek_serial: serial,
            })
            .collect();
        let actions = frame_selection::select_frame_for_present(
            &candidates,
            self.clock.now_secs(),
            serial,
            serial,
            false,
            snapshot.is_seeking,
            clock::DISPLAY_LEAD_TOLERANCE_SECS,
            snapshot.loop_picture_end,
        )
        .actions;
        let shown = actions
            .iter()
            .position(|action| *action == frame_selection::PopAction::Display)
            .map(|index| queued[index]);
        (actions.len(), shown)
    }

    #[cfg(all(test, windows))]
    pub(crate) fn enable_dsp_acquisition_for_test(&mut self) {
        self.audio = Some(self.audio.take().unwrap().with_dsp_chain_for_test(
            audio::AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: Arc::new(dsp::coordinator::DspProcessingCoordinator::default()),
            },
            true,
        ));
    }

    #[cfg(test)]
    pub(crate) fn set_duration_for_test(&mut self, duration_secs: f64) {
        self.info
            .as_mut()
            .expect("test player must have VideoInfo")
            .duration_secs = duration_secs;
    }

    #[cfg(test)]
    pub(crate) fn set_has_video_for_test(&mut self, has_video: bool) {
        self.info
            .as_mut()
            .expect("test player must have VideoInfo")
            .has_video = has_video;
    }

    #[cfg(test)]
    pub(crate) fn set_chapters_for_test(&mut self, starts: &[f64]) {
        if let Some(info) = self.info.as_mut() {
            info.chapters = starts
                .iter()
                .map(|start| decoder::Chapter {
                    start_secs: *start,
                    end_secs: *start,
                    title: None,
                })
                .collect();
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn notify_demux_exhausted_for_test(&self) {
        self.clock.notify_demux_exhausted();
        // These timing fixtures have no running decode/pump workers.
        let serial = self.clock.current_seek_serial();
        self.clock.note_audio_decoded_eos(serial);
        self.clock.begin_audio_tail(serial);
        self.clock.complete_audio_tail(serial);
        self.clock.note_video_decoded_eos(serial);
        self.clock.complete_video_tail(serial);
    }

    #[cfg(all(test, windows))]
    pub(crate) fn backdate_eof_quiet_for_test(&mut self, elapsed: std::time::Duration) {
        self.eof_loop_quiet_since = Some(std::time::Instant::now() - elapsed);
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_audio_processed_secs_for_test(&self, secs: f64) {
        self.clock.set_audio_pump_buf_secs(secs);
    }

    fn repaint_prewake_secs(&self) -> f64 {
        let fps = self.info.as_ref().map(|i| i.avg_fps).unwrap_or(0.0);
        if fps.is_finite() && fps > 1.0 {
            (0.5 / fps).clamp(0.004, 0.020)
        } else {
            0.008
        }
    }

    /// 新しい VideoPlayer を作る。FFmpeg DLL のロードはここで行う (冪等)。
    /// ファイルオープン自体はワーカースレッド内で非同期に行うので、UI スレッドは
    /// ブロックされない。
    ///
    /// `initial_volume` は線形ゲイン (0.0..+18dB 相当)。1.0 超は音声ポンプ側の
    /// 手動 boost として扱う。
    /// `initial_normalize_gain` は既存 `open` 呼び出し用の初期値。
    /// Norm ON の App 経路は `open_with_output_consumer` へ `normalize_enabled=true` を
    /// 渡し、stream 別の解決まで表の既定 `Pending` で音声を止める。
    /// `initial_audio_preroll_suspended` が true の間は、測定前 Norm などのために
    /// audio-pump の raw→processed 先読みを一時停止する。
    /// `resume_secs` を指定すると、最初の動画情報受領後に自動的にその位置へシークする。
    /// `hw_decode` が true なら D3D11VA HW デコードを試行する。D3D11VA 非対応 codec は
    /// SW で開き、D3D11VA 対応 codec の HW 初期化 / open 失敗はエラーにする。
    /// `dsp_chain` はユーザー VST3 と EffeTune の共有スロットを音声 pump へ渡す。
    /// RemoteHeadless はローカル音声出力を持たないので `None` を渡す。
    pub fn open(
        path: PathBuf,
        initial_volume: f64,
        initial_normalize_gain: f64,
        initial_audio_preroll_suspended: bool,
        autoplay: bool,
        resume_secs: Option<crate::settings::VideoResumePosition>,
        initial_audio_track: Option<SavedAudioTrackChoice>,
        hw_decode: bool,
        deinterlace: crate::settings::VideoDeinterlaceMode,
        #[cfg(windows)] gpu_video_device: Option<
            std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
        >,
        #[cfg(windows)] dsp_chain: Option<audio::AudioDspChain>,
        #[cfg(windows)] native_output_config: Option<NativeVideoOutputConfig>,
    ) -> Self {
        Self::open_with_output_consumer(
            path,
            initial_volume,
            initial_normalize_gain,
            false,
            initial_audio_preroll_suspended,
            autoplay,
            resume_secs,
            initial_audio_track,
            hw_decode,
            deinterlace,
            #[cfg(windows)]
            gpu_video_device,
            #[cfg(windows)]
            dsp_chain,
            VideoOutputConsumer::Presentation,
            audio_device::OutputSelection::default(),
            #[cfg(windows)]
            native_output_config,
        )
    }

    fn audio_lane_error_detail(&self, kind: engine::state::AudioLaneFailure) -> String {
        if kind == engine::state::AudioLaneFailure::Output {
            if let Some(request) = self.clock.audio_output_request.get() {
                let state = request.state();
                if matches!(
                    state,
                    audio_device::OutputState::NoAudio(_) | audio_device::OutputState::Lost(_)
                ) {
                    return audio_device::output_status(&state);
                }
            }
        }
        kind.message().to_owned()
    }

    pub fn audio_output_status(&self) -> String {
        self.clock
            .audio_output_request
            .get()
            .map(|request| audio_device::output_status(&request.state()))
            .unwrap_or_default()
    }

    pub(crate) fn open_with_output_consumer(
        path: PathBuf,
        initial_volume: f64,
        initial_normalize_gain: f64,
        normalize_enabled: bool,
        initial_audio_preroll_suspended: bool,
        autoplay: bool,
        resume_secs: Option<crate::settings::VideoResumePosition>,
        initial_audio_track: Option<SavedAudioTrackChoice>,
        hw_decode: bool,
        deinterlace: crate::settings::VideoDeinterlaceMode,
        #[cfg(windows)] gpu_video_device: Option<
            std::sync::Arc<crate::video::gpu_renderer::GpuVideoDevice>,
        >,
        #[cfg(windows)] dsp_chain: Option<audio::AudioDspChain>,
        output_consumer: VideoOutputConsumer,
        output_selection: audio_device::OutputSelection,
        #[cfg(windows)] native_output_config: Option<NativeVideoOutputConfig>,
    ) -> Self {
        #[cfg(windows)]
        let native_output_config = match output_consumer {
            VideoOutputConsumer::Presentation => native_output_config,
            VideoOutputConsumer::RemoteHeadless => None,
        };
        #[cfg(all(test, windows))]
        if let Some(player) = DISCONNECTED_VIDEO_OPENS.with(|opens| {
            let mut opens = opens.borrow_mut();
            if let Some(opens) = opens.as_mut() {
                let mut player = Self::stream_ready_disconnected_for_test(path.clone());
                player.deinterlace_control = Arc::new(DeinterlaceControl::new(deinterlace));
                let native_probe = if native_output_config.is_some() {
                    Some(player.install_native_ui_probe_for_test())
                } else {
                    player.native_output = None;
                    None
                };
                opens.push(VideoOpenSnapshotForTest {
                    path: path.clone(),
                    resume: resume_secs,
                    autoplay,
                    native_output: native_output_config.as_ref().map(|config| {
                        NativeOpenSnapshotForTest {
                            user_rotation: config.user_rotation,
                            display_mirror: config.display_mirror,
                            initial_tile_overlay: config.initial_tile_overlay,
                        }
                    }),
                    native_probe,
                });
                Some(player)
            } else {
                None
            }
        }) {
            return player;
        }
        let deinterlace_control = Arc::new(DeinterlaceControl::new(deinterlace));
        // FFmpeg DLL ロード (1 回目のみ実時間の I/O。以降は OnceLock で即返り)
        if let Err(e) = ffmpeg_loader::init() {
            // open 失敗時の dummy engine (Idle のまま)。実 decoder は起きないので、
            // begin_loading は呼ばない (= Phase 3+ で resume 適用も走らない)。
            // 共有 seek_serial を 1 個作り、AvClock と EngineActor 双方に clone を渡す。
            let seek_serial = Arc::new(AtomicU64::new(0));
            let dummy_clock = Arc::new(AvClock::new_with_normalize(
                initial_volume,
                seek_serial.clone(),
                normalize_enabled,
                initial_normalize_gain,
            ));
            dummy_clock.set_audio_preroll_suspended(initial_audio_preroll_suspended);
            let engine = Arc::new(Mutex::new(EngineActor::new(
                OpenOptions {
                    initial_volume,
                    autoplay,
                    initial_position_secs: initial_position_for_resume(resume_secs),
                    ..Default::default()
                },
                seek_serial,
                dummy_clock.clone(),
            )));
            let ui_wake = Arc::new(VideoUiWake::default());
            let (raw_engine_event_tx, engine_event_rx) = crossbeam_channel::bounded(64);
            let engine_event_tx = EngineEventSender::new(raw_engine_event_tx, Arc::clone(&ui_wake));
            // FFmpeg 初期化失敗時の dummy: engine state は IDLE で固定。
            let engine_state_atomic =
                Arc::new(AtomicU8::new(crate::video::engine::actor::state_code::IDLE));
            return Self {
                media_identity: NEXT_MEDIA_IDENTITY.fetch_add(1, Ordering::Relaxed),
                deinterlace_control,
                path,
                ui_wake,
                clock: dummy_clock,
                engine,
                engine_state_atomic,
                engine_event_tx,
                engine_event_rx,
                info_event_emitted: false,
                first_frame_event_last_epoch: None,
                displayed_frame_seq: Arc::new(AtomicU64::new(0)),
                last_displayed_pts_bits: Arc::new(AtomicU64::new(f64::NAN.to_bits())),
                frame_step_base_bits: AtomicU64::new(f64::NAN.to_bits()),
                frame_step_active: Arc::new(AtomicBool::new(false)),
                frame_step_issued_display_seq: AtomicU64::new(FRAME_STEP_NO_PENDING_SEQ),
                frame_jump: Mutex::new(None),
                decoder_dropped_full_count: Arc::new(AtomicU64::new(0)),
                ui_dropped_past_count: AtomicU64::new(0),
                cancel: Arc::new(AtomicBool::new(true)),
                decode: dummy_decode_handles(),
                video_output: VideoOutputState::Inactive,
                audio: None,
                #[cfg(windows)]
                dsp_handoff: Mutex::new(LocalDspAcquisition::Idle),
                info: None,
                audio_track_selection: None,
                audio_track_open_notice: Mutex::new(None),
                last_saved_audio_track_generation: AtomicU64::new(0),
                error: Some(format!("FFmpeg DLL のロードに失敗しました: {e}")),
                thumb_worker: None,
                remote_seek_thumbnail_request: Mutex::new(None),
                future_frames: std::collections::VecDeque::new(),
                pending_resume_secs: None,
                last_seen_seek_serial: 0,
                loop_enabled: AtomicBool::new(false),
                loop_target_bits: AtomicU64::new(0u64), // = (0.0_f64).to_bits()
                playback_moves: Mutex::new(playback_moves::PlaybackMoves::default()),
                ab_repeat: Mutex::new(AbRepeatState::Off),
                eof_loop_quiet_since: None,
                seek_inflight_since: None,
                seek_eof_stuck_since: None,
                user_seek_coalesce: Arc::new(Mutex::new(UserSeekCoalesceState::default())),
                #[cfg(windows)]
                gpu_latest: None,
                #[cfg(windows)]
                native_output: None,
                #[cfg(windows)]
                duration_secs_bits: Arc::new(AtomicU64::new(0.0_f64.to_bits())),
                #[cfg(windows)]
                seek_strip_material_availability: AtomicU8::new(0),
                #[cfg(windows)]
                native_hover_thumbnail_request: Mutex::new(None),
                #[cfg(windows)]
                native_hover_thumbnail_sent_key: Mutex::new(None),
                #[cfg(windows)]
                dynamic: Arc::new(crate::video::decoder::VideoDynamicState::default()),
                audio_diagnostics: Arc::new(
                    crate::video::audio_diagnostics::AudioDiagnostics::new(
                        std::time::Instant::now(),
                    ),
                ),
            };
        }

        // engine event channel: decoder/audio thread が events を push、UI tick が
        // drain して engine.handle_*_event に dispatch する。capacity 64 (= 60fps の
        // ~1 秒分 + audio callback 数件のバッファ余地)。
        let ui_wake = Arc::new(VideoUiWake::default());
        let (raw_engine_event_tx, engine_event_rx) = crossbeam_channel::bounded::<EngineEvent>(64);
        let engine_event_tx = EngineEventSender::new(raw_engine_event_tx, Arc::clone(&ui_wake));

        // 共有 seek 世代カウンタを 1 個生成し、AvClock と EngineActor の両方に clone を
        // 渡す。これで両者の seek 世代が構造的に常に一致する (= 旧版の「2 つのカウンタを
        // 規律で同期」設計を撤去)。詳細は EngineActor.seek_serial の doc コメント参照。
        let seek_serial = Arc::new(AtomicU64::new(0));
        let clock = Arc::new(AvClock::new_with_normalize(
            initial_volume,
            seek_serial.clone(),
            normalize_enabled,
            initial_normalize_gain,
        ));
        // DB hit 済みの Norm gain は audio pump 起動前に入れる。open / source-swap 直後の
        // 最初の processed chunk から反映されるので、旧 gain の一瞬の鳴りを避けられる。
        clock.set_audio_preroll_suspended(initial_audio_preroll_suspended);
        let cancel = Arc::new(AtomicBool::new(false));

        // A/V sync drift デバッグ用 atomic bundle。audio.rs (cpal callback / pump) と
        // native presenter (present 経路 + overlay 描画) 両方が同じ Arc を共有する。
        // VideoPlayer 起動時刻を `wall_ns_now()` の基準として記録。
        let audio_diagnostics = Arc::new(crate::video::audio_diagnostics::AudioDiagnostics::new(
            std::time::Instant::now(),
        ));

        // EngineActor 構築。Phase 3b 時点では `engine` は `tick`/`apply_command` から
        // 触られておらず、AvClock が引き続き source of truth。Phase 3c 以降で
        // decoder/audio events 経路を配線したときに actor の state 機械が活性化する。
        let opts = OpenOptions {
            initial_volume,
            autoplay,
            initial_position_secs: initial_position_for_resume(resume_secs),
            loop_enabled: false, // VideoPlayer 側で個別管理 (Phase 3+ で統合予定)
            hw_decode,
            playback_start: PlaybackStartContext::default(),
        };
        let engine = Arc::new(Mutex::new(EngineActor::new(
            opts,
            seek_serial,
            clock.clone(),
        )));
        // begin_loading() を decoder::spawn の **前** に呼ぶ。これにより decoder
        // thread が起動した瞬間から `engine_state_handle` を `Loading` で観察できる
        // (= Idle を一瞬観察する race を排除する)。
        let engine_state_handle = {
            let mut g = engine.lock().unwrap();
            g.begin_loading();
            g.published_state_handle()
        };

        // 実際の出力レートは demux が service の確定値から取得する。
        // ここでは機器へ問い合わせず、出力を取得できない場合の metadata 用の値だけ渡す。
        let target_rate = 48_000;
        let output_request = audio_device::AudioOutputRequest::new_selected(
            engine_event_tx.clone(),
            matches!(output_consumer, VideoOutputConsumer::Presentation),
            output_selection.for_consumer(matches!(
                output_consumer,
                VideoOutputConsumer::RemoteHeadless
            )),
        );
        let _ = clock.audio_output_request.set(Arc::clone(&output_request));

        // perf overlay 用 skip counter を decoder スレッドと共有 (= dropped_full 時に
        // decoder 側から +1)。UI 側 dropped_past は VideoPlayer::tick 内の別 counter。
        let decoder_dropped_full_count = Arc::new(AtomicU64::new(0));

        // decoder thread / native presenter thread / UI で per-frame の動的状態を
        // 共有するための atomic 群。VideoInfo にも同じ Arc を載せて UI が読む。
        let dynamic = Arc::new(crate::video::decoder::VideoDynamicState::default());

        let decode = decoder::spawn_with_initial_audio_track(
            path.clone(),
            clock.clone(),
            cancel.clone(),
            target_rate,
            hw_decode,
            Arc::clone(&deinterlace_control),
            #[cfg(windows)]
            gpu_video_device,
            engine_state_handle.clone(),
            engine_event_tx.clone(),
            decoder_dropped_full_count.clone(),
            Arc::clone(&dynamic),
            initial_audio_track,
        );

        // 音声出力起動。失敗してもプレイヤーは生きる (映像のみ再生)。
        // 音声を二重に消費するので、decoder の audio_rx を audio.start に渡す。
        // ここで decode.audio_rx を取り出す必要があるので構造体を分解する。
        let DecodeHandles {
            video_rx,
            audio_rx,
            info_rx,
            audio_track_selection_rx,
            prep_progress,
            video_tap,
        } = decode;
        #[cfg(windows)]
        let native_video_rx = video_rx.clone();
        let audio = match audio::start(
            Arc::clone(&output_request),
            audio_rx,
            clock.clone(),
            engine_event_tx.clone(),
            engine_state_handle.clone(),
            Arc::clone(&audio_diagnostics),
            #[cfg(windows)]
            dsp_chain,
        ) {
            Ok(a) => Some(a),
            Err(e) => {
                output_request.fail_initial(audio_device::OutputFailure::Open(e.clone()));
                crate::logger::log(format!("audio output failed: {e} (映像のみ再生)"));
                // audio 出力失敗 → fallback wall clock で進行させる
                clock.mark_audio_inactive();
                None
            }
        };

        // 2026-05 root fix: AvClock の playing フラグはここでは触らない。
        // 旧コードは `clock.set_playing(autoplay)` で AvClock の wall extrapolation を
        // 即起動していたが、`EngineActor` 側が `Loading/Buffering = Frozen` の状態機械を
        // 持っている設計と二重管理になっており、presenter / decoder の参照する
        // `AvClock::now_secs()` だけが先行して進み、Playing 遷移までの ~300ms に
        // - presenter 側: 冒頭 frame に対する不当な late_drop
        // - decoder 側: queue full → 冒頭 14 frame の `dropped_full` 連発
        // を引き起こしていた (= 「動画再生開始直後の一瞬カクつき」)。
        //
        // 現在: AvClock は Frozen(0)/playing=false のまま据え置き、`EngineActor::begin_loading`
        // → 各 `transition_to_*` が `engine_freeze_at` / `engine_start_playing` で AvClock を
        // 同期する。autoplay 意図は `EngineActor::opts.autoplay` が単独で保持し、
        // `try_transition_from_buffering` の最後で Playing / Paused を選ぶ。
        let _ = autoplay; // intent は EngineActor 経由で配線済 (= OpenOptions.autoplay)

        // シーク先サムネ抽出ワーカー (失敗してもメイン再生は続行)
        let thumb_worker = Some(ThumbnailWorker::spawn(
            path.clone(),
            hw_decode,
            Arc::clone(&ui_wake),
        ));
        let displayed_frame_seq = Arc::new(AtomicU64::new(0));
        let last_displayed_pts_bits = Arc::new(AtomicU64::new(f64::NAN.to_bits()));
        if crate::perf::is_enabled() {
            engine
                .lock()
                .unwrap()
                .attach_playing_perf_diagnostics(&audio_diagnostics, &last_displayed_pts_bits);
        }
        let frame_step_active = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let duration_secs_bits = Arc::new(AtomicU64::new(0.0_f64.to_bits()));
        let VideoOutputRoute {
            player_rx: video_rx,
            state: video_output,
            init_error: headless_init_error,
        } = route_video_output(
            output_consumer,
            video_rx,
            Arc::clone(&cancel),
            Arc::clone(&clock),
            engine_event_tx.clone(),
            Arc::clone(&displayed_frame_seq),
            Arc::clone(&last_displayed_pts_bits),
        );
        // Presentation 出力は native presenter (独立 HWND + D3D11 swap chain) を必須とする。
        // RemoteHeadless は上の専用 consumer が video_rx を所有し、native output は作らない。
        // - `native_output_config = None`: 呼び出し元が後から `attach_native_output`
        //   で output を渡す fast-swap 経路のシグナル (= ここではエラー扱いしない)。
        //   実際にモニター情報取得失敗で None になった場合は、呼び出し元
        //   (`start_fs_load`) が `fail_native_init` で error を立てる責務を持つ。
        // - `spawn` 失敗: presenter スレッド生成エラー。UI に表示するフレームの
        //   実体経路がないので、その時点で player の `error` フィールドにメッセージを
        //   入れる。UI は赤字エラーで「読込失敗」を表示し、displayed_frame_seq=0 の
        //   ままなので "動画を準備中..." の無限ループに陥らない。
        let user_seek_coalesce = Arc::new(Mutex::new(UserSeekCoalesceState::default()));
        #[cfg(windows)]
        let (native_output, native_init_error): (
            Option<NativeVideoOutput>,
            Option<String>,
        ) = {
            match native_output_config {
                // None は「呼び出し元が attach_native_output で後から output を渡す」
                // ことを示すシグナル (fast-swap 経路)。実際にモニター情報取得失敗で
                // None になったケースは、呼び出し元 (start_fs_load) が
                // `fail_native_init` で error をセットする責務を持つ。
                None => (None, None),
                Some(config) => match NativeVideoOutput::spawn(
                    native_video_rx,
                    Arc::clone(&clock),
                    Arc::clone(&user_seek_coalesce),
                    engine_event_tx.clone(),
                    Arc::clone(&displayed_frame_seq),
                    Arc::clone(&last_displayed_pts_bits),
                    Arc::clone(&frame_step_active),
                    Arc::clone(&duration_secs_bits),
                    config,
                    Arc::clone(&dynamic),
                    Arc::clone(&audio_diagnostics),
                    Arc::clone(&ui_wake),
                ) {
                    Some(output) => (Some(output), None),
                    None => (
                        None,
                        Some(
                            "ネイティブ動画プレゼンターの起動に失敗しました (スレッド生成エラー)"
                                .to_string(),
                        ),
                    ),
                },
            }
        };

        #[cfg(not(windows))]
        let native_init_error: Option<String> = None;

        let mut player = Self {
            media_identity: NEXT_MEDIA_IDENTITY.fetch_add(1, Ordering::Relaxed),
            deinterlace_control,
            path,
            ui_wake,
            clock,
            engine,
            engine_state_atomic: engine_state_handle,
            engine_event_tx,
            engine_event_rx,
            info_event_emitted: false,
            first_frame_event_last_epoch: None,
            displayed_frame_seq,
            last_displayed_pts_bits,
            frame_step_base_bits: AtomicU64::new(f64::NAN.to_bits()),
            frame_step_active,
            frame_step_issued_display_seq: AtomicU64::new(FRAME_STEP_NO_PENDING_SEQ),
            frame_jump: Mutex::new(None),
            #[cfg(windows)]
            duration_secs_bits,
            decoder_dropped_full_count,
            ui_dropped_past_count: AtomicU64::new(0),
            cancel,
            decode: DecodeHandles {
                video_rx,
                audio_rx: dummy_audio_rx(),
                info_rx,
                audio_track_selection_rx,
                prep_progress,
                video_tap,
            },
            video_output,
            audio,
            #[cfg(windows)]
            dsp_handoff: Mutex::new(LocalDspAcquisition::Idle),
            info: None,
            audio_track_selection: None,
            audio_track_open_notice: Mutex::new(None),
            last_saved_audio_track_generation: AtomicU64::new(0),
            error: headless_init_error.or(native_init_error),
            thumb_worker,
            remote_seek_thumbnail_request: Mutex::new(None),
            future_frames: std::collections::VecDeque::new(),
            pending_resume_secs: resume_secs,
            last_seen_seek_serial: 0,
            loop_enabled: AtomicBool::new(false),
            loop_target_bits: AtomicU64::new(0u64),
            playback_moves: Mutex::new(playback_moves::PlaybackMoves::default()),
            ab_repeat: Mutex::new(AbRepeatState::Off),
            eof_loop_quiet_since: None,
            seek_inflight_since: None,
            seek_eof_stuck_since: None,
            user_seek_coalesce,
            #[cfg(windows)]
            gpu_latest: None,
            #[cfg(windows)]
            native_output,
            #[cfg(windows)]
            seek_strip_material_availability: AtomicU8::new(0),
            #[cfg(windows)]
            native_hover_thumbnail_request: Mutex::new(None),
            #[cfg(windows)]
            native_hover_thumbnail_sent_key: Mutex::new(None),
            #[cfg(windows)]
            dynamic,
            audio_diagnostics,
        };
        // spawn 失敗で error が立った場合、すでに走っている decoder / audio /
        // thumbnail worker を停止する。`tick()` は `error.is_some()` で早期 return
        // するので、放置すると裏で再生パイプラインだけが回り続ける。
        // (config=None ケースは呼び出し元が `fail_native_init` 経由で同等の処理を行う)
        if player.error.is_some() {
            player.shutdown_workers_for_error();
        }
        #[cfg(windows)]
        if autoplay && player.error.is_none() {
            player.begin_dsp_acquisition(LocalDspPosition::CurrentAfterMetadata);
        }
        crate::logger::log(format!(
            "[video-debug] VideoPlayer::open done path={} autoplay={} volume={:.2} normalize_gain={:.3} audio_preroll_suspended={} engine_state={} resume_secs={:?} video_rx_len={} audio_rx_len={}",
            player.path.display(),
            autoplay,
            initial_volume,
            player.normalize_gain(),
            player.audio_preroll_suspended(),
            player.engine_state_name(),
            player.pending_resume_secs,
            player.decode.video_rx.len(),
            player.decode.audio_rx.len()
        ));
        player
    }

    /// Phase 3c: engine event channel から events を drain して engine actor に
    /// dispatch する。tick の冒頭で呼ぶ。
    /// 1 tick 内で全 events を処理する (= UI 60fps なら遅くても 16ms 内に decoder/
    /// audio events が actor に届く)。満杯時に破棄してよいのは非クリティカル event
    /// のみ。demux の終端 Failed は cancel まで空きを待って送る。
    fn drain_engine_events(&mut self) {
        let mut engine = self.engine.lock().unwrap();
        let mut audio_only_failed = None;
        while let Ok(ev) = self.engine_event_rx.try_recv() {
            if let EngineEvent::Decoder(engine::state::DecoderEvent::AudioLaneFailed { kind }) = &ev
            {
                if *kind == engine::state::AudioLaneFailure::Output
                    && matches!(self.video_output, VideoOutputState::RemoteHeadless(_))
                {
                    continue;
                }
                audio_only_failed = Some(*kind);
            }
            let readiness_event = match &ev {
                EngineEvent::Decoder(engine::state::DecoderEvent::SeekCompleted {
                    epoch,
                    actual_pts,
                }) => Some(("SeekCompleted", *epoch, *actual_pts)),
                EngineEvent::Decoder(engine::state::DecoderEvent::FirstFrameReady {
                    epoch,
                    pts,
                }) => Some(("FirstFrameReady", *epoch, *pts)),
                EngineEvent::Decoder(engine::state::DecoderEvent::FrameStepUnresolved {
                    epoch,
                    base,
                }) => Some(("FrameStepUnresolved", *epoch, *base)),
                EngineEvent::Audio(engine::state::AudioEvent::BufferReady {
                    epoch, pts, ..
                }) => Some(("BufferReady", *epoch, *pts)),
                _ => None,
            };
            let before = readiness_event.map(|_| engine.readiness_snapshot());
            match ev {
                EngineEvent::Decoder(d) => engine.handle_decoder_event(d),
                EngineEvent::Audio(a) => engine.handle_audio_event(a),
            }
            if let (Some((event, epoch, pts)), Some(before)) = (readiness_event, before) {
                let after = engine.readiness_snapshot();
                if event != "BufferReady" || !before.audio_ready || before.state != after.state {
                    crate::logger::log(format!(
                        "[video-engine] readiness event received: event={event} event_epoch={epoch} pts={pts:.3} state={}->{} video_required={} video_ready={} audio_required={} audio_ready={}",
                        before.state,
                        after.state,
                        after.video_required,
                        after.video_ready,
                        after.audio_required,
                        after.audio_ready
                    ));
                }
            }
        }
        drop(engine);
        if let Some(kind) = audio_only_failed.filter(|_| self.error.is_none()) {
            self.error = Some(self.audio_lane_error_detail(kind));
            self.shutdown_workers_for_error();
        }
    }

    /// CPU and GPU presentation use the same clock/override policy.
    fn update_egui_frame_clock(
        &self,
        serial: u64,
        pts: f64,
        first_of_serial: bool,
        decoder_ahead: bool,
        wait_audio_event: &str,
        skip_clear_event: &str,
    ) {
        let now_for_clear = self.clock.now_secs();
        let frame_step_active = self.is_frame_step_active();
        if clock::pts_clears_seek_override(pts, now_for_clear) {
            if self.clock.is_seeking() && frame_step_active {
                self.clock.set_paused_position(pts);
                self.clock.clear_seek_target_override(serial);
            } else if self.clock.is_pending_frame_step(serial) {
                self.clock.clear_seek_target_override(serial);
            } else if frame_step_active {
                // Exact frame-step is paused while the decoder resolves or after
                // its selected frame has already frozen the clock.
                // Keep the frame-step pause anchored even if queued frames arrive
                // while the decoder-side adjacent-frame seek is still pending.
            } else if self.clock.is_audio_active() {
                // Audio-active playback must let fill_output clear the override only
                // when the first audible post-seek samples actually reach the output.
                // Clearing from video here starts the visual clock before audio is ready
                // and produces AV drift on high-rate files with deep audio queues.
                if self.clock.is_seeking() && crate::perf::is_enabled() {
                    crate::perf::event(
                        "video",
                        wait_audio_event,
                        None,
                        0,
                        &[
                            ("frame_pts", serde_json::Value::from(pts)),
                            ("now", serde_json::Value::from(now_for_clear)),
                            ("frame_serial", serde_json::Value::from(serial as i64)),
                        ],
                    );
                }
            } else if clock::fallback_anchor_allowed(
                pts,
                now_for_clear,
                self.clock.is_seeking(),
                first_of_serial,
                decoder_ahead,
            ) {
                self.clock.set_fallback_anchor(pts);
                self.clock.clear_seek_target_override(serial);
            }
        } else if self.clock.is_pending_frame_step(serial) {
            self.clock.clear_seek_target_override(serial);
        } else if self.clock.is_seeking() && crate::perf::is_enabled() {
            // override 中で frame pts < target - 0.75 (= preroll 不足で
            // 解除条件を満たさない経路) を perflog から特定するための診断。
            crate::perf::event(
                "video",
                skip_clear_event,
                None,
                0,
                &[
                    ("frame_pts", serde_json::Value::from(pts)),
                    ("now", serde_json::Value::from(now_for_clear)),
                    ("frame_serial", serde_json::Value::from(serial as i64)),
                ],
            );
        }
    }

    /// Deliver presentation readiness directly, once per epoch, without a lane drop.
    fn emit_first_frame_event(&mut self, pts: f64) {
        let mut engine = self.engine.lock().unwrap();
        let cur_epoch = engine.current_seek_epoch();
        if self.first_frame_event_last_epoch == Some(cur_epoch) {
            return;
        }
        self.first_frame_event_last_epoch = Some(cur_epoch);
        engine.handle_decoder_event(engine::state::DecoderEvent::FirstFrameReady {
            epoch: cur_epoch,
            pts,
        });
    }

    /// 指定位置のサムネイルを要求する。許容秒数は利用者ごとに必ず渡す。
    pub fn request_seek_thumbnail(&self, target_secs: f64, tolerance_secs: f64) {
        if !target_secs.is_finite()
            || target_secs < 0.0
            || !tolerance_secs.is_finite()
            || tolerance_secs < 0.0
        {
            return;
        }
        if let Some(w) = &self.thumb_worker {
            let avg_fps = self.info.as_ref().map(|info| info.avg_fps).unwrap_or(0.0);
            let lookup_tolerance_secs =
                crate::video::thumbnail::cache_lookup_tolerance(tolerance_secs, avg_fps);
            w.request(target_secs, tolerance_secs, lookup_tolerance_secs);
        }
    }

    fn seek_thumbnail_is_settled(&self, target_secs: f64, tolerance_secs: f64) -> bool {
        self.thumb_worker.as_ref().is_some_and(|worker| {
            let fps = self.info.as_ref().map(|info| info.avg_fps).unwrap_or(0.0);
            worker.is_settled(
                target_secs,
                tolerance_secs,
                thumbnail::cache_lookup_tolerance(tolerance_secs, fps),
            )
        })
    }

    /// Only unfinished marker, hover or Remote work consumes the warmup slot.
    /// Ready and NoFrame are settled; Superseded remains unfinished.
    pub fn request_marker_thumbnail_warmup(&self, target_secs: f64) -> bool {
        if !target_secs.is_finite() || target_secs < 0.0 {
            return false;
        }
        if self.thumb_worker.is_none() {
            return true;
        }
        // hover が **未満足のとき** だけ marker を抑制する。
        // 過去には hover target が Some であるだけで suppress していたが、
        // `clear_native_hover_thumbnail` が届かない経路 (e.g., cursor が seek bar から
        // hover サムネ自体に乗ると `seek_resp.hovered()` が外れても target_secs は固定
        // — overlay_draw.rs の挙動) で sticky になり、新規 bookmark のサムネが
        // 動画再 open まで永久に warmup されない問題があった (2026-05-16 報告)。
        #[cfg(windows)]
        if let Some(hover_request) = self
            .native_hover_thumbnail_request
            .lock()
            .ok()
            .and_then(|request| *request)
            && self
                .seek_thumbnail_is_settled(hover_request.target_secs, hover_request.tolerance_secs)
                == false
        {
            return true;
        }
        if let Some(remote_request) = self
            .remote_seek_thumbnail_request
            .lock()
            .ok()
            .and_then(|request| *request)
            && self.seek_thumbnail_is_settled(
                remote_request.target_secs,
                remote_request.tolerance_secs,
            ) == false
        {
            return true;
        }
        if self.seek_thumbnail_is_settled(target_secs, 0.0) {
            return false;
        }
        self.request_seek_thumbnail(target_secs, 0.0);
        true
    }

    #[cfg(windows)]
    pub fn request_native_hover_thumbnail(&self, target_secs: f64, tolerance_secs: f64) {
        let target_secs = if target_secs.is_finite() {
            target_secs.max(0.0)
        } else {
            return;
        };
        if !tolerance_secs.is_finite() || tolerance_secs < 0.0 {
            return;
        }
        // T35 (Codex R-VTT-005): hover request は seek bar の右端で
        // `duration * frac` を渡すことが多く、container duration ぴったりだと
        // 最終 video frame の PTS を超えてサムネ抽出が EOF まで走る。
        // `clamp_seek_target` で同じ `duration - 0.1` クランプを適用してから渡す
        // (= 再生 seek と同じ可達領域に正規化)。
        let target_secs = self.clamp_seek_target(target_secs);
        self.request_seek_thumbnail(target_secs, tolerance_secs);
        if let Ok(mut request) = self.native_hover_thumbnail_request.lock() {
            let next = SeekThumbnailRequest {
                target_secs,
                tolerance_secs,
            };
            if *request != Some(next)
                && let Ok(mut sent) = self.native_hover_thumbnail_sent_key.lock()
            {
                *sent = None;
            }
            *request = Some(next);
        }
        // App handles the overlay event after `tick`. Wake the next pass so a cache hit can
        // be forwarded immediately; a cache miss is woken again by the thumbnail worker.
        self.ui_wake.wake();
    }

    pub(crate) fn ui_wake_handle(&self) -> Arc<VideoUiWake> {
        Arc::clone(&self.ui_wake)
    }

    /// HUD hover が外れたときに hover thumbnail 要求を明示的にクリアする (T35)。
    /// クリアしないと `pump_native_hover_thumbnail` が「最後の target_secs」を保持し、
    /// 後続フレームでサムネ抽出を再要求し続けてしまう (= 永久リトライ)。
    #[cfg(windows)]
    pub fn clear_native_hover_thumbnail(&self) {
        if let Ok(mut request) = self.native_hover_thumbnail_request.lock() {
            *request = None;
        }
        if let Ok(mut sent) = self.native_hover_thumbnail_sent_key.lock() {
            *sent = None;
        }
        if let Some(output) = self.native_output.as_ref() {
            output.set_hover_thumbnail(None);
        }
    }

    /// 実時刻キャッシュを要求ごとの許容範囲で検索する。
    pub fn nearest_seek_thumbnail(
        &self,
        target_secs: f64,
        tolerance_secs: f64,
    ) -> Option<Thumbnail> {
        let avg_fps = self.info.as_ref().map(|info| info.avg_fps).unwrap_or(0.0);
        let lookup_tolerance_secs =
            crate::video::thumbnail::cache_lookup_tolerance(tolerance_secs, avg_fps);
        self.thumb_worker
            .as_ref()
            .and_then(|worker| worker.nearest(target_secs, tolerance_secs, lookup_tolerance_secs))
    }

    /// Remote seek/drag preview uses the same independent latest-wins worker as native hover.
    /// This only schedules auxiliary decode work; stream readiness never waits for its result.
    pub fn request_remote_seek_thumbnail(
        &self,
        target_secs: f64,
        tolerance_secs: f64,
    ) -> Option<f64> {
        if !target_secs.is_finite()
            || target_secs < 0.0
            || !tolerance_secs.is_finite()
            || tolerance_secs < 0.0
        {
            return None;
        }
        let target_secs = self.clamp_seek_target(target_secs);
        if let Ok(mut request) = self.remote_seek_thumbnail_request.lock() {
            *request = Some(SeekThumbnailRequest {
                target_secs,
                tolerance_secs,
            });
        }
        self.request_seek_thumbnail(target_secs, tolerance_secs);
        Some(target_secs)
    }

    pub fn clear_remote_seek_thumbnail(&self) {
        if let Ok(mut request) = self.remote_seek_thumbnail_request.lock() {
            *request = None;
        }
    }

    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    pub(crate) fn media_identity(&self) -> u64 {
        self.media_identity
    }

    /// Capture both resources from this player at the Now Playing adoption boundary.
    pub(crate) fn now_playing_position_source(
        &self,
    ) -> crate::effetune::now_playing::PositionSource {
        crate::effetune::now_playing::PositionSource::Local {
            clock: Arc::clone(&self.clock),
            diagnostics: Arc::clone(&self.audio_diagnostics),
        }
    }

    /// Lifetime termination only. App's EOF policy owner decides whether EOF is final:
    /// continuous navigation can still be resolving a same-source loop asynchronously.
    pub(crate) fn local_now_playing_finished(&self) -> bool {
        self.cancel.load(Ordering::Acquire) || self.error.is_some()
    }

    pub(crate) fn is_at_non_loop_eof(&self) -> bool {
        self.is_at_eof() && !self.loop_enabled.load(Ordering::Acquire)
    }

    pub fn info(&self) -> Option<&VideoInfo> {
        self.info.as_ref()
    }

    pub fn audio_track_selection(&self) -> Option<AudioTrackSelectionSnapshot> {
        let mut snapshot = None;
        let mut read = || {
            snapshot = self
                .audio_track_selection
                .as_ref()
                .and_then(|s| s.active_snapshot());
        };
        if let Some(request) = self.clock.audio_output_request.get() {
            request.if_ready(read);
        } else if !self.clock.audio_lane_lost() {
            read();
        }
        snapshot
    }

    #[cfg(feature = "test-script")]
    pub(crate) fn test_script_processed_frequency_hz(&self) -> Option<f64> {
        self.audio
            .as_ref()
            .and_then(audio::AudioOutput::test_script_processed_frequency_hz)
    }

    fn saved_audio_track_for_stream(&self, stream_index: usize) -> Option<SavedAudioTrackChoice> {
        self.info
            .as_ref()?
            .audio_tracks
            .iter()
            .find(|track| track.stream_index == stream_index)
            .map(SavedAudioTrackChoice::from)
    }

    /// UI-thread writer harvests a completed explicit request, including during retirement.
    pub(crate) fn take_confirmed_audio_track_choice(&self) -> Option<SavedAudioTrackChoice> {
        let snapshot = self.audio_track_selection.as_ref()?.snapshot();
        if snapshot.applied.generation == 0
            || snapshot.desired.generation != snapshot.applied.generation
            || self
                .last_saved_audio_track_generation
                .load(Ordering::Acquire)
                >= snapshot.applied.generation
        {
            return None;
        }
        let choice = self.saved_audio_track_for_stream(snapshot.applied.stream_index)?;
        self.last_saved_audio_track_generation
            .store(snapshot.applied.generation, Ordering::Release);
        Some(choice)
    }

    pub(crate) fn explicit_unchanged_audio_track_choice(&self) -> Option<SavedAudioTrackChoice> {
        let snapshot = self.audio_track_selection.as_ref()?.snapshot();
        if snapshot.desired != snapshot.applied {
            return None;
        }
        let choice = self.saved_audio_track_for_stream(snapshot.applied.stream_index)?;
        self.last_saved_audio_track_generation
            .fetch_max(snapshot.applied.generation, Ordering::Release);
        Some(choice)
    }

    pub(crate) fn take_audio_output_notice(&self) -> Option<String> {
        if matches!(self.video_output, VideoOutputState::RemoteHeadless(_)) {
            return None;
        }
        self.clock
            .audio_output_request
            .get()
            .and_then(|request| request.take_notice())
    }

    pub fn take_audio_track_open_notice(
        &self,
    ) -> Option<audio_track_selection::AudioTrackOpenNotice> {
        self.audio_track_open_notice.lock().unwrap().take()
    }

    pub fn audio_track_display_state(&self) -> Option<AudioTrackSelectionDisplayState> {
        let deferred = self.engine_state_code() == engine::actor::state_code::EOF;
        self.audio_track_selection()
            .map(|selection| selection.display_state(deferred))
    }

    /// UI thread polls this on the owning player. A failure is announced once per generation.
    pub fn take_audio_track_failure_notification(&self) -> bool {
        if self.audio_track_selection().is_none() {
            return false;
        }
        let deferred = self.engine_state_code() == engine::actor::state_code::EOF;
        self.audio_track_selection
            .as_ref()
            .is_some_and(|selection| selection.take_failure_notification(deferred))
    }

    /// Publishes the desired stream before issuing one immediate, position-preserving seek.
    /// Decoder setup and FFmpeg seek run on demux; this method never waits for either.
    pub fn select_audio_track(&self, stream_index: usize) -> AudioTrackSelectResult {
        let rejected = AudioTrackSelectResult {
            outcome: AudioTrackSelectOutcome::Rejected,
            normalize_unresolved: false,
        };
        let Some(selection) = self.audio_track_selection.as_ref() else {
            return rejected;
        };
        if !self.info.as_ref().is_some_and(|info| {
            info.audio_tracks
                .iter()
                .any(|track| track.stream_index == stream_index)
        }) {
            return rejected;
        }
        let mut admission = None;
        let mut admit = || {
            admission = Some(selection.request_with_choice(stream_index));
        };
        if let Some(output) = self.clock.audio_output_request.get() {
            output.if_ready(admit);
        } else if !self.clock.audio_lane_lost() {
            admit();
        }
        let Some((request, choice)) = admission else {
            return rejected;
        };
        match request {
            AudioTrackRequestOutcome::Rejected => return rejected,
            AudioTrackRequestOutcome::Unchanged => {
                return AudioTrackSelectResult {
                    outcome: AudioTrackSelectOutcome::Unchanged,
                    normalize_unresolved: self
                        .clock
                        .normalize_gain_for_stream(stream_index)
                        .is_none(),
                };
            }
            AudioTrackRequestOutcome::Accepted => {}
        }
        if self.engine_state_code() == engine::actor::state_code::EOF {
            return AudioTrackSelectResult {
                outcome: AudioTrackSelectOutcome::Deferred,
                normalize_unresolved: self.clock.normalize_gain_for_stream(stream_index).is_none(),
            };
        }
        let (base, should_play) = self.configuration_seek_position_and_intent();
        let track = self.info.as_ref().and_then(|info| {
            info.audio_tracks
                .iter()
                .find(|track| track.stream_index == stream_index)
        });
        if track.is_some_and(|track| !audio_track_selection::audio_track_available_at(track, base))
        {
            selection.defer_if_current(choice.expect("accepted audio choice"));
            return AudioTrackSelectResult {
                outcome: AudioTrackSelectOutcome::Deferred,
                normalize_unresolved: self.clock.normalize_gain_for_stream(stream_index).is_none(),
            };
        }
        self.seek_with_play_state(
            base,
            should_play,
            SeekOrigin::Internal(InternalContinuation::AudioTrack),
        );
        AudioTrackSelectResult {
            outcome: AudioTrackSelectOutcome::Requested,
            normalize_unresolved: self.clock.normalize_gain_for_stream(stream_index).is_none(),
        }
    }

    pub fn deinterlace_mode(&self) -> crate::settings::VideoDeinterlaceMode {
        self.deinterlace_control.mode()
    }

    pub fn deinterlace_manual(&self) -> bool {
        self.deinterlace_mode() != self.deinterlace_control.opened
    }

    /// Refresh the same position through the normal seek owner without changing play intent.
    /// EOF only changes the value: replay must retain its existing restart-at-zero behavior.
    pub fn set_deinterlace_mode(&self, mode: crate::settings::VideoDeinterlaceMode) -> bool {
        if !self.deinterlace_control.set(mode) {
            return false;
        }
        if self.engine_state_code() != engine::actor::state_code::EOF {
            let (position, should_play) = self.configuration_seek_position_and_intent();
            self.seek_with_play_state(
                position,
                should_play,
                SeekOrigin::Internal(InternalContinuation::Seek),
            );
        }
        true
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// 動画オープン中の進捗参照を返す。UI スレッドの `draw_video_hud` が
    /// `displayed_frame_seq() == 0` (= まだ最初のフレームが届いていない) のとき
    /// この atomic を読んで「メタデータ読込中... NN MB / YY MB」「ストリーム解析中...」
    /// 「デコード開始中...」を切り替え表示するために使う。
    pub fn prep_progress(&self) -> &crate::video::avio_progress::PreparingProgress {
        &self.decode.prep_progress
    }

    pub fn is_playing(&self) -> bool {
        self.clock.is_playing()
    }

    /// 「ユーザーが再生したいと思っているか」の intent。
    /// `is_playing()` は engine が `Playing` state にあるか (= AvClock が実際に進んで
    /// いるか) を返すが、これは Loading/Buffering/Seeking 中は autoplay=true でも
    /// false になる。UI 側の `toggle_play` / `set_playing` のような「ユーザー操作の
    /// 方向決定」には intent を読む必要がある (Codex P2 2026-05-17、詳細は
    /// `EngineActor::autoplay_intent` の doc コメント参照)。
    pub fn intent_playing(&self) -> bool {
        self.engine.lock().unwrap().autoplay_intent()
    }

    /// 再生時に提供する視覚モードを engine readiness へ反映する。
    /// Video は従来どおり初回映像提示を待ち、Music は音声バッファを再生開始条件にする。
    pub(crate) fn set_media_visual_mode(&self, mode: music_core::MediaVisualMode) {
        self.engine.lock().unwrap().set_media_visual_mode(mode);
    }

    pub fn playback_speed(&self) -> f64 {
        self.clock.playback_speed()
    }

    pub fn set_playback_speed(&self, speed: f64) {
        let speed = clock::clamp_playback_speed(speed);
        self.engine
            .lock()
            .unwrap()
            .apply_command(engine::actor::TransportCommand::SetSpeed { speed });
        self.clock.set_playback_speed(speed);
    }

    /// Phase 9.G: シーク中 (= override 設定中、映像提示／音声消費の前) か。
    /// 音声のみの停止 seek は engine の readiness 完了で override を解除する。
    /// perf overlay の graph freeze 判定に使う。
    pub fn is_seeking(&self) -> bool {
        self.clock.is_seeking()
    }

    /// pause OR seek 処理中なら true。native presenter overlay の perf graph
    /// freeze 判定で使う (engine_state_atomic load + clock.is_seeking 1 回)。
    pub fn is_paused_or_seeking(&self) -> bool {
        self.engine_state_code() == engine::actor::state_code::PAUSED || self.is_seeking()
    }

    /// Phase 9.C: engine state machine に Play / Pause を伝える。
    /// `toggle_play` / `set_playing` から共有。`apply_command` は idempotent。
    fn dispatch_play_pause(&self, playing: bool, continuation: InternalContinuation) {
        #[cfg(windows)]
        if playing && self.begin_dsp_acquisition(LocalDspPosition::CurrentAfterMetadata) {
            return;
        }
        #[cfg(windows)]
        if !playing {
            self.cancel_dsp_acquisition();
        }
        self.engine
            .lock()
            .unwrap()
            .apply_internal_continuation(playing, continuation);
    }

    #[cfg(windows)]
    fn begin_dsp_acquisition(&self, requested_position: LocalDspPosition) -> bool {
        let Some(audio) = self.audio.as_ref() else {
            return false;
        };
        if self.info.is_some()
            && !audio.output_ready()
            && self
                .clock
                .audio_output_request
                .get()
                .is_none_or(|request| request.ended())
        {
            return false;
        }
        if !audio.has_applicable_dsp() {
            audio.note_dsp_acquisition_not_started();
            return false;
        }
        if audio.has_dsp_token() {
            return false;
        }
        self.cancel_frame_jump();
        {
            let mut acquisition = self.dsp_handoff.lock().unwrap();
            match &mut *acquisition {
                LocalDspAcquisition::Waiting(_) => return true,
                LocalDspAcquisition::AwaitingMetadata(existing)
                    if self.info.is_none() || !audio.output_ready() =>
                {
                    if matches!(requested_position, LocalDspPosition::Exact(_)) {
                        *existing = requested_position;
                    }
                    return true;
                }
                LocalDspAcquisition::AwaitingMetadata(_) => {
                    *acquisition = LocalDspAcquisition::Idle;
                }
                LocalDspAcquisition::Idle => {}
            }
        }
        // DSP acquisition temporarily pauses the engine. Move a coalesced position
        // into the handoff owner before that pause, so Space resumes at the latest
        // scrub target and no pending seek races the handoff's completion seek.
        let pending_target = self
            .user_seek_coalesce
            .lock()
            .unwrap()
            .pending_target_secs
            .take();
        let requested_position = match (requested_position, pending_target) {
            (LocalDspPosition::CurrentAfterMetadata, Some(target)) => {
                LocalDspPosition::Exact(target)
            }
            (position, _) => position,
        };
        let position_secs = requested_position.resolve(self.position());
        let requested_position = if self.info.is_some() {
            LocalDspPosition::Exact(position_secs)
        } else {
            requested_position
        };
        // Freeze the clock and output before revoking the old owner's token.
        self.engine
            .lock()
            .unwrap()
            .apply_internal_continuation(false, InternalContinuation::Dsp);
        self.clock.set_paused_position(position_secs);
        if self.info.is_none() || !audio.output_ready() {
            *self.dsp_handoff.lock().unwrap() =
                LocalDspAcquisition::AwaitingMetadata(requested_position);
            return true;
        }
        let handoff = match audio.request_dsp_handoff(Arc::clone(&self.ui_wake)) {
            Ok(handoff) => handoff,
            Err(error) => {
                // This activation has ended. Repeated UI ticks must not pause and
                // seek again for a worker that cannot be started.
                audio.note_dsp_activation_handled();
                crate::logger::log(format!("local DSP handoff start failed: {error}"));
                self.seek_with_play_state(
                    position_secs,
                    false,
                    SeekOrigin::Internal(InternalContinuation::Dsp),
                );
                if audio.local_dry_resume_allowed() {
                    self.engine
                        .lock()
                        .unwrap()
                        .apply_internal_continuation(true, InternalContinuation::Dsp);
                }
                return true;
            }
        };
        *self.dsp_handoff.lock().unwrap() = LocalDspAcquisition::Waiting(PendingLocalDspHandoff {
            handoff,
            requested_position,
        });
        audio.note_dsp_activation_handled();
        true
    }

    #[cfg(windows)]
    fn cancel_dsp_acquisition(&self) -> bool {
        match std::mem::replace(
            &mut *self.dsp_handoff.lock().unwrap(),
            LocalDspAcquisition::Idle,
        ) {
            LocalDspAcquisition::Idle => false,
            LocalDspAcquisition::AwaitingMetadata(_) => true,
            LocalDspAcquisition::Waiting(pending) => {
                pending.handoff.coordinator.cancel(pending.handoff.request);
                true
            }
        }
    }

    /// User Pause ends a pending play request, but keeps its selected position.
    /// Supersession/configuration/close still use cancel_dsp_acquisition directly.
    #[cfg(windows)]
    fn pause_dsp_acquisition_for_user(&self) -> bool {
        let requested_position = self.dsp_requested_position();
        if !self.cancel_dsp_acquisition() {
            return false;
        }
        self.engine.lock().unwrap().discard_playback_start();
        self.clear_pending_user_seek();
        self.clear_frame_step_target();
        if let Some(LocalDspPosition::Exact(target)) = requested_position {
            self.seek_paused_internal(target);
        } else {
            // CurrentAfterMetadata has no chosen position yet. Keep deferred resume
            // resolution at metadata arrival, rather than superseding it with zero.
            self.engine
                .lock()
                .unwrap()
                .apply_internal_continuation(false, InternalContinuation::Transport);
        }
        true
    }

    #[cfg(windows)]
    fn start_dsp_acquisition_after_metadata(&self) {
        if self.info.is_none() {
            return;
        }
        if self
            .audio
            .as_ref()
            .is_some_and(|audio| !audio.output_ready())
        {
            return;
        }
        if self
            .clock
            .audio_output_request
            .get()
            .is_some_and(|request| request.ended())
        {
            return;
        }
        let requested_position = {
            let mut acquisition = self.dsp_handoff.lock().unwrap();
            match &*acquisition {
                LocalDspAcquisition::AwaitingMetadata(position) => {
                    let position = *position;
                    *acquisition = LocalDspAcquisition::Idle;
                    Some(position)
                }
                _ => None,
            }
        };
        if let Some(position) = requested_position {
            if !self.begin_dsp_acquisition(position) {
                // Pausing for metadata cleared autoplay intent. A failed acquisition
                // must restore that intent and the requested position for dry playback.
                self.seek_with_play_state(
                    position.resolve(self.position()),
                    false,
                    SeekOrigin::Internal(InternalContinuation::Dsp),
                );
                if self
                    .audio
                    .as_ref()
                    .is_none_or(|audio| audio.local_dry_resume_allowed())
                {
                    self.engine
                        .lock()
                        .unwrap()
                        .apply_internal_continuation(true, InternalContinuation::Dsp);
                }
            }
        }
    }

    #[cfg(windows)]
    fn poll_dsp_acquisition(&self) {
        if self
            .clock
            .audio_output_request
            .get()
            .is_some_and(|request| matches!(request.state(), audio_device::OutputState::Closed))
        {
            self.cancel_dsp_acquisition();
            return;
        }
        if self
            .clock
            .audio_output_request
            .get()
            .is_some_and(|request| request.ended())
        {
            if self.info.is_none() {
                return;
            }
            let position = self.dsp_requested_position();
            if self.cancel_dsp_acquisition()
                && self.info.as_ref().is_some_and(|info| info.has_video)
            {
                if let Some(position) = position {
                    self.seek_with_play_state(
                        position.resolve(self.position()),
                        false,
                        SeekOrigin::Internal(InternalContinuation::Dsp),
                    );
                    self.engine
                        .lock()
                        .unwrap()
                        .apply_internal_continuation(true, InternalContinuation::Dsp);
                }
            }
            return;
        }

        let completion = {
            let mut pending = self.dsp_handoff.lock().unwrap();
            let LocalDspAcquisition::Waiting(current) = &*pending else {
                return;
            };
            match current.handoff.receiver.try_recv() {
                Ok(result) => match std::mem::replace(&mut *pending, LocalDspAcquisition::Idle) {
                    LocalDspAcquisition::Waiting(request) => Some((request, result)),
                    _ => unreachable!(),
                },
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    match std::mem::replace(&mut *pending, LocalDspAcquisition::Idle) {
                        LocalDspAcquisition::Waiting(request) => {
                            Some((request, audio::LocalDspHandoffResult::Cancelled))
                        }
                        _ => unreachable!(),
                    }
                }
            }
        };
        let Some((pending, result)) = completion else {
            return;
        };
        let request = pending.handoff.request;
        let coordinator = pending.handoff.coordinator;
        let requested_position_secs = pending.requested_position.resolve(self.position());
        if !coordinator.is_desired(request)
            && !(matches!(result, audio::LocalDspHandoffResult::TimedOut)
                && coordinator.is_latest_request(request))
        {
            if coordinator.local_dry_resume_allowed() {
                self.seek_with_play_state(
                    requested_position_secs,
                    false,
                    SeekOrigin::Internal(InternalContinuation::Dsp),
                );
                self.engine
                    .lock()
                    .unwrap()
                    .apply_internal_continuation(true, InternalContinuation::Dsp);
            }
            return;
        }
        match result {
            audio::LocalDspHandoffResult::Ready(handoff) => {
                self.seek_with_play_state(
                    requested_position_secs,
                    false,
                    SeekOrigin::Internal(InternalContinuation::Dsp),
                );
                if handoff.grant() {
                    self.engine
                        .lock()
                        .unwrap()
                        .apply_internal_continuation(true, InternalContinuation::Dsp);
                } else if coordinator.local_dry_resume_allowed() {
                    self.engine
                        .lock()
                        .unwrap()
                        .apply_internal_continuation(true, InternalContinuation::Dsp);
                }
            }
            audio::LocalDspHandoffResult::TimedOut | audio::LocalDspHandoffResult::ResetFailed => {
                if matches!(result, audio::LocalDspHandoffResult::TimedOut) {
                    crate::logger::log("local DSP handoff timeout; resuming without DSP");
                }
                self.seek_with_play_state(
                    requested_position_secs,
                    false,
                    SeekOrigin::Internal(InternalContinuation::Dsp),
                );
                coordinator.cancel(request);
                if coordinator.local_dry_resume_allowed() {
                    self.engine
                        .lock()
                        .unwrap()
                        .apply_internal_continuation(true, InternalContinuation::Dsp);
                }
            }
            audio::LocalDspHandoffResult::Cancelled => {}
        }
    }

    fn play_requested_perf_fields(&self) -> [(&'static str, serde_json::Value); 8] {
        use serde_json::Value;
        [
            ("seek_serial", Value::from(self.clock.current_seek_serial())),
            ("engine_state", Value::from(self.engine_state_name())),
            ("clock_now", Value::from(self.clock.now_secs())),
            (
                "last_displayed_pts",
                serde_json::json!(self.last_displayed_pts_secs()),
            ),
            (
                "frame_step_active",
                Value::from(self.is_frame_step_active()),
            ),
            ("is_seeking", Value::from(self.clock.is_seeking())),
            (
                "audio_audible_pts",
                serde_json::json!(self.audio_diagnostics.load_audio_audible_pts()),
            ),
            ("video_rx_len", Value::from(self.decode.video_rx.len())),
        ]
    }

    fn emit_play_requested_perf(&self) {
        if crate::perf::is_enabled() {
            crate::perf::event(
                "video",
                "play_requested",
                None,
                0,
                &self.play_requested_perf_fields(),
            );
        }
    }

    pub fn toggle_play(&self) {
        #[cfg(windows)]
        if self.pause_dsp_acquisition_for_user() {
            return;
        }
        if self.is_at_eof() || !self.intent_playing() {
            self.emit_play_requested_perf();
            self.register_playback_start(PlaybackStartOrigin::UserPlay);
        } else {
            self.engine.lock().unwrap().discard_playback_start();
        }
        // EOF で停止中に Space を押されたら 0 から再生し直す (replay)。
        // 通常の再生中は単純トグル。
        //
        // demux の先読み完了は再生終了ではない。pause で clock が停止していても
        // 出力待ちの packet / frame / audio が残るため、再生終了の唯一の owner である
        // engine の published Eof を使う。drain 後に tick が Eof を確定する。
        // user の Space 入力は明示的な seek 経路で epoch を一度だけ進める。
        if self.is_at_eof() {
            self.note_playback_move(SeekOrigin::User);
            self.clear_frame_step_target();
            #[cfg(windows)]
            if self.begin_dsp_acquisition(LocalDspPosition::Exact(0.0)) {
                return;
            }
            self.clear_pending_user_seek();
            self.clock.request_seek(0.0);
            self.record_issued_seek(0.0);
            self.clear_audio_output_buffer();
            // 2026-05 root fix: `clock.set_playing(true)` の直書きは撤去。
            // 続く `handle_seek_request` → `apply_command(Play)` → engine 内部で
            // transition_to_seeking → transition_to_buffering → transition_to_playing
            // が走り、その中で `av_clock.engine_start_playing` が AvClock を更新する。
            //
            // engine 側にも seek を伝えて epoch を同期させる。user 操作の seek は
            // autoplay 強制 (= seek 後に Paused にならないように)。
            //
            // ⚠️ 呼び出し順は handle_seek_request → apply_command(Play):
            // 先に apply_command(Play) を呼ぶと state=Eof なら handle_play が内部で
            // handle_seek_request(0.0) を呼んで epoch++ し、続く明示 handle_seek_request
            // で **epoch が二重 ++** され、decoder からの SeekCompleted{epoch=serial}
            // が stale 判定されて捨てられる。先に handle_seek_request を呼べば
            // state=Seeking{0.0} に遷移し、続く apply_command(Play) は Seeking arm の
            // autoplay=true 設定だけ走る。
            let mut g = self.engine.lock().unwrap();
            g.handle_seek_request(0.0);
            g.apply_internal_continuation(true, InternalContinuation::Transport);
            return;
        }
        // 非 EOF: **intent 基準で方向決定** (Codex P2 2026-05-17)。
        // `is_playing()` は engine state=Playing のときだけ true なので、
        // Loading/Buffering/Seeking 中 (autoplay=true) に Space を押すと
        // `!is_playing()=true` から「再生したい」と誤判定して Pause→Play の往復になる。
        // intent_playing() は engine の autoplay 意図を直接読むので、準備中 + autoplay=true
        // でも `intent_playing()=true` となり、Space で正しく Pause へ遷移する。
        let new_playing = !self.intent_playing();
        if new_playing {
            self.clear_frame_step_target();
        } else {
            self.clear_pending_user_seek();
        }
        self.dispatch_play_pause(new_playing, InternalContinuation::Transport);
    }

    pub(crate) fn bind_playback_viewer_context(&self, viewer_context: u64) {
        self.engine
            .lock()
            .unwrap()
            .bind_playback_viewer_context(viewer_context);
    }

    pub(crate) fn classify_pending_playback_start(&self, origin: PlaybackStartOrigin) {
        self.engine
            .lock()
            .unwrap()
            .classify_pending_playback_start(origin);
    }

    pub fn register_playback_start(&self, origin: PlaybackStartOrigin) {
        self.cancel_frame_jump();
        self.engine.lock().unwrap().register_playback_start(origin);
    }

    pub(crate) fn playback_success_is_current(&self, id: u64) -> bool {
        self.engine.lock().unwrap().playback_success_is_current(id)
    }

    #[cfg(test)]
    pub(crate) fn pending_playback_success_for_test(&self) -> Option<PlaybackSuccess> {
        self.engine
            .lock()
            .unwrap()
            .pending_playback_success_for_test()
    }

    pub fn take_playback_success(&self) -> Option<PlaybackSuccess> {
        self.engine.lock().unwrap().take_playback_success()
    }

    /// Explicit user/source request. Internal resumes must use the continuation API.
    pub fn set_playing_with_origin(&self, p: bool, origin: PlaybackStartOrigin) {
        #[cfg(windows)]
        if !p && self.pause_dsp_acquisition_for_user() {
            return;
        }
        if p {
            self.register_playback_start(origin);
        } else {
            self.engine.lock().unwrap().discard_playback_start();
        }
        self.set_playing_internal(p, InternalContinuation::Transport);
    }

    #[cfg(test)]
    pub(crate) fn confirm_playback_start_for_test(&self, origin: PlaybackStartOrigin) {
        let mut actor = self.engine.lock().unwrap();
        if actor.published_state_code() == engine::actor::state_code::IDLE {
            actor.begin_loading();
            let epoch = actor.current_seek_epoch();
            actor.handle_decoder_event(engine::state::DecoderEvent::InfoReceived {
                epoch,
                duration_secs: 30.0,
                has_audio: false,
                has_video: true,
            });
        }
        actor.register_playback_start(origin);
        actor.apply_internal_continuation(true, InternalContinuation::Transport);
        let epoch = actor.current_seek_epoch();
        actor
            .handle_decoder_event(engine::state::DecoderEvent::FirstFrameReady { epoch, pts: 0.0 });
    }

    pub(crate) fn set_auto_presentation_reader(
        &self,
        reader: crate::effetune::gui_gate::AutoPresentationReader,
    ) {
        self.engine
            .lock()
            .unwrap()
            .set_auto_presentation_reader(reader);
    }

    /// Compatibility transport continuation; never infer a user start from this API.
    pub fn set_playing(&self, p: bool) {
        self.set_playing_internal(p, InternalContinuation::Transport);
    }

    pub fn set_playing_internal(&self, p: bool, continuation: InternalContinuation) {
        if p {
            self.cancel_frame_jump();
        }
        #[cfg(windows)]
        if !p && self.cancel_dsp_acquisition() {
            self.engine
                .lock()
                .unwrap()
                .apply_internal_continuation(false, continuation);
            return;
        }
        // **intent 基準で dispatch 判定** (Codex P2 2026-05-17): 旧版は
        // `prev = self.clock.is_playing()` を見ていたが、`is_playing()` は engine state
        // が Playing のときだけ true なので、Loading/Buffering/Seeking 中 (autoplay=true)
        // に `set_playing(false)` が呼ばれても `prev=false, p=false` で dispatch skip
        // → autoplay=true のまま準備完了し勝手に再生開始するバグになる。
        // `intent_playing()` を見れば「現状再生したいか」が分かるので、UI の意図と
        // engine の意図がずれているとき正しく dispatch する。
        let prev_intent = self.intent_playing();
        if crate::perf::is_enabled() && p && (!prev_intent || self.is_at_eof()) {
            self.emit_play_requested_perf();
        }
        crate::logger::log(format!(
            "[video-debug] set_playing({p}) called: prev_intent={prev_intent} is_playing={} engine_state={} seek_serial={} video_rx_len={} audio_rx_len={}",
            self.clock.is_playing(),
            self.engine_state_name(),
            self.clock.current_seek_serial(),
            self.decode.video_rx.len(),
            self.decode.audio_rx.len()
        ));
        if p {
            self.clear_frame_step_target();
        } else {
            self.clear_pending_user_seek();
        }
        // **EOF replay 特例**: EofReached が engine に配線された後 (2026-05-18) は
        // engine.state=Eof / opts.autoplay は handle_pause で false に降ろされない限り
        // true を維持する。「autoplay=true で EOF に達した状態」では
        // `prev_intent=true, p=true` で通常なら dispatch skip 扱いになるが、ユーザーが
        // play ボタンを押したときは replay (= 0 から再生) を期待する。EOF + p=true は
        // 強制 dispatch することで `handle_play` の Eof arm (= `handle_seek_request(0)` +
        // autoplay 強制) を発火させ replay する。
        let force_dispatch = p && self.is_at_eof();
        if force_dispatch {
            self.note_playback_move(SeekOrigin::User);
        }
        #[cfg(windows)]
        if force_dispatch && self.begin_dsp_acquisition(LocalDspPosition::Exact(0.0)) {
            return;
        }
        #[cfg(windows)]
        let needs_dsp_acquisition = p
            && self
                .audio
                .as_ref()
                .is_some_and(|audio| audio.has_applicable_dsp() && !audio.has_dsp_token());
        #[cfg(not(windows))]
        let needs_dsp_acquisition = false;
        if prev_intent != p || force_dispatch || needs_dsp_acquisition {
            self.dispatch_play_pause(p, continuation);
        }
        crate::logger::log(format!(
            "[video-debug] set_playing({p}) done: engine_state={} playing={} intent={} seek_serial={}",
            self.engine_state_name(),
            self.clock.is_playing(),
            self.intent_playing(),
            self.clock.current_seek_serial()
        ));
    }

    // 配信が時計なしトランスコードへ移り、再生器から映像 tap / 音声 tap / ローカル出力
    // ミュートを取り出す入口は無くなった。呼ばれない扉を残すと「配信は再生器から取れる」
    // という読み方が生き続けるので閉じてある。

    pub(crate) fn clear_audio_output_buffer(&self) {
        if let Some(audio) = &self.audio {
            audio.clear_buffer(&self.clock);
        }
    }

    pub(crate) fn close_audio_output(&self) {
        if let Some(request) = self.clock.audio_output_request.get() {
            request.close();
        }
    }

    fn clear_pending_user_seek(&self) {
        if let Ok(mut state) = self.user_seek_coalesce.lock() {
            if state.pending_target_secs.take().is_some() {
                self.note_playback_move(SeekOrigin::User);
            }
        }
    }

    /// Latest requested position for operations that choose a target from the
    /// current position. Display and saved playback positions still use position().
    /// Latest requested position for operations that select a target. Display and
    /// saved playback position must continue to use the clock/presentation APIs.
    pub(crate) fn user_seek_base_secs(&self) -> f64 {
        let (pending, issued) = self
            .user_seek_coalesce
            .lock()
            .ok()
            .map(|state| (state.pending_target_secs, state.last_issued))
            .unwrap_or((None, None));
        if let Some(target) = pending {
            return target;
        }
        #[cfg(windows)]
        if let Some(position) = self.dsp_requested_position() {
            return position.resolve(self.position());
        }
        if !self.is_at_eof()
            && !self.info.as_ref().is_some_and(|info| !info.has_video)
            && let Some(issued) = issued.filter(|issued| {
                issued.serial == self.clock.current_seek_serial()
                    && !self.clock.seek_was_interrupted(issued.serial)
                    && self.displayed_frame_seq.load(Ordering::Acquire) <= issued.displayed_seq
            })
        {
            return issued.target_secs;
        }
        self.position()
    }

    /// マーカー移動用の直近の行き先。新しい状態は持たず、内部 seek で中断された要求は除く。
    pub(crate) fn marker_landed_secs(&self) -> Option<f64> {
        let (pending, issued) = {
            let state = self.user_seek_coalesce.lock().ok()?;
            (state.pending_target_secs, state.last_issued)
        };
        if let Some(target) = pending {
            return Some(target);
        }
        #[cfg(windows)]
        if let Some(LocalDspPosition::Exact(target)) = self.dsp_requested_position() {
            return Some(target);
        }
        issued
            .filter(|issued| {
                !self.is_at_eof()
                    && issued.serial == self.clock.current_seek_serial()
                    && !self.clock.seek_was_interrupted(issued.serial)
            })
            .map(|issued| issued.target_secs)
    }

    /// Position of the frame the user is marking. Keep click-time fallbacks for
    /// snapshot commands, but frame stepping always follows the published picture.
    pub(crate) fn current_marker_secs(&self) -> f64 {
        self.current_marker_secs_or(self.user_seek_base_secs())
    }

    pub(crate) fn current_marker_secs_or(&self, fallback: f64) -> f64 {
        if self.is_frame_step_active() {
            self.last_displayed_pts_secs()
                .unwrap_or_else(|| self.position())
        } else {
            fallback
        }
    }

    #[cfg(windows)]
    fn dsp_requested_position(&self) -> Option<LocalDspPosition> {
        match &*self.dsp_handoff.lock().unwrap() {
            LocalDspAcquisition::AwaitingMetadata(position) => Some(*position),
            LocalDspAcquisition::Waiting(pending) => Some(pending.requested_position),
            LocalDspAcquisition::Idle => None,
        }
    }

    #[cfg(windows)]
    fn update_dsp_seek_target(&self, target_secs: f64) -> bool {
        match &mut *self.dsp_handoff.lock().unwrap() {
            LocalDspAcquisition::AwaitingMetadata(position) => {
                *position = LocalDspPosition::Exact(target_secs);
                true
            }
            LocalDspAcquisition::Waiting(pending) => {
                pending.requested_position = LocalDspPosition::Exact(target_secs);
                true
            }
            LocalDspAcquisition::Idle => false,
        }
    }

    /// A configuration seek supersedes a DSP handoff while preserving its original
    /// play request and position. The engine is deliberately paused during handoff,
    /// so its autoplay intent and the last displayed frame are not the request owner.
    fn configuration_seek_position_and_intent(&self) -> (f64, bool) {
        let should_play = self.intent_playing();
        #[cfg(windows)]
        if let Some(requested) = self.dsp_requested_position() {
            return (requested.resolve(self.position()), true);
        }
        (self.configuration_seek_base_secs(), should_play)
    }

    /// The seek target wins only while it has not produced a displayed frame.
    /// Otherwise use the last real frame, including during demux EOF drain:
    /// the clock can already be beyond the last decodable video frame then.
    fn configuration_seek_base_secs(&self) -> f64 {
        if self.is_frame_step_active() {
            return self
                .last_displayed_pts_secs()
                .unwrap_or_else(|| self.position());
        }
        if let Ok(state) = self.user_seek_coalesce.lock() {
            if let Some(target) = state.pending_target_secs {
                return target;
            }
            if self.info.as_ref().is_some_and(|info| !info.has_video) {
                // Audio-only has no displayed-frame sequence to retire an
                // issued seek. The audio clock is its position source.
                return self.position();
            }
            if let Some(issued) = state.last_issued.filter(|issued| {
                issued.serial == self.clock.current_seek_serial()
                    && !self.clock.seek_was_interrupted(issued.serial)
            }) {
                // Audio output can clear the clock override before video has
                // displayed the seek result, or leave it set after display.
                // The display sequence identifies which side of that boundary
                // the choice belongs to, independently of the audio callback.
                if self.displayed_frame_seq.load(Ordering::Acquire) <= issued.displayed_seq {
                    return issued.target_secs;
                }
                return self
                    .last_displayed_pts_secs()
                    .unwrap_or_else(|| self.position());
            }
        }
        if self.clock.is_seeking()
            && !self
                .clock
                .seek_was_interrupted(self.clock.current_seek_serial())
        {
            // During an issued seek, position() is the target override. The
            // old displayed frame can still belong to the previous generation.
            return self.position();
        }
        self.last_displayed_pts_secs()
            .unwrap_or_else(|| self.position())
    }

    fn note_playback_move(&self, origin: SeekOrigin) {
        self.cancel_frame_jump();
        let is_loop = match origin {
            SeekOrigin::User | SeekOrigin::Internal(InternalContinuation::Transport) => false,
            SeekOrigin::Internal(InternalContinuation::Loop) => true,
            SeekOrigin::Internal(
                InternalContinuation::Normalize
                | InternalContinuation::Seek
                | InternalContinuation::Dsp
                | InternalContinuation::AudioTrack,
            ) => return,
        };
        self.playback_moves.lock().unwrap().record(is_loop);
    }

    pub(crate) fn playback_moves(&self) -> playback_moves::PlaybackMoves {
        *self.playback_moves.lock().unwrap()
    }

    pub(crate) fn loop_position_secs(&self) -> f64 {
        loop_selection_position(&self.clock, &self.user_seek_coalesce.lock().unwrap())
    }

    pub(crate) fn marker_selection_position_secs(&self) -> f64 {
        let pending = self.user_seek_coalesce.lock().unwrap().pending_target_secs;
        if let Some(target) = pending {
            return target;
        }
        #[cfg(windows)]
        if let Some(position) = self.dsp_requested_position() {
            return position.resolve(self.position());
        }
        self.loop_position_secs()
    }

    fn issue_user_seek_locked(
        &self,
        state: &mut UserSeekCoalesceState,
        target_secs: f64,
        should_play: bool,
    ) {
        let displayed_seq_at_issue = self.displayed_frame_seq.load(Ordering::Acquire);
        self.clock.request_seek(target_secs);
        self.clear_audio_output_buffer();
        // Set intent after the seek transition (EOF replay advances the epoch once).
        // A paused seek never passes through Play, including coalesced requests.
        let mut g = self.engine.lock().unwrap();
        g.handle_seek_request(target_secs);
        g.apply_internal_continuation(should_play, InternalContinuation::Seek);
        state.pending_target_secs = None;
        state.last_issued = Some(IssuedUserSeek {
            target_secs,
            serial: self.clock.current_seek_serial(),
            at: std::time::Instant::now(),
            displayed_seq: displayed_seq_at_issue,
        });
    }

    fn record_issued_seek(&self, target_secs: f64) {
        let mut state = self.user_seek_coalesce.lock().unwrap();
        state.last_issued = Some(IssuedUserSeek {
            target_secs,
            serial: self.clock.current_seek_serial(),
            at: std::time::Instant::now(),
            displayed_seq: self.displayed_frame_seq.load(Ordering::Acquire),
        });
    }

    fn request_user_seek(&self, target_secs: f64, should_play: bool) {
        let target = self.clamp_seek_target(target_secs);
        let mut state = self.user_seek_coalesce.lock().unwrap();
        let now = std::time::Instant::now();
        let displayed_seq = self.displayed_frame_seq.load(Ordering::Acquire);
        // Establish new play intent immediately. Pending owns only a position;
        // later issuance reads the engine intent, including intervening Space input.
        if should_play != self.intent_playing()
            || self.is_at_eof()
            || user_seek_ready_to_issue(&state, self.clock.is_seeking(), displayed_seq, now)
        {
            self.issue_user_seek_locked(&mut state, target, should_play);
        } else {
            state.pending_target_secs = Some(target);
            if crate::perf::is_enabled() {
                crate::perf::event(
                    "video",
                    "user_seek_coalesced",
                    None,
                    0,
                    &[
                        ("target", serde_json::Value::from(target)),
                        (
                            "displayed_seq",
                            serde_json::Value::from(displayed_seq as i64),
                        ),
                    ],
                );
            }
        }
    }

    fn maybe_issue_pending_user_seek(&self) -> Option<std::time::Duration> {
        let mut state = self.user_seek_coalesce.lock().unwrap();
        let Some(target) = state.pending_target_secs else {
            return None;
        };
        let now = std::time::Instant::now();
        let displayed_seq = self.displayed_frame_seq.load(Ordering::Acquire);
        if user_seek_ready_to_issue(&state, self.clock.is_seeking(), displayed_seq, now) {
            self.issue_user_seek_locked(&mut state, target, self.intent_playing());
            None
        } else {
            state.last_issued.map(|issued| {
                USER_SEEK_REISSUE_AFTER.saturating_sub(now.saturating_duration_since(issued.at))
            })
        }
    }

    /// 絶対シーク (シークバークリック / ブックマーク等)。
    /// target 以前の keyframe から target まで preroll trim し、target ぴったりに着地する。
    /// target は `[0, duration - 0.1s)` にクランプされる。
    /// PreserveIntent は一時停止を維持する。engine EOF 後と StartPlayback は再生を始める。
    pub fn seek(&self, target_secs: f64, playback: SeekPlayback, origin: SeekOrigin) {
        let should_play = self.seek_play_intent(playback);
        if should_play {
            self.register_seek_playback_start(origin);
        }
        self.clear_frame_step_target();
        let clamped = self.clamp_seek_target(target_secs);
        self.note_playback_move(origin);
        #[cfg(windows)]
        {
            self.cancel_dsp_acquisition();
            if should_play && self.begin_dsp_acquisition(LocalDspPosition::Exact(clamped)) {
                return;
            }
        }
        crate::logger::log(format!(
            "[video-debug] seek({target_secs:.3}) called: clamped={clamped:.3} engine_state={} prev_seek_serial={} playing={} video_rx_len={} audio_rx_len={}",
            self.engine_state_name(),
            self.clock.current_seek_serial(),
            self.clock.is_playing(),
            self.decode.video_rx.len(),
            self.decode.audio_rx.len()
        ));
        self.request_user_seek(clamped, should_play);
        crate::logger::log(format!(
            "[video-debug] seek({target_secs:.3}) dispatched: engine_state={} seek_serial={} playing={} video_rx_len={} audio_rx_len={}",
            self.engine_state_name(),
            self.clock.current_seek_serial(),
            self.clock.is_playing(),
            self.decode.video_rx.len(),
            self.decode.audio_rx.len()
        ));
    }

    fn seek_play_intent(&self, playback: SeekPlayback) -> bool {
        playback == SeekPlayback::StartPlayback
            || self.is_at_eof()
            || self.configuration_seek_position_and_intent().1
    }

    /// シークストリップ確定用。seek と同じ意図規則で即時に 1 回の precise seek を発行する。
    pub fn seek_immediate(&self, target_secs: f64, playback: SeekPlayback, origin: SeekOrigin) {
        self.seek_with_play_state(target_secs, self.seek_play_intent(playback), origin);
    }

    /// Configuration / DSP seek with an explicitly resolved intent, without coalescing.
    pub fn seek_with_play_state(&self, target_secs: f64, should_play: bool, origin: SeekOrigin) {
        if should_play {
            self.register_seek_playback_start(origin);
        }
        self.clear_frame_step_target();
        let clamped = self.clamp_seek_target(target_secs);
        self.note_playback_move(origin);
        #[cfg(windows)]
        if should_play {
            self.cancel_dsp_acquisition();
            if self.begin_dsp_acquisition(LocalDspPosition::Exact(clamped)) {
                return;
            }
        }
        #[cfg(windows)]
        if !should_play {
            self.cancel_dsp_acquisition();
        }
        if should_play {
            let mut state = self.user_seek_coalesce.lock().unwrap();
            self.issue_user_seek_locked(&mut state, clamped, true);
        } else {
            // paused seek 専用遷移を使い、途中で Play 状態を作らず到着後も停止を維持する。
            self.seek_paused_internal(clamped);
        }
    }

    /// mIV Remote の seek request は応答した generation と実際の decoder seek を
    /// 1 対 1 に対応させる。通常 UI の連打 coalescing を通すと、進行中 seek の後で
    /// serial が遅れて進み、HTTP に返した generation が即 stale になり得るため使わない。
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Retain the realtime Remote seek/generation contract with its lifecycle; current Remote uses a separate clockless generation"
        )
    )]
    pub(crate) fn seek_for_remote_streaming(&self, target_secs: f64) {
        self.note_playback_move(SeekOrigin::User);
        self.clear_frame_step_target();
        let clamped = self.clamp_seek_target(target_secs);
        let mut state = self.user_seek_coalesce.lock().unwrap();
        self.issue_user_seek_locked(&mut state, clamped, true);
    }

    /// Freeze every player-owned input needed to start a clockless remote generation.
    ///
    /// `pending_resume_secs` is consumed only after metadata supplies the duration and
    /// `sanitize_resume_for_duration` has selected either the saved resume point or the start.
    /// When a resume is selected, `request_seek` synchronously publishes that target through
    /// `position_secs`, so the source origin is already final even though a paused player can keep
    /// its seek override indefinitely. We therefore must not wait for `clock.is_seeking()` here.
    ///
    /// The remote player is opened with autoplay disabled and is metadata-only. The opened audio
    /// stream is fixed here for both transcode and the generation worker's independent Norm lookup.
    pub(crate) fn remote_stream_start_inputs(&self) -> Option<RemoteStreamStartInputs> {
        let info = self.info.as_ref()?;
        if self.pending_resume_secs.is_some() {
            return None;
        }
        Some(RemoteStreamStartInputs {
            duration_secs: info.duration_secs,
            has_video: info.has_video,
            has_audio: info.has_audio,
            source_origin_secs: self.position_secs(),
            audio_stream_index: info.opened_audio_stream_index?,
            default_audio_stream_index: info.default_audio_stream_index,
        })
    }

    pub(crate) fn log_remote_start_failure(&self, code: &str, detail: &str) {
        let readiness = self.engine.lock().unwrap().readiness_snapshot();
        let queued_events = self.engine_event_rx.len();
        let raw_pending_secs = self.clock.audio_raw_pending_secs();
        let processed_secs = self.clock.audio_processed_secs();
        let audio_tx_queued_secs = self.clock.audio_tx_queued_secs();
        let video_waiting = readiness.video_required && !readiness.video_ready;
        let audio_waiting = readiness.audio_required && !readiness.audio_ready;
        let clock_seeking = self.clock.is_seeking();
        crate::logger::log(format!(
            "[remote-video] start failed: code={code} detail={detail:?} state={} epoch={} video_waiting={video_waiting} audio_waiting={audio_waiting} video_required={} video_ready={} audio_required={} audio_ready={} queued_engine_events={} clock_seeking={clock_seeking} audio_raw_pending_secs={raw_pending_secs:.3} audio_processed_secs={processed_secs:.3} audio_tx_queued_secs={audio_tx_queued_secs:.3}",
            readiness.state,
            readiness.epoch,
            readiness.video_required,
            readiness.video_ready,
            readiness.audio_required,
            readiness.audio_ready,
            queued_events
        ));
        if crate::perf::is_enabled() {
            crate::perf::event(
                "remote_video",
                "start_failed",
                None,
                0,
                &[
                    ("code", serde_json::Value::from(code)),
                    ("engine_state", serde_json::Value::from(readiness.state)),
                    ("epoch", serde_json::Value::from(readiness.epoch as i64)),
                    (
                        "video_required",
                        serde_json::Value::from(readiness.video_required),
                    ),
                    (
                        "video_ready",
                        serde_json::Value::from(readiness.video_ready),
                    ),
                    ("video_waiting", serde_json::Value::from(video_waiting)),
                    (
                        "audio_required",
                        serde_json::Value::from(readiness.audio_required),
                    ),
                    (
                        "audio_ready",
                        serde_json::Value::from(readiness.audio_ready),
                    ),
                    ("audio_waiting", serde_json::Value::from(audio_waiting)),
                    ("clock_seeking", serde_json::Value::from(clock_seeking)),
                    (
                        "queued_engine_events",
                        serde_json::Value::from(queued_events as i64),
                    ),
                    (
                        "audio_raw_pending_secs",
                        serde_json::Value::from(raw_pending_secs),
                    ),
                    (
                        "audio_processed_secs",
                        serde_json::Value::from(processed_secs),
                    ),
                    (
                        "audio_tx_queued_secs",
                        serde_json::Value::from(audio_tx_queued_secs),
                    ),
                ],
            );
        }
    }

    #[cfg(test)]
    fn enqueue_remote_seek_readiness_for_test(&self) {
        let epoch = self.clock.current_seek_serial();
        self.engine_event_tx
            .send(EngineEvent::Decoder(
                engine::state::DecoderEvent::SeekCompleted {
                    epoch,
                    actual_pts: self.clock.now_secs(),
                },
            ))
            .unwrap();
        self.engine_event_tx
            .send(EngineEvent::Decoder(
                engine::state::DecoderEvent::FirstFrameReady {
                    epoch,
                    pts: self.clock.now_secs(),
                },
            ))
            .unwrap();
        self.engine_event_tx
            .send(EngineEvent::Audio(engine::state::AudioEvent::BufferReady {
                epoch,
                pts: self.clock.now_secs(),
                wall_now: std::time::Instant::now(),
            }))
            .unwrap();
    }

    #[cfg(test)]
    pub(crate) fn set_pending_remote_resume_for_test(&mut self, target_secs: f64) {
        self.pending_resume_secs = Some(crate::settings::VideoResumePosition::Media(target_secs));
    }

    #[cfg(test)]
    pub(crate) fn apply_pending_remote_resume_for_test(&mut self) {
        if let Some(crate::settings::VideoResumePosition::Media(target_secs)) =
            self.pending_resume_secs.take()
        {
            let epoch = self.clock.current_seek_serial();
            self.engine.lock().unwrap().handle_decoder_event(
                engine::state::DecoderEvent::InfoReceived {
                    epoch,
                    duration_secs: 30.0,
                    has_audio: true,
                    has_video: true,
                },
            );
            self.clock.request_seek(target_secs);
            self.engine.lock().unwrap().handle_seek_request(target_secs);
            // Mirror the real paused metadata player: readiness reaches the actor, but without
            // playback consuming a frame/sample the clock seek override remains set.
            self.enqueue_remote_seek_readiness_for_test();
        }
    }

    #[cfg(test)]
    pub(crate) fn clock_is_seeking_for_test(&self) -> bool {
        self.clock.is_seeking()
    }

    /// 相対シーク (←→ ホットキー)。
    /// 絶対シークと同じ precise seek を使う。target 前の keyframe preview は表示せず、
    /// 現在フレームを保ったまま target 到達 frame を待つ。
    /// 再生意図は絶対シークと同じ規則で指定する。
    ///
    /// 既に先頭 / 末尾に居て要求方向へ実質シークできない場合は、シークを発行せず
    /// [`RelativeSeekOutcome::AtStart`] / [`AtEnd`](RelativeSeekOutcome::AtEnd) を
    /// 返す。`info.duration_secs` はコンテナ尺で最終フレームより後ろのことが多く、
    /// 末尾でシークを発行すると decoder が target 付近のフレームを返せず
    /// 「シーク中...」表示が固着する。呼び出し側はこの戻り値を見て境界トーストに
    /// 振り替える。
    ///
    /// さらに境界を検出した時点で、pending な user seek と seek override を
    /// 明示クリアする。直前の相対シークが末尾付近を target にして「シーク中...」
    /// 固着 (= override が通常経路で解除されないまま) になっているケースを、
    /// この境界判定のタイミングで回収して HUD 表示を正常化するため。
    pub fn seek_relative(
        &self,
        delta_secs: f64,
        playback: SeekPlayback,
        origin: SeekOrigin,
    ) -> RelativeSeekOutcome {
        let cur = self.user_seek_base_secs();
        let raw = (cur + delta_secs).max(0.0);
        let target = self.clamp_seek_target(raw);
        // 境界判定。先頭側と末尾側で **判定式そのものが違う** ことに注意。
        //
        // - **末尾側** (`delta > 0`): `target <= cur + 許容差`。動画が EOF で停止すると
        //   `cur` が clamp 上限 (`duration - 0.1`) 付近に張り付くので、許容差は狭くて
        //   よい。許容差はシーク粒度 (最小 1 秒) より小さく取る必要がある — そうしない
        //   と未 clamp の前進シーク (`target = cur + delta`) でも条件が成立してしまう。
        //
        // - **先頭側** (`delta < 0`): **`cur` の絶対位置**で判定する (`cur <= 許容差`)。
        //   再生中は `cur` が 0 から離れる方向にしか進まないため「再生開始直後に ← を
        //   押すと既に cur が 0 から離れていて AtStart にならない」(2026-05 報告)。
        //   ここで末尾側と同じ `target >= cur - 許容差` 形式を使うと、未 clamp の後退
        //   シークでは `target = cur - |delta|` なので、許容差 >= シーク粒度 (1 秒) の
        //   とき **常に成立**してしまい Shift+← (1 秒) が全く動かなくなる (2026-05 報告)。
        //   絶対位置判定なら粒度に依存せず、「先頭から 1 秒以内なら先頭扱い」で済む。
        const SEEK_START_BOUNDARY_TOLERANCE_SECS: f64 = 1.0;
        const SEEK_END_BOUNDARY_TOLERANCE_SECS: f64 = 0.01;
        let outcome = if delta_secs > 0.0 && target <= cur + SEEK_END_BOUNDARY_TOLERANCE_SECS {
            RelativeSeekOutcome::AtEnd
        } else if delta_secs < 0.0 && cur <= SEEK_START_BOUNDARY_TOLERANCE_SECS {
            RelativeSeekOutcome::AtStart
        } else {
            self.note_playback_move(origin);
            self.clear_frame_step_target();
            let should_play = self.seek_play_intent(playback);
            if should_play {
                self.register_seek_playback_start(origin);
            }
            // Relative navigation must not acquire a token from another local
            // player that owns the shared DSP. Only an already-running handoff
            // owns a deferred play/position request to update here.
            #[cfg(windows)]
            if self.update_dsp_seek_target(target) {
                return RelativeSeekOutcome::Seeked;
            }
            self.request_user_seek(target, should_play);
            return RelativeSeekOutcome::Seeked;
        };
        // 境界に達したときの pending / override クリアは **`is_demux_exhausted()` のときだけ**
        // 行う (Codex P1 反映)。
        //
        // 末尾付近を target にした seek は decoder が target 以降のフレームを返せず、
        // 通常の override 解除経路 (post-seek フレーム / 音声の消費) が発火しないまま
        // 固着する。これを掃除するのがこのクリアの目的。だが `cur` は
        // `user_seek_base_secs()` (= coalesce 中の pending target を優先) なので、
        // ←→ 押しっぱなしで pending target が clamp に到達すると、**実シークはまだ
        // 手前を向いている (= 正当な進行中 seek)** のに AtStart/AtEnd になり得る。
        // ここで無条件にクリアすると、その正当な in-flight seek の override と、
        // まだ発行されていない pending seek を巻き込んで潰してしまう。
        //
        // `is_demux_exhausted()` は demux がファイル全体を読み切ったときだけ true になり、
        // 「override がもう post-seek フレームを得られない = 固着」状態と一致する。
        // false のときは進行中 / pending の seek は正当なので touch しない —
        // 通常の override 解除経路、または tick 側の保険 (`seek_eof_stuck_since`,
        // 1200ms) に回収を任せる。
        // `current_seek_serial()` を completed_serial に渡すことで、直近のシーク
        // 世代の override だけを CAS で外す (新しいシークが割り込んでいたら何もしない)。
        if self.clock.is_demux_exhausted() {
            self.clear_pending_user_seek();
            self.clock
                .mark_seek_interrupted(self.clock.current_seek_serial());
            self.clock
                .clear_seek_target_override(self.clock.current_seek_serial());
        }
        outcome
    }

    /// Same eligibility as toggle_play, before DSP/normalization can pause or seek the actor.
    /// The actor owns the final decision (including an already-pending autoplay start).
    fn register_seek_playback_start(&self, origin: SeekOrigin) {
        if origin == SeekOrigin::User && (self.is_at_eof() || !self.intent_playing()) {
            self.register_playback_start(PlaybackStartOrigin::UserPlay);
        }
    }

    /// フレーム送り用の精密シーク。到着後は必ず一時停止状態に保つ。
    pub fn seek_paused(&self, target_secs: f64) {
        self.engine.lock().unwrap().discard_playback_start();
        #[cfg(windows)]
        self.cancel_dsp_acquisition();
        self.clear_pending_user_seek();
        self.note_playback_move(SeekOrigin::User);
        self.clear_frame_step_target();
        self.seek_paused_internal(target_secs);
    }

    fn seek_paused_internal(&self, target_secs: f64) {
        self.clear_pending_user_seek();
        let clamped = self.clamp_seek_target(target_secs);
        self.seek_paused_clamped(clamped);
    }

    fn seek_paused_exact_internal(&self, target_secs: f64) {
        self.clear_pending_user_seek();
        self.seek_paused_clamped(self.clamp_exact_frame_target(target_secs));
    }

    fn seek_paused_clamped(&self, clamped: f64) {
        self.cancel_frame_jump();
        self.clock.request_seek(clamped);
        self.record_issued_seek(clamped);
        self.clear_audio_output_buffer();
        // 2026-05 root fix: `clock.set_playing(false)` の直書きは撤去。続く
        // `apply_command(Pause)` が transition_to_seeking → transition_to_paused
        // (== handle_seek_request 直後の Seeking state、その後の SeekCompleted +
        // FirstFrameReady で Paused 入場) 経由で AvClock を freeze する。
        let mut g = self.engine.lock().unwrap();
        g.handle_seek_request(clamped);
        g.apply_internal_continuation(false, InternalContinuation::Seek);
    }

    fn seek_paused_frame_step_internal(
        &self,
        seek_start_secs: f64,
        base_secs: f64,
        direction: i32,
    ) {
        self.seek_paused_frame_step_before_publish(seek_start_secs, base_secs, direction, || {});
    }

    fn seek_paused_frame_step_before_publish(
        &self,
        seek_start_secs: f64,
        base_secs: f64,
        direction: i32,
        before_publish: impl FnOnce(),
    ) {
        self.clear_pending_user_seek();
        let seek_start = self.clamp_exact_frame_target(seek_start_secs);
        let base = self.clamp_exact_frame_target(base_secs);
        self.clock
            .request_frame_step_seek_with_before_publish(seek_start, base, direction, || {
                self.clear_audio_output_buffer();
                let mut g = self.engine.lock().unwrap();
                g.handle_frame_step_seek_request(base);
                g.apply_internal_continuation(false, InternalContinuation::Seek);
                drop(g);
                before_publish();
            });
    }

    /// §1.1354 packet-counted multi-frame stepping.
    pub fn step_frames(&self, direction: i32, count: usize) {
        self.step_frames_launch(
            direction,
            count,
            |player, base, direction, count, interval, cancel, tx| {
                let path = player.path.clone();
                let wake = player.ui_wake.clone();
                if let Err(error) = std::thread::Builder::new()
                    .name("video-frame-jump".into())
                    .spawn(move || {
                        let target =
                            frame_jump::resolve(&path, base, direction, count, interval, &cancel);
                        let _ = tx.send(target);
                        wake.wake();
                    })
                {
                    crate::logger::log(format!("frame_jump: worker spawn: {error}"));
                    player.ui_wake.wake();
                }
            },
        );
    }

    fn step_frames_launch(
        &self,
        direction: i32,
        count: usize,
        launch: impl FnOnce(
            &Self,
            f64,
            i32,
            usize,
            f64,
            Arc<AtomicBool>,
            crossbeam_channel::Sender<Option<f64>>,
        ),
    ) {
        if !self.info.as_ref().is_some_and(|info| info.has_video) {
            return;
        }
        if self.frame_jump.lock().unwrap().is_some() {
            return;
        }
        if count <= 1 {
            self.step_frame(direction);
            return;
        }
        if direction == 0
            || (self.clock.is_seeking()
                && frame_step_waiting_for_display(
                    self.frame_step_base(),
                    self.frame_step_issued_display_seq.load(Ordering::Acquire),
                    self.displayed_frame_seq.load(Ordering::Acquire),
                ))
        {
            return;
        }
        let displayed_seq = self.displayed_frame_seq.load(Ordering::Acquire);
        let issued_seq = self.frame_step_issued_display_seq.load(Ordering::Acquire);
        let pending_base = self
            .frame_step_base()
            .filter(|_| issued_seq == FRAME_STEP_NO_PENDING_SEQ || issued_seq == displayed_seq);
        let base = frame_step_base_secs(
            pending_base,
            self.last_displayed_pts_secs(),
            self.position(),
        );
        self.set_playing(false);
        self.engine.lock().unwrap().discard_playback_start();
        self.clear_pending_user_seek();
        #[cfg(windows)]
        self.cancel_dsp_acquisition();
        let serial = self.current_seek_serial();
        let direction = direction.signum();
        let interval = frame_step_interval_secs(self.info.as_ref().unwrap().avg_fps);
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = crossbeam_channel::bounded(1);
        *self.frame_jump.lock().unwrap() = Some(frame_jump::Pending {
            rx,
            cancel: cancel.clone(),
            base,
            direction,
            count,
            serial,
        });
        #[cfg(test)]
        assert!(count > 1, "one frame must use step_frame");
        #[cfg(test)]
        if frame_jump_player_tests::record_frame_move(direction, count) {
            return;
        }
        launch(self, base, direction, count, interval, cancel, tx);
    }

    fn cancel_frame_jump(&self) {
        self.frame_jump.lock().unwrap().take();
    }

    fn poll_frame_jump(&self) {
        #[cfg(windows)]
        let dsp_pending = !matches!(*self.dsp_handoff.lock().unwrap(), LocalDspAcquisition::Idle);
        #[cfg(not(windows))]
        let dsp_pending = false;
        let serial = self.current_seek_serial();
        let invalid = self.intent_playing() || dsp_pending;
        {
            let mut slot = self.frame_jump.lock().unwrap();
            if invalid
                || slot
                    .as_ref()
                    .is_some_and(|pending| pending.serial != serial)
            {
                slot.take();
                return;
            }
        }
        let ready = {
            let mut slot = self.frame_jump.lock().unwrap();
            let Some(pending) = slot.as_ref() else {
                return;
            };
            match pending.rx.try_recv() {
                Ok(target) => Some((slot.take().unwrap(), target)),
                Err(crossbeam_channel::TryRecvError::Empty) => None,
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    crate::logger::log("frame_jump: worker disconnected".to_owned());
                    Some((slot.take().unwrap(), None))
                }
            }
        };
        let Some((pending, target)) = ready else {
            return;
        };
        if pending.serial != self.current_seek_serial() || self.intent_playing() {
            return;
        }
        let interval =
            frame_step_interval_secs(self.info.as_ref().map_or(0.0, |info| info.avg_fps));
        let target = match target {
            Some(target) => self.clamp_exact_frame_target(target),
            None => self.clamp_seek_target(
                pending.base + f64::from(pending.direction) * pending.count as f64 * interval,
            ),
        };
        if (target - pending.base) * f64::from(pending.direction) <= 0.0 {
            return;
        }
        self.engine.lock().unwrap().discard_playback_start();
        #[cfg(windows)]
        self.cancel_dsp_acquisition();
        self.clear_pending_user_seek();
        self.note_playback_move(SeekOrigin::User);
        self.clear_frame_step_target();
        self.seek_paused_exact_internal(target);
        // Keep the picture we left, as one-frame stepping does. If no picture comes,
        // the next press must start from what is still shown, not from `target`.
        self.frame_step_base_bits
            .store(pending.base.to_bits(), Ordering::Release);
        self.frame_step_issued_display_seq.store(
            self.displayed_frame_seq.load(Ordering::Acquire),
            Ordering::Release,
        );
    }

    /// 前後 1 フレームへ移動し、一時停止する。
    pub fn step_frame(&self, direction: i32) {
        #[cfg(test)]
        if frame_jump_player_tests::record_frame_move(direction, 1) {
            return;
        }
        if self.frame_jump.lock().unwrap().is_some() {
            return;
        }
        if direction == 0 {
            return;
        }
        let pending_step_base = self.frame_step_base();
        let displayed_seq = self.displayed_frame_seq.load(Ordering::Acquire);
        let issued_display_seq = self.frame_step_issued_display_seq.load(Ordering::Acquire);
        if self.clock.is_seeking()
            && frame_step_waiting_for_display(pending_step_base, issued_display_seq, displayed_seq)
        {
            return;
        }
        let pending_step_base = if pending_step_base.is_some()
            && issued_display_seq != FRAME_STEP_NO_PENDING_SEQ
            && issued_display_seq != displayed_seq
        {
            None
        } else {
            pending_step_base
        };
        let base = frame_step_base_secs(
            pending_step_base,
            self.last_displayed_pts_secs(),
            self.position(),
        );
        let avg_fps = self.info.as_ref().map(|i| i.avg_fps).unwrap_or(0.0);
        let direction = direction.signum();
        let frame_interval = frame_step_interval_secs(avg_fps);
        if direction < 0 && base <= frame_interval * 0.25 {
            return;
        }
        if direction > 0
            && self.info.as_ref().is_some_and(|info| {
                info.duration_secs > 0.0 && base >= info.duration_secs - frame_interval * 1.25
            })
        {
            return;
        }
        let seek_start = frame_step_seek_start_secs(base, avg_fps, direction);
        self.engine.lock().unwrap().discard_playback_start();
        self.clear_pending_user_seek();
        #[cfg(windows)]
        self.cancel_dsp_acquisition();
        self.frame_step_base_bits
            .store(base.to_bits(), Ordering::Release);
        self.frame_step_active.store(true, Ordering::Release);
        self.frame_step_issued_display_seq
            .store(displayed_seq, Ordering::Release);
        self.seek_paused_frame_step_internal(seek_start, base, direction);
    }

    /// シーク target を `[0, duration - 0.1s)` にクランプする。duration が
    /// 不明な (= info まだ来ていない) 場合は target をそのまま通す。
    pub(crate) fn clamp_seek_target(&self, target_secs: f64) -> f64 {
        let lower = target_secs.max(0.0);
        if let Some(info) = &self.info {
            if info.duration_secs > 0.2 {
                return lower.min(info.duration_secs - 0.1);
            }
        }
        lower
    }

    /// loop seek (= EOF からの自動ループ再開) 専用 target clamp。
    ///
    /// 通常の `clamp_seek_target` は `duration - 0.1` で頭打ちにするが、loop 用にこれを
    /// 使うと「loop_target_secs が duration 付近」のとき即 EOF → loop 再発火 → ... が
    /// 48ms 単位で繰り返される **スタッターループ** になる (T16, Claude R1-3)。
    /// Chapter / Bookmark ループの開始秒がたまたま末尾付近に設定された (例: 90 秒動画で
    /// チャプター開始が 89.5 秒) ケースで実害があった。
    ///
    /// 残再生 window が `SAFE_LOOP_MIN_REMAINING_SECS` (= 1.0 秒) 未満になる loop target は
    /// 0.0 に強制フォールバックする。これによりループは「全長を最初から」になり、stutter が
    /// 解消する (= ユーザー意図とは違う挙動だが、stutter loop よりは害が少ない無難な選択)。
    fn clamp_loop_seek_target(&self, target_secs: f64) -> f64 {
        use ab_repeat::SAFE_LOOP_MIN_REMAINING_SECS;
        let clamped = self.clamp_seek_target(target_secs);
        if let Some(info) = &self.info {
            if info.duration_secs > 0.0
                && (info.duration_secs - clamped) < SAFE_LOOP_MIN_REMAINING_SECS
            {
                return 0.0;
            }
        }
        clamped
    }

    fn clamp_exact_frame_target(&self, target_secs: f64) -> f64 {
        let lower = target_secs.max(0.0);
        if let Some(info) = &self.info {
            if info.duration_secs > 0.0 {
                return lower.min(info.duration_secs);
            }
        }
        lower
    }

    pub fn position(&self) -> f64 {
        self.clock.now_secs()
    }

    /// A saved resume remains authoritative until metadata resolves and validates it.
    /// In particular, the loading clock is zero for LegacyRaw and is not a new position.
    pub(crate) fn resume_position_for_save(&self, audio_mode_without_vst: bool) -> Option<f64> {
        if self.info.is_none() && self.pending_resume_secs.is_some() {
            return None;
        }
        // Pure audio mode hides the presenter, so its last displayed PTS stops advancing.
        // A visible VST host uses the ordinary video position instead.
        Some(if audio_mode_without_vst {
            self.position()
        } else {
            self.last_displayed_pts_secs()
                .unwrap_or_else(|| self.position())
        })
    }

    pub fn screenshot_target_secs(&self) -> f64 {
        self.last_displayed_pts_secs()
            .unwrap_or_else(|| self.position())
    }

    /// 最後に native presenter が `present()` 成功させた video frame の PTS (秒)。
    /// fast-swap で旧 source の最後の値が一時残るが、新 source の最初の present で
    /// 上書きされる。`f64::NAN` のときは `None` (= まだ何も表示していない)。
    /// `apply_normalize_gain_with_perf` などの perf event 出力時にも使う。
    pub(crate) fn last_displayed_pts_secs(&self) -> Option<f64> {
        let pts = f64::from_bits(self.last_displayed_pts_bits.load(Ordering::Acquire));
        if pts.is_finite() {
            Some(pts.max(0.0))
        } else {
            None
        }
    }

    /// `presenter.present()` 成功直後に書かれた A/V drift (signed ms)。
    /// `pts - clock.now_secs()` の値を `Source` 側で atomic に書く。
    /// + 方向 = 映像が音声より進んでいる、− 方向 = 遅れている。
    /// fast-swap でも同じ Arc を引き継ぐので overlay 表示が分断されない。
    pub fn av_drift_ms(&self) -> f32 {
        self.audio_diagnostics.load_av_drift_ms()
    }

    /// Identity of this player's assigned physical audio output, if one has been assigned.
    pub(crate) fn audio_stream_id(&self) -> Option<u64> {
        self.audio.as_ref().and_then(audio::AudioOutput::stream_id)
    }

    pub(crate) fn audio_request_id(&self) -> Option<u64> {
        self.audio.as_ref().and_then(audio::AudioOutput::request_id)
    }

    fn frame_step_base(&self) -> Option<f64> {
        let pts = f64::from_bits(self.frame_step_base_bits.load(Ordering::Acquire));
        if pts.is_finite() {
            Some(pts.max(0.0))
        } else {
            None
        }
    }

    fn clear_frame_step_target(&self) {
        self.frame_step_base_bits
            .store(f64::NAN.to_bits(), Ordering::Release);
        self.frame_step_active.store(false, Ordering::Release);
        self.frame_step_issued_display_seq
            .store(FRAME_STEP_NO_PENDING_SEQ, Ordering::Release);
    }

    pub fn is_frame_step_active(&self) -> bool {
        self.frame_step_active.load(Ordering::Acquire)
    }

    pub fn duration(&self) -> f64 {
        self.info.as_ref().map(|i| i.duration_secs).unwrap_or(0.0)
    }

    pub fn volume(&self) -> f64 {
        self.clock.volume()
    }

    pub fn set_volume(&self, v: f64) {
        self.clock.set_volume(v);
    }

    pub fn is_muted(&self) -> bool {
        self.clock.is_muted()
    }

    pub fn set_muted(&self, m: bool) {
        self.clock.set_muted(m);
    }

    /// 動画 decode thread が致命的なエラーで exit したかを返す。
    /// `tick()` はこのフラグを `error` に転写し、native overlay の
    /// 「準備中」を失敗表示へ切り替える (Codex P2 2026-05-15)。
    pub fn decode_failed(&self) -> bool {
        self.clock.decode_failed()
    }

    /// 音量ノーマライズの線形ゲイン (1.0 = 素通し)。
    pub fn normalize_gain(&self) -> f64 {
        self.applied_audio_stream_index()
            .and_then(|stream| self.clock.normalize_gain_for_stream(stream))
            .unwrap_or(1.0)
    }

    /// 出力セーフティリミッターが天井 (0 dBFS) を叩いた累積回数。
    /// native HUD は内部の `clock` から直接読むが、音楽ビュー (egui) はこの
    /// 公開 getter で seq の増加を検知してリミッター作動インジケータを点灯する。
    pub fn limiter_ceiling_hit_seq(&self) -> u64 {
        self.clock.limiter_ceiling_hit_seq()
    }

    /// 音量ノーマライズの線形ゲインを設定 (内部で ±24dB にクランプ)。
    ///
    /// 再生中の動画に呼んでも安全。新しい gain は次に `raw_pending` から `processed` へ
    /// 進む chunk から適用される。既存 `processed` の最大 ~100ms 分は旧 gain で鳴り続けるが、
    /// 100ms 程度の音量ズレは知覚しにくく、A/V offset は飛ばない。
    ///
    /// ## ⚠️ `clear_audio_output_buffer()` を呼ばないこと (= 2026-05-11 修正)
    ///
    /// 旧版の doc は「直後に clear」を推奨していたが、`clear_audio_output_buffer` は
    /// `raw_pending` (= 通常 5 秒分の先読み audio frame) も捨ててしまう。Norm では
    /// decoder flush しないため、捨てた直後に届く新しい audio frame の audible PTS が
    /// master clock から **5 秒先行**し、`set_audio_pts` の wall-rate cap で追従できず、
    /// **A/V offset = −5000ms 級の永続ズレ**が残った (= 1 回の Norm toggle で 5 秒、
    /// 累積で 10 秒 / 15 秒 / 20 秒 と永続的にズレた)。
    ///
    /// 本 method 単独では `processed` / `raw_pending` のいずれも触らない表の更新
    /// なので、上記問題は起きない。詳細は `docs/video-architecture.md` の
    /// 「Norm clear で audio が 5+ 秒先行する」節と
    /// `src/app/native_video.rs::apply_normalize_gain_with_perf` を参照。
    pub fn set_normalize_gain(&self, gain: f64) {
        if let Some(stream) = self.applied_audio_stream_index() {
            self.clock.normalize_gain_table().set_gain(stream, gain);
        }
    }

    pub(crate) fn applied_audio_stream_index(&self) -> Option<usize> {
        self.audio_track_selection
            .as_ref()
            .map(|selection| selection.snapshot().applied.stream_index)
            .or_else(|| {
                self.info
                    .as_ref()
                    .and_then(|info| info.opened_audio_stream_index)
            })
    }

    pub(crate) fn begin_normalize_lookup(
        &self,
        stream_index: usize,
        target_lufs_milli: i32,
    ) -> Option<normalize_gain::NormalizeLookupRequest> {
        self.clock
            .normalize_gain_table()
            .begin_lookup(stream_index, target_lufs_milli)
    }

    pub(crate) fn normalize_track_gain(
        &self,
        stream_index: usize,
    ) -> normalize_gain::NormalizeTrackGain {
        self.clock.normalize_gain_table().get(stream_index)
    }

    #[cfg(test)]
    pub(crate) fn normalize_gain_for_stream(&self, stream_index: usize) -> Option<f64> {
        self.clock.normalize_gain_for_stream(stream_index)
    }

    pub(crate) fn resolve_normalize_lookup(
        &self,
        request: normalize_gain::NormalizeLookupRequest,
        gain: f64,
    ) -> bool {
        self.clock.normalize_gain_table().resolve(request, gain)
    }

    pub(crate) fn set_normalize_gain_for_stream(&self, stream_index: usize, gain: f64) {
        self.clock
            .normalize_gain_table()
            .set_gain(stream_index, gain);
    }

    pub(crate) fn reset_normalize_gains(&self, enabled: bool) {
        self.clock.normalize_gain_table().reset(enabled);
    }

    pub(crate) fn rearm_normalize_lookups_after_context_transfer(&self) -> Vec<usize> {
        self.clock
            .normalize_gain_table()
            .rearm_pending_after_context_transfer()
    }

    pub fn audio_preroll_suspended(&self) -> bool {
        self.clock.audio_preroll_suspended()
    }

    pub fn set_audio_preroll_suspended(&self, suspended: bool) {
        self.clock.set_audio_preroll_suspended(suspended);
    }

    /// 音量ノーマライズの UI 状態 + 進捗 snapshot を native overlay に配信する。
    /// App 側は毎 update で呼び、overlay 側でボタン色 + 進捗パネル描画に使う。
    #[cfg(windows)]
    pub fn set_native_normalize_state(
        &self,
        state: crate::video::normalize_types::NormalizeOverlayState,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_normalize_overlay_state(state);
        }
    }

    /// この再生だけの A-B 状態。設定や Remote の IPC には保存しない。
    pub fn ab_repeat(&self) -> AbRepeatState {
        *self.ab_repeat.lock().unwrap()
    }

    #[cfg(test)]
    pub(crate) fn loop_enabled_for_test(&self) -> bool {
        self.loop_enabled.load(Ordering::Acquire)
    }

    pub fn set_ab_repeat(&self, state: AbRepeatState) {
        if state.is_off() {
            self.clear_ab_repeat();
        } else {
            *self.ab_repeat.lock().unwrap() = state;
        }
    }

    pub fn clear_ab_repeat(&self) {
        let mut state = self.ab_repeat.lock().unwrap();
        if matches!(*state, AbRepeatState::Active { .. }) {
            self.set_loop_target_secs(0.0);
        }
        *state = AbRepeatState::Off;
    }

    /// ループ再生 ON/OFF を更新。App は毎 poll_video で実効値を反映する。
    pub fn set_loop_enabled(&self, enabled: bool) {
        self.loop_enabled
            .store(enabled, std::sync::atomic::Ordering::Release);
    }

    /// EOF / 境界 tick からループ復帰先として使う秒値を atomic で書き込む。
    /// **入力サニタイズ**: `NaN` / `inf` は `0.0` に、負値は `0.0` にクランプする。
    /// 上限 (= duration) クランプは EOF 経路で `clamp_loop_seek_target` を再度通すので
    /// ここでは行わない (info() 未到着時に duration が 0 で潰されるのを避けるため)。
    pub fn set_loop_target_secs(&self, secs: f64) {
        let safe = if secs.is_finite() { secs.max(0.0) } else { 0.0 };
        self.loop_target_bits
            .store(safe.to_bits(), std::sync::atomic::Ordering::Release);
    }

    /// 現在の loop seek target (秒) を読む。値はサニタイズ済み (`set_loop_target_secs`)
    /// だが duration クランプ + stutter loop 安全弁は未適用。EOF 経路では追加で
    /// `clamp_loop_seek_target` を通す (T16, 2026-05-16)。
    pub fn loop_target_secs(&self) -> f64 {
        f64::from_bits(
            self.loop_target_bits
                .load(std::sync::atomic::Ordering::Acquire),
        )
    }

    /// 現在の再生位置 (秒) を読む。`current_seek_serial` と組で境界 tick から使う薄い
    /// wrapper。内部的には `clock.now_secs()`。
    pub fn position_secs(&self) -> f64 {
        self.clock.now_secs()
    }

    #[cfg(windows)]
    pub fn native_presenter_hwnd(&self) -> u64 {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::hwnd)
            .unwrap_or(0)
    }

    /// Inc 7 hidden presenter (動画→音声モード): presenter ウィンドウ (+ HUD overlay) の
    /// 表示 / 非表示を要求する。native output が無い (音声ファイル等) ときは no-op。
    /// App (bin 専属) からのみ呼ばれる。lib build では app が stub のため dead に見える。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn set_native_window_visible(&self, visible: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_window_visible(visible);
        }
    }

    /// presenter ウィンドウが hide (consume-and-hold) 中か。exit の async 待ちで使う。
    /// native output が無いときは false。
    /// App (bin 専属) からのみ呼ばれる。lib build では app が stub のため dead に見える。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn native_presenter_hidden(&self) -> bool {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::is_presenter_hidden)
            .unwrap_or(false)
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_native_presenter_hidden_for_test(&self, hidden: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.presenter_visibility.publish_hidden(hidden);
        }
    }

    #[cfg(all(test, windows))]
    pub(crate) fn native_presenter_visibility_requested_for_test(&self) -> Option<bool> {
        self.native_output
            .as_ref()
            .map(|output| output.visibility_gate.base_visible.load(Ordering::Acquire))
    }

    /// HUD overlay HWND (= bars / interactive UI 用の独立 top-level)。
    /// CP4 で presenter thread が `HudOverlayWindow::create` 成功時に store する。
    /// store されていなければ 0。
    ///
    /// `dsp_bridge.set_hud_hwnd(...)` 経由で bridge にも教える経路で使う
    /// (= raise allowlist の「mIV 既知 HWND」判定)。
    #[cfg(windows)]
    pub fn native_hud_hwnd(&self) -> u64 {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::hud_hwnd)
            .unwrap_or(0)
    }

    /// eframe 経由の pointer 活動は native presenter HWND を経由しないことがあるため、
    /// `push_native_event` で行われる cursor auto-hide タイマのリセットを明示的に
    /// 伝搬する。command channel を介すので 1〜2 フレームの遅延はあるが許容範囲。
    #[cfg(windows)]
    pub fn mark_cursor_activity(&self) {
        if let Some(output) = self.native_output.as_ref() {
            output.mark_cursor_activity();
        }
    }

    #[cfg(windows)]
    pub fn request_native_overlay_render(&self) {
        if let Some(output) = self.native_output.as_ref() {
            output.request_overlay_render();
        }
    }

    /// CP7: HUD overlay HWND の retry burst raise を presenter thread に依頼する。
    /// App.update で `dsp_bridge.hud_raise_hook` 経由で来た raise 要求を coalesce して
    /// 1 回だけ呼ぶ。HUD HWND が無いフォールバック経路では presenter 側で no-op になる。
    #[cfg(windows)]
    pub fn request_hud_raise(&self) {
        if let Some(output) = self.native_output.as_ref() {
            output.request_hud_raise();
        }
    }

    #[cfg(windows)]
    pub fn request_presenter_raise(&self) {
        if let Some(output) = self.native_output.as_ref() {
            output.request_presenter_raise();
        }
    }

    #[cfg(windows)]
    pub fn native_presenter_pending(&self) -> bool {
        self.native_output
            .as_ref()
            .map(|output| !output.first_presented() && !output.is_closed())
            .unwrap_or(false)
    }

    // VideoPlayer の native_video 系メソッド群は `app/native_video.rs` (bin 専属) からのみ
    // 呼ばれるため、lib build (`src/lib.rs` の `app` は constants のみの stub) では
    // dead に見える。bin (mimageviewer-core) では正常に使用されている。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn native_source_epoch(&self) -> Option<u64> {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::source_epoch)
    }

    #[cfg(feature = "test-script")]
    pub(crate) fn native_ui_smoke_output_id(
        &self,
    ) -> Option<native_ui_smoke::NativeUiSmokeOutputId> {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::ui_smoke_output_id)
    }

    /// App が信頼する現在の presenter placement 世代 (native_output があるときのみ)。
    /// close イベントの世代がこの値より小さければ stale として棄却する。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn native_committed_generation(&self) -> Option<u64> {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::committed_generation)
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn reusable_for_swap(&self) -> bool {
        self.native_output
            .as_ref()
            .is_some_and(NativeVideoOutput::reusable_for_swap)
    }

    /// `PlacementSwitched` 受信時に committed 世代を進める (単調非減少)。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn bump_native_committed_generation(&self, generation: u64) {
        if let Some(output) = self.native_output.as_ref() {
            output.bump_committed_generation(generation);
        }
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn take_native_output(&mut self) -> Option<NativeVideoOutput> {
        self.native_output.take()
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn attach_native_output(&mut self, output: NativeVideoOutput) {
        self.native_output = Some(output);
    }

    /// 走行中の (headless で open した) プレイヤーに native presenter を新規 spawn して
    /// attach する (music VST シェル、Inc 6 ②-2)。`open()` が初回に native 出力を spawn
    /// するのと**同じ内部フィールド**を再利用するので、既存の `clock` / `video_rx` /
    /// `engine_event_tx` / audio pump / decoder / `DspBridge` / normalize / 解析状態を
    /// 一切作り直さない (= 音声無中断)。detach は既存の `take_native_output()` で行い、
    /// 返った `NativeVideoOutput` を drop すると presenter スレッドが cancel+join されて
    /// window が破棄される (音声スレッドには触れない)。
    ///
    /// 音声のみ (映像トラック無し) のプレイヤーで使う想定なので、`config.audio_only=true`
    /// を渡すこと (present ループが frameless で回る。§5.9 / Inc 6 ②-1)。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn attach_native_output_from_config(
        &mut self,
        config: NativeVideoOutputConfig,
    ) -> Result<(), String> {
        if self.native_output.is_some() {
            return Err("native output is already attached".to_string());
        }
        match NativeVideoOutput::spawn(
            self.decode.video_rx.clone(),
            Arc::clone(&self.clock),
            Arc::clone(&self.user_seek_coalesce),
            self.engine_event_tx.clone(),
            Arc::clone(&self.displayed_frame_seq),
            Arc::clone(&self.last_displayed_pts_bits),
            Arc::clone(&self.frame_step_active),
            Arc::clone(&self.duration_secs_bits),
            config,
            Arc::clone(&self.dynamic),
            Arc::clone(&self.audio_diagnostics),
            Arc::clone(&self.ui_wake),
        ) {
            Some(output) => {
                self.native_output = Some(output);
                Ok(())
            }
            None => Err("ネイティブプレゼンターのスレッド生成に失敗しました".to_string()),
        }
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn build_switch_source_payload(
        &self,
        source_epoch: u64,
        show_preparing_overlay: bool,
        user_rotation: crate::rotation_db::Rotation,
    ) -> SwitchSourcePayload {
        SwitchSourcePayload {
            video_rx: self.decode.video_rx.clone(),
            clock: Arc::clone(&self.clock),
            user_seek_coalesce: Arc::clone(&self.user_seek_coalesce),
            engine_event_tx: self.engine_event_tx.clone(),
            displayed_frame_seq: Arc::clone(&self.displayed_frame_seq),
            last_displayed_pts_bits: Arc::clone(&self.last_displayed_pts_bits),
            frame_step_active: Arc::clone(&self.frame_step_active),
            duration_secs_bits: Arc::clone(&self.duration_secs_bits),
            dynamic: Arc::clone(&self.dynamic),
            audio_diagnostics: Arc::clone(&self.audio_diagnostics),
            source_epoch,
            user_rotation,
            fallback_file_name: self
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("video")
                .to_string(),
            show_preparing_overlay,
        }
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn switch_native_source(&self, payload: SwitchSourcePayload) {
        if let Some(output) = self.native_output.as_ref() {
            output.switch_source(payload);
        }
    }

    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn prepare_native_placement(
        &self,
        request_id: u64,
        placement: NativeVideoPlacement,
        owner_hwnd: u64,
        rect: windows::Win32::Foundation::RECT,
        activate_on_show: bool,
        chrome_host: Option<NativeDetachedChromeHost>,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.prepare_placement(
                request_id,
                placement,
                owner_hwnd,
                rect,
                activate_on_show,
                chrome_host,
            );
        }
    }

    #[cfg(windows)]
    pub(crate) fn commit_native_placement(&self, request_id: u64, generation: u64) {
        if let Some(output) = self.native_output.as_ref() {
            output.commit_placement(request_id, generation);
        }
    }

    #[cfg(windows)]
    pub(crate) fn retire_native_placement(&self, request_id: u64, generation: u64) {
        if let Some(output) = self.native_output.as_ref() {
            output.retire_placement(request_id, generation);
        }
    }

    #[cfg(windows)]
    pub(crate) fn abort_native_placement(&self, request_id: u64) {
        if let Some(output) = self.native_output.as_ref() {
            output.abort_placement(request_id);
        }
    }

    #[cfg(windows)]
    pub(crate) fn set_z_order_recovery_permit(&self, permitted: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_z_order_recovery_permit(permitted);
        }
    }

    #[cfg(windows)]
    pub(crate) fn z_order_recovery_permitted(&self) -> bool {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::z_order_recovery_permitted)
            .unwrap_or(true)
    }

    #[cfg(windows)]
    pub fn native_presenter_closed(&self) -> bool {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::is_closed)
            .unwrap_or(false)
    }

    #[cfg(windows)]
    pub fn set_native_perf_overlay_visible(&self, visible: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_perf_overlay_visible(visible);
        }
    }

    #[cfg(windows)]
    pub fn set_native_hover_thumbnail(
        &self,
        thumbnail: Option<native_presenter::NativeOverlayThumbnail>,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_hover_thumbnail(thumbnail);
        }
    }

    #[cfg(windows)]
    pub fn set_native_hover_preview_pinned(&self, pinned: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_hover_preview_pinned(pinned);
        }
    }

    #[cfg(windows)]
    pub fn set_native_timeline_markers(
        &self,
        markers: Vec<native_presenter::NativeOverlayTimelineMarker>,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_timeline_markers(markers);
        }
    }

    #[cfg(windows)]
    pub fn set_native_jump_entries(&self, entries: Vec<native_presenter::NativeOverlayJumpEntry>) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_jump_entries(entries);
        }
    }

    #[cfg(windows)]
    pub(crate) fn set_native_transcript_snapshot(
        &self,
        snapshot: crate::transcript_display::TranscriptSnapshot,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_transcript_snapshot(snapshot);
        }
    }

    #[cfg(all(windows, test))]
    pub(crate) fn native_transcript_snapshot_for_test(
        &self,
    ) -> Option<crate::transcript_display::TranscriptSnapshot> {
        self.native_output
            .as_ref()?
            .last_transcript_snapshot
            .lock()
            .unwrap()
            .clone()
    }

    #[cfg(windows)]
    pub fn set_native_video_grade(&self, grade: crate::creative_lut::VideoGradeSnapshot) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_video_grade(grade);
        }
    }

    #[cfg(windows)]
    pub fn set_native_panorama_pose(
        &self,
        panorama_pose: Option<(crate::panorama::PanoPose, crate::panorama::PanoUvTransform)>,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_panorama_pose(panorama_pose);
        }
    }

    #[cfg(windows)]
    pub fn set_native_video_source_rotation(&self, rotation: crate::rotation_db::Rotation) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_video_source_rotation(output.source_epoch(), rotation);
        }
    }

    #[cfg(windows)]
    pub fn set_native_video_display_mirror(&self, mirror_x: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_video_display_mirror(mirror_x);
        }
    }

    #[cfg(windows)]
    pub fn set_native_video_zoom_state(&self, state: Option<zoom_view::VideoZoomState>) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_video_zoom_state(state);
        }
    }

    #[cfg(all(windows, test))]
    pub(crate) fn native_video_display_mirror_for_test(&self) -> Option<bool> {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::video_display_mirror_for_test)
    }

    #[cfg(windows)]
    pub fn take_native_display_color_failure(&self) -> Option<String> {
        self.native_output.as_ref().and_then(|output| {
            output
                .display_color_failure
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
        })
    }

    #[cfg(all(windows, test))]
    pub(crate) fn inject_native_display_color_failure_for_test(&self, error: String) {
        if let Some(output) = self.native_output.as_ref() {
            publish_native_display_color_failure(&output.display_color_failure, error);
        }
    }

    #[cfg(windows)]
    pub fn set_native_display_color_transform(&self, snapshot: Option<NativeDisplayColorSnapshot>) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_display_color_transform(snapshot);
        }
    }

    #[cfg(windows)]
    pub fn set_native_video_canvas_color(&self, color: [u8; 3]) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_video_canvas_color(color);
        }
    }

    #[cfg(all(windows, test))]
    pub(crate) fn native_video_canvas_color_for_test(&self) -> Option<[u8; 3]> {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::video_canvas_color_for_test)
    }

    #[cfg(windows)]
    pub fn start_native_anime4k_measurement(&self) {
        if let Some(output) = self.native_output.as_ref() {
            output.start_anime4k_measurement();
        }
    }

    #[cfg(windows)]
    pub fn set_native_anime4k_state(
        &self,
        budget: anime4k_policy::VideoAnime4kBudgetPreset,
        status: native_presenter::NativeVideoAnime4kStatus,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_anime4k_state(budget, status);
        }
    }

    #[cfg(windows)]
    pub fn native_video_info_for_anime4k(&self) -> Option<(u32, u32, f64)> {
        self.info
            .as_ref()
            .filter(|info| info.has_video)
            .map(|info| (info.width, info.height, info.avg_fps))
    }

    /// Returns the normalized 360-video decision once stream information is ready.
    /// The aspect-ratio fallback uses display dimensions after SAR and orientation.
    pub(crate) fn panorama_detection(
        &self,
    ) -> Option<
        Result<
            spherical_metadata::VideoPanoramaTrigger,
            spherical_metadata::VideoPanoramaRejection,
        >,
    > {
        let info = self.info.as_ref()?;
        if !info.has_video {
            return None;
        }
        let (display_width, display_height) = display_metadata::display_pixel_dimensions(
            info.width,
            info.height,
            info.sar_num,
            info.sar_den,
            info.orientation,
        );
        Some(spherical_metadata::detect(
            info.spherical_mapping.as_ref(),
            info.stereo_layout,
            display_width,
            display_height,
        ))
    }

    pub(crate) fn panorama_mapping(&self) -> Option<spherical_metadata::VideoSphericalMapping> {
        self.info.as_ref()?.spherical_mapping
    }

    #[cfg(windows)]
    pub fn request_native_video_scale_settings(
        &self,
        filter: crate::settings::VideoScaleFilter,
        smoothing_percent: u32,
        anime4k_variant: Option<anime4k_policy::VideoAnime4kVariant>,
        origin: VideoScaleChangeOrigin,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.request_video_scale_settings(filter, smoothing_percent, anime4k_variant, origin);
        }
    }

    #[cfg(windows)]
    pub fn set_native_metadata(&self, metadata: Option<native_presenter::NativeOverlayMetadata>) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_metadata(metadata);
        }
    }

    #[cfg(windows)]
    pub(crate) fn set_native_chrome_snapshot(&self, snapshot: NativeChromeSnapshot) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_chrome_snapshot(snapshot);
        }
    }

    #[cfg(windows)]
    pub fn reset_native_side_panel_session(&self) {
        if let Some(output) = self.native_output.as_ref() {
            output.reset_side_panel_session();
        }
    }

    #[cfg(windows)]
    pub fn set_native_loop_enabled(&self, enabled: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_loop_enabled(enabled);
        }
    }

    /// A-B の表示状態は毎 tick 送り、同値の判定は render core に任せる。
    #[cfg(windows)]
    pub fn set_native_ab_repeat(&self, state: AbRepeatState) {
        if let Some(output) = &self.native_output {
            output.set_ab_repeat(state);
        }
    }

    /// HUD ボタン表示用のループモード (= ユーザー設定の display_mode) を presenter に伝える。
    /// 再生挙動 (= EOF で seek するか) には `set_native_loop_enabled` の bool を別途使う。
    #[cfg(windows)]
    pub fn set_native_loop_mode(&self, mode: crate::settings::VideoLoopMode) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_loop_mode(mode);
        }
    }

    #[cfg(windows)]
    pub fn set_native_continuous_mode(&self, mode: VideoContinuousMode) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_continuous_mode(mode);
        }
    }

    #[cfg(windows)]
    pub fn set_native_vst3_available(&self, available: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_vst3_available(available);
        }
    }

    #[cfg(windows)]
    pub fn set_native_hud_dimmed(&self, dimmed: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_hud_dimmed(dimmed);
        }
    }

    #[cfg(windows)]
    pub fn set_native_text_contrast(&self, contrast: crate::settings::TextContrast) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_text_contrast(contrast);
        }
    }

    #[cfg(windows)]
    pub fn set_native_checked(&self, checked: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_checked(checked);
        }
    }

    #[cfg(windows)]
    pub fn set_native_video_compact(&self, compact: bool) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_video_compact(compact);
        }
    }

    #[cfg(windows)]
    pub fn set_native_video_geometry(
        &self,
        num: u32,
        den: u32,
        orientation: display_metadata::VideoOrientation,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_video_geometry(num, den, orientation);
        }
    }

    #[cfg(windows)]
    pub fn set_native_vst3_panel(&self, panel: Option<native_presenter::NativeOverlayVst3Panel>) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_vst3_panel(panel);
        }
    }

    #[cfg(windows)]
    pub fn set_native_tile_overlay(
        &self,
        tile_overlay: Option<native_presenter::NativeOverlayTileOverlay>,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_tile_overlay(tile_overlay);
        }
    }

    #[cfg(windows)]
    pub fn set_native_seek_strip(
        &self,
        seek_strip: Option<native_presenter::NativeOverlaySeekStrip>,
        selected_mode: Option<crate::settings::VideoSeekStripMode>,
    ) {
        if let Some(output) = self.native_output.as_ref() {
            output.set_seek_strip(
                seek_strip,
                seek_strip::SeekStripMaterialState {
                    availability: self.seek_strip_material_availability(),
                    selected_mode,
                },
            );
        }
    }

    #[cfg(windows)]
    pub(crate) fn seek_strip_material_availability(
        &self,
    ) -> seek_strip::SeekStripMaterialAvailability {
        seek_strip::SeekStripMaterialAvailability::decode(
            self.seek_strip_material_availability
                .load(Ordering::Acquire),
        )
    }

    #[cfg(windows)]
    pub(crate) fn set_seek_strip_material_availability(
        &self,
        availability: seek_strip::SeekStripMaterialAvailability,
    ) {
        self.seek_strip_material_availability
            .store(availability.encode(), Ordering::Release);
    }

    #[cfg(windows)]
    pub fn set_native_ring_picker_overlay(
        &self,
        overlay: Option<native_presenter::NativeOverlayRingPicker>,
    ) -> bool {
        self.native_output
            .as_ref()
            .is_some_and(|output| output.set_ring_picker_overlay(overlay))
    }

    #[cfg(windows)]
    pub fn open_native_shortcut_help(&self) -> bool {
        self.native_output
            .as_ref()
            .is_some_and(|output| output.open_shortcut_help())
    }

    #[cfg(windows)]
    pub fn set_native_ring_guide_overlay(
        &self,
        overlay: Option<native_presenter::NativeOverlayRingGuide>,
    ) -> bool {
        self.native_output
            .as_ref()
            .is_some_and(|output| output.set_ring_guide_overlay(overlay))
    }

    #[cfg(windows)]
    pub fn set_native_playback_status(&self, first_frame_presented: bool, error: Option<String>) {
        if let Some(output) = self.native_output.as_ref() {
            let prep_status = self.decode.prep_progress.snapshot();
            output.set_playback_status(first_frame_presented, error, prep_status);
        }
    }

    /// Send resolved native lifetime/fade, or let native-origin notices resolve the default.
    /// A resolved payload is never scaled again by the presenter.
    #[cfg(windows)]
    pub(crate) fn show_native_overlay_toast(
        &self,
        text: String,
        centered: bool,
        kind: crate::feedback::FeedbackKind,
        linger: Option<crate::feedback::ResolvedFeedbackTiming>,
    ) -> NativeOverlayToastDelivery {
        let result = match self.native_output.as_ref() {
            Some(output) => match output.show_toast(text, centered, kind, linger) {
                Ok(()) => NativeOverlayToastDelivery::Queued,
                Err(NativeCommandSendFailure::QueueFull) => NativeOverlayToastDelivery::QueueFull,
                Err(NativeCommandSendFailure::OutputClosed) => {
                    NativeOverlayToastDelivery::OutputClosed
                }
            },
            None => NativeOverlayToastDelivery::NoNativeOutput,
        };
        // NoNativeOutput is normal for audio; publish_native_video_overlay_toast
        // logs app_delivery=NoNativeOutput with context for video items.
        match result {
            NativeOverlayToastDelivery::QueueFull | NativeOverlayToastDelivery::OutputClosed => {
                crate::logger::log(&format!("[native-toast] transport={result:?}"));
            }
            NativeOverlayToastDelivery::Queued | NativeOverlayToastDelivery::NoNativeOutput => {}
        }
        result
    }

    #[cfg(windows)]
    pub(crate) fn drain_native_presenter_events(&self) -> Vec<NativeVideoOutputEventEnvelope> {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::drain_events)
            .unwrap_or_default()
    }

    #[cfg(windows)]
    pub(crate) fn native_overlay_input_routing_snapshot(
        &self,
    ) -> native_presenter::NativeOverlayInputRouting {
        self.native_output
            .as_ref()
            .map(NativeVideoOutput::overlay_input_routing_snapshot)
            .unwrap_or_default()
    }

    #[cfg(all(test, windows))]
    pub(crate) fn set_native_overlay_input_routing_for_test(
        &self,
        routing: native_presenter::NativeOverlayInputRouting,
    ) {
        let output = self
            .native_output
            .as_ref()
            .expect("test player must have native output");
        *output
            .overlay_input_routing
            .lock()
            .expect("test routing must not be poisoned") = routing;
    }

    /// UI スレッドが毎フレーム呼ぶ。新しい info / video frame があれば反映する。
    /// 戻り値は次回再描画推奨時刻 (秒) — `ctx.request_repaint_after` に渡す目安。
    pub fn tick(&mut self, ctx: &egui::Context) -> Option<std::time::Duration> {
        self.ui_wake.bind_egui_context(ctx);
        let tick_started = std::time::Instant::now();
        let eof_quiet_duration = eof_drain_quiet_duration(&self.clock);
        // Phase 3c: engine_event channel の drain を **tick の冒頭** で行う。
        // decoder/audio thread から push された events を engine.handle_*_event に
        // dispatch する。EngineActor は state machine のみ更新し、AvClock の挙動には
        // まだ影響しない (= Phase 3d までは AvClock が引き続き source of truth)。
        self.drain_engine_events();
        // A terminal decoder event may have stopped audio output before the
        // first InfoReceived is consumed. Do not reinterpret that stopped
        // output as an open-time audio initialization failure below.
        if self.error.is_some() {
            return None;
        }
        #[cfg(windows)]
        self.start_dsp_acquisition_after_metadata();
        #[cfg(windows)]
        self.poll_dsp_acquisition();
        self.poll_frame_jump();
        #[cfg(windows)]
        let newly_applicable = self
            .audio
            .as_ref()
            .is_some_and(|audio| audio.newly_applicable_dsp());
        #[cfg(windows)]
        if self.intent_playing() && newly_applicable {
            self.begin_dsp_acquisition(LocalDspPosition::CurrentAfterMetadata);
        }

        // info を取り込む
        if self.info.is_none() {
            if let Ok(result) = self.decode.info_rx.try_recv() {
                match result {
                    Ok(mut info) => {
                        *self.audio_track_open_notice.lock().unwrap() = info.open_notice.take();
                        if self
                            .audio
                            .as_ref()
                            .is_some_and(|audio| audio.output_ready())
                            && info.opened_audio_stream_index.is_some()
                            && !self.clock.audio_lane_lost()
                        {
                            self.audio_track_selection =
                                self.decode.audio_track_selection_rx.try_recv().ok();
                        }
                        #[cfg(windows)]
                        self.duration_secs_bits
                            .store(info.duration_secs.to_bits(), Ordering::Release);
                        #[cfg(windows)]
                        if let Some(notice) = seek_strip::video_position_controls_notice(
                            info.has_video,
                            info.duration_secs,
                        ) {
                            // info_rx は動画を開くごとに 1 回だけ取り込まれる。ここを通知の
                            // 所有境界にして、毎 frame やストリップ操作では繰り返さない。
                            self.show_native_overlay_toast(
                                notice.to_string(),
                                true,
                                crate::feedback::FeedbackKind::Warning,
                                None,
                            );
                        }
                        // SAR (= sample aspect ratio) を native presenter に伝える。
                        // anamorphic 動画 (NTSC DVD など) で表示比を補正するために
                        // 1 度だけ送る。SAR=1:1 の動画では従来通りの isotropic 表示。
                        #[cfg(windows)]
                        self.set_native_video_geometry(
                            info.sar_num,
                            info.sar_den,
                            info.orientation,
                        );
                        // Validate outputs before restoring or publishing adopted metadata.
                        let info_event = if !self.info_event_emitted {
                            // 出力の初回確定が NoAudio の場合も、トラックの metadata は保持する。
                            // は has_audio=false で engine に通知する。さもなくば engine が
                            // BufferReady を永久に待ち Buffering で固まる (= audio が決して
                            // 再生されないため audio.rs から BufferReady が出ない)。
                            let has_audio_effective = info.has_audio
                                && self
                                    .audio
                                    .as_ref()
                                    .is_some_and(|audio| audio.output_ready());
                            // audio-only ファイル (映像トラック無し) は `has_video=false`。
                            // engine は has_video で `FirstFrameReady` 待ちを gate する
                            // (映像 thread が無く FirstFrameReady が来ないため)。
                            let has_video_effective = info.has_video;
                            // audio-only で audio 出力も起動できなかった (self.audio=None) →
                            // 再生できる出力がゼロ。engine は is_ready(false,false) で永久
                            // Buffering になるので、open エラーとして表面化し worker を畳む
                            // (無音のまま preparing で回り続けるのを防ぐ)。
                            if !has_video_effective
                                && !has_audio_effective
                                && !matches!(self.video_output, VideoOutputState::RemoteHeadless(_))
                            {
                                self.error = Some(
                                    self.clock
                                        .audio_output_request
                                        .get()
                                        .map(|r| audio_device::output_status(&r.state()))
                                        .unwrap_or_else(|| {
                                            decoder::output_failure_kind(&self.clock)
                                                .message()
                                                .to_owned()
                                        }),
                                );
                                self.shutdown_workers_for_error();
                                return None;
                            }
                            Some(engine::state::DecoderEvent::InfoReceived {
                                epoch: self.engine.lock().unwrap().current_seek_epoch(),
                                duration_secs: info.duration_secs,
                                has_audio: has_audio_effective,
                                has_video: has_video_effective,
                            })
                        } else {
                            None
                        };

                        // resume 指定があれば最初の info 到着時に 1 度だけ実行。
                        // 末尾近く (残り 5 秒以下) なら 0 から再生 (= 完走済みと見なす)。
                        // 保存側 (`save_video_resume_position`) と同じ閾値で gate する。
                        let requested_before_metadata = {
                            #[cfg(windows)]
                            {
                                matches!(
                                    &*self.dsp_handoff.lock().unwrap(),
                                    LocalDspAcquisition::AwaitingMetadata(LocalDspPosition::Exact(
                                        _
                                    ))
                                )
                            }
                            #[cfg(not(windows))]
                            {
                                false
                            }
                        };
                        let pending_resume = self.pending_resume_secs.take();
                        // Every issued seek advances this player's serial, including paused,
                        // Remote and frame-step routes. A newer request supersedes saved resume.
                        let resume = if requested_before_metadata || self.current_seek_serial() != 0
                        {
                            None
                        } else {
                            resolve_resume_for_info(pending_resume, &info)
                        };
                        if let Some(resume) = resume {
                            self.note_playback_move(SeekOrigin::User);
                            self.clock.request_seek(resume);
                            self.record_issued_seek(resume);
                            // 共有 seek_serial は clock.request_seek で 1 回 bump。
                            // 続く engine.handle_seek_request は adaptive ロジックで
                            // 「外部 bump 検知」となり、自身は bump せず state 更新のみ。
                            //
                            // **意図的に apply_command(Play) は呼ばない**:
                            // open-time の resume は user 操作ではなく自動復元なので、
                            // 通常オープンやタイル/遅延オープンが渡した `OpenOptions.autoplay`
                            // をそのまま尊重する。
                            // user 操作の seek/seek_relative/toggle_play は
                            // 別経路で apply_command(Play) を呼ぶ。
                            self.engine.lock().unwrap().handle_seek_request(resume);
                        }
                        // Complete adoption in this tick. A valid resume/newer seek already
                        // owns Seeking, so metadata preserves its target. Without a seek,
                        // Loading enters Buffering(0) before Remote can observe self.info.
                        if let Some(event) = info_event {
                            self.engine.lock().unwrap().handle_decoder_event(event);
                            self.info_event_emitted = true;
                        }
                        self.info = Some(info);
                        #[cfg(windows)]
                        if matches!(
                            &*self.dsp_handoff.lock().unwrap(),
                            LocalDspAcquisition::AwaitingMetadata(_)
                        ) {
                            ctx.request_repaint();
                        }
                    }
                    Err(e) => {
                        // T13 (Claude R-VENG-3): info_rx Err 経路でも他経路と同じく
                        // `shutdown_workers_for_error()` を呼ぶ。これを忘れると decoder
                        // panic / fatal の通知後も audio cpal stream / native presenter
                        // thread / thumbnail worker が Drop まで残り、UI が動画切替後も
                        // 旧 worker のリソース (= D3D11 keyed mutex, FFmpeg context) を
                        // 抱え続ける。他 2 経路 (init_error / decode_failed) はすぐ下で
                        // 同じ手順を踏んでいる。
                        self.error = Some(e);
                        self.shutdown_workers_for_error();
                        return None;
                    }
                }
            }
        }

        // Native presenter thread 内で起きた fatal init error を取り込む
        // (= CoInit / NativeWindowHost::create / NativeRenderCore::new 失敗)。
        // VideoPlayer::open() の同期エラーと同じ経路で UI に赤字エラーを表示し、
        // 同時に decoder/audio worker を停止して裏で再生パイプラインが残らないようにする。
        //
        // Race close: writer は (init_error 書き込み) → (closed.store(true, Release)) の順で
        // publish するので、reader が `closed=true` を Acquire load で観測した時点で
        // init_error も必ず見える。1 度目の take_init_error が None でも、その直後に
        // is_closed=true なら writer が我々を追い越して両方書いた可能性があるので
        // もう 1 度 take する (Codex P3 race 指摘)。
        #[cfg(windows)]
        if self.error.is_none() {
            if let Some(out) = self.native_output.as_ref() {
                let mut init_err = out.take_init_error();
                if init_err.is_none() && out.is_closed() {
                    init_err = out.take_init_error();
                }
                if let Some(err) = init_err {
                    self.error = Some(err);
                    self.shutdown_workers_for_error();
                }
            }
        }

        #[cfg(windows)]
        if self.error.is_none() && self.clock.decode_failed() {
            // D3D11VA 対応コーデックの HW デコード初期化/open が失敗した場合はここで
            // エラー停止する (= SW へは自動フォールバックしない、settings.rs の
            // `video_hw_decode` doc 参照)。古い内蔵 GPU ドライバ (AMD Vega / Intel
            // 旧世代) で実害が出るため、ユーザーが自力で対処できるよう設定への導線を
            // 文言に含める。設定パス/ラベルは `ui_dialogs/preferences/pages.rs` の
            // `page_video` と一致させること。
            self.error = Some(
                "動画のハードウェアデコードに失敗しました。環境設定 > 動画再生 の\
                 「ハードウェアデコードを有効にする」をオフにすると再生できる場合があります"
                    .to_string(),
            );
            self.shutdown_workers_for_error();
        }

        if self.error.is_some() {
            return None;
        }

        let mut next_semantic_wake = self.maybe_issue_pending_user_seek();

        // クロックの今時刻
        let now = self.clock.now_secs();

        // ── stuck seek (= 末尾より後ろを target にした seek) の保険解除 ──
        //
        // `info.duration_secs` はコンテナ尺で最終フレームの PTS より後ろのことが
        // 多く、その付近を target にした相対シークは backward seek 自体は成功する
        // (= seek 失敗経路の override clear が走らない) のに、video decoder が
        // target 以降のフレームを 1 枚も decode できず、post-seek フレーム / 音声の
        // 消費による override clear 経路も発火しない。結果 `seek_target_override` が
        // 固着し「シーク中...」が出続ける。
        //
        // `seek_relative` の境界判定でも回収するが、それは「次にもう一度 ←→ を
        // 押す」操作が前提。ここでは tick 側の最終保険として、`is_seeking()` のまま
        // `is_demux_exhausted()` (= demux がファイル全体を読み切った) が継続して true で
        // ある状態が `SEEK_STUCK_EOF_TIMEOUT` 続いたら override を強制クリアする。
        // - `is_demux_exhausted()` は `request_seek` で一旦クリアされ、demux が末尾まで
        //   読み切ったときだけ true になるので、進行中の通常 seek を誤検出しない。
        // - 通常の near-end seek は post-seek フレームが presenter / tick に届いた
        //   時点で override が clear され `is_seeking()` が false になるため、この
        //   timeout に達する前にラッチが解除される。
        // override をクリアするだけに留め、playing / 位置の更新は後段の既存 EOF
        // 処理 (native: ループ block / 非 native: line 末尾の EOF block) に任せる。
        const SEEK_STUCK_EOF_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1200);
        if self.clock.is_seeking() && self.clock.is_demux_exhausted() {
            let stuck_since = *self
                .seek_eof_stuck_since
                .get_or_insert_with(std::time::Instant::now);
            let stuck_elapsed = tick_started.saturating_duration_since(stuck_since);
            if stuck_elapsed >= SEEK_STUCK_EOF_TIMEOUT {
                self.seek_eof_stuck_since = None;
                self.clear_pending_user_seek();
                let serial = self.clock.current_seek_serial();
                self.clock.mark_seek_interrupted(serial);
                self.clock.clear_seek_target_override(serial);
                crate::logger::log(format!(
                    "[video] stuck seek override force-cleared after {}ms \
                     (seek target past last frame, serial={serial})",
                    SEEK_STUCK_EOF_TIMEOUT.as_millis(),
                ));
                if crate::perf::is_enabled() {
                    crate::perf::event(
                        "video",
                        "seek_override_force_clear_eof",
                        None,
                        0,
                        &[("serial", serde_json::Value::from(serial as i64))],
                    );
                }
            } else {
                merge_next_wake(
                    &mut next_semantic_wake,
                    Some(SEEK_STUCK_EOF_TIMEOUT.saturating_sub(stuck_elapsed)),
                );
            }
        } else {
            self.seek_eof_stuck_since = None;
        }

        #[cfg(windows)]
        self.pump_native_hover_thumbnail();

        #[cfg(windows)]
        if self.native_output.is_some() {
            // EOF 処理: native presenter 経路でも `clock.is_demux_exhausted()` を見て、
            // ループ ON ならループ seek、ループ OFF なら duration 位置で停止する。
            // native 経路はこの直後の early return で抜けるため非 native 経路の EOF
            // block (`set_position_at_eof` + `set_playing(false)`) には到達しない。
            // ここでループ OFF の停止を処理しないと、is_playing() のままクロックが
            // duration を超えて進み続ける (= ユーザー報告 2026-05「動画末尾を超えて
            // 再生が進む」)。
            // ★末尾の音声 drain と最終フレーム表示を待つ★ (Codex P1 第10ラウンド +
            // 第11ラウンド — demux EOF 時点で `is_demux_exhausted` が立つが、その直後に
            // audio worker が残フレームを drain しており、また pump 内には raw_pending /
            // processed / tx_queued の各 buffer が残っている。ここで即 seek すると
            // 末尾 ~10-100ms の音声 / 最終フレームが失われる)。
            // 完了条件:
            //   - decoder→presenter / decoder→audio pump channel 両方空
            //   - audio pump 内 buffer (processed + raw_pending + tx_queued) が全て quiet 閾値未満
            //   - presenter 内の自前 queue は直接観測できないが、video_rx_len==0 後の
            //     1 tick で消費されるので 16ms tick の遅延だけで実用上は十分
            //
            // ★閾値の設計★ (Codex P2 第13ラウンド + 第14ラウンド):
            // - `EOF_DRAIN_AUDIO_QUIET_TOL = 20ms`: 単発観測で「ほぼ drain 済み」とみなす上限。
            //   processed buffer は cpal-ready な実再生待ち音声なので、これより大きい値を
            //   許容すると末尾音声が切れる。
            // - `EOF_DRAIN_QUIET_DURATION = 48ms`: pump 側の publish は
            //   (audio_tx_queued -= n) → (raw_pending push/pop) → VST/stretch 処理 →
            //   (publish processed) と段階を経るので、その handoff window 中に 3 counter が
            //   全て 0 を読む race がある。重めの VST3 plugin で 1 frame の処理が ~10-30ms
            //   かかる場合があるため、48ms 連続で quiet を観測してから seek する。
            // AudioEos の Complete は decoder drain → raw 処理 → DSP 末尾の queue commit
            // までを保証する。48ms quiet はその後の出力/presenter drain にだけ使い、
            // IPC 中に counter が全て 0 でも EOF/loop を先行させない。
            let audio_active_for_eof = self
                .audio
                .as_ref()
                .is_some_and(|audio| audio.output_ready())
                && self.info.as_ref().is_some_and(|i| i.has_audio);
            let audio_drained = (!audio_active_for_eof
                || self.clock.audio_lane_lost()
                || self.clock.audio_worker_exited()
                || self.clock.audio_tail_complete())
                && self.clock.audio_processed_secs() < EOF_DRAIN_AUDIO_QUIET_TOL
                && self.clock.audio_raw_pending_secs() < EOF_DRAIN_AUDIO_QUIET_TOL
                && self.clock.audio_tx_queued_secs() < EOF_DRAIN_AUDIO_QUIET_TOL;
            let channels_drained = self.audio_rx_len() == 0 && self.video_rx_len() == 0;
            // `loop_enabled` は **発火条件には含めない** (ループ ON/OFF どちらでも EOF
            // drain 完了を待つ)。発火後のアクションだけ loop_enabled で分岐する。
            let loop_enabled = self.loop_enabled.load(std::sync::atomic::Ordering::Acquire);
            let quiet_now = self.clock.is_demux_exhausted()
                && (!self.info.as_ref().is_some_and(|info| info.has_video)
                    || self.clock.video_tail_complete())
                && !self.clock.is_seeking()
                && self.is_playing()
                && channels_drained
                && audio_drained;
            let quiet_elapsed = if quiet_now {
                let quiet_since = *self.eof_loop_quiet_since.get_or_insert(tick_started);
                Some(tick_started.saturating_duration_since(quiet_since))
            } else {
                self.eof_loop_quiet_since = None;
                None
            };
            if quiet_elapsed.is_some_and(|elapsed| elapsed >= eof_quiet_duration) {
                self.eof_loop_quiet_since = None;
                if loop_enabled {
                    // ループ ON: `loop_target_bits` (Full ループは 0.0、CH/BM ループは
                    // app が書き戻す「現区間の開始秒」) へ seek して再生継続。
                    // T16: `clamp_loop_seek_target` で「末尾近すぎる target は 0 に倒す」
                    // 安全弁を通し、48ms ごとの stutter loop を回避する。
                    let raw = self.loop_target_secs();
                    let target = self.clamp_loop_seek_target(raw);
                    self.clear_pending_user_seek();
                    self.note_playback_move(SeekOrigin::Internal(InternalContinuation::Loop));
                    self.clock.request_seek(target);
                    self.record_issued_seek(target);
                    self.clear_audio_output_buffer();
                    // 2026-05 root fix: `clock.set_playing(true)` 直書きは撤去
                    // (engine 経由で更新)。
                    let mut g = self.engine.lock().unwrap();
                    g.handle_seek_request(target);
                    g.apply_internal_continuation(true, InternalContinuation::Loop);
                } else {
                    // ループ OFF: 末端到達 → engine に `EofReached` を **同期的に** 渡す。
                    // engine の `transition_to_eof(duration)` が走り:
                    //   - 内部 MasterClock を Frozen(duration) に
                    //   - state = Eof / published_state.store(EOF, Release)
                    //   - av_clock.engine_freeze_at(duration) で AvClock も
                    //     Frozen(duration) + playing=false に
                    // が atomic に行われる。
                    //
                    // 旧コードは直接 `clock.set_position_at_eof(duration)` +
                    // `clock.set_playing(false)` を呼んでいたが、engine 側 state は
                    // Playing のままで二重管理になり、`set_playing(true)` の EOF replay
                    // 特例 (= handle_play の Eof arm) が発火せず replay できなかった
                    // (Codex P2-2 2026-05-17)。同期呼び出しで state を Eof に正しく
                    // 遷移させることでこの不整合を解消する。
                    //
                    // **duration_secs 不明 fallback** (Codex P2 2026-05-18): 旧 set_playing
                    // 直書きは duration 不明でも常に呼ばれていたので、duration 取れない
                    // ファイル (= ストリーミング系 / コンテナが duration を持たない種)
                    // でも EOF で停止していた。新コードで `duration_secs > 0` のときだけ
                    // EofReached を発火していると engine.state が Playing のまま残り、
                    // tick が無限に回り続ける退行になる。`duration_secs == 0` の場合は
                    // 現在位置 (= AvClock.now_secs) で freeze する。
                    let duration_for_eof = eof_freeze_position(
                        self.info.as_ref().map(|info| info.duration_secs),
                        self.clock.now_secs(),
                    );
                    let mut g = self.engine.lock().unwrap();
                    let cur_epoch = g.current_seek_epoch();
                    g.handle_decoder_event(engine::state::DecoderEvent::EofReached {
                        epoch: cur_epoch,
                        duration_secs: duration_for_eof,
                    });
                }
            } else if let Some(elapsed) = quiet_elapsed {
                merge_next_wake(
                    &mut next_semantic_wake,
                    Some(eof_quiet_duration.saturating_sub(elapsed)),
                );
            } else if self.clock.is_demux_exhausted()
                && !self.clock.is_seeking()
                && self.is_playing()
            {
                merge_next_wake(
                    &mut next_semantic_wake,
                    eof_drain_observed_deadline(
                        &self.clock,
                        self.info.as_ref().map(|info| info.duration_secs),
                        now,
                        self.video_rx_len(),
                        self.info.as_ref().map(|info| info.avg_fps).unwrap_or(0.0),
                    ),
                );
            }
            // 動画オープン中 (= 1 フレームも表示されていない) は preparing HUD の
            // 数値を 50ms ごとに更新するため強制 polling (Codex P3 第 13 ラウンド対応)。
            // egui スリープを防ぎ、`set_native_playback_status` が tick ごとに発火する。
            //
            // Loading/Buffering 中は open 進捗 HUD を50msごとに更新する。Seeking の完了は
            // decoder/audio event が ROOT を起こし、stuck-seek は固有の1200ms deadlineを
            // 持つため、ここへ混ぜて50ms pollingへ戻さない。
            let engine_state = self.engine_state_code();
            let preparing = self.displayed_frame_seq.load(Ordering::Relaxed) == 0
                || matches!(
                    engine_state,
                    engine::actor::state_code::LOADING | engine::actor::state_code::BUFFERING
                );
            if preparing {
                merge_next_wake(
                    &mut next_semantic_wake,
                    Some(std::time::Duration::from_millis(50)),
                );
            }
            if self.is_playing() && !self.clock.is_seeking() {
                if let Some(duration) = self.info.as_ref().map(|info| info.duration_secs) {
                    merge_next_wake(
                        &mut next_semantic_wake,
                        position_deadline(now, duration, self.clock.playback_speed()),
                    );
                }
            }
            return next_semantic_wake;
        }

        // ── 動画フレーム取得・表示判定 ──
        //
        // 設計 (FIFO 連続性を保証):
        //   1. video_rx から取得可能なフレームを `future_frames` キューに push
        //      (キュー上限まで)。channel から取り出したフレームは drop しない。
        //   2. キュー先頭から「pts <= now + 小さな present 見込み余白」のものを順に
        //      latest_renderable に取り出す。最後に残った 1 枚を表示。
        //   3. 最初に出会う「未来フレーム」(pts > now + 小さな余白) で停止し、
        //      next_due = pts - now - 余白 で次 tick を予約。キューに残す。
        let mut latest_renderable: Option<VideoFrame> = None;
        let mut next_due = next_semantic_wake;
        let mut pulled = 0u64;
        let mut dropped_old_serial = 0u64;
        let mut dropped_past = 0u64;

        let clock_serial = self.clock.current_seek_serial();
        let lead_tol = clock::DISPLAY_LEAD_TOLERANCE_SECS;
        let seek_in_flight_for_display = self.clock.is_seeking();
        // seek 開始時刻トラッキング: 末尾 repaint 計算で「2 秒以上長引いたら 100ms に
        // back off」する (decoder 故障時に CPU 100% で polling し続ける事故防止)。
        if seek_in_flight_for_display && self.seek_inflight_since.is_none() {
            self.seek_inflight_since = Some(std::time::Instant::now());
        } else if !seek_in_flight_for_display {
            self.seek_inflight_since = None;
        }

        // seek_serial が前回 tick から変わっていれば、queue 全部一掃 (Codex 助言)。
        // 個別の `seek_serial < clock_serial` 1 ずつ pop だと N tick かかるが、
        // 一括で消すことで post-seek 反応が速くなる。
        if self.last_seen_seek_serial != clock_serial {
            native_drain_unpresented_queue(&mut self.future_frames);
            self.last_seen_seek_serial = clock_serial;
        }

        // Step 1: video_rx を future_frames に drain (上限まで)
        // EOF 後は decoder が wait ループに入るため channel は disconnect しない。
        // EOF 検出は clock.is_demux_exhausted() で行う (= decoder thread alive のまま
        // post-EOF seek が可能)。
        while self.future_frames.len() < MAX_RENDER_QUEUE {
            match self.decode.video_rx.try_recv() {
                Ok(frame) => {
                    pulled += 1;
                    self.future_frames.push_back(frame);
                }
                Err(_) => break,
            }
        }

        // Step 2: 先頭から displayable なものを順に取る
        while let Some(front) = self.future_frames.front() {
            if front.seek_serial < clock_serial {
                if let Some(frame) = self.future_frames.pop_front() {
                    native_reset_unpresented_frame(frame);
                }
                dropped_old_serial += 1;
                continue;
            }
            // post-seek 第一フレームは override target で now が凍結するため
            // pts チェックを免除して強制表示する。audio active 時の override 解除は
            // fill_output が実際に post-seek 音声を出した時点で行う。
            // is_seeking() を再確認 (audio が間に override をクリアした場合の stale 防止)。
            let force_display_seek = seek_in_flight_for_display
                && latest_renderable.is_none()
                && front.seek_serial == clock_serial
                && self.clock.is_seeking()
                && clock::pts_clears_seek_override(front.pts_secs, now);
            if force_display_seek || front.pts_secs <= now + lead_tol {
                let frame = self.future_frames.pop_front().unwrap();
                if let Some(previous) = latest_renderable.replace(frame) {
                    native_reset_unpresented_frame(previous);
                    dropped_past += 1;
                }
                continue;
            }
            // 最初の真の未来フレーム → そのまま残し、次 tick を予約。
            // request_repaint_after は厳密なタイマーではないため、表示許容と同じ
            // 小さな margin だけ早めに起こし、displayable 判定側でまだ早ければ残す。
            let speed = self.clock.playback_speed().max(clock::MIN_PLAYBACK_SPEED);
            let until = ((front.pts_secs - now - self.repaint_prewake_secs()).max(0.001) / speed)
                .max(0.001);
            next_due = Some(std::time::Duration::from_secs_f64(until));
            break;
        }
        // The remaining frame is evidence that decoding progressed beyond the selected frame.
        let decoder_ahead = !self.future_frames.is_empty();

        // Only the presentation fallback consumes this receiver here. RemoteHeadless
        // owns the real receiver on its worker; our empty dummy cannot prove its tail.
        if matches!(&self.video_output, VideoOutputState::Presentation)
            && complete_video_output_tail(
                &self.clock,
                &self.decode.video_rx,
                self.future_frames.len(),
                latest_renderable.is_some(),
            )
        {
            self.ui_wake.wake();
        }

        // EOF 処理: clock.is_demux_exhausted() (= decoder が EOF wait に入った)
        // + queue 空 + 今 tick 表示なし + 進行中の seek なし → 本当に最後と判定。
        // 「seek 進行中」は seek_target_override が立っている時。
        //
        // **音声 drain gate** (2026-07-02, audio-only 対応): この非 native 経路は
        // headless audio (native_output=None) が必ず通る。audio-only では future_frames /
        // latest_renderable が常に空なので、drain gate 無しだと demux が読み切った瞬間
        // (= pump にまだ数秒の buffered audio が残る時点) に EofReached が発火して
        // **末尾音声が切れる**。native 経路 (上の early-return ブロック) と同じく、
        // audio 有効時は audio buffer が quiet になり48ms経過してから EOF を確定する。
        // audio 無し (video のみ / 非 native transient) は
        // 即 quiet 扱い。閾値の意味は native 側 doc コメント参照。
        let audio_active_for_eof = self
            .audio
            .as_ref()
            .is_some_and(|audio| audio.output_ready())
            && self.info.as_ref().map(|i| i.has_audio).unwrap_or(false);
        let audio_drained = !audio_active_for_eof
            || ((self.clock.audio_lane_lost()
                || self.clock.audio_worker_exited()
                || self.clock.audio_tail_complete())
                && self.clock.audio_processed_secs() < EOF_DRAIN_AUDIO_QUIET_TOL
                && self.clock.audio_raw_pending_secs() < EOF_DRAIN_AUDIO_QUIET_TOL
                && self.clock.audio_tx_queued_secs() < EOF_DRAIN_AUDIO_QUIET_TOL
                && self.audio_rx_len() == 0);
        let seek_in_flight = self.clock.is_seeking();
        let eof_ready_now = self.clock.is_demux_exhausted()
            && (!self.info.as_ref().is_some_and(|info| info.has_video)
                || self.clock.video_tail_complete())
            && self.future_frames.is_empty()
            && latest_renderable.is_none()
            && !seek_in_flight
            && self.is_playing()
            && audio_drained;
        let eof_quiet_elapsed = if eof_ready_now {
            let quiet_since = *self.eof_loop_quiet_since.get_or_insert(tick_started);
            Some(tick_started.saturating_duration_since(quiet_since))
        } else {
            self.eof_loop_quiet_since = None;
            None
        };
        if eof_quiet_elapsed.is_some_and(|elapsed| elapsed >= eof_quiet_duration) {
            self.eof_loop_quiet_since = None;
            if self.loop_enabled.load(std::sync::atomic::Ordering::Acquire) {
                // ループ再生 ON: `loop_target_bits` (= app が書き戻している
                // 「現区間の開始秒」 / Full ループでは 0.0) にシークし続行。
                // T16: `clamp_loop_seek_target` で「末尾近すぎる target は 0 に倒す」
                // 安全弁を通し、duration 直前 loop での stutter (48ms ごと再発火) を回避。
                let raw = self.loop_target_secs();
                let target = self.clamp_loop_seek_target(raw);
                self.clear_pending_user_seek();
                self.note_playback_move(SeekOrigin::Internal(InternalContinuation::Loop));
                self.clock.request_seek(target);
                self.record_issued_seek(target);
                self.clear_audio_output_buffer();
                // 2026-05 root fix: `clock.set_playing(true)` 直書きは撤去
                // (engine 経由で更新)。
                // engine 側の epoch も同期 (= AvClock seek_serial と engine
                // current_seek_epoch の不整合を防ぐ)。loop 周回も autoplay 強制。
                // 呼び出し順注意: handle_seek_request → apply_command(Play)
                // (詳細は toggle_play を参照)。
                let mut g = self.engine.lock().unwrap();
                g.handle_seek_request(target);
                g.apply_internal_continuation(true, InternalContinuation::Loop);
            } else {
                // 末端到達 → engine に EofReached を同期的に流し、state=Eof +
                // AvClock freeze(duration) + playing=false を atomic に確定する。
                // native 経路と同じ理由・処理 (詳細はそちらの doc コメント参照)。
                // duration_secs == 0 の fallback も同じ。
                let duration_for_eof = eof_freeze_position(
                    self.info.as_ref().map(|info| info.duration_secs),
                    self.clock.now_secs(),
                );
                let mut g = self.engine.lock().unwrap();
                let cur_epoch = g.current_seek_epoch();
                g.handle_decoder_event(engine::state::DecoderEvent::EofReached {
                    epoch: cur_epoch,
                    duration_secs: duration_for_eof,
                });
            }
        } else if let Some(elapsed) = eof_quiet_elapsed {
            merge_next_wake(
                &mut next_due,
                Some(eof_quiet_duration.saturating_sub(elapsed)),
            );
        }

        // 最新フレームをテクスチャに反映
        let mut displayed_pts: Option<f64> = None;
        let upload_ms: f64 = 0.0;
        if let Some(frame) = latest_renderable {
            let first_of_serial = self.first_frame_event_last_epoch != Some(frame.seek_serial);
            let pts_for_log = frame.pts_secs;
            // GPU フレームは `gpu_latest` に **所有権ごと** 引き取り、UI は handle を
            // view で参照する。これで前フレームの HANDLE が次フレーム到着まで保持され、
            // 描画中に CloseHandle される race を防ぐ。
            match frame.data {
                #[cfg(windows)]
                decoder::VideoFrameData::Gpu(d3d) => {
                    let pts = frame.pts_secs;
                    let serial = frame.seek_serial;
                    let was_none = self.gpu_latest.is_none();
                    if let Some(mut previous) = self.gpu_latest.take() {
                        previous.reset_unpresented_shared_output();
                    }
                    self.gpu_latest = Some(d3d);
                    if was_none {
                        crate::logger::log(format!(
                            "VideoPlayer::tick: GPU frame received and stored in gpu_latest \
                         (pts={pts:.3}, serial={serial})"
                        ));
                    }
                    self.update_egui_frame_clock(
                        serial,
                        pts,
                        first_of_serial,
                        decoder_ahead,
                        "seek_override_wait_audio_gpu",
                        "seek_override_skip_clear_gpu",
                    );
                    self.emit_first_frame_event(pts);
                    self.last_displayed_pts_bits
                        .store(pts.to_bits(), Ordering::Release);
                    self.displayed_frame_seq.fetch_add(1, Ordering::Release);
                    displayed_pts = Some(pts);
                    // GPU frames do not need a CPU texture upload, but they still
                    // must flow through the common dropped_past accounting and
                    // perf event below. Returning here used to hide UI-side frame
                    // batching from perf logs on the D3D11VA path.
                }
                decoder::VideoFrameData::Cpu(_b) => {
                    // CPU pixel upload is performed by the native presenter on Windows.
                    // This limited path (including non-Windows) only accounts for PTS.
                    // override は frame.pts が override target 近傍のときだけ解除する。
                    // backward seek が外れて pts ≈ 元位置のフレームが新世代 serial で来た
                    // 場合に override を消すと、シークバーが target → 元位置にスナップバック
                    // する (= 「← シークが効かない」現象の本質)。target 近傍チェックを
                    // 入れて「シークが物理的に成功した」ときだけ通常クロックに戻す。
                    self.update_egui_frame_clock(
                        frame.seek_serial,
                        frame.pts_secs,
                        first_of_serial,
                        decoder_ahead,
                        "seek_override_wait_audio_cpu",
                        "seek_override_skip_clear_cpu",
                    );
                    self.emit_first_frame_event(pts_for_log);
                    self.last_displayed_pts_bits
                        .store(pts_for_log.to_bits(), Ordering::Release);
                    self.displayed_frame_seq.fetch_add(1, Ordering::Release);
                    displayed_pts = Some(pts_for_log);
                }
            }
        }

        // UI 側 skip 計上: latest_renderable を上書きした際に古い候補を捨てた
        // 累積数 (= dropped_past) を perf overlay 用カウンタに反映。
        if dropped_past > 0 {
            self.ui_dropped_past_count
                .fetch_add(dropped_past, Ordering::Relaxed);
        }

        // perf: tick 1 回ごとの状況を記録 (channel 詰まり / 描画詰まりの可視化)
        if crate::perf::is_enabled()
            && (pulled > 0 || dropped_old_serial > 0 || dropped_past > 0 || displayed_pts.is_some())
        {
            let lateness_ms = displayed_pts.map(|p| (now - p) * 1000.0).unwrap_or(0.0);
            crate::perf::event(
                "video",
                "tick",
                None,
                0,
                &[
                    ("now", serde_json::Value::from(now)),
                    (
                        "displayed_pts",
                        serde_json::Value::from(displayed_pts.unwrap_or(f64::NAN)),
                    ),
                    ("lateness_ms", serde_json::Value::from(lateness_ms)),
                    ("pulled", serde_json::Value::from(pulled)),
                    (
                        "dropped_old_serial",
                        serde_json::Value::from(dropped_old_serial),
                    ),
                    ("dropped_past", serde_json::Value::from(dropped_past)),
                    ("upload_ms", serde_json::Value::from(upload_ms)),
                ],
            );
        }

        #[cfg(windows)]
        self.pump_native_hover_thumbnail();

        // 再生中 / seek 中 / 動画オープン中 なら repaint 予約。
        // seek 中も polling 必須: post-seek 第一フレームが channel に積まれても
        // egui に repaint 要求が無いと UI が起きず channel が drain されない。
        //
        // 動画オープン中 (`displayed_frame_seq == 0` の間) も polling 必須
        // (Codex P3 第 13 ラウンド): native presenter の center HUD は
        // `set_native_playback_status` で送られた `prep_status` snapshot を見て
        // 「メタデータ読込中... NN MB / YY MB」を描画している。app.rs:13373 がこの
        // 呼び出しを行うのは egui の update tick の中でだけなので、ここで repaint を
        // 要求しないと egui がスリープして bytes_read が増えても overlay に届かない。
        // 50ms 間隔で polling すれば、HUD の数値は概ね 50ms ごとに更新される
        // (= 体感は十分滑らか、CPU 負担も無視できる)。
        // **engine_state も含む** (Codex P1 2026-05-17、上記 native 経路と同じ理由):
        // 1 枚目表示済みでも engine が Loading/Buffering/Seeking なら preparing 扱い。
        //
        // **audio-only では displayed_frame_seq が永久に 0** (映像 frame を表示しない)
        // なので、`==0` を無条件に preparing 扱いすると Paused/Eof でも 50ms repaint を
        // 返し続け egui がスリープできない (Codex P2, round 2)。has_video のときだけ
        // frame 未表示を preparing に含め、audio-only は engine state だけで判定する。
        let has_video = self.info.as_ref().map(|i| i.has_video).unwrap_or(true);
        let preparing = (has_video && self.displayed_frame_seq.load(Ordering::Relaxed) == 0)
            || self.is_engine_preparing();
        if self.is_playing() || seek_in_flight_for_display || preparing {
            let mut due = next_due.unwrap_or_else(|| std::time::Duration::from_millis(33));
            if seek_in_flight_for_display && displayed_pts.is_none() {
                // 2 秒以内は vsync 周期 (16ms) で polling、超えたら decoder 故障を
                // 疑って 100ms に back off (CPU 100% 連発を抑制)。
                let elapsed = self
                    .seek_inflight_since
                    .map(|t| t.elapsed())
                    .unwrap_or_default();
                let poll = if elapsed > std::time::Duration::from_secs(2) {
                    std::time::Duration::from_millis(100)
                } else {
                    std::time::Duration::from_millis(16)
                };
                due = due.min(poll);
            }
            if preparing {
                // 準備中は 50ms で十分。is_playing と組み合わさったときは min が効いて
                // より短い方が採用される。
                due = due.min(std::time::Duration::from_millis(50));
            }
            Some(due)
        } else {
            None
        }
    }

    #[cfg(windows)]
    fn pump_native_hover_thumbnail(&self) {
        let Some(output) = self.native_output.as_ref() else {
            return;
        };
        let request = self
            .native_hover_thumbnail_request
            .lock()
            .ok()
            .and_then(|request| *request);
        let Some(request) = request else {
            return;
        };
        let Some(thumb) = self.nearest_seek_thumbnail(request.target_secs, request.tolerance_secs)
        else {
            self.request_seek_thumbnail(request.target_secs, request.tolerance_secs);
            return;
        };
        let key = NativeHoverThumbnailKey {
            target_bits: thumb.target_secs.to_bits(),
            width: thumb.width,
            height: thumb.height,
            rgba_ptr: Arc::as_ptr(&thumb.rgba) as usize,
        };
        if let Ok(mut sent) = self.native_hover_thumbnail_sent_key.lock() {
            if *sent == Some(key) {
                return;
            }
            *sent = Some(key);
        }
        output.set_hover_thumbnail(Some(native_presenter::NativeOverlayThumbnail {
            target_secs: thumb.target_secs,
            match_tolerance_secs: crate::video::thumbnail::cache_lookup_tolerance(
                request.tolerance_secs,
                self.info.as_ref().map(|info| info.avg_fps).unwrap_or(0.0),
            ),
            width: thumb.width,
            height: thumb.height,
            rgba: thumb.rgba,
        }));
    }

    /// 表示済フレーム数の累積値。perf overlay が経路 (GPU/CPU) に依存せず
    /// 「新フレームが届いたか」を 1 atomic load で検知できる。
    pub fn displayed_frame_seq(&self) -> u64 {
        self.displayed_frame_seq.load(Ordering::Acquire)
    }

    /// skip された frame の累積数 (decoder 側 video_tx Full + UI 側 dropped_past)。
    /// 互換用の合算値。perf overlay は `skip_counters()` で色分け表示する。
    pub fn skipped_frame_count(&self) -> u64 {
        self.decoder_dropped_full_count.load(Ordering::Acquire)
            + self.ui_dropped_past_count.load(Ordering::Acquire)
    }

    /// skip された frame の累積数を原因別に返す。
    /// `(decoder_dropped_full, ui_dropped_past)`。
    pub fn skip_counters(&self) -> (u64, u64) {
        (
            self.decoder_dropped_full_count.load(Ordering::Acquire),
            self.ui_dropped_past_count.load(Ordering::Acquire),
        )
    }

    /// UI 側 future_frames に並んでいる frame 数 (= 表示待ち バッファ残量)。
    /// perf overlay で skip 発生時のコンテキスト (= starvation か overflow か) を
    /// 見極めるために使う。
    pub fn pending_frames(&self) -> usize {
        self.future_frames.len()
    }

    /// EngineActor の現 state code (Phase 9.B: perf overlay の warmup 区間表示用)。
    /// `Playing` 以外 (= Buffering / Loading / Seeking / Paused / Eof) なら cpal
    /// 出力が silent になっており、UI tick の表示も target 位置で凍結している。
    /// `published_state_handle` 経由なので Mutex を取らない atomic load で済む。
    pub fn engine_state_code(&self) -> u8 {
        self.engine_state_atomic
            .load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn engine_state_name(&self) -> &'static str {
        engine_state_code_name(self.engine_state_code())
    }

    /// EngineActor の published state が terminal EOF なら true。
    /// demux の先読み完了とは異なり、出力の drain 後に再生が終了した状態。
    pub fn is_at_eof(&self) -> bool {
        self.engine_state_code() == engine::actor::state_code::EOF
    }

    /// engine が readiness 待ちの遷移中か (= Loading / Buffering / Seeking)。
    /// `tick()` の `preparing` 判定で「次の tick を 50ms 後に予約する」かを決める用途。
    ///
    /// **重要** (Codex P1 2026-05-17): 旧コードは `displayed_frame_seq == 0` だけを
    /// preparing 扱いにしていたが、`FirstFrameReady` が audio の `BufferReady` より先に
    /// 届くケース (= h264 hot GOP + cpal の 70ms 音声起動遅延) で 1 枚目表示後すぐ
    /// preparing=false となり、tick が repaint を予約せず engine が Buffering で固着
    /// していた。`BufferReady` イベントは engine_event_rx に積まれるが、次の UI tick が
    /// 走らないと `drain_engine_events` に到達しないため、transition_to_playing が
    /// 発火せず「1 枚目だけ出てそのまま静止」という症状になる。
    pub fn is_engine_preparing(&self) -> bool {
        matches!(
            self.engine_state_code(),
            engine::actor::state_code::LOADING
                | engine::actor::state_code::BUFFERING
                | engine::actor::state_code::SEEKING
        )
    }

    pub fn current_seek_serial(&self) -> u64 {
        self.clock.current_seek_serial()
    }

    pub(crate) fn set_loop_picture_end(&self, serial: u64, end: Option<f64>) {
        self.clock.set_loop_picture_end(serial, end);
    }

    pub fn video_rx_len(&self) -> usize {
        self.decode.video_rx.len()
    }

    pub fn audio_rx_len(&self) -> usize {
        self.decode.audio_rx.len()
    }

    /// presenter thread 内 init error を取り込んで `self.error` に転写する。
    /// App 側 (`update_video_state`) が `native_presenter_closed()` を観測したタイミングで
    /// 防御的に呼ぶ — `closed=true` を Acquire load で観測した時点で、writer の
    /// init_error 書き込み (Release-before) が必ず可視なので、ここで take すれば
    /// tick との二重 race も含めて確実に拾える。冪等。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn consume_native_init_error(&mut self) {
        if self.error.is_some() {
            return;
        }
        if let Some(out) = self.native_output.as_ref() {
            if let Some(err) = out.take_init_error() {
                self.error = Some(err);
                self.shutdown_workers_for_error();
            }
        }
    }

    /// 呼び出し元 (= `start_fs_load`) が `native_video_presenter_config` の
    /// 取得に同期的に失敗したとき、construct 済み player に init エラーを伝える
    /// 正規 API。`error` フィールドに message を立てた直後に
    /// `shutdown_workers_for_error()` を呼んで decoder / audio / thumb worker を
    /// 停止する (= `tick()` が `error.is_some()` で早期 return するため、
    /// 放置すると裏で再生パイプラインだけが回り続けることを防ぐ)。
    ///
    /// `VideoPlayer::open(..., native_output_config=None)` は fast-swap 経路で
    /// 意図的に呼ばれるシグナルなので open() 内ではエラー扱いしない。実エラー
    /// 判定は呼び出し元の責務。
    #[cfg(windows)]
    #[allow(dead_code)]
    pub(crate) fn fail_native_init(&mut self, message: String) {
        self.error = Some(message);
        self.shutdown_workers_for_error();
    }

    /// `error` を立てた直後に裏で動き続けている decoder / audio / thumbnail worker を
    /// 停止する。呼び出し元は 3 経路:
    ///   1. `open()` の spawn 失敗パス (config=Some だが presenter スレッド生成失敗)
    ///   2. `consume_native_init_error()` (presenter thread 内 init 失敗を tick で検知)
    ///   3. `fail_native_init()` (呼び出し元が `native_video_presenter_config` の
    ///      同期取得に失敗 = config=None を検知して通知)
    ///
    /// 内部的には `shutdown()` と同じ処理 (cancel フラグ + audio drop) に加えて
    /// thumbnail worker も解放する。完全 idempotent なので open() から複数回呼んでも安全。
    fn stop_video_output(&mut self) {
        let previous = std::mem::replace(&mut self.video_output, VideoOutputState::Inactive);
        if let VideoOutputState::RemoteHeadless(headless) = previous {
            drop(headless);
        }
    }

    fn shutdown_workers_for_error(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Release);
        #[cfg(windows)]
        self.cancel_dsp_acquisition();
        self.stop_video_output();
        self.close_audio_output();
        self.audio.take();
        self.thumb_worker.take();
        #[cfg(windows)]
        {
            if let Some(mut frame) = self.gpu_latest.take() {
                frame.reset_unpresented_shared_output();
            }
            native_drain_unpresented_queue(&mut self.future_frames);
        }
    }

    /// Drop 前に明示的に呼ぶと、音声の要求を先に失効させて pump を終了できる。
    /// 物理ストリームは audio-device スレッドが無音で待機させる。
    /// UI はその完了を待たず、次の動画の準備を進める。
    pub fn shutdown(&mut self) {
        self.engine.lock().unwrap().discard_playback_start();
        self.cancel
            .store(true, std::sync::atomic::Ordering::Release);
        self.stop_video_output();
        #[cfg(windows)]
        {
            if let Some(mut frame) = self.gpu_latest.take() {
                frame.reset_unpresented_shared_output();
            }
            native_drain_unpresented_queue(&mut self.future_frames);
        }
        // キューを消すより先に失効させ、以後の pump / callback を無音にする。
        self.close_audio_output();
        self.audio.take();
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.engine.lock().unwrap().discard_playback_start();
        // shutdown() が事前に呼ばれていなければここで stop。
        self.cancel
            .store(true, std::sync::atomic::Ordering::Release);
        self.stop_video_output();
        #[cfg(windows)]
        {
            if let Some(mut frame) = self.gpu_latest.take() {
                frame.reset_unpresented_shared_output();
            }
            native_drain_unpresented_queue(&mut self.future_frames);
        }
        self.close_audio_output();
        self.audio.take();
        // decoder thread は cancel フラグを見て終了
    }
}

fn dummy_decode_handles() -> DecodeHandles {
    let (_, video_rx) = crossbeam_channel::bounded(0);
    let (_, audio_rx) = crossbeam_channel::bounded(0);
    let (_, info_rx) = crossbeam_channel::bounded(0);
    let (_, audio_track_selection_rx) = crossbeam_channel::bounded(0);
    DecodeHandles {
        video_rx,
        audio_rx,
        info_rx,
        audio_track_selection_rx,
        prep_progress: crate::video::avio_progress::PreparingProgress::new(),
        video_tap: crate::video::stream::video_tap::VideoTapController::disconnected(),
    }
}

fn dummy_audio_rx() -> crossbeam_channel::Receiver<decoder::AudioFrame> {
    let (_, rx) = crossbeam_channel::bounded(0);
    rx
}

fn dummy_video_rx() -> crossbeam_channel::Receiver<VideoFrame> {
    let (_, rx) = crossbeam_channel::bounded(0);
    rx
}

#[cfg(test)]
#[path = "playback_position_tests.rs"]
mod playback_position_tests;

#[cfg(test)]
mod tests {
    use super::SeekPlayback;
    fn loading_resume_player(
        resume: crate::settings::VideoResumePosition,
        autoplay: bool,
    ) -> (
        super::VideoPlayer,
        crossbeam_channel::Sender<Result<super::VideoInfo, String>>,
        super::VideoInfo,
    ) {
        let (player, tx, mut info) = super::VideoPlayer::loading_resume_disconnected_for_test(
            std::path::PathBuf::from("resume-origin.ts"),
            resume,
            autoplay,
        );
        info.duration_secs = 30.0;
        info.timeline_origin_secs = 36000.0;
        (player, tx, info)
    }

    #[test]
    fn egui_frame_step_long_reverse_and_play_clear_without_writing_clock() {
        // GPU texture import/presentation needs hardware; this tests only the
        // shared CPU/GPU clock policy. CPU tick routing is covered separately.
        let (wait, skip) = ("wait_audio", "skip_clear");
        for (active, pts) in [(true, 8.0), (false, 8.0), (false, 9.96)] {
            let player = super::VideoPlayer::stream_ready_disconnected_for_test("step.mp4".into());
            player.set_position_for_test(10.0);
            player.clock.request_frame_step_seek(0.0, 10.0, -1);
            let serial = player.current_seek_serial();
            player
                .frame_step_active
                .store(active, super::Ordering::Release);
            player.update_egui_frame_clock(serial, pts, true, false, wait, skip);
            assert!(!player.clock.is_seeking());
            assert_eq!(player.position(), 10.0);
            assert!(!player.clock.is_pending_frame_step(serial));
        }
    }

    #[test]
    fn egui_cpu_tick_long_reverse_through_play_pause_entry_points() {
        for route in ["paused", "play", "play_pause"] {
            let mut player =
                super::VideoPlayer::video_only_disconnected_for_test("step-tick.mp4".into());
            #[cfg(windows)]
            {
                player.native_output = None;
            }
            let (tx, rx) = crossbeam_channel::bounded(4);
            player.decode.video_rx = rx;
            player.set_position_for_test(10.0);
            player.set_last_displayed_pts_for_test(10.0);
            player.step_frame(-1);
            let epoch = player.current_seek_serial();
            player.engine.lock().unwrap().handle_decoder_event(
                super::engine::state::DecoderEvent::SeekCompleted {
                    epoch,
                    actual_pts: 10.0,
                },
            );
            if route != "paused" {
                player.toggle_play();
                assert!(!player.is_frame_step_active());
                if route == "play_pause" {
                    player.toggle_play();
                }
            }
            tx.send(test_video_frame(epoch, 8.0)).unwrap();
            player.tick(&egui::Context::default());
            assert_eq!(player.last_displayed_pts_secs(), Some(8.0), "{route}");
            assert!(!player.clock.is_seeking(), "{route}");
            assert_eq!(player.clock.anchor_pts_for_test(), 8.0, "{route}");
            assert_eq!(
                player.engine_state_name(),
                if route == "play" { "Playing" } else { "Paused" },
                "{route}"
            );
        }
    }

    #[test]
    fn egui_frame_step_old_serial_and_normal_seek_keep_distance_rule() {
        let player = super::VideoPlayer::stream_ready_disconnected_for_test("step.mp4".into());
        player.set_position_for_test(10.0);
        player.clock.request_frame_step_seek(0.0, 10.0, -1);
        let old = player.current_seek_serial();
        player.clock.request_seek(20.0);
        player.update_egui_frame_clock(old, 8.0, true, false, "wait", "skip");
        assert!(player.clock.is_seeking());
        assert_eq!(player.position(), 20.0);
        player.update_egui_frame_clock(
            player.current_seek_serial(),
            8.0,
            true,
            false,
            "wait",
            "skip",
        );
        assert!(player.clock.is_seeking());
        player
            .clock
            .clear_seek_target_override(player.current_seek_serial());
        assert_eq!(player.position(), 10.0);
    }

    #[test]
    fn egui_frame_step_retired_serial_allows_silent_fallback() {
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test("step.mp4".into());
        player.clock.request_frame_step_seek(0.0, 10.0, -1);
        let serial = player.current_seek_serial();
        player.clock.clear_seek_target_override(serial);
        player.audio = None;
        player.clock.mark_audio_lane_lost();
        player.clock.set_playing(true);
        player.clock.set_fallback_anchor(10.0);
        player.update_egui_frame_clock(serial, 9.8, false, false, "wait", "skip");
        assert_eq!(player.clock.anchor_pts_for_test(), 9.8);
    }

    #[test]
    fn egui_first_frame_readiness_bypasses_full_lane() {
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test("step.mp4".into());
        player.seek_paused_frame_step_internal(0.0, 10.0, 1);
        let epoch = player.current_seek_serial();
        player.engine.lock().unwrap().handle_decoder_event(
            super::engine::state::DecoderEvent::SeekCompleted {
                epoch,
                actual_pts: 10.0,
            },
        );
        player.engine.lock().unwrap().handle_audio_event(
            super::engine::state::AudioEvent::BufferReady {
                epoch,
                pts: 10.0,
                wall_now: std::time::Instant::now(),
            },
        );
        while player
            .engine_event_tx
            .try_send(super::EngineEvent::Decoder(
                super::engine::state::DecoderEvent::FirstFrameReady { epoch: 0, pts: 0.0 },
            ))
            .is_ok()
        {}
        player.emit_first_frame_event(10.04);
        assert_eq!(player.engine_state_name(), "Paused");
        player.clock.clear_seek_target_override(epoch);
        assert_eq!(player.position(), 10.04);
        player.emit_first_frame_event(11.0);
        assert_eq!(player.position(), 10.04);
    }

    #[test]
    fn frame_step_initializes_engine_and_clears_audio_before_publish() {
        let player = super::VideoPlayer::stream_ready_disconnected_for_test("step.mp4".into());
        player.clock.add_audio_tx_queued_secs(1.0);
        player.seek_paused_frame_step_before_publish(0.0, 10.0, -1, || {
            assert!(player.clock.take_seek_request().is_none());
            assert!(
                player
                    .clock
                    .is_pending_frame_step(player.current_seek_serial())
            );
            assert_eq!(player.engine_state_name(), "Seeking");
            assert_eq!(player.clock.audio_tx_queued_secs(), 0.0);
        });
        assert!(player.clock.take_seek_request().is_some());
    }

    #[test]
    fn frame_step_rejection_keeps_playback_start_and_pending_user_seek() {
        for route in ["accepted", "start", "end", "waiting"] {
            let player = super::VideoPlayer::stream_ready_disconnected_for_test("step.mp4".into());
            let base = match route {
                "start" => 0.0,
                "end" => 29.99,
                _ => 10.0,
            };
            player.set_position_for_test(base);
            player.set_last_displayed_pts_for_test(base);
            if route == "waiting" {
                player.step_frame(1);
            }
            player
                .engine
                .lock()
                .unwrap()
                .register_playback_start(super::PlaybackStartOrigin::UserPlay);
            player
                .user_seek_coalesce
                .lock()
                .unwrap()
                .pending_target_secs = Some(15.0);
            player.step_frame(if route == "start" { -1 } else { 1 });
            assert_eq!(
                player
                    .engine
                    .lock()
                    .unwrap()
                    .has_awaiting_playback_start_for_test(),
                route != "accepted",
                "{route}"
            );
            assert_eq!(
                player
                    .user_seek_coalesce
                    .lock()
                    .unwrap()
                    .pending_target_secs,
                if route == "accepted" {
                    None
                } else {
                    Some(15.0)
                },
                "{route}"
            );
        }
    }

    #[test]
    fn player_resume_media_and_legacy_restore_once_through_metadata_before_first_frame() {
        use crate::settings::VideoResumePosition::{LegacyRaw, Media};
        for (resume, initial) in [(Media(12.0), 12.0), (LegacyRaw(36012.0), 0.0)] {
            for autoplay in [false, true] {
                let (mut player, tx, info) = loading_resume_player(resume, autoplay);
                assert_eq!(player.position(), initial);
                assert!(!player.is_playing());
                assert_eq!(player.current_seek_serial(), 0);
                assert!(player.remote_stream_start_inputs().is_none());
                assert_eq!(player.resume_position_for_save(false), None);
                assert_eq!(player.resume_position_for_save(true), None);
                tx.send(Ok(info)).unwrap();
                let ctx = egui::Context::default();
                player.tick(&ctx);
                assert_eq!(player.position(), 12.0);
                assert_eq!(player.current_seek_serial(), 1);
                assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 12.0);
                assert_eq!(player.intent_playing(), autoplay);
                assert!(!player.is_playing());
                assert!(player.pending_resume_secs.is_none());
                assert_eq!(player.resume_position_for_save(false), Some(12.0));
                assert_eq!(player.resume_position_for_save(true), Some(12.0));
                assert_eq!(player.displayed_frame_seq.load(super::Ordering::Acquire), 0);
                let remote = player.remote_stream_start_inputs().unwrap();
                assert_eq!(remote.source_origin_secs, 12.0);
                // Repeated metadata must not issue another restore or reset the target.
                player.engine.lock().unwrap().handle_decoder_event(
                    super::engine::state::DecoderEvent::InfoReceived {
                        epoch: 0,
                        duration_secs: 30.0,
                        has_audio: true,
                        has_video: true,
                    },
                );
                player.tick(&ctx);
                assert_eq!(player.position(), 12.0);
                assert_eq!(player.current_seek_serial(), 1);
                assert!(player.clock.take_seek_request().is_none());
            }
        }
    }

    #[test]
    fn player_resume_rejects_invalid_or_finished_values_at_metadata() {
        use crate::settings::VideoResumePosition::{LegacyRaw, Media};
        for resume in [
            Media(0.5),
            Media(28.0),
            Media(f64::NAN),
            Media(f64::INFINITY),
            Media(-1.0),
            LegacyRaw(35999.0),
            LegacyRaw(36000.5),
            LegacyRaw(36028.0),
        ] {
            let (mut player, tx, info) = loading_resume_player(resume, false);
            assert!(player.position().is_finite());
            tx.send(Ok(info)).unwrap();
            let ctx = egui::Context::default();
            player.tick(&ctx);
            assert!(player.pending_resume_secs.is_none());
            assert_eq!(player.position(), 0.0, "{resume:?}");
            assert_eq!(
                player
                    .remote_stream_start_inputs()
                    .unwrap()
                    .source_origin_secs,
                0.0,
                "{resume:?}"
            );
            assert_eq!(player.current_seek_serial(), 0, "{resume:?}");
            assert!(player.clock.take_seek_request().is_none());
            player.tick(&ctx);
            assert_eq!(player.position(), 0.0, "{resume:?}");
        }
    }

    #[test]
    fn player_premetadata_seek_supersedes_saved_resume_across_sibling_routes() {
        use crate::settings::VideoResumePosition::{LegacyRaw, Media};
        for resume in [Media(12.0), LegacyRaw(36012.0)] {
            for route in ["absolute", "paused", "strip-paused", "remote"] {
                let (mut player, tx, info) = loading_resume_player(resume, false);
                match route {
                    "absolute" => player.seek(
                        20.0,
                        super::SeekPlayback::PreserveIntent,
                        super::SeekOrigin::User,
                    ),
                    "paused" => player.seek_paused(20.0),
                    "strip-paused" => {
                        player.seek_with_play_state(20.0, false, super::SeekOrigin::User)
                    }
                    "remote" => player.seek_for_remote_streaming(20.0),
                    _ => unreachable!(),
                }
                assert_eq!(player.current_seek_serial(), 1);
                assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 20.0);
                tx.send(Ok(info)).unwrap();
                let ctx = egui::Context::default();
                player.tick(&ctx);
                assert!(player.pending_resume_secs.is_none());
                assert_eq!(player.position(), 20.0, "{route}");
                assert_eq!(player.current_seek_serial(), 1, "{route}");
                assert!(player.clock.take_seek_request().is_none(), "{route}");
                assert_eq!(
                    player
                        .remote_stream_start_inputs()
                        .unwrap()
                        .source_origin_secs,
                    20.0
                );
                player.tick(&ctx);
                assert_eq!(player.position(), 20.0, "{route}");
                assert_eq!(player.current_seek_serial(), 1, "{route}");
            }
        }
    }

    #[test]
    fn resume_migration_resolves_raw_only_after_info_and_never_converts_media_twice() {
        use crate::settings::VideoResumePosition::{LegacyRaw, Media};
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("resume-origin.ts"),
        );
        let info = player.info.as_mut().unwrap();
        info.duration_secs = 12.0;
        info.timeline_origin_secs = 36000.0;
        assert_eq!(
            super::resolve_resume_for_info(Some(LegacyRaw(36004.0)), info),
            Some(4.0)
        );
        assert_eq!(
            super::resolve_resume_for_info(Some(LegacyRaw(35999.0)), info),
            None
        );
        assert_eq!(
            super::resolve_resume_for_info(Some(Media(4.0)), info),
            Some(4.0)
        );
        assert_eq!(
            super::resolve_resume_for_info(Some(LegacyRaw(36008.0)), info),
            None
        );
        assert_eq!(
            super::resolve_resume_for_info(Some(LegacyRaw(f64::NAN)), info),
            None
        );
        // Files outside the corrected demuxers have an identity timeline, even with raw start > 0.
        info.timeline_origin_secs = 0.0;
        assert_eq!(
            super::resolve_resume_for_info(Some(LegacyRaw(4.0)), info),
            Some(4.0)
        );
        assert_eq!(
            super::resolve_resume_for_info(Some(Media(4.0)), info),
            Some(4.0)
        );
    }

    #[test]
    fn playback_start_user_seek_from_eof_emits_one_new_success_for_each_api() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        for route in ["absolute", "relative", "strip"] {
            let player = playback_start_test_player();
            player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
            let first = player.take_playback_success().unwrap();
            player.mark_eof_for_test(30.0);
            match route {
                "absolute" => player.seek(0.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
                "relative" => assert_eq!(
                    player.seek_relative(-10.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
                    super::RelativeSeekOutcome::Seeked
                ),
                "strip" => {
                    player.seek_immediate(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User)
                }
                _ => unreachable!(),
            }
            assert!(player.intent_playing());
            assert!(player.take_playback_success().is_none());
            player.complete_seek_for_test(player.position());
            let replay = player.take_playback_success().expect(route);
            assert_ne!(replay.id, first.id);
            assert_eq!(replay.origin, PlaybackStartOrigin::UserPlay);
            player.complete_seek_for_test(player.position());
            assert!(player.take_playback_success().is_none());
        }
    }

    #[test]
    fn playback_start_seek_preserves_autoplay_and_internal_loop_start() {
        use super::{InternalContinuation, PlaybackStartOrigin, SeekOrigin};
        for eof in [false, true] {
            let player = playback_start_test_player();
            player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
            let first = player.take_playback_success().unwrap();
            if eof {
                player.mark_eof_for_test(30.0);
                player.seek(
                    0.0,
                    SeekPlayback::StartPlayback,
                    SeekOrigin::Internal(InternalContinuation::Loop),
                );
            } else {
                player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
                // A second user request while autoplay is waiting for seek readiness.
                assert!(!player.is_playing());
                assert!(player.intent_playing());
                player.seek_with_play_state(8.0, true, SeekOrigin::User);
            }
            player.complete_seek_for_test(player.position());
            assert!(player.take_playback_success().is_none());
            assert!(player.playback_success_is_current(first.id));
        }
    }

    #[test]
    fn playback_start_seek_before_autoplay_readiness_keeps_initial_success() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        let player = playback_start_test_player();
        {
            let mut actor = player.engine.lock().unwrap();
            actor.begin_loading();
            actor.register_playback_start(PlaybackStartOrigin::NewSource);
            actor.apply_internal_continuation(true, super::InternalContinuation::Transport);
            actor.handle_decoder_event(super::engine::state::DecoderEvent::InfoReceived {
                epoch: 0,
                duration_secs: 30.0,
                has_audio: false,
                has_video: true,
            });
        }
        assert!(!player.is_playing());
        player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        player.complete_seek_for_test(5.0);
        assert_eq!(
            player.take_playback_success().unwrap().origin,
            PlaybackStartOrigin::NewSource
        );
        assert!(player.take_playback_success().is_none());
    }

    #[test]
    fn playback_start_user_seek_after_user_pause_waits_for_explicit_play() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        let player = playback_start_test_player();
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        let first = player.take_playback_success().unwrap();
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        player.complete_seek_for_test(5.0);
        assert!(!player.intent_playing());
        assert!(player.take_playback_success().is_none());
        player.toggle_play();
        let next = player.take_playback_success().unwrap();
        assert_eq!(next.origin, PlaybackStartOrigin::UserPlay);
        assert_ne!(first.id, next.id);
    }

    #[test]
    fn playback_start_user_seek_and_play_during_normalize_preserve_established_start() {
        use super::{InternalContinuation, PlaybackStartOrigin, SeekOrigin};
        for route in [
            "seek",
            "relative",
            "with_play_state",
            "toggle",
            "explicit_play",
        ] {
            let player = playback_start_test_player();
            player.confirm_playback_start_for_test(PlaybackStartOrigin::UserPlay);
            let first = player.take_playback_success().unwrap();
            player.set_playing_internal(false, InternalContinuation::Normalize);
            assert!(!player.intent_playing());
            match route {
                "seek" => player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
                "relative" => {
                    player.seek_relative(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
                }
                "with_play_state" => player.seek_with_play_state(5.0, true, SeekOrigin::User),
                "toggle" => player.toggle_play(),
                "explicit_play" => {
                    player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay)
                }
                _ => unreachable!(),
            }
            player.complete_seek_for_test(5.0);
            player.set_playing_internal(true, InternalContinuation::Normalize);
            assert!(player.take_playback_success().is_none(), "{route}");
            assert!(player.playback_success_is_current(first.id), "{route}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn playback_start_established_dsp_wait_user_seek_has_no_new_success() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        for from_eof in [false, true] {
            let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                "dsp-established.mp4".into(),
            );
            player.confirm_playback_start_for_test(PlaybackStartOrigin::UserPlay);
            let first = player.take_playback_success().unwrap();
            if from_eof {
                player.mark_eof_for_test(30.0);
            }
            player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
                super::audio::AudioDspChain {
                    effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    user: None,
                    effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                    coordinator: std::sync::Arc::new(
                        super::dsp::coordinator::DspProcessingCoordinator::default(),
                    ),
                },
                true,
            ));
            // First seek starts acquisition; the second arrives while its internal Pause is active.
            player.seek(0.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                super::LocalDspAcquisition::Waiting(_)
            ));
            assert!(!player.intent_playing());
            player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !player.audio.as_ref().unwrap().has_dsp_token()
                && std::time::Instant::now() < deadline
            {
                player.poll_dsp_acquisition();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(player.audio.as_ref().unwrap().has_dsp_token());
            player.complete_seek_for_test(5.0);
            if from_eof {
                let replay = player.take_playback_success().unwrap();
                assert_eq!(replay.origin, PlaybackStartOrigin::UserPlay);
                assert_ne!(replay.id, first.id);
            } else {
                assert!(player.take_playback_success().is_none());
                assert!(player.playback_success_is_current(first.id));
            }
            assert!(player.take_playback_success().is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn playback_start_eof_user_seek_survives_dsp_wait_and_normalize_once() {
        use super::{InternalContinuation, PlaybackStartOrigin, SeekOrigin};
        let mut player =
            super::VideoPlayer::stream_ready_disconnected_for_test("dsp-eof.mp4".into());
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        let first = player.take_playback_success().unwrap();
        player.mark_eof_for_test(30.0);
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            super::audio::AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::new(
                    super::dsp::coordinator::DspProcessingCoordinator::default(),
                ),
            },
            true,
        ));
        player.seek(4.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Waiting(_)
        ));
        assert!(player.take_playback_success().is_none());
        // A newer seek during acquisition must keep the same pending logical start.
        player.seek(6.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !player.audio.as_ref().unwrap().has_dsp_token()
            && std::time::Instant::now() < deadline
        {
            player.poll_dsp_acquisition();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(player.audio.as_ref().unwrap().has_dsp_token());
        player.set_playing_internal(false, InternalContinuation::Normalize);
        player.complete_seek_for_test(6.0);
        assert!(player.take_playback_success().is_none());
        player.set_playing_internal(true, InternalContinuation::Normalize);
        let replay = player.take_playback_success().unwrap();
        assert_eq!(replay.origin, PlaybackStartOrigin::UserPlay);
        assert_ne!(first.id, replay.id);
        player.set_playing_internal(false, InternalContinuation::Normalize);
        player.set_playing_internal(true, InternalContinuation::Normalize);
        assert!(player.take_playback_success().is_none());
    }

    #[test]
    fn paused_seek_audio_only_completes_on_readiness_for_position_and_configuration_apis() {
        use super::{InternalContinuation, SeekOrigin};
        for route in ["absolute", "relative", "strip", "configuration"] {
            let player = audio_only_paused_seek_player();
            player.clock.set_paused_position(10.0);
            match route {
                "absolute" => player.seek(15.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
                "relative" => {
                    player.seek_relative(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
                }
                "strip" => {
                    player.seek_immediate(15.0, SeekPlayback::PreserveIntent, SeekOrigin::User)
                }
                "configuration" => player.seek_with_play_state(
                    15.0,
                    false,
                    SeekOrigin::Internal(InternalContinuation::AudioTrack),
                ),
                _ => unreachable!(),
            }
            let request = player.clock.take_seek_request().unwrap();
            assert_eq!(request.target_secs, 15.0, "{route}");
            assert!(player.is_seeking());
            assert!(!player.intent_playing());
            player.engine.lock().unwrap().handle_decoder_event(
                super::engine::state::DecoderEvent::SeekCompleted {
                    epoch: request.serial,
                    actual_pts: 15.0,
                },
            );
            assert!(player.is_seeking(), "audio must be ready first: {route}");
            player.engine.lock().unwrap().handle_audio_event(
                super::engine::state::AudioEvent::BufferReady {
                    epoch: request.serial,
                    pts: 15.0,
                    wall_now: std::time::Instant::now(),
                },
            );
            assert!(!player.is_seeking(), "{route}");
            assert_eq!(player.position(), 15.0, "{route}");
            assert_eq!(player.engine_state_name(), "Paused", "{route}");
            assert!(!player.intent_playing());
            assert!(!player.is_playing());
            assert!(player.take_playback_success().is_none());
        }
    }

    fn audio_only_paused_seek_player() -> super::VideoPlayer {
        let mut player =
            super::VideoPlayer::stream_ready_disconnected_for_test("paused.mp3".into());
        player.set_has_video_for_test(false);
        {
            let mut engine = player.engine.lock().unwrap();
            engine.begin_loading();
            engine.handle_decoder_event(super::engine::state::DecoderEvent::InfoReceived {
                epoch: 0,
                duration_secs: 30.0,
                has_audio: true,
                has_video: false,
            });
        }
        player.set_playing_with_origin(false, super::PlaybackStartOrigin::UserPlay);
        player
    }

    fn complete_audio_seek_epoch(player: &super::VideoPlayer, epoch: u64, target: f64) {
        let mut engine = player.engine.lock().unwrap();
        engine.handle_decoder_event(super::engine::state::DecoderEvent::SeekCompleted {
            epoch,
            actual_pts: target,
        });
        engine.handle_audio_event(super::engine::state::AudioEvent::BufferReady {
            epoch,
            pts: target,
            wall_now: std::time::Instant::now(),
        });
    }

    #[test]
    fn paused_seek_audio_only_pending_completes_without_playing() {
        let player = audio_only_paused_seek_player();
        player.seek(5.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        let first = player.clock.take_seek_request().unwrap();
        player.seek(8.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        assert_eq!(
            player
                .user_seek_coalesce
                .lock()
                .unwrap()
                .pending_target_secs,
            Some(8.0)
        );
        assert_eq!(player.current_seek_serial(), first.serial);
        complete_audio_seek_epoch(&player, first.serial, 5.0);
        assert!(!player.is_seeking());
        assert_eq!(player.position(), 5.0);
        player.maybe_issue_pending_user_seek();
        let second = player.clock.take_seek_request().unwrap();
        assert_eq!(second.serial, first.serial + 1);
        assert_eq!(second.target_secs, 8.0);
        assert!(player.is_seeking());
        complete_audio_seek_epoch(&player, second.serial, 8.0);
        assert!(!player.is_seeking());
        assert_eq!(player.position(), 8.0);
        assert!(!player.is_playing());
        assert!(!player.intent_playing());
        assert!(player.take_playback_success().is_none());
    }

    #[test]
    fn paused_seek_audio_only_stale_readiness_keeps_newer_override() {
        let player = audio_only_paused_seek_player();
        player.seek(5.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        let old_epoch = player.current_seek_serial();
        player.seek_immediate(12.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        let epoch = player.current_seek_serial();
        assert!(epoch > old_epoch);
        complete_audio_seek_epoch(&player, old_epoch, 5.0);
        assert!(player.is_seeking());
        assert_eq!(player.position(), 12.0);
        assert_eq!(player.engine_state_name(), "Seeking");
        complete_audio_seek_epoch(&player, epoch, 12.0);
        assert!(!player.is_seeking());
        complete_audio_seek_epoch(&player, old_epoch, 5.0);
        assert_eq!(player.position(), 12.0);
        assert!(!player.is_playing());
        assert!(!player.intent_playing());
    }

    #[test]
    fn paused_seek_readiness_keeps_playing_audio_and_paused_video_overrides() {
        let audio = audio_only_paused_seek_player();
        audio.seek(5.0, SeekPlayback::StartPlayback, super::SeekOrigin::User);
        complete_audio_seek_epoch(&audio, audio.current_seek_serial(), 5.0);
        assert!(audio.is_playing());
        assert!(
            audio.is_seeking(),
            "playing audio still waits for sample consumption"
        );

        let video = playback_start_test_player();
        video.confirm_playback_start_for_test(super::PlaybackStartOrigin::NewSource);
        video.take_playback_success();
        video.set_playing_with_origin(false, super::PlaybackStartOrigin::UserPlay);
        video.seek(5.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        video.complete_seek_for_test(5.0);
        assert!(!video.is_playing());
        assert!(
            video.is_seeking(),
            "video still waits for frame presentation"
        );
    }

    #[test]
    fn paused_seek_preserves_intent_across_position_apis_and_demux_eof() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        for playing in [false, true] {
            for route in ["absolute", "relative", "strip"] {
                let player = playback_start_test_player();
                player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
                player.take_playback_success();
                player.set_playing_with_origin(playing, PlaybackStartOrigin::UserPlay);
                player.clock.set_paused_position(10.0);
                // Demux read-ahead EOF is not the published engine EOF replay exception.
                player.clock.notify_demux_exhausted();
                match route {
                    "absolute" => player.seek(15.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
                    "relative" => assert_eq!(
                        player.seek_relative(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
                        super::RelativeSeekOutcome::Seeked,
                    ),
                    "strip" => {
                        player.seek_immediate(15.0, SeekPlayback::PreserveIntent, SeekOrigin::User)
                    }
                    _ => unreachable!(),
                }
                assert_eq!(player.intent_playing(), playing, "{playing}/{route}");
                assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 15.0);
                assert!(
                    !player
                        .engine
                        .lock()
                        .unwrap()
                        .has_awaiting_playback_start_for_test()
                );
                player.complete_seek_for_test(15.0);
                assert_eq!(player.intent_playing(), playing, "{playing}/{route}");
                assert_eq!(player.is_playing(), playing, "{playing}/{route}");
                assert!(
                    player.take_playback_success().is_none(),
                    "{playing}/{route}"
                );
                if !playing {
                    player.toggle_play();
                    assert!(player.intent_playing());
                    assert_eq!(player.position(), 15.0);
                    assert_eq!(
                        player.take_playback_success().unwrap().origin,
                        PlaybackStartOrigin::UserPlay
                    );
                }
            }
        }
    }

    #[test]
    fn paused_seek_explicit_start_overrides_pending_position_without_double_epoch() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        for eof in [false, true] {
            let player = playback_start_test_player();
            player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
            player.take_playback_success();
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            player.seek(8.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            assert_eq!(
                player
                    .user_seek_coalesce
                    .lock()
                    .unwrap()
                    .pending_target_secs,
                Some(8.0)
            );
            if eof {
                player.mark_eof_for_test(30.0);
            }
            let serial = player.current_seek_serial();
            player.seek(12.0, SeekPlayback::StartPlayback, SeekOrigin::User);
            assert_eq!(player.current_seek_serial(), serial + 1);
            assert!(player.intent_playing());
            assert!(
                player
                    .user_seek_coalesce
                    .lock()
                    .unwrap()
                    .pending_target_secs
                    .is_none()
            );
            assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 12.0);
            player.complete_seek_for_test(12.0);
            assert_eq!(
                player.take_playback_success().unwrap().origin,
                PlaybackStartOrigin::UserPlay
            );
        }
    }

    #[test]
    fn paused_seek_pending_inherits_space_intent_and_pause_cancels_pending() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        for interrupt in ["none", "play", "pause"] {
            let player = playback_start_test_player();
            player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
            player.take_playback_success();
            player.set_playing_with_origin(interrupt == "pause", PlaybackStartOrigin::UserPlay);
            player.seek(10.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            player.seek(15.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            assert_eq!(player.current_seek_serial(), 1);
            assert_eq!(
                player
                    .user_seek_coalesce
                    .lock()
                    .unwrap()
                    .pending_target_secs,
                Some(15.0)
            );
            if interrupt != "none" {
                player.toggle_play();
            }
            // A newly displayed frame makes the pending request ready, without wall-clock sleeps.
            player
                .displayed_frame_seq
                .fetch_add(1, super::Ordering::Release);
            player.maybe_issue_pending_user_seek();
            let playing = interrupt == "play";
            assert_eq!(player.intent_playing(), playing, "{interrupt}");
            assert_eq!(
                player
                    .engine
                    .lock()
                    .unwrap()
                    .has_awaiting_playback_start_for_test(),
                playing
            );
            assert_eq!(
                player.current_seek_serial(),
                if interrupt == "pause" { 1 } else { 2 }
            );
            let target = if interrupt == "pause" { 10.0 } else { 15.0 };
            assert_eq!(
                player.clock.take_seek_request().unwrap().target_secs,
                target
            );
            player.complete_seek_for_test(target);
            assert_eq!(player.is_playing(), playing, "{interrupt}");
            assert_eq!(
                player.take_playback_success().is_some(),
                playing,
                "{interrupt}"
            );
        }
    }

    #[test]
    fn marker_warmup_only_unsettled_hover_remote_and_markers_consume_slot() {
        let mut player = playback_start_test_player();
        player.thumb_worker = Some(super::thumbnail::ThumbnailWorker::idle_for_marker_test());
        *player.remote_seek_thumbnail_request.lock().unwrap() = Some(super::SeekThumbnailRequest {
            target_secs: 8.0,
            tolerance_secs: 0.5,
        });
        assert!(player.request_marker_thumbnail_warmup(10.0));
        let worker = player.thumb_worker.as_ref().unwrap();
        worker.settle_for_marker_test(8.0, 0.5, None);
        worker.settle_for_marker_test(10.0, 0.0, None);
        assert!(!player.request_marker_thumbnail_warmup(10.0));
        assert!(player.request_marker_thumbnail_warmup(11.0));
        assert_eq!(worker.pending_target_for_test(), Some(11.0));
        #[cfg(windows)]
        {
            *player.native_hover_thumbnail_request.lock().unwrap() =
                Some(super::SeekThumbnailRequest {
                    target_secs: 9.0,
                    tolerance_secs: 0.5,
                });
            worker.settle_for_marker_test(9.0, 0.5, None);
            assert!(!player.request_marker_thumbnail_warmup(10.0));
            assert!(player.request_marker_thumbnail_warmup(11.0));
            assert_eq!(worker.pending_target_for_test(), Some(11.0));
        }
        worker.settle_for_marker_test(11.0, 0.0, Some(11.04));
        assert!(!player.request_marker_thumbnail_warmup(11.0));
        assert_eq!(
            player
                .nearest_seek_thumbnail(11.0, 0.0)
                .unwrap()
                .target_secs,
            11.04
        );
    }

    #[test]
    fn near_marker_1359_eof_ignores_issued_but_keeps_pending_target() {
        let player = super::VideoPlayer::stream_ready_disconnected_for_test("near-eof.mp4".into());
        player.seek(29.6, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        player.complete_seek_for_test(29.6);
        assert_eq!(player.marker_landed_secs(), Some(29.6));
        player.mark_eof_for_test(30.0);
        assert!(player.is_at_eof());
        assert_eq!(player.marker_landed_secs(), None);
        assert_eq!(
            crate::video_bookmarks::marker_target(
                &[10.0, 29.6, 29.8],
                30.0,
                player.marker_landed_secs(),
                false
            ),
            Some(crate::video_bookmarks::MarkerTarget::Marker(1))
        );
        player
            .user_seek_coalesce
            .lock()
            .unwrap()
            .pending_target_secs = Some(10.0);
        assert_eq!(player.marker_landed_secs(), Some(10.0));
    }

    #[test]
    fn near_marker_1359_landed_reads_pending_and_rejects_superseded_serial() {
        let player = super::VideoPlayer::stream_ready_disconnected_for_test("near.mp4".into());
        assert_eq!(player.marker_landed_secs(), None);
        player.seek(10.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        assert_eq!(player.marker_landed_secs(), Some(10.0));
        player.seek(10.2, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        assert_eq!(player.marker_landed_secs(), Some(10.2));
        assert_eq!(player.user_seek_base_secs(), 10.2);
        player
            .user_seek_coalesce
            .lock()
            .unwrap()
            .pending_target_secs = None;
        player.clock.request_seek(20.0);
        assert_eq!(player.marker_landed_secs(), None);
    }

    #[test]
    fn current_marker_frame_step_published_picture_wins_before_clock_update() {
        let player = playback_start_test_player();
        player.set_last_displayed_pts_for_test(10.0);
        player.set_position_for_test(10.0);
        player.step_frame(1);
        player.set_last_displayed_pts_for_test(10.04);
        assert_eq!(player.user_seek_base_secs(), 10.0);
        assert_eq!(player.current_marker_secs(), 10.04);
        assert_eq!(player.current_marker_secs_or(9.0), 10.04);
    }

    #[test]
    fn current_marker_after_frame_step_readiness_with_and_without_audio() {
        for has_audio in [true, false] {
            let mut player =
                super::VideoPlayer::stream_ready_disconnected_for_test("marker.mp4".into());
            player.info.as_mut().unwrap().has_audio = has_audio;
            if !has_audio {
                player.audio = None;
            }
            player.set_playing_with_origin(false, super::PlaybackStartOrigin::UserPlay);
            player.set_position_for_test(10.0);
            player.set_last_displayed_pts_for_test(10.0);
            player.step_frame(1);
            // The helper manually clears the override, modelling settled presentation.
            player.complete_frame_step_for_test(10.0, 10.04);
            assert_eq!(player.engine_state_name(), "Paused");
            assert_eq!(player.current_marker_secs(), 10.04);
            assert_eq!(player.position(), 10.04);
            assert_eq!(player.user_seek_base_secs(), player.position());
            assert_eq!(
                player
                    .ab_repeat()
                    .advance(player.user_seek_base_secs(), 30.0),
                super::AbRepeatAdvance::SetA { a: 10.04 }
            );
            player.seek_relative(5.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
            assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 15.04);
        }
    }

    #[cfg(windows)]
    #[test]
    fn frame_step_cancels_dsp_acquisition_only_when_accepted() {
        for route in ["accepted", "start", "end", "waiting_for_display", "zero"] {
            let mut player =
                super::VideoPlayer::stream_ready_disconnected_for_test("frame-step-dsp.mp4".into());
            let base = match route {
                "start" => 0.0,
                "end" => 29.99,
                _ => 10.0,
            };
            player.set_position_for_test(base);
            player.set_last_displayed_pts_for_test(base);
            if route == "waiting_for_display" {
                player.step_frame(1);
                assert!(player.is_frame_step_active());
            }
            player.enable_dsp_acquisition_for_test();
            // A real handoff request, retaining an Exact target distinct from the picture.
            assert!(player.begin_dsp_acquisition(super::LocalDspPosition::Exact(20.0)));
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                super::LocalDspAcquisition::Waiting(_)
            ));
            let serial = player.current_seek_serial();
            player.step_frame(match route {
                "start" => -1,
                "zero" => 0,
                _ => 1,
            });
            assert_eq!(
                matches!(
                    &*player.dsp_handoff.lock().unwrap(),
                    super::LocalDspAcquisition::Idle
                ),
                route == "accepted",
                "{route}"
            );
            assert_eq!(
                player.current_seek_serial() > serial,
                route == "accepted",
                "{route}"
            );
            if route == "accepted" {
                assert_eq!(player.user_seek_base_secs(), base);
                player.poll_dsp_acquisition();
                assert!(!player.intent_playing());
            } else {
                assert_eq!(player.user_seek_base_secs(), 20.0);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn eof_toggle_clears_frame_step_before_dsp_acquisition() {
        let mut player =
            super::VideoPlayer::stream_ready_disconnected_for_test("marker-dsp.mp4".into());
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            super::audio::AudioDspChain {
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::new(
                    super::dsp::coordinator::DspProcessingCoordinator::default(),
                ),
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
            true,
        ));
        player.set_last_displayed_pts_for_test(10.0);
        player.set_position_for_test(10.0);
        player.step_frame(1);
        assert!(player.is_frame_step_active());
        player.mark_eof_for_test(30.0);
        player.toggle_play();
        assert!(!player.is_frame_step_active());
        assert_eq!(player.current_marker_secs(), player.user_seek_base_secs());
    }

    #[test]
    fn relative_seek_boundaries_preserve_frame_step_marker_position() {
        for (clock, displayed, delta, expected) in [
            (0.5, 0.54, -3.0, super::RelativeSeekOutcome::AtStart),
            (29.95, 29.96, 3.0, super::RelativeSeekOutcome::AtEnd),
        ] {
            let player = super::VideoPlayer::stream_ready_disconnected_for_test(
                "marker-boundary.mp4".into(),
            );
            player.set_position_for_test(clock);
            player.set_last_displayed_pts_for_test(clock);
            player.step_frame(1);
            player.set_last_displayed_pts_for_test(displayed);
            assert!(player.is_frame_step_active());
            assert_eq!(
                player.seek_relative(delta, SeekPlayback::PreserveIntent, super::SeekOrigin::User),
                expected
            );
            assert!(player.is_frame_step_active());
            assert_eq!(player.current_marker_secs(), displayed);
            assert_eq!(player.current_marker_secs_or(12.0), displayed);
        }
    }

    #[test]
    fn frame_step_marker_returns_to_transport_after_play_seek_eof_or_new_source() {
        for route in ["play", "seek", "eof", "source"] {
            let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                "marker-transition.mp4".into(),
            );
            player.set_position_for_test(10.0);
            player.set_last_displayed_pts_for_test(10.0);
            player.step_frame(1);
            player.set_last_displayed_pts_for_test(10.04);
            assert!(player.is_frame_step_active());
            match route {
                "play" => {
                    player.set_playing_with_origin(true, super::PlaybackStartOrigin::UserPlay)
                }
                "seek" => player.seek(15.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User),
                "eof" => {
                    player.set_playing_with_origin(true, super::PlaybackStartOrigin::UserPlay);
                    player.mark_eof_for_test(30.0);
                }
                "source" => {
                    player = super::VideoPlayer::stream_ready_disconnected_for_test(
                        "next-marker.mp4".into(),
                    );
                }
                _ => unreachable!(),
            }
            assert!(!player.is_frame_step_active(), "{route}");
            assert_eq!(
                player.current_marker_secs(),
                player.user_seek_base_secs(),
                "{route}"
            );
            assert_eq!(player.current_marker_secs_or(4.0), 4.0, "{route}");
        }
    }

    #[test]
    fn current_marker_outside_frame_step_preserves_seek_clock_and_click() {
        let player = playback_start_test_player();
        for position in [0.0, 7.0, 30.0] {
            player.set_position_for_test(position);
            assert_eq!(player.current_marker_secs(), player.user_seek_base_secs());
            assert_eq!(player.current_marker_secs_or(4.0), 4.0);
        }
        player.seek(8.0, SeekPlayback::PreserveIntent, super::SeekOrigin::User);
        assert_eq!(player.current_marker_secs(), player.user_seek_base_secs());
        assert_eq!(player.current_marker_secs_or(4.0), 4.0);
        let player = playback_start_test_player();
        player.set_playing_with_origin(true, super::PlaybackStartOrigin::UserPlay);
        assert_eq!(player.current_marker_secs(), player.user_seek_base_secs());
        player.mark_eof_for_test(30.0);
        assert_eq!(player.current_marker_secs(), player.user_seek_base_secs());
    }

    #[test]
    fn paused_seek_repeated_relative_uses_pending_and_unshown_issued_target() {
        use super::{PlaybackStartOrigin, RelativeSeekOutcome, SeekOrigin};
        let player = playback_start_test_player();
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        player.take_playback_success();
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        player.set_last_displayed_pts_for_test(20.0);
        player.set_position_for_test(20.0);
        for expected in [18.0, 16.0, 14.0] {
            assert_eq!(
                player.seek_relative(-2.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
                RelativeSeekOutcome::Seeked
            );
            assert_eq!(player.user_seek_base_secs(), expected);
            assert_eq!(player.configuration_seek_base_secs(), expected);
            assert!(!player.intent_playing());
        }
        player
            .displayed_frame_seq
            .fetch_add(1, super::Ordering::Release);
        player.maybe_issue_pending_user_seek();
        // Audio consumption can retire the clock override before the frame is displayed.
        player
            .clock
            .clear_seek_target_override(player.current_seek_serial());
        assert_eq!(
            player.seek_relative(-2.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
            RelativeSeekOutcome::Seeked
        );
        assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 12.0);
        assert_eq!(player.configuration_seek_base_secs(), 12.0);
        assert!(!player.intent_playing());
        player.complete_seek_for_test(12.0);
        assert!(player.take_playback_success().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn paused_seek_does_not_acquire_dsp_and_clears_frame_step() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        let mut player =
            super::VideoPlayer::stream_ready_disconnected_for_test("paused-dsp.mp4".into());
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        player.take_playback_success();
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            super::audio::AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::new(
                    super::dsp::coordinator::DspProcessingCoordinator::default(),
                ),
            },
            true,
        ));
        player.step_frame(1);
        assert!(player.is_frame_step_active());
        player
            .displayed_frame_seq
            .fetch_add(1, super::Ordering::Release);
        player.set_audio_processed_secs_for_test(0.5);
        player.seek(8.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
        assert_eq!(player.clock.audio_processed_secs(), 0.0);
        assert!(!player.clock.is_playing());
        assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 8.0);
        assert!(!player.is_frame_step_active());
        assert!(!player.intent_playing());
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Idle
        ));
        assert!(!player.audio.as_ref().unwrap().has_dsp_token());
        player.complete_seek_for_test(8.0);
        assert!(player.take_playback_success().is_none());
    }

    #[cfg(windows)]
    #[test]
    fn paused_seek_relative_dry_playback_preserves_sibling_dsp_token() {
        use super::dsp::coordinator::{DspOwner, DspProcessingCoordinator};
        use super::{PlaybackStartOrigin, RelativeSeekOutcome, SeekOrigin};
        let coordinator = std::sync::Arc::new(DspProcessingCoordinator::default());
        const SIBLING: u64 = u64::MAX;
        let request = coordinator
            .reserve(DspOwner::Local {
                pump_instance: SIBLING,
                epoch: 1,
            })
            .unwrap();
        let handoff = coordinator
            .wait_handoff(
                request,
                std::time::Instant::now() + std::time::Duration::from_secs(1),
                &std::sync::atomic::AtomicBool::new(false),
            )
            .unwrap();
        assert!(handoff.grant());
        let mut player =
            super::VideoPlayer::stream_ready_disconnected_for_test("relative-dry.mp4".into());
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        player.take_playback_success();
        player.clock.set_paused_position(5.0);
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            super::audio::AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::clone(&coordinator),
            },
            true,
        ));
        player.audio.as_ref().unwrap().note_dsp_activation_handled();
        assert_eq!(
            player.seek_relative(3.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
            RelativeSeekOutcome::Seeked
        );
        assert!(player.intent_playing());
        assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 8.0);
        assert_eq!(
            player.audio.as_ref().unwrap().handoff_attempts_for_test(),
            0
        );
        assert!(player.dsp_requested_position().is_none());
        assert!(coordinator.local_has_token(SIBLING));
        player.complete_seek_for_test(8.0);
        assert!(player.is_playing());
        drop(player);
        assert!(coordinator.local_has_token(SIBLING));
    }

    #[cfg(windows)]
    #[test]
    fn paused_seek_space_moves_pending_target_to_dsp_owner_and_relative_advances_it() {
        use super::{LocalDspAcquisition, LocalDspPosition, PlaybackStartOrigin, SeekOrigin};
        for metadata in [false, true] {
            let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                "paused-dsp-space.mp4".into(),
            );
            player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
            player.take_playback_success();
            player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
            player.set_last_displayed_pts_for_test(1.0);
            player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
                super::audio::AudioDspChain {
                    effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    user: None,
                    effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                    coordinator: std::sync::Arc::new(
                        super::dsp::coordinator::DspProcessingCoordinator::default(),
                    ),
                },
                true,
            ));
            let info = if metadata { None } else { player.info.take() };
            player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            player.seek(8.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            assert_eq!(
                player
                    .user_seek_coalesce
                    .lock()
                    .unwrap()
                    .pending_target_secs,
                Some(8.0)
            );
            player.toggle_play();
            assert!(
                player
                    .user_seek_coalesce
                    .lock()
                    .unwrap()
                    .pending_target_secs
                    .is_none()
            );
            assert!(matches!(
                player.dsp_requested_position(),
                Some(LocalDspPosition::Exact(8.0))
            ));
            let attempts = player.audio.as_ref().unwrap().handoff_attempts_for_test();
            let request = match &*player.dsp_handoff.lock().unwrap() {
                LocalDspAcquisition::Waiting(pending) => Some(pending.handoff.request),
                _ => None,
            };
            player.seek_relative(2.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
            assert_eq!(
                player.audio.as_ref().unwrap().handoff_attempts_for_test(),
                attempts
            );
            let updated_request = match &*player.dsp_handoff.lock().unwrap() {
                LocalDspAcquisition::Waiting(pending) => Some(pending.handoff.request),
                _ => None,
            };
            assert_eq!(updated_request, request);
            assert!(matches!(
                player.dsp_requested_position(),
                Some(LocalDspPosition::Exact(10.0))
            ));
            assert_eq!(player.user_seek_base_secs(), 10.0);
            if !metadata {
                assert!(matches!(
                    &*player.dsp_handoff.lock().unwrap(),
                    LocalDspAcquisition::AwaitingMetadata(_)
                ));
                player.info = info;
                player.start_dsp_acquisition_after_metadata();
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while !matches!(
                &*player.dsp_handoff.lock().unwrap(),
                LocalDspAcquisition::Idle
            ) && std::time::Instant::now() < deadline
            {
                player.poll_dsp_acquisition();
                std::thread::yield_now();
            }
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                LocalDspAcquisition::Idle
            ));
            assert!(player.audio.as_ref().unwrap().has_dsp_token());
            assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 10.0);
            assert!(player.intent_playing());
            player.complete_seek_for_test(10.0);
            assert_eq!(
                player.take_playback_success().unwrap().origin,
                PlaybackStartOrigin::UserPlay
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn paused_seek_user_pause_during_dsp_keeps_latest_target_without_play_reservation() {
        use super::{PlaybackStartOrigin, SeekOrigin};
        for metadata in [false, true] {
            for route in ["space", "pause"] {
                let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                    "cancel-paused-dsp.mp4".into(),
                );
                player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
                player.take_playback_success();
                player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
                player.audio =
                    Some(player.audio.take().unwrap().with_dsp_chain_for_test(
                        super::audio::AudioDspChain {
                            effects_bypass: std::sync::Arc::new(
                                std::sync::atomic::AtomicBool::new(false),
                            ),
                            user: None,
                            effetune: std::sync::Arc::new(
                                crate::effetune::EffetuneAudioSlot::default(),
                            ),
                            coordinator: std::sync::Arc::new(
                                super::dsp::coordinator::DspProcessingCoordinator::default(),
                            ),
                        },
                        true,
                    ));
                if !metadata {
                    player.info = None;
                }
                player.seek(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
                player.seek(8.0, SeekPlayback::PreserveIntent, SeekOrigin::User);
                player.toggle_play();
                assert!(matches!(
                    player.dsp_requested_position(),
                    Some(super::LocalDspPosition::Exact(8.0))
                ));
                let serial = player.current_seek_serial();
                match route {
                    "space" => player.toggle_play(),
                    "pause" => player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay),
                    _ => unreachable!(),
                }
                assert_eq!(
                    player.current_seek_serial(),
                    serial + 1,
                    "{metadata}/{route}"
                );
                assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 8.0);
                assert_eq!(player.user_seek_base_secs(), 8.0);
                assert_eq!(player.position(), 8.0);
                assert!(!player.intent_playing());
                assert!(
                    !player
                        .engine
                        .lock()
                        .unwrap()
                        .has_awaiting_playback_start_for_test()
                );
                player.poll_dsp_acquisition();
                assert!(player.dsp_requested_position().is_none());
                assert_eq!(player.current_seek_serial(), serial + 1);
                player.complete_seek_for_test(8.0);
                assert!(!player.is_playing());
                assert!(player.take_playback_success().is_none());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn paused_seek_user_pause_before_metadata_keeps_deferred_saved_resume() {
        use super::{LocalDspAcquisition, LocalDspPosition, PlaybackStartOrigin};
        use crate::settings::VideoResumePosition::Media;
        for route in ["toggle", "explicit"] {
            let (mut player, tx, info) = loading_resume_player(Media(12.0), false);
            player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
                super::audio::AudioDspChain {
                    effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    user: None,
                    effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                    coordinator: std::sync::Arc::new(
                        super::dsp::coordinator::DspProcessingCoordinator::default(),
                    ),
                },
                true,
            ));
            player.toggle_play();
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                LocalDspAcquisition::AwaitingMetadata(LocalDspPosition::CurrentAfterMetadata)
            ));
            match route {
                "toggle" => player.toggle_play(),
                "explicit" => player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay),
                _ => unreachable!(),
            }
            assert_eq!(player.current_seek_serial(), 0);
            assert!(player.clock.take_seek_request().is_none());
            assert!(!player.intent_playing());
            assert!(
                !player
                    .engine
                    .lock()
                    .unwrap()
                    .has_awaiting_playback_start_for_test()
            );
            tx.send(Ok(info)).unwrap();
            player.tick(&egui::Context::default());
            assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 12.0);
            assert!(!player.intent_playing());
            assert_eq!(player.position(), 12.0);
            assert_eq!(player.current_seek_serial(), 1);
            assert!(player.pending_resume_secs.is_none());
            assert!(
                !player
                    .engine
                    .lock()
                    .unwrap()
                    .has_awaiting_playback_start_for_test()
            );
        }
    }

    #[test]
    fn paused_seek_relative_eof_boundary_uses_clock_after_last_display() {
        use super::{PlaybackStartOrigin, RelativeSeekOutcome, SeekOrigin};
        let player =
            super::VideoPlayer::stream_ready_disconnected_for_test("eof-seek-base.mp4".into());
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        player.set_last_displayed_pts_for_test(20.0);
        player.mark_eof_for_test(30.0);
        assert_eq!(
            player.seek_relative(5.0, SeekPlayback::PreserveIntent, SeekOrigin::User),
            RelativeSeekOutcome::AtEnd
        );
        assert_eq!(player.current_seek_serial(), 0);
        assert!(player.is_at_eof());
    }

    #[test]
    fn step_resume_play_requested_fields_include_paused_picture_and_audio_null() {
        let player =
            super::VideoPlayer::disconnected_for_test(std::path::PathBuf::from("step.mp4"), 10.0);
        player.set_last_displayed_pts_for_test(9.75);
        let fields: std::collections::HashMap<_, _> =
            player.play_requested_perf_fields().into_iter().collect();
        assert_eq!(fields["last_displayed_pts"], serde_json::json!(9.75));
        assert_eq!(fields["frame_step_active"], serde_json::json!(false));
        assert!(fields["audio_audible_pts"].is_null());
        assert!(fields.contains_key("video_rx_len"));
        assert!(fields.contains_key("engine_state"));
    }

    fn playback_start_test_player() -> super::VideoPlayer {
        use crate::effetune::gui_gate::{AutoSuppression, GuiGate};
        let player = super::VideoPlayer::disconnected_for_test("logical-start.mp4".into(), 0.0);
        let gate = GuiGate::create_for_test();
        gate.set_auto_factor(AutoSuppression::SettingOff, false);
        gate.set_auto_factor(AutoSuppression::RootHidden, false);
        player.set_auto_presentation_reader(gate.auto_reader());
        player
    }

    #[test]
    fn playback_start_player_user_pause_invalidates_drained_fact_and_next_play_is_new() {
        use super::PlaybackStartOrigin;
        let player = playback_start_test_player();
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        let first = player.take_playback_success().unwrap();
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        assert!(!player.playback_success_is_current(first.id));
        player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
        let next = player.take_playback_success().unwrap();
        assert_eq!(next.origin, PlaybackStartOrigin::UserPlay);
        assert_ne!(next.id, first.id);
    }

    #[test]
    fn playback_start_player_toggle_is_user_request_internal_resume_is_not() {
        use super::{InternalContinuation, PlaybackStartOrigin};
        let player = playback_start_test_player();
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        let first = player.take_playback_success().unwrap();
        player.set_playing_internal(false, InternalContinuation::Normalize);
        player.set_playing_internal(true, InternalContinuation::Normalize);
        assert!(player.take_playback_success().is_none());
        assert!(player.playback_success_is_current(first.id));
        player.toggle_play();
        assert!(!player.playback_success_is_current(first.id));
        player.toggle_play();
        let next = player.take_playback_success().unwrap();
        assert_eq!(next.origin, PlaybackStartOrigin::UserPlay);
        assert_ne!(next.id, first.id);
    }

    #[test]
    fn playback_start_player_viewer_move_before_and_after_success_follows_binding() {
        use super::PlaybackStartOrigin;
        let player = playback_start_test_player();
        player.bind_playback_viewer_context(1);
        player.bind_playback_viewer_context(2);
        player.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        assert_eq!(
            player.take_playback_success().unwrap().viewer_context,
            Some(2)
        );
        player.set_playing_with_origin(false, PlaybackStartOrigin::UserPlay);
        player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
        player.bind_playback_viewer_context(3);
        assert!(player.take_playback_success().is_none());
        player.set_playing_internal(false, super::InternalContinuation::Normalize);
        player.set_playing_internal(true, super::InternalContinuation::Normalize);
        assert!(player.take_playback_success().is_none());
    }

    #[test]
    fn playback_start_player_shutdown_discards_unconsumed_success_without_touching_sibling() {
        use super::PlaybackStartOrigin;
        let mut first = playback_start_test_player();
        let second = playback_start_test_player();
        first.confirm_playback_start_for_test(PlaybackStartOrigin::NewSource);
        second.confirm_playback_start_for_test(PlaybackStartOrigin::ContinuousAdvance);
        first.shutdown();
        assert!(first.take_playback_success().is_none());
        assert_eq!(
            second.take_playback_success().unwrap().origin,
            PlaybackStartOrigin::ContinuousAdvance
        );
    }

    #[cfg(windows)]
    fn real_audio_tail_player(name: &str, sample_rate: u32) -> super::VideoPlayer {
        use super::engine::state::DecoderEvent;
        use std::sync::Arc;
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/audio-tail")
            .join(name);
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.cancel = Arc::new(AtomicBool::new(false));
        player.engine.lock().unwrap().begin_loading();
        player.decode = super::decoder::spawn(
            path,
            Arc::clone(&player.clock),
            Arc::clone(&player.cancel),
            sample_rate,
            false,
            crate::settings::VideoDeinterlaceMode::Off,
            None,
            Arc::clone(&player.engine_state_atomic),
            player.engine_event_tx.clone(),
            Arc::clone(&player.decoder_dropped_full_count),
            Arc::clone(&player.dynamic),
        );
        // A real decoder uses the same presentation ownership as a normal open,
        // whether the fixture consumes frames in tick or a simulated presenter.
        player.video_output = super::VideoOutputState::Presentation;
        let info = player
            .decode
            .info_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("fixture metadata")
            .expect("fixture opens");
        assert!(info.has_audio);
        assert!((info.duration_secs - 2.0).abs() < 0.001);
        player.audio_track_selection = Some(
            player
                .decode
                .audio_track_selection_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("opened fixture audio track"),
        );
        player
            .engine
            .lock()
            .unwrap()
            .handle_decoder_event(DecoderEvent::InfoReceived {
                epoch: 0,
                duration_secs: info.duration_secs,
                has_audio: info.has_audio,
                has_video: info.has_video,
            });
        player.info_event_emitted = true;
        if !info.has_video {
            player.native_output = None;
        }
        player.info = Some(info);
        // The real pump is the sole consumer of decoder audio. The callback below consumes
        // only its processed output; it never injects audio or completes a seek/EOS itself.
        player.audio = Some(super::audio::AudioOutput::pumping_without_device_for_test(
            sample_rate,
            player.decode.audio_rx.clone(),
            Arc::clone(&player.clock),
            player.engine_event_tx.clone(),
            Arc::clone(&player.engine_state_atomic),
        ));
        player.set_loop_enabled(true); // Full loop's production default target is 0.0.
        player.set_playing(true);
        player
    }

    #[cfg(windows)]
    fn assert_one_fixture_burst(samples: &[f32], rate: u32, name: &str, serial: u64) {
        let frames = samples.len() / 2;
        let expected_frames = rate as usize * 2;
        assert!(
            frames.abs_diff(expected_frames) <= 1,
            "{name} rate={rate} serial={serial}: consumed {frames}, expected {expected_frames}"
        );
        let signal_frames: Vec<_> = samples
            .chunks_exact(2)
            .enumerate()
            .filter_map(|(frame, pair)| pair.iter().any(|v| v.abs() > 0.01).then_some(frame))
            .collect();
        assert!(
            !signal_frames.is_empty(),
            "{name} rate={rate} serial={serial}: missing burst"
        );
        // Zero crossings inside the 1kHz tone are not separate bursts. A silent gap of 2ms
        // is, including an old limiter tail replayed at the beginning of the next epoch.
        let bursts = 1 + signal_frames
            .windows(2)
            .filter(|pair| pair[1] - pair[0] > rate as usize / 500)
            .count();
        assert_eq!(
            bursts, 1,
            "{name} rate={rate} serial={serial}: duplicated burst"
        );
        let (start, end) = if name.starts_with("mid4ms") {
            (1.0, 1.004)
        } else if name.starts_with("tail4ms") {
            (1.996, 2.0)
        } else {
            (1.990, 2.0)
        };
        let first = signal_frames[0] as f64 / rate as f64;
        let last = (*signal_frames.last().unwrap() + 1) as f64 / rate as f64;
        // Allow the resampler's finite filter support and integer sample rounding at 44.1kHz.
        assert!(
            (first - start).abs() < 0.001,
            "{name} rate={rate} serial={serial}: burst starts at {first}, expected {start}"
        );
        assert!(
            (last - end).abs() < 0.001,
            "{name} rate={rate} serial={serial}: burst ends at {last}, expected {end}"
        );
        assert!(
            samples[..rate as usize / 4 * 2]
                .iter()
                .all(|v| v.abs() < 1e-4),
            "{name} rate={rate} serial={serial}: new epoch has stale tail in its silent head"
        );
    }

    #[cfg(windows)]
    fn assert_one_device_burst(samples: &[f32], rate: u32, name: &str, serial: u64) {
        // Preserve every callback sample, including its underrun silence. Joining only
        // consumed PCM could hide a tail split into two separately audible clicks.
        let signal_frames: Vec<_> = samples
            .chunks_exact(2)
            .enumerate()
            .filter_map(|(frame, pair)| pair.iter().any(|v| v.abs() > 0.01).then_some(frame))
            .collect();
        assert!(
            !signal_frames.is_empty(),
            "{name} rate={rate} serial={serial}: device callback lost the burst"
        );
        let bursts = 1 + signal_frames
            .windows(2)
            .filter(|pair| pair[1] - pair[0] > rate as usize / 500)
            .count();
        assert_eq!(
            bursts, 1,
            "{name} rate={rate} serial={serial}: callback output split/duplicated the burst"
        );
        let span = (*signal_frames.last().unwrap() + 1 - signal_frames[0]) as f64 / rate as f64;
        let expected_span = if name.starts_with("tail10ms") {
            0.010
        } else {
            0.004
        };
        assert!(
            (span - expected_span).abs() < 0.001,
            "{name} rate={rate} serial={serial}: callback burst spans {span}s, expected {expected_span}s with at most 1ms resampler support"
        );
    }

    #[cfg(windows)]
    fn capture_real_eof_full_loops(name: &str, rate: u32) {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};

        let mut player = real_audio_tail_player(name, rate);
        let ctx = egui::Context::default();
        let mut presenter_frames = std::collections::VecDeque::new();
        let mut presenter_last_seen_serial = player.current_seek_serial();
        let mut presenter_waiting_for_first = true;
        let callback_frames = rate as usize / 200;
        let callback_period = Duration::from_secs_f64(callback_frames as f64 / rate as f64);
        let max_callback_frames = rate as usize / 10;
        let mut callback_samples = Vec::with_capacity(max_callback_frames * 2);
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut last_callback_at = Instant::now();
        let mut fractional_frame_nanos = 0_u128;
        let mut serial = 0;
        let mut samples = Vec::new();
        let mut device_samples = Vec::new();
        let mut completed_epochs = Vec::new();
        let mut last_callback_pts = 0.0;
        while serial < 3 && Instant::now() < deadline {
            // The real device keeps consuming while the UI is descheduled. Account for
            // all elapsed device time before tick can decide EOF, retaining fractional
            // frames (notably at 44.1kHz). Bound each request to 100ms and consume any
            // longer elapsed interval in chunks without dropping its frame credit.
            let callback_at = Instant::now();
            let frame_nanos = callback_at.duration_since(last_callback_at).as_nanos()
                * u128::from(rate)
                + fractional_frame_nanos;
            let mut due_frames = usize::try_from(frame_nanos / 1_000_000_000).unwrap();
            fractional_frame_nanos = frame_nanos % 1_000_000_000;
            last_callback_at = callback_at;
            while due_frames > 0 {
                let requested = due_frames.min(max_callback_frames);
                callback_samples.resize(requested * 2, 0.0);
                let (consumed, audible_end) = player
                    .audio
                    .as_ref()
                    .unwrap()
                    .fill_samples_without_device_for_test(
                        &mut callback_samples,
                        &player.clock,
                        &player.engine_state_atomic,
                    );
                device_samples.extend_from_slice(&callback_samples);
                if consumed > 0 {
                    let end = audible_end.expect("real callback consumption publishes audible PTS");
                    let start = end - consumed as f64 / rate as f64;
                    assert!(
                        (start - last_callback_pts).abs() < 0.002,
                        "{name} rate={rate} serial={serial}: callback timeline gap/overlap: start={start} previous_end={last_callback_pts}"
                    );
                    if serial > 0 && samples.len() < rate as usize / 4 * 2 {
                        let head_remaining = rate as usize / 4 * 2 - samples.len();
                        let head = &callback_samples[..(consumed * 2).min(head_remaining)];
                        let first_nonsilent = head.iter().position(|v| v.abs() >= 1e-4);
                        let first_pcm_frame =
                            first_nonsilent.map(|index| (samples.len() + index) / 2);
                        let first_device_frame = first_nonsilent.map(|index| {
                            (device_samples.len() - callback_samples.len() + index) / 2
                        });
                        let peak = head.iter().fold(0.0_f32, |peak, v| peak.max(v.abs()));
                        assert!(
                            first_nonsilent.is_none(),
                            "{name} rate={rate} serial={serial}: post-loop callback emitted stale tail in the silent head; first_pcm_frame={first_pcm_frame:?} first_device_frame={first_device_frame:?} peak={peak}"
                        );
                    }
                    last_callback_pts = end;
                    samples.extend_from_slice(&callback_samples[..consumed * 2]);
                }
                due_frames -= requested;
            }
            if player.native_output.is_some() {
                // Substitute only the display/device side of native presentation. Real decoded
                // frames retain their serial, pacing and FirstFrameReady engine event, without
                // creating an HWND, D3D device, CPAL device, or interacting with the desktop.
                let snapshot = player.clock.frame_selection_snapshot();
                let clock_serial = snapshot.serial;
                if clock_serial != presenter_last_seen_serial {
                    super::native_drain_unpresented_queue(&mut presenter_frames);
                    presenter_last_seen_serial = clock_serial;
                    presenter_waiting_for_first = true;
                }
                while presenter_frames.len() < super::MAX_NATIVE_SOURCE_QUEUE {
                    let Ok(frame) = player.decode.video_rx.try_recv() else {
                        break;
                    };
                    if frame.seek_serial < clock_serial {
                        super::native_reset_unpresented_frame(frame);
                        continue;
                    }
                    presenter_frames.push_back(frame);
                }
                let candidates: Vec<_> = presenter_frames
                    .iter()
                    .map(|frame| super::frame_selection::FrameCandidate {
                        pts_secs: frame.pts_secs,
                        seek_serial: frame.seek_serial,
                    })
                    .collect();
                let selection = super::frame_selection::select_frame_for_present(
                    &candidates,
                    player.clock.now_secs(),
                    clock_serial,
                    presenter_last_seen_serial,
                    presenter_waiting_for_first,
                    snapshot.is_seeking,
                    super::clock::DISPLAY_LEAD_TOLERANCE_SECS,
                    snapshot.loop_picture_end,
                );
                for action in selection.actions {
                    let frame = presenter_frames.pop_front().unwrap();
                    match action {
                        super::frame_selection::PopAction::DiscardStale
                        | super::frame_selection::PopAction::LateDrop => {
                            super::native_reset_unpresented_frame(frame);
                        }
                        super::frame_selection::PopAction::Display => {
                            if presenter_waiting_for_first {
                                // The real presenter retains this notification when the
                                // bounded event queue is full. Service its real consumer
                                // here until delivery, rather than assuming the simulated
                                // presenter and UI were scheduled concurrently.
                                assert!(
                                    loop {
                                        if super::try_send_native_first_frame_ready(
                                            &player.engine_event_tx,
                                            frame.seek_serial,
                                            frame.pts_secs,
                                        ) {
                                            break true;
                                        }
                                        if Instant::now() >= deadline {
                                            break false;
                                        }
                                        player.drain_engine_events();
                                    },
                                    "{name} rate={rate}: first-frame notification did not reach the engine"
                                );
                                presenter_waiting_for_first = false;
                            }
                            player
                                .last_displayed_pts_bits
                                .store(frame.pts_secs.to_bits(), Ordering::Release);
                            player.displayed_frame_seq.fetch_add(1, Ordering::Release);
                        }
                    }
                }
            }
            if player.native_output.is_some() {
                // The simulated presenter shares production's decode/output EOS
                // boundary, as well as its frame selection and readiness path.
                super::complete_video_output_tail(
                    &player.clock,
                    &player.decode.video_rx,
                    presenter_frames.len(),
                    false,
                );
            }
            // Only production tick creates each Full-loop seek serial. Device time
            // has already advanced, as it would on the independent cpal callback thread.
            player.tick(&ctx);
            assert!(
                player.error.is_none(),
                "{name} rate={rate}: {:?}",
                player.error
            );
            let current_serial = player.current_seek_serial();
            if current_serial != serial {
                assert_eq!(current_serial, serial + 1, "one seek per EOF Full-loop");
                assert_one_device_burst(&device_samples, rate, name, serial);
                completed_epochs.push(std::mem::take(&mut samples));
                device_samples.clear();
                last_callback_pts = 0.0;
                serial = current_serial;
                if serial == 3 {
                    break;
                }
            }
            std::thread::sleep(
                (callback_at + callback_period).saturating_duration_since(Instant::now()),
            );
        }
        assert_eq!(
            serial,
            3,
            "{name} rate={rate}: actual EOF Full-loop did not complete three epochs; state={} seeking={} demux_eof={} tail_complete={} processed={} raw={} audio_rx={}",
            player.engine_state_atomic.load(Ordering::Acquire),
            player.clock.is_seeking(),
            player.clock.is_demux_exhausted(),
            player.clock.audio_tail_complete(),
            player.clock.audio_processed_secs(),
            player.clock.audio_raw_pending_secs(),
            player.audio_rx_len()
        );
        // Check exact logical lengths after capturing the loop path, so a fresh-stream
        // resampler tail loss cannot mask stale audio emitted on a later real Flush.
        for (serial, samples) in completed_epochs.iter().enumerate() {
            assert_one_fixture_burst(samples, rate, name, serial as u64);
        }
    }

    #[cfg(windows)]
    #[test]
    fn real_decoder_eof_partial_tail_drains_during_quiet_before_loop_seek() {
        use std::time::{Duration, Instant};

        const RATE: u32 = 48_000;
        const FRAMES: usize = 96_000;
        const TAIL: usize = 480; // The final 10ms must still be queued at the first tick.
        let mut player = real_audio_tail_player("tail10ms.wav", RATE);
        let serial = player.current_seek_serial();
        let mut samples = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        // Advance only the device/engine consumers during preparation. In particular,
        // no EOF tick may begin the quiet interval before the controlled partial tail.
        while samples.len() / 2 < FRAMES - TAIL && Instant::now() < deadline {
            player.drain_engine_events();
            let frames = (FRAMES - TAIL - samples.len() / 2).min(4_800);
            let mut output = vec![0.0; frames * 2];
            let (consumed, _) = player
                .audio
                .as_ref()
                .unwrap()
                .fill_samples_without_device_for_test(
                    &mut output,
                    &player.clock,
                    &player.engine_state_atomic,
                );
            samples.extend_from_slice(&output[..consumed * 2]);
            if consumed == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(samples.len() / 2, FRAMES - TAIL);
        while !player.clock.audio_tail_complete() && Instant::now() < deadline {
            player.drain_engine_events();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            player.clock.audio_tail_complete(),
            "real pump completed EOS"
        );
        player.drain_engine_events();
        assert!(player.clock.is_demux_exhausted());
        let processed = player.clock.audio_processed_secs();
        assert!(processed > 0.0 && processed < 0.020, "{processed}");
        assert!((processed - 0.010).abs() < 1.0 / f64::from(RATE));
        assert!(player.eof_loop_quiet_since.is_none());

        let ctx = egui::Context::default();
        player.tick(&ctx);
        assert!(
            player.eof_loop_quiet_since.is_some(),
            "quiet interval started"
        );
        assert_eq!(player.current_seek_serial(), serial, "no early loop seek");
        let mut output = vec![0.0; TAIL * 2];
        let (consumed, _) = player
            .audio
            .as_ref()
            .unwrap()
            .fill_samples_without_device_for_test(
                &mut output,
                &player.clock,
                &player.engine_state_atomic,
            );
        assert_eq!(
            consumed, TAIL,
            "device plays the remaining tail during quiet"
        );
        samples.extend_from_slice(&output);
        assert_eq!(player.clock.audio_processed_secs(), 0.0);
        player.backdate_eof_quiet_for_test(Duration::from_millis(49));
        player.tick(&ctx);
        assert_eq!(player.current_seek_serial(), serial + 1, "one loop seek");
        assert_eq!(samples.len() / 2, FRAMES, "no PCM frame lost at EOF");
        assert_one_fixture_burst(&samples, RATE, "tail10ms.wav", serial);
        assert!(player.error.is_none(), "{:?}", player.error);
    }

    #[cfg(windows)]
    #[test]
    fn real_decoder_eof_full_loop_preserves_single_tail_burst_per_epoch() {
        // These fixtures reproduce the hardware dry-loop report: no-loop is one click,
        // Full-loop produced two for tail4ms/tail10ms, while mid4ms remained one.
        // WAV exercises audio-only tick, MKV exercises native EOF tick; 44.1kHz additionally
        // traverses the real FFmpeg resampler, including its Flush between loop epochs.
        for rate in [48_000, 44_100] {
            for name in [
                "tail4ms.wav",
                "tail10ms.wav",
                "mid4ms.wav",
                "tail4ms.mkv",
                "tail10ms.mkv",
                "mid4ms.mkv",
            ] {
                capture_real_eof_full_loops(name, rate);
            }
        }
    }

    // Deterministic six-second stream: the decoder has read ahead while output
    // remains at 2.9/3.8 seconds. No native HWND or audio device is created.
    fn short_stream_before_end(position: f64, audio_only: bool) -> super::VideoPlayer {
        use super::engine::state::{AudioEvent, DecoderEvent};
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("short-eof.mkv"),
        );
        let info = player.info.as_mut().unwrap();
        info.duration_secs = 6.0;
        info.has_video = !audio_only;
        #[cfg(windows)]
        if audio_only {
            player.native_output = None;
        }
        {
            let mut actor = player.engine.lock().unwrap();
            actor.begin_loading();
            actor.handle_decoder_event(DecoderEvent::InfoReceived {
                epoch: 0,
                duration_secs: 6.0,
                has_audio: true,
                has_video: !audio_only,
            });
            actor.handle_audio_event(AudioEvent::BufferReady {
                epoch: 0,
                pts: position,
                wall_now: std::time::Instant::now(),
            });
            if !audio_only {
                actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
                    epoch: 0,
                    pts: position,
                });
            }
            actor.apply_command(super::engine::actor::TransportCommand::Play);
        }
        player.clock.set_audio_pts_jump(position);
        player.clock.notify_demux_exhausted();
        player
    }

    fn assert_resume_without_seek(player: &super::VideoPlayer, paused_position: f64) {
        assert!(!player.is_at_eof());
        assert!(player.is_playing());
        assert!(player.clock.is_demux_exhausted());
        assert_eq!(player.current_seek_serial(), 0);
        assert!(player.clock.take_seek_request().is_none());
        assert!((player.position() - paused_position).abs() < 0.1);
    }

    #[test]
    fn toggle_play_after_demux_exhausted_resumes_before_end_without_seek() {
        for audio_only in [false, true] {
            for position in [2.4, 2.9, 3.8] {
                let player = short_stream_before_end(position, audio_only);
                player.toggle_play();
                assert!(!player.is_playing());
                assert!(!player.is_at_eof());
                let paused = player.position();
                player.toggle_play();
                assert_resume_without_seek(&player, paused);
            }
        }
    }

    #[test]
    fn set_playing_after_demux_exhausted_resumes_before_end_without_seek() {
        for audio_only in [false, true] {
            for position in [2.9, 3.8] {
                let player = short_stream_before_end(position, audio_only);
                player.set_playing(false);
                let paused = player.position();
                player.set_playing(true);
                assert_resume_without_seek(&player, paused);
                player.set_playing(true); // Idempotent while output still drains.
                assert_resume_without_seek(&player, paused);
            }
        }
    }

    #[test]
    fn play_after_true_eof_replays_once_through_both_player_commands() {
        for audio_only in [false, true] {
            for toggle in [false, true] {
                let player = short_stream_before_end(3.8, audio_only);
                player.mark_eof_for_test(6.0);
                assert!(player.is_at_eof());
                assert!(!player.is_playing());
                assert!(player.intent_playing(), "EOF retains autoplay intent");
                assert!((player.position() - 6.0).abs() < 1e-9);
                if toggle {
                    player.toggle_play();
                } else {
                    player.set_playing(true);
                }
                assert!(!player.is_at_eof());
                assert_eq!(player.current_seek_serial(), 1);
                assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 0.0);
                assert!(!player.clock.is_demux_exhausted());
                assert!(player.intent_playing());
                assert_eq!(
                    player.engine_state_code(),
                    super::engine::actor::state_code::SEEKING
                );
                assert_eq!(player.position(), 0.0);
            }
        }
    }

    #[test]
    fn play_after_true_eof_does_not_depend_on_demux_flag() {
        for toggle in [false, true] {
            let player = short_stream_before_end(3.8, false);
            player.clock.clear_demux_exhausted();
            player.mark_eof_for_test(6.0);
            assert!(player.is_at_eof());
            if toggle {
                player.toggle_play();
            } else {
                player.set_playing(true);
            }
            assert_eq!(player.current_seek_serial(), 1);
            assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 0.0);
            assert!(player.intent_playing());
        }
    }

    #[test]
    fn real_short_stream_demux_exhausted_pause_resume_keeps_output_position() {
        let player = selection_player_with_demux_at_eof();
        for position in [2.9, 3.8] {
            player.clock.set_audio_pts_jump(position);
            player.toggle_play();
            let paused = player.position();
            player.toggle_play();
            assert_resume_without_seek(&player, paused);
            player.set_playing(false);
            let paused = player.position();
            player.set_playing(true);
            assert_resume_without_seek(&player, paused);
        }
    }

    #[cfg(windows)]
    #[test]
    fn set_playing_dsp_after_demux_exhausted_acquires_at_paused_position() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::DspProcessingCoordinator;
        let mut player = short_stream_before_end(3.8, false);
        player.set_playing(false);
        let paused = player.position();
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::new(DspProcessingCoordinator::default()),
            },
            true,
        ));
        player.set_playing(true);
        let acquisition = player.dsp_handoff.lock().unwrap();
        let super::LocalDspAcquisition::Waiting(pending) = &*acquisition else {
            panic!("expected DSP acquisition");
        };
        assert!((pending.requested_position.resolve(0.0) - paused).abs() < 1e-9);
        assert!((player.position() - paused).abs() < 1e-9);
        assert_eq!(player.current_seek_serial(), 0);
    }

    #[test]
    fn deinterlace_player_mode_is_transient_and_manual_is_derived() {
        use crate::settings::VideoDeinterlaceMode::{Auto, Off, On};
        let player = selection_player(false);
        let next_player = selection_player(false);
        assert_eq!(player.deinterlace_mode(), Auto);
        assert!(!player.deinterlace_manual());
        assert!(player.set_deinterlace_mode(On));
        assert_eq!(player.deinterlace_mode(), On);
        assert!(player.deinterlace_manual());
        let serial = player.current_seek_serial();
        assert!(!player.set_deinterlace_mode(On));
        assert_eq!(player.current_seek_serial(), serial);
        assert!(player.set_deinterlace_mode(Off));
        assert!(player.deinterlace_manual());
        assert!(player.set_deinterlace_mode(Auto));
        assert!(!player.deinterlace_manual());
        assert_eq!(next_player.deinterlace_mode(), Auto);
        assert!(!next_player.deinterlace_manual());
        for mode in [Auto, On, Off] {
            let control = super::DeinterlaceControl::new(mode);
            assert_eq!(control.mode(), mode);
            assert_eq!(control.opened, mode);
        }
    }

    #[test]
    fn deinterlace_switch_preserves_paused_position_and_frame_step_display() {
        use crate::settings::VideoDeinterlaceMode::On;
        let player = selection_player(false);
        player.set_last_displayed_pts_for_test(5.0);
        assert!(player.set_deinterlace_mode(On));
        assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 5.0);
        assert!(!player.intent_playing());
        let player = selection_player(false);
        player.set_last_displayed_pts_for_test(7.0);
        player.step_frame(1);
        player.set_last_displayed_pts_for_test(7.2);
        assert!(player.set_deinterlace_mode(On));
        assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 7.2);
        assert!(!player.intent_playing());
    }

    #[test]
    fn deinterlace_switch_preserves_pending_seek_and_play_intent_while_seeking() {
        use crate::settings::VideoDeinterlaceMode::On;
        for pending in [None, Some(10.0)] {
            let player = selection_player(true);
            player.set_last_displayed_pts_for_test(5.0);
            player.seek_with_play_state(8.0, true, super::SeekOrigin::User);
            assert!(player.intent_playing());
            assert!(!player.is_playing());
            player
                .user_seek_coalesce
                .lock()
                .unwrap()
                .pending_target_secs = pending;
            assert!(player.set_deinterlace_mode(On));
            assert_eq!(
                player.clock.take_seek_request().unwrap().target_secs,
                pending.unwrap_or(8.0)
            );
            assert!(player.intent_playing());
        }
    }

    #[test]
    fn deinterlace_switch_at_eof_only_updates_mode_then_replay_starts_at_zero() {
        use crate::settings::VideoDeinterlaceMode::On;
        let player = selection_player(false);
        player.mark_eof_for_test(30.0);
        let serial = player.current_seek_serial();
        assert!(player.set_deinterlace_mode(On));
        assert_eq!(player.current_seek_serial(), serial);
        assert!(player.clock.take_seek_request().is_none());
        assert!(player.is_at_eof());
        assert_eq!(player.deinterlace_mode(), On);
        assert!(player.deinterlace_manual());
        player.set_playing(true);
        assert_eq!(player.clock.take_seek_request().unwrap().target_secs, 0.0);
    }

    fn selection_player(playing: bool) -> super::VideoPlayer {
        use super::engine::state::{AudioEvent, DecoderEvent};
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("selection-test.mkv"),
        );
        let info = player.info.as_mut().unwrap();
        info.audio_tracks.push(super::decoder::AudioTrackInfo {
            stream_index: 2,
            ordinal: 2,
            language: None,
            title: None,
            codec: "flac".to_owned(),
            channels: Some(1),
            sample_rate: Some(32_000),
            disposition_default: false,
            start_secs: None,
            end_secs: None,
        });
        player.audio_track_selection =
            Some(std::sync::Arc::new(super::AudioTrackSelection::new(1)));
        {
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
            if playing {
                actor.apply_command(super::engine::actor::TransportCommand::Play);
            }
        }
        player
    }

    /// Drive the real demux through the six-second file while keeping the
    /// displayed frame at the start. This fixes the EOF read-ahead ordering.
    fn selection_player_with_demux_at_eof() -> super::VideoPlayer {
        selection_player_with_demux_at_eof_fixture("multi.mkv", 2)
    }

    fn selection_player_with_demux_at_eof_fixture(
        name: &str,
        initial_stream: usize,
    ) -> super::VideoPlayer {
        use super::engine::state::{AudioEvent, DecoderEvent};
        use std::sync::atomic::{AtomicBool, Ordering};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/audio-tracks")
            .join(name);
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.cancel = std::sync::Arc::new(AtomicBool::new(false));
        player.engine.lock().unwrap().begin_loading();
        player.decode = super::decoder::spawn(
            path,
            std::sync::Arc::clone(&player.clock),
            std::sync::Arc::clone(&player.cancel),
            48_000,
            false,
            crate::settings::VideoDeinterlaceMode::Off,
            #[cfg(windows)]
            None,
            std::sync::Arc::clone(&player.engine_state_atomic),
            player.engine_event_tx.clone(),
            std::sync::Arc::clone(&player.decoder_dropped_full_count),
            #[cfg(windows)]
            std::sync::Arc::clone(&player.dynamic),
            #[cfg(not(windows))]
            std::sync::Arc::new(super::decoder::VideoDynamicState::default()),
        );
        // tick (or the fixture's simulated presenter) consumes this real receiver.
        player.video_output = super::VideoOutputState::Presentation;
        let info = player
            .decode
            .info_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .unwrap()
            .unwrap();
        assert_eq!(info.opened_audio_stream_index, Some(initial_stream));
        player.audio_track_selection = Some(
            player
                .decode
                .audio_track_selection_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .unwrap(),
        );
        player
            .engine
            .lock()
            .unwrap()
            .handle_decoder_event(DecoderEvent::InfoReceived {
                epoch: 0,
                duration_secs: info.duration_secs,
                has_audio: info.has_audio,
                has_video: info.has_video,
            });
        let has_video = info.has_video;
        player.info = Some(info);
        let video_pts = has_video.then(|| {
            player
                .decode
                .video_rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .expect("initial video frame")
                .pts_secs
        });
        let audio_pts = player
            .decode
            .audio_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("initial audio frame")
            .pts_secs;
        if let Some(video_pts) = video_pts {
            player.set_last_displayed_pts_for_test(video_pts);
        }
        {
            let mut actor = player.engine.lock().unwrap();
            actor.handle_audio_event(AudioEvent::BufferReady {
                epoch: 0,
                pts: audio_pts,
                wall_now: std::time::Instant::now(),
            });
            if let Some(video_pts) = video_pts {
                actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
                    epoch: 0,
                    pts: video_pts,
                });
            }
            actor.apply_command(super::engine::actor::TransportCommand::Play);
        }
        // A test clock seam makes read-ahead deterministic without waiting for
        // wall-clock playback. The displayed PTS stays on the initial frame.
        player
            .clock
            .set_audio_pts_jump(player.info.as_ref().unwrap().duration_secs);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !player.clock.is_demux_exhausted() && std::time::Instant::now() < deadline {
            let _ = player
                .decode
                .video_rx
                .recv_timeout(std::time::Duration::from_millis(5));
            while player.decode.audio_rx.try_recv().is_ok() {}
        }
        assert!(
            player.clock.is_demux_exhausted(),
            "real demux did not reach EOF"
        );
        assert_eq!(
            player.engine_state_code(),
            super::engine::actor::state_code::PLAYING
        );
        assert!(!player.cancel.load(Ordering::Acquire));
        player
    }

    fn assert_new_track_pcm(frame: &super::decoder::AudioFrame) -> bool {
        assert_eq!(frame.seek_serial, 1);
        assert_eq!(frame.stream_index, 1);
        // AAC priming/padding distorts boundary frames; count zero crossings
        // in the steady sine section, but check stream identity everywhere.
        if (0.3..=5.5).contains(&frame.pts_secs)
            && frame.duration_secs >= 0.015
            && frame.samples.iter().any(|sample| sample.abs() >= 0.02)
        {
            let mut rising = 0;
            let mut previous = frame.samples[0];
            for sample in frame.samples.chunks_exact(2).skip(1).map(|pair| pair[0]) {
                if previous <= 0.0 && sample > 0.0 {
                    rising += 1;
                }
                previous = sample;
            }
            let measured = rising as f64 / frame.duration_secs;
            assert!((measured - 440.0).abs() < 110.0, "{measured:.1} Hz");
            return true;
        }
        false
    }

    #[test]
    fn audio_select_paused_and_frame_step_pause_seek_at_displayed_pts() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(false);
        player.set_last_displayed_pts_for_test(5.0);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        let req = player.clock.take_seek_request().unwrap();
        assert!((req.target_secs - 5.0).abs() < 1e-9);
        assert!(!player.intent_playing());

        let player = selection_player(false);
        player.set_last_displayed_pts_for_test(7.0);
        player.step_frame(1);
        assert!(player.is_frame_step_active());
        player.set_last_displayed_pts_for_test(7.25);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        let req = player.clock.take_seek_request().unwrap();
        assert!((req.target_secs - 7.25).abs() < 1e-9);
        assert!(!player.intent_playing());
    }

    #[cfg(windows)]
    #[test]
    fn audio_track_switch_during_dsp_handoff_keeps_play_request_and_new_seek() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::{DspOwner, DspProcessingCoordinator};

        let coordinator = std::sync::Arc::new(DspProcessingCoordinator::default());
        let remote = coordinator
            .reserve(DspOwner::Remote {
                session: 42,
                generation: 1,
            })
            .unwrap();
        assert!(
            coordinator
                .wait_handoff(
                    remote,
                    std::time::Instant::now() + std::time::Duration::from_secs(1),
                    &std::sync::atomic::AtomicBool::new(false),
                )
                .unwrap()
                .grant()
        );
        let mut player = selection_player(true);
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::clone(&coordinator),
            },
            true,
        ));
        assert!(player.begin_dsp_acquisition(super::LocalDspPosition::Exact(4.0)));
        assert!(!player.intent_playing());
        assert_eq!(
            player.select_audio_track(2).outcome,
            super::AudioTrackSelectOutcome::Requested
        );
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Waiting(_)
        ));
        assert_eq!(
            player.current_seek_serial(),
            0,
            "handoff still owns the seek"
        );
        coordinator.cancel(remote);
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !player.audio.as_ref().unwrap().has_dsp_token()
            && std::time::Instant::now() < deadline
        {
            player.tick(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(player.audio.as_ref().unwrap().has_dsp_token());
        assert!(player.current_seek_serial() > 0);
        assert!(player.intent_playing());
        assert!((player.position() - 4.0).abs() < 0.001);
    }

    #[cfg(windows)]
    #[test]
    fn deinterlace_switch_during_dsp_handoff_keeps_play_request_and_requested_position() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::{DspOwner, DspProcessingCoordinator};

        let coordinator = std::sync::Arc::new(DspProcessingCoordinator::default());
        let remote = coordinator
            .reserve(DspOwner::Remote {
                session: 42,
                generation: 1,
            })
            .unwrap();
        assert!(
            coordinator
                .wait_handoff(
                    remote,
                    std::time::Instant::now() + std::time::Duration::from_secs(1),
                    &std::sync::atomic::AtomicBool::new(false),
                )
                .unwrap()
                .grant()
        );
        let mut player = selection_player(true);
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::clone(&coordinator),
            },
            true,
        ));
        player.set_last_displayed_pts_for_test(1.0);
        assert!(player.begin_dsp_acquisition(super::LocalDspPosition::Exact(4.0)));
        assert!(!player.intent_playing());
        assert!(player.set_deinterlace_mode(crate::settings::VideoDeinterlaceMode::On));
        assert_eq!(
            player.deinterlace_mode(),
            crate::settings::VideoDeinterlaceMode::On
        );
        assert!(player.deinterlace_manual());
        {
            let handoff = player.dsp_handoff.lock().unwrap();
            let super::LocalDspAcquisition::Waiting(pending) = &*handoff else {
                panic!("deinterlace switch cancelled the original play request");
            };
            assert_eq!(pending.requested_position.resolve(0.0), 4.0);
        }
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Waiting(_)
        ));
        assert_eq!(
            player.current_seek_serial(),
            0,
            "handoff still owns the seek"
        );
        coordinator.cancel(remote);
        let ctx = egui::Context::default();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !player.audio.as_ref().unwrap().has_dsp_token()
            && std::time::Instant::now() < deadline
        {
            player.tick(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(player.audio.as_ref().unwrap().has_dsp_token());
        assert!(player.current_seek_serial() > 0);
        assert!(player.intent_playing());
        assert!((player.position() - 4.0).abs() < 0.001);
    }

    #[cfg(windows)]
    #[test]
    fn configuration_seek_keeps_dsp_play_request_while_awaiting_metadata() {
        let player = selection_player(false);
        player.set_last_displayed_pts_for_test(1.0);
        *player.dsp_handoff.lock().unwrap() =
            super::LocalDspAcquisition::AwaitingMetadata(super::LocalDspPosition::Exact(4.0));
        assert!(!player.intent_playing());
        assert_eq!(player.configuration_seek_position_and_intent(), (4.0, true));
        *player.dsp_handoff.lock().unwrap() = super::LocalDspAcquisition::AwaitingMetadata(
            super::LocalDspPosition::CurrentAfterMetadata,
        );
        player.clock.set_paused_position(6.0);
        assert_eq!(player.configuration_seek_position_and_intent(), (6.0, true));
    }

    #[test]
    fn confirmed_choice_is_harvested_once_but_pending_and_failed_are_not() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(false);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!(player.take_confirmed_audio_track_choice().is_none());
        assert!(player.explicit_unchanged_audio_track_choice().is_none());
        player.apply_desired_audio_track_for_test();
        let choice = player.take_confirmed_audio_track_choice().unwrap();
        assert_eq!(choice.stream_index, 2);
        assert!(player.take_confirmed_audio_track_choice().is_none());
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Unchanged);
        assert_eq!(player.explicit_unchanged_audio_track_choice(), Some(choice));

        let player = selection_player(false);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        player.fail_desired_audio_track_for_test();
        assert!(player.take_confirmed_audio_track_choice().is_none());

        let player = selection_player(true);
        player.engine.lock().unwrap().handle_decoder_event(
            super::engine::state::DecoderEvent::EofReached {
                epoch: 0,
                duration_secs: 30.0,
            },
        );
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Deferred);
        assert!(player.take_confirmed_audio_track_choice().is_none());

        let player = selection_player(false);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        player.apply_desired_audio_track_for_test();
        assert_eq!(player.select_audio_track(1).outcome, Outcome::Requested);
        assert!(
            player.take_confirmed_audio_track_choice().is_none(),
            "old generation"
        );
    }

    #[test]
    fn audio_select_paused_seek_uses_unshown_target_instead_of_old_display() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(false);
        player.set_last_displayed_pts_for_test(5.0);
        player.seek_paused(10.0);
        assert!(player.clock.is_seeking());
        assert!((player.last_displayed_pts_secs().unwrap() - 5.0).abs() < 1e-9);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        let req = player.clock.take_seek_request().unwrap();
        assert!((req.target_secs - 10.0).abs() < 1e-9);
        assert!(!player.intent_playing());
    }

    #[test]
    fn audio_select_uses_issued_target_until_display_even_if_audio_clears_override() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(true);
        player.set_last_displayed_pts_for_test(5.0);
        player.seek(
            10.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        let old_serial = player.clock.current_seek_serial();
        player.clock.clear_seek_target_override(old_serial);
        assert!(!player.clock.is_seeking());
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 10.0).abs() < 1e-9);
    }

    #[test]
    fn interrupted_seek_targets_retire_but_audio_clear_retains_target() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(true);
        player.set_last_displayed_pts_for_test(5.0);
        player.seek(
            10.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        let serial = player.clock.current_seek_serial();
        player.clock.clear_seek_target_override(serial); // normal audio consumption
        assert!((player.configuration_seek_base_secs() - 10.0).abs() < 1e-9);
        player.clock.mark_seek_interrupted(serial); // demux abort/EOF insurance
        assert!((player.configuration_seek_base_secs() - 5.0).abs() < 1e-9);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 5.0).abs() < 1e-9);
    }

    #[test]
    fn relative_seek_at_end_retires_unshown_target() {
        use super::{AudioTrackSelectOutcome as Outcome, RelativeSeekOutcome};
        let player = selection_player(true);
        player.set_last_displayed_pts_for_test(5.0);
        player.seek(
            29.9,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        let serial = player.clock.current_seek_serial();
        player.clock.notify_demux_exhausted();
        assert_eq!(
            player.seek_relative(
                1.0,
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User
            ),
            RelativeSeekOutcome::AtEnd
        );
        assert!(player.clock.seek_was_interrupted(serial));
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 5.0).abs() < 1e-9);
    }

    #[test]
    fn eof_stuck_insurance_retires_unshown_target() {
        let mut player = selection_player(true);
        #[cfg(windows)]
        {
            player.native_output = None;
        }
        player.set_last_displayed_pts_for_test(5.0);
        player.seek(
            29.9,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        let serial = player.clock.current_seek_serial();
        player.clock.notify_demux_exhausted();
        player.seek_eof_stuck_since =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(2));
        player.tick(&egui::Context::default());
        assert!(player.clock.seek_was_interrupted(serial));
        assert!((player.configuration_seek_base_secs() - 5.0).abs() < 1e-9);
    }

    #[test]
    fn real_demux_seek_failure_retires_selection_base() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player_with_demux_at_eof();
        player.set_last_displayed_pts_for_test(4.0);
        player.clock.fail_next_demux_seek_for_test();
        player.seek(
            5.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        let aborted_serial = player.clock.current_seek_serial();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !player.clock.seek_was_interrupted(aborted_serial)
            && std::time::Instant::now() < deadline
        {
            while player.decode.video_rx.try_recv().is_ok() {}
            while player.decode.audio_rx.try_recv().is_ok() {}
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(player.clock.seek_was_interrupted(aborted_serial));
        // Demux must execute the failed seek, but only this test may consume
        // the next request. Cancellation would also change the worker lifecycle.
        player.clock.own_seek_requests_for_test();
        assert!((player.configuration_seek_base_secs() - 4.0).abs() < 1e-9);
        assert_eq!(player.select_audio_track(1).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 4.0).abs() < 1e-9);
    }

    #[test]
    fn first_display_pending_seek_and_position_choose_selection_base() {
        use super::AudioTrackSelectOutcome as Outcome;
        use std::sync::atomic::Ordering;
        let player = selection_player(false);
        player
            .last_displayed_pts_bits
            .store(f64::NAN.to_bits(), Ordering::Release);
        player.seek_paused(8.0);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 8.0).abs() < 1e-9);

        let player = selection_player(false);
        player
            .last_displayed_pts_bits
            .store(f64::NAN.to_bits(), Ordering::Release);
        player.clock.set_audio_pts_jump(4.0);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 4.0).abs() < 0.1);
    }

    #[test]
    fn audio_select_uses_newly_displayed_pts_even_if_audio_override_remains() {
        use super::AudioTrackSelectOutcome as Outcome;
        use std::sync::atomic::Ordering;
        let player = selection_player(true);
        player.set_last_displayed_pts_for_test(5.0);
        player.seek(
            10.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        player.set_last_displayed_pts_for_test(10.1);
        player.displayed_frame_seq.fetch_add(1, Ordering::Release);
        assert!(player.clock.is_seeking());
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 10.1).abs() < 1e-9);
    }

    #[test]
    fn audio_only_selection_uses_current_audio_position_after_previous_seek() {
        use super::AudioTrackSelectOutcome as Outcome;
        use std::sync::atomic::Ordering;
        let mut player = selection_player(true);
        player.info.as_mut().unwrap().has_video = false;
        player
            .last_displayed_pts_bits
            .store(f64::NAN.to_bits(), Ordering::Release);
        player.clock.set_audio_pts_jump(4.0);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        let first = player.clock.take_seek_request().unwrap();
        assert!(
            (first.target_secs - 4.0).abs() < 0.1,
            "{}",
            first.target_secs
        );
        player.apply_desired_audio_track_for_test();
        player.clock.clear_seek_target_override(first.serial);
        player.clock.set_audio_pts_jump(4.5);
        assert_eq!(player.select_audio_track(1).outcome, Outcome::Requested);
        let second = player.clock.take_seek_request().unwrap();
        assert!(
            (second.target_secs - 4.5).abs() < 0.1,
            "{}",
            second.target_secs
        );
    }

    #[test]
    fn audio_select_uses_pending_seek_target_and_coalesces_to_one_request() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(true);
        player
            .user_seek_coalesce
            .lock()
            .unwrap()
            .pending_target_secs = Some(6.0);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        let req = player.clock.take_seek_request().unwrap();
        assert!((req.target_secs - 6.0).abs() < 1e-9);
        assert!(
            player
                .user_seek_coalesce
                .lock()
                .unwrap()
                .pending_target_secs
                .is_none()
        );
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Unchanged);
        assert!(player.clock.take_seek_request().is_none());

        let player = selection_player(true);
        player.clock.request_seek(4.0);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        let req = player.clock.take_seek_request().unwrap();
        assert!((req.target_secs - 4.0).abs() < 1e-9);
        assert_eq!(req.serial, 2);
    }

    #[test]
    fn audio_select_playing_uses_displayed_pts_when_clock_is_ahead() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(true);
        player.set_last_displayed_pts_for_test(5.0);
        player.clock.set_audio_pts_jump(8.0);
        assert!(player.position() > 7.9);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 5.0).abs() < 1e-9);
    }

    #[test]
    fn audio_select_defers_only_after_engine_eof() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(true);
        player.set_last_displayed_pts_for_test(5.0);
        player.clock.notify_demux_exhausted();
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 5.0).abs() < 1e-9);
        assert_eq!(
            player.audio_track_display_state(),
            Some(super::AudioTrackSelectionDisplayState::Switching)
        );

        let player = selection_player(false);
        player.set_last_displayed_pts_for_test(5.0);
        player.clock.notify_demux_exhausted();
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert!((player.clock.take_seek_request().unwrap().target_secs - 5.0).abs() < 1e-9);

        let player = selection_player(true);
        player.engine.lock().unwrap().handle_decoder_event(
            super::engine::state::DecoderEvent::EofReached {
                epoch: 0,
                duration_secs: 30.0,
            },
        );
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Deferred);
        assert!(player.clock.take_seek_request().is_none());
        assert_eq!(
            player.audio_track_display_state(),
            Some(super::AudioTrackSelectionDisplayState::Deferred)
        );
    }

    #[test]
    fn audio_select_defers_known_unavailable_track_without_seeking_or_stopping() {
        use super::AudioTrackSelectOutcome as Outcome;
        for position in [3.0, 9.7, 11.0] {
            let mut player = selection_player(true);
            let track = &mut player.info.as_mut().unwrap().audio_tracks[1];
            track.start_secs = Some(4.0);
            track.end_secs = Some(10.0);
            player.set_last_displayed_pts_for_test(position);
            assert_eq!(player.select_audio_track(2).outcome, Outcome::Deferred);
            assert!(player.clock.take_seek_request().is_none());
            assert_eq!(
                player.engine_state_code(),
                super::engine::actor::state_code::PLAYING
            );
            assert_eq!(
                player.audio_track_display_state(),
                Some(super::AudioTrackSelectionDisplayState::Deferred)
            );
            let snapshot = player.audio_track_selection().unwrap();
            assert_eq!(snapshot.deferred_gen, Some(snapshot.desired.generation));
        }
    }

    #[test]
    fn audio_select_after_demux_eof_switches_real_pcm_at_playback_start() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player_with_demux_at_eof();
        assert!(player.clock.is_demux_exhausted());
        assert_eq!(player.select_audio_track(1).outcome, Outcome::Requested);
        assert_eq!(
            player.audio_track_display_state(),
            Some(super::AudioTrackSelectionDisplayState::Switching)
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut audible = 0;
        while audible < 3 && std::time::Instant::now() < deadline {
            while player.decode.video_rx.try_recv().is_ok() {}
            let Ok(frame) = player
                .decode
                .audio_rx
                .recv_timeout(std::time::Duration::from_millis(50))
            else {
                continue;
            };
            if frame.seek_serial != 1 {
                continue;
            }
            if assert_new_track_pcm(&frame) {
                audible += 1;
            }
        }
        assert_eq!(audible, 3, "new-track PCM missing after EOF read-ahead");
        let snapshot = player.audio_track_selection().unwrap();
        assert_eq!(snapshot.applied.stream_index, 1);
        assert_eq!(snapshot.applied, snapshot.desired);
    }

    #[test]
    fn audio_select_before_last_frame_reenters_playing_through_real_actor() {
        use super::AudioTrackSelectOutcome as Outcome;
        use super::engine::EngineEvent;
        use super::engine::state::{AudioEvent, DecoderEvent};
        let player = selection_player_with_demux_at_eof_fixture("tail-audio.mkv", 1);
        let displayed_pts = 5.8;
        assert!(displayed_pts < player.info.as_ref().unwrap().duration_secs);
        // The fixture's final video frame is 5.9 s, but audio lasts beyond it.
        // A position-based target clamps beyond 5.9 s and has no video frame.
        assert!(player.info.as_ref().unwrap().duration_secs - 0.1 > 5.9);
        player.set_last_displayed_pts_for_test(displayed_pts);
        player
            .clock
            .set_audio_pts_jump(player.info.as_ref().unwrap().duration_secs);
        assert!(player.position() > displayed_pts);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        assert_eq!(
            player.engine_state_code(),
            super::engine::actor::state_code::SEEKING
        );

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut completed = None;
        let mut video_pts = None;
        let mut audio_pts = None;
        while std::time::Instant::now() < deadline
            && (completed.is_none() || video_pts.is_none() || audio_pts.is_none())
        {
            while let Ok(event) = player.engine_event_rx.try_recv() {
                if let EngineEvent::Decoder(DecoderEvent::SeekCompleted {
                    epoch: 1,
                    actual_pts,
                }) = event
                {
                    completed = Some(actual_pts);
                }
            }
            while let Ok(frame) = player.decode.video_rx.try_recv() {
                if frame.seek_serial == 1 && frame.pts_secs >= displayed_pts - 0.01 {
                    video_pts.get_or_insert(frame.pts_secs);
                }
            }
            while let Ok(frame) = player.decode.audio_rx.try_recv() {
                if frame.seek_serial == 1 {
                    assert_eq!(frame.stream_index, 2);
                    audio_pts.get_or_insert(frame.pts_secs);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let completed = completed.expect("real demux SeekCompleted");
        let video_pts = video_pts.expect("post-seek video frame near the last frame");
        let audio_pts = audio_pts.expect("post-seek audio frame near the last frame");
        assert!((completed - displayed_pts).abs() < 0.01);
        {
            let mut actor = player.engine.lock().unwrap();
            actor.handle_decoder_event(DecoderEvent::SeekCompleted {
                epoch: 1,
                actual_pts: completed,
            });
            actor.handle_audio_event(AudioEvent::BufferReady {
                epoch: 1,
                pts: audio_pts,
                wall_now: std::time::Instant::now(),
            });
            actor.handle_decoder_event(DecoderEvent::FirstFrameReady {
                epoch: 1,
                pts: video_pts,
            });
        }
        assert_eq!(
            player.engine_state_code(),
            super::engine::actor::state_code::PLAYING,
            "the near-end switch must not strand the engine in Seeking/Buffering"
        );
    }

    #[test]
    fn near_last_frame_switch_plays_and_reaches_eof_with_real_pump_and_display() {
        use super::AudioTrackSelectOutcome as Outcome;
        use super::engine::actor::state_code;
        let mut player = selection_player_with_demux_at_eof_fixture("tail-audio.mkv", 1);
        #[cfg(windows)]
        {
            player.native_output = None;
        }
        player.audio = Some(super::audio::AudioOutput::pumping_without_device_for_test(
            48_000,
            player.decode.audio_rx.clone(),
            std::sync::Arc::clone(&player.clock),
            player.engine_event_tx.clone(),
            std::sync::Arc::clone(&player.engine_state_atomic),
        ));
        player.set_last_displayed_pts_for_test(5.8);
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Requested);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        let ctx = egui::Context::default();
        let mut saw_playing = false;
        let mut audible = false;
        while std::time::Instant::now() < deadline {
            player.tick(&ctx);
            let state = player.engine_state_code();
            if state == state_code::PLAYING {
                saw_playing = true;
                let (heard, _) = player
                    .audio
                    .as_ref()
                    .unwrap()
                    .fill_without_device_for_test(&player.clock, &player.engine_state_atomic);
                audible |= heard;
            }
            if state == state_code::EOF {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            saw_playing,
            "selection stayed in Seeking/Buffering: readiness={:?} eof={} seeking={} now={:.3} displayed={:?} seq={} future={:?} raw={:.3} processed={:.3} video_rx={} audio_rx={} selection={:?}",
            player.engine.lock().unwrap().readiness_snapshot(),
            player.clock.is_demux_exhausted(),
            player.clock.is_seeking(),
            player.clock.now_secs(),
            player.last_displayed_pts_secs(),
            player.displayed_frame_seq(),
            player
                .future_frames
                .front()
                .map(|frame| (frame.seek_serial, frame.pts_secs)),
            player.clock.audio_raw_pending_secs(),
            player.clock.audio_processed_secs(),
            player.decode.video_rx.len(),
            player.decode.audio_rx.len(),
            player.audio_track_selection(),
        );
        assert!(audible, "real pump output was not consumed");
        assert_eq!(player.engine_state_code(), state_code::EOF);
    }

    #[test]
    fn audio_only_near_end_switch_reaches_eof_with_real_pump() {
        use super::AudioTrackSelectOutcome as Outcome;
        use super::engine::actor::state_code;
        let mut player = selection_player_with_demux_at_eof_fixture("multi-audio.m4a", 1);
        #[cfg(windows)]
        {
            player.native_output = None;
        }
        player.audio = Some(super::audio::AudioOutput::pumping_without_device_for_test(
            48_000,
            player.decode.audio_rx.clone(),
            std::sync::Arc::clone(&player.clock),
            player.engine_event_tx.clone(),
            std::sync::Arc::clone(&player.engine_state_atomic),
        ));
        player.clock.set_audio_pts_jump(5.4);
        assert_eq!(player.select_audio_track(0).outcome, Outcome::Requested);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        let ctx = egui::Context::default();
        let mut saw_playing = false;
        let mut audible = false;
        while std::time::Instant::now() < deadline {
            player.tick(&ctx);
            let state = player.engine_state_code();
            if state == state_code::PLAYING {
                saw_playing = true;
                let (heard, _) = player
                    .audio
                    .as_ref()
                    .unwrap()
                    .fill_without_device_for_test(&player.clock, &player.engine_state_atomic);
                audible |= heard;
            }
            if state == state_code::EOF {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(saw_playing);
        assert!(audible);
        assert_eq!(player.engine_state_code(), state_code::EOF);
    }

    #[test]
    fn audio_select_rejects_missing_track_or_audio_lane() {
        use super::AudioTrackSelectOutcome as Outcome;
        let player = selection_player(true);
        assert_eq!(player.select_audio_track(99).outcome, Outcome::Rejected);
        player.audio_track_selection.as_ref().unwrap().close_lane();
        player.clock.mark_audio_lane_lost();
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Rejected);
        let player = super::VideoPlayer::disconnected_for_test("silent.mp4".into(), 0.0);
        assert_eq!(player.select_audio_track(1).outcome, Outcome::Rejected);
    }

    #[test]
    fn audio_select_rejects_after_audio_only_lane_is_lost() {
        use super::AudioTrackSelectOutcome as Outcome;
        let mut player = selection_player(false);
        player.info.as_mut().unwrap().has_video = false;
        player.audio_track_selection.as_ref().unwrap().close_lane();
        player.clock.mark_audio_lane_lost();
        assert_eq!(player.select_audio_track(2).outcome, Outcome::Rejected);
        assert!(player.clock.take_seek_request().is_none());
    }

    #[test]
    fn audio_only_decoder_failure_surfaces_error_and_stops_player() {
        use std::sync::atomic::Ordering;

        let mut player = selection_player(true);
        player
            .engine_event_tx
            .try_send(super::EngineEvent::Decoder(
                super::engine::state::DecoderEvent::AudioLaneFailed {
                    kind: super::engine::state::AudioLaneFailure::Decode,
                },
            ))
            .unwrap();
        player.drain_engine_events();
        assert_eq!(
            player.error(),
            Some(super::decoder::AUDIO_ONLY_LANE_LOST_REASON)
        );
        assert_eq!(
            player.engine_state_code(),
            super::engine::actor::state_code::IDLE
        );
        assert!(player.cancel.load(Ordering::Acquire));
    }

    #[test]
    fn first_tick_keeps_audio_only_terminal_reason_when_info_is_also_ready() {
        use std::sync::atomic::Ordering;
        for kind in [
            super::engine::state::AudioLaneFailure::Decode,
            super::engine::state::AudioLaneFailure::Output,
        ] {
            let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                std::path::PathBuf::from("audio-only.flac"),
            );
            player.engine.lock().unwrap().begin_loading();
            player.cancel.store(false, Ordering::Release);
            let mut info = player.info.take().unwrap();
            info.has_video = false;
            let (info_tx, info_rx) = crossbeam_channel::bounded(1);
            info_tx.send(Ok(info)).unwrap();
            player.decode.info_rx = info_rx;
            player
                .engine_event_tx
                .try_send(super::EngineEvent::Decoder(
                    super::engine::state::DecoderEvent::AudioLaneFailed { kind },
                ))
                .unwrap();

            assert_eq!(player.tick(&egui::Context::default()), None);
            assert_eq!(player.error(), Some(kind.message()));
            assert_eq!(
                player.engine_state_code(),
                super::engine::actor::state_code::IDLE
            );
            assert!(player.cancel.load(Ordering::Acquire));
        }
    }

    #[test]
    fn headless_output_failure_before_metadata_preserves_remote_start_inputs() {
        use crate::video::audio_device::*;
        use std::sync::atomic::{AtomicBool, Ordering};
        struct FakeStream;
        impl PhysicalOutput for FakeStream {}
        for has_video in [false, true] {
            for lost_before_info in [false, true] {
                let mut player =
                    super::VideoPlayer::stream_ready_disconnected_for_test("remote.flac".into());
                player.cancel.store(false, Ordering::Release);
                player.engine.lock().unwrap().begin_loading();
                player.video_output =
                    super::VideoOutputState::RemoteHeadless(super::HeadlessVideoOutput {
                        stop: std::sync::Arc::new(AtomicBool::new(false)),
                        worker: None,
                    });
                #[cfg(windows)]
                {
                    player.native_output = None;
                }
                let request = AudioOutputRequest::isolated_for_test(player.engine_event_tx.clone());
                if lost_before_info {
                    request.arm(
                        Box::new(SharedCpal(|| {
                            Ok((
                                Box::new(FakeStream) as PhysicalStream,
                                OpenedFormat::shared(48_000, "fake".into(), "fake".into()),
                            ))
                        })),
                        Box::new(|| {}),
                    );
                    assert!(matches!(request.begin(true), OutputState::Ready { .. }));
                    request.lost(OutputFailure::DeviceLost("removed".into()));
                } else {
                    request.fail_initial(OutputFailure::Open("unavailable".into()));
                }
                let _ = player
                    .clock
                    .audio_output_request
                    .set(std::sync::Arc::clone(&request));
                player.audio = Some(
                    player
                        .audio
                        .take()
                        .unwrap()
                        .with_output_request_for_test(request),
                );
                let mut info = player.info.take().unwrap();
                info.has_video = has_video;
                info.has_audio = true;
                info.opened_audio_stream_index = Some(2);
                let (tx, rx) = crossbeam_channel::bounded(1);
                tx.send(Ok(info)).unwrap();
                player.decode.info_rx = rx;
                if lost_before_info {
                    player
                        .engine_event_tx
                        .try_send(super::EngineEvent::Decoder(
                            super::engine::state::DecoderEvent::AudioLaneFailed {
                                kind: super::engine::state::AudioLaneFailure::Output,
                            },
                        ))
                        .unwrap();
                }
                player.tick(&egui::Context::default());
                assert!(player.error().is_none());
                let inputs = player.remote_stream_start_inputs().unwrap();
                assert_eq!(inputs.audio_stream_index, 2);
                assert!(inputs.has_audio);
                assert_eq!(inputs.has_video, has_video);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn dsp_without_applicable_stage_does_not_reserve_and_closed_wait_does_not_resume() {
        use super::{LocalDspAcquisition, LocalDspPosition};
        use crate::video::audio::AudioDspChain;
        use crate::video::audio_device::AudioOutputRequest;
        for applicable in [false, true] {
            let mut player =
                super::VideoPlayer::stream_ready_disconnected_for_test("rate.mp4".into());
            let request = AudioOutputRequest::isolated_for_test(player.engine_event_tx.clone());
            let _ = player
                .clock
                .audio_output_request
                .set(std::sync::Arc::clone(&request));
            player.audio = Some(
                player
                    .audio
                    .take()
                    .unwrap()
                    .with_dsp_chain_for_test(
                        AudioDspChain {
                            effects_bypass: std::sync::Arc::new(
                                std::sync::atomic::AtomicBool::new(false),
                            ),
                            user: None,
                            effetune: std::sync::Arc::new(
                                crate::effetune::EffetuneAudioSlot::default(),
                            ),
                            coordinator: std::sync::Arc::new(
                                crate::video::dsp::coordinator::DspProcessingCoordinator::default(),
                            ),
                        },
                        applicable,
                    )
                    .with_output_request_for_test(std::sync::Arc::clone(&request)),
            );
            assert_eq!(
                player.begin_dsp_acquisition(LocalDspPosition::Exact(3.0)),
                applicable
            );
            if applicable {
                assert!(matches!(
                    &*player.dsp_handoff.lock().unwrap(),
                    LocalDspAcquisition::AwaitingMetadata(_)
                ));
            } else {
                assert!(matches!(
                    &*player.dsp_handoff.lock().unwrap(),
                    LocalDspAcquisition::Idle
                ));
            }
            request.close();
            player.poll_dsp_acquisition();
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                LocalDspAcquisition::Idle
            ));
            if applicable {
                assert!(!player.intent_playing());
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn pending_output_dsp_intent_survives_until_metadata_and_respects_user_pause() {
        use super::{LocalDspAcquisition, LocalDspPosition};
        use crate::video::audio::AudioDspChain;
        use crate::video::audio_device::*;
        for (pause, metadata_available) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let mut player =
                super::VideoPlayer::stream_ready_disconnected_for_test("pending.mp4".into());
            let request = AudioOutputRequest::isolated_for_test(player.engine_event_tx.clone());
            let (entered, opened) = crossbeam_channel::bounded(0);
            let (unblock, blocked) = crossbeam_channel::bounded(0);
            request.arm(
                Box::new(SharedCpal(
                    move || -> Result<(PhysicalStream, OpenedFormat), String> {
                        entered.send(()).unwrap();
                        blocked.recv().unwrap();
                        Err("unavailable".into())
                    },
                )),
                Box::new(|| {}),
            );
            let worker = {
                let request = std::sync::Arc::clone(&request);
                std::thread::spawn(move || request.begin(true))
            };
            opened.recv().unwrap();
            let _ = player
                .clock
                .audio_output_request
                .set(std::sync::Arc::clone(&request));
            let coordinator = std::sync::Arc::new(
                crate::video::dsp::coordinator::DspProcessingCoordinator::default(),
            );
            player.audio = Some(
                player
                    .audio
                    .take()
                    .unwrap()
                    .with_dsp_chain_for_test(
                        AudioDspChain {
                            effects_bypass: std::sync::Arc::new(
                                std::sync::atomic::AtomicBool::new(false),
                            ),
                            user: None,
                            effetune: std::sync::Arc::new(
                                crate::effetune::EffetuneAudioSlot::default(),
                            ),
                            coordinator,
                        },
                        true,
                    )
                    .with_output_request_for_test(std::sync::Arc::clone(&request)),
            );
            let deferred_info = if metadata_available {
                None
            } else {
                player.info.take()
            };
            assert!(player.begin_dsp_acquisition(LocalDspPosition::Exact(3.0)));
            player.poll_dsp_acquisition();
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                LocalDspAcquisition::AwaitingMetadata(_)
            ));
            player.seek(
                4.0,
                super::SeekPlayback::PreserveIntent,
                super::SeekOrigin::User,
            );
            assert!(
                matches!(player.dsp_requested_position(), Some(LocalDspPosition::Exact(position)) if position == 4.0)
            );
            if pause {
                assert!(player.pause_dsp_acquisition_for_user());
            }
            request.fail_initial(OutputFailure::Open("unavailable".into()));
            if let Some(info) = deferred_info {
                player.info = Some(info);
            }
            player.start_dsp_acquisition_after_metadata();
            player.poll_dsp_acquisition();
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                LocalDspAcquisition::Idle
            ));
            assert_eq!(player.intent_playing(), !pause);
            unblock.send(()).unwrap();
            assert!(matches!(worker.join().unwrap(), OutputState::NoAudio(_)));
        }
    }

    #[test]
    fn saved_track_open_notice_survives_audio_output_start_failure() {
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("saved-track.mkv"),
        );
        let mut info = player.info.take().unwrap();
        info.open_notice =
            Some(super::audio_track_selection::AudioTrackOpenNotice::SavedTrackUnavailable);
        player.audio = None;
        let (info_tx, info_rx) = crossbeam_channel::bounded(1);
        info_tx.send(Ok(info)).unwrap();
        player.decode.info_rx = info_rx;

        player.tick(&egui::Context::default());
        assert!(player.audio_track_selection.is_none());
        assert!(player.take_audio_track_open_notice().is_some());
        assert_eq!(player.take_audio_track_open_notice(), None);
    }

    #[test]
    fn initial_audio_only_output_reason_survives_repeated_terminal_shutdown() {
        use super::audio_device::*;
        for _ in 0..2 {
            let mut player =
                super::VideoPlayer::stream_ready_disconnected_for_test("missing.flac".into());
            let request = AudioOutputRequest::new(player.engine_event_tx.clone(), false);
            request.fail_initial(OutputFailure::Unavailable("saved DAC missing".into()));
            player.audio = Some(
                player
                    .audio
                    .take()
                    .unwrap()
                    .with_output_request_for_test(std::sync::Arc::clone(&request)),
            );
            assert!(player.clock.audio_output_request.set(request).is_ok());
            let mut info = player.info.take().unwrap();
            info.has_video = false;
            info.has_audio = true;
            let (tx, rx) = crossbeam_channel::bounded(1);
            tx.send(Ok(info)).unwrap();
            player.decode.info_rx = rx;
            player.tick(&egui::Context::default());
            assert!(player.error().unwrap().contains("saved DAC missing"));
            assert!(matches!(
                player.clock.audio_output_request.get().unwrap().state(),
                OutputState::Closed
            ));
        }
    }
    #[test]
    fn ended_audio_lane_hides_and_rejects_selection_but_keeps_confirmed_choice() {
        let mut player =
            super::VideoPlayer::stream_ready_disconnected_for_test("tracks.mkv".into());
        player.set_opened_audio_stream_for_test(1, 1);
        player.set_opened_audio_stream_for_test(2, 1);
        let selection = player.audio_track_selection.as_ref().unwrap();
        let (outcome, _) = selection.request_with_choice(1);
        assert!(!matches!(
            outcome,
            super::AudioTrackRequestOutcome::Rejected
        ));
        selection.apply(selection.snapshot().desired);
        let info_tracks = player.info().unwrap().audio_tracks.len();
        let request =
            super::audio_device::AudioOutputRequest::new(player.engine_event_tx.clone(), false);
        request.fail_initial(super::audio_device::OutputFailure::Unavailable(
            "lost".into(),
        ));
        assert!(player.clock.audio_output_request.set(request).is_ok());
        assert!(player.audio_track_selection().is_none());
        assert!(matches!(
            player.select_audio_track(2).outcome,
            super::AudioTrackSelectOutcome::Rejected
        ));
        assert_eq!(
            player
                .take_confirmed_audio_track_choice()
                .unwrap()
                .stream_index,
            1
        );
        assert_eq!(player.info().unwrap().audio_tracks.len(), info_tracks);
        assert_eq!(player.applied_audio_stream_index(), Some(1));
        assert_eq!(player.info().unwrap().opened_audio_stream_index, Some(2));
    }

    #[cfg(windows)]
    #[test]
    fn inactive_dsp_does_not_handoff_on_play_but_activation_acquires_while_playing() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::DspProcessingCoordinator;

        let coordinator = std::sync::Arc::new(DspProcessingCoordinator::default());
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("dry-then-active.mp4"),
        );
        player.clock.set_paused_position(7.0);
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator,
            },
            false,
        ));
        assert!(!player.begin_dsp_acquisition(super::LocalDspPosition::CurrentAfterMetadata));
        player.set_playing(true);
        assert!(player.intent_playing());
        assert_eq!(player.current_seek_serial(), 0);
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Idle
        ));

        player
            .audio
            .as_ref()
            .unwrap()
            .set_dsp_applicable_for_test(true);
        let ctx = egui::Context::default();
        player.tick(&ctx);
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Waiting(_)
        ));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while !player.audio.as_ref().unwrap().has_dsp_token()
            && std::time::Instant::now() < deadline
        {
            player.tick(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(player.audio.as_ref().unwrap().has_dsp_token());
        assert!(player.current_seek_serial() > 0);
        assert!((player.position() - 7.0).abs() < 0.001);
    }

    #[cfg(windows)]
    #[test]
    fn local_dsp_handoff_waits_for_metadata_and_reseeks_at_requested_position() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::DspProcessingCoordinator;

        for (requested, expected) in [
            (super::LocalDspPosition::CurrentAfterMetadata, 12.0),
            (super::LocalDspPosition::Exact(20.0), 20.0),
        ] {
            let coordinator = std::sync::Arc::new(DspProcessingCoordinator::default());
            let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                std::path::PathBuf::from("handoff.mp4"),
            );
            let info = player.info.take().unwrap();
            let (info_tx, info_rx) = crossbeam_channel::bounded(1);
            player.decode.info_rx = info_rx;
            player.pending_resume_secs = Some(crate::settings::VideoResumePosition::Media(12.0));
            player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
                AudioDspChain {
                    effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    user: None,
                    effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                    coordinator: std::sync::Arc::clone(&coordinator),
                },
                true,
            ));

            assert!(player.begin_dsp_acquisition(requested));
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                super::LocalDspAcquisition::AwaitingMetadata(_)
            ));
            assert_eq!(player.current_seek_serial(), 0);
            assert!(!player.audio.as_ref().unwrap().has_dsp_token());

            info_tx.send(Ok(info)).unwrap();
            let ctx = egui::Context::default();
            player.tick(&ctx);
            assert!(player.info.is_some());
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
            while !player.audio.as_ref().unwrap().has_dsp_token()
                && std::time::Instant::now() < deadline
            {
                player.tick(&ctx);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(player.audio.as_ref().unwrap().has_dsp_token());
            assert!(matches!(
                &*player.dsp_handoff.lock().unwrap(),
                super::LocalDspAcquisition::Idle
            ));
            assert!((player.position() - expected).abs() < 0.001);
            assert!(player.current_seek_serial() >= 1);
        }
    }

    #[cfg(windows)]
    #[test]
    fn metadata_stage_failure_restores_requested_dry_autoplay() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::DspProcessingCoordinator;

        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("metadata-stage-failure.mp4"),
        );
        let info = player.info.take().unwrap();
        let (info_tx, info_rx) = crossbeam_channel::bounded(1);
        player.decode.info_rx = info_rx;
        player.pending_resume_secs = Some(crate::settings::VideoResumePosition::Media(12.0));
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::new(DspProcessingCoordinator::default()),
            },
            true,
        ));
        player.set_playing(true);
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::AwaitingMetadata(_)
        ));
        assert!(
            !player.intent_playing(),
            "handoff pause clears autoplay intent"
        );
        player
            .audio
            .as_ref()
            .unwrap()
            .set_dsp_applicable_for_test(false);
        info_tx.send(Ok(info)).unwrap();
        let ctx = egui::Context::default();
        player.tick(&ctx);
        player.tick(&ctx);
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Idle
        ));
        assert!(player.intent_playing(), "dry autoplay must be restored");
        assert!((player.position() - 12.0).abs() < 0.001);
        assert!(player.current_seek_serial() > 0);
    }

    #[cfg(windows)]
    #[test]
    fn applicability_flicker_before_reservation_does_not_lose_acquisition() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::DspProcessingCoordinator;

        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("applicability-flicker.mp4"),
        );
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::new(DspProcessingCoordinator::default()),
            },
            false,
        ));
        player.set_playing(true);
        let audio = player.audio.as_ref().unwrap();
        audio.set_dsp_applicable_for_test(true);
        assert!(audio.newly_applicable_dsp());
        audio.set_dsp_applicable_for_test(false);
        assert!(!player.begin_dsp_acquisition(super::LocalDspPosition::CurrentAfterMetadata));
        audio.set_dsp_applicable_for_test(true);
        player.tick(&egui::Context::default());
        assert!(matches!(
            &*player.dsp_handoff.lock().unwrap(),
            super::LocalDspAcquisition::Waiting(_)
        ));
    }

    #[cfg(windows)]
    #[test]
    fn effects_bypass_player_tick_does_not_request_handoff_or_seek() {
        use crate::video::{audio, dsp};
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        struct Processor;
        impl dsp::TestAudioProcessor for Processor {
            fn reset(&self) -> Result<(), String> {
                Ok(())
            }
            fn latency(&self) -> u32 {
                0
            }
            fn process(&self, input: &[f32], output: &mut [f32]) -> Result<(), String> {
                output.copy_from_slice(input);
                Ok(())
            }
        }
        let bypass = Arc::new(AtomicBool::new(false));
        let bridge = dsp::DspBridge::new();
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("fx-tick.mp4"),
        );
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            audio::AudioDspChain {
                effects_bypass: bypass.clone(),
                user: Some(bridge.clone()),
                effetune: Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: Arc::new(dsp::coordinator::DspProcessingCoordinator::default()),
            },
            false,
        ));
        player.set_playing(true);
        player
            .audio
            .as_ref()
            .unwrap()
            .set_handoff_spawn_failure_for_test(true);
        bridge.install_audio_processor_for_test(Arc::new(Processor));
        let ctx = egui::Context::default();
        player.tick(&ctx);
        let before = (
            player.audio.as_ref().unwrap().handoff_attempts_for_test(),
            player.current_seek_serial(),
        );
        assert_eq!(before.0, 1);
        for value in [true, false, true, false] {
            bypass.store(value, Ordering::Release);
            player.tick(&ctx);
            assert_eq!(
                (
                    player.audio.as_ref().unwrap().handoff_attempts_for_test(),
                    player.current_seek_serial()
                ),
                before
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn handoff_worker_spawn_failure_is_terminal_for_one_activation() {
        use crate::video::audio::AudioDspChain;
        use crate::video::dsp::coordinator::DspProcessingCoordinator;

        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("handoff-spawn-failure.mp4"),
        );
        player.audio = Some(player.audio.take().unwrap().with_dsp_chain_for_test(
            AudioDspChain {
                effects_bypass: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
                user: None,
                effetune: std::sync::Arc::new(crate::effetune::EffetuneAudioSlot::default()),
                coordinator: std::sync::Arc::new(DspProcessingCoordinator::default()),
            },
            false,
        ));
        player.set_playing(true);
        player
            .audio
            .as_ref()
            .unwrap()
            .set_handoff_spawn_failure_for_test(true);
        player
            .audio
            .as_ref()
            .unwrap()
            .set_dsp_applicable_for_test(true);
        let ctx = egui::Context::default();
        player.tick(&ctx);
        assert_eq!(
            player.audio.as_ref().unwrap().handoff_attempts_for_test(),
            1
        );
        assert!(player.intent_playing());
        assert!(!player.audio.as_ref().unwrap().has_dsp_token());
        let serial_after_failure = player.current_seek_serial();
        for _ in 0..5 {
            player.tick(&ctx);
        }
        assert_eq!(
            player.audio.as_ref().unwrap().handoff_attempts_for_test(),
            1
        );
        assert_eq!(player.current_seek_serial(), serial_after_failure);

        player
            .audio
            .as_ref()
            .unwrap()
            .set_dsp_applicable_for_test(false);
        player.tick(&ctx);
        player
            .audio
            .as_ref()
            .unwrap()
            .set_dsp_applicable_for_test(true);
        player.tick(&ctx);
        assert_eq!(
            player.audio.as_ref().unwrap().handoff_attempts_for_test(),
            2
        );
        player.set_playing(true);
        assert_eq!(
            player.audio.as_ref().unwrap().handoff_attempts_for_test(),
            3
        );
    }

    #[cfg(windows)]
    #[test]
    fn changed_video_placement_cannot_be_ready_before_a_frame_is_owned() {
        assert!(super::presentation_prepare_must_wait_for_frame(
            true, false, false
        ));
        assert!(!super::presentation_prepare_must_wait_for_frame(
            true, true, false
        ));
        assert!(!super::presentation_prepare_must_wait_for_frame(
            false, false, false
        ));
        assert!(!super::presentation_prepare_must_wait_for_frame(
            true, false, true
        ));
        // Killing mutation: change !has_frame to has_frame in the prepare predicate.
    }

    /// キー入力の stale 判定は、この述語 1 つが担っている。
    ///
    /// App 側は裸の `NativeVideoWindowEvent` を受け取るので、ここを通した後では
    /// 「どの presenter 世代の window が出した event か」を問い直せない。以前は App 側で
    /// `GetAsyncKeyState` を代用判定にしていたが、それは早押しの本物も落としていた
    /// (backlog §1.124)。表で 3 通りを固定する。
    #[cfg(windows)]
    #[test]
    fn window_event_is_accepted_only_for_the_current_presenter_generation() {
        use crate::video::native_window::{
            NativeVideoKeyEvent, NativeVideoWindowEvent, NativeVideoWindowEventEnvelope,
            NativeVideoWindowSource,
        };

        let envelope = |epoch: u64, generation: u64| NativeVideoWindowEventEnvelope {
            sequence: 0,
            epoch,
            generation,
            source: NativeVideoWindowSource::Presenter,
            raise_diagnostic: None,
            event: NativeVideoWindowEvent::KeyDown(NativeVideoKeyEvent {
                receipt: crate::mouse_seek_debug::test_receipt(1),
                virtual_key: 0x7B,
                scan_code: 0x58,
                extended: false,
                shift: false,
                ctrl: false,
                alt: false,
                repeat: false,
            }),
            #[cfg(feature = "test-script")]
            smoke_metadata: None,
        };

        const CURRENT: u64 = 7;
        for (epoch, generation, accepted, label) in [
            (CURRENT, CURRENT, true, "current epoch and generation"),
            (CURRENT - 1, CURRENT, false, "pre-rebuild window"),
            (CURRENT, CURRENT - 1, false, "stale generation stamp"),
        ] {
            assert_eq!(
                super::window_event_belongs_to_generation(&envelope(epoch, generation), CURRENT),
                accepted,
                "{label}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn activation_1149_eaten_fact_is_ordered_and_forwarded_only_after_generation_gate() {
        use crate::video::native_window::{
            NativeVideoMouseActivationEvent, NativeVideoWindowEvent,
            NativeVideoWindowEventEnvelope, NativeVideoWindowSource,
        };
        let event = NativeVideoWindowEvent::MouseActivationEaten(NativeVideoMouseActivationEvent {
            receipt: crate::mouse_seek_debug::test_receipt(1149),
            owner: crate::video::native_window::test_mouse_input_owner(),
        });
        assert!(super::native_window_event_should_forward_to_app(
            &event, false
        ));
        assert!(
            super::native_output_event_latest_slot(&super::NativeVideoOutputEvent::Window(
                event.clone()
            ))
            .is_none()
        );
        for (epoch, generation, expected) in [(7, 7, true), (6, 7, false), (7, 6, false)] {
            let envelope = NativeVideoWindowEventEnvelope {
                sequence: 1,
                epoch,
                generation,
                source: NativeVideoWindowSource::Presenter,
                event: event.clone(),
                raise_diagnostic: None,
                #[cfg(feature = "test-script")]
                smoke_metadata: None,
            };
            assert_eq!(
                super::window_event_belongs_to_generation(&envelope, 7),
                expected
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn raw_xbutton_release_reaches_app_after_overlay_ownership_changes() {
        use crate::video::native_window::{
            NativeVideoMouseButton, NativeVideoMouseButtonEvent, NativeVideoMouseInputOwner,
            NativeVideoWindowEvent, NativeVideoWindowSource,
        };

        let event = |button, down| {
            NativeVideoWindowEvent::MouseButton(NativeVideoMouseButtonEvent {
                receipt: crate::mouse_seek_debug::test_receipt(81),
                owner: NativeVideoMouseInputOwner {
                    window_source: NativeVideoWindowSource::Presenter,
                    receiver_hwnd: 0x1234,
                    window_generation: 7,
                },
                button,
                down,
                double_click: false,
                x: 0,
                y: 0,
                shift: false,
                ctrl: false,
                #[cfg(feature = "test-script")]
                smoke_metadata: None,
            })
        };
        let extra_down = event(NativeVideoMouseButton::Extra1, true);
        let extra_up = event(NativeVideoMouseButton::Extra1, false);
        let left_up = event(NativeVideoMouseButton::Left, false);

        assert!(!super::native_window_event_should_forward_to_app(
            &extra_down,
            false
        ));
        assert!(super::native_window_event_should_forward_to_app(
            &extra_up, false
        ));
        assert!(!super::native_window_event_should_forward_to_app(
            &left_up, false
        ));
        assert!(
            super::native_output_event_latest_slot(&super::NativeVideoOutputEvent::Window(
                extra_up
            ))
            .is_none()
        );
    }

    #[cfg(windows)]
    fn video_scale_request(
        revision: u64,
        filter: crate::settings::VideoScaleFilter,
    ) -> super::VideoScaleSettingsRequest {
        super::VideoScaleSettingsRequest {
            identity: super::VideoScaleRequestIdentity {
                source_epoch: 11,
                revision,
            },
            filter,
            smoothing_percent: 25,
            anime4k_variant: None,
            origin: super::VideoScaleChangeOrigin::Key,
        }
    }

    #[cfg(windows)]
    #[test]
    fn desired_video_scale_request_applies_once_on_first_displayable_frame() {
        let mut state = super::SourceVideoScaleState::default();
        let request = video_scale_request(7, crate::settings::VideoScaleFilter::Sharp);

        state.replace_desired(request);
        assert_eq!(
            state.begin_preparing(11, false),
            Err(super::VideoScaleApplyRejectReason::NoFrame)
        );
        assert_eq!(state.begin_preparing(11, true), Ok(Some(request)));
        assert_eq!(state.mark_prepared(request.identity), Ok(request));
        assert_eq!(state.complete_prepared(request.identity), Ok(request));
        assert_eq!(state.begin_preparing(11, true), Ok(None));
    }

    #[cfg(windows)]
    #[test]
    fn later_desired_video_scale_request_supersedes_the_earlier_one() {
        let mut state = super::SourceVideoScaleState::default();
        let earlier = video_scale_request(7, crate::settings::VideoScaleFilter::Sharp);
        let later = video_scale_request(8, crate::settings::VideoScaleFilter::Nearest);

        state.replace_desired(earlier);
        state.replace_desired(later);

        assert_eq!(state.begin_preparing(11, true), Ok(Some(later)));
        assert_eq!(state.mark_prepared(later.identity), Ok(later));
        assert_eq!(state.complete_prepared(later.identity), Ok(later));
        assert_eq!(state.begin_preparing(11, true), Ok(None));
    }

    #[cfg(windows)]
    #[test]
    fn prepared_video_scale_request_is_dropped_with_its_source() {
        let mut state = super::SourceVideoScaleState::default();
        let request = video_scale_request(7, crate::settings::VideoScaleFilter::Anime);

        state.replace_desired(request);
        state.discard_source(11);
        assert_eq!(state.begin_preparing(12, true), Ok(None));

        state.replace_desired(request);
        assert_eq!(state.begin_preparing(11, true), Ok(Some(request)));
        assert_eq!(state.mark_prepared(request.identity), Ok(request));
        state.discard_source(11);

        assert_eq!(
            state.complete_prepared(request.identity),
            Err(super::VideoScaleApplyRejectReason::NoPrepared)
        );
        assert_eq!(state.begin_preparing(12, true), Ok(None));
    }

    #[cfg(windows)]
    #[test]
    fn geometry_change_invalidates_preparation_but_keeps_the_desired_selection() {
        let mut state = super::SourceVideoScaleState::default();
        let request = video_scale_request(8, crate::settings::VideoScaleFilter::Nearest);

        state.replace_desired(request);
        assert_eq!(state.begin_preparing(11, true), Ok(Some(request)));
        assert_eq!(state.mark_prepared(request.identity), Ok(request));

        assert!(state.invalidate_preparation_and_keep_desired());
        assert_eq!(state.begin_preparing(11, true), Ok(Some(request)));
    }

    #[cfg(windows)]
    #[test]
    fn publishing_a_request_only_enters_awaiting_frame_state() {
        let mut state = super::SourceVideoScaleState::default();
        let request = video_scale_request(9, crate::settings::VideoScaleFilter::Standard);

        state.replace_desired(request);

        assert!(matches!(
            state,
            super::SourceVideoScaleState::AwaitingFrame(value) if value == request
        ));
    }

    #[cfg(windows)]
    #[test]
    fn video_scale_feedback_uses_custom_or_unassigned_shortcuts() {
        use super::{
            VideoScaleChangeOrigin as O, VideoScaleFeedbackTransition as T,
            video_scale_feedback_toast,
        };
        for (ini, expected) in [("F13", Some("F13")), ("none", None)] {
            let keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[FsVideo]\nVideoScaleFilterNext = {ini}\n"
            ));
            let key = keymap.ui_chord_label(crate::keymap::KeyAction::VideoScaleFilterNext);
            assert_eq!(key.as_deref(), expected);
            for (transition, label) in [
                (T::Rejected, "切り替えを適用できませんでした"),
                (
                    T::Committed {
                        filter: crate::settings::VideoScaleFilter::Standard,
                        fallback: None,
                    },
                    "標準（補間あり）",
                ),
            ] {
                let text = video_scale_feedback_toast(key.as_deref(), O::Key, transition).unwrap();
                assert_eq!(
                    text,
                    expected
                        .map(|key| format!("[{key}: {label}]"))
                        .unwrap_or_else(|| label.to_owned())
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn video_scale_key_feedback_waits_for_commit_and_panel_stays_silent() {
        use super::{
            VideoScaleChangeOrigin, VideoScaleFeedbackTransition, video_scale_feedback_toast,
        };

        assert_eq!(
            video_scale_feedback_toast(
                Some("T"),
                VideoScaleChangeOrigin::Key,
                VideoScaleFeedbackTransition::Requested,
            ),
            None
        );
        assert_eq!(
            video_scale_feedback_toast(
                Some("T"),
                VideoScaleChangeOrigin::Panel,
                VideoScaleFeedbackTransition::Committed {
                    filter: crate::settings::VideoScaleFilter::Standard,
                    fallback: None,
                },
            ),
            None
        );
        assert_eq!(
            video_scale_feedback_toast(
                Some("T"),
                VideoScaleChangeOrigin::Key,
                VideoScaleFeedbackTransition::Committed {
                    filter: crate::settings::VideoScaleFilter::Standard,
                    fallback: None,
                },
            ),
            Some("[T: 標準（補間あり）]".to_string())
        );
    }

    #[cfg(windows)]
    #[test]
    fn video_scale_key_feedback_reports_fallback_and_rejected_commit() {
        use super::{
            VideoScaleChangeOrigin, VideoScaleFallbackNotice, VideoScaleFeedbackTransition,
            video_scale_feedback_toast,
        };

        let fallback = video_scale_feedback_toast(
            Some("T"),
            VideoScaleChangeOrigin::Key,
            VideoScaleFeedbackTransition::Committed {
                filter: crate::settings::VideoScaleFilter::Sharp,
                fallback: Some(VideoScaleFallbackNotice::DisplaySizeLimitExceeded {
                    requested_width: 7680,
                    requested_height: 4320,
                    max_dimension: 8192,
                    max_pixels: 16_777_216,
                }),
            },
        )
        .expect("key commit feedback");
        assert_eq!(
            fallback,
            "[T: シャープ拡大]\n(解像度が高いため動画フィルタ処理無効: 7680×4320 は上限 長辺 8192px 以下・総画素数 16777216px 以下の範囲外。「OS に任せる」で表示します)"
        );
        assert_eq!(
            video_scale_feedback_toast(
                Some("T"),
                VideoScaleChangeOrigin::Key,
                VideoScaleFeedbackTransition::Rejected,
            ),
            Some("[T: 切り替えを適用できませんでした]".to_string())
        );
    }

    #[cfg(windows)]
    #[test]
    fn video_anime4k_key_feedback_reports_standard_fallback_only_on_commit() {
        use super::{
            VideoAnime4kFallbackNotice, VideoScaleChangeOrigin, VideoScaleFallbackNotice,
            VideoScaleFeedbackTransition, video_scale_feedback_toast,
        };

        assert_eq!(
            video_scale_feedback_toast(
                Some("T"),
                VideoScaleChangeOrigin::Key,
                VideoScaleFeedbackTransition::Requested,
            ),
            None
        );
        assert_eq!(
            video_scale_feedback_toast(
                Some("T"),
                VideoScaleChangeOrigin::Key,
                VideoScaleFeedbackTransition::Committed {
                    filter: crate::settings::VideoScaleFilter::Anime,
                    fallback: Some(VideoScaleFallbackNotice::Anime4kStandard(
                        VideoAnime4kFallbackNotice::Fallback(
                            super::anime4k_policy::VideoAnime4kFallbackReason::MeasuredTooSlow {
                                predicted_us: 8_000,
                                budget_us: 6_667,
                            },
                        ),
                    )),
                },
            ),
            Some("[T: アニメ塗り拡大]\n(再生の余裕を確保するため「標準」で表示します)".to_string())
        );
    }

    #[test]
    fn video_tail_completion_waits_for_decode_channel_queue_and_in_flight_frame() {
        let clock = super::AvClock::new(
            1.0,
            std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
        );
        let (tx, rx) = crossbeam_channel::bounded(2);
        assert!(!super::complete_video_output_tail(&clock, &rx, 0, false));
        tx.send(test_video_frame(0, 1.0)).unwrap();
        clock.note_video_decoded_eos(0);
        assert!(!super::complete_video_output_tail(&clock, &rx, 0, false));
        let frame = rx.try_recv().unwrap();
        assert!(!super::complete_video_output_tail(&clock, &rx, 1, false));
        assert!(!super::complete_video_output_tail(&clock, &rx, 0, true));
        drop(frame);
        assert!(super::complete_video_output_tail(&clock, &rx, 0, false));
        assert!(clock.video_tail_complete());
        clock.request_seek(0.0);
        assert!(!super::complete_video_output_tail(&clock, &rx, 0, false));
    }

    #[test]
    fn headless_video_tail_completes_after_real_consumer_drains_last_frame() {
        let (tx, _route, _events, clock, displayed) =
            test_video_output_route(super::VideoOutputConsumer::RemoteHeadless, 2);
        tx.send(test_video_frame(0, 1.0)).unwrap();
        clock.note_video_decoded_eos(0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !clock.video_tail_complete() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(clock.video_tail_complete());
        assert_eq!(displayed.load(std::sync::atomic::Ordering::Acquire), 1);
    }

    #[test]
    fn headless_video_tail_tick_cannot_ack_while_real_consumer_is_held() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::Duration;

        let mut player = super::VideoPlayer::disconnected_for_test("headless-eos.mp4".into(), 0.0);
        let (video_tx, video_rx) = crossbeam_channel::bounded(1);
        // Hold the actual headless consumer before it receives the final frame.
        // Dropping the release sender also unblocks the worker if an assertion fails.
        let (release_tx, release_rx) = crossbeam_channel::bounded::<()>(0);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        let clock = Arc::clone(&player.clock);
        let events = player.engine_event_tx.clone();
        let displayed = Arc::clone(&player.displayed_frame_seq);
        let last_pts = Arc::clone(&player.last_displayed_pts_bits);
        let worker = std::thread::spawn(move || {
            if release_rx.recv().is_ok() {
                super::run_headless_video_output(
                    video_rx,
                    worker_stop,
                    Arc::new(AtomicBool::new(false)),
                    clock,
                    events,
                    displayed,
                    last_pts,
                );
            }
        });
        player.decode.video_rx = super::dummy_video_rx();
        player.video_output = super::VideoOutputState::RemoteHeadless(super::HeadlessVideoOutput {
            stop,
            worker: Some(worker),
        });
        video_tx.send(test_video_frame(0, 1.0)).unwrap();
        player.clock.note_video_decoded_eos(0);

        player.tick(&egui::Context::default());
        assert!(player.decode.video_rx.is_empty());
        assert_eq!(
            video_tx.len(),
            1,
            "real consumer still owns the final frame"
        );
        assert_eq!(player.displayed_frame_seq.load(Ordering::Acquire), 0);
        assert!(!player.clock.video_tail_complete());

        release_tx.send_timeout((), Duration::from_secs(5)).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !player.clock.video_tail_complete() && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(player.clock.video_tail_complete());
        assert_eq!(player.displayed_frame_seq.load(Ordering::Acquire), 1);
        assert_eq!(
            player.last_displayed_pts_bits.load(Ordering::Acquire),
            1.0_f64.to_bits()
        );
    }

    fn test_video_frame(epoch: u64, pts: f64) -> super::VideoFrame {
        super::VideoFrame {
            width: 1,
            height: 1,
            data: super::VideoFrameData::Cpu(vec![0; 4]),
            sar_num: 1,
            sar_den: 1,
            pts_secs: pts,
            seek_serial: epoch,
            orientation: crate::video::display_metadata::VideoOrientation::IDENTITY,
        }
    }

    fn test_video_output_route(
        consumer: super::VideoOutputConsumer,
        capacity: usize,
    ) -> (
        crossbeam_channel::Sender<super::VideoFrame>,
        super::VideoOutputRoute,
        crossbeam_channel::Receiver<super::EngineEvent>,
        std::sync::Arc<super::AvClock>,
        std::sync::Arc<std::sync::atomic::AtomicU64>,
    ) {
        let (video_tx, video_rx) = crossbeam_channel::bounded(capacity);
        let (raw_event_tx, event_rx) = crossbeam_channel::bounded(64);
        let event_tx = super::EngineEventSender::new(
            raw_event_tx,
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        let seek_serial = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let clock = std::sync::Arc::new(super::AvClock::new(1.0, seek_serial));
        let displayed = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let route = super::route_video_output(
            consumer,
            video_rx,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            std::sync::Arc::clone(&clock),
            event_tx,
            std::sync::Arc::clone(&displayed),
            std::sync::Arc::new(std::sync::atomic::AtomicU64::new(f64::NAN.to_bits())),
        );
        (video_tx, route, event_rx, clock, displayed)
    }

    fn verify_headless_queue_drain(
        video_tx: crossbeam_channel::Sender<super::VideoFrame>,
        event_rx: crossbeam_channel::Receiver<super::EngineEvent>,
        displayed: std::sync::Arc<std::sync::atomic::AtomicU64>,
    ) {
        send_headless_test_frames(&video_tx);
        assert_headless_first_frame_ready(&event_rx);
        wait_for_displayed_frames(&displayed, 64);
    }

    fn send_headless_test_frames(video_tx: &crossbeam_channel::Sender<super::VideoFrame>) {
        for frame in 0..64 {
            video_tx
                .send_timeout(
                    test_video_frame(0, frame as f64 / 60.0),
                    std::time::Duration::from_secs(1),
                )
                .unwrap();
        }
    }

    fn assert_headless_first_frame_ready(
        event_rx: &crossbeam_channel::Receiver<super::EngineEvent>,
    ) {
        assert!(matches!(
            event_rx.recv_timeout(std::time::Duration::from_secs(1)),
            Ok(super::EngineEvent::Decoder(
                super::engine::state::DecoderEvent::FirstFrameReady { epoch: 0, .. }
            ))
        ));
    }

    fn wait_for_displayed_frames(displayed: &std::sync::atomic::AtomicU64, expected: u64) {
        use std::sync::atomic::Ordering;

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while displayed.load(Ordering::Acquire) < expected && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(displayed.load(Ordering::Acquire), expected);
    }

    fn test_playing_engine(
        clock: std::sync::Arc<super::AvClock>,
        seek_serial: std::sync::Arc<std::sync::atomic::AtomicU64>,
    ) -> super::EngineActor {
        let mut engine = super::EngineActor::new(
            super::OpenOptions {
                autoplay: true,
                ..Default::default()
            },
            seek_serial,
            clock,
        );
        engine.begin_loading();
        engine.handle_decoder_event(super::engine::state::DecoderEvent::InfoReceived {
            epoch: 0,
            duration_secs: 120.0,
            has_audio: true,
            has_video: true,
        });
        engine.handle_decoder_event(super::engine::state::DecoderEvent::FirstFrameReady {
            epoch: 0,
            pts: 0.0,
        });
        engine.handle_audio_event(super::engine::state::AudioEvent::BufferReady {
            epoch: 0,
            pts: 0.0,
            wall_now: std::time::Instant::now(),
        });
        engine
    }

    fn headless_route_for_clock(
        clock: std::sync::Arc<super::AvClock>,
    ) -> (
        crossbeam_channel::Sender<super::VideoFrame>,
        super::VideoOutputRoute,
        crossbeam_channel::Receiver<super::EngineEvent>,
    ) {
        let (video_tx, video_rx) = crossbeam_channel::bounded(1);
        let (raw_event_tx, event_rx) = crossbeam_channel::bounded(8);
        let event_tx = super::EngineEventSender::new(
            raw_event_tx,
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        let route = super::route_video_output(
            super::VideoOutputConsumer::RemoteHeadless,
            video_rx,
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            clock,
            event_tx,
            std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            std::sync::Arc::new(std::sync::atomic::AtomicU64::new(f64::NAN.to_bits())),
        );
        (video_tx, route, event_rx)
    }

    #[test]
    fn presentation_output_keeps_the_decoder_receiver_for_existing_consumers() {
        let (video_tx, route, _, _, _) =
            test_video_output_route(super::VideoOutputConsumer::Presentation, 1);
        assert!(matches!(
            &route.state,
            super::VideoOutputState::Presentation
        ));
        assert!(route.init_error.is_none());

        video_tx.try_send(test_video_frame(0, 1.0)).unwrap();
        assert!(matches!(
            video_tx.try_send(test_video_frame(0, 2.0)),
            Err(crossbeam_channel::TrySendError::Full(_))
        ));
        assert_eq!(route.player_rx.recv().unwrap().pts_secs, 1.0);
    }

    #[test]
    fn remote_headless_output_continuously_releases_decoder_queue_capacity() {
        let (video_tx, route, event_rx, _, displayed) =
            test_video_output_route(super::VideoOutputConsumer::RemoteHeadless, 1);
        assert!(matches!(
            &route.state,
            super::VideoOutputState::RemoteHeadless(_)
        ));
        assert!(route.init_error.is_none());
        verify_headless_queue_drain(video_tx, event_rx, displayed);
    }

    #[test]
    fn remote_headless_output_follows_seek_epoch_started_after_consumer() {
        let (video_tx, route, event_rx, clock, displayed) =
            test_video_output_route(super::VideoOutputConsumer::RemoteHeadless, 1);
        assert!(matches!(
            &route.state,
            super::VideoOutputState::RemoteHeadless(_)
        ));

        clock.request_seek(20.0);
        let live_epoch = clock.current_seek_serial();
        assert_eq!(live_epoch, 1);
        video_tx.send(test_video_frame(0, 19.0)).unwrap();
        video_tx.send(test_video_frame(live_epoch, 20.0)).unwrap();

        assert!(matches!(
            event_rx.recv_timeout(std::time::Duration::from_secs(1)),
            Ok(super::EngineEvent::Decoder(
                super::engine::state::DecoderEvent::FirstFrameReady {
                    epoch: 1,
                    pts: 20.0,
                }
            ))
        ));
        wait_for_displayed_frames(&displayed, 1);
    }

    #[test]
    fn dropping_remote_headless_output_releases_its_decoder_receiver() {
        let (video_tx, route, _, _, _) =
            test_video_output_route(super::VideoOutputConsumer::RemoteHeadless, 1);
        drop(route);
        assert!(matches!(
            video_tx.try_send(test_video_frame(0, 0.0)),
            Err(crossbeam_channel::TrySendError::Disconnected(_))
        ));
    }

    #[test]
    fn remote_headless_first_frame_allows_seek_to_leave_seeking() {
        let seek_serial = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let clock = std::sync::Arc::new(super::AvClock::new(1.0, seek_serial.clone()));
        let mut engine = test_playing_engine(clock.clone(), seek_serial);
        assert_eq!(
            engine.published_state_code(),
            super::engine::actor::state_code::PLAYING
        );

        engine.apply_command(super::engine::actor::TransportCommand::SeekAbsolute {
            target_secs: 30.0,
        });
        let epoch = clock.current_seek_serial();
        assert_eq!(
            engine.published_state_code(),
            super::engine::actor::state_code::SEEKING
        );
        engine.handle_decoder_event(super::engine::state::DecoderEvent::SeekCompleted {
            epoch,
            actual_pts: 30.0,
        });

        let (video_tx, _route, event_rx) = headless_route_for_clock(clock.clone());
        video_tx.send(test_video_frame(epoch, 30.0)).unwrap();
        let event = event_rx
            .recv_timeout(std::time::Duration::from_secs(1))
            .unwrap();
        let super::EngineEvent::Decoder(event) = event else {
            panic!();
        };
        engine.handle_decoder_event(event);
        engine.handle_audio_event(super::engine::state::AudioEvent::BufferReady {
            epoch,
            pts: 30.0,
            wall_now: std::time::Instant::now(),
        });

        assert_eq!(
            engine.published_state_code(),
            super::engine::actor::state_code::PLAYING
        );
        assert!(clock.is_seeking());
        clock.clear_seek_target_override(epoch);
        assert!(!clock.is_seeking());
    }

    #[test]
    fn native_presenter_visibility_honors_hidden_startup_state() {
        let hidden =
            super::NativePresenterVisibility::new(super::NativeVideoInitialVisibility::Hidden);
        let visible =
            super::NativePresenterVisibility::new(super::NativeVideoInitialVisibility::Visible);
        assert!(hidden.is_hidden());
        assert!(!visible.is_hidden());
    }

    #[test]
    fn paused_visible_loop_refreshes_settled_resize_before_idling() {
        use super::VisibleVideoLoopAction::{ProcessFrames, RefreshSettledResizeThenIdle};

        assert_eq!(
            super::visible_video_loop_action(false, false, false, false),
            RefreshSettledResizeThenIdle
        );

        for state in [
            (true, false, false, false),
            (false, true, false, false),
            (false, false, true, false),
            (false, false, false, true),
        ] {
            assert_eq!(
                super::visible_video_loop_action(state.0, state.1, state.2, state.3),
                ProcessFrames,
                "state={state:?}"
            );
        }
    }

    #[test]
    fn video_grade_render_change_ignores_overlay_only_snapshot_fields() {
        let previous = crate::creative_lut::VideoGradeSnapshot::default();
        let mut next = crate::creative_lut::VideoGradeSnapshot::default();
        next.slots = vec![Some("renamed slot".to_string())].into();
        assert!(!super::video_grade_render_changed(&previous, &next));

        next.adjustments.brightness = 1.0;
        assert!(super::video_grade_render_changed(&previous, &next));
    }

    #[test]
    fn frame_presentation_new_visible_retires_previous_visible() {
        let mut state = super::FramePresentationState::Empty;
        assert!(state.replace_visible("first", 7).is_none());

        let displaced = state
            .replace_visible("second", 11)
            .expect("previous visible frame must be displaced");
        match displaced {
            super::DisplacedPresentation::Visible { frame, fence } => {
                assert_eq!(frame, "first");
                assert_eq!(fence, 7);
            }
            super::DisplacedPresentation::Hidden { .. } => {
                panic!("visible replacement must retire a visible frame")
            }
        }
        assert!(state.is_visible());
    }

    #[test]
    fn frame_presentation_visual_change_requests_only_visible_represent() {
        let mut state = super::FramePresentationState::Empty;
        assert!(!state.should_represent_for_visual_change(true));

        assert!(state.replace_hidden("hidden").is_none());
        assert!(state.is_hidden());
        assert!(!state.should_represent_for_visual_change(true));

        let _ = state.replace_visible("visible", 3);
        assert!(state.should_represent_for_visual_change(true));
    }

    #[test]
    fn frame_presentation_unchanged_visual_state_does_not_request_idle_present() {
        let mut state = super::FramePresentationState::Empty;
        assert!(state.replace_visible("visible", 5).is_none());
        assert!(!state.should_represent_for_visual_change(false));
    }

    #[test]
    fn frame_presentation_hide_preserves_frame_without_represent_request() {
        let mut state = super::FramePresentationState::Empty;
        assert!(state.replace_visible("visible", 13).is_none());

        state.hide();

        assert!(state.is_hidden());
        assert!(!state.should_represent_for_visual_change(true));
        assert_eq!(state.frame(), Some(&"visible"));
    }

    #[test]
    fn hidden_presenter_drains_decoder_channel_and_holds_latest_frame() {
        let mut paced_queue = std::collections::VecDeque::from([0, 1, 2, 3, 4, 5, 6, 7]);
        let (tx, rx) = crossbeam_channel::bounded(8);
        for frame in 8..16 {
            tx.try_send(frame).expect("fill decoder video channel");
        }
        let mut drained = Vec::new();

        assert_eq!(
            super::drain_hidden_available_frames(&mut paced_queue, &rx, &mut drained),
            16
        );
        assert!(paced_queue.is_empty());
        assert!(rx.is_empty());
        tx.try_send(16)
            .expect("hidden drain must release decoder channel capacity");

        let mut state = super::FramePresentationState::Empty;
        let mut displaced = Vec::new();
        for frame in drained {
            if let Some(previous) = state.replace_hidden(frame) {
                match previous {
                    super::DisplacedPresentation::Hidden { frame } => displaced.push(frame),
                    super::DisplacedPresentation::Visible { .. } => {
                        panic!("hidden burst must not create visible presentation ownership")
                    }
                }
            }
        }
        assert_eq!(state.frame(), Some(&15));
        assert_eq!(displaced, (0..15).collect::<Vec<_>>());
        assert!(state.mark_current_visible(19));
        assert!(state.is_visible());
        assert_eq!(state.visible_frame(), Some(&15));
    }

    #[test]
    fn audio_mode_eof_freeze_does_not_exceed_known_duration() {
        let overrun_clock = 273.0;
        let duration = 264.0;

        assert_eq!(
            super::eof_freeze_position(Some(duration), overrun_clock),
            duration
        );
        assert!(
            super::eof_freeze_position(Some(duration), overrun_clock) <= duration,
            "native EOF must freeze the position display at the media duration"
        );
    }

    #[test]
    fn frame_presentation_failed_prime_keeps_visible_fallback() {
        let mut state = super::FramePresentationState::Empty;
        assert!(state.replace_visible("paused", 17).is_none());

        assert_eq!(state.frame(), Some(&"paused"));
        assert!(state.is_visible());
        assert_eq!(state.visible_frame(), Some(&"paused"));
    }

    #[cfg(windows)]
    #[test]
    fn child_presenter_focus_requires_activation() {
        assert!(super::native_child_should_set_focus(
            super::NativeVideoPlacement::DetachedViewerChild,
            true
        ));
        assert!(!super::native_child_should_set_focus(
            super::NativeVideoPlacement::DetachedViewerChild,
            false
        ));
        assert!(!super::native_child_should_set_focus(
            super::NativeVideoPlacement::FullscreenBorderless,
            true
        ));
    }

    #[cfg(windows)]
    #[test]
    fn native_video_placement_mapping_is_exhaustive() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum ExpectedMode {
            Child,
            Borderless,
            WindowedAt,
        }

        let rect = windows::Win32::Foundation::RECT {
            left: 11,
            top: 22,
            right: 333,
            bottom: 444,
        };
        let owner_hwnd = 0x1234_u64;
        for placement in [
            super::NativeVideoPlacement::MainWindowChild,
            super::NativeVideoPlacement::FullscreenBorderless,
            super::NativeVideoPlacement::DetachedViewerChild,
            super::NativeVideoPlacement::DetachedWindow,
        ] {
            // Exhaustive match: placement 追加時はこの test 自体が compile error になる。
            let (expected_mode, expected_owner, expected_hud) = match placement {
                super::NativeVideoPlacement::MainWindowChild => {
                    (ExpectedMode::Child, owner_hwnd, false)
                }
                super::NativeVideoPlacement::FullscreenBorderless => {
                    (ExpectedMode::Borderless, owner_hwnd, true)
                }
                super::NativeVideoPlacement::DetachedViewerChild => {
                    (ExpectedMode::Child, owner_hwnd, false)
                }
                super::NativeVideoPlacement::DetachedWindow => (ExpectedMode::WindowedAt, 0, false),
            };

            let actual_mode = match super::native_window_mode_for_placement(placement, rect) {
                super::native_window::NativeVideoWindowMode::Child { rect: actual } => {
                    assert_eq!(
                        (actual.left, actual.top, actual.right, actual.bottom),
                        (rect.left, rect.top, rect.right, rect.bottom)
                    );
                    ExpectedMode::Child
                }
                super::native_window::NativeVideoWindowMode::Borderless { rect: actual } => {
                    assert_eq!(
                        (actual.left, actual.top, actual.right, actual.bottom),
                        (rect.left, rect.top, rect.right, rect.bottom)
                    );
                    ExpectedMode::Borderless
                }
                super::native_window::NativeVideoWindowMode::WindowedAt { rect: actual } => {
                    assert_eq!(
                        (actual.left, actual.top, actual.right, actual.bottom),
                        (rect.left, rect.top, rect.right, rect.bottom)
                    );
                    ExpectedMode::WindowedAt
                }
                super::native_window::NativeVideoWindowMode::Windowed { .. } => {
                    panic!("placement mapping must not select legacy Windowed mode")
                }
            };
            assert_eq!(actual_mode, expected_mode, "placement={placement:?}");
            assert_eq!(
                super::native_window_owner_for_placement(owner_hwnd, placement),
                expected_owner,
                "placement={placement:?}"
            );
            assert_eq!(
                super::native_hud_overlay_enabled_for_values(true, placement, false),
                expected_hud,
                "placement={placement:?}"
            );
            assert!(!super::native_hud_overlay_enabled_for_values(
                false, placement, false
            ));
            assert!(!super::native_hud_overlay_enabled_for_values(
                true, placement, true
            ));
        }
    }

    #[cfg(windows)]
    #[test]
    fn native_video_canvas_color_transport_preserves_asymmetric_rgb_and_deduplicates() {
        let color = [17, 34, 201];
        let packed = super::pack_native_video_canvas_color(color);
        assert_eq!(super::unpack_native_video_canvas_color(packed), color);

        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_command_bus(8, std::sync::Arc::clone(&fault));
        tx.send(super::NativeVideoOutputCommand::SetVideoCanvasColor { color: [1, 2, 3] })
            .unwrap();
        tx.send(super::NativeVideoOutputCommand::SetVideoCanvasColor { color })
            .unwrap();
        let commands = rx.drain();
        assert_eq!(commands.len(), 1);
        assert!(matches!(
            commands[0],
            super::NativeVideoOutputCommand::SetVideoCanvasColor { color: actual } if actual == color
        ));
        assert!(fault.snapshot().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn disconnected_native_output_tracks_the_latest_canvas_color_without_gpu_work() {
        let output = super::NativeVideoOutput::disconnected_for_test();
        assert_eq!(output.video_canvas_color_for_test(), [0, 0, 0]);
        output.set_video_canvas_color([17, 34, 201]);
        assert_eq!(output.video_canvas_color_for_test(), [17, 34, 201]);
        output.set_video_canvas_color([17, 34, 201]);
        assert_eq!(output.video_canvas_color_for_test(), [17, 34, 201]);
    }

    #[cfg(windows)]
    #[test]
    fn hud_raise_command_records_issued_replaced_and_exact_epoch_before_coalesce() {
        use std::sync::{Arc, atomic::Ordering};

        let fault = Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_command_bus_with_diagnostics(4, Arc::clone(&fault), true);
        for epoch in [7, 8, 8] {
            tx.send(super::NativeVideoOutputCommand::RaiseHudToTop {
                diagnostic: Some(super::native_window::NativeRaiseSample {
                    epoch,
                    observed_us: epoch * 100,
                    ..Default::default()
                }),
            })
            .unwrap();
        }
        let records: Vec<_> = tx
            .shared
            .raise_diagnostics
            .as_ref()
            .unwrap()
            .rx
            .try_iter()
            .collect();
        assert_eq!(records.iter().filter(|(_, replaced)| !replaced).count(), 3);
        assert_eq!(records.iter().filter(|(_, replaced)| *replaced).count(), 2);
        assert_eq!(
            records
                .iter()
                .filter(|(_, replaced)| *replaced)
                .map(|(sample, _)| sample.epoch)
                .collect::<Vec<_>>(),
            [7, 8]
        );
        let commands = rx.drain();
        assert_eq!(commands.len(), 1);
        assert!(
            matches!(&commands[0],super::NativeVideoOutputCommand::RaiseHudToTop {diagnostic:Some(sample)} if sample.epoch==8 && sample.sequence==3 && sample.observed_us==800)
        );
        for _ in 0..300 {
            tx.send(super::NativeVideoOutputCommand::RaiseHudToTop {
                diagnostic: Some(Default::default()),
            })
            .unwrap();
        }
        assert!(
            tx.shared
                .raise_diagnostics
                .as_ref()
                .unwrap()
                .dropped
                .load(Ordering::Relaxed)
                > 0
        );
        assert!(
            fault.snapshot().is_empty(),
            "diagnostic loss cannot quarantine a product session"
        );
        let (off, _) = super::native_command_bus_with_diagnostics(4, fault, false);
        assert!(
            off.shared.raise_diagnostics.is_none(),
            "OFF must allocate no diagnostic channel"
        );
    }

    #[test]
    fn native_command_bus_coalesces_hud_state_and_keeps_actions_lossless() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_command_bus(8, std::sync::Arc::clone(&fault));
        tx.send(super::NativeVideoOutputCommand::SetChecked { checked: false })
            .unwrap();
        tx.send(super::NativeVideoOutputCommand::ShowToast {
            text: "first".to_string(),
            kind: crate::feedback::FeedbackKind::Info,
            centered: false,
            linger: None,
        })
        .unwrap();
        tx.send(super::NativeVideoOutputCommand::SetChecked { checked: true })
            .unwrap();
        tx.send(super::NativeVideoOutputCommand::ShowToast {
            text: "second".to_string(),
            kind: crate::feedback::FeedbackKind::Info,
            centered: false,
            linger: None,
        })
        .unwrap();

        let commands = rx.drain();
        assert_eq!(commands.len(), 3);
        assert!(matches!(
            commands[0],
            super::NativeVideoOutputCommand::ShowToast { ref text, .. } if text == "first"
        ));
        assert!(matches!(
            commands[1],
            super::NativeVideoOutputCommand::SetChecked { checked: true }
        ));
        assert!(matches!(
            commands[2],
            super::NativeVideoOutputCommand::ShowToast { ref text, .. } if text == "second"
        ));
        assert!(fault.snapshot().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn native_channel_fault_output_sender_records_full_disconnect_and_all_poison_paths() {
        use super::native_channel_fault::{
            NativeChannelFaultKind as Kind, NativeChannelFaults, NativeChannelRoute as Route,
        };
        use std::sync::Arc;
        let faults = Arc::new(NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            1,
            Arc::clone(&faults),
            Arc::new(super::VideoUiWake::default()),
        );
        tx.send(1, super::NativeVideoOutputEvent::Seek { target_secs: 1.0 });
        tx.send(1, super::NativeVideoOutputEvent::Seek { target_secs: 2.0 });
        assert!(faults.take().contains(Route::OutputEvent, Kind::Overflow));
        drop(rx);
        tx.send(1, super::NativeVideoOutputEvent::Seek { target_secs: 3.0 });
        let fault = faults.take();
        assert!(fault.contains(Route::OutputEvent, Kind::Disconnected));
        assert!(!fault.contains(Route::OutputEvent, Kind::Overflow));

        let (tx, rx) = super::native_output_event_bus(
            1,
            Arc::clone(&faults),
            Arc::new(super::VideoUiWake::default()),
        );
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = tx.shared.latest.lock().unwrap();
            panic!("poison output latest slot for test");
        }));
        tx.send(
            1,
            super::NativeVideoOutputEvent::OverlayInputRouting(Default::default()),
        );
        assert!(faults.take().contains(Route::OutputEvent, Kind::Poisoned));
        let _ = rx.drain();
        assert!(faults.take().contains(Route::OutputEvent, Kind::Poisoned));
        assert!(
            tx.publish_seek_strip_presentation(
                1,
                super::seek_strip::SeekStripPresentationEvent::Hidden(
                    super::seek_strip::SeekStripSessionEventStamp {
                        session_id: super::seek_strip::SeekStripSessionId(1),
                        generation: 1
                    }
                )
            )
            .is_err()
        );
        assert!(faults.take().contains(Route::OutputEvent, Kind::Poisoned));
    }

    #[cfg(windows)]
    #[test]
    fn native_channel_fault_command_sender_and_receiver_record_exact_reasons() {
        use super::native_channel_fault::{
            NativeChannelFaultKind as Kind, NativeChannelFaults, NativeChannelRoute as Route,
        };
        use std::sync::Arc;
        let faults = Arc::new(NativeChannelFaults::default());
        let (tx, rx) = super::native_command_bus(1, Arc::clone(&faults));
        tx.send(super::NativeVideoOutputCommand::ShowToast {
            text: "first".into(),
            kind: crate::feedback::FeedbackKind::Info,
            centered: false,
            linger: None,
        })
        .unwrap();
        assert!(
            tx.send(super::NativeVideoOutputCommand::ShowToast {
                text: "full".into(),
                kind: crate::feedback::FeedbackKind::Info,
                centered: false,
                linger: None,
            })
            .is_err()
        );
        assert!(faults.take().contains(Route::Command, Kind::Overflow));
        drop(rx);
        assert!(
            tx.send(super::NativeVideoOutputCommand::ShowToast {
                text: "closed".into(),
                kind: crate::feedback::FeedbackKind::Info,
                centered: false,
                linger: None,
            })
            .is_err()
        );
        let fault = faults.take();
        assert!(fault.contains(Route::Command, Kind::Disconnected));
        assert!(!fault.contains(Route::Command, Kind::Overflow));

        let (tx, rx) = super::native_command_bus(1, Arc::clone(&faults));
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = tx.shared.latest.lock().unwrap();
            panic!("poison command latest slot for test");
        }));
        let _ = tx.send(super::NativeVideoOutputCommand::SetChecked { checked: true });
        assert!(faults.take().contains(Route::Command, Kind::Poisoned));
        let _ = rx.drain();
        assert!(faults.take().contains(Route::Command, Kind::Poisoned));
    }

    #[cfg(windows)]
    #[test]
    fn native_output_event_bus_coalesces_mouse_and_keeps_key_lossless() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            8,
            std::sync::Arc::clone(&fault),
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        tx.send(
            9,
            super::NativeVideoOutputEvent::Window(
                crate::video::native_window::NativeVideoWindowEvent::MouseMove(
                    crate::video::native_window::NativeVideoMouseEvent {
                        x: 1,
                        y: 2,
                        shift: false,
                        ctrl: false,
                    },
                ),
            ),
        );
        tx.send(
            9,
            super::NativeVideoOutputEvent::Window(
                crate::video::native_window::NativeVideoWindowEvent::MouseMove(
                    crate::video::native_window::NativeVideoMouseEvent {
                        x: 30,
                        y: 40,
                        shift: false,
                        ctrl: false,
                    },
                ),
            ),
        );
        tx.send(
            9,
            super::NativeVideoOutputEvent::Window(
                crate::video::native_window::NativeVideoWindowEvent::KeyDown(
                    crate::video::native_window::NativeVideoKeyEvent {
                        receipt: crate::mouse_seek_debug::test_receipt(1),
                        virtual_key: 0x41,
                        scan_code: 0,
                        extended: false,
                        shift: false,
                        ctrl: false,
                        alt: false,
                        repeat: false,
                    },
                ),
            ),
        );

        let events = rx.drain();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            &events[0].event,
            super::NativeVideoOutputEvent::Window(
                crate::video::native_window::NativeVideoWindowEvent::MouseMove(mouse)
            ) if mouse.x == 30 && mouse.y == 40
        ));
        assert!(matches!(
            events[1].event,
            super::NativeVideoOutputEvent::Window(
                crate::video::native_window::NativeVideoWindowEvent::KeyDown(_)
            )
        ));
        assert!(fault.snapshot().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn seek_strip_presented_snapshot_coalesces_visibility_and_window_atomically() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            8,
            std::sync::Arc::clone(&fault),
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        let render_stamp = crate::video::seek_strip::SeekStripRenderStamp {
            session_id: crate::video::seek_strip::SeekStripSessionId(5),
            layout_revision: crate::video::seek_strip::SeekStripLayoutRevision(2),
        };
        let visible =
            |visible_count| crate::video::seek_strip::SeekStripPresentationEvent::Visible {
                stamp: render_stamp.session_at_generation(3),
                window: Some(crate::video::seek_strip::SeekStripWindowEvent {
                    center: crate::video::seek_strip::SeekStripCenter::Thumbnails {
                        center_index: (visible_count as f64 - 1.0) / 2.0,
                    },
                    visible_count,
                    pixel_width: 1280,
                    pixel_height: 104,
                    stamp: render_stamp.at_generation(3),
                }),
            };
        let hidden = crate::video::seek_strip::SeekStripPresentationEvent::Hidden(
            render_stamp.session_at_generation(3),
        );

        // If App has not drained yet, a later successful Hidden present replaces both Visible and
        // its RequestWindow. The renderer clears its dedup baseline on Hidden, so the next Visible
        // can publish the geometry again.
        tx.publish_seek_strip_presentation(13, visible(17)).unwrap();
        tx.publish_seek_strip_presentation(13, hidden).unwrap();
        let events = rx.drain();
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0].event,
            super::NativeVideoOutputEvent::SeekStripPresentation(
                crate::video::seek_strip::SeekStripPresentationEvent::Hidden(_)
            )
        ));

        // Conversely, Hidden followed by a successful Visible present delivers one compound
        // snapshot. There is no interval in which App can observe Visible without its final width.
        tx.publish_seek_strip_presentation(13, hidden).unwrap();
        tx.publish_seek_strip_presentation(13, visible(17)).unwrap();
        let events = rx.drain();
        assert_eq!(events.len(), 1);
        assert!(matches!(
            events[0].event,
            super::NativeVideoOutputEvent::SeekStripPresentation(
                crate::video::seek_strip::SeekStripPresentationEvent::Visible {
                    window: Some(crate::video::seek_strip::SeekStripWindowEvent {
                        visible_count: 17,
                        ..
                    }),
                    ..
                }
            )
        ));

        // PlacementCommitted remains lossless and drains independently before a candidate's
        // compound snapshot is released at its exact Retire acknowledgement.
        tx.send(
            13,
            super::NativeVideoOutputEvent::PlacementCommitted {
                request_id: 9,
                placement: super::NativeVideoPlacement::FullscreenBorderless,
                generation: 3,
            },
        );
        let committed = rx.drain();
        assert_eq!(committed.len(), 1);
        assert!(matches!(
            committed[0].event,
            super::NativeVideoOutputEvent::PlacementCommitted { generation: 3, .. }
        ));

        assert!(fault.snapshot().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn candidate_strip_passive_output_is_released_only_by_the_exact_retire_ack() {
        assert!(
            !super::placement_control_releases_candidate_seek_strip_passive(
                &super::PlacementTransitionControl::Commit,
            )
        );
        assert!(
            !super::placement_control_releases_candidate_seek_strip_passive(
                &super::PlacementTransitionControl::Abort,
            )
        );
        assert!(
            super::placement_control_releases_candidate_seek_strip_passive(
                &super::PlacementTransitionControl::Retire,
            )
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_normal_wheel_command_conversions_preserve_alt_delta_and_source_epoch() {
        for alt in [false, true] {
            for delta in [-120, 120] {
                let fault = std::sync::Arc::new(
                    crate::video::native_channel_fault::NativeChannelFaults::default(),
                );
                let (tx, rx) = super::native_output_event_bus(
                    8,
                    fault,
                    std::sync::Arc::new(super::VideoUiWake::default()),
                );
                super::send_native_overlay_command(
                    &tx,
                    41,
                    31,
                    crate::video::native_presenter::NativeOverlayCommand::NormalWheel {
                        delta,
                        alt,
                    },
                );
                let events = rx.drain();
                assert_eq!(events.len(), 1);
                assert_eq!(events[0].source_epoch, 41);
                assert!(matches!(events[0].event,
                    super::NativeVideoOutputEvent::NormalWheel { delta: actual_delta, alt: actual_alt }
                        if actual_delta == delta && actual_alt == alt));
            }
        }
        // The presenter loop requires HWND/GPU. Check its second conversion's wiring,
        // following the existing detached-toggle transport regression below.
        let source = include_str!("mod.rs");
        let arm = source
            .split_once("crate::video::native_presenter::NativeOverlayCommand::NormalWheel {")
            .unwrap()
            .1
            .split_once("crate::video::native_presenter::NativeOverlayCommand::TileColumnsDelta {")
            .unwrap()
            .0;
        assert!(arm.contains("delta,"));
        assert!(arm.contains("alt,"));
        assert!(arm.contains("send_native_output_event("));
        assert!(arm.contains("&ui_event_tx,"));
        assert!(arm.contains("event_epoch,"));
        assert!(arm.contains("NativeVideoOutputEvent::NormalWheel { delta, alt },"));
    }

    #[cfg(windows)]
    #[test]
    fn native_detached_toggle_command_conversions_keep_source_epoch() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            8,
            fault,
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        super::send_native_overlay_command(
            &tx,
            41,
            31,
            crate::video::native_presenter::NativeOverlayCommand::ToggleDetachedViewerMode,
        );
        let events = rx.drain();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].source_epoch, 41);
        assert!(matches!(
            events[0].event,
            super::NativeVideoOutputEvent::ToggleDetachedViewerMode
        ));
        // presenter loopはHWND/GPUを必要とする。専用match腕が同じepoch付き送信へ
        // 接続されることを配線のsource検査で補い、実機の動作検証とは区別する。
        let source = include_str!("mod.rs");
        let arm = source.split_once("crate::video::native_presenter::NativeOverlayCommand::ToggleDetachedViewerMode => {")
            .unwrap().1.split_once("crate::video::native_presenter::NativeOverlayCommand::SetVst3PanelVisible").unwrap().0;
        assert!(arm.contains("send_native_output_event("));
        assert!(arm.contains("&ui_event_tx,"));
        assert!(arm.contains("event_epoch,"));
        assert!(arm.contains("NativeVideoOutputEvent::ToggleDetachedViewerMode,"));
    }

    #[cfg(windows)]
    #[test]
    fn display_mirror_1039_native_overlay_command_preserves_source_epoch() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            8,
            fault,
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        super::send_native_overlay_command(
            &tx,
            41,
            31,
            crate::video::native_presenter::NativeOverlayCommand::ToggleDisplayMirror,
        );
        let events = rx.drain();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].source_epoch, 41);
        assert!(matches!(
            events[0].event,
            super::NativeVideoOutputEvent::ToggleDisplayMirror
        ));
    }

    #[cfg(windows)]
    #[test]
    fn native_strip_config_commands_preserve_the_full_expected_layout_stamp() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            8,
            std::sync::Arc::clone(&fault),
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        let render_stamp = crate::video::seek_strip::SeekStripRenderStamp {
            session_id: crate::video::seek_strip::SeekStripSessionId(17),
            layout_revision: crate::video::seek_strip::SeekStripLayoutRevision(23),
        };
        let expected = render_stamp.at_generation(31);

        super::send_native_overlay_command(
            &tx,
            41,
            31,
            crate::video::native_presenter::NativeOverlayCommand::SetSeekStripView {
                view: crate::video::seek_strip_layout::SeekStripView::Hidden,
                expected: Some(render_stamp),
            },
        );
        super::send_native_overlay_command(
            &tx,
            41,
            31,
            crate::video::native_presenter::NativeOverlayCommand::SetSeekStripHeight {
                height: crate::video::seek_strip_layout::SeekStripHeight::Large,
                expected: Some(render_stamp),
            },
        );
        super::send_native_overlay_command(
            &tx,
            41,
            31,
            crate::video::native_presenter::NativeOverlayCommand::SetSeekPreviewSize {
                size: crate::settings::VideoSeekPreviewSize::Medium,
                expected: Some(render_stamp),
            },
        );
        super::send_native_overlay_command(
            &tx,
            41,
            31,
            crate::video::native_presenter::NativeOverlayCommand::StepSeekStripRange {
                steps: vec![crate::video::seek_strip::SeekStripRangeStep::Narrower],
                stamp: render_stamp,
            },
        );
        super::send_native_overlay_command(
            &tx,
            41,
            31,
            crate::video::native_presenter::NativeOverlayCommand::ToggleSeekStripLock {
                expected: Some(render_stamp),
            },
        );

        let events = rx.drain();
        assert_eq!(events.len(), 5);
        assert!(matches!(
            events[0].event,
            super::NativeVideoOutputEvent::SetSeekStripView {
                generation: 31,
                expected: Some(actual),
                ..
            } if actual == expected
        ));
        assert!(matches!(
            events[1].event,
            super::NativeVideoOutputEvent::SetSeekStripHeight {
                generation: 31,
                expected: Some(actual),
                ..
            } if actual == expected
        ));
        assert!(matches!(
            events[2].event,
            super::NativeVideoOutputEvent::SetSeekPreviewSize {
                size: crate::settings::VideoSeekPreviewSize::Medium,
                generation: 31,
                expected: Some(actual),
            } if actual == expected
        ));
        assert!(matches!(
            events[3].event,
            super::NativeVideoOutputEvent::StepSeekStripRange {
                stamp: actual,
                ..
            } if actual == expected
        ));
        assert!(matches!(
            events[4].event,
            super::NativeVideoOutputEvent::ToggleSeekStripLock {
                generation: 31,
                expected: Some(actual),
            } if actual == expected
        ));
        assert!(fault.snapshot().is_empty());
    }

    #[cfg(all(windows, feature = "test-script"))]
    #[test]
    fn native_output_event_bus_keeps_exact_button_dispatch_on_existing_toggle_variant() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            8,
            std::sync::Arc::clone(&fault),
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        let dispatch = crate::video::native_ui_smoke::button_dispatch_metadata_for_test(51, 52);
        tx.send(10, super::NativeVideoOutputEvent::TogglePanorama);
        tx.send_with_ui_smoke_button_dispatch(
            11,
            super::NativeVideoOutputEvent::TogglePanorama,
            dispatch,
        );

        let events = rx.drain();
        assert_eq!(events.len(), 2);
        assert!(matches!(
            events[0].event,
            super::NativeVideoOutputEvent::TogglePanorama
        ));
        assert_eq!(events[0].ui_smoke_button_dispatch, None);
        assert!(matches!(
            events[1].event,
            super::NativeVideoOutputEvent::TogglePanorama
        ));
        assert_eq!(events[1].source_epoch, 11);
        assert_eq!(events[1].ui_smoke_button_dispatch, Some(dispatch));
        assert!(fault.snapshot().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn native_output_consumes_overlay_routing_as_latest_observation_snapshot() {
        let (output, tx) = super::NativeVideoOutput::disconnected_for_test_with_event_sender(
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        let focused = crate::video::native_presenter::NativeOverlayInputRouting {
            wants_keyboard_input: true,
            ..Default::default()
        };
        tx.send(
            1,
            super::NativeVideoOutputEvent::OverlayInputRouting(focused),
        );

        assert!(output.drain_events().is_empty());
        assert!(output.overlay_input_routing_snapshot().wants_keyboard_input);

        tx.send(
            1,
            super::NativeVideoOutputEvent::OverlayInputRouting(Default::default()),
        );
        assert!(output.drain_events().is_empty());
        assert!(!output.overlay_input_routing_snapshot().wants_keyboard_input);
    }

    #[cfg(windows)]
    #[test]
    fn panorama_projection_selection_preserves_mode_through_overlay_event_routing() {
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, rx) = super::native_output_event_bus(
            8,
            std::sync::Arc::clone(&fault),
            std::sync::Arc::new(super::VideoUiWake::default()),
        );
        super::send_native_overlay_command(
            &tx,
            41,
            7,
            crate::video::native_presenter::NativeOverlayCommand::SetPanoramaProjection(
                crate::panorama::PanoProjection::Equidistant,
            ),
        );

        let events = rx.drain();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].source_epoch, 41);
        assert!(matches!(
            events[0].event,
            super::NativeVideoOutputEvent::SetPanoramaProjection(
                crate::panorama::PanoProjection::Equidistant
            )
        ));
        assert!(fault.snapshot().is_empty());
    }

    #[test]
    fn frame_step_interval_uses_average_fps() {
        let step = super::frame_step_interval_secs(60.0);
        assert!((step - (1.0 / 60.0)).abs() < 1.0e-9);
    }

    #[test]
    fn frame_step_interval_falls_back_to_30fps() {
        let step = super::frame_step_interval_secs(0.0);
        assert!((step - (1.0 / 30.0)).abs() < 1.0e-9);
    }

    #[test]
    fn frame_step_seek_start_uses_near_base_target_for_backward() {
        let backward = super::frame_step_seek_start_secs(10.0, 60.0, -1);
        let expected_backward = 10.0 - (1.0 / 60.0) * 1.25;
        assert!((backward - expected_backward).abs() < 1.0e-9);

        let forward = super::frame_step_seek_start_secs(10.0, 60.0, 1);
        assert!(backward > forward);
        assert!(forward >= 9.0);
    }

    #[test]
    fn frame_step_base_prefers_pending_target() {
        let base = super::frame_step_base_secs(Some(10.0), Some(20.0), 30.0);
        assert!((base - 10.0).abs() < 1.0e-9);
    }

    #[test]
    fn frame_step_base_falls_back_to_displayed_then_position() {
        let displayed = super::frame_step_base_secs(None, Some(20.0), 30.0);
        assert!((displayed - 20.0).abs() < 1.0e-9);
        let position = super::frame_step_base_secs(None, None, 30.0);
        assert!((position - 30.0).abs() < 1.0e-9);
    }

    #[test]
    fn frame_step_waits_until_issued_seek_is_displayed() {
        assert!(super::frame_step_waiting_for_display(Some(10.0), 42, 42));
        assert!(!super::frame_step_waiting_for_display(Some(10.0), 42, 43));
    }

    #[test]
    fn frame_step_wait_gate_ignores_empty_pending_target() {
        assert!(!super::frame_step_waiting_for_display(None, 42, 42));
        assert!(!super::frame_step_waiting_for_display(
            Some(10.0),
            super::FRAME_STEP_NO_PENDING_SEQ,
            42
        ));
    }

    #[test]
    fn user_seek_coalesce_waits_while_seek_has_not_displayed() {
        let now = std::time::Instant::now();
        let state = super::UserSeekCoalesceState {
            pending_target_secs: Some(12.0),
            last_issued: Some(super::IssuedUserSeek {
                target_secs: 10.0,
                serial: 1,
                at: now,
                displayed_seq: 7,
            }),
        };
        assert!(!super::user_seek_ready_to_issue(&state, true, 7, now));
    }

    #[test]
    fn user_seek_coalesce_keeps_initial_display_gate_for_external_seek() {
        let state = super::UserSeekCoalesceState::default();
        let now = std::time::Instant::now();
        assert!(!super::user_seek_ready_to_issue(&state, true, 0, now));
        assert!(super::user_seek_ready_to_issue(&state, true, 1, now));
    }

    #[test]
    fn user_seek_coalesce_allows_next_after_first_frame_or_timeout() {
        let now = std::time::Instant::now();
        let state = super::UserSeekCoalesceState {
            pending_target_secs: Some(12.0),
            last_issued: Some(super::IssuedUserSeek {
                target_secs: 10.0,
                serial: 1,
                at: now - super::USER_SEEK_REISSUE_AFTER,
                displayed_seq: 7,
            }),
        };
        assert!(super::user_seek_ready_to_issue(&state, true, 8, now));
        assert!(super::user_seek_ready_to_issue(&state, true, 7, now));
    }

    #[test]
    fn remote_streaming_seek_never_defers_the_seek_serial() {
        let player =
            super::VideoPlayer::disconnected_for_test(std::path::PathBuf::from("fixture.mp4"), 0.0);
        let initial = player.current_seek_serial();
        player.seek_for_remote_streaming(10.0);
        let first = player.current_seek_serial();
        player.seek_for_remote_streaming(20.0);
        let second = player.current_seek_serial();
        assert!(first > initial);
        assert!(second > first);
    }

    #[cfg(windows)]
    fn repaint_probe() -> (
        egui::Context,
        std::sync::Arc<std::sync::Mutex<Vec<egui::RequestRepaintInfo>>>,
    ) {
        let ctx = egui::Context::default();
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let requests_cb = std::sync::Arc::clone(&requests);
        ctx.set_request_repaint_callback(move |info| requests_cb.lock().unwrap().push(info));
        (ctx, requests)
    }

    #[cfg(windows)]
    #[test]
    fn native_output_event_send_wakes_root_viewport() {
        let (ctx, requests) = repaint_probe();
        let wake = std::sync::Arc::new(super::VideoUiWake::default());
        wake.bind_egui_context(&ctx);
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, _rx) = super::native_output_event_bus(8, fault, wake);

        tx.send(
            3,
            super::NativeVideoOutputEvent::OverlayInputRouting(Default::default()),
        );

        let requests = requests.lock().unwrap();
        assert!(requests.iter().any(|request| {
            request.viewport_id == egui::ViewportId::ROOT && request.delay.is_zero()
        }));
    }

    /// `NativeOutputEventSender::send` has two exits -- the coalesced `latest` slot and the
    /// lossless channel -- and each carries its own wake. The test above only reaches the
    /// coalesced one, so a wake dropped from the lossless path (keys, close, placement)
    /// would go unnoticed. Cover that exit separately.
    #[test]
    fn native_output_event_send_wakes_root_viewport_on_lossless_path() {
        let (ctx, requests) = repaint_probe();
        let wake = std::sync::Arc::new(super::VideoUiWake::default());
        wake.bind_egui_context(&ctx);
        let fault =
            std::sync::Arc::new(crate::video::native_channel_fault::NativeChannelFaults::default());
        let (tx, _rx) = super::native_output_event_bus(8, fault, wake);

        let event = super::NativeVideoOutputEvent::Seek { target_secs: 12.0 };
        assert!(
            super::native_output_event_latest_slot(&event).is_none(),
            "this event must take the lossless channel, not the coalesced slot",
        );
        tx.send(3, event);

        let requests = requests.lock().unwrap();
        assert!(requests.iter().any(|request| {
            request.viewport_id == egui::ViewportId::ROOT && request.delay.is_zero()
        }));
    }

    #[cfg(windows)]
    #[test]
    fn paused_idle_native_video_has_no_periodic_wake() {
        let mut player =
            super::VideoPlayer::disconnected_for_test(std::path::PathBuf::from("idle.mp4"), 10.0);
        player.configure_native_timing_for_test(10.0, 30.0, false, false);

        assert_eq!(player.tick(&egui::Context::default()), None);
    }

    #[cfg(windows)]
    #[test]
    fn playing_native_video_schedules_media_end_not_flat_sixteen_ms() {
        let mut player = super::VideoPlayer::disconnected_for_test(
            std::path::PathBuf::from("playing.mp4"),
            10.0,
        );
        player.configure_native_timing_for_test(10.0, 30.0, true, false);

        let due = player.tick(&egui::Context::default()).unwrap();
        assert!(due > std::time::Duration::from_secs(19));
        assert!(due <= std::time::Duration::from_secs(20));
    }

    #[cfg(windows)]
    #[test]
    fn native_preparing_hud_schedules_fifty_ms_wake() {
        let mut player = super::VideoPlayer::disconnected_for_test(
            std::path::PathBuf::from("preparing.mp4"),
            0.0,
        );
        player.configure_native_timing_for_test(0.0, 30.0, false, true);

        assert_eq!(
            player.tick(&egui::Context::default()),
            Some(std::time::Duration::from_millis(50))
        );
    }

    #[cfg(windows)]
    #[test]
    fn native_tick_schedules_stuck_seek_force_clear_deadline() {
        let mut player =
            super::VideoPlayer::disconnected_for_test(std::path::PathBuf::from("stuck.mp4"), 29.0);
        player.configure_native_timing_for_test(29.0, 30.0, true, false);
        player.seek(
            29.9,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        player.notify_demux_exhausted_for_test();

        let due = player.tick(&egui::Context::default()).unwrap();
        assert!(due > std::time::Duration::from_millis(1190), "due={due:?}");
        assert!(due <= std::time::Duration::from_millis(1200));
    }

    #[cfg(windows)]
    #[test]
    fn native_tick_schedules_pending_user_seek_coalesce_deadline() {
        let mut player = super::VideoPlayer::disconnected_for_test(
            std::path::PathBuf::from("coalesce.mp4"),
            5.0,
        );
        player.configure_native_timing_for_test(5.0, 30.0, true, false);
        player.seek(
            10.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        player.seek(
            12.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );

        let due = player.tick(&egui::Context::default()).unwrap();
        assert!(due > std::time::Duration::from_millis(240), "due={due:?}");
        assert!(due <= super::USER_SEEK_REISSUE_AFTER);
    }

    #[cfg(windows)]
    #[test]
    fn native_tick_schedules_eof_quiet_deadline_and_completes_after_it() {
        for native in [true, false] {
            for exclusive in [false, true] {
                let mut player = super::VideoPlayer::disconnected_for_test("eof.mp4".into(), 30.0);
                player.configure_native_timing_for_test(30.0, 30.0, true, false);
                if !native {
                    player.native_output = None;
                }
                player.set_loop_enabled(true);
                player.notify_demux_exhausted_for_test();
                let request = super::audio_device::AudioOutputRequest::isolated_for_test(
                    player.engine_event_tx.clone(),
                );
                let mut format =
                    super::audio_device::OpenedFormat::shared(44_100, "fake".into(), "fake".into());
                if exclusive {
                    format.backend = super::audio_device::BackendKind::WasapiExclusive;
                    format.device_buffer_duration = std::time::Duration::from_millis(40);
                }
                request.set_ready_format_for_test(format.clone());
                assert!(
                    player
                        .clock
                        .audio_output_request
                        .set(request.clone())
                        .is_ok()
                );
                let duration = super::eof_drain_quiet_duration(&player.clock);
                assert_eq!(duration.as_millis(), if exclusive { 88 } else { 48 });
                let first_due = player.tick(&egui::Context::default()).unwrap();
                assert!(first_due <= duration);
                let serial = player.current_seek_serial();
                player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
                let due = player.tick(&egui::Context::default());
                if exclusive {
                    assert_eq!(player.current_seek_serial(), serial);
                    let due = due.unwrap();
                    assert!(
                        due > std::time::Duration::from_millis(35)
                            && due <= std::time::Duration::from_millis(39),
                        "{due:?}"
                    );
                    player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(89));
                    player.tick(&egui::Context::default());
                }
                assert_eq!(player.current_seek_serial(), serial + 1);
                player.tick(&egui::Context::default());
                assert_eq!(player.current_seek_serial(), serial + 1);
                // A fallback carries the actually opened shared format, with zero latency.
                request.set_ready_format_for_test(super::audio_device::OpenedFormat::shared(
                    44_100,
                    "fake".into(),
                    "fake".into(),
                ));
                assert_eq!(
                    super::eof_drain_quiet_duration(&player.clock),
                    super::EOF_DRAIN_QUIET_DURATION
                );
                request.lost(super::audio_device::OutputFailure::DeviceLost(
                    "removed".into(),
                ));
                assert_eq!(
                    super::eof_drain_quiet_duration(&player.clock),
                    super::EOF_DRAIN_QUIET_DURATION
                );
                request.close();
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn exclusive_eof_waits_until_fake_device_consumes_marked_tail_for_video_music_and_loop() {
        use super::audio_device::exclusive::{Wake, render_loop};
        use std::cell::{Cell, RefCell};
        for native in [false, true] {
            for (video, looping) in [(false, false), (true, false), (false, true), (true, true)] {
                let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                    if video { "tail.mp4" } else { "tail.flac" }.into(),
                );
                player.configure_native_timing_for_test(30.0, 30.0, true, false);
                if !native {
                    player.native_output = None;
                }
                player.info.as_mut().unwrap().has_video = video;
                player.info.as_mut().unwrap().has_audio = true;
                player.audio =
                    Some(super::audio::AudioOutput::connected_without_output_for_test(44_100));
                player.clock.set_volume(1.0);
                player.set_loop_enabled(looping);
                let request = super::audio_device::AudioOutputRequest::isolated_for_test(
                    player.engine_event_tx.clone(),
                );
                let mut format =
                    super::audio_device::OpenedFormat::shared(44_100, "fake".into(), "fake".into());
                format.backend = super::audio_device::BackendKind::WasapiExclusive;
                format.device_buffer_duration = std::time::Duration::from_millis(40);
                assert!(
                    player
                        .clock
                        .audio_output_request
                        .set(request.clone())
                        .is_ok()
                );
                let serial = player.current_seek_serial();
                let player = RefCell::new(player);
                let queue = RefCell::new(std::collections::VecDeque::new());
                let marked_tail_consumed = Cell::new(false);
                let checked_48ms = Cell::new(false);
                let pcm_frames_written = Cell::new(0);
                let elapsed = Cell::new(0u64);
                let startup_elapsed = Cell::new(0u64);
                let ready = Cell::new(false);
                let consumed = Cell::new(0u64);
                let start = std::time::Instant::now();
                render_loop(
                    1764,
                    std::time::Duration::from_millis(220),
                    crate::video::audio_device::exclusive::startup_deadline(std::time::Duration::from_millis(220), std::time::Duration::from_millis(40)),
                    || Ok::<_, &str>(queue.borrow().len() as u32),
                    |frames| {
                        let player = player.borrow();
                        let mut samples = vec![0.0; frames as usize * 2];
                        let (pcm, _) = player.audio.as_ref().unwrap().fill_samples_without_device_for_test(
                            &mut samples, &player.clock, &player.engine_state_atomic,
                        );
                        pcm_frames_written.set(pcm_frames_written.get() + pcm);
                        queue.borrow_mut().extend(samples.chunks_exact(2).map(|frame| frame[0]));
                        Ok(())
                    },
                    || {
                        assert_eq!(queue.borrow().len(), 1764);
                        assert!(queue.borrow().iter().all(|sample| *sample == 0.0));
                        Ok(start)
                    },
                    |_| {
                        request.set_ready_format_for_test(format);
                        ready.set(true);
                        // Start with 40ms already in the device, THEN leave 800 PCM frames
                        // (18.14ms, below the 20ms quiet threshold) in the player's queue.
                        assert_eq!(queue.borrow().len(), 1764);
                        assert!(queue.borrow().iter().all(|sample| *sample == 0.0));
                        let mut tail = vec![0.25; 800 * 2];
                        tail[799 * 2..].copy_from_slice(&[0.75, -0.75]);
                        let mut player = player.borrow_mut();
                        player.audio.as_ref().unwrap().queue_processed_samples_for_test(tail, 29.98, &player.clock);
                        assert!(player.clock.audio_processed_secs() > 0.018);
                        assert!(player.clock.audio_processed_secs() < super::EOF_DRAIN_AUDIO_QUIET_TOL);
                        player.notify_demux_exhausted_for_test();
                        player.tick(&egui::Context::default());
                        assert!(player.eof_loop_quiet_since.is_some());
                    },
                    || Ok(()),
                    || {
                        if !ready.get() {
                            startup_elapsed.set(startup_elapsed.get() + 40);
                            // Consume full startup buffers until Ready, then start the EOF scenario.
                            queue.borrow_mut().clear();
                            return Ok(Wake::Audio);
                        }
                        // Sample the old deadline exactly, in addition to 5ms timer wakes.
                        let ms = match elapsed.get() {
                            45 => 48,
                            48 => 50,
                            previous => previous + 5,
                        };
                        elapsed.set(ms);
                        let total = ms * 44_100 / 1000 / 512 * 512;
                        for _ in consumed.get()..total {
                            if queue.borrow_mut().pop_front().unwrap() == 0.75 {
                                marked_tail_consumed.set(true);
                            }
                        }
                        consumed.set(total);
                        let mut player = player.borrow_mut();
                        player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(ms));
                        player.tick(&egui::Context::default());
                        let ended = if looping {
                            player.current_seek_serial() != serial
                        } else {
                            !player.is_playing()
                        };
                        if ms == 48 {
                            checked_48ms.set(true);
                            assert_eq!(pcm_frames_written.get(), 800);
                            // At 48ms the device has consumed only 2048 frames, but the
                            // marked tail ends at frame 1764+800=2564 (consumed at ~70ms).
                            assert!(!marked_tail_consumed.get());
                            assert!(!ended, "48ms cuts queued PCM: native={native}, video={video}, looping={looping}");
                        }
                        if ms < 88 {
                            assert!(
                                !ended,
                                "EOF before 88ms: native={native}, video={video}, looping={looping}, ms={ms}"
                            );
                        }
                        if ended {
                            assert!(checked_48ms.get());
                            assert!(marked_tail_consumed.get(), "EOF must follow physical tail consumption");
                            assert_eq!(pcm_frames_written.get(), 800);
                            return Ok(Wake::Stop);
                        }
                        assert!(ms < 100, "EOF did not complete");
                        Ok(Wake::Audio)
                    },
                    || start + std::time::Duration::from_millis(startup_elapsed.get() + elapsed.get()),
                    |_| "startup timeout",
                    || "full timeout",
                )
                .unwrap();
                request.close();
            }
        }
    }

    #[test]
    fn tick_cpu_late_frame_keeps_released_fallback_and_audio_clock_behavior() {
        for audio_active in [false, true] {
            let mut player =
                super::VideoPlayer::stream_ready_disconnected_for_test("late.mp4".into());
            #[cfg(windows)]
            {
                player.native_output = None;
            }
            player.clock.set_playing(true);
            player.clock.set_fallback_anchor(5.0);
            if audio_active {
                player.clock.notify_audio_active();
            } else {
                player.clock.mark_audio_inactive();
            }
            player.first_frame_event_last_epoch = Some(0);
            player.future_frames.push_back(test_video_frame(0, 4.8));
            player.tick(&egui::Context::default());
            let expected = if audio_active { 5.0 } else { 4.8 };
            assert!((player.clock.now_secs() - expected).abs() < 0.05);
        }
    }

    /// §1.1362: a late frame means a slow display, not a slow decoder, while the next one waits.
    #[test]
    fn silent_speed_1362_tick_keeps_the_clock_while_the_decoder_is_ahead() {
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test("late.mp4".into());
        #[cfg(windows)]
        {
            player.native_output = None;
        }
        player.clock.set_playing(true);
        player.clock.mark_audio_inactive();
        player.clock.set_fallback_anchor(5.0);
        player.first_frame_event_last_epoch = Some(0);
        player.future_frames.push_back(test_video_frame(0, 4.8));
        player.future_frames.push_back(test_video_frame(0, 60.0));
        player.tick(&egui::Context::default());
        assert_eq!(player.future_frames.len(), 1);
        assert_eq!(player.clock.anchor_pts_for_test(), 5.0);
    }

    #[cfg(windows)]
    #[test]
    fn eos_tick_waits_for_video_decode_and_output_before_loop_or_stop() {
        for native in [false, true] {
            for looping in [false, true] {
                let mut player =
                    super::VideoPlayer::stream_ready_disconnected_for_test("video-eos.mp4".into());
                player.configure_native_timing_for_test(30.0, 30.0, true, false);
                player.info.as_mut().unwrap().has_audio = false;
                if !native {
                    player.native_output = None;
                    player.video_output = super::VideoOutputState::Presentation;
                }
                player.set_loop_enabled(looping);
                let serial = player.current_seek_serial();
                player.clock.notify_demux_exhausted();
                let ctx = egui::Context::default();
                player.backdate_eof_quiet_for_test(std::time::Duration::from_secs(1));
                player.tick(&ctx);
                assert!(player.is_playing());
                assert_eq!(player.current_seek_serial(), serial);
                assert!(player.eof_loop_quiet_since.is_none());
                player.clock.note_video_decoded_eos(serial);
                if native {
                    // Decoded still does not prove that the native output queue / present finished.
                    player.backdate_eof_quiet_for_test(std::time::Duration::from_secs(1));
                    player.tick(&ctx);
                    assert!(player.is_playing());
                    assert!(player.eof_loop_quiet_since.is_none());
                    assert!(super::complete_video_output_tail(
                        &player.clock,
                        &player.decode.video_rx,
                        0,
                        false
                    ));
                }
                player.tick(&ctx);
                assert!(player.eof_loop_quiet_since.is_some());
                player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
                player.tick(&ctx);
                if looping {
                    assert!(player.current_seek_serial() > serial);
                } else {
                    assert!(!player.is_playing());
                }
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn eos_tick_waits_for_in_flight_audio_tail_on_native_and_headless_paths() {
        for native in [false, true] {
            let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
                std::path::PathBuf::from("eos-tail.mp4"),
            );
            player.configure_native_timing_for_test(30.0, 30.0, true, false);
            if !native {
                player.native_output = None;
            }
            player.set_loop_enabled(true);
            let serial = player.current_seek_serial();
            player.clock.notify_demux_exhausted();
            player.clock.note_video_decoded_eos(serial);
            player.clock.complete_video_tail(serial);
            player.clock.note_audio_decoded_eos(serial);
            assert!(player.clock.begin_audio_tail(serial));
            // All counters/channels are quiet, and the old quiet interval has
            // expired, but DSP still owns a tail block (including a slow IPC).
            player.backdate_eof_quiet_for_test(std::time::Duration::from_secs(1));
            let (ctx, requests) = repaint_probe();
            let in_flight_deadline = player.tick(&ctx);
            if native {
                assert_eq!(in_flight_deadline, None);
            }
            assert_eq!(player.current_seek_serial(), serial);
            assert!(player.is_playing());
            assert!(player.eof_loop_quiet_since.is_none());
            requests.lock().unwrap().clear();
            super::audio::complete_audio_tail_and_wake(
                &player.clock,
                serial,
                &player.engine_event_tx,
            );
            assert!(
                requests
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|r| r.viewport_id == egui::ViewportId::ROOT && r.delay.is_zero())
            );
            let quiet_deadline = player
                .tick(&ctx)
                .expect("completion wake must start the quiet timer");
            assert!(quiet_deadline <= super::EOF_DRAIN_QUIET_DURATION);

            player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
            let _ = player.tick(&ctx);
            assert!(player.current_seek_serial() > serial);
        }
    }

    #[cfg(windows)]
    #[test]
    fn eos_empty_audio_seek_completes_through_real_pump_and_tick() {
        let mut player = super::VideoPlayer::stream_ready_disconnected_for_test(
            std::path::PathBuf::from("eos-empty-seek.mp4"),
        );
        player.configure_native_timing_for_test(30.0, 30.0, true, false);
        player.set_loop_enabled(true);
        let (_tx, rx) = crossbeam_channel::bounded(1);
        player.audio = Some(super::audio::AudioOutput::pumping_without_device_for_test(
            48_000,
            rx,
            std::sync::Arc::clone(&player.clock),
            player.engine_event_tx.clone(),
            std::sync::Arc::clone(&player.engine_state_atomic),
        ));
        player.clock.request_seek(30.0);
        let serial = player.current_seek_serial();
        player.clock.clear_seek_target_override(serial);
        player.clock.notify_demux_exhausted();
        player.clock.note_video_decoded_eos(serial);
        player.clock.complete_video_tail(serial);
        player.clock.note_audio_decoded_eos(serial);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !player.clock.audio_tail_complete() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(
            player.clock.audio_tail_complete(),
            "EOF after a seek can contain no AudioFrame"
        );
        let _ = player.tick(&egui::Context::default());
        player.backdate_eof_quiet_for_test(std::time::Duration::from_millis(49));
        let _ = player.tick(&egui::Context::default());
        assert!(player.current_seek_serial() > serial);
    }

    #[cfg(windows)]
    #[test]
    fn native_tick_schedules_observed_eof_drain_completion() {
        let mut player = super::VideoPlayer::disconnected_for_test(
            std::path::PathBuf::from("eof-buffered.mp4"),
            30.0,
        );
        player.configure_native_timing_for_test(30.0, 30.0, true, false);
        player.set_playback_speed(0.5);
        player.set_audio_processed_secs_for_test(0.5);
        player.notify_demux_exhausted_for_test();

        let due = player.tick(&egui::Context::default()).unwrap();
        assert!(due > std::time::Duration::from_millis(490));
        assert!(due <= std::time::Duration::from_millis(500));
    }

    #[cfg(windows)]
    #[test]
    fn native_hover_thumbnail_request_wakes_root_for_mutex_handoff() {
        let (ctx, requests) = repaint_probe();
        let mut player =
            super::VideoPlayer::disconnected_for_test(std::path::PathBuf::from("hover.mp4"), 10.0);
        player.configure_native_timing_for_test(10.0, 30.0, false, false);
        assert_eq!(player.tick(&ctx), None);
        requests.lock().unwrap().clear();

        player.request_native_hover_thumbnail(12.0, 0.2);

        assert!(requests.lock().unwrap().iter().any(|request| {
            request.viewport_id == egui::ViewportId::ROOT && request.delay.is_zero()
        }));
    }
}

pub(crate) mod playback_controls;
