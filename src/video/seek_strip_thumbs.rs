//! 動画シークストリップ用のキーフレームサムネイル抽出ワーカー。
//!
//! UI や presenter から独立した長寿命ワーカーが、動画 1 本につき補助デコーダを 1 個だけ
//! 所有する。窓要求は最新勝ちだが、既に公開した画像は要求 PTS ごとに保持し、新しい窓でも
//! 再利用する。SQLite/WebP と FFmpeg はすべてワーカースレッド内で扱う。補助デコーダは
//! メインプレイヤーの `GpuVideoDevice` / D3D ロックを共有せず、`LIVE_VIDEO_DECODE_THREADS`
//! にも含めない。

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use ffmpeg_the_third as ffmpeg;

use super::seek_strip::{
    CellRange, StripAxis, StripAxisDecision, StripAxisUnavailableReason, StripLookahead,
    TimeGridReason, compute_strip_window, decide_enumerated_strip_axis, demuxer_time_grid_reason,
    enumerate_index_keyframes, thin_keyframes,
};
use super::tile_thumb_cache::TileThumbCache;

/// ストリップ専用の永続キャッシュ行幅。
///
/// タイルモードの固定 640px 行と主キーが衝突しない。縦動画も同じ品質で得られるよう、
/// 抽出時の外接矩形は 320x320 とする。
pub(crate) const STRIP_THUMB_EXTRACT_WIDTH: u32 = 320;
const STRIP_THUMB_EXTRACT_HEIGHT: u32 = 320;
/// Absorbs only rounding when FFmpeg index and packet timestamps are converted to seconds.
const FRAME_PTS_MATCH_EPSILON_SECS: f64 = 0.005;
/// One cell gets this full decode budget; decoder startup and sibling cells do not consume it.
pub(crate) const STRIP_THUMB_CELL_TIMEOUT_SECS: u64 = 30;

/// Maximum forward-decode span relative to the axis' observed raw GOP.
///
/// A backward seek may land one raw GOP before its target, so continuing through one more GOP
/// has the same two-GOP decode envelope while avoiding another demux seek. The lower bound uses
/// the raw-GOP ceiling already accepted by the strip axis: dense-GOP material must not fragment
/// the established 0.1--30 second zoomed runs merely because its measured GOP is shorter. The
/// upper bound prevents a sparse or incomplete fallback index from licensing unbounded forward
/// decode. With no usable index, the same accepted-GOP envelope gives a documented 30 second
/// default rather than guessing from the requested window.
const STRIP_DECODE_RUN_GOP_MULTIPLIER: f64 = 2.0;

fn strip_decode_run_max_forward_gap_secs(maximum_keyframe_gap_secs: Option<f64>) -> f64 {
    let accepted_gop_ceiling = super::seek_strip::SEEK_STRIP_MAX_RAW_KEYFRAME_GAP_SECS;
    let observed_gop = maximum_keyframe_gap_secs
        .filter(|gap| gap.is_finite() && *gap > 0.0)
        .unwrap_or(accepted_gop_ceiling)
        .clamp(
            accepted_gop_ceiling,
            accepted_gop_ceiling * STRIP_DECODE_RUN_GOP_MULTIPLIER,
        );
    observed_gop * STRIP_DECODE_RUN_GOP_MULTIPLIER
}

/// セルが要求した時刻から作る、窓変更をまたいで安定したプロセス内キー。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct StripCellId(u64);

impl StripCellId {
    fn from_secs(secs: f64) -> Option<Self> {
        if !secs.is_finite() {
            return None;
        }
        let normalized = if secs == 0.0 { 0.0 } else { secs };
        Some(Self(normalized.to_bits()))
    }

    fn timestamp_ms(self) -> Option<i64> {
        timestamp_ms(self.target_secs())
    }

    pub(crate) fn target_secs(self) -> f64 {
        f64::from_bits(self.0)
    }
}

fn timestamp_ms(secs: f64) -> Option<i64> {
    if !secs.is_finite() {
        return None;
    }
    let millis = secs * 1000.0;
    (millis.is_finite() && millis >= i64::MIN as f64 && millis <= i64::MAX as f64)
        .then(|| millis.round() as i64)
}

/// 1 セル分の抽出済み画像。
#[derive(Clone, Debug)]
pub(crate) struct StripThumbnail {
    pub(crate) target_secs: f64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Arc<Vec<u8>>,
}

/// セル単位で UI へ返す、最終的な抽出失敗。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailFailure {
    InvalidCellTime,
    DecoderUnavailable(String),
    SeekFailed(String),
    DemuxFailed(String),
    DecodeFailed(String),
    ConvertFailed(String),
    NoFrame(NoFrameReason),
}

impl StripThumbnailFailure {
    /// 保持している説明文字列の長さ。メモリ予算の概算だけに使う。
    fn detail_len(&self) -> usize {
        match self {
            Self::DecoderUnavailable(detail)
            | Self::SeekFailed(detail)
            | Self::DemuxFailed(detail)
            | Self::DecodeFailed(detail)
            | Self::ConvertFailed(detail) => detail.len(),
            Self::InvalidCellTime | Self::NoFrame(_) => 0,
        }
    }
}

/// なぜセルにフレームを割り当てられなかったか。
///
/// 実素材の sweep では `NoFrame` が最多の失敗理由で、しかも 87% が「最後のセルだけ」という
/// 偏りを見せた。理由を単位バリアントのままにすると、どの判定で落ちたのかが後から分からない。
/// ミリ秒整数で持つのは、この enum が `Eq` を要求されるため。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NoFrameReason {
    /// stream の終端に達した後の最終割り当てで落ちたか。
    pub(crate) at_end_of_stream: bool,
    pub(crate) target_ms: i64,
    /// 直近に復号できたフレームの PTS。1 枚も復号できなければ `None`。
    pub(crate) last_frame_pts_ms: Option<i64>,
    pub(crate) tolerance_before_ms: i64,
    pub(crate) tolerance_after_ms: i64,
}

impl NoFrameReason {
    fn unknown() -> Self {
        Self {
            at_end_of_stream: false,
            target_ms: 0,
            last_frame_pts_ms: None,
            tolerance_before_ms: 0,
            tolerance_after_ms: 0,
        }
    }

    fn new(
        at_end_of_stream: bool,
        target_secs: f64,
        last_frame_pts_secs: Option<f64>,
        tolerance: FrameMatchTolerance,
    ) -> Self {
        let ms = |secs: f64| (secs * 1000.0).round() as i64;
        Self {
            at_end_of_stream,
            target_ms: ms(target_secs),
            last_frame_pts_ms: last_frame_pts_secs.filter(|v| v.is_finite()).map(ms),
            tolerance_before_ms: ms(tolerance.before_secs),
            tolerance_after_ms: ms(tolerance.after_secs),
        }
    }
}

impl StripThumbnailFailure {
    fn should_retry_in_software(&self) -> bool {
        matches!(self, Self::DecodeFailed(_) | Self::ConvertFailed(_))
    }

    pub(crate) fn user_label(&self) -> &'static str {
        match self {
            Self::InvalidCellTime => "時刻が不正です",
            Self::DecoderUnavailable(_) => "デコーダーを開けません",
            Self::SeekFailed(_) => "シークに失敗",
            Self::DemuxFailed(_) => "読み取りに失敗",
            Self::DecodeFailed(_) => "復号に失敗",
            Self::ConvertFailed(_) => "画像変換に失敗",
            Self::NoFrame(_) => "フレームなし",
        }
    }
}

/// セルは画像または型付き失敗のどちらかで決着する。
#[derive(Clone, Debug)]
pub(crate) enum StripThumbnailOutcome {
    Ready(StripThumbnail),
    Failed(StripThumbnailFailure),
}

/// An event that is allowed to make a timed-out cell attempt work again.
///
/// `DeliveryRecovery` preserves the 2026-08-27 supersede fix for cells that never received any
/// result, but deliberately does not unlock a timeout for the same window. The other variants
/// are finite UI/lifecycle events rather than elapsed-time wakeups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailRequestTrigger {
    DeliveryRecovery,
    WindowRecalculated,
    StripRedisplayed,
    UserInteraction,
}

impl StripThumbnailRequestTrigger {
    fn permits_same_window_timeout_retry(self) -> bool {
        matches!(self, Self::StripRedisplayed | Self::UserInteraction)
    }
}

/// Why a non-terminal timed-out cell is active again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailRetryTrigger {
    WindowPassCompleted,
    WindowRecalculated,
    StripRedisplayed,
    UserInteraction,
}

impl From<StripThumbnailRequestTrigger> for StripThumbnailRetryTrigger {
    fn from(trigger: StripThumbnailRequestTrigger) -> Self {
        match trigger {
            StripThumbnailRequestTrigger::DeliveryRecovery
            | StripThumbnailRequestTrigger::WindowRecalculated => Self::WindowRecalculated,
            StripThumbnailRequestTrigger::StripRedisplayed => Self::StripRedisplayed,
            StripThumbnailRequestTrigger::UserInteraction => Self::UserInteraction,
        }
    }
}

/// Timeout is a recoverable scheduling state, never a terminal media failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailRetryState {
    Scheduled {
        trigger: StripThumbnailRetryTrigger,
        timeout_secs: u64,
    },
    Running {
        trigger: StripThumbnailRetryTrigger,
        timeout_secs: u64,
    },
    AwaitingTrigger {
        timeout_secs: u64,
    },
}

