//! 動画再生用 AV マスタークロック (= 互換 facade)。
//!
//! 音声 PTS をマスターにする一般的な実装 (mpv / ffplay 等と同じ)。
//! 音声スレッドは出力したサンプル列の PTS を [`AvClock::set_audio_pts`] で報告し、
//! 動画スレッドは [`AvClock::now_secs`] で「現在の理想的な再生位置」を取得する。
//! 動画フレームの PTS が `now_secs` より十分小さければドロップ、十分大きければ待機する。
//!
//! 一時停止・シークの状態もここに集約する。
//!
//! 大半のフィールドが atomic で Mutex 不要。f64 は `to_bits` / `from_bits` で
//! `AtomicU64` に格納する。シーク要求 (target / serial) はペアで
//! 整合性が必要なので [`Mutex<SeekRequest>`] で保護する。fill_output などの RT 経路は
//! 触らないので RT パフォーマンスに影響しない。
//!
//! # ⚠️ Phase 4 以降: 新規コードからは直接呼ばない
//!
//! Phase 2b 以降、`AvClock` は実装の大半を `engine::clock::MasterClock` (anchor 部分)
//! および `engine::audio_bookkeeping::AudioBookkeeping` (バッファ会計) に委譲した
//! **薄い facade**。残りの状態は以下の所有関係に分かれている:
//!
//! - **EngineActor と並列管理されている互換複製** (`playing` / `audio_active` /
//!   `seek_request` / `seek_serial` / `seek_target_override`):
//!   `EngineActor` の `published_state` (`Arc<AtomicU8>`) + 内部 epoch が source of
//!   truth。新規コードはこれらを `EngineActor` 経由で読むこと。
//! - **demux 入力の終端** (`demux_exhausted`): demux が先読みを終えた状態。
//!   packet / frame / audio の出力はまだ残り得る。再生終了の判定には使わず、
//!   EngineActor の published `Eof` を読む。seek 要求でクリアする。
//! - **AvClock 単独で source of truth を保持しているレガシー所有状態** (`volume` /
//!   `muted`): `TransportCommand::SetVolume / SetMuted` は `EngineActor` 側では
//!   no-op で、`audio.rs` が `clock.output_volume()` / `clock.pre_limiter_gain()` を
//!   直接読む構造になっている。
//!   将来 `EngineActor` (もしくは独立の `VolumeController`) に移すべきだが、
//!   Phase 4 時点では AvClock 所有のまま。
//!
//! AvClock を残しているのは [`decoder.rs`] / [`audio.rs`] / [`super::VideoPlayer`] の
//! 既存呼び出し点 (89 箇所) を壊さないための互換レイヤとして。**新規コードでは
//! [`super::engine::actor::EngineActor`] を直接叩く** こと:
//!
//! - 状態遷移: `apply_command(TransportCommand::*)` を経由
//! - シーク: `handle_seek_request(target_secs)` を経由
//! - decoder/audio からの events は `EngineEvent` channel に push
//!
//! 詳細は [docs/video-engine-redesign.md] の「Phase 4」節を参照。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::video::engine::audio_bookkeeping::AudioBookkeeping;
use crate::video::engine::clock::{ClockAnchor, ClockSource, MasterClock};

pub(crate) const MIN_PLAYBACK_SPEED: f64 = 0.25;
pub(crate) const MAX_PLAYBACK_SPEED: f64 = 4.0;
pub(crate) const PLAYBACK_SPEED_CHOICES: [f64; 11] =
    [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0];

const FIRST_FINE_SPEED_TICK: usize = 10;
const LAST_FINE_SPEED_TICK: usize = 60;
pub(crate) const PLAYBACK_SPEED_FINE_STEPS: usize =
    LAST_FINE_SPEED_TICK - FIRST_FINE_SPEED_TICK + 1;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PlaybackSpeedChange {
    Set(f64),
    StepFine(i32),
    Slider(f64),
}

pub(crate) fn playback_speed_fine_value(index: usize) -> f64 {
    (FIRST_FINE_SPEED_TICK + index.min(PLAYBACK_SPEED_FINE_STEPS - 1)) as f64 / 20.0
}

pub(crate) fn playback_speed_fine_position(speed: f64) -> f32 {
    let min = playback_speed_fine_value(0);
    let max = playback_speed_fine_value(PLAYBACK_SPEED_FINE_STEPS - 1);
    ((clamp_playback_speed(speed) - min) / (max - min)).clamp(0.0, 1.0) as f32
}

pub(crate) fn step_playback_speed_fine(current: f64, delta: i32) -> Option<f64> {
    if !current.is_finite() || delta == 0 {
        return None;
    }
    let indices = 0..PLAYBACK_SPEED_FINE_STEPS;
    let offset = (delta.unsigned_abs() - 1) as usize;
    let next = if delta > 0 {
        let first = indices
            .clone()
            .find(|&i| playback_speed_fine_value(i) > current + 1.0e-6)?;
        first
            .saturating_add(offset)
            .min(PLAYBACK_SPEED_FINE_STEPS - 1)
    } else {
        let first = indices
            .rev()
            .find(|&i| playback_speed_fine_value(i) < current - 1.0e-6)?;
        first.saturating_sub(offset)
    };
    Some(playback_speed_fine_value(next))
}

#[cfg(test)]
mod speed_fine_1438_tests {
    use super::*;

    #[test]
    fn speed_fine_1438_all_steps_and_labels() {
        let mut up = 0.5;
        let mut down = 3.0;
        for index in 0..PLAYBACK_SPEED_FINE_STEPS {
            let speed = playback_speed_fine_value(index);
            let numerator = index + 10;
            let expected = if numerator % 20 == 0 {
                format!("x{}", numerator / 20)
            } else if numerator % 2 == 0 {
                format!("x{speed:.1}")
            } else {
                format!("x{speed:.2}")
            };
            assert_eq!(format_playback_speed(speed), expected);
            assert_eq!(
                (playback_speed_fine_position(speed) * 50.0).round() as usize,
                index
            );
            assert_eq!(up, speed);
            assert_eq!(down, playback_speed_fine_value(50 - index));
            if index < 50 {
                up = step_playback_speed_fine(up, 1).unwrap();
                down = step_playback_speed_fine(down, -1).unwrap();
            }
        }
        assert_eq!(up, 3.0);
        assert_eq!(down, 0.5);
        assert_eq!(playback_speed_fine_position(0.25), 0.0);
        assert_eq!(playback_speed_fine_position(4.0), 1.0);
    }

    #[test]
    fn speed_fine_1438_off_grid_endpoints_and_multi_step() {
        for (current, delta, expected) in [
            (0.33, 1, Some(0.5)),
            (0.33, -1, None),
            (1.11, 1, Some(1.15)),
            (1.11, -1, Some(1.1)),
            (1.11, 3, Some(1.25)),
            (1.11, -3, Some(1.0)),
            (0.25, 1, Some(0.5)),
            (0.25, -1, None),
            (4.0, 1, None),
            (4.0, -1, Some(3.0)),
            (0.5, -1, None),
            (3.0, 1, None),
            (1.0, i32::MAX, Some(3.0)),
            (1.0, i32::MIN, Some(0.5)),
            (1.1 - 1.0e-9, 1, Some(1.15)),
            (1.1 + 1.0e-9, -1, Some(1.05)),
            (1.0, 0, None),
            (f64::NAN, 1, None),
            (f64::INFINITY, -1, None),
        ] {
            assert_eq!(step_playback_speed_fine(current, delta), expected);
        }
        assert_eq!(step_playback_speed(1.1, 1), Some(1.25));
        assert_eq!(step_playback_speed(1.1, -1), Some(1.0));
        assert_eq!(cycle_playback_speed(0.85, &[0.5, 1.0, 2.0]), Some(1.0));
    }
}

pub(crate) fn clamp_playback_speed(speed: f64) -> f64 {
    if speed.is_finite() {
        speed.clamp(MIN_PLAYBACK_SPEED, MAX_PLAYBACK_SPEED)
    } else {
        1.0
    }
}

/// Adjacent preset strictly beyond the current value; endpoints do not wrap.
pub(crate) fn step_playback_speed(current: f64, direction: i32) -> Option<f64> {
    if !current.is_finite() {
        return None;
    }
    if direction > 0 {
        PLAYBACK_SPEED_CHOICES
            .into_iter()
            .find(|speed| *speed > current + 1.0e-6)
    } else if direction < 0 {
        PLAYBACK_SPEED_CHOICES
            .into_iter()
            .rev()
            .find(|speed| *speed < current - 1.0e-6)
    } else {
        None
    }
}

/// Ascending configured cycle: advance strictly above current, wrapping to the first.
pub(crate) fn cycle_playback_speed(current: f64, cycle: &[f64]) -> Option<f64> {
    cycle
        .iter()
        .copied()
        .find(|speed| *speed > current + 1.0e-6)
        .or_else(|| cycle.first().copied())
}

pub(crate) fn format_playback_speed(speed: f64) -> String {
    let speed = clamp_playback_speed(speed);
    if (speed.fract()).abs() < 1.0e-6 {
        format!("x{}", speed as i32)
    } else if ((speed * 10.0).fract()).abs() < 1.0e-6 {
        format!("x{speed:.1}")
    } else {
        format!("x{speed:.2}")
    }
}