impl StripThumbnailRetryState {
    pub(crate) fn user_label(self) -> &'static str {
        match self {
            Self::Scheduled { .. } | Self::Running { .. } => "もう一度生成しています",
            Self::AwaitingTrigger { .. } => "操作すると再生成します",
        }
    }

    pub(crate) fn keeps_repainting(self) -> bool {
        matches!(self, Self::Scheduled { .. } | Self::Running { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StripThumbnailRetryWindow {
    requested_ids: BTreeSet<StripCellId>,
}

impl StripThumbnailRetryWindow {
    fn from_requested_ids(requested_ids: &BTreeSet<StripCellId>) -> Self {
        Self {
            requested_ids: requested_ids.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StripThumbnailRetry {
    state: StripThumbnailRetryState,
    window: StripThumbnailRetryWindow,
}

/// UI へ渡す前に確定する、1 セルの表示状態。
///
/// `None` はまだ worker が決着させていない pending であり、失敗と同一視しない。
#[derive(Clone, Copy, Debug)]
pub(crate) enum StripThumbnailCellState<'a> {
    Pending,
    Ready(&'a StripThumbnail),
    RetryPending(&'a StripThumbnailRetryState),
    Failed(&'a StripThumbnailFailure),
}

pub(crate) fn decide_strip_thumbnail_cell_state<'a>(
    outcome: Option<&'a StripThumbnailOutcome>,
    retry_state: Option<&'a StripThumbnailRetryState>,
    latest_request_failure: Option<&'a StripThumbnailFailure>,
) -> StripThumbnailCellState<'a> {
    match outcome {
        Some(StripThumbnailOutcome::Ready(thumbnail)) => StripThumbnailCellState::Ready(thumbnail),
        Some(StripThumbnailOutcome::Failed(failure)) => StripThumbnailCellState::Failed(failure),
        None => retry_state.map_or_else(
            || {
                latest_request_failure.map_or(
                    StripThumbnailCellState::Pending,
                    StripThumbnailCellState::Failed,
                )
            },
            StripThumbnailCellState::RetryPending,
        ),
    }
}

/// ワーカースレッド全体の状態。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailWorkerStatus {
    Running,
    MaterialUnavailable(StripAxisUnavailableReason),
    DecoderUnavailable(String),
    Cancelled,
    ThreadSpawnFailed(String),
}

/// 補助 decoder が実際に選んだ decode 経路。
#[cfg(any(test, feature = "dev-tools"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailDecodePath {
    HardwareD3d11va,
    Software,
}

/// 実素材 probe と障害解析のために snapshot へ載せる decode 経路の履歴。
#[cfg(any(test, feature = "dev-tools"))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StripThumbnailDecodeDiagnostics {
    pub(crate) initial_path: Option<StripThumbnailDecodePath>,
    pub(crate) current_path: Option<StripThumbnailDecodePath>,
    pub(crate) software_retry_failure: Option<StripThumbnailFailure>,
    pub(crate) full_frame_retry_failure: Option<StripThumbnailFailure>,
}

/// セル列を描くか、strip 全体の terminal notice へ置き換えるか。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailDisplayScope {
    Cells,
    StripUnavailable,
}

pub(crate) fn decide_strip_thumbnail_display_scope(
    axis_resolved: bool,
    status: &StripThumbnailWorkerStatus,
) -> StripThumbnailDisplayScope {
    if axis_resolved && matches!(status, StripThumbnailWorkerStatus::DecoderUnavailable(_)) {
        StripThumbnailDisplayScope::StripUnavailable
    } else {
        StripThumbnailDisplayScope::Cells
    }
}

/// ワーカースレッド上で解決するストリップ軸。
#[derive(Clone, Debug)]
pub(crate) enum StripAxisResolution {
    Resolving,
    Ready(Arc<StripAxis>),
    Unavailable(StripAxisUnavailableReason),
    Failed(String),
}

/// The production axis resolver's selected path and reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripAxisResolutionReason {
    UsableKeyframeIndex,
    InputOpenFailed,
    VideoStreamMissing,
    IndexUnavailable,
    DemuxerIndexIsNotKeyframes,
    TooFewIndexEntries,
    NonMonotonicIndexTimestamps,
    InvalidIndexCoverage,
    IncompleteIndexCoverage,
    SparseKeyframes,
    NoAdoptedKeyframes,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StripAxisDiagnostics {
    pub(crate) reason: StripAxisResolutionReason,
    pub(crate) index_timestamps_monotonic: Option<bool>,
    pub(crate) index_inversion_count: usize,
    pub(crate) keyframe_count: usize,
    pub(crate) first_keyframe_secs: Option<f64>,
    pub(crate) last_keyframe_secs: Option<f64>,
    pub(crate) maximum_keyframe_gap_secs: Option<f64>,
}

impl StripAxisDiagnostics {
    fn without_index(reason: StripAxisResolutionReason) -> Self {
        Self {
            reason,
            index_timestamps_monotonic: None,
            index_inversion_count: 0,
            keyframe_count: 0,
            first_keyframe_secs: None,
            last_keyframe_secs: None,
            maximum_keyframe_gap_secs: None,
        }
    }
}

impl From<TimeGridReason> for StripAxisResolutionReason {
    fn from(reason: TimeGridReason) -> Self {
        match reason {
            TimeGridReason::DemuxerIndexIsNotKeyframes => Self::DemuxerIndexIsNotKeyframes,
            TimeGridReason::TooFewEntries => Self::TooFewIndexEntries,
            TimeGridReason::NonMonotonicTimestamps => Self::NonMonotonicIndexTimestamps,
            TimeGridReason::InvalidCoverage => Self::InvalidIndexCoverage,
            TimeGridReason::IncompleteCoverage => Self::IncompleteIndexCoverage,
        }
    }
}

/// UI がロックを保持せず参照できる現在スナップショット。
#[derive(Clone, Debug)]
pub(crate) struct StripThumbnailSnapshot {
    pub(crate) axis: StripAxisResolution,
    #[cfg(feature = "dev-tools")]
    pub(crate) axis_diagnostics: Option<StripAxisDiagnostics>,
    pub(crate) cells: BTreeMap<StripCellId, StripThumbnailOutcome>,
    retry_cells: BTreeMap<StripCellId, StripThumbnailRetry>,
    pub(crate) status: StripThumbnailWorkerStatus,
    pub(crate) latest_request_failures: Vec<(usize, StripThumbnailFailure)>,
    #[cfg(any(test, feature = "dev-tools"))]
    pub(crate) decode_diagnostics: StripThumbnailDecodeDiagnostics,
}

impl StripThumbnailSnapshot {
    pub(crate) fn outcome_for_secs(&self, target_secs: f64) -> Option<&StripThumbnailOutcome> {
        let id = StripCellId::from_secs(target_secs)?;
        self.cells.get(&id)
    }

    pub(crate) fn retry_state_for_secs(
        &self,
        target_secs: f64,
    ) -> Option<&StripThumbnailRetryState> {
        let id = StripCellId::from_secs(target_secs)?;
        self.retry_cells.get(&id).map(|retry| &retry.state)
    }

    pub(crate) fn latest_failure_for_index(&self, index: usize) -> Option<&StripThumbnailFailure> {
        self.latest_request_failures
            .iter()
            .find_map(|(failed_index, failure)| (*failed_index == index).then_some(failure))
    }

    pub(crate) fn display_scope(&self) -> StripThumbnailDisplayScope {
        decide_strip_thumbnail_display_scope(
            matches!(&self.axis, StripAxisResolution::Ready(_)),
            &self.status,
        )
    }
}

#[cfg(any(test, feature = "dev-tools"))]
fn record_decoder_path(state: &Mutex<SharedState>, decoder: &SeekStripDecoder) {
    let path = if decoder.hw_decode_active() {
        StripThumbnailDecodePath::HardwareD3d11va
    } else {
        StripThumbnailDecodePath::Software
    };
    let mut shared = lock_recover(state);
    shared.decode_diagnostics.initial_path.get_or_insert(path);
    shared.decode_diagnostics.current_path = Some(path);
}

#[cfg(not(any(test, feature = "dev-tools")))]
fn record_decoder_path(_state: &Mutex<SharedState>, _decoder: &SeekStripDecoder) {}

#[cfg(any(test, feature = "dev-tools"))]
fn record_software_retry(state: &Mutex<SharedState>, failure: &StripThumbnailFailure) {
    lock_recover(state)
        .decode_diagnostics
        .software_retry_failure = Some(failure.clone());
}

#[cfg(not(any(test, feature = "dev-tools")))]
fn record_software_retry(_state: &Mutex<SharedState>, _failure: &StripThumbnailFailure) {}

#[cfg(any(test, feature = "dev-tools"))]
fn record_full_frame_retry(state: &Mutex<SharedState>, failure: &StripThumbnailFailure) {
    lock_recover(state)
        .decode_diagnostics
        .full_frame_retry_failure
        .get_or_insert_with(|| failure.clone());
}

#[cfg(not(any(test, feature = "dev-tools")))]
fn record_full_frame_retry(_state: &Mutex<SharedState>, _failure: &StripThumbnailFailure) {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct StripWindowSpec {
    pub(crate) center_index: f64,
    pub(crate) visible_count: usize,
    pub(crate) lookahead: StripLookahead,
}

impl StripWindowSpec {
    pub(crate) const fn new(
        center_index: f64,
        visible_count: usize,
        lookahead: StripLookahead,
    ) -> Self {
        Self {
            center_index,
            visible_count,
            lookahead,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PlannedStripCell {
    pub(crate) index: usize,
    pub(crate) id: StripCellId,
    pub(crate) target_secs: f64,
    pub(crate) timestamp_ms: i64,
    pub(crate) visible: bool,
    pub(crate) exact_keyframe: bool,
    /// Maximum timestamp-domain distance before and after this cell.
    ///
    /// An indexed cell stops at the adjacent raw index entry in each direction, so a
    /// DTS-to-PTS mapping cannot cross into the neighboring indexed scene. A TimeGrid
    /// cell uses one grid interval in both directions, avoiding arbitrarily stale frames.
    pub(crate) frame_match_tolerance: FrameMatchTolerance,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct FrameMatchTolerance {
    before_secs: f64,
    after_secs: f64,
}

impl FrameMatchTolerance {
    fn symmetric(secs: f64) -> Self {
        Self {
            before_secs: secs,
            after_secs: secs,
        }
    }

    fn permits_shift(self, shift_secs: f64) -> bool {
        let tolerance = if shift_secs < 0.0 {
            self.before_secs
        } else {
            self.after_secs
        };
        shift_secs.is_finite()
            && tolerance.is_finite()
            && tolerance >= 0.0
            && shift_secs.abs() <= tolerance + FRAME_PTS_MATCH_EPSILON_SECS
    }
}

fn frame_match_tolerance(axis: &StripAxis, index: usize) -> Option<FrameMatchTolerance> {
    match axis {
        StripAxis::KeyframeIndex {
            keyframes, adopted, ..
        } => {
            let raw_index = *adopted.get(index)?;
            let target = *keyframes.get(raw_index)?;
            let previous_gap = keyframes[..raw_index]
                .iter()
                .rev()
                .map(|previous| target - *previous)
                .find(|gap| gap.is_finite() && *gap > 0.0);
            let next_gap = keyframes[raw_index.saturating_add(1)..]
                .iter()
                .map(|next| *next - target)
                .find(|gap| gap.is_finite() && *gap > 0.0);
            let fallback_gap = previous_gap
                .or(next_gap)
                .unwrap_or(FRAME_PTS_MATCH_EPSILON_SECS);
            Some(FrameMatchTolerance {
                before_secs: previous_gap
                    .unwrap_or(fallback_gap)
                    .max(FRAME_PTS_MATCH_EPSILON_SECS),
                after_secs: next_gap
                    .unwrap_or(fallback_gap)
                    .max(FRAME_PTS_MATCH_EPSILON_SECS),
            })
        }
        StripAxis::TimeGrid { interval_secs, .. } => {
            Some(FrameMatchTolerance::symmetric(*interval_secs))
        }
    }
}

fn cell_presentation_target_secs(
    cell: &PlannedStripCell,
    indexed_presentation_targets: &BTreeMap<StripCellId, f64>,
) -> f64 {
    indexed_presentation_targets
        .get(&cell.id)
        .copied()
        .unwrap_or(cell.target_secs)
}

fn indexed_packet_presentation_target_secs(
    cell: &PlannedStripCell,
    packet_dts_secs: f64,
    packet_pts_secs: f64,
) -> Option<f64> {
    if !cell.exact_keyframe
        || !packet_dts_secs.is_finite()
        || !packet_pts_secs.is_finite()
        || packet_pts_secs < 0.0
        || (packet_dts_secs - cell.target_secs).abs() > FRAME_PTS_MATCH_EPSILON_SECS
        || !cell
            .frame_match_tolerance
            .permits_shift(packet_pts_secs - cell.target_secs)
    {
        return None;
    }
    Some(packet_pts_secs)
}

fn is_preceding_frame_within_tolerance(
    target_secs: f64,
    frame_pts_secs: f64,
    tolerance: FrameMatchTolerance,
) -> bool {
    target_secs.is_finite()
        && frame_pts_secs.is_finite()
        && tolerance.before_secs.is_finite()
        && tolerance.before_secs >= 0.0
        && frame_pts_secs <= target_secs + FRAME_PTS_MATCH_EPSILON_SECS
        && target_secs - frame_pts_secs <= tolerance.before_secs + FRAME_PTS_MATCH_EPSILON_SECS
}

/// stream の終端で残ったセルに、最後に復号できたフレームを充ててよいか。
///
/// 通常の許容幅に収まるならもちろん充てる。収まらなくても、**stream が本当に終わっていれば**
/// 充てる: ファイルが申告する尺は実際の中身より長いことがあり (実素材の sweep では WMV で
/// 1.15〜1.29 秒長く、失敗の 87% がこれ)、格子はフレームが 1 枚も無い区間へセルを置いてしまう。
/// そのセルが表しているのは「動画の終わり」なので、動画の最後のフレームを出すのが正しい。
///
/// 前方向へは伸ばさない (`frame_pts_secs <= target_secs`)。目的時刻より後のフレームは通常の
/// 経路が拾うので、ここで拾うと別の場面を持ってきてしまう。読み取り / 復号エラーで途切れた
/// 場合は `stream_truly_ended` が false になり、従来どおり失敗のままにする。
fn accepts_final_frame_at_end_of_stream(
    target_secs: f64,
    frame_pts_secs: f64,
    tolerance: FrameMatchTolerance,
    stream_truly_ended: bool,
) -> bool {
    if is_preceding_frame_within_tolerance(target_secs, frame_pts_secs, tolerance) {
        return true;
    }
    stream_truly_ended
        && target_secs.is_finite()
        && frame_pts_secs.is_finite()
        && frame_pts_secs <= target_secs
}

fn is_following_frame_within_tolerance(
    target_secs: f64,
    frame_pts_secs: f64,
    tolerance: FrameMatchTolerance,
) -> bool {
    target_secs.is_finite()
        && frame_pts_secs.is_finite()
        && tolerance.after_secs.is_finite()
        && tolerance.after_secs >= 0.0
        && frame_pts_secs >= target_secs - FRAME_PTS_MATCH_EPSILON_SECS
        && frame_pts_secs - target_secs <= tolerance.after_secs + FRAME_PTS_MATCH_EPSILON_SECS
}

#[derive(Debug, PartialEq, Eq)]
struct CellsBeforeFrameMatches {
    preceding_indices: Vec<usize>,
    following_indices: Vec<usize>,
    failed_indices: Vec<usize>,
    next_cursor: usize,
}

fn match_cells_before_frame(
    cells: &[PlannedStripCell],
    cursor: usize,
    previous_pts_secs: Option<f64>,
    current_pts_secs: f64,
    indexed_presentation_targets: &BTreeMap<StripCellId, f64>,
) -> CellsBeforeFrameMatches {
    let mut next_cursor = cursor;
    let mut preceding_indices = Vec::new();
    let mut following_indices = Vec::new();
    let mut failed_indices = Vec::new();
    while let Some(cell) = cells.get(next_cursor) {
        let target_secs = cell_presentation_target_secs(cell, indexed_presentation_targets);
        if target_secs >= current_pts_secs - FRAME_PTS_MATCH_EPSILON_SECS {
            break;
        }
        if previous_pts_secs.is_some_and(|previous_pts_secs| {
            is_preceding_frame_within_tolerance(
                target_secs,
                previous_pts_secs,
                cell.frame_match_tolerance,
            )
        }) {
            preceding_indices.push(next_cursor);
        } else if is_following_frame_within_tolerance(
            target_secs,
            current_pts_secs,
            cell.frame_match_tolerance,
        ) {
            following_indices.push(next_cursor);
        } else {
            failed_indices.push(next_cursor);
        }
        next_cursor += 1;
    }
    CellsBeforeFrameMatches {
        preceding_indices,
        following_indices,
        failed_indices,
        next_cursor,
    }
}

/// 1 窓について UI 状態だけから決められる作業。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StripWindowWork {
    pub(crate) visible_range: Option<CellRange>,
    pub(crate) visible_ids: Vec<StripCellId>,
    /// DB を照会するセル。中心から外側の順で、既決着セルを含まない。
    pub(crate) cache_lookup: Vec<PlannedStripCell>,
    /// 外部データが不正で安定したセル ID を作れなかった添字。
    pub(crate) invalid_cells: Vec<usize>,
    /// この要求が扱う窓 (可視 + 先読み) の全セル ID。既決着かどうかは問わない。
    /// 復号済みセルを予算内へ落とすとき、ここに載っているものは落とさない。
    pub(crate) requested_ids: BTreeSet<StripCellId>,
}

/// 復号済みセルをメモリに残す上限。320x320 RGBA = 400 KiB/セルなので約 320 セル。
///
/// セルは要求されるたび増えるだけで、これが無いと 0.1 秒間隔の長尺動画を行き来した
/// セッションが数 GiB を抱える。落として失うのは復号済み RGBA だけで、次に必要になれば
/// WebP cache から数 ms で読み直せる (再復号ではない)。
pub(crate) const MAX_RETAINED_CELL_BYTES: usize = 128 * 1024 * 1024;

/// 決着セル 1 つがメモリに占める概算。
///
/// 失敗セルは画素を持たないが、0 と数えると失敗だけが無限に溜まる余地が残るので、
/// 文字列ぶんに固定の器代を足して数える。
fn retained_cell_bytes(outcome: &StripThumbnailOutcome) -> usize {
    const OVERHEAD: usize = 128;
    match outcome {
        StripThumbnailOutcome::Ready(thumbnail) => thumbnail.rgba.len() + OVERHEAD,
        StripThumbnailOutcome::Failed(failure) => failure.detail_len() + OVERHEAD,
    }
}

/// 予算を超えたぶんだけ、今の窓から遠いセルを落とす純関数。落とす ID を返す。
///
/// **窓 (可視 + 先読み) のセルは落とさない。** 窓自体が予算より大きければ予算を超えたまま
/// 残る。窓の外を一律に捨てるのではなく遠い順に必要な分だけ捨てるのは、少し戻るたびに
/// 直前まで見ていた近傍を捨てて読み直す往復を作らないため (連結カラー化で同じ形の
/// 予算超過 -> 破棄 -> 再計算ループを踏んでいる)。
///
/// 距離は窓の時間範囲からの秒数で測る。`StripCellId` は f64 の bit 表現なので、
/// 順序ではなく `target_secs` で比べる。
pub(crate) fn plan_strip_cell_eviction(
    cells: &BTreeMap<StripCellId, StripThumbnailOutcome>,
    pinned: &BTreeSet<StripCellId>,
    budget_bytes: usize,
) -> Vec<StripCellId> {
    let total: usize = cells.values().map(retained_cell_bytes).sum();
    if total <= budget_bytes {
        return Vec::new();
    }
    let window_secs = pinned
        .iter()
        .map(|id| id.target_secs())
        .fold(None::<(f64, f64)>, |acc, secs| {
            Some(acc.map_or((secs, secs), |(lo, hi)| (lo.min(secs), hi.max(secs))))
        });
    let mut droppable = cells
        .iter()
        .filter(|(id, _)| !pinned.contains(*id))
        .map(|(id, outcome)| {
            let secs = id.target_secs();
            let distance = match window_secs {
                // 窓が空 (= 有効なセルが 1 つも無い要求) なら距離は測れない。
                // 全部同じ扱いにして、あとは ID 順で古い側から落ちる。
                None => 0.0,
                Some((lo, _)) if secs < lo => lo - secs,
                Some((_, hi)) if secs > hi => secs - hi,
                Some(_) => 0.0,
            };
            (distance, *id, retained_cell_bytes(outcome))
        })
        .collect::<Vec<_>>();
    // 遠い順。同距離は ID 順で決めて、同じ入力から同じ答えが出るようにする。
    droppable.sort_by(|left, right| {
        right
            .0
            .total_cmp(&left.0)
            .then_with(|| left.1.cmp(&right.1))
    });

    let mut remaining = total;
    let mut dropped = Vec::new();
    for (_, id, bytes) in droppable {
        if remaining <= budget_bytes {
            break;
        }
        remaining = remaining.saturating_sub(bytes);
        dropped.push(id);
    }
    dropped
}

/// 窓と既決着セルから、DB 照会対象を中心優先で作る純関数。
pub(crate) fn plan_strip_window_work(
    axis: &StripAxis,
    spec: StripWindowSpec,
    settled: &BTreeSet<StripCellId>,
) -> StripWindowWork {
    let visible_range = compute_strip_window(
        spec.center_index,
        spec.visible_count,
        StripLookahead::default(),
        axis.cell_count(),
        None,
    )
    .ready;
    let requested_range = compute_strip_window(
        spec.center_index,
        spec.visible_count,
        spec.lookahead,
        axis.cell_count(),
        None,
    )
    .ready;

    let mut visible_ids = Vec::new();
    let mut cache_lookup = Vec::new();
    let mut invalid_cells = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut requested_ids = BTreeSet::new();
    let exact_keyframe = matches!(axis, StripAxis::KeyframeIndex { .. });

    if let Some(range) = requested_range.as_ref() {
        for index in range.start()..=range.end() {
            let visible = visible_range.as_ref().is_some_and(|visible_range| {
                index >= visible_range.start() && index <= visible_range.end()
            });
            let Some(target_secs) = axis.cell(index) else {
                invalid_cells.push(index);
                continue;
            };
            let Some(id) = StripCellId::from_secs(target_secs) else {
                invalid_cells.push(index);
                continue;
            };
            let Some(timestamp_ms) = id.timestamp_ms() else {
                invalid_cells.push(index);
                continue;
            };
            let Some(frame_match_tolerance) = frame_match_tolerance(axis, index) else {
                invalid_cells.push(index);
                continue;
            };
            if visible && !visible_ids.contains(&id) {
                visible_ids.push(id);
            }
            requested_ids.insert(id);
            if settled.contains(&id) || !seen_ids.insert(id) {
                continue;
            }
            cache_lookup.push(PlannedStripCell {
                index,
                id,
                target_secs,
                timestamp_ms,
                visible,
                exact_keyframe,
                frame_match_tolerance,
            });
        }
    }

    cache_lookup.sort_by(|left, right| {
        let left_distance = (left.index as f64 - spec.center_index).abs();
        let right_distance = (right.index as f64 - spec.center_index).abs();
        left_distance
            .total_cmp(&right_distance)
            .then_with(|| left.index.cmp(&right.index))
    });

    StripWindowWork {
        visible_range,
        visible_ids,
        cache_lookup,
        invalid_cells,
        requested_ids,
    }
}

/// バッチ照会結果から、実際に復号する miss だけを中心優先順のまま残す純関数。
pub(crate) fn plan_strip_decode_cells(
    cache_lookup: &[PlannedStripCell],
    cache_hits: &BTreeSet<StripCellId>,
) -> Vec<PlannedStripCell> {
    cache_lookup
        .iter()
        .filter(|cell| !cache_hits.contains(&cell.id))
        .cloned()
        .collect()
}

/// 1 回の backward seek と前方復号で処理する連続セル列。
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StripDecodeRun {
    /// PTS 昇順。必ず添字も連続する。
    pub(crate) cells: Vec<PlannedStripCell>,
}

#[derive(Clone, Debug, PartialEq)]
struct TimedOutRunPlan {
    remaining: Option<StripDecodeRun>,
    retry: Option<StripDecodeRun>,
    retry_state: StripThumbnailRetryState,
}

/// Split only the cell whose own budget expired out of a run.
///
/// The untouched suffix runs next so one slow cell cannot consume or fail its siblings. The first
/// timeout is queued once behind the rest of the window; a second timeout in the same request is
/// quiescent until an explicit request trigger changes the situation.
fn plan_timed_out_run(
    run: &StripDecodeRun,
    timed_out_cell: &PlannedStripCell,
    attempt_number: usize,
) -> TimedOutRunPlan {
    let timed_out_pos = run
        .cells
        .iter()
        .position(|cell| cell.id == timed_out_cell.id)
        .unwrap_or(run.cells.len());
    let remaining_cells = run
        .cells
        .get(timed_out_pos.saturating_add(1)..)
        .unwrap_or_default()
        .to_vec();
    let remaining = (!remaining_cells.is_empty()).then_some(StripDecodeRun {
        cells: remaining_cells,
    });
    if attempt_number == 1 {
        TimedOutRunPlan {
            remaining,
            retry: Some(StripDecodeRun {
                cells: vec![timed_out_cell.clone()],
            }),
            retry_state: StripThumbnailRetryState::Scheduled {
                trigger: StripThumbnailRetryTrigger::WindowPassCompleted,
                timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
            },
        }
    } else {
        TimedOutRunPlan {
            remaining,
            retry: None,
            retry_state: StripThumbnailRetryState::AwaitingTrigger {
                timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
            },
        }
    }
}

/// セルを可視優先・中心優先の連続 run にまとめる純関数。
///
/// 最も中心に近い可視 miss は単独 run にして最初に出す。残りは最大連続範囲へまとめ、
/// 可視 run をすべて終えてから lookahead run を処理する。可視範囲は中心・右・左の最大
/// 3 seek、lookahead も左右ごとに 1 seek へまとめ、セルごとの seek にはしない。
pub(crate) fn group_strip_decode_runs(
    cells: &[PlannedStripCell],
    center_index: f64,
    max_forward_gap_secs: f64,
) -> Vec<StripDecodeRun> {
    let mut visible: Vec<_> = cells.iter().filter(|cell| cell.visible).cloned().collect();
    let lookahead: Vec<_> = cells.iter().filter(|cell| !cell.visible).cloned().collect();
    let mut runs = Vec::new();

    if let Some((pivot_pos, _)) = visible.iter().enumerate().min_by(|(_, left), (_, right)| {
        let left_distance = (left.index as f64 - center_index).abs();
        let right_distance = (right.index as f64 - center_index).abs();
        left_distance
            .total_cmp(&right_distance)
            .then_with(|| left.index.cmp(&right.index))
    }) {
        let pivot = visible.remove(pivot_pos);
        runs.push(StripDecodeRun { cells: vec![pivot] });
    }

    runs.extend(group_one_priority_band(
        visible,
        center_index,
        max_forward_gap_secs,
    ));
    runs.extend(group_one_priority_band(
        lookahead,
        center_index,
        max_forward_gap_secs,
    ));
    runs
}

fn group_one_priority_band(
    mut cells: Vec<PlannedStripCell>,
    center_index: f64,
    max_forward_gap_secs: f64,
) -> Vec<StripDecodeRun> {
    cells.sort_by_key(|cell| cell.index);
    let mut grouped: Vec<Vec<PlannedStripCell>> = Vec::new();
    for cell in cells {
        let extends_last = grouped
            .last()
            .and_then(|run| run.last())
            .is_some_and(|previous| {
                let forward_gap_secs = cell.target_secs - previous.target_secs;
                previous.index.checked_add(1) == Some(cell.index)
                    && forward_gap_secs.is_finite()
                    && forward_gap_secs >= 0.0
                    && max_forward_gap_secs.is_finite()
                    && max_forward_gap_secs >= 0.0
                    && forward_gap_secs <= max_forward_gap_secs
            });
        if extends_last {
            if let Some(run) = grouped.last_mut() {
                run.push(cell);
            }
        } else {
            grouped.push(vec![cell]);
        }
    }

    grouped.sort_by(|left, right| {
        let left_distance = run_distance(left, center_index);
        let right_distance = run_distance(right, center_index);
        let left_is_right = left
            .first()
            .is_some_and(|cell| cell.index as f64 >= center_index);
        let right_is_right = right
            .first()
            .is_some_and(|cell| cell.index as f64 >= center_index);
        left_distance
            .total_cmp(&right_distance)
            // 同距離なら前方復号の公開順が自然な右側を先にする。
            .then_with(|| right_is_right.cmp(&left_is_right))
    });

    grouped
        .into_iter()
        .map(|cells| StripDecodeRun { cells })
        .collect()
}

fn run_distance(run: &[PlannedStripCell], center_index: f64) -> f64 {
    run.iter()
        .map(|cell| (cell.index as f64 - center_index).abs())
        .min_by(f64::total_cmp)
        .unwrap_or(f64::INFINITY)
}

/// supersede 時に保持済み結果と未処理 work を分ける純粋な判断結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StripSupersedeDecision {
    pub(crate) kept: BTreeSet<StripCellId>,
    pub(crate) discarded: Vec<StripCellId>,
}

pub(crate) fn decide_strip_supersede(
    settled: &BTreeSet<StripCellId>,
    active_cells: &[PlannedStripCell],
) -> StripSupersedeDecision {
    let discarded = active_cells
        .iter()
        .filter(|cell| !settled.contains(&cell.id))
        .map(|cell| cell.id)
        .collect();
    StripSupersedeDecision {
        kept: settled.clone(),
        discarded,
    }
}

#[derive(Clone)]
struct WindowRequest {
    id: u64,
    axis: Arc<StripAxis>,
    spec: StripWindowSpec,
    trigger: StripThumbnailRequestTrigger,
    requested_at: Instant,
}

fn cell_decode_budget_exhausted(elapsed: Duration) -> bool {
    elapsed >= Duration::from_secs(STRIP_THUMB_CELL_TIMEOUT_SECS)
}

fn timed_out_active_cell(
    run: &StripDecodeRun,
    active_cell_index: usize,
    elapsed: Duration,
) -> Option<PlannedStripCell> {
    cell_decode_budget_exhausted(elapsed)
        .then(|| run.cells.get(active_cell_index).cloned())
        .flatten()
}

fn retry_window_for(axis: &StripAxis, spec: StripWindowSpec) -> StripThumbnailRetryWindow {
    let work = plan_strip_window_work(axis, spec, &BTreeSet::new());
    StripThumbnailRetryWindow::from_requested_ids(&work.requested_ids)
}

fn cell_needs_request(
    outcome: Option<&StripThumbnailOutcome>,
    retry: Option<&StripThumbnailRetry>,
    current_window: &StripThumbnailRetryWindow,
    trigger: StripThumbnailRequestTrigger,
) -> bool {
    if outcome.is_some() {
        return false;
    }
    retry.is_none_or(|retry| {
        retry.window != *current_window || trigger.permits_same_window_timeout_retry()
    })
}

#[derive(Default)]
struct LatestWindowRequest {
    pending: Option<WindowRequest>,
}

impl LatestWindowRequest {
    fn replace(&mut self, request: WindowRequest) -> Option<WindowRequest> {
        self.pending.replace(request)
    }

    fn take(&mut self) -> Option<WindowRequest> {
        self.pending.take()
    }

    fn supersedes(&self, request_id: u64) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.id > request_id)
    }
}

struct SharedState {
    axis: StripAxisResolution,
    axis_diagnostics: Option<StripAxisDiagnostics>,
    cells: BTreeMap<StripCellId, StripThumbnailOutcome>,
    retry_cells: BTreeMap<StripCellId, StripThumbnailRetry>,
    status: StripThumbnailWorkerStatus,
    latest_request_failures: Vec<(usize, StripThumbnailFailure)>,
    /// 最後に処理を終えた要求の id。**終えた = 全セルが揃った、ではない。**
    /// supersede / cancel で途中で抜けた場合も含む。app はこれを見て「まだ処理中なので
    /// 待つ」と「もう手を離しているので、未着セルがあるなら頼み直す」を区別する。
    last_finished_request_id: Option<u64>,
    #[cfg(feature = "test-script")]
    decoder_open_count: u64,
    #[cfg(any(test, feature = "dev-tools"))]
    decode_diagnostics: StripThumbnailDecodeDiagnostics,
    fill_wait_emitted_request_id: Option<u64>,
}

impl SharedState {
    fn new() -> Self {
        Self {
            axis: StripAxisResolution::Resolving,
            axis_diagnostics: None,
            cells: BTreeMap::new(),
            retry_cells: BTreeMap::new(),
            status: StripThumbnailWorkerStatus::Running,
            latest_request_failures: Vec::new(),
            last_finished_request_id: None,
            #[cfg(feature = "test-script")]
            decoder_open_count: 0,
            #[cfg(any(test, feature = "dev-tools"))]
            decode_diagnostics: StripThumbnailDecodeDiagnostics::default(),
            fill_wait_emitted_request_id: None,
        }
    }

    fn snapshot(&self) -> StripThumbnailSnapshot {
        StripThumbnailSnapshot {
            axis: self.axis.clone(),
            #[cfg(feature = "dev-tools")]
            axis_diagnostics: self.axis_diagnostics.clone(),
            cells: self.cells.clone(),
            retry_cells: self.retry_cells.clone(),
            status: self.status.clone(),
            latest_request_failures: self.latest_request_failures.clone(),
            #[cfg(any(test, feature = "dev-tools"))]
            decode_diagnostics: self.decode_diagnostics.clone(),
        }
    }

    fn settled_ids(&self) -> BTreeSet<StripCellId> {
        self.cells.keys().copied().collect()
    }
}

fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// 停止済みワーカーへの要求を呼び出し側へ返す。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripThumbnailRequestError {
    WorkerStopped,
}

/// 動画 1 本につき 1 個作る、latest-wins のストリップ抽出ワーカー。
pub(crate) struct SeekStripThumbnailWorker {
    requests: Arc<Mutex<LatestWindowRequest>>,
    wake_tx: Sender<()>,
    state: Arc<Mutex<SharedState>>,
    cancel: Arc<AtomicBool>,
    next_request_id: AtomicU64,
    #[cfg(feature = "test-script")]
    test_script_instance_id: u64,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(feature = "test-script")]
static NEXT_TEST_SCRIPT_WORKER_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(feature = "test-script")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SeekStripThumbnailTestScriptObservation {
    pub(crate) instance_id: u64,
    pub(crate) decoder_open_count: u64,
    pub(crate) last_finished_request_id: Option<u64>,
    pub(crate) status: &'static str,
}

#[cfg(feature = "test-script")]
fn allocate_test_script_worker_instance_id() -> u64 {
    NEXT_TEST_SCRIPT_WORKER_INSTANCE_ID
        .try_update(Ordering::AcqRel, Ordering::Acquire, |current| {
            current.checked_add(1)
        })
        .expect("test-script seek-strip worker instance ids exhausted")
}

#[cfg(feature = "test-script")]
fn record_test_script_decoder_open(state: &Mutex<SharedState>) {
    let mut shared = lock_recover(state);
    shared.decoder_open_count = shared
        .decoder_open_count
        .checked_add(1)
        .expect("test-script seek-strip decoder-open count exhausted");
}

#[cfg(not(feature = "test-script"))]
fn record_test_script_decoder_open(_state: &Mutex<SharedState>) {}

struct SeekStripWorkerConfig {
    path: PathBuf,
    hw_decode: bool,
    cache: Option<Arc<TileThumbCache>>,
    duration_secs: f64,
    min_gap_secs: f64,
    fallback_interval_secs: f64,
}

impl SeekStripThumbnailWorker {
    /// Deterministic axis-only worker: no thread, file, decoder or wall-clock wait.
    #[cfg(test)]
    pub(crate) fn with_axis_for_sparse_1291_test(axis: StripAxisResolution) -> Self {
        let (wake_tx, _wake_rx) = bounded(1);
        let mut shared = SharedState::new();
        shared.status = match &axis {
            StripAxisResolution::Unavailable(reason) => {
                StripThumbnailWorkerStatus::MaterialUnavailable(*reason)
            }
            StripAxisResolution::Failed(error) => {
                StripThumbnailWorkerStatus::DecoderUnavailable(error.clone())
            }
            _ => StripThumbnailWorkerStatus::Running,
        };
        shared.axis = axis;
        Self {
            requests: Arc::new(Mutex::new(LatestWindowRequest::default())),
            wake_tx,
            state: Arc::new(Mutex::new(shared)),
            cancel: Arc::new(AtomicBool::new(false)),
            next_request_id: AtomicU64::new(1),
            #[cfg(feature = "test-script")]
            test_script_instance_id: allocate_test_script_worker_instance_id(),
            thread: None,
        }
    }

    /// ワーカーを起動する。DB と動画は生成したスレッド内でのみ触る。
    pub(crate) fn spawn(
        path: PathBuf,
        hw_decode: bool,
        cache: Option<Arc<TileThumbCache>>,
        duration_secs: f64,
        min_gap_secs: f64,
        fallback_interval_secs: f64,
    ) -> Self {
        let (wake_tx, wake_rx) = bounded::<()>(1);
        let requests = Arc::new(Mutex::new(LatestWindowRequest::default()));
        let state = Arc::new(Mutex::new(SharedState::new()));
        let cancel = Arc::new(AtomicBool::new(false));

        let worker_requests = Arc::clone(&requests);
        let worker_state = Arc::clone(&state);
        let worker_cancel = Arc::clone(&cancel);
        let config = SeekStripWorkerConfig {
            path,
            hw_decode,
            cache,
            duration_secs,
            min_gap_secs,
            fallback_interval_secs,
        };
        let thread_result = std::thread::Builder::new()
            .name("video-seek-strip-thumbs".into())
            .spawn(move || {
                run_worker(
                    config,
                    wake_rx,
                    worker_requests,
                    worker_state,
                    worker_cancel,
                );
            });
        let thread = match thread_result {
            Ok(handle) => Some(handle),
            Err(error) => {
                let mut shared = lock_recover(&state);
                shared.status = StripThumbnailWorkerStatus::ThreadSpawnFailed(error.to_string());
                shared.axis = StripAxisResolution::Failed(error.to_string());
                None
            }
        };

        Self {
            requests,
            wake_tx,
            state,
            cancel,
            next_request_id: AtomicU64::new(1),
            #[cfg(feature = "test-script")]
            test_script_instance_id: allocate_test_script_worker_instance_id(),
            thread,
        }
    }

    /// `(axis, center_index, visible_count, lookahead)` の最新窓と、再試行を許可した契機を要求する。
    pub(crate) fn request(
        &self,
        axis: Arc<StripAxis>,
        center_index: f64,
        visible_count: usize,
        lookahead: StripLookahead,
        trigger: StripThumbnailRequestTrigger,
    ) -> Result<u64, StripThumbnailRequestError> {
        if self.cancel.load(Ordering::Acquire)
            || matches!(
                lock_recover(&self.state).status,
                StripThumbnailWorkerStatus::Cancelled
                    | StripThumbnailWorkerStatus::MaterialUnavailable(_)
                    | StripThumbnailWorkerStatus::ThreadSpawnFailed(_)
            )
        {
            return Err(StripThumbnailRequestError::WorkerStopped);
        }

        let request_id = self.next_request_id.fetch_add(1, Ordering::AcqRel);
        let request = WindowRequest {
            id: request_id,
            axis,
            spec: StripWindowSpec::new(center_index, visible_count, lookahead),
            trigger,
            requested_at: Instant::now(),
        };
        lock_recover(&self.requests).replace(request);
        let _ = self.wake_tx.try_send(());
        Ok(request_id)
    }

    /// 表示範囲のうち、今回の型付き契機で要求できる未解決セルがあるか。
    ///
    /// snapshot を作らずに済ませる軽い問い合わせ。要求のたびに cells を丸ごと clone すると、
    /// 判定のためだけに毎回のコピーが乗る。時間切れセルは未解決だが、同じ窓の
    /// `DeliveryRecovery` では false にして毎フレームの再要求を防ぐ。
    pub(crate) fn any_cell_unsettled(
        &self,
        axis: &StripAxis,
        spec: StripWindowSpec,
        target_secs: &[f64],
        trigger: StripThumbnailRequestTrigger,
    ) -> bool {
        let current_window = retry_window_for(axis, spec);
        let shared = lock_recover(&self.state);
        target_secs.iter().any(|secs| {
            StripCellId::from_secs(*secs).is_none_or(|id| {
                cell_needs_request(
                    shared.cells.get(&id),
                    shared.retry_cells.get(&id),
                    &current_window,
                    trigger,
                )
            })
        })
    }

    /// ワーカーが最後に手を離した要求の id。**全セルが揃ったという意味ではない。**
    pub(crate) fn last_finished_request_id(&self) -> Option<u64> {
        lock_recover(&self.state).last_finished_request_id
    }

    #[cfg(feature = "test-script")]
    pub(crate) fn test_script_observation(&self) -> SeekStripThumbnailTestScriptObservation {
        let shared = lock_recover(&self.state);
        let status = match &shared.status {
            StripThumbnailWorkerStatus::Running => "running",
            StripThumbnailWorkerStatus::MaterialUnavailable(_) => "material_unavailable",
            StripThumbnailWorkerStatus::DecoderUnavailable(_) => "decoder_unavailable",
            StripThumbnailWorkerStatus::Cancelled => "cancelled",
            StripThumbnailWorkerStatus::ThreadSpawnFailed(_) => "thread_spawn_failed",
        };
        SeekStripThumbnailTestScriptObservation {
            instance_id: self.test_script_instance_id,
            decoder_open_count: shared.decoder_open_count,
            last_finished_request_id: shared.last_finished_request_id,
            status,
        }
    }
    /// 現在までの画像・型付き失敗を shallow clone して返す。
    pub(crate) fn snapshot(&self) -> StripThumbnailSnapshot {
        lock_recover(&self.state).snapshot()
    }

    /// close / 動画切替 / fullscreen 終了で呼ぶ停止境界。
    pub(crate) fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
        lock_recover(&self.state).status = StripThumbnailWorkerStatus::Cancelled;
        let _ = self.wake_tx.try_send(());
    }
}

impl Drop for SeekStripThumbnailWorker {
    fn drop(&mut self) {
        // seek / readback / SQLite 中の join は UI を止めるため、cancel だけ立てて detach する。
        self.cancel();
        let _ = self.thread.take();
    }
}

#[derive(Clone)]
struct DeferredCacheEntry {
    target_secs: f64,
    width: u32,
    height: u32,
    rgba: Arc<Vec<u8>>,
}

/// 永続キャッシュは次回も planner が要求するセル時刻で引く。
///
/// 復号フレームの実 PTS は表示結果に保持するが、edit list や DTS ベース索引では
/// セル時刻と一致しないため DB キーには使わない。
fn queue_deferred_cache_write(
    pending: &mut BTreeMap<i64, DeferredCacheEntry>,
    decoded: &DecodedCell,
) {
    pending
        .entry(decoded.cell.timestamp_ms)
        .or_insert(DeferredCacheEntry {
            target_secs: decoded.cell.target_secs,
            width: decoded.thumbnail.width,
            height: decoded.thumbnail.height,
            rgba: Arc::clone(&decoded.thumbnail.rgba),
        });
}

#[derive(Default)]
struct DecodeMetrics {
    seek: Duration,
    transform: Duration,
    total: Duration,
    decoded_frames: usize,
    published_cells: usize,
    runs: usize,
    discarded_on_supersede: usize,
}

impl DecodeMetrics {
    fn merge(&mut self, other: RunDecodeMetrics) {
        self.seek += other.seek;
        self.transform += other.transform;
        self.total += other.total;
        self.decoded_frames += other.decoded_frames;
        self.published_cells += other.published_cells;
        self.runs += 1;
    }

    fn decode_ms(&self) -> f64 {
        self.total
            .saturating_sub(self.seek)
            .saturating_sub(self.transform)
            .as_secs_f64()
            * 1000.0
    }
}

struct WorkerRuntime {
    decoder: Option<SeekStripDecoder>,
    hw_decode_failed: bool,
    decoder_unavailable: Option<String>,
    open_event_emitted: bool,
    deferred_cache_writes: BTreeMap<i64, DeferredCacheEntry>,
}

impl WorkerRuntime {
    fn new() -> Self {
        Self {
            decoder: None,
            hw_decode_failed: false,
            decoder_unavailable: None,
            open_event_emitted: false,
            deferred_cache_writes: BTreeMap::new(),
        }
    }
}

fn run_worker(
    config: SeekStripWorkerConfig,
    wake_rx: Receiver<()>,
    requests: Arc<Mutex<LatestWindowRequest>>,
    state: Arc<Mutex<SharedState>>,
    cancel: Arc<AtomicBool>,
) {
    let SeekStripWorkerConfig {
        path,
        hw_decode,
        cache,
        duration_secs,
        min_gap_secs,
        fallback_interval_secs,
    } = config;
    let mut runtime = WorkerRuntime::new();
    let video_mtime = std::fs::metadata(&path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0);

    let axis = resolve_strip_axis(&path, duration_secs, min_gap_secs, fallback_interval_secs);
    if cancel.load(Ordering::Acquire) {
        lock_recover(&state).status = StripThumbnailWorkerStatus::Cancelled;
        return;
    }
    match axis {
        Ok(ResolvedStripAxisOutcome::Ready(resolved)) => {
            let mut shared = lock_recover(&state);
            shared.axis_diagnostics = Some(resolved.diagnostics);
            shared.axis = StripAxisResolution::Ready(Arc::new(resolved.axis));
        }
        Ok(ResolvedStripAxisOutcome::Unavailable {
            reason,
            diagnostics,
        }) => {
            let mut shared = lock_recover(&state);
            shared.axis_diagnostics = Some(diagnostics);
            shared.status = StripThumbnailWorkerStatus::MaterialUnavailable(reason);
            shared.axis = StripAxisResolution::Unavailable(reason);
            return;
        }
        Err(error) => {
            let mut shared = lock_recover(&state);
            shared.status = StripThumbnailWorkerStatus::DecoderUnavailable(error.clone());
            shared.axis = StripAxisResolution::Failed(error);
            return;
        }
    }

    while !cancel.load(Ordering::Acquire) {
        let request = lock_recover(&requests).take();
        if let Some(request) = request {
            let request_id = request.id;
            process_window_request(
                &path,
                hw_decode,
                cache.as_ref(),
                video_mtime,
                &requests,
                &state,
                &cancel,
                &mut runtime,
                request,
            );
            // 早期 return が多い関数なので、記録は**戻ってきたこの 1 箇所**で行う。
            // 出口ごとに書くと、いつか足し忘れた出口が無言で残る。
            lock_recover(&state).last_finished_request_id = Some(request_id);
            continue;
        }

        flush_deferred_cache_writes(
            &path,
            cache.as_ref(),
            video_mtime,
            &requests,
            &cancel,
            &mut runtime.deferred_cache_writes,
        );
        if lock_recover(&requests).pending.is_some() {
            continue;
        }
        match wake_rx.recv() {
            Ok(()) => {}
            Err(_) => break,
        }
    }

    if cancel.load(Ordering::Acquire) {
        lock_recover(&state).status = StripThumbnailWorkerStatus::Cancelled;
    }
}

fn fallback_strip_axis(
    duration_secs: f64,
    fallback_interval_secs: f64,
    min_gap_secs: f64,
    diagnostics: StripAxisDiagnostics,
) -> Result<ResolvedStripAxisOutcome, String> {
    if !duration_secs.is_finite() {
        return Err("video duration is not finite".to_string());
    }
    if duration_secs <= 0.0 {
        return Err("video duration is not positive".to_string());
    }
    if !fallback_interval_secs.is_finite() {
        return Err("fallback strip interval is invalid".to_string());
    }
    if fallback_interval_secs <= 0.0 {
        return Err("fallback strip interval is not positive".to_string());
    }
    Ok(ResolvedStripAxisOutcome::Ready(ResolvedStripAxis {
        axis: StripAxis::TimeGrid {
            interval_secs: crate::video::seek_strip::time_grid_interval_secs(
                fallback_interval_secs,
                min_gap_secs,
            ),
            fallback_interval_secs,
            duration_secs,
        },
        diagnostics,
    }))
}

struct ResolvedStripAxis {
    axis: StripAxis,
    diagnostics: StripAxisDiagnostics,
}

enum ResolvedStripAxisOutcome {
    Ready(ResolvedStripAxis),
    Unavailable {
        reason: StripAxisUnavailableReason,
        diagnostics: StripAxisDiagnostics,
    },
}

fn resolve_strip_axis(
    path: &Path,
    duration_secs: f64,
    min_gap_secs: f64,
    fallback_interval_secs: f64,
) -> Result<ResolvedStripAxisOutcome, String> {
    ffmpeg::init().map_err(|error| error.to_string())?;
    let mut input = match ffmpeg::format::input(path) {
        Ok(input) => input,
        Err(_) => {
            return fallback_strip_axis(
                duration_secs,
                fallback_interval_secs,
                min_gap_secs,
                StripAxisDiagnostics::without_index(StripAxisResolutionReason::InputOpenFailed),
            );
        }
    };
    let (stream_index, time_base) = {
        let Some(stream) = input.streams().best(ffmpeg::media::Type::Video) else {
            return fallback_strip_axis(
                duration_secs,
                fallback_interval_secs,
                min_gap_secs,
                StripAxisDiagnostics::without_index(StripAxisResolutionReason::VideoStreamMissing),
            );
        };
        (stream.index(), stream.time_base())
    };
    if let Some(reason) = demuxer_time_grid_reason(input.format().name()) {
        return fallback_strip_axis(
            duration_secs,
            fallback_interval_secs,
            min_gap_secs,
            StripAxisDiagnostics::without_index(reason.into()),
        );
    }
    let Some(index) = enumerate_index_keyframes(&mut input, stream_index, time_base) else {
        return fallback_strip_axis(
            duration_secs,
            fallback_interval_secs,
            min_gap_secs,
            StripAxisDiagnostics::without_index(StripAxisResolutionReason::IndexUnavailable),
        );
    };
    let maximum_keyframe_gap_secs = index
        .keyframes
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .filter(|gap| gap.is_finite() && *gap >= 0.0)
        .max_by(f64::total_cmp);
    let mut diagnostics = StripAxisDiagnostics {
        reason: StripAxisResolutionReason::UsableKeyframeIndex,
        index_timestamps_monotonic: Some(index.monotonic),
        index_inversion_count: index.inversion_count,
        keyframe_count: index.keyframes.len(),
        first_keyframe_secs: index.keyframes.first().copied(),
        last_keyframe_secs: index.keyframes.last().copied(),
        maximum_keyframe_gap_secs,
    };
    match decide_enumerated_strip_axis(&index, duration_secs) {
        StripAxisDecision::KeyframeIndex => {
            let keyframes = index.keyframes;
            let adopted = thin_keyframes(&keyframes, min_gap_secs);
            if adopted.is_empty() {
                diagnostics.reason = StripAxisResolutionReason::NoAdoptedKeyframes;
                fallback_strip_axis(
                    duration_secs,
                    fallback_interval_secs,
                    min_gap_secs,
                    diagnostics,
                )
            } else {
                Ok(ResolvedStripAxisOutcome::Ready(ResolvedStripAxis {
                    axis: StripAxis::KeyframeIndex {
                        keyframes,
                        adopted,
                        duration_secs,
                    },
                    diagnostics,
                }))
            }
        }
        StripAxisDecision::Unavailable(reason) => {
            diagnostics.reason = StripAxisResolutionReason::SparseKeyframes;
            Ok(ResolvedStripAxisOutcome::Unavailable {
                reason,
                diagnostics,
            })
        }
        StripAxisDecision::TimeGrid(reason) => {
            diagnostics.reason = reason.into();
            fallback_strip_axis(
                duration_secs,
                fallback_interval_secs,
                min_gap_secs,
                diagnostics,
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_window_request(
    path: &Path,
    hw_decode: bool,
    cache: Option<&Arc<TileThumbCache>>,
    video_mtime: i64,
    requests: &Mutex<LatestWindowRequest>,
    state: &Mutex<SharedState>,
    cancel: &AtomicBool,
    runtime: &mut WorkerRuntime,
    request: WindowRequest,
) {
    {
        let mut shared = lock_recover(state);
        shared.latest_request_failures.clear();
        shared.fill_wait_emitted_request_id = None;
    }

    let retry_window = retry_window_for(&request.axis, request.spec);
    let settled = {
        let mut shared = lock_recover(state);
        shared
            .retry_cells
            .retain(|id, _| retry_window.requested_ids.contains(id));
        let mut settled = shared.settled_ids();
        for (id, retry) in &mut shared.retry_cells {
            let eligible =
                retry.window != retry_window || request.trigger.permits_same_window_timeout_retry();
            if eligible {
                retry.window = retry_window.clone();
                retry.state = StripThumbnailRetryState::Scheduled {
                    trigger: request.trigger.into(),
                    timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
                };
            } else {
                // A same-window delivery poll may recover a cell discarded by supersede, but a
                // timed-out cell waits for one of the explicit triggers above.
                settled.insert(*id);
            }
        }
        settled
    };
    let work = plan_strip_window_work(&request.axis, request.spec, &settled);
    // 窓が決まったこの時点で、窓の外の古いセルを予算まで落とす。落としたセルは
    // `settled_ids` から消えるので、また必要になれば次の要求が WebP cache から拾い直す。
    // UI へ渡す snapshot も `cells` の clone なので、ここを抑えると毎フレームの複製も
    // 累積セル数ではなく予算に比例する。
    {
        let mut shared = lock_recover(state);
        let dropped =
            plan_strip_cell_eviction(&shared.cells, &work.requested_ids, MAX_RETAINED_CELL_BYTES);
        if !dropped.is_empty() {
            for id in &dropped {
                shared.cells.remove(id);
            }
            crate::logger::log(format!(
                "[video-seek-strip] evicted {} decoded cells over {} MiB budget ({} left)",
                dropped.len(),
                MAX_RETAINED_CELL_BYTES / (1024 * 1024),
                shared.cells.len(),
            ));
        }
    }
    for &index in &work.invalid_cells {
        lock_recover(state)
            .latest_request_failures
            .push((index, StripThumbnailFailure::InvalidCellTime));
    }

    if maybe_emit_fill_wait(path, &request, &work, requests, state) {
        emit_open_once(path, &request.axis, 0, "memory", 0.0, runtime);
        quiesce_interrupted_retries(state, &retry_window);
        return;
    }

    let cache_hits = load_cached_cells(
        path,
        cache,
        video_mtime,
        requests,
        state,
        cancel,
        &request,
        &work,
        &work.cache_lookup,
    );
    let _ = maybe_emit_fill_wait(path, &request, &work, requests, state);

    if cancelled_or_superseded(cancel, requests, request.id) {
        emit_open_once(
            path,
            &request.axis,
            cache_hits.len(),
            "cache_only",
            0.0,
            runtime,
        );
        quiesce_interrupted_retries(state, &retry_window);
        return;
    }

    let mut decode_cells = plan_strip_decode_cells(&work.cache_lookup, &cache_hits);
    decode_cells.retain(|cell| !lock_recover(state).cells.contains_key(&cell.id));
    if decode_cells.is_empty() {
        emit_open_once(
            path,
            &request.axis,
            cache_hits.len(),
            "cache_only",
            0.0,
            runtime,
        );
        quiesce_interrupted_retries(state, &retry_window);
        return;
    }
    let open_t0 = Instant::now();
    if runtime.decoder.is_none() && runtime.decoder_unavailable.is_none() {
        let use_hw = hw_decode && !runtime.hw_decode_failed;
        match SeekStripDecoder::open(path, use_hw, StripDecodeMode::KeyframesOnly) {
            Ok(decoder) => {
                record_decoder_path(state, &decoder);
                record_test_script_decoder_open(state);
                runtime.decoder = Some(decoder);
            }
            Err(error) => {
                runtime.decoder_unavailable = Some(error.clone());
                lock_recover(state).status =
                    StripThumbnailWorkerStatus::DecoderUnavailable(error.clone());
            }
        }
    }
    let open_ms = open_t0.elapsed().as_secs_f64() * 1000.0;
    let open_path = runtime
        .decoder
        .as_ref()
        .map(SeekStripDecoder::decode_path)
        .unwrap_or("unavailable");
    emit_open_once(
        path,
        &request.axis,
        cache_hits.len(),
        open_path,
        open_ms,
        runtime,
    );

    if let Some(error) = runtime.decoder_unavailable.clone() {
        for cell in &decode_cells {
            publish_failure(
                state,
                cell,
                StripThumbnailFailure::DecoderUnavailable(error.clone()),
            );
        }
        return;
    }
    let mut metrics = DecodeMetrics::default();
    let mut superseded = false;
    // どの出口で run ループを抜けたかを残す。抜け方によっては**セルが未着のまま**になり、
    // app 側は要求済みとしか分からない (2026-08-27 の「末尾数枚が黒い」調査)。
    let mut exit_reason = "complete";
    let planned_cells: Vec<(usize, StripCellId)> = decode_cells
        .iter()
        .map(|cell| (cell.index, cell.id))
        .collect();
    let mut retry_with_software = true;
    let mut timeout_attempts = BTreeMap::<StripCellId, usize>::new();
    let max_forward_gap_secs = strip_decode_run_max_forward_gap_secs(
        lock_recover(state)
            .axis_diagnostics
            .as_ref()
            .and_then(|diagnostics| diagnostics.maximum_keyframe_gap_secs),
    );
    while retry_with_software && !cancel.load(Ordering::Acquire) {
        retry_with_software = false;
        decode_cells.retain(|cell| !lock_recover(state).cells.contains_key(&cell.id));
        let mut runs = VecDeque::from(group_strip_decode_runs(
            &decode_cells,
            request.spec.center_index,
            max_forward_gap_secs,
        ));
        while let Some(run) = runs.pop_front() {
            if cancelled_or_superseded(cancel, requests, request.id) {
                let decision =
                    decide_strip_supersede(&lock_recover(state).settled_ids(), &run.cells);
                metrics.discarded_on_supersede += decision.discarded.len();
                superseded = !cancel.load(Ordering::Acquire);
                exit_reason = if superseded {
                    "superseded_before_run"
                } else {
                    "cancelled_before_run"
                };
                break;
            }

            let decoder_was_hw = runtime
                .decoder
                .as_ref()
                .is_some_and(SeekStripDecoder::hw_decode_active);
            let decoder_was_keyframes_only = runtime
                .decoder
                .as_ref()
                .is_some_and(SeekStripDecoder::keyframes_only);
            mark_retry_running(state, &run.cells, &retry_window);
            let result = {
                let Some(decoder) = runtime.decoder.as_mut() else {
                    exit_reason = "decoder_gone";
                    break;
                };
                let pending_writes = &mut runtime.deferred_cache_writes;
                let mut publish = |decoded: DecodedCell| {
                    publish_ready(state, &decoded.cell, decoded.thumbnail.clone());
                    queue_deferred_cache_write(pending_writes, &decoded);
                    let _ = maybe_emit_fill_wait(path, &request, &work, requests, state);
                };
                decoder.decode_run(&run, request.id, requests, cancel, &mut publish)
            };
            let full_frame_retry = decoder_was_keyframes_only
                .then(|| result.full_frame_retry_reason())
                .flatten();
            metrics.merge(result.metrics);
            if let Some(failure) = full_frame_retry {
                runtime.decoder = None;
                record_full_frame_retry(state, &failure);
                // 復号モードとハードウェアは別々の軸。keyframe-only では stream の参照状態を
                // 復元できない、というのがこの retry の理由なので、直すのは**モードだけ**。
                // ハードウェア由来の失敗には下の software retry が別にある。
                match SeekStripDecoder::open(
                    path,
                    hw_decode && !runtime.hw_decode_failed,
                    StripDecodeMode::FullFrames,
                ) {
                    Ok(decoder) => {
                        record_decoder_path(state, &decoder);
                        record_test_script_decoder_open(state);
                        runtime.decoder = Some(decoder);
                        retry_with_software = true;
                    }
                    Err(error) => {
                        runtime.decoder_unavailable = Some(error.clone());
                        lock_recover(state).status =
                            StripThumbnailWorkerStatus::DecoderUnavailable(error.clone());
                        for cell in &decode_cells {
                            publish_failure(
                                state,
                                cell,
                                StripThumbnailFailure::DecoderUnavailable(error.clone()),
                            );
                        }
                    }
                }
                crate::logger::log(format!(
                    "video-seek-strip-thumbs keyframe-only decode incomplete; retrying full-frame decode with one-index-entry pre-roll: {:?}",
                    failure
                ));
                break;
            }
            for (cell, failure) in &result.cell_failures {
                publish_failure(state, cell, failure.clone());
            }
            match result.stop {
                RunStop::Complete => {}
                RunStop::Cancelled => {
                    exit_reason = "cancelled_in_run";
                    break;
                }
                RunStop::Superseded => {
                    exit_reason = "superseded_in_run";
                    let decision =
                        decide_strip_supersede(&lock_recover(state).settled_ids(), &run.cells);
                    metrics.discarded_on_supersede += decision.discarded.len();
                    superseded = true;
                    break;
                }
                RunStop::TimedOut(cell) => {
                    let attempt_number = timeout_attempts
                        .entry(cell.id)
                        .and_modify(|attempts| *attempts += 1)
                        .or_insert(1);
                    let timeout_plan = plan_timed_out_run(&run, &cell, *attempt_number);
                    publish_retry_state(state, &cell, &retry_window, timeout_plan.retry_state);
                    if let Some(retry) = timeout_plan.retry {
                        runs.push_back(retry);
                    } else {
                        exit_reason = "cell_timeout_awaiting_trigger";
                    }
                    if let Some(remaining) = timeout_plan.remaining {
                        runs.push_front(remaining);
                    }
                }
                RunStop::Failed(failure)
                    if decoder_was_hw && failure.should_retry_in_software() =>
                {
                    runtime.hw_decode_failed = true;
                    runtime.decoder = None;
                    record_software_retry(state, &failure);
                    // software へ落とすときも復号モードは保つ。ここで keyframe-only へ戻すと、
                    // full-frame まで進んだ run が振り出しに戻り、同じ retry をもう一往復する。
                    let mode = if decoder_was_keyframes_only {
                        StripDecodeMode::KeyframesOnly
                    } else {
                        StripDecodeMode::FullFrames
                    };
                    match SeekStripDecoder::open(path, false, mode) {
                        Ok(decoder) => {
                            record_decoder_path(state, &decoder);
                            record_test_script_decoder_open(state);
                            runtime.decoder = Some(decoder);
                            retry_with_software = true;
                        }
                        Err(error) => {
                            runtime.decoder_unavailable = Some(error.clone());
                            lock_recover(state).status =
                                StripThumbnailWorkerStatus::DecoderUnavailable(error.clone());
                            for cell in &decode_cells {
                                publish_failure(
                                    state,
                                    cell,
                                    StripThumbnailFailure::DecoderUnavailable(error.clone()),
                                );
                            }
                        }
                    }
                    crate::logger::log(format!(
                        "video-seek-strip-thumbs HW failure; retrying in software: {:?}",
                        failure
                    ));
                    break;
                }
                RunStop::Failed(failure) => {
                    for cell in &run.cells {
                        publish_failure(state, cell, failure.clone());
                    }
                }
            }
        }
    }

    quiesce_interrupted_retries(state, &retry_window);

    // 未着のまま終わったセルだけを名指しする。app 側の 1 行と突き合わせれば、
    // どちらが落としたかが決まる。
    let unresolved: Vec<usize> = {
        let shared = lock_recover(state);
        planned_cells
            .iter()
            .filter(|(_, id)| !shared.cells.contains_key(id))
            .map(|(index, _)| *index)
            .collect()
    };
    if !unresolved.is_empty() {
        crate::logger::log(format!(
            "[video-seek-strip] window {} left cells unresolved: exit={exit_reason} planned={:?} unresolved={unresolved:?}",
            request.id,
            planned_cells
                .iter()
                .map(|(index, _)| *index)
                .collect::<Vec<_>>(),
        ));
    }
    emit_decode(path, &request, runtime, &metrics, superseded);
}

#[allow(clippy::too_many_arguments)]
fn load_cached_cells(
    path: &Path,
    cache: Option<&Arc<TileThumbCache>>,
    video_mtime: i64,
    requests: &Mutex<LatestWindowRequest>,
    state: &Mutex<SharedState>,
    cancel: &AtomicBool,
    request: &WindowRequest,
    work: &StripWindowWork,
    cells: &[PlannedStripCell],
) -> BTreeSet<StripCellId> {
    let Some(cache) = cache else {
        return BTreeSet::new();
    };
    let timestamps: Vec<i64> = cells.iter().map(|cell| cell.timestamp_ms).collect();
    let rows = cache.lookup_webp_batch(path, &timestamps, video_mtime, STRIP_THUMB_EXTRACT_WIDTH);
    let mut hits = BTreeSet::new();
    for (cell, row) in cells.iter().zip(rows) {
        if cancelled_or_superseded(cancel, requests, request.id) {
            break;
        }
        let Some(webp) = row else {
            continue;
        };
        let Some((width, height, rgba)) = crate::catalog::decode_thumb_to_rgba(&webp) else {
            crate::logger::log(format!(
                "video-seek-strip-thumbs corrupt cache row: path={} timestamp_ms={}",
                path.display(),
                cell.timestamp_ms
            ));
            continue;
        };
        let thumbnail = StripThumbnail {
            target_secs: cell.target_secs,
            width,
            height,
            rgba: Arc::new(rgba),
        };
        publish_ready(state, cell, thumbnail);
        hits.insert(cell.id);
        let _ = maybe_emit_fill_wait(path, request, work, requests, state);
    }
    hits
}

fn publish_ready(state: &Mutex<SharedState>, cell: &PlannedStripCell, thumbnail: StripThumbnail) {
    let mut shared = lock_recover(state);
    shared.retry_cells.remove(&cell.id);
    shared
        .cells
        .insert(cell.id, StripThumbnailOutcome::Ready(thumbnail));
}

fn publish_failure(
    state: &Mutex<SharedState>,
    cell: &PlannedStripCell,
    failure: StripThumbnailFailure,
) {
    let mut shared = lock_recover(state);
    if shared.cells.contains_key(&cell.id) {
        return;
    }
    shared.retry_cells.remove(&cell.id);
    shared
        .cells
        .insert(cell.id, StripThumbnailOutcome::Failed(failure));
}

fn publish_retry_state(
    state: &Mutex<SharedState>,
    cell: &PlannedStripCell,
    retry_window: &StripThumbnailRetryWindow,
    retry_state: StripThumbnailRetryState,
) {
    let mut shared = lock_recover(state);
    if shared.cells.contains_key(&cell.id) {
        return;
    }
    shared.retry_cells.insert(
        cell.id,
        StripThumbnailRetry {
            state: retry_state,
            window: retry_window.clone(),
        },
    );
}

fn mark_retry_running(
    state: &Mutex<SharedState>,
    cells: &[PlannedStripCell],
    retry_window: &StripThumbnailRetryWindow,
) {
    let mut shared = lock_recover(state);
    for cell in cells {
        let Some(retry) = shared.retry_cells.get_mut(&cell.id) else {
            continue;
        };
        if retry.window != *retry_window {
            continue;
        }
        if let StripThumbnailRetryState::Scheduled {
            trigger,
            timeout_secs,
        } = retry.state
        {
            retry.state = StripThumbnailRetryState::Running {
                trigger,
                timeout_secs,
            };
        }
    }
}

fn quiesce_interrupted_retries(
    state: &Mutex<SharedState>,
    retry_window: &StripThumbnailRetryWindow,
) {
    let mut shared = lock_recover(state);
    for retry in shared.retry_cells.values_mut() {
        if retry.window == *retry_window
            && matches!(
                retry.state,
                StripThumbnailRetryState::Scheduled { .. }
                    | StripThumbnailRetryState::Running { .. }
            )
        {
            retry.state = StripThumbnailRetryState::AwaitingTrigger {
                timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
            };
        }
    }
}

fn all_visible_ready(work: &StripWindowWork, state: &Mutex<SharedState>) -> bool {
    let invalid_visible = work.invalid_cells.iter().any(|index| {
        work.visible_range
            .as_ref()
            .is_some_and(|range| *index >= range.start() && *index <= range.end())
    });
    if work.visible_ids.is_empty() || invalid_visible {
        return false;
    }
    let shared = lock_recover(state);
    work.visible_ids
        .iter()
        .all(|id| matches!(shared.cells.get(id), Some(StripThumbnailOutcome::Ready(_))))
}

fn maybe_emit_fill_wait(
    path: &Path,
    request: &WindowRequest,
    work: &StripWindowWork,
    requests: &Mutex<LatestWindowRequest>,
    state: &Mutex<SharedState>,
) -> bool {
    if lock_recover(requests).supersedes(request.id) {
        return false;
    }
    if !all_visible_ready(work, state) {
        return false;
    }
    {
        let mut shared = lock_recover(state);
        if shared.fill_wait_emitted_request_id == Some(request.id) {
            return true;
        }
        shared.fill_wait_emitted_request_id = Some(request.id);
    }
    if crate::perf::is_enabled() {
        let key = path.display().to_string();
        crate::perf::event(
            "video_strip",
            "fill_wait",
            Some(&key),
            0,
            &[
                ("request_id", serde_json::Value::from(request.id)),
                (
                    "ms",
                    serde_json::Value::from(request.requested_at.elapsed().as_secs_f64() * 1000.0),
                ),
                (
                    "visible_cells",
                    serde_json::Value::from(work.visible_ids.len() as u64),
                ),
            ],
        );
    }
    true
}

fn emit_open_once(
    path: &Path,
    axis: &StripAxis,
    cache_hits: usize,
    decode_path: &str,
    open_ms: f64,
    runtime: &mut WorkerRuntime,
) {
    if runtime.open_event_emitted {
        return;
    }
    runtime.open_event_emitted = true;
    if crate::perf::is_enabled() {
        let key = path.display().to_string();
        let (axis_kind, keyframe_count) = match axis {
            StripAxis::KeyframeIndex { keyframes, .. } => ("keyframe_index", keyframes.len()),
            StripAxis::TimeGrid { .. } => ("time_grid", 0),
        };
        crate::perf::event(
            "video_strip",
            "open",
            Some(&key),
            0,
            &[
                ("axis_kind", serde_json::Value::from(axis_kind)),
                (
                    "keyframe_count",
                    serde_json::Value::from(keyframe_count as u64),
                ),
                ("cache_hits", serde_json::Value::from(cache_hits as u64)),
                ("open_ms", serde_json::Value::from(open_ms)),
                ("decode_path", serde_json::Value::from(decode_path)),
            ],
        );
    }
}

fn emit_decode(
    path: &Path,
    request: &WindowRequest,
    runtime: &WorkerRuntime,
    metrics: &DecodeMetrics,
    superseded: bool,
) {
    if crate::perf::is_enabled() {
        let key = path.display().to_string();
        let decode_path = runtime
            .decoder
            .as_ref()
            .map(SeekStripDecoder::decode_path)
            .unwrap_or("unavailable");
        crate::perf::event(
            "video_strip",
            "decode",
            Some(&key),
            0,
            &[
                ("request_id", serde_json::Value::from(request.id)),
                (
                    "seek_ms",
                    serde_json::Value::from(metrics.seek.as_secs_f64() * 1000.0),
                ),
                ("decode_ms", serde_json::Value::from(metrics.decode_ms())),
                (
                    "transform_ms",
                    serde_json::Value::from(metrics.transform.as_secs_f64() * 1000.0),
                ),
                (
                    "decoded_frames",
                    serde_json::Value::from(metrics.decoded_frames as u64),
                ),
                (
                    "published_cells",
                    serde_json::Value::from(metrics.published_cells as u64),
                ),
                ("runs", serde_json::Value::from(metrics.runs as u64)),
                ("superseded", serde_json::Value::from(superseded)),
                (
                    "discarded_cells",
                    serde_json::Value::from(metrics.discarded_on_supersede as u64),
                ),
                ("decode_path", serde_json::Value::from(decode_path)),
            ],
        );
    }
}

/// 1 本のデコーダーを開いたまま、指定時刻へ順にシークして 1 枚ずつ取り出す。
///
/// **CLI の計測とは前提が違う。** `ffmpeg -ss` はシークのたびにデコーダーを作り直すので、
/// ハードウェア復号は D3D11 デバイス生成を毎回払う。ストリップはセッション中デコーダーを
/// 開いたままなので、その差を含めない比較がいる (backlog §1.190)。
#[cfg(feature = "dev-tools")]
pub struct SeekDecodeSample {
    pub target_secs: f64,
    pub total_ms: f64,
    pub seek_ms: f64,
    pub transform_ms: f64,
    pub decoded_frames: usize,
    pub published: bool,
}

/// 実際の `decode_run` をそのまま使い、デコーダーを開いたまま各時刻を計測する。
#[cfg(feature = "dev-tools")]
pub fn bench_persistent_decoder(
    path: &Path,
    hw_preferred: bool,
    keyframes_only: bool,
    tolerance_secs: f64,
    targets: &[f64],
) -> Result<(String, Vec<SeekDecodeSample>), String> {
    let mode = if keyframes_only {
        StripDecodeMode::KeyframesOnly
    } else {
        StripDecodeMode::FullFrames
    };
    let mut decoder = SeekStripDecoder::open(path, hw_preferred, mode)?;
    let decode_path = decoder.decode_path().to_string();
    let requests = Mutex::new(LatestWindowRequest::default());
    let cancel = AtomicBool::new(false);
    let mut samples = Vec::with_capacity(targets.len());
    for (index, target) in targets.iter().copied().enumerate() {
        let id = StripCellId::from_secs(target).ok_or_else(|| "invalid target".to_string())?;
        let cell = PlannedStripCell {
            index,
            id,
            target_secs: target,
            timestamp_ms: timestamp_ms(target).unwrap_or(0),
            visible: true,
            exact_keyframe: false,
            frame_match_tolerance: FrameMatchTolerance::symmetric(tolerance_secs),
        };
        let run = StripDecodeRun { cells: vec![cell] };
        let mut published = false;
        let started = Instant::now();
        let result = decoder.decode_run(&run, 0, &requests, &cancel, &mut |_| {
            published = true;
        });
        samples.push(SeekDecodeSample {
            target_secs: target,
            total_ms: started.elapsed().as_secs_f64() * 1000.0,
            seek_ms: result.metrics.seek.as_secs_f64() * 1000.0,
            transform_ms: result.metrics.transform.as_secs_f64() * 1000.0,
            decoded_frames: result.metrics.decoded_frames,
            published,
        });
    }
    Ok((decode_path, samples))
}

fn cancelled_or_superseded(
    cancel: &AtomicBool,
    requests: &Mutex<LatestWindowRequest>,
    request_id: u64,
) -> bool {
    cancel.load(Ordering::Acquire) || lock_recover(requests).supersedes(request_id)
}

fn flush_deferred_cache_writes(
    path: &Path,
    cache: Option<&Arc<TileThumbCache>>,
    video_mtime: i64,
    requests: &Mutex<LatestWindowRequest>,
    cancel: &AtomicBool,
    pending: &mut BTreeMap<i64, DeferredCacheEntry>,
) {
    let Some(cache) = cache else {
        pending.clear();
        return;
    };
    let keys: Vec<i64> = pending.keys().copied().collect();
    for timestamp_ms in keys {
        if cancel.load(Ordering::Acquire) || lock_recover(requests).pending.is_some() {
            break;
        }
        let Some(entry) = pending.remove(&timestamp_ms) else {
            continue;
        };
        let expected_len = (entry.width as usize)
            .checked_mul(entry.height as usize)
            .and_then(|pixels| pixels.checked_mul(4));
        if expected_len != Some(entry.rgba.len()) {
            crate::logger::log(format!(
                "video-seek-strip-thumbs refusing invalid RGBA cache payload: target={}",
                entry.target_secs
            ));
            continue;
        }
        let encoder = webp::Encoder::from_rgba(entry.rgba.as_slice(), entry.width, entry.height);
        let webp = encoder.encode(70.0);
        if let Err(error) = cache.store_webp(
            path,
            STRIP_THUMB_EXTRACT_WIDTH,
            timestamp_ms,
            video_mtime,
            entry.height,
            webp.as_ref(),
        ) {
            crate::logger::log(format!(
                "video-seek-strip-thumbs cache store failed: {error}"
            ));
        }
    }
}

struct SeekStripDecoder {
    input: ffmpeg::format::context::Input,
    packet_reader: super::keyframe_seek::PacketReader,
    timeline: crate::video::media_timeline::MediaTimeline,
    stream_idx: usize,
    tb_num: f64,
    tb_den: f64,
    geometry: DecoderGeometry,
    scaler: Option<ffmpeg::software::scaling::Context>,
    scaler_src_fmt: Option<ffmpeg::format::Pixel>,
    decoder: crate::video::decoder::AuxVideoDecoder,
    mode: StripDecodeMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StripDecodeMode {
    KeyframesOnly,
    FullFrames,
}

#[derive(Clone, Copy)]
struct DecoderGeometry {
    src_w: u32,
    src_h: u32,
    scaled_w: u32,
    scaled_h: u32,
    dst_w: u32,
    dst_h: u32,
    orientation: crate::video::display_metadata::VideoOrientation,
}

impl SeekStripDecoder {
    fn open(path: &Path, hw_preferred: bool, mode: StripDecodeMode) -> Result<Self, String> {
        use ffmpeg::media::Type as MediaType;

        ffmpeg::init().map_err(|error| format!("ffmpeg init failed: {error}"))?;
        let input =
            ffmpeg::format::input(path).map_err(|error| format!("open input failed: {error}"))?;
        let timeline = crate::video::media_timeline::MediaTimeline::from_input(&input);
        let video_stream = input
            .streams()
            .best(MediaType::Video)
            .ok_or_else(|| "video stream not found".to_string())?;
        let stream_idx = video_stream.index();
        let time_base = video_stream.time_base();
        if time_base.numerator() <= 0 || time_base.denominator() <= 0 {
            return Err("invalid video time base".to_string());
        }
        let tb_num = f64::from(time_base.numerator());
        let tb_den = f64::from(time_base.denominator());
        let orientation = crate::video::display_metadata::orientation_from_stream(&video_stream);
        let params_ref = video_stream.parameters();
        let sar = params_ref.sample_aspect_ratio();
        let (sar_num, sar_den) =
            crate::video::decoder::normalize_sar(sar.numerator(), sar.denominator());
        let params = crate::video::decoder::clone_codec_parameters(&params_ref)?;
        let codec_id = params.id();
        let mut decoder = crate::video::decoder::open_aux_video_decoder_with_fallback(
            &params,
            codec_id,
            hw_preferred,
            "video-seek-strip-thumbs",
        )?;
        if mode == StripDecodeMode::KeyframesOnly {
            decoder.decoder_mut().skip_frame(ffmpeg::Discard::NonKey);
        }
        let src_w = decoder.width();
        let src_h = decoder.height();
        if src_w == 0 || src_h == 0 {
            return Err(format!("invalid decoded dimensions {src_w}x{src_h}"));
        }
        let (dst_w, dst_h) = crate::video::display_metadata::fit_display_within(
            src_w,
            src_h,
            sar_num,
            sar_den,
            orientation,
            STRIP_THUMB_EXTRACT_WIDTH,
            STRIP_THUMB_EXTRACT_HEIGHT,
        );
        let (scaled_w, scaled_h) = if orientation.swaps_axes() {
            (dst_h, dst_w)
        } else {
            (dst_w, dst_h)
        };
        crate::logger::log(format!(
            "video-seek-strip-thumbs decoder ready: codec={} decoder={} decode_path={} d3d11va_supported={} d3d11va_config={} src_size={}x{} scale_size={}x{} display_size={}x{} orientation={orientation:?}",
            codec_id.name(),
            decoder.decoder_name(),
            if decoder.hw_decode_active() {
                "hw_d3d11va"
            } else {
                "sw"
            },
            decoder.d3d11va_supported(),
            decoder.d3d11va_config(),
            src_w,
            src_h,
            scaled_w,
            scaled_h,
            dst_w,
            dst_h,
        ));

        Ok(Self {
            input,
            packet_reader: super::keyframe_seek::PacketReader::default(),
            timeline,
            stream_idx,
            tb_num,
            tb_den,
            geometry: DecoderGeometry {
                src_w,
                src_h,
                scaled_w,
                scaled_h,
                dst_w,
                dst_h,
                orientation,
            },
            scaler: None,
            scaler_src_fmt: None,
            decoder,
            mode,
        })
    }

    fn hw_decode_active(&self) -> bool {
        self.decoder.hw_decode_active()
    }

    fn decode_path(&self) -> &'static str {
        if self.hw_decode_active() {
            "hw_d3d11va"
        } else {
            "sw"
        }
    }

    fn keyframes_only(&self) -> bool {
        self.mode == StripDecodeMode::KeyframesOnly
    }

    fn decode_run(
        &mut self,
        run: &StripDecodeRun,
        request_id: u64,
        requests: &Mutex<LatestWindowRequest>,
        cancel: &AtomicBool,
        publish: &mut impl FnMut(DecodedCell),
    ) -> RunDecodeResult {
        use ffmpeg::util::frame::video::Video;

        let run_t0 = Instant::now();
        self.packet_reader.clear();
        let Some(first) = run.cells.first() else {
            return RunDecodeResult::complete();
        };
        // The budget starts at this cell's seek, not when its containing window was requested.
        // `active_cell_index` lets the packet loop observe cursor progress without borrowing the
        // decode closure's mutable cursor.
        let active_cell_index = Cell::new(0usize);
        let cell_started_at = Cell::new(Instant::now());
        let seek_target_secs = if self.mode == StripDecodeMode::FullFrames {
            first.target_secs
                - first.frame_match_tolerance.before_secs
                - FRAME_PTS_MATCH_EPSILON_SECS
        } else {
            first.target_secs
        };
        let Some(seek_pts) =
            secs_to_av_time_base(self.timeline.media_to_raw_secs(seek_target_secs))
        else {
            return RunDecodeResult::failed(StripThumbnailFailure::SeekFailed(
                "target is outside AV_TIME_BASE range".to_string(),
            ));
        };
        let seek_t0 = Instant::now();
        let seek_result =
            self.packet_reader
                .seek(&mut self.input, -1, seek_pts, Some(self.stream_idx), || {
                    cancelled_or_superseded(cancel, requests, request_id)
                });
        self.decoder.decoder_mut().flush();
        let seek_elapsed = seek_t0.elapsed();
        if matches!(seek_result, Ok(super::keyframe_seek::SeekOutcome::Aborted)) {
            return RunDecodeResult {
                stop: if cancel.load(Ordering::Acquire) {
                    RunStop::Cancelled
                } else {
                    RunStop::Superseded
                },
                metrics: RunDecodeMetrics {
                    seek: seek_elapsed,
                    total: run_t0.elapsed(),
                    ..RunDecodeMetrics::default()
                },
                cell_failures: Vec::new(),
            };
        }
        if let Err(error) = seek_result {
            return RunDecodeResult {
                stop: RunStop::Failed(StripThumbnailFailure::SeekFailed(format!(
                    "keyframe seek failed: {error}"
                ))),
                metrics: RunDecodeMetrics {
                    seek: seek_elapsed,
                    total: run_t0.elapsed(),
                    ..RunDecodeMetrics::default()
                },
                cell_failures: Vec::new(),
            };
        }

        let geometry = self.geometry;
        let stream_idx = self.stream_idx;
        let tb_num = self.tb_num;
        let tb_den = self.tb_den;
        let timeline = self.timeline;
        let hw_active = self.hw_decode_active();
        let input = &mut self.input;
        let packet_reader = &mut self.packet_reader;
        let decoder = &mut self.decoder;
        let scaler = &mut self.scaler;
        let scaler_src_fmt = &mut self.scaler_src_fmt;
        let mut cursor = 0usize;
        let mut last_frame: Option<(Video, f64)> = None;
        let mut first_demux_error: Option<String> = None;
        let mut first_decode_error: Option<String> = None;
        let mut decoded_frames = 0usize;
        let mut published_cells = 0usize;
        let mut transform_elapsed = Duration::ZERO;
        let indexed_presentation_targets = RefCell::new(BTreeMap::new());
        let mut cell_failures = Vec::new();
        let reset_cell_budget = |next_cursor: usize| {
            active_cell_index.set(next_cursor);
            cell_started_at.set(Instant::now());
        };

        let mut publish_frame_for =
            |frame: &Video, cells: &[PlannedStripCell]| -> Result<(), StripThumbnailFailure> {
                if cells.is_empty() {
                    return Ok(());
                }
                let transform_t0 = Instant::now();
                let image = convert_keyframe(frame, geometry, scaler, scaler_src_fmt)
                    .map_err(StripThumbnailFailure::ConvertFailed)?;
                transform_elapsed += transform_t0.elapsed();
                for cell in cells {
                    let decoded = DecodedCell {
                        cell: cell.clone(),
                        thumbnail: StripThumbnail {
                            target_secs: cell.target_secs,
                            width: image.width,
                            height: image.height,
                            rgba: Arc::clone(&image.rgba),
                        },
                    };
                    publish(decoded);
                    published_cells += 1;
                }
                Ok(())
            };

        let mut accept_frame = |frame: Video| -> Result<bool, StripThumbnailFailure> {
            decoded_frames += 1;
            let Some(current_cell) = run.cells.get(cursor) else {
                return Ok(true);
            };
            let Some(pts) = crate::video::decoder::video_frame_timestamp(&frame) else {
                crate::logger::log(format!(
                    "video-seek-strip-thumbs frame PTS missing; using requested time: {}",
                    current_cell.target_secs
                ));
                publish_frame_for(&frame, &run.cells[cursor..cursor + 1])?;
                cursor += 1;
                reset_cell_budget(cursor);
                last_frame = None;
                return Ok(cursor >= run.cells.len());
            };
            let pts_secs = timeline.raw_to_media_secs(pts as f64 * tb_num / tb_den);
            if !pts_secs.is_finite() || pts_secs < 0.0 {
                return Err(StripThumbnailFailure::DecodeFailed(
                    "decoded keyframe has invalid PTS".to_string(),
                ));
            }

            // TimeGrid の先頭は backward seek で着地した直前キーフレームそのもの。
            // 次のキーフレームを待たず公開し、中心セルの first-frame latency を守る。
            if decoded_frames == 1
                && !current_cell.exact_keyframe
                && pts_secs <= current_cell.target_secs + FRAME_PTS_MATCH_EPSILON_SECS
            {
                if is_preceding_frame_within_tolerance(
                    current_cell.target_secs,
                    pts_secs,
                    current_cell.frame_match_tolerance,
                ) {
                    publish_frame_for(&frame, &run.cells[cursor..cursor + 1])?;
                    cursor += 1;
                    reset_cell_budget(cursor);
                    last_frame = Some((frame, pts_secs));
                    return Ok(cursor >= run.cells.len());
                }
                // The landed frame is too old for this TimeGrid cell. Keep decoding so a
                // bounded following frame can satisfy it instead.
                last_frame = Some((frame, pts_secs));
                return Ok(false);
            }

            let matches = match_cells_before_frame(
                &run.cells,
                cursor,
                last_frame.as_ref().map(|(_, pts_secs)| *pts_secs),
                pts_secs,
                &indexed_presentation_targets.borrow(),
            );
            let preceding_cells: Vec<_> = matches
                .preceding_indices
                .iter()
                .filter_map(|index| run.cells.get(*index).cloned())
                .collect();
            if let Some((previous, _)) = last_frame.as_ref() {
                publish_frame_for(previous, &preceding_cells)?;
            }
            let following_cells: Vec<_> = matches
                .following_indices
                .iter()
                .filter_map(|index| run.cells.get(*index).cloned())
                .collect();
            publish_frame_for(&frame, &following_cells)?;
            for index in matches.failed_indices {
                if let Some(cell) = run.cells.get(index) {
                    cell_failures.push((
                        cell.clone(),
                        StripThumbnailFailure::NoFrame(NoFrameReason::new(
                            false,
                            cell_presentation_target_secs(
                                cell,
                                &indexed_presentation_targets.borrow(),
                            ),
                            last_frame.as_ref().map(|(_, pts_secs)| *pts_secs),
                            cell.frame_match_tolerance,
                        )),
                    ));
                }
            }
            let cursor_before_matches = cursor;
            cursor = matches.next_cursor;

            let exact_start = cursor;
            while let Some(cell) = run.cells.get(cursor) {
                let target_secs =
                    cell_presentation_target_secs(cell, &indexed_presentation_targets.borrow());
                if (target_secs - pts_secs).abs() > FRAME_PTS_MATCH_EPSILON_SECS {
                    break;
                }
                cursor += 1;
            }
            publish_frame_for(&frame, &run.cells[exact_start..cursor])?;
            if cursor > cursor_before_matches {
                reset_cell_budget(cursor);
            }
            last_frame = Some((frame, pts_secs));
            Ok(cursor >= run.cells.len())
        };

        let mut stop = RunStop::Complete;
        let mut run_completed = false;
        'packets: while let Some(item) = packet_reader.next(input) {
            if let Some(cell) = timed_out_active_cell(
                run,
                active_cell_index.get(),
                cell_started_at.get().elapsed(),
            ) {
                stop = RunStop::TimedOut(cell);
                break;
            }
            if cancel.load(Ordering::Acquire) {
                stop = RunStop::Cancelled;
                break;
            }
            if lock_recover(requests).supersedes(request_id) {
                stop = RunStop::Superseded;
                break;
            }
            let (stream, packet) = match item {
                Ok(value) => value,
                Err(error) => {
                    first_demux_error.get_or_insert_with(|| error.to_string());
                    break;
                }
            };
            if stream != stream_idx {
                continue;
            }
            if packet.is_key()
                && let Some(packet_dts) = packet.dts().or_else(|| packet.pts())
                && let Some(packet_pts) = packet.pts().or_else(|| packet.dts())
            {
                // Packet DTS/PTS stay raw locators in FFmpeg. Convert only when
                // comparing them with the already-published media-time strip cells.
                let packet_dts_secs =
                    timeline.raw_to_media_secs(packet_dts as f64 * tb_num / tb_den);
                let packet_pts_secs =
                    timeline.raw_to_media_secs(packet_pts as f64 * tb_num / tb_den);
                let mut targets = indexed_presentation_targets.borrow_mut();
                for cell in run.cells.iter().filter(|cell| cell.exact_keyframe) {
                    if targets.contains_key(&cell.id) {
                        continue;
                    }
                    if let Some(target_secs) = indexed_packet_presentation_target_secs(
                        cell,
                        packet_dts_secs,
                        packet_pts_secs,
                    ) {
                        targets.insert(cell.id, target_secs);
                    }
                }
            }
            if let Err(error) = decoder.decoder_mut().send_packet(&packet) {
                if hw_active {
                    stop = RunStop::Failed(StripThumbnailFailure::DecodeFailed(format!(
                        "HW send_packet failed: {error}"
                    )));
                    break;
                }
                first_decode_error.get_or_insert_with(|| error.to_string());
                continue;
            }
            loop {
                if let Some(cell) = timed_out_active_cell(
                    run,
                    active_cell_index.get(),
                    cell_started_at.get().elapsed(),
                ) {
                    stop = RunStop::TimedOut(cell);
                    break 'packets;
                }
                let mut frame = Video::empty();
                if decoder.decoder_mut().receive_frame(&mut frame).is_err() {
                    break;
                }
                match accept_frame(frame) {
                    Ok(true) => {
                        run_completed = true;
                        break 'packets;
                    }
                    Ok(false) => {}
                    Err(failure) => {
                        stop = RunStop::Failed(failure);
                        break 'packets;
                    }
                }
            }
        }

        if matches!(stop, RunStop::Complete) && !run_completed {
            if let Some(cell) = timed_out_active_cell(
                run,
                active_cell_index.get(),
                cell_started_at.get().elapsed(),
            ) {
                stop = RunStop::TimedOut(cell);
            } else if let Err(error) = decoder.decoder_mut().send_eof() {
                first_decode_error.get_or_insert_with(|| error.to_string());
            } else {
                loop {
                    if let Some(cell) = timed_out_active_cell(
                        run,
                        active_cell_index.get(),
                        cell_started_at.get().elapsed(),
                    ) {
                        stop = RunStop::TimedOut(cell);
                        break;
                    }
                    let mut frame = Video::empty();
                    if decoder.decoder_mut().receive_frame(&mut frame).is_err() {
                        break;
                    }
                    match accept_frame(frame) {
                        Ok(true) => break,
                        Ok(false) => {}
                        Err(failure) => {
                            stop = RunStop::Failed(failure);
                            break;
                        }
                    }
                }
            }
        }

        drop(accept_frame);
        if matches!(stop, RunStop::Complete) && cursor < run.cells.len() {
            // 読み取り / 復号エラーで途切れたのではなく、本当に stream の終端に達したか。
            let stream_truly_ended = first_demux_error.is_none() && first_decode_error.is_none();
            if let Some((frame, pts_secs)) = last_frame.as_ref() {
                let mut ready_cells = Vec::new();
                while let Some(cell) = run.cells.get(cursor) {
                    let target_secs =
                        cell_presentation_target_secs(cell, &indexed_presentation_targets.borrow());
                    if accepts_final_frame_at_end_of_stream(
                        target_secs,
                        *pts_secs,
                        cell.frame_match_tolerance,
                        stream_truly_ended,
                    ) {
                        ready_cells.push(cell.clone());
                    } else {
                        cell_failures.push((
                            cell.clone(),
                            StripThumbnailFailure::NoFrame(NoFrameReason::new(
                                true,
                                target_secs,
                                Some(*pts_secs),
                                cell.frame_match_tolerance,
                            )),
                        ));
                    }
                    cursor += 1;
                }
                if let Err(failure) = publish_frame_for(frame, &ready_cells) {
                    stop = RunStop::Failed(failure);
                }
            }
        }

        if matches!(stop, RunStop::Complete) && cursor < run.cells.len() {
            stop = if let Some(error) = first_demux_error {
                RunStop::Failed(StripThumbnailFailure::DemuxFailed(error))
            } else if let Some(error) = first_decode_error {
                RunStop::Failed(StripThumbnailFailure::DecodeFailed(error))
            } else {
                RunStop::Failed(StripThumbnailFailure::NoFrame(
                    run.cells
                        .get(cursor)
                        .map(|cell| {
                            NoFrameReason::new(
                                true,
                                cell_presentation_target_secs(
                                    cell,
                                    &indexed_presentation_targets.borrow(),
                                ),
                                last_frame.as_ref().map(|(_, pts_secs)| *pts_secs),
                                cell.frame_match_tolerance,
                            )
                        })
                        .unwrap_or_else(NoFrameReason::unknown),
                ))
            };
        }

        drop(publish_frame_for);
        packet_reader.clear();
        RunDecodeResult {
            stop,
            metrics: RunDecodeMetrics {
                seek: seek_elapsed,
                transform: transform_elapsed,
                total: run_t0.elapsed(),
                decoded_frames,
                published_cells,
            },
            cell_failures,
        }
    }
}

fn secs_to_av_time_base(secs: f64) -> Option<i64> {
    if !secs.is_finite() {
        return None;
    }
    let value = secs * ffmpeg::ffi::AV_TIME_BASE as f64;
    (value.is_finite() && value >= i64::MIN as f64 && value <= i64::MAX as f64)
        .then(|| value.round() as i64)
}

#[derive(Default)]
struct RunDecodeMetrics {
    seek: Duration,
    transform: Duration,
    total: Duration,
    decoded_frames: usize,
    published_cells: usize,
}

struct RunDecodeResult {
    stop: RunStop,
    metrics: RunDecodeMetrics,
    cell_failures: Vec<(PlannedStripCell, StripThumbnailFailure)>,
}

impl RunDecodeResult {
    fn complete() -> Self {
        Self {
            stop: RunStop::Complete,
            metrics: RunDecodeMetrics::default(),
            cell_failures: Vec::new(),
        }
    }

    fn failed(failure: StripThumbnailFailure) -> Self {
        Self {
            stop: RunStop::Failed(failure),
            metrics: RunDecodeMetrics::default(),
            cell_failures: Vec::new(),
        }
    }

    fn full_frame_retry_reason(&self) -> Option<StripThumbnailFailure> {
        self.cell_failures
            .iter()
            .find_map(|(_, failure)| {
                matches!(failure, StripThumbnailFailure::NoFrame(_)).then(|| failure.clone())
            })
            .or_else(|| match &self.stop {
                RunStop::Failed(failure)
                    if matches!(
                        failure,
                        StripThumbnailFailure::DecodeFailed(_)
                            | StripThumbnailFailure::ConvertFailed(_)
                            | StripThumbnailFailure::NoFrame(_)
                    ) =>
                {
                    Some(failure.clone())
                }
                _ => None,
            })
    }
}

#[derive(Debug)]
enum RunStop {
    Complete,
    Superseded,
    Cancelled,
    TimedOut(PlannedStripCell),
    Failed(StripThumbnailFailure),
}

struct DecodedImage {
    width: u32,
    height: u32,
    rgba: Arc<Vec<u8>>,
}

struct DecodedCell {
    cell: PlannedStripCell,
    thumbnail: StripThumbnail,
}

fn convert_keyframe(
    frame: &ffmpeg::util::frame::video::Video,
    geometry: DecoderGeometry,
    scaler: &mut Option<ffmpeg::software::scaling::Context>,
    scaler_src_fmt: &mut Option<ffmpeg::format::Pixel>,
) -> Result<DecodedImage, String> {
    use ffmpeg::format::Pixel;
    use ffmpeg::software::scaling::{Context as ScaleContext, Flags as ScaleFlags};
    use ffmpeg::util::frame::video::Video;

    let mut sw_holder: Option<Video> = None;
    let frame_for_scaler =
        crate::video::swscale_helpers::prepare_frame_for_swscale(frame, &mut sw_holder)
            .map_err(|error| error.to_string())?;
    let current_format = frame_for_scaler.format();
    if scaler.is_none() || *scaler_src_fmt != Some(current_format) {
        *scaler = Some(
            ScaleContext::get(
                current_format,
                geometry.src_w,
                geometry.src_h,
                Pixel::RGBA,
                geometry.scaled_w,
                geometry.scaled_h,
                ScaleFlags::BILINEAR,
            )
            .map_err(|error| format!("sws_scale init failed: {error}"))?,
        );
        *scaler_src_fmt = Some(current_format);
    }
    let scaler = scaler
        .as_mut()
        .ok_or_else(|| "scaler was not initialized".to_string())?;
    let mut rgba = Video::empty();
    scaler
        .run(frame_for_scaler, &mut rgba)
        .map_err(|error| format!("sws_scale failed: {error}"))?;

    let row_bytes = (geometry.scaled_w as usize)
        .checked_mul(4)
        .ok_or_else(|| "RGBA row size overflow".to_string())?;
    let height = geometry.scaled_h as usize;
    let output_len = row_bytes
        .checked_mul(height)
        .ok_or_else(|| "RGBA output size overflow".to_string())?;
    let stride = rgba.stride(0);
    if stride < row_bytes {
        return Err(format!(
            "RGBA stride {stride} is smaller than row size {row_bytes}"
        ));
    }
    let plane = rgba.data(0);
    let mut packed = Vec::with_capacity(output_len);
    for row in 0..height {
        let start = row
            .checked_mul(stride)
            .ok_or_else(|| "RGBA plane offset overflow".to_string())?;
        let end = start
            .checked_add(row_bytes)
            .ok_or_else(|| "RGBA plane row overflow".to_string())?;
        let bytes = plane
            .get(start..end)
            .ok_or_else(|| "RGBA plane is shorter than its stride metadata".to_string())?;
        packed.extend_from_slice(bytes);
    }

    let (width, height, oriented) = crate::video::display_metadata::orient_rgba(
        geometry.scaled_w,
        geometry.scaled_h,
        &packed,
        geometry.orientation,
    )?;
    if (width, height) != (geometry.dst_w, geometry.dst_h) {
        return Err(format!(
            "oriented dimensions {width}x{height} do not match expected {}x{}",
            geometry.dst_w, geometry.dst_h
        ));
    }
    Ok(DecodedImage {
        width,
        height,
        rgba: Arc::new(oriented),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mpeg_strip_axis_does_not_treat_timestamp_search_entries_as_keyframes() {
        use crate::video::screenshot::timeline_test_support::fixture;
        for name in ["large-origin.ts", "wrap-origin.ts"] {
            let resolved = resolve_strip_axis(&fixture(name), 12.0, 0.5, 0.5).unwrap();
            let ResolvedStripAxisOutcome::Ready(resolved) = resolved else {
                panic!("{name}: TS must have a usable time-grid axis");
            };
            assert!(matches!(resolved.axis, StripAxis::TimeGrid { .. }));
            assert_eq!(
                resolved.diagnostics.reason,
                StripAxisResolutionReason::DemuxerIndexIsNotKeyframes,
            );
            assert_eq!(resolved.diagnostics.keyframe_count, 0);
            assert_eq!(resolved.diagnostics.index_timestamps_monotonic, None);
            assert!(resolved.axis.cell_count() > 0);
        }
    }

    #[test]
    fn mpeg_strip_real_time_grid_cells_keep_half_interval_spacing() {
        ffmpeg_the_third::init().unwrap();
        for name in [
            "h264-small.ts",
            "mpeg2-large.ts",
            "hevc-open.ts",
            "mpeg2-missing-pts.mpg",
            "mid-gop.ts",
            "mid-gop.mpg",
            "long-gop.ts",
            "pts-delayed.ts",
            "short-key-gap.ts",
        ] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("testdata/mpeg-keyframe-seek")
                .join(name);
            let input = ffmpeg_the_third::format::input(&path).unwrap();
            let duration = input.duration() as f64 / 1_000_000.0;
            assert!(duration > 0.0);
            for interval in [0.5, 1.0, 2.0, 5.0, 15.0] {
                let ResolvedStripAxisOutcome::Ready(resolved) =
                    resolve_strip_axis(&path, duration, interval, interval).unwrap()
                else {
                    panic!("{name}: MPEG strip axis must remain available");
                };
                let StripAxis::TimeGrid { interval_secs, .. } = &resolved.axis else {
                    panic!("{name}: expected time grid");
                };
                let times: Vec<_> = (0..resolved.axis.cell_count())
                    .map(|i| resolved.axis.cell(i).unwrap())
                    .collect();
                assert!(!times.is_empty());
                for pair in times.windows(2) {
                    assert!(
                        pair[1] - pair[0] >= interval_secs * 0.5,
                        "{name} interval={interval_secs} pair={pair:?}"
                    );
                }
                assert_eq!(resolved.axis.cell(times.len()), None);
                if duration >= *interval_secs {
                    assert!(
                        duration - times.last().unwrap() >= *interval_secs,
                        "{name} interval={interval_secs} times={times:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn time_grid_tail_omission_keeps_window_ids_and_cache_times_consistent() {
        for (duration, interval, expected_times) in [
            (60.02, 15.0, vec![0.0, 15.0, 30.0, 45.0]),
            (172.2, 5.0, (0..34).map(|i| i as f64 * 5.0).collect()),
        ] {
            let axis = StripAxis::TimeGrid {
                interval_secs: interval,
                fallback_interval_secs: interval,
                duration_secs: duration,
            };
            let count = expected_times.len();
            let work = plan_strip_window_work(
                &axis,
                StripWindowSpec::new(count as f64 * 0.5, count + 4, StripLookahead::default()),
                &BTreeSet::new(),
            );
            assert!(work.invalid_cells.is_empty());
            let visible = work.visible_range.unwrap();
            assert_eq!(visible.start(), 0);
            assert_eq!(visible.end(), count - 1);
            let mut cells = work.cache_lookup;
            cells.sort_by_key(|cell| cell.index);
            assert_eq!(cells.len(), count);
            let mut expected_ids = BTreeSet::new();
            for (index, (cell, expected_time)) in cells.iter().zip(expected_times).enumerate() {
                assert_eq!(cell.index, index);
                assert_eq!(cell.target_secs, expected_time);
                assert_eq!(cell.timestamp_ms, (expected_time * 1000.0).round() as i64);
                let expected_id = StripCellId::from_secs(expected_time).unwrap();
                assert_eq!(cell.id, expected_id);
                expected_ids.insert(expected_id);
            }
            assert_eq!(
                work.visible_ids.into_iter().collect::<BTreeSet<_>>(),
                expected_ids
            );
            assert_eq!(work.requested_ids, expected_ids);
        }
    }

    fn timeline_test_cell(target_secs: f64, exact_keyframe: bool) -> PlannedStripCell {
        PlannedStripCell {
            index: 0,
            id: StripCellId::from_secs(target_secs).unwrap(),
            target_secs,
            timestamp_ms: (target_secs * 1000.0).round() as i64,
            visible: true,
            exact_keyframe,
            frame_match_tolerance: FrameMatchTolerance::symmetric(1.0),
        }
    }

    #[test]
    fn mpeg_strip_real_cells_preserve_keyframe_only_and_end_frame_adoption() {
        use crate::video::keyframe_seek_test_support::{Fixture, WORKER_FIXTURES, assert_frame_id};
        let requests = Mutex::new(LatestWindowRequest::default());
        let cancel = AtomicBool::new(false);
        for name in WORKER_FIXTURES {
            let fixture = Fixture::load(name);
            let last = fixture.frames.last().unwrap();
            let last_key = fixture.frames.iter().rev().find(|f| f.key_frame).unwrap();
            for (mode, target, expected) in [
                // At EOF the full-frame path must drain the delayed last frame.
                (StripDecodeMode::FullFrames, last.media_secs + 0.010, last),
                // A narrow tolerance excludes earlier keys while retaining the
                // existing keyframe-only decoder and its exact-key adoption.
                (
                    StripDecodeMode::KeyframesOnly,
                    last_key.media_secs,
                    last_key,
                ),
            ] {
                let mut decoder = SeekStripDecoder::open(&fixture.path, false, mode).unwrap();
                let mut cell = timeline_test_cell(target, false);
                cell.frame_match_tolerance = FrameMatchTolerance::symmetric(0.020);
                let run = StripDecodeRun { cells: vec![cell] };
                let mut published = Vec::new();
                let result = decoder.decode_run(&run, 1, &requests, &cancel, &mut |image| {
                    published.push(image);
                });
                assert!(
                    matches!(result.stop, RunStop::Complete),
                    "{name} {mode:?}: {:?}",
                    result.stop,
                );
                assert_eq!(published.len(), 1, "{name} {mode:?}");
                let image = &published[0].thumbnail;
                assert_frame_id(
                    &image.rgba,
                    image.width,
                    image.height,
                    expected.frame_id,
                    &format!("{name} {mode:?} target={target}"),
                );
            }
            if name.ends_with(".ts") || name.ends_with(".mpg") {
                let duration = last.media_secs + 1.0;
                let resolved = resolve_strip_axis(&fixture.path, duration, 0.5, 0.5).unwrap();
                let ResolvedStripAxisOutcome::Ready(resolved) = resolved else {
                    panic!("{name}: MPEG strip axis must remain available");
                };
                assert!(matches!(resolved.axis, StripAxis::TimeGrid { .. }));
                assert_eq!(
                    resolved.diagnostics.reason,
                    StripAxisResolutionReason::DemuxerIndexIsNotKeyframes,
                );
            }
        }
    }

    #[test]
    fn mpeg_strip_cancelled_or_superseded_seek_does_not_publish_and_next_request_can_seek() {
        use crate::video::screenshot::timeline_test_support::fixture;
        let mut decoder = SeekStripDecoder::open(
            &fixture("large-origin.ts"),
            false,
            StripDecodeMode::FullFrames,
        )
        .unwrap();
        let requests = Mutex::new(LatestWindowRequest::default());
        let cancel = AtomicBool::new(true);
        let run = StripDecodeRun {
            cells: vec![timeline_test_cell(4.5, false)],
        };
        let mut published = Vec::new();
        let result = decoder.decode_run(&run, 1, &requests, &cancel, &mut |image| {
            published.push(image);
        });
        assert!(matches!(result.stop, RunStop::Cancelled));
        assert!(published.is_empty());
        cancel.store(false, Ordering::Release);
        let result = decoder.decode_run(&run, 2, &requests, &cancel, &mut |image| {
            published.push(image);
        });
        assert!(matches!(result.stop, RunStop::Complete));
        assert_eq!(published.len(), 1);

        let axis = Arc::new(StripAxis::TimeGrid {
            interval_secs: 0.5,
            fallback_interval_secs: 0.5,
            duration_secs: 12.0,
        });
        lock_recover(&requests).replace(WindowRequest {
            id: 4,
            axis,
            spec: StripWindowSpec::new(9.0, 1, StripLookahead::default()),
            trigger: StripThumbnailRequestTrigger::StripRedisplayed,
            requested_at: Instant::now(),
        });
        let result = decoder.decode_run(&run, 3, &requests, &cancel, &mut |image| {
            published.push(image);
        });
        assert!(matches!(result.stop, RunStop::Superseded));
        assert_eq!(published.len(), 1);
        lock_recover(&requests).take();
        let result = decoder.decode_run(&run, 4, &requests, &cancel, &mut |image| {
            published.push(image);
        });
        assert!(matches!(result.stop, RunStop::Complete));
        assert_eq!(published.len(), 2);
    }

    #[test]
    fn timeline_origin_strip_decoders_return_requested_colour() {
        use crate::video::screenshot::timeline_test_support::{
            VIDEO_FIXTURES, assert_colour, fixture,
        };
        let requests = Mutex::new(LatestWindowRequest::default());
        let cancel = AtomicBool::new(false);
        for &(name, content_start) in VIDEO_FIXTURES {
            for mode in [StripDecodeMode::FullFrames, StripDecodeMode::KeyframesOnly] {
                let mut decoder = SeekStripDecoder::open(&fixture(name), false, mode).unwrap();
                for second in [0, 4, 11] {
                    let target = content_start + second as f64 + 0.5;
                    let run = StripDecodeRun {
                        cells: vec![timeline_test_cell(target, false)],
                    };
                    let mut published = Vec::new();
                    let result = decoder.decode_run(&run, 1, &requests, &cancel, &mut |image| {
                        published.push(image)
                    });
                    assert!(
                        matches!(result.stop, RunStop::Complete),
                        "{name} {mode:?}: {:?}",
                        result.stop
                    );
                    assert_eq!(published.len(), 1, "{name} {mode:?} target={target}");
                    let image = &published[0].thumbnail;
                    assert_colour(&image.rgba, image.width, image.height, second);
                }
            }
        }
    }

    #[test]
    fn timeline_origin_indexed_strip_maps_packet_dts_to_presentation_colour() {
        use crate::video::screenshot::timeline_test_support::{
            VIDEO_FIXTURES, assert_colour, fixture,
        };
        let requests = Mutex::new(LatestWindowRequest::default());
        let cancel = AtomicBool::new(false);
        for &(name, content_start) in VIDEO_FIXTURES {
            let path = fixture(name);
            let mut input = ffmpeg::format::input(&path).unwrap();
            let timeline = crate::video::media_timeline::MediaTimeline::from_input(&input);
            let (stream_idx, seconds_per_tick) = {
                let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
                (
                    stream.index(),
                    f64::from(stream.time_base().numerator())
                        / f64::from(stream.time_base().denominator()),
                )
            };
            let target = input
                .packets()
                .find_map(|item| {
                    let (stream, packet) = item.unwrap();
                    if stream.index() != stream_idx || !packet.is_key() {
                        return None;
                    }
                    let presentation =
                        timeline.raw_to_media_secs(packet.pts()? as f64 * seconds_per_tick);
                    (presentation >= content_start + 4.0 && presentation < content_start + 4.25)
                        .then(|| {
                            timeline.raw_to_media_secs(
                                packet.dts().or(packet.pts()).unwrap() as f64 * seconds_per_tick,
                            )
                        })
                })
                .unwrap_or_else(|| panic!("{name}: missing scene-four key packet"));
            let run = StripDecodeRun {
                cells: vec![timeline_test_cell(target, true)],
            };
            let mut decoder =
                SeekStripDecoder::open(&path, false, StripDecodeMode::KeyframesOnly).unwrap();
            let mut published = Vec::new();
            let result = decoder.decode_run(&run, 1, &requests, &cancel, &mut |image| {
                published.push(image)
            });
            assert!(
                matches!(result.stop, RunStop::Complete),
                "{name}: {:?}",
                result.stop
            );
            assert_eq!(published.len(), 1, "{name}: target DTS={target}");
            let image = &published[0].thumbnail;
            assert_colour(&image.rgba, image.width, image.height, 4);
        }
    }

    #[test]
    fn timeline_origin_rounded_first_indexed_strip_cell_returns_first_colour() {
        use crate::video::screenshot::timeline_test_support::{assert_colour, fixture};

        ffmpeg::init().unwrap();
        let path = fixture("rounded-origin-video-only.ts");
        let mut input = ffmpeg::format::input(&path).unwrap();
        let timeline = crate::video::media_timeline::MediaTimeline::from_input(&input);
        assert_eq!(timeline.origin_secs(), 36001.666667);
        assert_eq!(input.streams().count(), 1, "fixture must have no audio");
        let (stream_index, time_base) = {
            let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
            (stream.index(), stream.time_base())
        };
        let duration_secs = input.duration() as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE);
        let seconds_per_tick =
            f64::from(time_base.numerator()) / f64::from(time_base.denominator());
        let mut key_packets = Vec::new();
        // TS packet reads do not populate a complete demux index. Retain actual
        // key packet locators, then seed only this test's Input to exercise the
        // indexed worker path independently of cold-index coverage fallback.
        for item in input.packets() {
            let (stream, packet) = item.unwrap();
            if stream.index() == stream_index && packet.is_key() {
                key_packets.push((
                    packet.dts().unwrap(),
                    packet.pts().unwrap(),
                    packet.position(),
                    packet.size(),
                ));
            }
        }
        assert_eq!(key_packets.len(), 144);
        let first_raw_secs = key_packets[0].1 as f64 * seconds_per_tick;
        let rounding_deficit = first_raw_secs - timeline.origin_secs();
        assert!(rounding_deficit > -0.000001 && rounding_deficit < 0.0);
        for (raw_dts, raw_pts, position, size) in key_packets {
            assert_eq!(raw_dts, raw_pts, "all-intra fixture must have PTS=DTS");
            assert!(position >= 0);
            // SAFETY: the open Input exclusively owns this valid stream index.
            // Every entry uses a demuxed key packet's original raw locator.
            let result = unsafe {
                let stream = *(*input.as_mut_ptr()).streams.add(stream_index);
                ffmpeg::ffi::av_add_index_entry(
                    stream,
                    position as i64,
                    raw_dts,
                    i32::try_from(size).unwrap(),
                    0,
                    ffmpeg::ffi::AVINDEX_KEYFRAME,
                )
            };
            assert!(result >= 0);
        }
        let index = enumerate_index_keyframes(&mut input, stream_index, time_base).unwrap();
        assert_eq!(index.keyframes.len(), 144);
        let adopted = thin_keyframes(&index.keyframes, 1.0);
        let axis = Arc::new(StripAxis::KeyframeIndex {
            keyframes: index.keyframes,
            adopted,
            duration_secs,
        });
        let first_cell_secs = axis.cell(0).unwrap();
        let worker = SeekStripThumbnailWorker::spawn(path, false, None, duration_secs, 1.0, 1.0);
        worker
            .request(
                axis,
                0.0,
                1,
                StripLookahead::default(),
                StripThumbnailRequestTrigger::StripRedisplayed,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            let snapshot = worker.snapshot();
            match snapshot.outcome_for_secs(first_cell_secs) {
                Some(StripThumbnailOutcome::Ready(image)) => {
                    assert_colour(&image.rgba, image.width, image.height, 0);
                    assert_eq!(first_cell_secs, 0.0);
                    break;
                }
                Some(StripThumbnailOutcome::Failed(failure)) => {
                    panic!("rounded first indexed cell failed: {failure:?}");
                }
                None => {}
            }
            assert!(
                Instant::now() < deadline,
                "first indexed cell timed out: {snapshot:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn cell_of(secs: f64, bytes: usize) -> (StripCellId, StripThumbnailOutcome) {
        let id = StripCellId::from_secs(secs).expect("finite seconds");
        (
            id,
            StripThumbnailOutcome::Ready(StripThumbnail {
                target_secs: secs,
                width: 1,
                height: 1,
                rgba: Arc::new(vec![0u8; bytes]),
            }),
        )
    }

    fn cells_over(
        range: std::ops::Range<i64>,
        bytes: usize,
    ) -> BTreeMap<StripCellId, StripThumbnailOutcome> {
        range.map(|i| cell_of(i as f64, bytes)).collect()
    }

    fn pinned_over(range: std::ops::Range<i64>) -> BTreeSet<StripCellId> {
        range
            .map(|i| StripCellId::from_secs(i as f64).expect("finite seconds"))
            .collect()
    }

    #[test]
    fn nothing_is_dropped_while_the_decoded_cells_fit_the_budget() {
        let cells = cells_over(0..10, 1_000);
        let pinned = pinned_over(0..3);
        assert!(plan_strip_cell_eviction(&cells, &pinned, 1_000_000).is_empty());
    }

    /// 予算を超えたら、今の窓から遠いセルから落とす。窓の中と、その近くは残す。
    #[test]
    fn eviction_takes_the_cells_furthest_from_the_window_first() {
        // 0..20 秒の 21 セル、1 セル 1000 バイト + 器代。窓は 10..12 秒。
        let cells = cells_over(0..21, 1_000);
        let pinned = pinned_over(10..13);
        let dropped = plan_strip_cell_eviction(&cells, &pinned, 10 * 1_128);
        let dropped_secs = dropped
            .iter()
            .map(|id| id.target_secs() as i64)
            .collect::<BTreeSet<_>>();

        assert!(
            !dropped_secs.is_empty(),
            "予算を超えているのに 1 つも落としていない"
        );
        for pinned_id in &pinned {
            assert!(
                !dropped.contains(pinned_id),
                "窓の中のセル {} 秒を落とした",
                pinned_id.target_secs()
            );
        }
        // 遠い端 (0 秒 / 20 秒) が落ち、窓のすぐ隣 (9 秒 / 13 秒) は残る。
        assert!(dropped_secs.contains(&0), "一番遠い 0 秒が残っている");
        assert!(dropped_secs.contains(&20), "一番遠い 20 秒が残っている");
        assert!(!dropped_secs.contains(&9), "窓の隣の 9 秒まで落とした");
        assert!(!dropped_secs.contains(&13), "窓の隣の 13 秒まで落とした");
    }

    /// 予算より窓が大きいときは、予算を超えたままでも窓は落とさない。
    /// ここで落とすと、今見ている画がその場で消える。
    #[test]
    fn the_current_window_is_never_evicted_even_when_it_alone_exceeds_the_budget() {
        let cells = cells_over(0..20, 1_000);
        let pinned = pinned_over(0..20);
        assert!(plan_strip_cell_eviction(&cells, &pinned, 1_000).is_empty());
    }

    /// 窓を何千回動かしても、保持量は予算のまわりで一定に留まる。
    ///
    /// 欠陥は「決着したセルを足すだけで、worker が生きている間 1 つも落とさない」ことで、
    /// 0.1 秒間隔の長尺を行き来しただけで数 GiB に届く。件数ではなくバイト数で見る
    /// (2026-08-29 レビュー R-20)。
    #[test]
    fn the_working_set_stays_bounded_after_thousands_of_windows() {
        const CELL_BYTES: usize = 400 * 1024;
        const BUDGET: usize = 8 * 1024 * 1024;
        const WINDOW: i64 = 12;

        let mut cells: BTreeMap<StripCellId, StripThumbnailOutcome> = BTreeMap::new();
        let mut peak = 0usize;
        for step in 0..3_000i64 {
            let pinned = pinned_over(step..step + WINDOW);
            for id in &pinned {
                cells
                    .entry(*id)
                    .or_insert_with(|| cell_of(id.target_secs(), CELL_BYTES).1);
            }
            for id in plan_strip_cell_eviction(&cells, &pinned, BUDGET) {
                cells.remove(&id);
            }
            let held: usize = cells.values().map(retained_cell_bytes).sum();
            peak = peak.max(held);
        }

        assert!(
            peak <= BUDGET + WINDOW as usize * (CELL_BYTES + 128),
            "3000 窓のあと保持量が予算を超えて伸びた: {peak} バイト"
        );
        assert!(
            cells.len() > WINDOW as usize,
            "予算内なのに窓のぶんしか残っていない (毎回捨てて読み直す往復になる): {}",
            cells.len()
        );
    }

    /// 実機報告 2026-08-26: 画像間隔を 15 秒にしても 1 秒間隔のセルが並ぶ動画があった。
    /// 索引が不完全で格子軸へ落ちると、間隔が尺だけから決まり設定を見ていなかった。
    /// 数値は報告された mp4 のもの (172.7 秒 → `pick_interval` が 1.0 を返す)。
    #[test]
    fn the_time_grid_never_ignores_the_chosen_interval() {
        let from_duration = crate::ui_video_tile::pick_interval(172.733, 240);
        assert_eq!(from_duration, 1.0, "前提: 尺だけなら 1 秒になる");
        assert_eq!(
            crate::video::seek_strip::time_grid_interval_secs(from_duration, 15.0),
            15.0,
            "利用者が 15 秒を選んでいるなら 15 秒"
        );
        // 上限保護のための下限は残す: 設定がそれより細かくても、尺由来の値まで戻す。
        assert_eq!(
            crate::video::seek_strip::time_grid_interval_secs(30.0, 0.5),
            30.0
        );
        // 未設定 / 不正値は尺由来の値をそのまま使う。
        assert_eq!(
            crate::video::seek_strip::time_grid_interval_secs(2.0, 0.0),
            2.0
        );
        assert_eq!(
            crate::video::seek_strip::time_grid_interval_secs(2.0, f64::NAN),
            2.0
        );
    }

    /// 実素材の数値そのもの (06jademarx04rocker.wmv): duration は 118.019 と申告されるが、
    /// 実際に復号できる最後のフレームは 116.866。格子はその差ぶんだけフレームの無い区間へ
    /// セルを置き、最終セル 118.000 は許容 1 格子をわずかに超えて外れていた。
    #[test]
    fn the_final_frame_fills_a_cell_the_declared_duration_invented() {
        let tolerance = FrameMatchTolerance::symmetric(1.0);
        let target_secs = 118.0;
        let last_frame_secs = 116.866;

        assert!(
            !is_preceding_frame_within_tolerance(target_secs, last_frame_secs, tolerance),
            "前提: 通常の許容幅では届かない"
        );
        assert!(
            accepts_final_frame_at_end_of_stream(target_secs, last_frame_secs, tolerance, true),
            "stream が終わっているなら、そのセルは動画の終わりなので最後のフレームを出す"
        );
        assert!(
            !accepts_final_frame_at_end_of_stream(target_secs, last_frame_secs, tolerance, false),
            "読み取り / 復号が途中で切れた場合は充てない"
        );
    }

    #[test]
    fn the_final_frame_never_stands_in_for_a_cell_before_it() {
        let tolerance = FrameMatchTolerance::symmetric(1.0);
        // 目的時刻より後ろのフレームは通常経路が拾う。ここで拾うと別の場面を持ってくる。
        assert!(
            !accepts_final_frame_at_end_of_stream(100.0, 104.0, tolerance, true),
            "終端でも前方向へは伸ばさない"
        );
        assert!(
            accepts_final_frame_at_end_of_stream(100.0, 99.5, tolerance, true),
            "許容内はもとより通る"
        );
    }

    fn axis_with_interval(count: usize, interval_secs: f64) -> StripAxis {
        StripAxis::KeyframeIndex {
            keyframes: (0..count)
                .map(|index| index as f64 * interval_secs)
                .collect(),
            adopted: (0..count).collect(),
            duration_secs: count.saturating_sub(1) as f64 * interval_secs,
        }
    }

    fn axis(count: usize) -> StripAxis {
        axis_with_interval(count, 1.0)
    }

    fn plan(
        axis: &StripAxis,
        spec: StripWindowSpec,
        settled: &BTreeSet<StripCellId>,
    ) -> StripWindowWork {
        plan_strip_window_work(axis, spec, settled)
    }

    fn id(secs: f64) -> StripCellId {
        StripCellId::from_secs(secs).expect("test timestamp must be valid")
    }

    fn thumbnail(target_secs: f64) -> StripThumbnail {
        StripThumbnail {
            target_secs,
            width: 1,
            height: 1,
            rgba: Arc::new(vec![0, 0, 0, 255]),
        }
    }

    #[test]
    fn cell_display_state_distinguishes_pending_ready_and_failed() {
        assert!(matches!(
            decide_strip_thumbnail_cell_state(None, None, None),
            StripThumbnailCellState::Pending
        ));

        let ready = StripThumbnailOutcome::Ready(thumbnail(3.0));
        assert!(matches!(
            decide_strip_thumbnail_cell_state(Some(&ready), None, None),
            StripThumbnailCellState::Ready(thumbnail) if thumbnail.target_secs == 3.0
        ));

        let failed =
            StripThumbnailOutcome::Failed(StripThumbnailFailure::NoFrame(NoFrameReason::unknown()));
        assert!(matches!(
            decide_strip_thumbnail_cell_state(Some(&failed), None, None),
            StripThumbnailCellState::Failed(StripThumbnailFailure::NoFrame(_))
        ));
        assert!(matches!(
            decide_strip_thumbnail_cell_state(
                None,
                None,
                Some(&StripThumbnailFailure::InvalidCellTime)
            ),
            StripThumbnailCellState::Failed(StripThumbnailFailure::InvalidCellTime)
        ));
    }

    #[test]
    fn cell_timeout_is_recoverable_at_the_bound_and_has_distinct_ui_states() {
        assert!(!cell_decode_budget_exhausted(
            Duration::from_secs(STRIP_THUMB_CELL_TIMEOUT_SECS) - Duration::from_nanos(1)
        ));
        assert!(cell_decode_budget_exhausted(Duration::from_secs(
            STRIP_THUMB_CELL_TIMEOUT_SECS
        )));

        let retrying = StripThumbnailRetryState::Running {
            trigger: StripThumbnailRetryTrigger::WindowPassCompleted,
            timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
        };
        assert!(matches!(
            decide_strip_thumbnail_cell_state(None, Some(&retrying), None),
            StripThumbnailCellState::RetryPending(StripThumbnailRetryState::Running { .. })
        ));
        assert_eq!(retrying.user_label(), "もう一度生成しています");
        assert!(retrying.keeps_repainting());

        let waiting = StripThumbnailRetryState::AwaitingTrigger {
            timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
        };
        assert_eq!(waiting.user_label(), "操作すると再生成します");
        assert!(!waiting.keeps_repainting());
    }

    #[test]
    fn one_slow_cell_leaves_its_siblings_runnable_with_fresh_budgets() {
        let axis = axis(6);
        let work = plan(
            &axis,
            StripWindowSpec::new(2.0, 3, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let mut cells = work.cache_lookup.clone();
        cells.sort_by_key(|cell| cell.index);
        let run = StripDecodeRun { cells };
        let slow = run.cells.first().expect("the run has a first cell").clone();

        let timeout = plan_timed_out_run(&run, &slow, 1);
        assert_eq!(
            timeout
                .remaining
                .as_ref()
                .expect("siblings continue")
                .cells
                .iter()
                .map(|cell| cell.index)
                .collect::<Vec<_>>(),
            run.cells[1..]
                .iter()
                .map(|cell| cell.index)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            timeout
                .retry
                .as_ref()
                .expect("one recovery pass is queued")
                .cells,
            vec![slow]
        );
    }

    #[test]
    fn a_transient_timeout_can_fill_on_the_bounded_recovery_pass() {
        let axis = axis(3);
        let work = plan(
            &axis,
            StripWindowSpec::new(1.0, 3, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let cell = work.cache_lookup[0].clone();
        let retry_window = StripThumbnailRetryWindow::from_requested_ids(&work.requested_ids);
        let state = Mutex::new(SharedState::new());
        let first_timeout = plan_timed_out_run(
            &StripDecodeRun {
                cells: vec![cell.clone()],
            },
            &cell,
            1,
        );
        publish_retry_state(&state, &cell, &retry_window, first_timeout.retry_state);
        assert!(lock_recover(&state).cells.get(&cell.id).is_none());

        publish_ready(&state, &cell, thumbnail(cell.target_secs));
        let snapshot = lock_recover(&state).snapshot();
        assert!(matches!(
            snapshot.outcome_for_secs(cell.target_secs),
            Some(StripThumbnailOutcome::Ready(_))
        ));
        assert_eq!(snapshot.retry_state_for_secs(cell.target_secs), None);
    }

    #[test]
    fn persistent_timeout_stops_after_two_runs_for_the_same_window() {
        let axis = axis(3);
        let work = plan(
            &axis,
            StripWindowSpec::new(1.0, 3, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let cell = work.cache_lookup[0].clone();
        let run = StripDecodeRun {
            cells: vec![cell.clone()],
        };

        let first = plan_timed_out_run(&run, &cell, 1);
        assert!(first.retry.is_some());
        let second = plan_timed_out_run(&run, &cell, 2);
        assert!(second.retry.is_none());
        assert!(matches!(
            second.retry_state,
            StripThumbnailRetryState::AwaitingTrigger { .. }
        ));
        // A third run is never queued by the stable-window state machine.
        assert_eq!(
            usize::from(first.retry.is_some()) + usize::from(second.retry.is_some()),
            1
        );
    }

    #[test]
    fn timeout_retry_requires_a_typed_change_but_missing_delivery_still_recovers() {
        let axis = axis(8);
        let spec = StripWindowSpec::new(3.0, 3, StripLookahead::new(1, 1));
        let retry_window = retry_window_for(&axis, spec);
        let timed_out_id = *retry_window
            .requested_ids
            .iter()
            .next()
            .expect("window has cells");
        let retry = StripThumbnailRetry {
            state: StripThumbnailRetryState::AwaitingTrigger {
                timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
            },
            window: retry_window.clone(),
        };

        assert!(!cell_needs_request(
            None,
            Some(&retry),
            &retry_window,
            StripThumbnailRequestTrigger::DeliveryRecovery,
        ));
        assert!(!cell_needs_request(
            None,
            Some(&retry),
            &retry_window,
            StripThumbnailRequestTrigger::WindowRecalculated,
        ));
        assert!(cell_needs_request(
            None,
            Some(&retry),
            &retry_window,
            StripThumbnailRequestTrigger::UserInteraction,
        ));
        assert!(cell_needs_request(
            None,
            Some(&retry),
            &retry_window,
            StripThumbnailRequestTrigger::StripRedisplayed,
        ));

        let moved_window = retry_window_for(
            &axis,
            StripWindowSpec::new(6.0, 3, StripLookahead::new(1, 1)),
        );
        assert!(cell_needs_request(
            None,
            Some(&retry),
            &moved_window,
            StripThumbnailRequestTrigger::DeliveryRecovery,
        ));
        assert!(cell_needs_request(
            None,
            None,
            &retry_window,
            StripThumbnailRequestTrigger::DeliveryRecovery,
        ));

        let ready = StripThumbnailOutcome::Ready(thumbnail(timed_out_id.target_secs()));
        assert!(!cell_needs_request(
            Some(&ready),
            Some(&retry),
            &moved_window,
            StripThumbnailRequestTrigger::UserInteraction,
        ));
    }

    #[test]
    fn interrupted_retry_becomes_quiescent_instead_of_repainting_forever() {
        let axis = axis(3);
        let work = plan(
            &axis,
            StripWindowSpec::new(1.0, 3, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let cell = work.cache_lookup[0].clone();
        let retry_window = StripThumbnailRetryWindow::from_requested_ids(&work.requested_ids);
        let state = Mutex::new(SharedState::new());
        publish_retry_state(
            &state,
            &cell,
            &retry_window,
            StripThumbnailRetryState::Scheduled {
                trigger: StripThumbnailRetryTrigger::UserInteraction,
                timeout_secs: STRIP_THUMB_CELL_TIMEOUT_SECS,
            },
        );

        quiesce_interrupted_retries(&state, &retry_window);

        let snapshot = lock_recover(&state).snapshot();
        let retry = snapshot
            .retry_state_for_secs(cell.target_secs)
            .expect("the interrupted timeout remains recoverable");
        assert!(matches!(
            retry,
            StripThumbnailRetryState::AwaitingTrigger { .. }
        ));
        assert!(!retry.keeps_repainting());
    }

    #[test]
    fn only_decoder_unavailable_after_axis_resolution_replaces_the_cell_row() {
        assert_eq!(
            decide_strip_thumbnail_display_scope(
                true,
                &StripThumbnailWorkerStatus::DecoderUnavailable("open failed".into()),
            ),
            StripThumbnailDisplayScope::StripUnavailable
        );
        assert_eq!(
            decide_strip_thumbnail_display_scope(
                false,
                &StripThumbnailWorkerStatus::DecoderUnavailable("axis failed".into()),
            ),
            StripThumbnailDisplayScope::Cells
        );
        for status in [
            StripThumbnailWorkerStatus::Running,
            StripThumbnailWorkerStatus::ThreadSpawnFailed("spawn failed".into()),
            StripThumbnailWorkerStatus::Cancelled,
        ] {
            assert_eq!(
                decide_strip_thumbnail_display_scope(true, &status),
                StripThumbnailDisplayScope::Cells
            );
        }

        for resolved_axis in [
            Arc::new(axis(3)),
            Arc::new(StripAxis::TimeGrid {
                interval_secs: 2.0,
                fallback_interval_secs: 2.0,
                duration_secs: 30.0,
            }),
        ] {
            let snapshot = StripThumbnailSnapshot {
                axis: StripAxisResolution::Ready(resolved_axis),
                #[cfg(feature = "dev-tools")]
                axis_diagnostics: None,
                cells: BTreeMap::new(),
                retry_cells: BTreeMap::new(),
                status: StripThumbnailWorkerStatus::DecoderUnavailable("open failed".into()),
                latest_request_failures: Vec::new(),
                decode_diagnostics: StripThumbnailDecodeDiagnostics::default(),
            };
            assert_eq!(
                snapshot.display_scope(),
                StripThumbnailDisplayScope::StripUnavailable
            );
        }
    }

    #[test]
    fn settled_failure_retains_its_typed_reason_in_the_outcome() {
        let axis = axis(3);
        let work = plan(
            &axis,
            StripWindowSpec::new(1.0, 3, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let cell = work
            .cache_lookup
            .iter()
            .find(|cell| cell.index == 1)
            .expect("center cell must be planned");
        let state = Mutex::new(SharedState::new());

        publish_failure(
            &state,
            cell,
            StripThumbnailFailure::NoFrame(NoFrameReason::unknown()),
        );

        let snapshot = lock_recover(&state).snapshot();
        assert!(matches!(
            snapshot.outcome_for_secs(cell.target_secs),
            Some(StripThumbnailOutcome::Failed(
                StripThumbnailFailure::NoFrame(_)
            ))
        ));
        assert_eq!(snapshot.retry_state_for_secs(cell.target_secs), None);
        assert!(matches!(
            decide_strip_thumbnail_cell_state(
                snapshot.outcome_for_secs(cell.target_secs),
                snapshot.retry_state_for_secs(cell.target_secs),
                None,
            ),
            StripThumbnailCellState::Failed(StripThumbnailFailure::NoFrame(_))
        ));
        assert_eq!(snapshot.latest_failure_for_index(cell.index), None);
    }

    #[test]
    #[ignore = "manual real-media strip-thumbnail worker diagnosis"]
    fn probe_app_thumbnail_worker_window_from_env() {
        let path = std::env::var_os("MIV_STRIP_THUMB_PROBE_PATH")
            .map(PathBuf::from)
            .expect("set MIV_STRIP_THUMB_PROBE_PATH to a real video");
        ffmpeg::init().expect("FFmpeg must initialize");
        let input = ffmpeg::format::input(&path).expect("probe video must open");
        let duration_secs = input.duration() as f64 / ffmpeg::ffi::AV_TIME_BASE as f64;
        assert!(
            duration_secs.is_finite() && duration_secs > 0.0,
            "probe video must have a positive duration"
        );
        let center_time_secs = std::env::var("MIV_STRIP_THUMB_PROBE_CENTER_SECS")
            .ok()
            .map(|value| value.parse().expect("probe center must be seconds"))
            .unwrap_or(duration_secs * 0.5);
        let center_sequence_secs = std::env::var("MIV_STRIP_THUMB_PROBE_CENTER_SEQUENCE_SECS")
            .ok()
            .map(|value| {
                value
                    .split(',')
                    .map(|part| {
                        part.trim()
                            .parse::<f64>()
                            .expect("probe center sequence must contain seconds")
                    })
                    .collect::<Vec<_>>()
            })
            .filter(|sequence| !sequence.is_empty())
            .unwrap_or_else(|| vec![center_time_secs]);
        let request_delay_ms = std::env::var("MIV_STRIP_THUMB_PROBE_REQUEST_DELAY_MS")
            .ok()
            .map(|value| value.parse().expect("request delay must be milliseconds"))
            .unwrap_or(0_u64);
        let visible_count = std::env::var("MIV_STRIP_THUMB_PROBE_VISIBLE_COUNT")
            .ok()
            .map(|value| value.parse().expect("visible count must be an integer"))
            .unwrap_or(9usize);
        let hw_decode = std::env::var("MIV_STRIP_THUMB_PROBE_HW")
            .ok()
            .map(|value| value != "0")
            .unwrap_or(true);
        let minimum_gap_secs = std::env::var("MIV_STRIP_THUMB_PROBE_MIN_GAP_SECS")
            .ok()
            .map(|value| value.parse().expect("minimum gap must be seconds"))
            .unwrap_or(crate::settings::VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS);
        let balanced_lookahead =
            StripLookahead::new(visible_count / 2, visible_count - visible_count / 2);
        let fallback_interval_secs = crate::ui_video_tile::pick_interval(duration_secs, 240);
        let worker = SeekStripThumbnailWorker::spawn(
            path.clone(),
            hw_decode,
            None,
            duration_secs,
            minimum_gap_secs,
            fallback_interval_secs,
        );

        let started = Instant::now();
        let axis = loop {
            match worker.snapshot().axis {
                StripAxisResolution::Ready(axis) => break axis,
                StripAxisResolution::Failed(error) => panic!("axis resolution failed: {error}"),
                StripAxisResolution::Unavailable(reason) => {
                    panic!("strip material unavailable: {reason:?}")
                }
                StripAxisResolution::Resolving => {}
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "axis resolution timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        let axis = if std::env::var_os("MIV_STRIP_THUMB_PROBE_FORCE_INDEX").is_some() {
            let mut indexed_input =
                ffmpeg::format::input(&path).expect("probe video index must open");
            let (stream_index, time_base) = {
                let stream = indexed_input
                    .streams()
                    .best(ffmpeg::media::Type::Video)
                    .expect("probe video must have a video stream");
                (stream.index(), stream.time_base())
            };
            let keyframes = enumerate_index_keyframes(&mut indexed_input, stream_index, time_base)
                .expect("probe video must expose an index")
                .keyframes;
            let adopted = thin_keyframes(&keyframes, minimum_gap_secs);
            let duration_secs = keyframes.last().copied().unwrap_or(0.0);
            Arc::new(StripAxis::KeyframeIndex {
                keyframes,
                adopted,
                duration_secs,
            })
        } else {
            axis
        };
        if let Some(warmup_center_secs) = std::env::var("MIV_STRIP_THUMB_PROBE_WARMUP_CENTER_SECS")
            .ok()
            .map(|value| value.parse::<f64>().expect("warmup center must be seconds"))
        {
            let warmup_center_index = axis
                .center_index_for_time(warmup_center_secs)
                .expect("probe warmup center must map onto the strip axis");
            let warmup_work = plan_strip_window_work(
                &axis,
                StripWindowSpec::new(warmup_center_index, visible_count, balanced_lookahead),
                &BTreeSet::new(),
            );
            worker
                .request(
                    Arc::clone(&axis),
                    warmup_center_index,
                    visible_count,
                    balanced_lookahead,
                    StripThumbnailRequestTrigger::StripRedisplayed,
                )
                .expect("worker warmup request must be accepted");
            loop {
                let snapshot = worker.snapshot();
                if warmup_work
                    .cache_lookup
                    .iter()
                    .all(|cell| snapshot.cells.contains_key(&cell.id))
                {
                    break;
                }
                assert!(
                    started.elapsed() < Duration::from_secs(60),
                    "thumbnail warmup timed out"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let center_time_secs = *center_sequence_secs
            .last()
            .expect("probe center sequence must not be empty");
        let center_index = axis
            .center_index_for_time(center_time_secs)
            .expect("probe center must map onto the strip axis");
        let previous_center_index = center_sequence_secs
            .iter()
            .rev()
            .nth(1)
            .and_then(|center| axis.center_index_for_time(*center));
        let final_lookahead = match previous_center_index {
            Some(previous) if center_index > previous => StripLookahead::new(0, visible_count),
            Some(previous) if center_index < previous => StripLookahead::new(visible_count, 0),
            _ => balanced_lookahead,
        };
        let spec = StripWindowSpec::new(center_index, visible_count, final_lookahead);
        let work = plan_strip_window_work(&axis, spec, &BTreeSet::new());
        let mut previous_center_index = None;
        for (sequence_index, center_time_secs) in center_sequence_secs.iter().copied().enumerate() {
            let center_index = axis
                .center_index_for_time(center_time_secs)
                .expect("probe sequence center must map onto the strip axis");
            let lookahead = match previous_center_index {
                Some(previous) if center_index > previous => StripLookahead::new(0, visible_count),
                Some(previous) if center_index < previous => StripLookahead::new(visible_count, 0),
                _ => balanced_lookahead,
            };
            worker
                .request(
                    Arc::clone(&axis),
                    center_index,
                    visible_count,
                    lookahead,
                    StripThumbnailRequestTrigger::UserInteraction,
                )
                .expect("worker request must be accepted");
            previous_center_index = Some(center_index);
            if sequence_index + 1 < center_sequence_secs.len() && request_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(request_delay_ms));
            }
        }

        let snapshot = loop {
            let snapshot = worker.snapshot();
            let all_settled = work
                .cache_lookup
                .iter()
                .all(|cell| snapshot.cells.contains_key(&cell.id));
            if all_settled
                || matches!(
                    snapshot.status,
                    StripThumbnailWorkerStatus::DecoderUnavailable(_)
                        | StripThumbnailWorkerStatus::Cancelled
                        | StripThumbnailWorkerStatus::ThreadSpawnFailed(_)
                )
            {
                break snapshot;
            }
            assert!(
                started.elapsed() < Duration::from_secs(60),
                "thumbnail window timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        };

        println!(
            "path={} duration_secs={duration_secs:.3} center_time_secs={center_time_secs:.3} center_index={center_index:.3} axis_cells={} first_axis_cell={:?} invalid_cells={:?} status={:?}",
            path.display(),
            axis.cell_count(),
            axis.cell(0),
            work.invalid_cells,
            snapshot.status,
        );
        println!(
            "decode initial={:?} current={:?} software_retry_failure={:?}",
            snapshot.decode_diagnostics.initial_path,
            snapshot.decode_diagnostics.current_path,
            snapshot.decode_diagnostics.software_retry_failure,
        );
        match axis.as_ref() {
            StripAxis::KeyframeIndex {
                keyframes, adopted, ..
            } => {
                let adopted_gaps: Vec<_> = adopted
                    .windows(2)
                    .map(|pair| (pair[0], pair[1], keyframes[pair[1]] - keyframes[pair[0]]))
                    .collect();
                println!(
                    "axis=keyframe_index raw_count={} adopted_count={} adopted_gaps={adopted_gaps:?}",
                    keyframes.len(),
                    adopted.len(),
                );
            }
            StripAxis::TimeGrid { interval_secs, .. } => {
                println!(
                    "axis=time_grid interval_secs={interval_secs:.6} fallback_interval_secs={fallback_interval_secs:.6}"
                );
            }
        }
        let mut cells = work.cache_lookup.clone();
        cells.sort_by_key(|cell| cell.index);
        for cell in cells {
            let outcome = match snapshot.cells.get(&cell.id) {
                Some(StripThumbnailOutcome::Ready(thumbnail)) => {
                    let mut minimum = [u8::MAX; 3];
                    let mut maximum = [u8::MIN; 3];
                    let mut alpha_minimum = u8::MAX;
                    let mut alpha_maximum = u8::MIN;
                    let mut sum = 0.0;
                    let mut squared_sum = 0.0;
                    for pixel in thumbnail.rgba.chunks_exact(4) {
                        let luminance = 0.2126 * f64::from(pixel[0])
                            + 0.7152 * f64::from(pixel[1])
                            + 0.0722 * f64::from(pixel[2]);
                        sum += luminance;
                        squared_sum += luminance * luminance;
                        for channel in 0..3 {
                            minimum[channel] = minimum[channel].min(pixel[channel]);
                            maximum[channel] = maximum[channel].max(pixel[channel]);
                        }
                        alpha_minimum = alpha_minimum.min(pixel[3]);
                        alpha_maximum = alpha_maximum.max(pixel[3]);
                    }
                    let samples = (thumbnail.width as usize * thumbnail.height as usize) as f64;
                    let mean = sum / samples;
                    let variance = (squared_sum / samples - mean * mean).max(0.0);
                    let maximum_channel_range = (0..3)
                        .map(|channel| maximum[channel] - minimum[channel])
                        .max()
                        .unwrap_or_default();
                    format!(
                        "ready mean_luma={mean:.3} luma_variance={variance:.6} max_channel_range={maximum_channel_range} alpha={alpha_minimum}..={alpha_maximum}"
                    )
                }
                Some(StripThumbnailOutcome::Failed(failure)) => {
                    format!("failed {failure:?}")
                }
                None => "pending".to_string(),
            };
            println!(
                "cell index={} target_secs={:.6} visible={} outcome={outcome}",
                cell.index, cell.target_secs, cell.visible,
            );
        }
    }

    #[test]
    fn window_plan_looks_up_only_missing_cells_center_outward() {
        let axis = axis(20);
        let held = BTreeSet::from([id(5.0), id(7.0)]);
        let work = plan(
            &axis,
            StripWindowSpec::new(5.0, 5, StripLookahead::new(1, 2)),
            &held,
        );
        let indices: Vec<usize> = work.cache_lookup.iter().map(|cell| cell.index).collect();
        assert_eq!(indices, vec![4, 6, 3, 2, 8, 1, 9]);
        assert!(work.cache_lookup.iter().all(|cell| cell.index != 5));
        assert!(work.cache_lookup.iter().all(|cell| cell.index != 7));
    }

    #[test]
    fn indexed_packet_maps_dts_cell_to_b_frame_presentation_time_within_local_tolerance() {
        let axis = StripAxis::KeyframeIndex {
            keyframes: vec![10.0, 12.0, 20.0],
            adopted: vec![0, 1, 2],
            duration_secs: 20.0,
        };
        let work = plan(
            &axis,
            StripWindowSpec::new(1.0, 1, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let cell = work
            .cache_lookup
            .iter()
            .find(|cell| cell.index == 1)
            .expect("middle indexed cell must be planned");
        assert_eq!(
            cell.frame_match_tolerance,
            FrameMatchTolerance {
                before_secs: 2.0,
                after_secs: 8.0,
            }
        );
        assert_eq!(
            indexed_packet_presentation_target_secs(cell, 12.0, 12.1),
            Some(12.1)
        );
        assert_eq!(
            indexed_packet_presentation_target_secs(cell, 12.0, 20.006),
            None,
            "a presentation timestamp beyond the following raw entry must be rejected"
        );
        assert_eq!(
            indexed_packet_presentation_target_secs(cell, 12.006, 12.1),
            None,
            "an unrelated key packet must not be associated with the cell"
        );

        let tail = plan(
            &axis,
            StripWindowSpec::new(2.0, 1, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let tail_cell = tail
            .cache_lookup
            .iter()
            .find(|cell| cell.index == 2)
            .expect("tail indexed cell must be planned");
        assert_eq!(
            indexed_packet_presentation_target_secs(tail_cell, 20.0, 20.1),
            Some(20.1),
            "an endpoint uses its only adjacent raw gap in both directions"
        );
    }

    #[test]
    fn leading_negative_dts_cell_is_planned_and_maps_to_its_first_presentation_pts() {
        let first_dts_secs = -1001.0 / 24_000.0;
        let axis = StripAxis::KeyframeIndex {
            keyframes: vec![first_dts_secs, 7.632625],
            adopted: vec![0, 1],
            duration_secs: 7.632625,
        };
        let work = plan(
            &axis,
            StripWindowSpec::new(0.0, 1, StripLookahead::default()),
            &BTreeSet::new(),
        );
        assert!(work.invalid_cells.is_empty());
        let cell = work
            .cache_lookup
            .iter()
            .find(|cell| cell.index == 0)
            .expect("signed leading index cell must be planned");
        assert_eq!(cell.target_secs, first_dts_secs);
        assert_eq!(cell.id.target_secs(), first_dts_secs);
        assert_eq!(cell.timestamp_ms, -42);
        assert_eq!(secs_to_av_time_base(first_dts_secs), Some(-41_708));
        assert_eq!(
            indexed_packet_presentation_target_secs(cell, first_dts_secs, 0.0),
            Some(0.0),
            "the first B-frame key packet must map its signed DTS cell to presentation time"
        );
    }

    #[test]
    fn first_cell_without_a_preceding_frame_falls_forward_within_its_local_gap() {
        let axis = StripAxis::KeyframeIndex {
            keyframes: vec![0.0, 2.0, 4.0],
            adopted: vec![0, 1, 2],
            duration_secs: 4.0,
        };
        let work = plan(
            &axis,
            StripWindowSpec::new(0.0, 1, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let cell = work
            .cache_lookup
            .iter()
            .find(|cell| cell.index == 0)
            .expect("cell 0 must be planned");
        let cells = vec![cell.clone()];

        let following = match_cells_before_frame(&cells, 0, None, 0.125, &BTreeMap::new());
        assert_eq!(following.preceding_indices, Vec::<usize>::new());
        assert_eq!(following.following_indices, vec![0]);
        assert!(following.failed_indices.is_empty());
        assert_eq!(following.next_cursor, 1);

        let unrelated = match_cells_before_frame(&cells, 0, None, 2.006, &BTreeMap::new());
        assert!(unrelated.preceding_indices.is_empty());
        assert!(unrelated.following_indices.is_empty());
        assert_eq!(unrelated.failed_indices, vec![0]);
    }

    #[test]
    fn frame_matching_prefers_bounded_preceding_and_does_not_strand_a_later_cell() {
        let tolerance = FrameMatchTolerance::symmetric(1.0);
        assert!(is_preceding_frame_within_tolerance(10.0, 9.0, tolerance));
        assert!(!is_preceding_frame_within_tolerance(10.0, 8.994, tolerance));
        assert!(!is_preceding_frame_within_tolerance(
            10.0, 10.006, tolerance
        ));
        assert!(is_following_frame_within_tolerance(10.0, 11.0, tolerance));
        assert!(!is_following_frame_within_tolerance(
            10.0, 11.006, tolerance
        ));

        let axis = StripAxis::TimeGrid {
            interval_secs: 2.0,
            fallback_interval_secs: 2.0,
            duration_secs: 8.0,
        };
        let work = plan(
            &axis,
            StripWindowSpec::new(1.0, 3, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let mut cells = work.cache_lookup;
        cells.sort_by_key(|cell| cell.index);
        cells[0].frame_match_tolerance = FrameMatchTolerance::symmetric(1.0);
        let matches = match_cells_before_frame(&cells, 0, Some(-3.0), 2.0, &BTreeMap::new());
        assert!(matches.preceding_indices.is_empty());
        assert!(matches.following_indices.is_empty());
        assert_eq!(matches.failed_indices, vec![0]);
        assert_eq!(
            matches.next_cursor, 1,
            "the next cell remains available for the current 2s frame"
        );

        let preceding = match_cells_before_frame(&cells, 0, Some(-0.5), 0.5, &BTreeMap::new());
        assert_eq!(preceding.preceding_indices, vec![0]);
        assert!(preceding.following_indices.is_empty());
    }

    #[test]
    fn last_cell_uses_its_previous_raw_gap_when_there_is_no_following_keyframe() {
        let axis = StripAxis::KeyframeIndex {
            keyframes: vec![10.0, 12.0, 20.0],
            adopted: vec![0, 1, 2],
            duration_secs: 20.0,
        };
        let work = plan(
            &axis,
            StripWindowSpec::new(2.0, 1, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let tail = work
            .cache_lookup
            .iter()
            .find(|cell| cell.index == 2)
            .expect("last cell must be planned");
        assert_eq!(
            tail.frame_match_tolerance,
            FrameMatchTolerance {
                before_secs: 8.0,
                after_secs: 8.0,
            }
        );
        assert!(is_preceding_frame_within_tolerance(
            20.0,
            12.0,
            tail.frame_match_tolerance
        ));
        assert!(!is_preceding_frame_within_tolerance(
            20.0,
            11.994,
            tail.frame_match_tolerance
        ));
        assert!(is_following_frame_within_tolerance(
            20.0,
            28.0,
            tail.frame_match_tolerance
        ));
        assert!(!is_following_frame_within_tolerance(
            20.0,
            28.006,
            tail.frame_match_tolerance
        ));
    }

    #[test]
    fn cache_hits_are_removed_without_changing_decode_priority() {
        let axis = axis(12);
        let work = plan(
            &axis,
            StripWindowSpec::new(5.0, 5, StripLookahead::new(0, 2)),
            &BTreeSet::new(),
        );
        let decode =
            plan_strip_decode_cells(&work.cache_lookup, &BTreeSet::from([id(5.0), id(4.0)]));
        let indices: Vec<usize> = decode.iter().map(|cell| cell.index).collect();
        assert_eq!(indices, vec![6, 3, 7, 2, 8, 9]);
    }

    #[test]
    fn decoded_window_round_trips_through_cache_with_requested_timestamp_keys() {
        let _data_dir = crate::data_dir::TestDataDirGuard::new();
        let cache = Arc::new(TileThumbCache::open().expect("temporary cache must open"));
        let video_path = Path::new("c:/edit-list.mp4");
        let video_mtime = 42;
        let axis = axis(12);
        let spec = StripWindowSpec::new(5.0, 5, StripLookahead::new(1, 2));
        let first = plan(&axis, spec, &BTreeSet::new());
        let mut pending = BTreeMap::new();

        for cell in &first.cache_lookup {
            let decoded = DecodedCell {
                cell: cell.clone(),
                thumbnail: StripThumbnail {
                    target_secs: cell.target_secs,
                    width: 1,
                    height: 1,
                    rgba: Arc::new(vec![0, 0, 0, 255]),
                },
            };
            queue_deferred_cache_write(&mut pending, &decoded);
        }

        flush_deferred_cache_writes(
            video_path,
            Some(&cache),
            video_mtime,
            &Mutex::new(LatestWindowRequest::default()),
            &AtomicBool::new(false),
            &mut pending,
        );
        assert!(pending.is_empty());

        let second = plan(&axis, spec, &BTreeSet::new());
        let timestamps: Vec<i64> = second
            .cache_lookup
            .iter()
            .map(|cell| cell.timestamp_ms)
            .collect();
        let rows = cache.lookup_webp_batch(
            video_path,
            &timestamps,
            video_mtime,
            STRIP_THUMB_EXTRACT_WIDTH,
        );
        assert!(rows.iter().all(Option::is_some));

        let cache_hits: BTreeSet<StripCellId> = second
            .cache_lookup
            .iter()
            .zip(rows)
            .filter_map(|(cell, row)| row.map(|_| cell.id))
            .collect();
        assert!(plan_strip_decode_cells(&second.cache_lookup, &cache_hits).is_empty());
    }

    #[test]
    fn decode_runs_publish_center_then_visible_then_lookahead() {
        let axis = axis(14);
        let work = plan(
            &axis,
            StripWindowSpec::new(6.0, 5, StripLookahead::new(2, 2)),
            &BTreeSet::new(),
        );
        let runs = group_strip_decode_runs(
            &work.cache_lookup,
            6.0,
            strip_decode_run_max_forward_gap_secs(Some(4.0)),
        );
        let shapes: Vec<Vec<usize>> = runs
            .iter()
            .map(|run| run.cells.iter().map(|cell| cell.index).collect())
            .collect();
        assert_eq!(
            shapes,
            vec![vec![6], vec![7, 8], vec![3, 4, 5], vec![9, 10], vec![1, 2],]
        );
    }

    #[test]
    fn cache_holes_form_maximal_contiguous_runs_not_per_cell_seeks() {
        let axis = axis(14);
        let work = plan(
            &axis,
            StripWindowSpec::new(6.0, 7, StripLookahead::default()),
            &BTreeSet::new(),
        );
        let decode =
            plan_strip_decode_cells(&work.cache_lookup, &BTreeSet::from([id(4.0), id(8.0)]));
        let runs = group_strip_decode_runs(
            &decode,
            6.0,
            strip_decode_run_max_forward_gap_secs(Some(4.0)),
        );
        let shapes: Vec<Vec<usize>> = runs
            .iter()
            .map(|run| run.cells.iter().map(|cell| cell.index).collect())
            .collect();
        assert_eq!(shapes, vec![vec![6], vec![7], vec![5], vec![9], vec![2, 3]]);
    }

    /// The run optimization is intentional for zoomed strips. A dense source GOP must not turn
    /// the existing 0.1--30 second bands into one seek per cell.
    #[test]
    fn zoomed_strip_intervals_keep_the_existing_decode_runs() {
        let max_forward_gap_secs = strip_decode_run_max_forward_gap_secs(Some(0.5));
        for interval_secs in [0.1, 1.0, 5.0, 30.0] {
            let axis = axis_with_interval(14, interval_secs);
            let work = plan(
                &axis,
                StripWindowSpec::new(6.0, 5, StripLookahead::new(2, 2)),
                &BTreeSet::new(),
            );
            let runs = group_strip_decode_runs(&work.cache_lookup, 6.0, max_forward_gap_secs);
            let shapes: Vec<Vec<usize>> = runs
                .iter()
                .map(|run| run.cells.iter().map(|cell| cell.index).collect())
                .collect();
            assert_eq!(
                shapes,
                vec![vec![6], vec![7, 8], vec![3, 4, 5], vec![9, 10], vec![1, 2]],
                "zoomed interval {interval_secs} seconds must retain maximal runs"
            );
        }
    }

    #[test]
    fn whole_strip_intervals_split_contiguous_indices_into_individual_seeks() {
        let axis = axis_with_interval(14, 500.0);
        let work = plan(
            &axis,
            StripWindowSpec::new(6.0, 5, StripLookahead::new(2, 2)),
            &BTreeSet::new(),
        );
        let runs = group_strip_decode_runs(
            &work.cache_lookup,
            6.0,
            strip_decode_run_max_forward_gap_secs(Some(4.17)),
        );
        assert_eq!(runs.len(), work.cache_lookup.len());
        assert!(runs.iter().all(|run| run.cells.len() == 1));
    }

    #[test]
    fn missing_index_uses_the_same_bounded_run_policy() {
        let max_forward_gap_secs = strip_decode_run_max_forward_gap_secs(None);
        assert_eq!(
            max_forward_gap_secs,
            crate::video::seek_strip::SEEK_STRIP_MAX_RAW_KEYFRAME_GAP_SECS
                * STRIP_DECODE_RUN_GOP_MULTIPLIER
        );

        let zoomed_axis = axis_with_interval(14, 30.0);
        let zoomed = plan(
            &zoomed_axis,
            StripWindowSpec::new(6.0, 5, StripLookahead::new(2, 2)),
            &BTreeSet::new(),
        );
        let zoomed_runs = group_strip_decode_runs(&zoomed.cache_lookup, 6.0, max_forward_gap_secs);
        assert!(zoomed_runs.iter().any(|run| run.cells.len() > 1));

        let whole_axis = axis_with_interval(14, 500.0);
        let whole = plan(
            &whole_axis,
            StripWindowSpec::new(6.0, 5, StripLookahead::new(2, 2)),
            &BTreeSet::new(),
        );
        let whole_runs = group_strip_decode_runs(&whole.cache_lookup, 6.0, max_forward_gap_secs);
        assert!(whole_runs.iter().all(|run| run.cells.len() == 1));
    }

    #[test]
    fn keyframe_only_no_frame_requests_full_frame_retry_but_seek_failure_does_not() {
        let no_frame =
            RunDecodeResult::failed(StripThumbnailFailure::NoFrame(NoFrameReason::unknown()))
                .full_frame_retry_reason();
        assert_eq!(
            no_frame,
            Some(StripThumbnailFailure::NoFrame(NoFrameReason::unknown()))
        );

        let decode = RunDecodeResult::failed(StripThumbnailFailure::DecodeFailed(
            "broken reference chain".to_string(),
        ))
        .full_frame_retry_reason();
        assert_eq!(
            decode,
            Some(StripThumbnailFailure::DecodeFailed(
                "broken reference chain".to_string()
            ))
        );

        let seek = RunDecodeResult::failed(StripThumbnailFailure::SeekFailed(
            "outside stream".to_string(),
        ))
        .full_frame_retry_reason();
        assert_eq!(seek, None);
    }

    #[test]
    fn supersede_keeps_settled_cells_and_discards_only_unfinished_work() {
        let axis = axis(20);
        let first = plan(
            &axis,
            StripWindowSpec::new(5.0, 5, StripLookahead::new(0, 2)),
            &BTreeSet::new(),
        );
        let kept = BTreeSet::from([id(5.0), id(6.0)]);
        let decision = decide_strip_supersede(&kept, &first.cache_lookup);
        assert_eq!(decision.kept, kept);
        assert!(!decision.discarded.contains(&id(5.0)));
        assert!(!decision.discarded.contains(&id(6.0)));

        let next = plan(
            &axis,
            StripWindowSpec::new(12.0, 5, StripLookahead::new(2, 0)),
            &decision.kept,
        );
        assert_eq!(decision.kept.len(), 2);
        assert!(
            next.cache_lookup
                .iter()
                .all(|cell| !decision.kept.contains(&cell.id))
        );
    }

    #[test]
    fn invalid_external_axis_cell_is_reported_by_the_plan() {
        let axis = StripAxis::KeyframeIndex {
            keyframes: vec![0.0, f64::NAN, 2.0],
            adopted: vec![0, 1, 2],
            duration_secs: 2.0,
        };
        let work = plan(
            &axis,
            StripWindowSpec::new(1.0, 3, StripLookahead::default()),
            &BTreeSet::new(),
        );
        assert_eq!(work.invalid_cells, vec![1]);
        assert_eq!(
            work.cache_lookup
                .iter()
                .map(|cell| cell.index)
                .collect::<Vec<_>>(),
            vec![0, 2]
        );
    }

    #[test]
    fn latest_pending_request_replaces_the_previous_one() {
        let axis = Arc::new(axis(4));
        let mut pending = LatestWindowRequest::default();
        let make = |id| WindowRequest {
            id,
            axis: Arc::clone(&axis),
            spec: StripWindowSpec::new(id as f64, 3, StripLookahead::default()),
            trigger: StripThumbnailRequestTrigger::WindowRecalculated,
            requested_at: Instant::now(),
        };
        assert!(pending.replace(make(1)).is_none());
        assert_eq!(pending.replace(make(2)).map(|request| request.id), Some(1));
        assert_eq!(pending.replace(make(3)).map(|request| request.id), Some(2));
        assert_eq!(pending.take().map(|request| request.id), Some(3));
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn test_script_worker_observation_uses_checked_worker_local_counters() {
        let first = SeekStripThumbnailWorker::spawn(
            PathBuf::from("missing-first.mp4"),
            false,
            None,
            80.0,
            1.0,
            1.0,
        );
        let second = SeekStripThumbnailWorker::spawn(
            PathBuf::from("missing-second.mp4"),
            false,
            None,
            80.0,
            1.0,
            1.0,
        );
        record_test_script_decoder_open(&first.state);
        record_test_script_decoder_open(&first.state);
        let first_observation = first.test_script_observation();
        let second_observation = second.test_script_observation();

        assert_ne!(first_observation.instance_id, 0);
        assert_ne!(second_observation.instance_id, 0);
        assert_ne!(
            first_observation.instance_id,
            second_observation.instance_id
        );
        assert_eq!(first_observation.decoder_open_count, 2);
        assert_eq!(second_observation.decoder_open_count, 0);
    }
}