/// シーク要求の整合性ある 1 件分。AvClock の `seek_request` Mutex が保護する。
/// `decoder` モジュールが `take_seek_request()` で取り出す。
#[derive(Clone, Copy, Debug)]
pub(super) struct SeekRequest {
    pub target_secs: f64,
    /// シーク世代。request 時点で `seek_serial` から取得・進めた値。
    pub serial: u64,
    pub kind: SeekRequestKind,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum SeekRequestKind {
    Precise,
    FrameStep { base_secs: f64, direction: i32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AudioEos {
    Decoding,
    Decoded(u64),
    Draining(u64),
    Complete(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VideoEos {
    Decoding,
    Decoded(u64),
    Complete(u64),
}

struct VideoEpochState {
    eos: VideoEos,
    /// Exclusive PTS limit for ordinary native presentation in this seek epoch.
    loop_picture_end: Option<f64>,
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq)]
pub(super) struct FrameSelectionSnapshot {
    pub(super) is_seeking: bool,
    pub(super) serial: u64,
    pub(super) loop_picture_end: Option<f64>,
}

#[cfg(test)]
type DecoderTestGate<T> = Mutex<
    Option<(
        std::sync::mpsc::SyncSender<T>,
        std::sync::mpsc::Receiver<()>,
    )>,
>;

#[cfg(test)]
pub(super) struct DemuxSeekObservation {
    pub serial: u64,
    pub pending_video_packets: usize,
    pub audio_packet_queue_len: usize,
    pub outcome: Option<super::keyframe_seek::SeekOutcome>,
}

/// 動画再生用 AV マスタークロック (facade)。
///
/// Phase 2b: 内部状態は `MasterClock` (anchor 部分) と `AudioBookkeeping`
/// (pump/tx queued 会計) に分割。AvClock は旧 API を維持したまま委譲する。
/// 公開 API は変えていないので、`decoder.rs` / `audio.rs` / `VideoPlayer` から
/// 見える挙動は等価。Phase 4 (= 当初計画の AvClock 撤去) は規模を縮小し、
/// AvClock を **薄い互換 facade として残したまま** 状態の source of truth を
/// `EngineActor` に確立する方針に軌道修正された。詳細は
/// [docs/video-engine-redesign.md] の「Phase 4」節を参照。
pub struct AvClock {
    /// anchor 部分。`audio_pts` / `audio_recorded_at` / `fallback_pts` /
    /// `fallback_recorded_at` を 1 つの `ClockAnchor` (Audio/Wall/Frozen) に統合した。
    /// audio_active=true → Audio source、false → Wall source (= 旧 fallback path)。
    /// playing=false / is_seeking=true のときは内部で Frozen に置換される。
    /// 実体は `engine::clock::MasterClock` 側で、本フィールドは委譲先。
    master_clock: MasterClock,
    /// 再生中フラグ。false の間は `now_secs()` が進まない (= MasterClock を Frozen
    /// 風に扱う)。`EngineActor` の `published_state` PLAYING bit と並列に管理されている
    /// 互換用複製。新規読み手は EngineActor の `published_state` を見ること。
    playing: AtomicBool,
    idle_prepare_wake: std::sync::OnceLock<std::sync::Arc<dyn Fn() + Send + Sync>>,
    /// pending なシーク要求。`None` = 未消費なし。
    /// take/request の両方が Mutex を取り、整合性のある (target, serial)
    /// ペアを観測できるようにする。
    seek_request: Mutex<Option<SeekRequest>>,
    /// Test-only consumer handoff, synchronized by seek_request's mutex.
    #[cfg(test)]
    seek_requests_owned_by_test: AtomicBool,
    #[cfg(test)]
    demux_packet_gate: Mutex<
        Option<(
            std::sync::mpsc::SyncSender<()>,
            std::sync::mpsc::Receiver<()>,
        )>,
    >,
    #[cfg(test)]
    demux_after_audio_packet_gate: Mutex<
        Option<(
            std::sync::mpsc::SyncSender<()>,
            std::sync::mpsc::Receiver<()>,
        )>,
    >,
    #[cfg(test)]
    fail_next_demux_seek: AtomicBool,
    #[cfg(test)]
    demux_seek_gate: Mutex<
        Option<(
            usize,
            std::sync::mpsc::SyncSender<()>,
            std::sync::mpsc::Receiver<()>,
        )>,
    >,
    #[cfg(test)]
    audio_before_output_gate: DecoderTestGate<()>,
    #[cfg(test)]
    audio_full_output_gate: DecoderTestGate<()>,
    #[cfg(test)]
    demux_audio_backpressure_gate: DecoderTestGate<usize>,
    #[cfg(test)]
    demux_seek_observer: Mutex<Option<std::sync::mpsc::SyncSender<DemuxSeekObservation>>>,
    #[cfg(test)]
    fail_next_audio_setup: AtomicBool,
    #[cfg(test)]
    fail_next_audio_flush: AtomicBool,
    /// Audio decode worker の終了通知。出力 channel に未読 frame が残り、pump が
    /// 逆圧中でも lane の喪失を検知できるようにする。
    audio_worker_exited: AtomicBool,
    /// Decoder and pump jointly own normal EOS; quiet counters alone cannot
    /// prove completion while a delayed DSP block is in flight.
    audio_eos: Mutex<AudioEos>,
    /// Decode/filter drain and output consumption acknowledge the same seek epoch.
    /// An empty channel alone cannot prove that the last frame has been produced.
    /// Also serializes seek publication and the native picture limit with frame selection.
    video_epoch: Mutex<VideoEpochState>,
    /// 直近のシーク要求の世代。`request_seek` のたびに +1。
    /// 音声 RT コールバック (`fill_output`) と UI の `tick` がポーリングで読むので
    /// atomic で公開する。Mutex を取らずに「自分が処理中の世代より新しい seek が
    /// 走ったか」だけ見れる。
    ///
    /// `Arc<AtomicU64>` で `EngineActor` と **同一インスタンスを共有** する
    /// (= 旧版は AvClock と EngineActor がそれぞれ別カウンタを持ち、`mod.rs::seek`
    /// 系の caller が両方を bump する規律で同期していたが、規律違反で二重 ++ する
    /// バグ (Codex P2) があったため、構造的に共有化した)。
    seek_serial: Arc<AtomicU64>,
    /// **シーク中の表示位置 override** (秒、f64 bits、SEEK_NONE = 無効)。
    /// 設定中は `now_secs()` が audio_pts ではなく target を返し続け、UI のフリッカ
    /// (target → target+ε → target に戻る) を防ぐ。fill_output / UI tick が
    /// 「post-seek 後最初の target 近傍フレーム」を消費した時点で解除する。
    seek_target_override_bits: AtomicU64,
    /// override がセットされた時の seek_serial。clear 時にこれと現在の seek_serial を
    /// CAS 比較し、**新しいシーク要求が来ていたら clear をスキップ**する。これで
    /// 「古い fill_output コールバックが、新たに発生した override を誤クリアする」
    /// race を排除する。
    seek_override_serial: AtomicU64,
    /// Frame-step request serial; MAX distinguishes unset from initial epoch 0.
    frame_step_serial: AtomicU64,
    /// Latest serial abandoned before its video frame was displayed.
    interrupted_seek_serial: AtomicU64,
    /// 音声バッファ会計 (pump 残量 + tx queued)。
    /// Phase 2a で `AudioBookkeeping` に切り出し、AvClock は委譲のみ。動作は等価。
    audio_bookkeeping: AudioBookkeeping,
    /// 再生速度倍率。1.0 = 等速。MasterClock anchor の speed と同じ値を保持する。
    playback_speed_bits: AtomicU64,
    /// 再生速度変更は anchor と audio_tx 会計 epoch をまとめて更新するため直列化する。
    playback_speed_update_lock: Mutex<()>,
    /// audio_tx queued 会計の世代。偶数は安定状態、奇数は速度変更中。
    /// 速度変更で tx 会計をゼロ化し、旧 speed で enqueue 済みの frame が
    /// 新会計を壊さないようにする。
    audio_tx_accounting_epoch: AtomicU64,
    /// audio が「healthy」状態か。decoder が `notify_audio_active(true)` で開始、
    /// audio 出力起動失敗 / 音声ストリーム不在のとき false。
    /// false なら `now_secs()` はフォールバック wall clock を使う (= MasterClock の
    /// `ClockSource::Wall`)。
    audio_active: AtomicBool,
    /// Demux が audio routing を永久に外したことを worker / engine に公開する。
    /// `audio_active` は通常の preroll 中も false なので、lane 喪失とは別の状態。
    audio_lane_lost: AtomicBool,
    pub(super) audio_output_request:
        std::sync::OnceLock<Arc<super::audio_device::AudioOutputRequest>>,
    pub(super) audio_track_selection:
        std::sync::OnceLock<Arc<super::audio_track_selection::AudioTrackSelection>>,
    /// 測定前の音量ノーマライズなど、再生開始前に audio-pump の処理済み先読みを一時停止する。
    /// true の間は audio-pump が raw→processed 変換を止め、解除後に現行 gain で preroll する。
    audio_preroll_suspended: AtomicBool,
    /// demux が入力を読み切ったか。出力の drain 完了 / 再生終了とは異なる。
    /// `notify_demux_exhausted` で立て、`request_seek` / `clear_demux_exhausted` で降ろす。
    demux_exhausted: AtomicBool,
    /// 動画 decode thread が致命的なエラー (例: HW decode 初期化失敗、connect-stuck)
    /// で exit したか。`set_decode_failed(true)` で立てる。UI 側は `decode_failed()` を
    /// polling して「準備中…」表示の代わりに「再生に失敗しました」を出すなど
    /// エラー状態をユーザーに通知できる (Codex P2 2026-05-15)。
    decode_failed: AtomicBool,
    /// 動画音量の線形ゲイン (0.0..+18dB 相当、f64 bits)。
    volume_bits: AtomicU64,
    /// ミュート。
    muted: AtomicBool,
    /// Remote streaming 中だけローカル出力を 0 にする lease owner。0 は未接続。
    /// 通常の user mute と分離し、session 終了時に元の UI 状態を復元不要で維持する。
    remote_local_mute_owner: AtomicU64,
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Preserves the acquisition and Drop release sides of the legacy realtime remote local-output mute lease; current Remote uses a separate clockless generation and does not acquire this lease"
        )
    )]
    next_remote_local_mute_owner: AtomicU64,
    /// safety limiter が最終出力 ceiling 超過を検出した回数。
    /// audio-pump thread が増やし、UI thread / native overlay が差分を一時表示する。
    limiter_ceiling_hit_seq: AtomicU64,
    /// 音量ノーマライズの stream 別の確定 gain または Pending。
    /// 確定値は `[10^(-24/20), 10^(24/20)]` (= 約 0.063 〜 15.85) にクランプされる。
    /// 状態判定 (Off / OnApplied / OnUnmeasured) は gain 値で行わず、App 側の
    /// `NormalizeUiState` enum で扱う (gain = 1.0 でも測定済みのケースがあるため)。
    normalize_gain_table: super::normalize_gain::NormalizeGainTable,
    pub(crate) stem_playback: super::stem_source::StemPlayback,
    pub(crate) normalize_boost_level: super::normalize_gain::NormalizeBoostLevel,
}

const SEEK_NONE: u64 = u64::MAX;

/// `seek_override_clear` perf event の `result` 値 (analyze_perf.py が grep する)。
/// 文字列リテラルを散らさず const にして typo を防ぐ。
const RES_STALE_SERIAL: &str = "stale_serial";
const RES_CLEARED: &str = "cleared";
const RES_CAS_FAILED: &str = "cas_failed";

/// シーク完了判定の許容差 (秒)。
/// 用法は呼び出し側で異なる:
/// - video tick (`pts_clears_seek_override`): **片側**。pts > target は無制限許容
///   (forward seek で keyframe が target+GOP 先に飛ぶ 4K HEVC 等のケース)、
///   pts < target は本値だけ許容 (それより前は backward seek 失敗で元位置に戻った
///   ケース → 解除するとシークバーがスナップバックするので保留)。
/// - audio fill_output: **両側**。post-seek の最初のサンプルは ≈ target なので
///   `(pts - target).abs() <= TOL` で判定 (audio には GOP overshoot が無い)。
pub(crate) const SEEK_TARGET_TOLERANCE_SECS: f64 = 0.75;

/// 表示しようとしているフレーム pts が override クリア / 強制表示の対象になるか。
/// `force_display_seek` と override クリア両方で使う共通判定で、両者の規則を
/// 1 箇所に集約してロジックの解離を防ぐ。
pub(crate) fn pts_clears_seek_override(frame_pts: f64, now: f64) -> bool {
    frame_pts - now >= -SEEK_TARGET_TOLERANCE_SECS
}

/// 「フレーム pts <= now + DISPLAY_LEAD_TOLERANCE_SECS なら displayable」と
/// 判定する許容差 (秒)。これは 1 vsync 先のフレームを出すための猶予ではなく、
/// UI tick から実際の present までのごく小さい遅延と起床誤差を吸収するための
/// 固定マージン。60fps/120fps で未来フレームを過剰に拾わないよう 1ms に抑える。
pub(crate) const DISPLAY_LEAD_TOLERANCE_SECS: f64 = 0.001;

#[cfg(test)]
thread_local! {
    static AUDIO_OUTPUT_WALL_FOR_TEST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

fn audio_output_wall_now() -> Instant {
    #[cfg(test)]
    if let Some(wall) = AUDIO_OUTPUT_WALL_FOR_TEST.with(|cell| cell.get()) {
        return wall;
    }
    Instant::now()
}

#[cfg(test)]
pub(super) fn with_audio_output_wall_for_test<T>(wall: Instant, body: impl FnOnce() -> T) -> T {
    struct Restore(Option<Instant>);
    impl Drop for Restore {
        fn drop(&mut self) {
            AUDIO_OUTPUT_WALL_FOR_TEST.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(AUDIO_OUTPUT_WALL_FOR_TEST.with(|cell| cell.replace(Some(wall))));
    body()
}

/// 音声の無い再生で、表示したフレームの時刻へ時計を合わせ直してよいか。
///
/// `decoder_ahead` は、そのフレームを選んだ時点で次のフレームがもう届いていたか。届いているなら
/// デコードは間に合っており、表示が時計より遅れたのは画面の更新を待った分なので、時計を戻さない
/// (§1.1362: 毎回戻すと、画面の更新回数より速く再生できない)。届いていなければデコードが
/// 間に合っていないので、遅れに合わせて時計を戻す (§1.1114 から残している動き)。
pub(crate) fn fallback_anchor_allowed(
    pts: f64,
    now: f64,
    seeking: bool,
    first_of_serial: bool,
    decoder_ahead: bool,
) -> bool {
    pts_clears_seek_override(pts, now)
        && (seeking
            || first_of_serial
            || (!decoder_ahead && pts <= now + DISPLAY_LEAD_TOLERANCE_SECS))
}

/// `clear_seek_target_override` の 4 通りの結果を 1 つの perf event で記録するヘルパ。
/// `crate::perf::is_enabled()` が false なら何もせず即 return (= 引数の評価コスト
/// だけ、JSON 値のアロケーションは発生しない)。
fn log_clear_result(
    completed_serial: u64,
    override_serial: Option<u64>,
    target: Option<f64>,
    result: &'static str,
) {
    if !crate::perf::is_enabled() {
        return;
    }
    let mut fields: Vec<(&str, serde_json::Value)> = Vec::with_capacity(4);
    fields.push((
        "completed_serial",
        serde_json::Value::from(completed_serial as i64),
    ));
    if let Some(s) = override_serial {
        fields.push(("override_serial", serde_json::Value::from(s as i64)));
    }
    if let Some(t) = target {
        fields.push(("target", serde_json::Value::from(t)));
    }
    fields.push(("result", serde_json::Value::from(result)));
    crate::perf::event("video", "seek_override_clear", None, 0, &fields);
}

impl AvClock {
    /// `seek_serial` は `EngineActor` と共有する `Arc<AtomicU64>`。
    /// 構築側 (`VideoPlayer::open`) が 1 個作って両方に clone を渡す。
    pub fn new(initial_volume: f64, seek_serial: Arc<AtomicU64>) -> Self {
        Self::new_with_normalize(initial_volume, seek_serial, false, 1.0)
    }

    pub(crate) fn new_with_normalize(
        initial_volume: f64,
        seek_serial: Arc<AtomicU64>,
        normalize_enabled: bool,
        initial_normalize_gain: f64,
    ) -> Self {
        Self::new_with_normalize_boost(
            initial_volume,
            seek_serial,
            normalize_enabled,
            initial_normalize_gain,
            super::normalize_gain::NormalizeBoostLevel::default(),
        )
    }

    pub(crate) fn new_with_normalize_boost(
        initial_volume: f64,
        seek_serial: Arc<AtomicU64>,
        normalize_enabled: bool,
        initial_normalize_gain: f64,
        normalize_boost_level: super::normalize_gain::NormalizeBoostLevel,
    ) -> Self {
        Self::new_with_audio_levels(
            initial_volume,
            seek_serial,
            normalize_enabled,
            initial_normalize_gain,
            normalize_boost_level,
            Arc::new(super::stem_source::StemMixLevels::default()),
        )
    }

    pub(crate) fn new_with_audio_levels(
        initial_volume: f64,
        seek_serial: Arc<AtomicU64>,
        normalize_enabled: bool,
        initial_normalize_gain: f64,
        normalize_boost_level: super::normalize_gain::NormalizeBoostLevel,
        stem_levels: Arc<super::stem_source::StemMixLevels>,
    ) -> Self {
        // 初期 anchor は (pts=0.0、wall=now、Frozen)。
        // playing=false / audio_active=false の間は now_secs() が anchor PTS を
        // そのまま返す挙動を再現するため、Frozen で開始するのが等価。
        let master_clock = MasterClock::with_anchor(ClockAnchor::frozen_at(0.0));
        Self {
            master_clock,
            playing: AtomicBool::new(false),
            idle_prepare_wake: std::sync::OnceLock::new(),
            seek_request: Mutex::new(None),
            #[cfg(test)]
            seek_requests_owned_by_test: AtomicBool::new(false),
            #[cfg(test)]
            demux_packet_gate: Mutex::new(None),
            #[cfg(test)]
            demux_after_audio_packet_gate: Mutex::new(None),
            #[cfg(test)]
            fail_next_demux_seek: AtomicBool::new(false),
            #[cfg(test)]
            demux_seek_gate: Mutex::new(None),
            #[cfg(test)]
            audio_before_output_gate: Mutex::new(None),
            #[cfg(test)]
            audio_full_output_gate: Mutex::new(None),
            #[cfg(test)]
            demux_audio_backpressure_gate: Mutex::new(None),
            #[cfg(test)]
            demux_seek_observer: Mutex::new(None),
            #[cfg(test)]
            fail_next_audio_setup: AtomicBool::new(false),
            #[cfg(test)]
            fail_next_audio_flush: AtomicBool::new(false),
            audio_worker_exited: AtomicBool::new(false),
            audio_eos: Mutex::new(AudioEos::Decoding),
            video_epoch: Mutex::new(VideoEpochState {
                eos: VideoEos::Decoding,
                loop_picture_end: None,
            }),
            seek_serial,
            seek_target_override_bits: AtomicU64::new(SEEK_NONE),
            seek_override_serial: AtomicU64::new(0),
            frame_step_serial: AtomicU64::new(u64::MAX),
            interrupted_seek_serial: AtomicU64::new(0),
            audio_bookkeeping: AudioBookkeeping::new(),
            playback_speed_bits: AtomicU64::new(1.0_f64.to_bits()),
            playback_speed_update_lock: Mutex::new(()),
            audio_tx_accounting_epoch: AtomicU64::new(0),
            audio_active: AtomicBool::new(false),
            audio_lane_lost: AtomicBool::new(false),
            audio_output_request: std::sync::OnceLock::new(),
            audio_track_selection: std::sync::OnceLock::new(),
            audio_preroll_suspended: AtomicBool::new(false),
            demux_exhausted: AtomicBool::new(false),
            decode_failed: AtomicBool::new(false),
            volume_bits: AtomicU64::new(
                crate::settings::clamp_video_volume(initial_volume).to_bits(),
            ),
            muted: AtomicBool::new(false),
            remote_local_mute_owner: AtomicU64::new(0),
            next_remote_local_mute_owner: AtomicU64::new(1),
            limiter_ceiling_hit_seq: AtomicU64::new(0),
            normalize_boost_level,
            stem_playback: super::stem_source::StemPlayback::new(stem_levels),
            normalize_gain_table: super::normalize_gain::NormalizeGainTable::new(
                normalize_enabled,
                initial_normalize_gain,
            ),
        }
    }

    pub fn playback_speed(&self) -> f64 {
        clamp_playback_speed(f64::from_bits(
            self.playback_speed_bits.load(Ordering::Acquire),
        ))
    }

    /// Speed of clock interpolation at the current anchor. Use this for
    /// scheduling against now_secs(), while playback_speed() is the setting.
    pub(crate) fn anchor_speed(&self) -> f64 {
        self.master_clock.anchor().speed
    }

    pub fn set_playback_speed(&self, speed: f64) {
        let _update_guard = self
            .playback_speed_update_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let speed = clamp_playback_speed(speed);
        let old = self.playback_speed();
        if (old - speed).abs() < 1.0e-9 {
            return;
        }

        let anchor = self.master_clock.anchor();
        let anchor = if anchor.source == ClockSource::Audio {
            // Keep the last callback's PTS, wall time and actual output speed.
            None
        } else {
            Some(ClockAnchor {
                pts_secs: self.now_secs(),
                wall_at_anchor: Instant::now(),
                speed,
                ..anchor
            })
        };
        if self.audio_tx_accounting_epoch() % 2 != 0 {
            self.audio_tx_accounting_epoch
                .fetch_add(1, Ordering::AcqRel);
        }
        // Odd epoch = accounting transition. Decoders wait for a stable even epoch,
        // while in-flight old-epoch add/sub calls become no-ops.
        self.audio_tx_accounting_epoch
            .fetch_add(1, Ordering::AcqRel);
        let _epoch_guard = AudioTxAccountingEpochGuard {
            epoch: &self.audio_tx_accounting_epoch,
        };
        if let Some(anchor) = anchor {
            self.master_clock.set_anchor_unless_audio(anchor);
        }
        self.playback_speed_bits
            .store(speed.to_bits(), Ordering::Release);
        // Frames already in audio_tx were accounted with the previous speed.
        // Keep the audio samples valid, but invalidate only their tx accounting.
        self.zero_audio_tx_queued_secs();
    }

    pub fn audio_tx_accounting_epoch(&self) -> u64 {
        self.audio_tx_accounting_epoch.load(Ordering::Acquire)
    }

    pub fn audio_tx_accounting_snapshot(&self) -> (f64, u64) {
        loop {
            let epoch_before = self.audio_tx_accounting_epoch();
            if epoch_before % 2 != 0 {
                std::hint::spin_loop();
                continue;
            }
            let speed = self.playback_speed();
            let epoch_after = self.audio_tx_accounting_epoch();
            if epoch_before == epoch_after {
                return (speed, epoch_before);
            }
        }
    }

    pub fn add_audio_tx_queued_secs_for_epoch(&self, delta_secs: f64, epoch: u64) {
        // This accounting entry alone takes request.inner; callers hold no AudioBuffer.
        // Render/pump clock publication methods below never reenter the request.
        let update = || {
            if self.audio_tx_accounting_epoch() == epoch {
                self.add_audio_tx_queued_secs(delta_secs);
            }
        };
        if let Some(request) = self.audio_output_request.get() {
            request.if_ready(update);
        } else {
            update();
        }
    }

    /// 音声スレッドが「ちょうどこの PTS のサンプルを出力した」と報告する。
    /// **audio_active 状態は変更しない** — silent な fill_output (= 真の音声無し) で
    /// この関数が呼ばれた場合、勝手に audio master 化してしまうのを防ぐため、
    /// activate は `notify_audio_active` 経由で明示的に行う。
    ///
    /// ⚠️ 単調性ガード: 入力 pts が **前回 anchor の audio pts** より小さい (= 後退)
    /// 場合、前回値で固定して後退させない。post-seek の最初の数フレームで古い
    /// pts が後追いで届くケースで UI が逆方向にジャンプしないように。
    ///
    /// 過去実装は `pts_secs.max(self.now_secs())` で **wall extrapolation 値** と
    /// 比較していたが、これだと cpal callback の wall jitter で `now_secs()` が
    /// `pts_secs` より進む → anchor が wall に強制ロック → 長時間 wall pace で進む
    /// → video PTS (30fps 一定) を pace_now が確実に追い越し、decoder が永遠に
    /// catch-up モード = 全フレームカクつき、という実害が出た。前回 anchor PTS と
    /// 比較するなら、wall extrapolation の影響を受けない。
    ///
    /// **設計メモ (= Phase 9.A wall-rate cap の位置付け)**:
    /// 旧版は `fill_output` が silence 出力中も `next_pts_secs` を full want 分
    /// 進めるバグがあり、cpal pre-fill burst で anchor pts が wall の 2.5x 速で
    /// 前進していた。これを後段で cap する `wall_dt + 5ms jitter` 上限ロジックは
    /// 当時 **対症療法** だった。
    ///
    /// 現行版は `fill_output` 側で **実消費サンプル数のみ pts 進行** するよう上流
    /// で正確化済 (= bookkeeping バグ自体が消えた)。理論的には cap 不要だが、
    /// **buffer 非空での stream pre-fill burst** (= pump thread が `stream.play()`
    /// より先に samples を push してしまうケース) では、callback が wall より速く
    /// 連続 pop して `real_consumed` が wall 進行を超える可能性が残る。
    /// 2026-05-03 の実機ログでは、旧式の固定 5ms slack が短周期 callback ごとに
    /// 再付与され、audio master が約 1.39x で進むケースが確認された。
    ///
    /// そのため cap は **defensive safety net** として保持する:
    /// - 通常動作では `pts_secs - prev.pts_secs ≈ wall_dt` で cap 無効
    /// - pre-fill burst 等の異常系で `wall_dt * 1.02` を超える進行を頭打ち
    /// - コスト: 1 atomic load + Instant::now + 比較 ≈ 数十 ns (RT 影響無視できる)
    ///
    /// 実機 perf-log smoke で「pace/wall ≈ 1.0 (= cap 無発動)」を確認できた段階で、
    /// 次のリファクタ機会に cap 撤去を再検討する。
    /// `last_speed` is the rate of the final consumed chunk; `max_speed` is the
    /// largest rate consumed during this callback, used for the wall-rate cap.
    pub fn set_audio_pts(&self, pts_secs: f64, last_speed: f64, max_speed: f64) {
        let prev = self.master_clock.anchor();
        let wall = audio_output_wall_now();
        let prev_audio_pts = if matches!(prev.source, ClockSource::Audio) {
            prev.pts_secs
        } else {
            f64::NEG_INFINITY
        };
        // wall-rate cap: defensive safety net (詳細は doc コメント参照)。
        let capped = if matches!(prev.source, ClockSource::Audio) {
            // 前回 anchor が Audio source = 連続的 audio update。wall 経過量で cap。
            //
            // 旧実装は `wall_dt + 5ms` を許容していたが、WASAPI/cpal callback が
            // 小さい間隔で続く環境では、その 5ms が callback ごとに積み上がって
            // audio master clock が 1.3x 以上で進むことがあった。許容は固定値ではなく
            // wall 経過に対する小さい倍率にして、短周期 callback でも累積しないようにする。
            let wall_dt = wall
                .saturating_duration_since(prev.wall_at_anchor)
                .as_secs_f64();
            let max_audio_clock_rate = if max_speed < 1.0 { 1.10 } else { 1.02 };
            let max_advance = wall_dt * max_audio_clock_rate * max_speed;
            (pts_secs - prev.pts_secs).min(max_advance).max(0.0) + prev.pts_secs
        } else {
            // 前回 Wall/Frozen → audio 起動直後 / seek 直後の起点。cap 無効化
            // (= seek target 等の絶対位置を尊重)。
            pts_secs
        };
        let monotonic = capped.max(prev_audio_pts);
        self.write_audio_anchor_at(monotonic, wall, last_speed);
    }

    /// A playing callback consumed no samples (underrun or audio ended).
    /// Follow the setting until another callback reports actual audio.
    pub(crate) fn use_setting_speed_without_audio(&self) {
        self.master_clock
            .set_audio_speed_preserving_position(self.playback_speed(), audio_output_wall_now);
    }

    /// **Wall** anchor で全置換する内部ヘルパ。
    /// 用途: 音声無し (audio_active=false) の場合の wall extrapolation 起点設定。
    /// `set_fallback_anchor` から呼ばれる。`notify_seek_completed` の audio_active=false
    /// 経路もここを通る。
    ///
    /// 旧版は audio_active を見て Audio/Wall を選んでいたが、`set_fallback_anchor()`
    /// の呼び出し直後に pump が `notify_audio_active()` した場合、video frame PTS が
    /// audio master anchor になる race があった。
    /// この helper は **常に Wall** を書く。Audio source は `write_audio_anchor_at`
    /// 経由でのみ書ける。
    fn write_fallback_anchor_at(&self, pts: f64, wall: Instant) {
        self.master_clock
            .set_anchor(ClockAnchor::wall(pts, wall).with_speed(self.playback_speed()));
    }

    /// **Audio** anchor で全置換する内部ヘルパ。
    /// 用途: audio actor (cpal callback / pump) が報告した実 audio PTS を anchor 化する。
    /// Phase 2b: MasterClock に Audio source で書く。
    fn write_audio_anchor_at(&self, pts: f64, wall: Instant, speed: f64) {
        self.master_clock
            .set_anchor(ClockAnchor::audio(pts, wall).with_speed(speed));
    }

    /// **PDC latency 変化時専用** の anchor 強制再設定。
    /// `set_audio_pts` の wall-rate cap + monotonic guard を **両方バイパス** して
    /// 指定値で anchor を全置換する (= source は Audio に維持)。
    ///
    /// 使い道: VST プラグインの latency が変化した瞬間。video clock の anchor を
    /// 新しい `pts_for_video` に飛ばすことで、長時間の凍結 (= monotonic guard が
    /// 後退を防ぐため、latency 増加分だけ pts_now が追いつくまで止まる) を回避し、
    /// **映像が前後にジャンプ**する挙動にする (= ユーザー要望)。
    ///
    /// シーク本体 (= `notify_seek_completed`) との違い:
    /// - シークは seek_serial を進めて pump も flush するが、こちらは latency 変化のみで
    ///   seek_serial は維持する (= 通常の audio 経路を継続)
    /// - 短時間の audio バッファ ~300ms 分は古い latency で処理されているが、
    ///   その間は新 latency 基準で映像位置が表示される (= 厳密には 300ms 以内
    ///   ずれる可能性あり、許容)
    pub fn set_audio_pts_jump(&self, pts_secs: f64, last_speed: f64) {
        let wall = audio_output_wall_now();
        let pts = pts_secs.max(0.0);
        self.write_audio_anchor_at(pts, wall, last_speed);
    }

    /// EOF 時に再生位置を duration に進めたいが、audio_active 状態は変えたくない
    /// ケース (audioless 動画でも duration まで進めて停止アニメを揃えるため)。
    pub fn set_position_at_eof(&self, pts_secs: f64) {
        // EOF 時は時間進行を止める (= 元コードでも recorded_at を今にしていたので
        // 直後の経過は 0)。ここでは Frozen anchor で書く。
        self.master_clock
            .set_anchor(ClockAnchor::frozen_at(pts_secs).with_speed(self.playback_speed()));
    }

    /// 一時停止状態の表示位置を指定 PTS に固定する。
    ///
    /// frame-step の post-seek では音声 callback が drain されないため、通常の
    /// audio 側 override 解除を待つと seek 中扱いが残り、後続フレームを強制表示
    /// してしまう。表示した 1 枚の PTS で Frozen anchor を張り直すための helper。
    pub fn set_paused_position(&self, pts_secs: f64) {
        self.master_clock.set_anchor(
            ClockAnchor::frozen_at(pts_secs.max(0.0)).with_speed(self.playback_speed()),
        );
    }

    #[cfg(test)]
    pub(super) fn anchor_pts_for_test(&self) -> f64 {
        self.anchor_for_test().pts_secs
    }

    #[cfg(test)]
    pub(super) fn anchor_for_test(&self) -> ClockAnchor {
        self.master_clock.anchor()
    }

    #[cfg(test)]
    pub(super) fn freeze_anchor_for_test(&self) {
        // Preserve the actual AvClock anchor PTS and playing flag; suppress only
        // wall extrapolation so headless boundary ticks read an exact position.
        let pts = self.master_clock.anchor().pts_secs;
        self.set_paused_position(pts);
    }

    /// **EngineActor 専用**: `Buffering` / `Seeking` / `Loading` / `Paused` / `Eof` の
    /// いずれかに遷移したときに呼ぶ。anchor を指定 pts で Frozen にし、`playing` フラグを
    /// false に下げる。`now_secs()` は pts をそのまま返すようになり、wall extrapolation が
    /// 止まる (= presenter / decoder が「未起動状態の clock を進行中と誤認」しなくなる)。
    ///
    /// 既存 `set_playing(false)` との違い:
    /// - `set_playing(false)`: 現 `now_secs()` (= extrapolation 結果) で freeze する。
    ///   `EngineActor` の transition が指定する **正確な pts** を維持できない。
    /// - `engine_freeze_at(pts)`: 指定 pts で freeze する。`EngineActor` の MasterClock
    ///   と AvClock が完全に一致する。
    pub fn engine_freeze_at(&self, pts_secs: f64) {
        let pts = pts_secs.max(0.0);
        self.master_clock
            .set_anchor(ClockAnchor::frozen_at(pts).with_speed(self.playback_speed()));
        // anchor を先に Frozen に書いてから playing=false (= now_secs が anchor.pts_secs
        // を返す状態) に降ろす。順序を逆にすると、playing=false → anchor 書き換え前の
        // ごく短い間に extrapolation 結果がリークする可能性がある。
        self.publish_playing(false);
    }

    /// **EngineActor 専用**: `Playing` 遷移時に呼ぶ。anchor を指定値 (Audio/Wall source)
    /// に置き換え、`playing` フラグを true に上げる。`now_secs()` が anchor source に
    /// 応じた extrapolation を返すようになる。
    ///
    /// 呼び出し元の責務:
    /// - anchor.source は `ClockSource::Audio` または `ClockSource::Wall` (Frozen 不可)。
    ///   debug_assert! で検査する。
    /// - anchor.wall_at_anchor は「Playing 入場の今」(= Instant::now())。BufferReady
    ///   時点の古い wall を使わない (= Codex P2-1、actor.rs::try_transition_from_buffering
    ///   のコメント参照)。
    pub fn engine_start_playing(&self, anchor: ClockAnchor) {
        debug_assert!(
            !matches!(anchor.source, ClockSource::Frozen),
            "engine_start_playing requires non-Frozen anchor"
        );
        let anchor = anchor.with_speed(self.playback_speed());
        self.master_clock.set_anchor(anchor);
        self.publish_playing(true);
    }

    /// 真の音声フレームが pump に到達した時に呼ぶ。これで `audio_active = true`
    /// になり、`now_secs()` が audio master モードに切り替わる。
    pub fn notify_audio_active(&self) {
        self.audio_active.store(true, Ordering::Release);
    }

    /// 音声ストリームが無い / 出力起動失敗のときに呼ぶ。`now_secs()` は wall clock
    /// fallback で進行する。
    pub fn mark_audio_inactive(&self) {
        self.audio_active.store(false, Ordering::Release);
    }

    pub(super) fn mark_audio_lane_lost(&self) {
        self.audio_lane_lost.store(true, Ordering::Release);
        self.mark_audio_inactive();
    }

    pub(super) fn audio_lane_lost(&self) -> bool {
        self.audio_lane_lost.load(Ordering::Acquire)
    }

    pub fn is_audio_active(&self) -> bool {
        self.audio_active.load(Ordering::Acquire)
    }

    /// 現在の理想的な再生位置 (秒) を返す。
    /// - シーク中 (override 設定中) は target を返す
    /// - playing=true → MasterClock の extrapolation を返す
    /// - playing=false → anchor PTS をそのまま返す (時間進行停止)
    ///
    /// Phase 2b: 旧 audio_active / audio_pts / fallback_pts の分岐は MasterClock の
    /// `ClockSource` (Audio/Wall) で表現済。`set_audio_pts` / `set_fallback_anchor`
    /// が anchor source を適切に設定しているので、この関数では override と playing
    /// の制御だけ行う。
    pub fn now_secs(&self) -> f64 {
        let override_bits = self.seek_target_override_bits.load(Ordering::Acquire);
        if override_bits != SEEK_NONE {
            return f64::from_bits(override_bits);
        }
        let playing = self.playing.load(Ordering::Acquire);
        let anchor = self.master_clock.anchor();
        if !playing {
            // 一時停止中はスナップショット (extrapolation 停止)。
            return anchor.pts_secs;
        }
        // playing=true: MasterClock の Audio/Wall extrapolation を活かす。
        // Frozen anchor (= 構築直後で set_*_anchor が一度も呼ばれていない) は、
        // playing=true でも extrapolation せず anchor PTS をそのまま返す
        // (= 旧コード `recorded == 0` 判定と等価)。
        if matches!(anchor.source, ClockSource::Frozen) {
            return anchor.pts_secs;
        }
        self.master_clock.now_secs()
    }

    /// decoder のペーシングが「自分が今の clock からどれだけ先行しているか」を
    /// 判定するために使う。`now_secs()` をそのまま返す (audio master / fallback
    /// wall のどちらかに対して 100ms 先までしか先行させない)。
    ///
    /// 注意: `displayed_video_pts + wall経過` を `max` で混ぜると、tick が表示
    /// しない期間 (queue 全部 future) でも wall が進んで extrapolation が暴走し、
    /// decoder が UI 進捗を過大評価 → pacing 止まる → drop に陥る。
    pub fn video_pacing_now_secs(&self) -> f64 {
        self.now_secs()
    }

    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Acquire)
    }

    /// 再生/一時停止を切り替える。一時停止時は anchor を「現在時刻スナップショット」
    /// に固定し、再生再開時は wall 起点を「今」に巻き戻して時間ジャンプを抑える。
    /// Phase 2b: MasterClock 経由で anchor を更新。
    pub fn set_playing(&self, playing: bool) {
        if playing == self.playing.load(Ordering::Acquire) {
            return;
        }
        let wall_now = Instant::now();
        if playing {
            // 再生再開: 現 anchor の pts をそのまま使い、wall 起点を「今」に書き換える。
            // audio_active=true → Audio source、false → Wall source。
            let cur = self.master_clock.anchor();
            let speed = self.playback_speed();
            let source = if self.audio_active.load(Ordering::Acquire) {
                ClockSource::Audio
            } else {
                ClockSource::Wall
            };
            self.master_clock.set_anchor(ClockAnchor {
                pts_secs: cur.pts_secs,
                wall_at_anchor: wall_now,
                speed,
                source,
            });
        } else {
            // 一時停止: 現時点の now_secs() で Frozen に固定。
            let frozen_pts = self.now_secs();
            self.master_clock
                .set_anchor(ClockAnchor::frozen_at(frozen_pts).with_speed(self.playback_speed()));
        }
        self.publish_playing(playing);
    }

    pub(crate) fn set_idle_prepare_waker(&self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        let _ = self.idle_prepare_wake.set(wake);
    }
    pub(super) fn wake_idle_prepare(&self) {
        if let Some(wake) = self.idle_prepare_wake.get() {
            wake();
        }
    }
    fn publish_playing(&self, value: bool) {
        let old = self.playing.swap(value, Ordering::AcqRel);
        if old != value {
            self.wake_idle_prepare();
        }
    }

    /// シーク要求を出す。デコーダは [`AvClock::take_seek_request`] で取り出す。
    ///
    /// 全ての seek は `av_seek_frame(AVSEEK_FLAG_BACKWARD)` で target 以前の keyframe
    /// へ移動し、video/audio とも target まで preroll trim してから再開する。
    /// keyframe preview は表示しないため、細かい相対 seek でも映像が逆方向に跳ねない。
    pub fn request_seek(&self, target_secs: f64) {
        self.request_seek_with_before_publish(target_secs, || {});
    }

    /// Test seam for the interval where the live serial has advanced but the
    /// seek request is not yet visible to demux.
    #[cfg(test)]
    pub(super) fn request_seek_before_publish_for_test(
        &self,
        target_secs: f64,
        before_publish: impl FnOnce(),
    ) {
        self.request_seek_with_before_publish(target_secs, before_publish);
    }

    #[cfg(test)]
    pub(super) fn gate_next_demux_packet_for_test(
        &self,
    ) -> (
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::SyncSender<()>,
    ) {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(0);
        *self.demux_packet_gate.lock().unwrap() = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    #[cfg(test)]
    pub(super) fn wait_at_demux_packet_gate_for_test(&self) {
        if let Some((entered_tx, release_rx)) = self.demux_packet_gate.lock().unwrap().take() {
            let _ = entered_tx.send(());
            let _ = release_rx.recv();
        }
    }

    #[cfg(test)]
    pub(super) fn gate_after_audio_packet_for_test(
        &self,
    ) -> (
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::SyncSender<()>,
    ) {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(0);
        *self.demux_after_audio_packet_gate.lock().unwrap() = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    #[cfg(test)]
    pub(super) fn wait_after_audio_packet_for_test(&self) {
        if let Some((entered_tx, release_rx)) =
            self.demux_after_audio_packet_gate.lock().unwrap().take()
        {
            let _ = entered_tx.send(());
            let _ = release_rx.recv();
        }
    }

    #[cfg(test)]
    pub(super) fn fail_next_demux_seek_for_test(&self) {
        self.fail_next_demux_seek.store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(super) fn take_demux_seek_failure_for_test(&self) -> bool {
        self.fail_next_demux_seek.swap(false, Ordering::AcqRel)
    }

    /// Pause a real seek at a cancellation checkpoint, after audio setup has
    /// been prepared. The skip count can place this after a demux read.
    #[cfg(test)]
    pub(super) fn gate_demux_seek_for_test(
        &self,
        skip: usize,
    ) -> (
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::SyncSender<()>,
    ) {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(0);
        *self.demux_seek_gate.lock().unwrap() = Some((skip, entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    #[cfg(test)]
    pub(super) fn wait_at_demux_seek_gate_for_test(&self) {
        let gate = {
            let mut guard = self.demux_seek_gate.lock().unwrap();
            if let Some((skip, _, _)) = guard.as_mut() {
                if *skip > 0 {
                    *skip -= 1;
                    return;
                }
            }
            guard.take()
        };
        if let Some((_, entered_tx, release_rx)) = gate {
            let _ = entered_tx.send(());
            let _ = release_rx.recv();
        }
    }

    /// Hold the next PCM send so a test can close its receiver first.
    /// Release/disconnect always unblocks the real audio worker.
    #[cfg(test)]
    pub(super) fn gate_before_audio_output_for_test(
        &self,
    ) -> (
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::SyncSender<()>,
    ) {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(0);
        *self.audio_before_output_gate.lock().unwrap() = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    #[cfg(test)]
    pub(super) fn wait_before_audio_output_for_test(&self) {
        let gate = self.audio_before_output_gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            let _ = entered.send(());
            let _ = release.recv();
        }
    }

    /// Hold the real audio worker at its full PCM output, without replacing any
    /// production channel or decoder. Release/disconnect always unblocks it.
    #[cfg(test)]
    pub(super) fn gate_full_audio_output_for_test(
        &self,
    ) -> (
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::SyncSender<()>,
    ) {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(0);
        *self.audio_full_output_gate.lock().unwrap() = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    #[cfg(test)]
    pub(super) fn wait_at_full_audio_output_for_test(&self) {
        let gate = self.audio_full_output_gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            let _ = entered.send(());
            let _ = release.recv();
        }
    }

    /// Stop demux only once its old video overflow is empty and audio sending
    /// really timed out. This lets the test publish seek at that exact boundary.
    #[cfg(test)]
    pub(super) fn gate_demux_audio_backpressure_for_test(
        &self,
    ) -> (
        std::sync::mpsc::Receiver<usize>,
        std::sync::mpsc::SyncSender<()>,
    ) {
        let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(0);
        *self.demux_audio_backpressure_gate.lock().unwrap() = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }

    #[cfg(test)]
    pub(super) fn wait_at_demux_audio_backpressure_for_test(&self, pending_video_packets: usize) {
        if pending_video_packets != 0 {
            return;
        }
        let gate = self.demux_audio_backpressure_gate.lock().unwrap().take();
        if let Some((entered, release)) = gate {
            let _ = entered.send(pending_video_packets);
            let _ = release.recv();
        }
    }

    #[cfg(test)]
    pub(super) fn observe_next_demux_seek_for_test(
        &self,
    ) -> std::sync::mpsc::Receiver<DemuxSeekObservation> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        *self.demux_seek_observer.lock().unwrap() = Some(tx);
        rx
    }

    #[cfg(test)]
    pub(super) fn record_demux_seek_for_test(&self, observation: DemuxSeekObservation) {
        if let Some(tx) = self.demux_seek_observer.lock().unwrap().take() {
            let _ = tx.try_send(observation);
        }
    }

    #[cfg(test)]
    pub(super) fn seek_serial_for_test(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.seek_serial)
    }

    #[cfg(test)]
    pub(super) fn fail_next_audio_setup_for_test(&self) {
        self.fail_next_audio_setup.store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(super) fn take_audio_setup_failure_for_test(&self) -> bool {
        self.fail_next_audio_setup.swap(false, Ordering::AcqRel)
    }

    #[cfg(test)]
    pub(super) fn fail_next_audio_flush_for_test(&self) {
        self.fail_next_audio_flush.store(true, Ordering::Release);
    }

    #[cfg(test)]
    pub(super) fn take_audio_flush_failure_for_test(&self) -> bool {
        self.fail_next_audio_flush.swap(false, Ordering::AcqRel)
    }

    pub(super) fn note_audio_worker_exit(&self) {
        self.audio_worker_exited.store(true, Ordering::Release);
    }

    pub(super) fn audio_worker_exited(&self) -> bool {
        self.audio_worker_exited.load(Ordering::Acquire)
    }

    pub(super) fn note_audio_decoded_eos(&self, serial: u64) {
        let mut state = self.audio_eos.lock().unwrap();
        if serial == self.current_seek_serial() && *state == AudioEos::Decoding {
            *state = AudioEos::Decoded(serial);
        }
    }

    /// True once this generation cannot emit any further decoded frames.
    pub(super) fn audio_decode_finished(&self, serial: u64) -> bool {
        let state = self.audio_eos.lock().unwrap();
        serial == self.current_seek_serial()
            && matches!(*state, AudioEos::Decoded(s) | AudioEos::Draining(s) | AudioEos::Complete(s) if s == serial)
    }

    pub(super) fn audio_decoded_eos(&self, serial: u64) -> bool {
        let state = self.audio_eos.lock().unwrap();
        serial == self.current_seek_serial() && *state == AudioEos::Decoded(serial)
    }

    pub(super) fn begin_audio_tail(&self, serial: u64) -> bool {
        let mut state = self.audio_eos.lock().unwrap();
        if serial == self.current_seek_serial() && *state == AudioEos::Decoded(serial) {
            *state = AudioEos::Draining(serial);
            true
        } else {
            false
        }
    }

    pub(super) fn complete_audio_tail(&self, serial: u64) -> bool {
        let mut state = self.audio_eos.lock().unwrap();
        if serial == self.current_seek_serial() && *state == AudioEos::Draining(serial) {
            *state = AudioEos::Complete(serial);
            true
        } else {
            false
        }
    }

    pub(super) fn audio_tail_complete(&self) -> bool {
        let state = self.audio_eos.lock().unwrap();
        *state == AudioEos::Complete(self.current_seek_serial())
    }

    pub(super) fn note_video_decoded_eos(&self, serial: u64) {
        let mut state = self.video_epoch.lock().unwrap();
        if serial == self.current_seek_serial() && state.eos == VideoEos::Decoding {
            state.eos = VideoEos::Decoded(serial);
        }
    }

    pub(super) fn video_decoded_eos(&self, serial: u64) -> bool {
        let state = self.video_epoch.lock().unwrap();
        serial == self.current_seek_serial() && state.eos == VideoEos::Decoded(serial)
    }

    pub(super) fn complete_video_tail(&self, serial: u64) -> bool {
        let mut state = self.video_epoch.lock().unwrap();
        if serial == self.current_seek_serial() && state.eos == VideoEos::Decoded(serial) {
            state.eos = VideoEos::Complete(serial);
            true
        } else {
            false
        }
    }

    pub(super) fn video_tail_complete(&self) -> bool {
        let state = self.video_epoch.lock().unwrap();
        state.eos == VideoEos::Complete(self.current_seek_serial())
    }

    fn begin_seek_audio_eos(&self, target_secs: f64) -> u64 {
        let mut state = self.audio_eos.lock().unwrap();
        let mut video_state = self.video_epoch.lock().unwrap();
        self.demux_exhausted.store(false, Ordering::Release);
        let serial = self.seek_serial.fetch_add(1, Ordering::AcqRel) + 1;
        *state = AudioEos::Decoding;
        video_state.eos = VideoEos::Decoding;
        video_state.loop_picture_end = None;
        self.seek_override_serial.store(serial, Ordering::Release);
        self.seek_target_override_bits
            .store(target_secs.to_bits(), Ordering::Release);
        serial
    }

    fn request_seek_with_before_publish(&self, target_secs: f64, before_publish: impl FnOnce()) {
        let clamped = target_secs.max(0.0);
        // post-EOF seek サポート: tick が EOF を見て pause しないように先にクリア。
        // decoder の EOF wait ループも peek_seek_request_pending で起床する。
        let new_serial = self.begin_seek_audio_eos(clamped);
        before_publish();
        let mut guard = self.seek_request.lock().unwrap();
        *guard = Some(SeekRequest {
            target_secs: clamped,
            serial: new_serial,
            kind: SeekRequestKind::Precise,
        });
        if crate::perf::is_enabled() {
            crate::perf::event(
                "video",
                "seek_override_set",
                None,
                0,
                &[
                    ("target", serde_json::Value::from(clamped)),
                    ("serial", serde_json::Value::from(new_serial as i64)),
                    // **field name は `seek_kind`** (Codex P3 助言): perf JSON の top-level
                    // `kind` (= イベント種別 = "seek_override_set") と衝突するため、
                    // 単に "kind" にすると JSON シリアライザでどちらかが上書きされ、
                    // ログに残らないケースがあった (実ログで kind=seek_override_set 固定)。
                    ("seek_kind", serde_json::Value::from("precise")),
                ],
            );
        }
    }

    /// メインの動画 decoder で隣接フレームを探す frame-step 専用 seek。
    ///
    /// `seek_start_secs` は keyframe へ戻るための demux target、`base_secs` は
    /// 現在表示中の基準 PTS。UI の seek override は base に固定し、decoder が
    /// 実際に表示した 1 枚の PTS で後から張り直す。
    pub fn request_frame_step_seek(&self, seek_start_secs: f64, base_secs: f64, direction: i32) {
        self.request_frame_step_seek_with_before_publish(
            seek_start_secs,
            base_secs,
            direction,
            || {},
        );
    }

    pub(super) fn request_frame_step_seek_with_before_publish(
        &self,
        seek_start_secs: f64,
        base_secs: f64,
        direction: i32,
        before_publish: impl FnOnce(),
    ) {
        let seek_start = seek_start_secs.max(0.0);
        let base = base_secs.max(0.0);
        let direction = direction.signum();
        let new_serial = self.begin_seek_audio_eos(base);
        self.frame_step_serial.store(new_serial, Ordering::Release);
        before_publish();
        let mut guard = self.seek_request.lock().unwrap();
        *guard = Some(SeekRequest {
            target_secs: seek_start,
            serial: new_serial,
            kind: SeekRequestKind::FrameStep {
                base_secs: base,
                direction,
            },
        });
        if crate::perf::is_enabled() {
            crate::perf::event(
                "video",
                "seek_override_set",
                None,
                0,
                &[
                    ("target", serde_json::Value::from(base)),
                    ("seek_start", serde_json::Value::from(seek_start)),
                    ("serial", serde_json::Value::from(new_serial as i64)),
                    ("seek_kind", serde_json::Value::from("frame_step")),
                    ("direction", serde_json::Value::from(direction as i64)),
                ],
            );
        }
    }

    /// Only a still-pending override owned by this frame-step frame qualifies.
    pub fn is_pending_frame_step(&self, serial: u64) -> bool {
        self.is_seeking()
            && self.seek_override_serial.load(Ordering::Acquire) == serial
            && self.frame_step_serial.load(Ordering::Acquire) == serial
    }

    /// 現在 seek の override が立っているか (= seek 完了待ち)。tick が EOF 検出を
    /// 抑制するために使う。
    pub fn is_seeking(&self) -> bool {
        self.seek_target_override_bits.load(Ordering::Acquire) != SEEK_NONE
    }

    /// demux の先読み完了を通知する。再生 state / clock は停止しない。
    pub fn notify_demux_exhausted(&self) {
        self.demux_exhausted.store(true, Ordering::Release);
    }
    pub fn clear_demux_exhausted(&self) {
        self.demux_exhausted.store(false, Ordering::Release);
    }
    /// 入力終端。再生終了は EngineActor の published Eof が所有する。
    pub fn is_demux_exhausted(&self) -> bool {
        self.demux_exhausted.load(Ordering::Acquire)
    }
    /// video decode thread が致命的なエラーで exit したことを通知する。
    /// `set_decode_failed(true)` 後、`VideoPlayer::tick()` が `decode_failed()` を
    /// 取り込んで `error` に転写する (Codex P2 2026-05-15)。
    pub fn set_decode_failed(&self, failed: bool) {
        self.decode_failed.store(failed, Ordering::Release);
    }
    pub fn decode_failed(&self) -> bool {
        self.decode_failed.load(Ordering::Acquire)
    }
    /// decoder の EOF wait が seek 要求を非破壊で確認するための peek。
    pub fn peek_seek_request_pending(&self) -> bool {
        self.seek_request.lock().unwrap().is_some()
    }

    /// デコーダ側で呼ぶ。pending なシーク要求があれば取り出す。
    pub(super) fn take_seek_request(&self) -> Option<SeekRequest> {
        self.seek_request.lock().unwrap().take()
    }

    /// Hand off future requests without cancelling workers or changing playback,
    /// selection, or seek state. Sharing the request mutex closes the interval
    /// between demux's ownership check and its destructive take.
    #[cfg(test)]
    pub(super) fn own_seek_requests_for_test(&self) {
        let _request = self.seek_request.lock().unwrap();
        self.seek_requests_owned_by_test
            .store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(super) fn take_demux_seek_request_for_test(&self) -> Option<SeekRequest> {
        let mut request = self.seek_request.lock().unwrap();
        if self.seek_requests_owned_by_test.load(Ordering::Relaxed) {
            None
        } else {
            request.take()
        }
    }

    /// 現在のシーク世代を返す。音声 RT コールバックが「自分のバッファが post-seek
    /// な世代に追いついているか」を判定するために使う。
    pub fn current_seek_serial(&self) -> u64 {
        self.seek_serial.load(Ordering::Acquire)
    }

    #[cfg(any(windows, test))]
    pub(super) fn frame_selection_snapshot(&self) -> FrameSelectionSnapshot {
        let state = self.video_epoch.lock().unwrap();
        // Override clearing only changes true to false in the same epoch; an old serial stays stale.
        FrameSelectionSnapshot {
            is_seeking: self.is_seeking(),
            serial: self.current_seek_serial(),
            loop_picture_end: state.loop_picture_end,
        }
    }

    pub(crate) fn set_loop_picture_end(&self, serial: u64, end: Option<f64>) {
        let mut state = self.video_epoch.lock().unwrap();
        if serial == self.current_seek_serial() && state.loop_picture_end != end {
            state.loop_picture_end = end;
        }
    }

    /// シーク完了通知。デコーダが seek 後の最初のフレームを送出した時点で呼ぶ。
    /// audio / fallback 両 anchor を `(target_pts, 今)` に書き直し、pre-seek の audio
    /// バッファ会計を 0 にリセットする。`set_audio_pts` の単調性ガードが、後追いで届く
    /// fill_output の値が一時的に過去にあっても巻き戻りを防ぐ。
    ///
    /// **注意**: この関数は `seek_target_override` をクリアしない。override クリアは
    /// fill_output 側 (post-seek 後最初の有効サンプル消費時) または UI tick 側
    /// (post-seek 後最初の動画フレーム到着時) で行う。音声のみの停止 seek は
    /// 実消費がないため、EngineActor の readiness 完了 → Paused 入場時に行う。
    pub fn notify_seek_completed(&self, new_pts: f64) {
        // recorded_at = 今 にしておき、now_secs を wall 推定で進める。後追いで届く実
        // audio pts が現在値より小さくても `set_audio_pts` の単調性ガードで後退を防ぐ。
        // sentinel 0 を入れる旧設計は cpal の HW バッファ drain (~500ms) 中 video が
        // 凍結する現象を起こしていた。
        // Phase 2b: 旧 audio anchor + fallback anchor の 2 経路 write を、MasterClock
        // の単一 anchor write に統合。audio_active に応じて Audio/Wall を選ぶ。
        let wall = Instant::now();
        if self.audio_active.load(Ordering::Acquire) {
            self.write_audio_anchor_at(new_pts, wall, self.playback_speed());
        } else {
            self.write_fallback_anchor_at(new_pts, wall);
        }
        // pre-seek の audio バッファ会計を 0 に (pacing が「audio 十分」と誤認して
        // decoder が sleep し新世代 audio packet を読まなくなる post-seek hang を防止)。
        self.audio_bookkeeping.reset();
    }

    /// post-seek 後の有効フレーム / サンプルを最初に消費した時、または音声のみの
    /// 停止 seek の readiness が完了した時に呼ぶ。
    /// **`completed_serial` (= 自分が処理した世代)** が現在の override 世代以上
    /// であり、かつ override_bits が cur_bits のままの場合のみ SEEK_NONE に置く。
    /// 音声経路 (fill_output)、UI 経路 (VideoPlayer::tick)、停止音声の engine 終端で共用する。
    pub fn clear_seek_target_override(&self, completed_serial: u64) {
        // ⚠️ load 順序が重要。**bits を先に load** → serial を validate → CAS の順。
        //
        // 逆順 (serial → bits → CAS) だと、serial load から bits load の間に
        // request_seek が来ると、cur_bits が **新世代 target** になり、後続の CAS が
        // 成功して新 override を誤って消してしまう (race)。
        //
        // bits を先に取れば、その後 request_seek が割り込んでも:
        //   - serial が進む → completed_serial < override_serial で早期 return、または
        //   - bits が新世代に変わる → CAS が expected 不一致で失敗 (誤クリアなし)
        let cur_bits = self.seek_target_override_bits.load(Ordering::Acquire);
        if cur_bits == SEEK_NONE {
            // 通常再生中の audio/video コールバックも毎フレーム到達するため
            // ここでは perflog しない (= flooding 回避)。
            return;
        }
        let override_serial = self.seek_override_serial.load(Ordering::Acquire);
        if completed_serial < override_serial {
            log_clear_result(
                completed_serial,
                Some(override_serial),
                None,
                RES_STALE_SERIAL,
            );
            return;
        }
        let cas_result = self.seek_target_override_bits.compare_exchange(
            cur_bits,
            SEEK_NONE,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        let result_str = if cas_result.is_ok() {
            RES_CLEARED
        } else {
            RES_CAS_FAILED
        };
        log_clear_result(
            completed_serial,
            Some(override_serial),
            Some(f64::from_bits(cur_bits)),
            result_str,
        );
    }

    /// seek 失敗時の後始末: anchor は触らずに pre-seek 音声会計だけ 0 リセット。
    /// `notify_seek_completed` を呼ぶと anchor が target に書き換わり、demux 位置と
    /// 整合しないクロック状態を作ってしまうため、失敗経路ではこちらを使う。
    pub fn reset_audio_bookkeeping_only(&self) {
        self.audio_bookkeeping.reset();
    }

    /// Aborting a seek retires its target; ordinary sample/frame consumption
    /// must only clear the override and leave this serial untouched.
    pub(super) fn mark_seek_interrupted(&self, serial: u64) {
        self.interrupted_seek_serial
            .fetch_max(serial, Ordering::AcqRel);
    }

    pub(super) fn seek_was_interrupted(&self, serial: u64) -> bool {
        self.interrupted_seek_serial.load(Ordering::Acquire) == serial
    }

    /// fallback wall clock を `(pts, 今)` に再アンカー。
    /// post-seek の override クリア前に呼ぶことで、`notify_seek_completed` 時点の
    /// 古い anchor が clear 直後に時間ジャンプするのを防ぐ (= 見た目フリッカー)。
    /// audio 経路は `set_audio_pts` で同等の役割を果たす。
    /// Phase 2b: MasterClock の Wall anchor として書く (audio_active=false 前提)。
    pub fn set_fallback_anchor(&self, pts: f64) {
        self.write_fallback_anchor_at(pts, Instant::now());
    }

    /// pump 後段 (= processed) ringbuffer 残量 (秒) を報告 (audio.rs から)。
    /// Phase 2a: `AudioBookkeeping` に委譲。
    pub fn set_audio_pump_buf_secs(&self, secs: f64) {
        self.audio_bookkeeping.set_pump_buf_secs(secs);
    }

    /// pump 後段 (= processed) ringbuffer 残量 (秒) を返す。診断ログ用。
    pub fn audio_processed_secs(&self) -> f64 {
        self.audio_bookkeeping.pump_buf_secs()
    }

    /// pump 前段 (= raw_pending) queue 残量 (秒) を報告 (audio.rs から、Codex 助言)。
    pub fn set_audio_raw_pending_secs(&self, secs: f64) {
        self.audio_bookkeeping.set_raw_pending_secs(secs);
    }

    /// pump 前段 (= raw_pending) queue 残量 (秒) を返す。診断ログ用。
    pub fn audio_raw_pending_secs(&self) -> f64 {
        self.audio_bookkeeping.raw_pending_secs()
    }

    /// audio_tx に積まれているフレーム合計時間 (秒) の差分を加える。
    /// decoder の send 直後に +duration、pump の recv 直後に -duration を呼ぶ。
    /// Phase 2a: `AudioBookkeeping` に委譲。
    pub fn add_audio_tx_queued_secs(&self, delta_secs: f64) {
        self.audio_bookkeeping.add_tx_queued(delta_secs);
    }

    /// audio_tx queued 合計を 0 に強制リセット (Codex P2、2026-05-01)。
    /// pump の seek staleness cleanup から呼ばれ、旧世代の tx_queued が `total_audio_buffer_secs()`
    /// (= playable) に残るのを防ぐ。旧世代 frame の `add_tx_queued(-duration)` は clamp される。
    pub fn zero_audio_tx_queued_secs(&self) {
        self.audio_bookkeeping.zero_tx_queued();
    }

    /// audio_tx queued 合計を返す。診断ログ用。
    pub fn audio_tx_queued_secs(&self) -> f64 {
        self.audio_bookkeeping.tx_queued_secs()
    }

    /// 現在の **pacing_audio_secs** (= processed + audio_tx_queued)。
    /// decoder pacing が「audio が枯渇しそう (= 沈黙する) を回避すべきか」判定する値。
    ///
    /// **厳密な playable ではない**: tx_queued は pre-VST/pre-pump なので cpal が
    /// 今すぐ鳴らせる audio ではない。`processed` (= cpal-ready playable) と
    /// `tx_queued` (= bounded 予測補助、cap ≒ 0.7 秒) を合算した折衷値。
    ///
    /// **raw_pending は含めない** (= Codex 助言、2026-05-01 改訂、VST 詰まり / PDC trim
    /// drop で raw が playable にならない退行を防ぐ)。raw 状態は
    /// [`audio_supply_secs`](Self::audio_supply_secs) / [`audio_raw_pending_secs`]
    /// (Self::audio_raw_pending_secs) で別取得。
    /// PDC latency も含まない (`vst3_pdc_latency_secs` で別取得)。
    pub fn total_audio_buffer_secs(&self) -> f64 {
        self.audio_bookkeeping.total_secs()
    }

    /// 現在の **pre-VST supply** 音声秒数 (= raw_pending + audio_tx_queued)。診断用。
    /// decoder pacing は本値を pacing_audio_secs とは別に参照し、starvation 復旧の
    /// 予兆等の判断材料として使う。
    pub fn audio_supply_secs(&self) -> f64 {
        self.audio_bookkeeping.supply_secs()
    }

    /// VST3 PDC latency (秒) を pump push 時に publish する。
    pub fn set_vst3_pdc_latency_secs(&self, secs: f64) {
        self.audio_bookkeeping.set_vst3_pdc_latency_secs(secs);
    }

    /// VST3 PDC latency (秒) を返す。decoder pacing が「先読み許可量 = PACE_LEAD + pdc」
    /// で必要な未来入力量を確保するために使う。
    pub fn vst3_pdc_latency_secs(&self) -> f64 {
        self.audio_bookkeeping.vst3_pdc_latency_secs()
    }

    pub fn volume(&self) -> f64 {
        f64::from_bits(self.volume_bits.load(Ordering::Acquire))
    }

    pub fn set_volume(&self, v: f64) {
        self.volume_bits.store(
            crate::settings::clamp_video_volume(v).to_bits(),
            Ordering::Release,
        );
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Acquire)
    }

    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Release);
    }

    /// Remote streaming session 単位のローカル出力 mute lease を取得する。
    /// 新 owner が取得済みなら古い lease の Drop は新 owner を解除しない。
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Preserves the acquisition and Drop release sides of the legacy realtime remote local-output mute lease; current Remote uses a separate clockless generation and does not acquire this lease"
        )
    )]
    pub(crate) fn acquire_remote_local_output_mute(self: &Arc<Self>) -> RemoteLocalOutputMuteLease {
        let owner_id = self
            .next_remote_local_mute_owner
            .fetch_add(1, Ordering::Relaxed)
            .max(1);
        self.remote_local_mute_owner
            .store(owner_id, Ordering::Release);
        RemoteLocalOutputMuteLease {
            clock: Arc::clone(self),
            owner_id,
        }
    }

    /// RT 出力コールバックで掛ける音量 (mute 中は 0、0dB 超 boost はここでは掛けない)。
    pub fn output_volume(&self) -> f32 {
        if self.is_muted() || self.remote_local_mute_owner.load(Ordering::Acquire) != 0 {
            0.0
        } else {
            self.volume().min(1.0) as f32
        }
    }

    /// 音声ポンプ側で safety limiter の前に掛ける boost。0dB 以下では 1.0。
    pub fn pre_limiter_gain(&self) -> f32 {
        self.volume().max(1.0) as f32
    }

    pub fn limiter_ceiling_hit_seq(&self) -> u64 {
        self.limiter_ceiling_hit_seq.load(Ordering::Acquire)
    }

    pub fn mark_limiter_ceiling_hit(&self) {
        self.limiter_ceiling_hit_seq.fetch_add(1, Ordering::AcqRel);
    }

    /// 音量ノーマライズ用の線形ゲイン (1.0 = 素通し)。
    pub fn normalize_gain(&self) -> f64 {
        self.normalize_gain_for_stream(0).unwrap_or(1.0)
    }

    /// 音量ノーマライズ用の線形ゲインを設定 (内部で `[10^(-24/20), 10^(24/20)]` にクランプ)。
    pub fn set_normalize_gain(&self, gain: f64) {
        self.normalize_gain_table.set_gain(0, gain);
    }

    pub(crate) fn normalize_gain_for_stream(&self, stream_index: usize) -> Option<f64> {
        self.normalize_gain_table.gain(stream_index)
    }

    pub(crate) fn normalize_gain_table(&self) -> &super::normalize_gain::NormalizeGainTable {
        &self.normalize_gain_table
    }

    /// audio-pump の先読み停止フラグ。解除後の raw→processed はその時点の Norm gain を使う。
    pub fn audio_preroll_suspended(&self) -> bool {
        self.audio_preroll_suspended.load(Ordering::Acquire)
    }

    pub fn set_audio_preroll_suspended(&self, suspended: bool) {
        self.audio_preroll_suspended
            .store(suspended, Ordering::Release);
    }
}

/// Remote streaming が所有するローカル出力 mute。audio device と PCM queue は止めない。
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "Preserves the acquisition and Drop release sides of the legacy realtime remote local-output mute lease; current Remote uses a separate clockless generation and does not acquire this lease"
    )
)]
pub(crate) struct RemoteLocalOutputMuteLease {
    clock: Arc<AvClock>,
    owner_id: u64,
}

impl Drop for RemoteLocalOutputMuteLease {
    fn drop(&mut self) {
        let _ = self.clock.remote_local_mute_owner.compare_exchange(
            self.owner_id,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

/// 音量ノーマライズの ±24dB 線形値。
pub const NORMALIZE_GAIN_DB_LIMIT: f64 = 24.0;
/// 上限 +24dB の線形値 (= 10^(24/20) ≈ 15.849)。
pub fn normalize_gain_max_linear() -> f64 {
    10.0_f64.powf(NORMALIZE_GAIN_DB_LIMIT / 20.0)
}
/// 下限 -24dB の線形値 (= 10^(-24/20) ≈ 0.0631)。
pub fn normalize_gain_min_linear() -> f64 {
    10.0_f64.powf(-NORMALIZE_GAIN_DB_LIMIT / 20.0)
}

/// `set_normalize_gain` で適用するクランプ関数。NaN / Inf は 1.0 にフォールバック。
pub fn clamp_normalize_gain(gain: f64) -> f64 {
    if !gain.is_finite() || gain <= 0.0 {
        return 1.0;
    }
    gain.clamp(normalize_gain_min_linear(), normalize_gain_max_linear())
}

struct AudioTxAccountingEpochGuard<'a> {
    epoch: &'a AtomicU64,
}

impl Drop for AudioTxAccountingEpochGuard<'_> {
    fn drop(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU64;

    #[test]
    fn loop_end_1389_seek_clears_the_picture_end_and_rejects_the_old_serial() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.set_loop_picture_end(0, Some(19.999));
        assert_eq!(
            clock.frame_selection_snapshot().loop_picture_end,
            Some(19.999)
        );
        clock.request_seek(10.0);
        assert_eq!(
            clock.frame_selection_snapshot(),
            FrameSelectionSnapshot {
                is_seeking: true,
                serial: 1,
                loop_picture_end: None,
            }
        );

        clock.set_loop_picture_end(0, Some(19.999));
        assert_eq!(clock.frame_selection_snapshot().loop_picture_end, None);
        clock.set_loop_picture_end(1, Some(15.999));
        clock.set_loop_picture_end(0, None);
        assert_eq!(
            clock.frame_selection_snapshot(),
            FrameSelectionSnapshot {
                is_seeking: true,
                serial: 1,
                loop_picture_end: Some(15.999),
            }
        );
    }

    #[test]
    fn loop_end_1389_selection_snapshot_never_mixes_two_seeks() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.set_loop_picture_end(0, Some(0.0));
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let writer = scope.spawn(|| {
                start.wait();
                for serial in 1..=30_000 {
                    clock.request_seek(10.0);
                    clock.set_loop_picture_end(serial, Some(serial as f64));
                    clock.clear_seek_target_override(serial);
                }
            });
            start.wait();
            let mut saw_settled = false;
            loop {
                let finished = writer.is_finished();
                let snapshot = clock.frame_selection_snapshot();
                if let Some(end) = snapshot.loop_picture_end {
                    assert_eq!(end, snapshot.serial as f64, "{snapshot:?}");
                }
                if !snapshot.is_seeking {
                    assert_eq!(
                        snapshot.loop_picture_end,
                        Some(snapshot.serial as f64),
                        "{snapshot:?}"
                    );
                    saw_settled = true;
                }
                // Take one final snapshot after completion even if the reader was descheduled.
                if finished {
                    break;
                }
            }
            writer.join().unwrap();
            assert!(saw_settled);
        });
    }

    #[test]
    fn pending_frame_step_requires_live_override_and_matching_serial() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock
            .seek_target_override_bits
            .store(0.0_f64.to_bits(), Ordering::Release);
        assert!(!clock.is_pending_frame_step(0));
        clock.clear_seek_target_override(0);
        clock.request_seek(10.0);
        assert!(!clock.is_pending_frame_step(clock.current_seek_serial()));
        clock.request_frame_step_seek_with_before_publish(0.0, 10.0, -1, || {
            assert!(clock.is_pending_frame_step(clock.current_seek_serial()));
        });
        let serial = clock.current_seek_serial();
        assert!(clock.is_pending_frame_step(serial));
        clock.clear_seek_target_override(serial);
        assert!(!clock.is_pending_frame_step(serial));
        clock.request_seek(10.0);
        assert!(!clock.is_pending_frame_step(serial));
    }

    #[test]
    fn frame_step_resume_audio_callbacks_hold_forward_picture_and_track_reverse_audio() {
        use crate::video::{PlaybackStartOrigin, VideoPlayer};
        for (direction, picture_pts) in [(1, 10.04_f64), (-1, 9.96)] {
            let player = VideoPlayer::stream_ready_disconnected_for_test("step-clock.mp4".into());
            player.set_position_for_test(10.0);
            player.set_last_displayed_pts_for_test(10.0);
            player.step_frame(direction);
            // Models presentation with the seek override manually cleared.
            player.complete_frame_step_for_test(10.0, picture_pts);
            assert_eq!(player.position(), picture_pts);
            player.set_playing_with_origin(true, PlaybackStartOrigin::UserPlay);
            let clock = &player.clock;
            let initial = clock.master_clock.anchor();
            assert_eq!(initial.pts_secs, picture_pts.max(10.0));
            assert_eq!(initial.source, ClockSource::Audio);
            for millis in [0, 10, 20, 30, 40, 50, 80] {
                let elapsed = std::time::Duration::from_millis(millis);
                let audio_pts = 10.0 + elapsed.as_secs_f64();
                with_audio_output_wall_for_test(initial.wall_at_anchor + elapsed, || {
                    clock.set_audio_pts(audio_pts, 1.0, 1.0);
                });
                let anchor = clock.master_clock.anchor();
                // Check anchor PTS, not now_secs(): the latter extrapolates
                // between callbacks and is not the monotonic guarantee.
                assert!(
                    (anchor.pts_secs - picture_pts.max(audio_pts)).abs() < 1e-9,
                    "direction={direction}, audio={audio_pts}, anchor={anchor:?}"
                );
                assert_eq!(anchor.source, ClockSource::Audio);
            }
        }
    }

    #[test]
    fn fallback_anchor_allowed_table_preserves_seek_first_and_late_frames() {
        for seeking in [false, true] {
            for first in [false, true] {
                for (pts, near, eligible) in [
                    (11.0, false, true),
                    (10.001, true, true),
                    (10.0, true, true),
                    (9.5, true, true),
                    (9.25, true, true),
                    (9.249, true, false),
                ] {
                    for ahead in [false, true] {
                        assert_eq!(
                            fallback_anchor_allowed(pts, 10.0, seeking, first, ahead),
                            eligible && (seeking || first || (near && !ahead)),
                            "pts={pts}, seeking={seeking}, first={first}, ahead={ahead}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn seek_request_test_ownership_blocks_only_demux_consumption() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.request_seek(5.0);
        let failed = clock.take_demux_seek_request_for_test().unwrap();
        assert_eq!(failed.target_secs, 5.0);
        clock.mark_seek_interrupted(failed.serial);
        clock.clear_seek_target_override(failed.serial);
        clock.own_seek_requests_for_test();
        assert_eq!(clock.current_seek_serial(), failed.serial);
        assert!(clock.seek_was_interrupted(failed.serial));
        assert!(!clock.is_seeking());
        clock.request_seek(4.0);
        assert!(clock.peek_seek_request_pending());
        assert!(clock.take_demux_seek_request_for_test().is_none());
        assert!(clock.peek_seek_request_pending());
        let next = clock.take_seek_request().unwrap();
        assert_eq!(next.target_secs, 4.0);
        assert_eq!(next.serial, failed.serial + 1);
        assert!(!clock.peek_seek_request_pending());
    }

    #[test]
    fn video_eos_requires_decode_and_consumption_in_the_current_seek_epoch() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        assert!(!clock.complete_video_tail(0));
        assert!(!clock.video_tail_complete());
        clock.note_video_decoded_eos(0);
        assert!(clock.video_decoded_eos(0));
        assert!(!clock.video_tail_complete());
        assert!(clock.complete_video_tail(0));
        assert!(!clock.complete_video_tail(0));
        assert!(clock.video_tail_complete());
        clock.request_seek(1.0);
        clock.note_video_decoded_eos(0);
        assert!(!clock.complete_video_tail(0));
        assert!(!clock.video_tail_complete());
        clock.note_video_decoded_eos(1);
        assert!(clock.video_decoded_eos(1));
        clock.request_frame_step_seek(0.0, 1.0, 1);
        assert!(!clock.complete_video_tail(1));
        assert!(!clock.video_tail_complete());
        clock.note_video_decoded_eos(2);
        assert!(clock.complete_video_tail(2));
        assert!(clock.video_tail_complete());
    }

    #[test]
    fn eos_completion_is_once_per_seek_and_stale_publications_are_rejected() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        assert!(!clock.audio_tail_complete());
        clock.note_audio_decoded_eos(0);
        assert!(clock.audio_decoded_eos(0));
        assert!(clock.begin_audio_tail(0));
        assert!(!clock.begin_audio_tail(0));
        assert!(!clock.audio_tail_complete());
        clock.complete_audio_tail(0);
        assert!(clock.audio_tail_complete());
        clock.note_audio_decoded_eos(0);
        assert!(!clock.begin_audio_tail(0));
        clock.request_seek(1.0);
        clock.note_audio_decoded_eos(0);
        clock.complete_audio_tail(0);
        assert!(!clock.audio_tail_complete());
        assert!(!clock.audio_decoded_eos(0));
        clock.note_audio_decoded_eos(1);
        assert!(clock.begin_audio_tail(1));
        clock.request_frame_step_seek(0.0, 1.0, 1);
        clock.complete_audio_tail(1);
        assert!(!clock.audio_tail_complete());
    }

    #[test]
    fn speed_seam_1438_anchor_speed_follows_audio_or_setting() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.set_playback_speed(2.0);
        clock.set_audio_pts_jump(5.0, 2.0);
        clock.set_playback_speed(0.5);
        assert_eq!(clock.playback_speed(), 0.5);
        assert_eq!(clock.anchor_speed(), 2.0);
        clock.set_audio_pts_jump(5.1, 0.5);
        assert_eq!(clock.anchor_speed(), 0.5);

        clock.engine_start_playing(ClockAnchor::wall(5.1, Instant::now()));
        clock.set_playback_speed(1.25);
        assert_eq!(clock.anchor_speed(), clock.playback_speed());
        clock.engine_freeze_at(6.0);
        clock.set_playback_speed(0.75);
        assert_eq!(clock.anchor_speed(), clock.playback_speed());
    }

    #[test]
    fn speed_seam_1438_wall_and_frozen_anchors_use_setting_speed() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.engine_start_playing(ClockAnchor::wall(5.0, Instant::now()));
        let before = clock.now_secs();
        clock.set_playback_speed(2.0);
        let anchor = clock.master_clock.anchor();
        assert_eq!(anchor.source, ClockSource::Wall);
        assert_eq!(anchor.speed, 2.0);
        assert!(anchor.pts_secs >= before);
        clock.engine_freeze_at(6.0);
        clock.set_playback_speed(0.5);
        let anchor = clock.master_clock.anchor();
        assert_eq!(anchor.source, ClockSource::Frozen);
        assert_eq!(anchor.speed, 0.5);
        assert_eq!(clock.now_secs(), 6.0);
    }

    #[test]
    fn speed_change_invalidates_old_audio_tx_accounting_epoch() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));

        let (_, old_epoch) = clock.audio_tx_accounting_snapshot();
        clock.add_audio_tx_queued_secs_for_epoch(0.4, old_epoch);
        assert!((clock.audio_tx_queued_secs() - 0.4).abs() < 1.0e-9);

        clock.set_playback_speed(2.0);
        assert_eq!(clock.audio_tx_accounting_epoch() % 2, 0);
        assert!(clock.audio_tx_queued_secs().abs() < 1.0e-9);

        clock.add_audio_tx_queued_secs_for_epoch(-0.4, old_epoch);
        assert!(clock.audio_tx_queued_secs().abs() < 1.0e-9);

        let (speed, new_epoch) = clock.audio_tx_accounting_snapshot();
        assert!((speed - 2.0).abs() < 1.0e-9);
        assert_ne!(new_epoch, old_epoch);

        clock.add_audio_tx_queued_secs_for_epoch(0.2, new_epoch);
        assert!((clock.audio_tx_queued_secs() - 0.2).abs() < 1.0e-9);
    }

    #[test]
    fn volume_supports_manual_boost_but_caps_rt_output_gain() {
        let clock = AvClock::new(10.0, Arc::new(AtomicU64::new(0)));
        assert!((clock.volume() - crate::settings::VIDEO_VOLUME_MAX).abs() < 1.0e-9);
        assert!((clock.output_volume() - 1.0).abs() < 1.0e-6);
        assert!(
            (clock.pre_limiter_gain() - crate::settings::VIDEO_VOLUME_MAX as f32).abs() < 1.0e-6
        );

        clock.set_muted(true);
        assert_eq!(clock.output_volume(), 0.0);
        assert!(
            (clock.pre_limiter_gain() - crate::settings::VIDEO_VOLUME_MAX as f32).abs() < 1.0e-6
        );
    }

    #[test]
    fn remote_output_mute_lease_restores_output_and_old_drop_cannot_clear_new_owner() {
        let clock = Arc::new(AvClock::new(0.75, Arc::new(AtomicU64::new(0))));
        assert!((clock.output_volume() - 0.75).abs() < 1.0e-6);

        let old = clock.acquire_remote_local_output_mute();
        assert_eq!(clock.output_volume(), 0.0);
        let current = clock.acquire_remote_local_output_mute();
        drop(old);
        assert_eq!(
            clock.output_volume(),
            0.0,
            "stale lease cleared current mute"
        );
        drop(current);
        assert!((clock.output_volume() - 0.75).abs() < 1.0e-6);
    }

    #[test]
    fn limiter_ceiling_hit_sequence_increments_on_hit() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        assert_eq!(clock.limiter_ceiling_hit_seq(), 0);
        clock.mark_limiter_ceiling_hit();
        assert_eq!(clock.limiter_ceiling_hit_seq(), 1);
        clock.mark_limiter_ceiling_hit();
        assert_eq!(clock.limiter_ceiling_hit_seq(), 2);
    }

    #[test]
    fn normalize_gain_default_is_unity() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        assert!((clock.normalize_gain() - 1.0).abs() < 1.0e-12);
    }

    #[test]
    fn audio_preroll_suspended_round_trip() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        assert!(!clock.audio_preroll_suspended());
        clock.set_audio_preroll_suspended(true);
        assert!(clock.audio_preroll_suspended());
        clock.set_audio_preroll_suspended(false);
        assert!(!clock.audio_preroll_suspended());
    }

    #[test]
    fn normalize_gain_clamps_to_24db_range() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        // +30dB を入れても +24dB に丸められる
        clock.set_normalize_gain(31.62);
        assert!((clock.normalize_gain() - normalize_gain_max_linear()).abs() < 1.0e-9);
        // -30dB を入れても -24dB に丸められる
        clock.set_normalize_gain(0.0316);
        assert!((clock.normalize_gain() - normalize_gain_min_linear()).abs() < 1.0e-9);
        // 範囲内の値はそのまま
        clock.set_normalize_gain(2.0);
        assert!((clock.normalize_gain() - 2.0).abs() < 1.0e-9);
    }

    #[test]
    fn normalize_gain_falls_back_on_non_finite() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.set_normalize_gain(f64::NAN);
        assert_eq!(clock.normalize_gain(), 1.0);
        clock.set_normalize_gain(f64::INFINITY);
        assert_eq!(clock.normalize_gain(), 1.0);
        clock.set_normalize_gain(-1.0);
        assert_eq!(clock.normalize_gain(), 1.0);
        clock.set_normalize_gain(0.0);
        assert_eq!(clock.normalize_gain(), 1.0);
    }

    #[test]
    fn engine_freeze_at_sets_playing_false_and_freezes_anchor() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        // 初期値は playing=false なので一旦明示的に立てる (= 後で false に戻ることを確認)。
        clock.engine_start_playing(ClockAnchor::audio(2.0, Instant::now()));
        assert!(clock.is_playing());
        // engine_freeze_at で指定 pts に凍結。
        clock.engine_freeze_at(5.0);
        assert!(!clock.is_playing());
        assert!((clock.now_secs() - 5.0).abs() < 1.0e-9);
        // wall が経過しても extrapolation しない (= 旧 set_playing(false) 互換動作の確認)。
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!((clock.now_secs() - 5.0).abs() < 1.0e-9);
    }

    #[test]
    fn engine_freeze_at_clamps_negative_pts() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.engine_freeze_at(-3.0);
        assert!((clock.now_secs() - 0.0).abs() < 1.0e-9);
    }

    #[test]
    fn engine_start_playing_sets_playing_true_and_extrapolates() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        assert!(!clock.is_playing());
        let t0 = Instant::now();
        clock.engine_start_playing(ClockAnchor::audio(10.0, t0));
        assert!(clock.is_playing());
        // 直後はほぼ anchor pts (= 10.0)。
        let now = clock.now_secs();
        assert!(
            (now - 10.0).abs() < 0.05,
            "expected ~10.0 just after start, got {now}"
        );
        // 少し待ったら extrapolation で進む (= Frozen ではなく Audio source)。
        std::thread::sleep(std::time::Duration::from_millis(30));
        let later = clock.now_secs();
        assert!(
            later > 10.02,
            "expected extrapolation past 10.02, got {later}"
        );
    }

    #[test]
    #[should_panic(expected = "engine_start_playing requires non-Frozen anchor")]
    fn engine_start_playing_panics_on_frozen_anchor() {
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        clock.engine_start_playing(ClockAnchor::frozen_at(5.0));
    }

    #[test]
    fn fresh_clock_is_frozen_and_not_playing() {
        // 構築直後は AvClock::new で playing=false / anchor=Frozen(0)。
        // VideoPlayer::open が clock.set_playing(autoplay) を呼ばなくなった後でも、
        // engine が transition_to_playing するまでは now_secs が 0 で固定される
        // という不変条件を構造的に保証する。
        let clock = AvClock::new(1.0, Arc::new(AtomicU64::new(0)));
        assert!(!clock.is_playing());
        assert!((clock.now_secs() - 0.0).abs() < 1.0e-9);
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert!((clock.now_secs() - 0.0).abs() < 1.0e-9);
    }
}

#[cfg(test)]
mod playback_speed_step_tests {
    use super::*;

    #[test]
    fn playback_speed_cycle_off_grid_wrap_and_tolerance() {
        let cycle = [1.0, 1.5, 2.0];
        for (current, expected) in [
            (0.5, 1.0),
            (1.0, 1.5),
            (1.25, 1.5),
            (1.5, 2.0),
            (2.0, 1.0),
            (3.0, 1.0),
            (1.5 - 0.5e-6, 2.0),
            (1.5000000001, 2.0),
            (2.0 - 0.5e-6, 1.0),
        ] {
            assert_eq!(cycle_playback_speed(current, &cycle), Some(expected));
        }
        assert_eq!(cycle_playback_speed(1.0, &[]), None);
    }

    #[test]
    fn adjacent_presets_stop_at_endpoints() {
        for pair in PLAYBACK_SPEED_CHOICES.windows(2) {
            assert_eq!(step_playback_speed(pair[0], 1), Some(pair[1]));
            assert_eq!(step_playback_speed(pair[1], -1), Some(pair[0]));
        }
        assert_eq!(step_playback_speed(3.0, 1), None);
        assert_eq!(step_playback_speed(0.5, -1), None);
        assert_eq!(step_playback_speed(1.0, 0), None);
    }

    #[test]
    fn off_grid_values_and_epsilon_use_strict_adjacent_preset() {
        assert_eq!(step_playback_speed(0.25, 1), Some(0.5));
        assert_eq!(step_playback_speed(4.0, -1), Some(3.0));
        assert_eq!(step_playback_speed(1.1, 1), Some(1.25));
        assert_eq!(step_playback_speed(1.1, -1), Some(1.0));
        assert_eq!(step_playback_speed(1.0 - 0.5e-6, 1), Some(1.25));
        assert_eq!(step_playback_speed(1.0 + 0.5e-6, -1), Some(0.75));
        assert_eq!(step_playback_speed(f64::NAN, 1), None);
        assert_eq!(step_playback_speed(f64::INFINITY, -1), None);
    }
}
