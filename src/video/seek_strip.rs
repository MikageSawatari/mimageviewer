//! 動画シークストリップの軸・窓・ジェスチャに関する純粋ロジック。
//!
//! 描画、サムネイル復号、設定、presenter との接続は後続の増分で扱う。本モジュールは
//! コンテナ索引を読む短い FFI 境界を除き、副作用を持たない値変換だけを所有する。

use crate::settings::VideoSeekStripMode;
use std::ops::RangeInclusive;
use std::time::Duration;

use eframe::egui::Pos2;
use ffmpeg_the_third as ffmpeg;

/// シークストリップの横軸。
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum StripAxis {
    /// コンテナ索引から得た全キーフレームと、最小間隔で採用した添字。
    KeyframeIndex {
        keyframes: Vec<f64>,
        adopted: Vec<usize>,
        /// 素材の長さ。**末尾セルの先がどこで終わるかを知るために持つ。**
        /// 無いと、再生が末尾へ向かう間だけ中心位置がクランプされ、ストリップの
        /// スクロールが固まって見える (利用者報告 2026-08-27)。
        duration_secs: f64,
    },
    /// コンテナ索引を利用できない場合の等時間グリッド。
    ///
    /// `duration_secs` は有限個のセルと末尾クランプを定義するために軸自身が所有する。
    TimeGrid {
        interval_secs: f64,
        /// 尺とセル数上限から決まる下限。**軸が自分で作り直せるように持つ。**
        /// これが無いと、画像間隔を変えたときに格子は元の間隔しか知らず作り直せない。
        fallback_interval_secs: f64,
        duration_secs: f64,
    },
}

impl StripAxis {
    /// 動画全体をちょうど `cells` 個のセルへ等分した軸。
    ///
    /// 全体表示はセル数が先に決まる (帯の幅と高さで決まる) ので、間隔はそこから逆算する。
    /// 割り算の丸めでセルが 1 つ増えることがあるため、**実際のセル数を数えて合わせる**。
    /// ここがずれると、帯に収まらない末尾のセルが 1 つでき、赤線の右端と最終セルの
    /// 右端が一致しなくなる。
    pub(crate) fn whole(duration_secs: f64, cells: usize) -> Option<Self> {
        if !duration_secs.is_finite() || duration_secs <= 0.0 || cells == 0 {
            return None;
        }
        let build = |interval_secs: f64| Self::TimeGrid {
            interval_secs,
            fallback_interval_secs: interval_secs,
            duration_secs,
        };
        let interval_secs = duration_secs / cells as f64;
        if !interval_secs.is_finite() || interval_secs <= 0.0 {
            return None;
        }
        let axis = build(interval_secs);
        if axis.cell_count() == cells {
            return Some(axis);
        }
        // 1 ulp 分だけ広げると ceil が 1 つ下がる。狭める側には寄せない (足りないセルは
        // 帯に穴を作る)。
        let widened = build(interval_secs * (1.0 + 8.0 * f64::EPSILON));
        (widened.cell_count() == cells)
            .then_some(widened)
            .or(Some(axis))
    }

    /// 軸上に存在するセル数を返す。
    pub(crate) fn cell_count(&self) -> usize {
        match self {
            Self::KeyframeIndex { adopted, .. } => adopted.len(),
            Self::TimeGrid {
                interval_secs,
                duration_secs,
                ..
            } => time_grid_cell_count(*interval_secs, *duration_secs),
        }
    }

    /// セル `index` が表す時刻を返す。
    pub(crate) fn cell(&self, index: usize) -> Option<f64> {
        match self {
            Self::KeyframeIndex {
                keyframes, adopted, ..
            } => adopted
                .get(index)
                .and_then(|keyframe_index| keyframes.get(*keyframe_index))
                .copied(),
            Self::TimeGrid {
                interval_secs,
                duration_secs,
                ..
            } => {
                let count = time_grid_cell_count(*interval_secs, *duration_secs);
                if index >= count {
                    return None;
                }
                let time_secs = time_grid_cell_secs(index, *interval_secs, *duration_secs);
                (time_secs.is_finite() && time_secs < *duration_secs).then_some(time_secs)
            }
        }
    }

    /// 小数セル位置を、隣接する採用セル間で線形補間した時刻へ変換する。
    ///
    /// 軸外の位置は端の時刻へクランプするが、呼び出し側の `center_index` 自体は変更しない。
    /// そのため描画側は先頭・末尾を越えた分を空セルとして残せる。
    pub(crate) fn time_for_center_index(&self, center_index: f64) -> Option<f64> {
        if !center_index.is_finite() {
            return None;
        }

        let count = self.cell_count();
        let first = self.cell(0)?;
        if center_index <= 0.0 {
            return Some(first);
        }

        let last_index = count.checked_sub(1)?;
        let last = self.cell(last_index)?;
        if center_index >= last_index as f64 {
            // 末尾セルの右端は素材の末尾。そこまで中心を進められないと、再生が末尾へ
            // 近づく間だけスクロールが止まって見える (利用者報告 2026-08-27)。
            let Some(tail_end_secs) = self.tail_end_secs() else {
                return Some(last);
            };
            let fraction = (center_index - last_index as f64).clamp(0.0, 1.0);
            return Some(last + fraction * (tail_end_secs - last));
        }

        let lower_index = center_index.floor() as usize;
        let upper_index = lower_index.checked_add(1)?;
        let lower_time = self.cell(lower_index)?;
        let upper_time = self.cell(upper_index)?;
        let fraction = center_index - lower_index as f64;
        Some(lower_time + fraction * (upper_time - lower_time))
    }

    /// 末尾セルの右端の時刻。中心位置はここまで進める。
    ///
    /// 両方の軸が尺を持つ。キーフレーム軸の末尾セルは実在するキーフレームなので、素材の
    /// 末尾との間に隙間がある (D26 が最後のキーフレームを採用するため、その隙間は普通は
    /// 短い)。そこも中心が進めるようにする。
    fn tail_end_secs(&self) -> Option<f64> {
        match self {
            Self::TimeGrid { duration_secs, .. } => {
                duration_secs.is_finite().then_some(*duration_secs)
            }
            Self::KeyframeIndex { duration_secs, .. } => {
                duration_secs.is_finite().then_some(*duration_secs)
            }
        }
    }
    /// 時刻を採用セル間の小数位置へ変換する。
    ///
    /// 時刻は両端へクランプする。同一時刻のセルが連続する場合は最初の一致セルを返す。
    pub(crate) fn center_index_for_time(&self, time_secs: f64) -> Option<f64> {
        if !time_secs.is_finite() {
            return None;
        }

        let count = self.cell_count();
        let first = self.cell(0)?;
        if time_secs <= first {
            return Some(0.0);
        }

        let last_index = count.checked_sub(1)?;
        let last = self.cell(last_index)?;
        if time_secs >= last {
            let Some(tail_end_secs) = self.tail_end_secs().filter(|end| *end > last) else {
                return Some(last_index as f64);
            };
            let fraction = ((time_secs - last) / (tail_end_secs - last)).clamp(0.0, 1.0);
            return Some(last_index as f64 + fraction);
        }

        // 最初の `cell(i) >= time_secs` を探す。軸は列挙・間引き時に時刻順になる。
        let mut low = 1usize;
        let mut high = last_index;
        while low < high {
            let middle = low + (high - low) / 2;
            if self.cell(middle)? < time_secs {
                low = middle + 1;
            } else {
                high = middle;
            }
        }

        let upper_index = low;
        let lower_index = upper_index.checked_sub(1)?;
        let lower_time = self.cell(lower_index)?;
        let upper_time = self.cell(upper_index)?;
        let gap = upper_time - lower_time;
        if gap <= 0.0 {
            return Some(lower_index as f64);
        }
        Some(lower_index as f64 + (time_secs - lower_time) / gap)
    }

    /// 保持済みの全キーフレームはそのままに、採用リストだけを作り直す。
    ///
    /// 設定変更でサムネイルキャッシュを無効化しないための境界でもある。
    pub(crate) fn with_minimum_gap(&self, min_gap_secs: f64) -> Self {
        match self {
            Self::KeyframeIndex {
                keyframes,
                duration_secs,
                ..
            } => Self::KeyframeIndex {
                keyframes: keyframes.clone(),
                adopted: thin_keyframes(keyframes, min_gap_secs),
                duration_secs: *duration_secs,
            },
            Self::TimeGrid {
                fallback_interval_secs,
                duration_secs,
                ..
            } => Self::TimeGrid {
                interval_secs: time_grid_interval_secs(*fallback_interval_secs, min_gap_secs),
                fallback_interval_secs: *fallback_interval_secs,
                duration_secs: *duration_secs,
            },
        }
    }
}

/// 格子軸のセル間隔。**利用者の「画像間隔」設定を必ず尊重する。**
///
/// `fallback_interval_secs` は尺とセル数上限から決まる下限、`min_gap_secs` は利用者が選んだ
/// 最小間隔。**どちらも下限なので大きい方を採る。** 以前は前者だけを使っていたため、索引が
/// 不完全で格子へ落ちた動画では設定が無視され、15 秒に設定しても 1 秒間隔のセルが並んでいた
/// (実素材 172.7 秒の mp4 で 173 セル、利用者報告 2026-08-26)。
pub(crate) fn time_grid_interval_secs(fallback_interval_secs: f64, min_gap_secs: f64) -> f64 {
    if min_gap_secs.is_finite() && min_gap_secs > 0.0 {
        fallback_interval_secs.max(min_gap_secs)
    } else {
        fallback_interval_secs
    }
}

/// 格子セル候補の時刻。採否は `time_grid_cell_count` が決め、`StripAxis::cell` が範囲を守る。
///
/// 尺は間隔の整数倍とは限らないので、素直に `index * interval` を使うと最後のセルが
/// 尺の端数の位置に来る。172.7 秒 / 5 秒間隔なら最後は 170.0 秒で、そこへスクラブすると
/// **残り 2.7 秒しか無く、すぐ次の動画へ移ってしまう** (利用者報告 2026-08-27)。
/// 末尾候補を `duration - interval` まで手前へ寄せ、最低 1 間隔ぶん見られる位置にする。
/// 素材自体が 1 間隔より短い場合は 0 のままにする。
///
/// 寄せた候補が直前のセルから半間隔未満しか離れていなければ、個数の決定側で省く。
/// 省いた後もこの min の規則を変えず、新しい末尾は追加で動かさない。その末尾から終わり
/// までは 1 間隔以上あるため、最低 1 間隔ぶん見られる性質も維持する。
fn time_grid_cell_secs(index: usize, interval_secs: f64, duration_secs: f64) -> f64 {
    let regular_secs = index as f64 * interval_secs;
    let last_cell_secs = (duration_secs - interval_secs).max(0.0);
    regular_secs.min(last_cell_secs)
}

// Like thin_keyframes, allow a few f64 rounding steps at the timestamp scale:
// subtracting two cell times can round an exact half interval downward. This is
// arithmetic roundoff, not FRAME_PTS_MATCH_EPSILON_SECS's 5 ms decode tolerance.
const TIME_GRID_TAIL_RELATIVE_ROUNDING_GUARD: f64 = 8.0 * f64::EPSILON;

/// 有効な格子セル数。端数の末尾候補を寄せた後の距離で採否をここだけで決める。
/// 丸め誤差を除いて半間隔未満なら候補を 1 つ省き、半間隔ちょうどなら残す。唯一のセルは省かない。
fn time_grid_cell_count(interval_secs: f64, duration_secs: f64) -> usize {
    if !interval_secs.is_finite()
        || interval_secs <= 0.0
        || !duration_secs.is_finite()
        || duration_secs < 0.0
    {
        return 0;
    }

    let cells = (duration_secs / interval_secs).ceil();
    let mut count = if cells >= usize::MAX as f64 {
        usize::MAX
    } else {
        cells as usize
    };

    // 浮動小数点の丸めで比が整数をわずかに越えても、動画末尾と同時刻のセルは作らない。
    while count > 0 && (count - 1) as f64 * interval_secs >= duration_secs {
        count -= 1;
    }
    if count > 1 {
        let last = time_grid_cell_secs(count - 1, interval_secs, duration_secs);
        let previous = time_grid_cell_secs(count - 2, interval_secs, duration_secs);
        let comparison_scale = last.abs().max(previous.abs()).max(interval_secs);
        let rounding_guard = TIME_GRID_TAIL_RELATIVE_ROUNDING_GUARD * comparison_scale;
        if last - previous < interval_secs * 0.5 - rounding_guard {
            count -= 1;
        }
    }
    count
}

/// コンテナ索引を採用できるかの純粋な判定結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripAxisDecision {
    KeyframeIndex,
    TimeGrid(TimeGridReason),
    Unavailable(StripAxisUnavailableReason),
}

/// Material-level reasons why a thumbnail strip cannot be exposed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StripAxisUnavailableReason {
    KeyframesTooSparse,
}

impl StripAxisUnavailableReason {
    pub(crate) const fn user_notice(self) -> &'static str {
        match self {
            Self::KeyframesTooSparse => {
                "キーフレームが少ないため、場面のストリップは表示できません"
            }
        }
    }

    pub(crate) const fn tooltip(self) -> &'static str {
        match self {
            Self::KeyframesTooSparse => "キーフレームが少ない動画では、場面は使えません",
        }
    }
}

/// Per-video thumbnail material availability. Waveforms do not depend on this preflight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SeekStripMaterialAvailability {
    #[default]
    Unknown,
    Available,
    Unavailable(StripAxisUnavailableReason),
}

impl SeekStripMaterialAvailability {
    pub(crate) const fn allows(self, mode: VideoSeekStripMode) -> bool {
        matches!(mode, VideoSeekStripMode::Waveform) || !matches!(self, Self::Unavailable(_))
    }

    pub(crate) const fn encode(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::Available => 1,
            Self::Unavailable(StripAxisUnavailableReason::KeyframesTooSparse) => 2,
        }
    }

    pub(crate) const fn decode(value: u8) -> Self {
        match value {
            1 => Self::Available,
            2 => Self::Unavailable(StripAxisUnavailableReason::KeyframesTooSparse),
            _ => Self::Unknown,
        }
    }
}

/// Atomic presenter policy: retained choice must survive a temporary absence of payload.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SeekStripMaterialState {
    pub(crate) availability: SeekStripMaterialAvailability,
    pub(crate) selected_mode: Option<VideoSeekStripMode>,
}

impl From<SeekStripMaterialAvailability> for SeekStripMaterialState {
    fn from(availability: SeekStripMaterialAvailability) -> Self {
        Self {
            availability,
            selected_mode: None,
        }
    }
}

/// A cell must never require more than one reasonably sized GOP to reconstruct.
///
/// The 2026-08-25 stage-1 rerun had 1,164 unique healthy keyframe-index files. Their raw
/// maximum GOP was p99/max 10.43 s (adopted p99 12.10 s, max 12.39 s); the only declined
/// file had a raw maximum GOP of 833.43 s and previously timed out while decoding. A 15 s
/// raw-GOP ceiling therefore leaves 44% headroom over the measured healthy raw maximum
/// while declining the material before any thumbnail decode starts. This is
/// intentionally based on raw index gaps, not the user-configurable adopted spacing.
pub(crate) const SEEK_STRIP_MAX_RAW_KEYFRAME_GAP_SECS: f64 = 15.0;

/// Persisted minimum-interval choices for the thumbnail strip, in seconds.
///
/// 分の段は 4 時間級の動画のためにある。1 分間隔だと 1 画面が 11 分ぶんにしかならず、
/// 全体を見渡せない (利用者要望 2026-08-26)。30 分まで広げると 4 時間が 8 セルに収まる。
pub(crate) const THUMBNAIL_RANGE_STEPS_SECS: &[f64] = &[
    0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0,
];

/// Persisted one-screen span choices for the waveform strip, in seconds.
pub(crate) const WAVEFORM_RANGE_STEPS_SECS: &[f64] = &[
    5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 180.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 10800.0,
];

/// 表示範囲に未着セルがあるとき、ワーカーへ頼み直すか。
///
/// **要求台帳ではなく配達で判断する。** ワーカーは新しい要求が来ると処理中の窓を捨てるので、
/// 「要求した」は「届く」を意味しない。速いドラッグでは 1 つの窓が 2 セルほどしか解決できず、
/// 残りは捨てられる。ドラッグが止まった時点で「要求済みだから頼まない」と判断すると、
/// 捨てられたセルが**セッション中ずっと空のまま**残る (2026-08-27 実機)。
///
/// 送りっぱなしにもしない。ワーカーが処理中の要求を毎フレーム上書きすると、そのたびに
/// 計画を立て直して前へ進まなくなる。手を離すまでは待つ。
pub(crate) fn should_request_strip_window(
    trigger_cells_missing: bool,
    last_sent_request_id: Option<u64>,
    last_finished_request_id: Option<u64>,
) -> bool {
    if !trigger_cells_missing {
        return false;
    }
    match (last_sent_request_id, last_finished_request_id) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(sent), Some(finished)) => finished >= sent,
    }
}
/// One wheel event changes the strip range by exactly one adjacent ladder step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekStripRangeStep {
    Narrower,
    Wider,
}

impl SeekStripRangeStep {
    /// Positive wheel motion zooms in to a narrower range; negative motion zooms out.
    pub(crate) fn from_wheel_delta(wheel_delta: f32) -> Option<Self> {
        if !wheel_delta.is_finite() || wheel_delta == 0.0 {
            return None;
        }
        Some(if wheel_delta > 0.0 {
            Self::Narrower
        } else {
            Self::Wider
        })
    }
}

fn range_steps(mode: crate::settings::VideoSeekStripMode) -> &'static [f64] {
    match mode {
        crate::settings::VideoSeekStripMode::Thumbnails => THUMBNAIL_RANGE_STEPS_SECS,
        crate::settings::VideoSeekStripMode::Waveform => WAVEFORM_RANGE_STEPS_SECS,
    }
}

pub(crate) fn format_seek_strip_range_value(
    mode: crate::settings::VideoSeekStripMode,
    seconds: f64,
) -> String {
    if !seconds.is_finite() {
        return "--".to_owned();
    }
    let whole_epsilon = f64::EPSILON * seconds.abs().max(1.0) * 8.0;
    // 分表示は mode を問わない。サムネイル側も 2 分以上の段を持つようになったので、
    // 波形だけ分・サムネイルだけ秒にすると同じ値が画面によって違う書き方になる。
    let _ = mode;
    let (value, unit) = if seconds >= 60.0 && (seconds % 60.0).abs() <= whole_epsilon {
        (seconds / 60.0, " 分")
    } else {
        (seconds, " 秒")
    };
    let mut label = value.to_string();
    label.push_str(unit);
    label
}

/// Move a persisted strip range by one step.
///
/// Older versions allowed arbitrary values. An off-ladder value moves to the nearest ladder value
/// strictly in the requested direction. Values outside the ladder clamp to its corresponding end.
pub(crate) fn step_seek_strip_range(
    mode: crate::settings::VideoSeekStripMode,
    current_secs: f64,
    step: SeekStripRangeStep,
) -> Option<f64> {
    if !current_secs.is_finite() {
        return None;
    }
    let steps = range_steps(mode);
    match step {
        SeekStripRangeStep::Narrower => steps
            .iter()
            .rev()
            .copied()
            .find(|candidate| *candidate < current_secs)
            .or_else(|| steps.first().copied()),
        SeekStripRangeStep::Wider => steps
            .iter()
            .copied()
            .find(|candidate| *candidate > current_secs)
            .or_else(|| steps.last().copied()),
    }
}

/// 等時間グリッドを選んだ理由。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TimeGridReason {
    DemuxerIndexIsNotKeyframes,
    TooFewEntries,
    NonMonotonicTimestamps,
    InvalidCoverage,
    IncompleteCoverage,
}

/// TS/PS timestamp-search entries are arbitrary packets, even when FFmpeg marks
/// them as keyframes. Decide before enumeration, including its warmup seek.
pub(crate) fn demuxer_time_grid_reason(demuxer_name: &str) -> Option<TimeGridReason> {
    super::keyframe_seek::needs_verification(demuxer_name)
        .then_some(TimeGridReason::DemuxerIndexIsNotKeyframes)
}

/// Keyframe timestamps from the container index plus their enumeration-order health.
///
/// The keyframes field is sorted because axis math requires it, while monotonic and
/// inversion_count preserve whether sorting changed the original index order. Silently
/// sorting an index with backward jumps can make the axis disagree with packet decode order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct EnumeratedIndexKeyframes {
    pub(crate) keyframes: Vec<f64>,
    pub(crate) monotonic: bool,
    pub(crate) inversion_count: usize,
}

fn normalize_index_keyframes(mut keyframes: Vec<f64>) -> EnumeratedIndexKeyframes {
    let inversion_count = keyframes
        .windows(2)
        .filter(|pair| pair[1] < pair[0])
        .count();
    keyframes.sort_by(f64::total_cmp);
    EnumeratedIndexKeyframes {
        keyframes,
        monotonic: inversion_count == 0,
        inversion_count,
    }
}

/// Includes enumeration order in the decision whether the container index is usable.
pub(crate) fn decide_enumerated_strip_axis(
    index: &EnumeratedIndexKeyframes,
    duration_secs: f64,
) -> StripAxisDecision {
    if !index.monotonic {
        StripAxisDecision::TimeGrid(TimeGridReason::NonMonotonicTimestamps)
    } else {
        decide_strip_axis(&index.keyframes, duration_secs)
    }
}

/// 索引エントリ数と末尾到達時刻から、使用する軸を決める。
///
/// `keyframes` は有効なキーフレーム seek timestamp の昇順列。MP4 などでは index entry が
/// presentation PTS ではなく DTS のことがある。索引の最後は動画末尾そのものには
/// ならない。索引 completeness の主判定は「最後のキーフレームが、素材内で観測した最大
/// GOP 1 個分以内に末尾へ到達していること」とする。これは短尺・長 GOP 素材を percentage
/// coverage で誤って拒否せず、途中で止まった partial index は大きな未索引 tail で拒否する。
pub(crate) fn decide_strip_axis(keyframes: &[f64], duration_secs: f64) -> StripAxisDecision {
    if keyframes.len() < 2 {
        return StripAxisDecision::TimeGrid(TimeGridReason::TooFewEntries);
    }
    let first_secs = keyframes[0];
    let covered_secs = *keyframes.last().unwrap_or(&f64::NAN);
    if !first_secs.is_finite()
        || !covered_secs.is_finite()
        || covered_secs < 0.0
        || !duration_secs.is_finite()
    {
        return StripAxisDecision::TimeGrid(TimeGridReason::InvalidCoverage);
    }
    if duration_secs <= 0.0 {
        return StripAxisDecision::KeyframeIndex;
    }

    let mut observed_max_gap = 0.0_f64;
    for pair in keyframes.windows(2) {
        let gap = pair[1] - pair[0];
        if !gap.is_finite() || gap < 0.0 {
            return StripAxisDecision::TimeGrid(TimeGridReason::InvalidCoverage);
        }
        if gap > 0.0 {
            observed_max_gap = observed_max_gap.max(gap);
        }
    }
    if observed_max_gap <= 0.0 || !observed_max_gap.is_finite() {
        return StripAxisDecision::TimeGrid(TimeGridReason::InvalidCoverage);
    }
    let tail_secs = (duration_secs - covered_secs).max(0.0);
    let comparison_scale = duration_secs
        .abs()
        .max(covered_secs.abs())
        .max(observed_max_gap)
        .max(1.0);
    let rounding_guard = f64::EPSILON * comparison_scale * 8.0;
    if tail_secs <= observed_max_gap + rounding_guard {
        if observed_max_gap > SEEK_STRIP_MAX_RAW_KEYFRAME_GAP_SECS {
            StripAxisDecision::Unavailable(StripAxisUnavailableReason::KeyframesTooSparse)
        } else {
            StripAxisDecision::KeyframeIndex
        }
    } else {
        StripAxisDecision::TimeGrid(TimeGridReason::IncompleteCoverage)
    }
}

/// コンテナ索引からキーフレーム seek timestamp をメディア秒で列挙する。
///
/// `AVIndexEntry.timestamp` は presentation PTS とは限らない。thumbnail worker は要求窓の
/// key packet を復号するときに packet DTS と PTS を対応付け、frame PTS との照合はそちらで行う。
///
/// 開いた直後の結果が 0〜1 件なら、Matroska / ASF の遅延索引を読み込ませる捨てシークを
/// 1 回だけ行い、必ず数え直す。復号やパケット走査は行わない。
pub(crate) fn enumerate_index_keyframes(
    input: &mut ffmpeg::format::context::Input,
    stream_index: usize,
    time_base: ffmpeg::Rational,
) -> Option<EnumeratedIndexKeyframes> {
    let timeline = crate::video::media_timeline::MediaTimeline::from_input(input);
    let cold = read_index_keyframes(input, stream_index, time_base, timeline);
    if cold
        .as_ref()
        .is_some_and(|entries| entries.keyframes.len() >= 2)
    {
        return cold;
    }

    // SAFETY: `input` を排他的に借用中で、返るポインタは直後の null 確認と捨てシークにだけ使う。
    let format_context = unsafe { input.as_mut_ptr() };
    if format_context.is_null() {
        return cold;
    }
    let duration = input.duration();
    let warmup_media_timestamp = if duration > 0 { duration / 2 } else { 0 };
    let warmup_target = timeline.media_av_time_base_to_raw(warmup_media_timestamp);

    // SAFETY: `format_context` は上で null でないことを確認した有効な Input の所有ポインタ。
    // stream_index=-1 の timestamp は AV_TIME_BASE 単位であり、Input::duration() も同じ単位。
    // 戻り値の成否にかかわらず索引を数え直し、シーク結果そのものは再生に利用しない。
    let _seek_result = unsafe {
        ffmpeg::ffi::av_seek_frame(
            format_context,
            -1,
            warmup_target,
            ffmpeg::ffi::AVSEEK_FLAG_BACKWARD as i32,
        )
    };

    read_index_keyframes(input, stream_index, time_base, timeline).or(cold)
}

fn read_index_keyframes(
    input: &mut ffmpeg::format::context::Input,
    stream_index: usize,
    time_base: ffmpeg::Rational,
    timeline: crate::video::media_timeline::MediaTimeline,
) -> Option<EnumeratedIndexKeyframes> {
    use ffmpeg::ffi::{AV_NOPTS_VALUE, avformat_index_get_entries_count, avformat_index_get_entry};

    let numerator = time_base.numerator();
    let denominator = time_base.denominator();
    if numerator <= 0 || denominator <= 0 {
        return None;
    }
    let seconds_per_tick = f64::from(numerator) / f64::from(denominator);

    // SAFETY: `format_context` は呼び出し中 `input` が排他的に保持する。stream_index は
    // nb_streams で境界確認してから streams 配列へ使う。AVStream / AVIndexEntry の参照は
    // `input` が生きているこのブロック内だけで使い、timestamp の値だけを Vec へコピーする。
    unsafe {
        let format_context = input.as_mut_ptr();
        if format_context.is_null() || stream_index >= (*format_context).nb_streams as usize {
            return None;
        }
        let streams = (*format_context).streams;
        if streams.is_null() {
            return None;
        }
        let stream = *streams.add(stream_index);
        if stream.is_null() {
            return None;
        }

        let count = avformat_index_get_entries_count(stream);
        if count <= 0 {
            return None;
        }

        let mut keyframes = Vec::new();
        for index in 0..count {
            let entry = avformat_index_get_entry(stream, index);
            if entry.is_null() || (*entry).flags() & 1 == 0 {
                continue;
            }
            let timestamp = (*entry).timestamp;
            if timestamp == AV_NOPTS_VALUE {
                continue;
            }
            // Keep AVIndexEntry's locator raw; the published strip axis uses media seconds.
            let pts_secs = timeline.raw_to_media_secs(timestamp as f64 * seconds_per_tick);
            if pts_secs.is_finite() {
                keyframes.push(pts_secs);
            }
        }

        (!keyframes.is_empty()).then(|| normalize_index_keyframes(keyframes))
    }
}

/// キーフレーム列を最小間隔で貪欲に間引き、採用した元添字を返す。
///
/// 入力は時刻の昇順を前提とする。`min_gap_secs <= 0.0` は全件を採用する。
pub(crate) fn thin_keyframes(keyframes: &[f64], min_gap_secs: f64) -> Vec<usize> {
    if keyframes.is_empty() {
        return Vec::new();
    }
    if min_gap_secs <= 0.0 {
        return (0..keyframes.len()).collect();
    }

    let mut adopted = Vec::with_capacity(keyframes.len());
    adopted.push(0);
    let mut last_adopted = keyframes[0];
    for (index, &pts_secs) in keyframes.iter().enumerate().skip(1) {
        let gap_secs = pts_secs - last_adopted;
        let comparison_scale = pts_secs
            .abs()
            .max(last_adopted.abs())
            .max(min_gap_secs.abs())
            .max(1.0);
        let rounding_guard = f64::EPSILON * comparison_scale * 8.0;
        if gap_secs.is_finite() && gap_secs >= min_gap_secs - rounding_guard {
            adopted.push(index);
            last_adopted = pts_secs;
        }
    }
    // **最後のキーフレームは間隔に関わらず必ず採る** (利用者判断 2026-08-26)。
    //
    // 間引きは前から順に採るので、末尾のキーフレームが直前の採用より近いと落ちる。すると
    // ストリップは動画の終わりまで届かず、右端が空く。実素材 `アカリがやってきたぞっ` は
    // 301 秒だが最終セルが 283.1 秒になり、末尾 18 秒にセルが無かった (最後のキーフレーム
    // 294.8 秒が直前から 11.7 秒しか離れておらず、15 秒に満たない)。
    //
    // 末尾だけ間隔が詰まるが、**間隔が詰まるよりサムネイルが見えない方が影響が大きい**という
    // 判断。終わりは利用者が探す目印なので、必ず 1 枚置く。
    if let Some(&last) = adopted.last()
        && last + 1 < keyframes.len()
    {
        adopted.push(keyframes.len() - 1);
    }
    adopted
}

/// 1 個以上のセルを表す inclusive range。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CellRange(RangeInclusive<usize>);

impl CellRange {
    pub(crate) fn new(start: usize, end: usize) -> Option<Self> {
        (start <= end).then_some(Self(start..=end))
    }

    pub(crate) fn start(&self) -> usize {
        *self.0.start()
    }

    pub(crate) fn end(&self) -> usize {
        *self.0.end()
    }
}

/// 充填対象の窓と、直前の窓には含まれなかった範囲。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StripWindow {
    pub(crate) ready: Option<CellRange>,
    pub(crate) new_ranges: Vec<CellRange>,
}

/// 可視範囲の前後へ追加する先読みセル数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StripLookahead {
    pub(crate) before: usize,
    pub(crate) after: usize,
}

impl StripLookahead {
    pub(crate) const fn new(before: usize, after: usize) -> Self {
        Self { before, after }
    }
}

/// 中央位置から、可視セルと指定方向の先読みセルを含む窓を計算する。
///
/// 小数の中央位置から可視領域の両端を求め、1 画素でも交差するセルをすべて含める。
/// 実セル範囲外は空セルなので ready 窓には含めず、全体が軸外なら `ready` は
/// `None` になる。
pub(crate) fn compute_strip_window(
    center_index: f64,
    visible_cell_count: usize,
    lookahead: StripLookahead,
    cell_count: usize,
    previous: Option<&CellRange>,
) -> StripWindow {
    let ready = compute_ready_range(center_index, visible_cell_count, lookahead, cell_count);
    let new_ranges = match (&ready, previous) {
        (Some(current), Some(previous)) => subtract_range(current, previous),
        (Some(current), None) => vec![current.clone()],
        (None, _) => Vec::new(),
    };
    StripWindow { ready, new_ranges }
}

fn compute_ready_range(
    center_index: f64,
    visible_cell_count: usize,
    lookahead: StripLookahead,
    cell_count: usize,
) -> Option<CellRange> {
    if !center_index.is_finite() || visible_cell_count == 0 || cell_count == 0 {
        return None;
    }

    let half_span = visible_cell_count as f64 / 2.0;
    // D16: integer positions are cell *left edges*, so cell i occupies [i, i + 1).
    // This is the same convention used by drawing and pointer hit testing.
    let visible_start = (center_index - half_span).floor();
    // 右端は排他的なので、境界に触れるだけの次セルは含めない。
    let visible_end = (center_index + half_span).ceil() - 1.0;
    let raw_start = visible_start - lookahead.before as f64;
    let raw_end = visible_end + lookahead.after as f64;
    let last_cell = cell_count - 1;
    if raw_end < 0.0 || raw_start > last_cell as f64 {
        return None;
    }

    let start = raw_start.max(0.0) as usize;
    let end = raw_end.min(last_cell as f64) as usize;
    CellRange::new(start, end)
}

fn subtract_range(current: &CellRange, previous: &CellRange) -> Vec<CellRange> {
    if current.end() < previous.start() || current.start() > previous.end() {
        return vec![current.clone()];
    }

    let mut ranges = Vec::with_capacity(2);
    if current.start() < previous.start()
        && let Some(end) = previous.start().checked_sub(1)
        && let Some(range) = CellRange::new(current.start(), end.min(current.end()))
    {
        ranges.push(range);
    }
    if current.end() > previous.end()
        && let Some(start) = previous.end().checked_add(1)
        && let Some(range) = CellRange::new(start.max(current.start()), current.end())
    {
        ranges.push(range);
    }
    ranges
}

/// 全体表示の軸は、帯が決めたセル数をそのまま持つ。
#[cfg(test)]
mod whole_axis_tests {
    use super::StripAxis;

    #[test]
    fn a_whole_axis_has_exactly_the_requested_cells() {
        for duration_secs in [1.0, 7.5, 120.0, 3_600.0, 12_345.678] {
            for cells in [1_usize, 2, 7, 13, 30, 64, 137, 512] {
                let axis =
                    StripAxis::whole(duration_secs, cells).expect("a usable duration has an axis");
                assert_eq!(
                    axis.cell_count(),
                    cells,
                    "duration={duration_secs} cells={cells}"
                );
                let first = axis.cell(0).expect("the first cell exists");
                assert!(first.abs() < 1e-9, "先頭セルは動画の先頭");
                let last = axis.cell(cells - 1).expect("the last cell exists");
                assert!(last < duration_secs, "末尾セルは尺の内側");
                assert!(axis.cell(cells).is_none(), "セルは帯の枚数で終わる");
            }
        }
    }

    #[test]
    fn whole_cells_are_evenly_spaced_from_start_to_end() {
        let cells = 10;
        let axis = StripAxis::whole(100.0, cells).expect("axis");
        for index in 0..cells {
            let expected = index as f64 * 10.0;
            let actual = axis.cell(index).expect("cell");
            assert!((actual - expected).abs() < 1e-6, "{index}: {actual}");
        }
    }

    #[test]
    fn an_unusable_duration_has_no_whole_axis() {
        for duration_secs in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(StripAxis::whole(duration_secs, 12).is_none());
        }
        assert!(StripAxis::whole(60.0, 0).is_none());
    }
}

const SEEK_ROW_GESTURE_THRESHOLD_POINTS: f32 = 24.0;

/// ストリップを開けるかを決めるための、描画や App state に依存しない入力。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SeekStripOpenContext {
    pub(crate) has_video: bool,
    pub(crate) duration_secs: f64,
    pub(crate) tile_mode_open: bool,
    pub(crate) audio_only: bool,
    pub(crate) hud_dimmed: bool,
}

pub(crate) const UNKNOWN_VIDEO_DURATION_NOTICE: &str = "この動画には長さの情報がないため、シークバーとシークストリップは使えません。動画の再生はできます。";

/// シーク位置を全体尺へ対応付けられる動画か。
pub(crate) fn video_position_controls_available(duration_secs: f64) -> bool {
    duration_secs.is_finite() && duration_secs > 0.0
}

pub(crate) fn video_position_controls_notice(
    has_video: bool,
    duration_secs: f64,
) -> Option<&'static str> {
    (has_video && !video_position_controls_available(duration_secs))
        .then_some(UNKNOWN_VIDEO_DURATION_NOTICE)
}

/// 現在の動画 surface でストリップを開いてよいか。
pub(crate) fn seek_strip_may_open(context: SeekStripOpenContext) -> bool {
    context.has_video
        && video_position_controls_available(context.duration_secs)
        && !context.tile_mode_open
        && !context.audio_only
        && !context.hud_dimmed
}

/// A stable resource-session identity for one viewer context and source.
///
/// Layout changes intentionally keep this id: they advance [`SeekStripLayoutRevision`] while the
/// thumbnail/wave workers and decoder remain owned by the same session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SeekStripSessionId(pub(crate) u64);

/// Identifies the renderer layout which produced a strip command or feedback sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SeekStripLayoutRevision(pub(crate) u64);

/// Identity embedded in an overlay payload and copied into every command produced from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SeekStripRenderStamp {
    pub session_id: SeekStripSessionId,
    pub layout_revision: SeekStripLayoutRevision,
}

/// A renderer stamp joined with the presenter generation that delivered the command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SeekStripEventStamp {
    pub session_id: SeekStripSessionId,
    pub layout_revision: SeekStripLayoutRevision,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SeekStripSessionEventStamp {
    pub session_id: SeekStripSessionId,
    pub generation: u64,
}

impl SeekStripRenderStamp {
    pub(crate) const fn at_generation(self, generation: u64) -> SeekStripEventStamp {
        SeekStripEventStamp {
            session_id: self.session_id,
            layout_revision: self.layout_revision,
            generation,
        }
    }

    pub(crate) const fn session_at_generation(self, generation: u64) -> SeekStripSessionEventStamp {
        SeekStripSessionEventStamp {
            session_id: self.session_id,
            generation,
        }
    }
}

/// Final logical seek-strip inventory committed by a successful presenter pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekStripPresentedInventory {
    Absent,
    Hidden(SeekStripRenderStamp),
    Visible(SeekStripRenderStamp),
}

impl SeekStripPresentedInventory {
    /// Whether two successful presents describe the same App-visible lifecycle state.
    ///
    /// A layout revision invalidates geometry feedback, but it does not hide, show, close or
    /// reopen the resource session. Presentation notifications therefore compare the stable
    /// session id and visibility state while the renderer still keeps the newest full stamp for
    /// RequestWindow validation.
    pub(crate) fn same_presentation_state(self, other: Self) -> bool {
        match (self, other) {
            (Self::Absent, Self::Absent) => true,
            (Self::Hidden(left), Self::Hidden(right))
            | (Self::Visible(left), Self::Visible(right)) => left.session_id == right.session_id,
            _ => false,
        }
    }
}

/// Latest-value presenter observation delivered to the App lifecycle reducer.
///
/// A successful visible present carries its exact final layout feedback in the same snapshot.
/// Keeping the lifecycle edge and feedback together prevents a later Hidden snapshot from
/// coalescing only the visibility half and leaving an already-deduplicated window request behind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeekStripPresentationEvent {
    Hidden(SeekStripSessionEventStamp),
    Visible {
        stamp: SeekStripSessionEventStamp,
        window: Option<SeekStripWindowEvent>,
    },
}

/// Exact final-pass geometry attached to one successful visible presenter snapshot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeekStripWindowEvent {
    pub center: SeekStripCenter,
    pub visible_count: usize,
    pub pixel_width: usize,
    pub pixel_height: usize,
    pub stamp: SeekStripEventStamp,
}

/// Renderer-owned form of [`SeekStripWindowEvent`] before the output loop stamps placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SeekStripPresentedWindow {
    pub(crate) center: SeekStripCenter,
    pub(crate) visible_count: usize,
    pub(crate) pixel_width: usize,
    pub(crate) pixel_height: usize,
    pub(crate) stamp: SeekStripRenderStamp,
}

impl SeekStripPresentedWindow {
    pub(crate) const fn at_generation(self, generation: u64) -> SeekStripWindowEvent {
        SeekStripWindowEvent {
            center: self.center,
            visible_count: self.visible_count,
            pixel_width: self.pixel_width,
            pixel_height: self.pixel_height,
            stamp: self.stamp.at_generation(generation),
        }
    }
}

/// Latest renderer snapshot waiting for accepted publication on the App output bus.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SeekStripPresentedUpdate {
    Hidden(SeekStripRenderStamp),
    Visible {
        stamp: SeekStripRenderStamp,
        window: Option<SeekStripPresentedWindow>,
    },
}

/// ストリップを閉じる lifecycle 境界。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeekStripCloseCause {
    Toggle,
    DownwardDrag,
    Escape,
    VideoChanged,
    FullscreenExit,
    TileModeOpened,
    Unavailable,
}

impl SeekStripCloseCause {
    /// The user asked for the strip to go away, as opposed to something else taking the screen
    /// or the material turning out to be unusable.
    pub(crate) const fn is_user_dismissal(self) -> bool {
        matches!(self, Self::Toggle | Self::DownwardDrag | Self::Escape)
    }

    /// Explicit close operations clear the persisted 3-state selection. Resource-only lifecycle
    /// boundaries keep it so the same strip can be restored for the next video session.
    ///
    /// While the strip is pinned, a close the user did not ask for must not clear it either:
    /// a video with no usable material, or a trip through the tile grid, would otherwise cancel
    /// the pin for every video after it.
    ///
    /// `Unavailable` は 2026-08-31 にこちら側へ移した (§1.146)。素材の都合で開けなかった
    /// 1 本が、そのあとの動画すべてから
    /// 選択を奪っていた (固定中にそれを禁じている上のコメントと同じ理由が、固定して
    /// いなくても成り立つ)。
    ///
    /// `TileModeOpened` はここに残す。タイル一覧は利用者が**もう一方の面を明示的に開いた**
    /// ものであり、戻ったときの復帰は別の仕組み (`video_tile_reopen_pending`) が持っている。
    /// 一緒に変えると、そちらの復帰と二重になる。
    pub(crate) const fn clears_persisted_state(self, strip_locked: bool) -> bool {
        if self.is_user_dismissal() {
            return true;
        }
        !strip_locked && matches!(self, Self::TileModeOpened)
    }

    /// この境界のあとも、同じ動画を見続けているか。
    ///
    /// 見続けているなら、解析済みの粗い波形を捨てる理由が無い。捨てると、HUD を出し直す
    /// たびに全尺の再解析が走り、30 分の表示範囲で 2〜3 秒待たされる (§1.146)。
    /// 動画が変わる / フルスクリーンを出る境界だけがワーカーを手放す。
    pub(crate) const fn keeps_viewing_the_same_video(self) -> bool {
        !matches!(self, Self::VideoChanged | Self::FullscreenExit)
    }
}

/// ストリップとタイル一覧の排他 surface。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SeekStripSurface {
    #[default]
    Neither,
    Strip,
    Tile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeekStripSurfaceIntent {
    OpenStrip { may_open: bool },
    CloseStrip(SeekStripCloseCause),
    ToggleTile,
}

/// 2 つの動画探索 surface の排他とストリップの close 条件を 1 箇所で決める。
pub(crate) fn decide_seek_strip_surface(
    current: SeekStripSurface,
    intent: SeekStripSurfaceIntent,
) -> SeekStripSurface {
    match intent {
        SeekStripSurfaceIntent::OpenStrip { may_open } => match current {
            SeekStripSurface::Neither if may_open => SeekStripSurface::Strip,
            other => other,
        },
        SeekStripSurfaceIntent::CloseStrip(_) => match current {
            SeekStripSurface::Strip => SeekStripSurface::Neither,
            other => other,
        },
        SeekStripSurfaceIntent::ToggleTile => match current {
            SeekStripSurface::Tile => SeekStripSurface::Neither,
            SeekStripSurface::Neither | SeekStripSurface::Strip => SeekStripSurface::Tile,
        },
    }
}

/// ドラッグ開始時の中心と水平方向の総移動量から、新しい中心位置を求める。
///
/// 軸外へはクランプしない。描画側がその分を空セルとして残し、seek 時だけ軸が端へ
/// クランプする。
pub(crate) fn center_index_after_drag(
    origin_center_index: f64,
    drag_delta_x: f32,
    cell_width: f32,
) -> Option<f64> {
    if !origin_center_index.is_finite()
        || !drag_delta_x.is_finite()
        || !cell_width.is_finite()
        || cell_width <= 0.0
    {
        return None;
    }
    Some(origin_center_index - f64::from(drag_delta_x / cell_width))
}

/// ストリップ上の x 座標を、セル左端を整数とする連続位置へ変換する。
pub(crate) fn center_index_at_pointer(
    center_index: f64,
    pointer_x: f32,
    marker_x: f32,
    cell_width: f32,
) -> Option<f64> {
    center_index_after_drag(center_index, marker_x - pointer_x, cell_width)
}

/// セル左端の連続位置をストリップ上の x 座標へ変換する。
///
/// `center_index_at_pointer` の逆変換であり、D16 の描画と hit test が同じ座標規約を
/// 共有するための正本。整数 `i` の戻り値はセル `i` の nominal left edge になる。
pub(crate) fn x_for_center_index(
    index_position: f64,
    center_index: f64,
    marker_x: f32,
    cell_width: f32,
) -> Option<f32> {
    if !index_position.is_finite()
        || !center_index.is_finite()
        || !marker_x.is_finite()
        || !cell_width.is_finite()
        || cell_width <= 0.0
    {
        return None;
    }
    let x = f64::from(marker_x) + (index_position - center_index) * f64::from(cell_width);
    x.is_finite().then_some(x as f32)
}

/// ポインタ直下にある実セルを D16 の左端基準で返す。
pub(crate) fn cell_index_at_pointer(
    center_index: f64,
    pointer_x: f32,
    marker_x: f32,
    cell_width: f32,
    cell_count: usize,
) -> Option<usize> {
    let index_position = center_index_at_pointer(center_index, pointer_x, marker_x, cell_width)?;
    let index = index_position.floor();
    (index >= 0.0 && index < cell_count as f64).then_some(index as usize)
}

/// Mode-specific coordinate carried across App/presenter boundaries.
///
/// Thumbnail mode is indexed by adopted cells, while waveform mode is
/// time-linear. Keeping the coordinate typed prevents a mode switch or delayed
/// presenter event from interpreting one axis as the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeekStripCenter {
    Thumbnails { center_index: f64 },
    Waveform { center_time_secs: f64 },
}

/// Immutable press-time snapshot for one seek-strip drag.
///
/// Pointer movement is always measured from this position. In particular, it must not be
/// reconstructed from egui's per-frame drag delta, or dropped/repeated frames make the strip
/// spring back toward the press-time centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SeekStripDragOrigin {
    pub(crate) center: SeekStripCenter,
    pub(crate) pointer: eframe::egui::Pos2,
    metric: SeekStripDragMetric,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SeekStripDragMetric {
    Thumbnail {
        cell_width: f32,
        axis_origin_x: f32,
    },
    Waveform {
        strip_width: f32,
        span_secs: f64,
        axis_origin_x: f32,
    },
}

impl SeekStripDragOrigin {
    pub(crate) fn new(
        center: SeekStripCenter,
        pointer: eframe::egui::Pos2,
        thumbnail_cell_width: f32,
        strip_width: f32,
        waveform_span_secs: f64,
        axis_origin_x: f32,
    ) -> Option<Self> {
        if !axis_origin_x.is_finite() {
            return None;
        }
        let metric = match center {
            SeekStripCenter::Thumbnails { .. }
                if thumbnail_cell_width.is_finite() && thumbnail_cell_width > 0.0 =>
            {
                SeekStripDragMetric::Thumbnail {
                    cell_width: thumbnail_cell_width,
                    axis_origin_x,
                }
            }
            SeekStripCenter::Waveform { .. }
                if strip_width.is_finite()
                    && strip_width > 0.0
                    && waveform_span_secs.is_finite()
                    && waveform_span_secs > 0.0 =>
            {
                SeekStripDragMetric::Waveform {
                    strip_width,
                    span_secs: waveform_span_secs,
                    axis_origin_x,
                }
            }
            _ => return None,
        };
        Some(Self {
            center,
            pointer,
            metric,
        })
    }
}

impl SeekStripCenter {
    pub(crate) fn mode(self) -> crate::settings::VideoSeekStripMode {
        match self {
            Self::Thumbnails { .. } => crate::settings::VideoSeekStripMode::Thumbnails,
            Self::Waveform { .. } => crate::settings::VideoSeekStripMode::Waveform,
        }
    }

    pub(crate) fn time_secs(self, axis: Option<&StripAxis>) -> Option<f64> {
        match self {
            Self::Thumbnails { center_index } => axis?.time_for_center_index(center_index),
            Self::Waveform { center_time_secs } => {
                center_time_secs.is_finite().then_some(center_time_secs)
            }
        }
    }
}

/// Switch axes without changing the time under the fixed centre marker.
pub(crate) fn switch_seek_strip_center(
    current: SeekStripCenter,
    target_mode: crate::settings::VideoSeekStripMode,
    thumbnail_axis: Option<&StripAxis>,
) -> Option<SeekStripCenter> {
    if current.mode() == target_mode {
        return Some(current);
    }
    let center_time_secs = current.time_secs(thumbnail_axis)?;
    match target_mode {
        crate::settings::VideoSeekStripMode::Thumbnails => Some(SeekStripCenter::Thumbnails {
            center_index: thumbnail_axis?.center_index_for_time(center_time_secs)?,
        }),
        crate::settings::VideoSeekStripMode::Waveform => {
            Some(SeekStripCenter::Waveform { center_time_secs })
        }
    }
}

/// Time-linear waveform drag: one full strip width always spans the supplied seconds.
pub(crate) fn waveform_center_after_drag(
    origin_center_secs: f64,
    drag_delta_x: f32,
    strip_width: f32,
    span_secs: f64,
) -> Option<f64> {
    if !origin_center_secs.is_finite()
        || !drag_delta_x.is_finite()
        || !strip_width.is_finite()
        || strip_width <= 0.0
        || !span_secs.is_finite()
        || span_secs <= 0.0
    {
        return None;
    }
    Some(origin_center_secs - f64::from(drag_delta_x / strip_width) * span_secs)
}

pub(crate) fn waveform_time_at_pointer(
    center_time_secs: f64,
    pointer_x: f32,
    marker_x: f32,
    strip_width: f32,
    span_secs: f64,
) -> Option<f64> {
    waveform_center_after_drag(
        center_time_secs,
        marker_x - pointer_x,
        strip_width,
        span_secs,
    )
}

/// Resolve the current centre from one immutable press snapshot and the current pointer.
///
/// This is deliberately a pure mapping so live movement and release cannot disagree about how a
/// drag accumulates.
pub(crate) fn seek_strip_center_at_drag_pointer(
    origin: SeekStripDragOrigin,
    pointer: eframe::egui::Pos2,
) -> Option<SeekStripCenter> {
    let total_delta_x = pointer.x - origin.pointer.x;
    match (origin.center, origin.metric) {
        (
            SeekStripCenter::Thumbnails { center_index },
            SeekStripDragMetric::Thumbnail { cell_width, .. },
        ) => center_index_after_drag(center_index, total_delta_x, cell_width)
            .map(|center_index| SeekStripCenter::Thumbnails { center_index }),
        (
            SeekStripCenter::Waveform { center_time_secs },
            SeekStripDragMetric::Waveform {
                strip_width,
                span_secs,
                ..
            },
        ) => waveform_center_after_drag(center_time_secs, total_delta_x, strip_width, span_secs)
            .map(|center_time_secs| SeekStripCenter::Waveform { center_time_secs }),
        _ => None,
    }
}

/// Whole-span drag/click keeps mapping the current pointer to the fixed axis. The normal path uses
/// the current layout; this press snapshot is the fallback if the viewport becomes zero-sized
/// before release.
pub(crate) fn seek_strip_center_at_press_axis_pointer(
    origin: SeekStripDragOrigin,
    pointer: eframe::egui::Pos2,
) -> Option<SeekStripCenter> {
    match (origin.center, origin.metric) {
        (
            SeekStripCenter::Thumbnails { center_index },
            SeekStripDragMetric::Thumbnail {
                cell_width,
                axis_origin_x,
            },
        ) => center_index_at_pointer(center_index, pointer.x, axis_origin_x, cell_width)
            .map(|center_index| SeekStripCenter::Thumbnails { center_index }),
        (
            SeekStripCenter::Waveform { center_time_secs },
            SeekStripDragMetric::Waveform {
                strip_width,
                span_secs,
                axis_origin_x,
            },
        ) => waveform_time_at_pointer(
            center_time_secs,
            pointer.x,
            axis_origin_x,
            strip_width,
            span_secs,
        )
        .map(|center_time_secs| SeekStripCenter::Waveform { center_time_secs }),
        _ => None,
    }
}

/// ストリップ上で始めたドラッグが、下のシーク行へ戻って close する動きか。
pub(crate) fn strip_drag_closes_downward(
    origin_pointer: eframe::egui::Pos2,
    pointer: eframe::egui::Pos2,
    seek_row_top: f32,
) -> bool {
    let drag_delta = pointer - origin_pointer;
    drag_delta.y > SEEK_ROW_GESTURE_THRESHOLD_POINTS
        && drag_delta.y > drag_delta.x.abs()
        && pointer.y >= seek_row_top
}

/// App がストリップの非同期結果を取り込むために次の repaint を予約すべき状態。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SeekStripRepaintContext {
    pub(crate) visible_cells_pending: bool,
    pub(crate) drag_active: bool,
}

/// 可視セルが未決着か、ストリップ自身のドラッグが続いている間だけ polling する。
pub(crate) fn seek_strip_needs_repaint(context: SeekStripRepaintContext) -> bool {
    context.visible_cells_pending || context.drag_active
}

/// Playback-follow cadence. This is fast enough to look continuous while avoiding an App-side
/// axis conversion and presenter payload change on every decoded frame.
pub(crate) const SEEK_STRIP_FOLLOW_INTERVAL: Duration = Duration::from_millis(100);
const SEEK_STRIP_FOLLOW_MIN_DELTA_SECS: f64 = 0.040;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SeekStripFollowContext {
    pub(crate) playing: bool,
    pub(crate) drag_active: bool,
    pub(crate) elapsed_since_recenter: Option<Duration>,
    pub(crate) current_time_secs: Option<f64>,
    pub(crate) playhead_time_secs: f64,
}

/// Return the playhead time that should become the new strip centre, or `None` when this frame is
/// intentionally rate-limited/detached. The caller performs the mode-specific time→axis mapping.
pub(crate) fn decide_follow_playhead_recenter(context: SeekStripFollowContext) -> Option<f64> {
    if !context.playing
        || context.drag_active
        || !context.playhead_time_secs.is_finite()
        || context
            .elapsed_since_recenter
            .is_some_and(|elapsed| elapsed < SEEK_STRIP_FOLLOW_INTERVAL)
    {
        return None;
    }
    let current_time_secs = context.current_time_secs?;
    if !current_time_secs.is_finite()
        || (context.playhead_time_secs - current_time_secs).abs() < SEEK_STRIP_FOLLOW_MIN_DELTA_SECS
    {
        return None;
    }
    Some(context.playhead_time_secs)
}

/// シーク行で開始した 1 ドラッグの決着状態。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SeekRowGesture {
    Undecided { origin: Pos2 },
    Scrub { last_target_secs: Option<f64> },
    OpenStrip { origin: Pos2 },
}

/// `SeekRowGesture::update` が呼び出し側へ返す現在の決着。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeekRowDecision {
    Undecided,
    Scrub,
    OpenStrip,
}

impl SeekRowGesture {
    /// 押下位置から未決着のドラッグを開始する。
    pub(crate) fn new(origin: Pos2) -> Self {
        Self::Undecided { origin }
    }

    /// 現在位置を反映し、最初の有意な移動でドラッグ種別を決める。
    pub(crate) fn update(&mut self, pos: Pos2) -> SeekRowDecision {
        match *self {
            Self::Undecided { origin } => {
                let delta = pos - origin;
                if delta.x == 0.0 && delta.y == 0.0 {
                    return SeekRowDecision::Undecided;
                }

                if delta.y < 0.0 && delta.y.abs() > delta.x.abs() {
                    if -delta.y > SEEK_ROW_GESTURE_THRESHOLD_POINTS {
                        *self = Self::OpenStrip { origin };
                        SeekRowDecision::OpenStrip
                    } else {
                        SeekRowDecision::Undecided
                    }
                } else {
                    *self = Self::Scrub {
                        last_target_secs: None,
                    };
                    SeekRowDecision::Scrub
                }
            }
            Self::Scrub { .. } => SeekRowDecision::Scrub,
            Self::OpenStrip { .. } => SeekRowDecision::OpenStrip,
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::pos2;

    use super::*;

    const EPSILON: f64 = 1.0e-9;

    #[test]
    fn mpeg_timestamp_search_index_uses_time_grid_before_enumeration() {
        for demuxer in ["mpegts", "mpegtsraw", "mpeg"] {
            assert_eq!(
                demuxer_time_grid_reason(demuxer),
                Some(TimeGridReason::DemuxerIndexIsNotKeyframes),
            );
        }
        for demuxer in ["mov,mp4,m4a,3gp,3g2,mj2", "matroska,webm", "avi"] {
            assert_eq!(demuxer_time_grid_reason(demuxer), None);
        }
    }

    #[test]
    fn timeline_origin_index_enumeration_publishes_media_axis() {
        use crate::video::screenshot::timeline_test_support::{VIDEO_FIXTURES, fixture};
        for &(name, content_start) in VIDEO_FIXTURES {
            let mut input = ffmpeg::format::input(&fixture(name)).unwrap();
            let timeline = crate::video::media_timeline::MediaTimeline::from_input(&input);
            let (stream_index, time_base) = {
                let stream = input.streams().best(ffmpeg::media::Type::Video).unwrap();
                (stream.index(), stream.time_base())
            };
            // Give formats without a complete persistent index two known raw
            // locators. Only the published axis may be rebased, not these entries.
            for media_secs in [content_start + 2.5, content_start + 8.5] {
                let timestamp = timeline.media_to_stream_ticks(media_secs, time_base);
                let result = unsafe {
                    let stream = *(*input.as_mut_ptr()).streams.add(stream_index);
                    ffmpeg::ffi::av_add_index_entry(stream, 0, timestamp, 0, 0, 1)
                };
                assert!(result >= 0);
            }
            let index = enumerate_index_keyframes(&mut input, stream_index, time_base).unwrap();
            for media_secs in [content_start + 2.5, content_start + 8.5] {
                assert!(
                    index
                        .keyframes
                        .iter()
                        .any(|t| (*t - media_secs).abs() < 0.001),
                    "{name}: missing {media_secs} in {:?}",
                    index.keyframes
                );
            }
            assert!(
                index.keyframes.iter().all(|t| *t < 23.0),
                "{name}: raw origin leaked into the strip axis"
            );
        }
    }

    fn assert_close(actual: Option<f64>, expected: f64) {
        let close = actual.is_some_and(|value| (value - expected).abs() < EPSILON);
        assert!(close);
    }

    fn keyframe_axis(keyframes: &[f64], adopted: &[usize]) -> StripAxis {
        StripAxis::KeyframeIndex {
            keyframes: keyframes.to_vec(),
            adopted: adopted.to_vec(),
            duration_secs: keyframes.last().copied().unwrap_or(0.0),
        }
    }

    fn range(start: usize, end: usize) -> CellRange {
        assert!(start <= end);
        CellRange(start..=end)
    }

    fn evenly_spaced_keyframes(count: usize, covered_secs: f64) -> Vec<f64> {
        if count < 2 {
            return vec![covered_secs; count];
        }
        (0..count)
            .map(|index| covered_secs * index as f64 / (count - 1) as f64)
            .collect()
    }

    #[test]
    fn keyframe_cells_handle_empty_and_single_element_axes() {
        let empty = keyframe_axis(&[], &[]);
        assert_eq!(empty.cell_count(), 0);
        assert_eq!(empty.cell(0), None);
        assert_eq!(empty.time_for_center_index(0.0), None);
        assert_eq!(empty.center_index_for_time(0.0), None);

        let single = keyframe_axis(&[3.5], &[0]);
        assert_eq!(single.cell_count(), 1);
        assert_eq!(single.cell(0), Some(3.5));
        assert_close(single.time_for_center_index(-10.0), 3.5);
        assert_close(single.time_for_center_index(10.0), 3.5);
        assert_close(single.center_index_for_time(-10.0), 0.0);
        assert_close(single.center_index_for_time(10.0), 0.0);
    }

    #[test]
    fn time_grid_stops_strictly_before_duration() {
        let axis = StripAxis::TimeGrid {
            interval_secs: 3.0,
            fallback_interval_secs: 3.0,
            duration_secs: 10.0,
        };
        assert_eq!(axis.cell_count(), 3);
        assert_eq!(axis.cell(0), Some(0.0));
        // 9.0 の候補を 10.0 - 3.0 へ寄せる（利用者報告 2026-08-27）。さらに今回は
        // 直前 6.0 との距離が半間隔未満なので省き、新しい末尾 6.0 は動かさない。
        assert_eq!(axis.cell(2), Some(6.0));
        assert_eq!(axis.cell(3), None);

        let exact = StripAxis::TimeGrid {
            interval_secs: 3.0,
            fallback_interval_secs: 3.0,
            duration_secs: 9.0,
        };
        assert_eq!(exact.cell_count(), 3);
        // 尺が間隔の整数倍なら、末尾セルはもともと 1 間隔ぶん手前にある。動かさない。
        assert_eq!(exact.cell(2), Some(6.0));
        assert_eq!(exact.cell(3), None);
    }

    #[test]
    fn time_grid_tail_candidate_requires_at_least_half_an_interval() {
        for (duration, interval, expected) in [
            (60.0, 15.0, vec![0.0, 15.0, 30.0, 45.0]),
            (60.02, 15.0, vec![0.0, 15.0, 30.0, 45.0]),
            (68.0, 15.0, vec![0.0, 15.0, 30.0, 45.0, 53.0]),
            (67.5, 15.0, vec![0.0, 15.0, 30.0, 45.0, 52.5]),
            (
                172.7,
                5.0,
                (0..34).map(|i| i as f64 * 5.0).chain([167.7]).collect(),
            ),
            (172.2, 5.0, (0..34).map(|i| i as f64 * 5.0).collect()),
            (0.0, 15.0, vec![]),
            (4.0, 15.0, vec![0.0]),
        ] {
            let axis = StripAxis::TimeGrid {
                interval_secs: interval,
                fallback_interval_secs: interval,
                duration_secs: duration,
            };
            assert_eq!(
                axis.cell_count(),
                expected.len(),
                "duration={duration} interval={interval}"
            );
            let actual: Vec<_> = (0..axis.cell_count())
                .map(|i| axis.cell(i).unwrap())
                .collect();
            assert_eq!(actual, expected, "duration={duration} interval={interval}");
            assert_eq!(axis.cell(actual.len()), None);
            assert!(
                actual
                    .windows(2)
                    .all(|pair| pair[1] - pair[0] >= interval * 0.5)
            );
            if !actual.is_empty() {
                assert_eq!(
                    axis.time_for_center_index(actual.len() as f64),
                    Some(duration)
                );
                assert_eq!(
                    axis.center_index_for_time(duration),
                    Some(actual.len() as f64)
                );
            }
            if duration >= interval {
                assert!(duration - actual.last().unwrap() >= interval);
            }
        }
    }

    #[test]
    fn time_grid_fractional_half_interval_keeps_only_roundoff_at_the_boundary() {
        // 6.6 - 1.2 - 4 * 1.2 is 0.5999999999999996 in f64, although
        // the intended gap is exactly half an interval. A real 1 ns deficit
        // must still omit the cell. Scale both directions to reject a fixed
        // tolerance in seconds and exercise cancellation at different magnitudes.
        for scale in [1.0, 1.0e-6, 1.0e6] {
            for (delta, expected_count, expected_last) in
                [(0.0, 6, 5.4), (-1.0e-9, 5, 4.8), (1.0e-9, 6, 5.4 + 1.0e-9)]
            {
                let axis = StripAxis::TimeGrid {
                    interval_secs: 1.2 * scale,
                    fallback_interval_secs: 1.2 * scale,
                    duration_secs: (6.6 + delta) * scale,
                };
                assert_eq!(
                    axis.cell_count(),
                    expected_count,
                    "scale={scale} delta={delta}"
                );
                let last = axis.cell(expected_count - 1).unwrap();
                let expected_last = expected_last * scale;
                assert!(
                    (last - expected_last).abs() <= 16.0 * f64::EPSILON * expected_last.abs(),
                    "scale={scale} delta={delta} last={last} expected={expected_last}"
                );
                assert_eq!(axis.cell(expected_count), None);
            }
        }
    }

    /// 実機で報告された形。172.7 秒 / 5 秒間隔で、末尾セルが 170.0 秒に来ていた。
    /// 末尾セルの右端は素材の末尾。中心はそこまで進む。止めてしまうと、再生が末尾へ
    /// 近づく間だけストリップのスクロールが固まって見える (利用者報告 2026-08-27)。
    #[test]
    fn time_grid_center_keeps_moving_through_the_last_cell() {
        let duration_secs = 172.733_243_f64;
        let interval_secs = 5.0_f64;
        let axis = StripAxis::TimeGrid {
            interval_secs,
            fallback_interval_secs: interval_secs,
            duration_secs,
        };
        let last_index = axis.cell_count() - 1;
        let last = axis.cell(last_index).unwrap();

        // 末尾セルの先頭では index も末尾セル。
        assert_close(axis.center_index_for_time(last), last_index as f64);
        // 素材の末尾では 1 セルぶん先まで進む。
        assert_close(
            axis.center_index_for_time(duration_secs),
            last_index as f64 + 1.0,
        );
        // 途中は線形。
        let middle_secs = last + (duration_secs - last) * 0.5;
        assert_close(
            axis.center_index_for_time(middle_secs),
            last_index as f64 + 0.5,
        );

        // 逆写像も対称。
        assert_close(axis.time_for_center_index(last_index as f64), last);
        assert_close(
            axis.time_for_center_index(last_index as f64 + 1.0),
            duration_secs,
        );
        assert_close(
            axis.time_for_center_index(last_index as f64 + 0.5),
            middle_secs,
        );
        // 行き過ぎはクランプする。
        assert_close(
            axis.time_for_center_index(last_index as f64 + 9.0),
            duration_secs,
        );
    }

    /// キーフレーム軸でも中心は素材の末尾まで進む。末尾セルは実在するキーフレームなので
    /// 素材の末尾との間に隙間が残る (D26 が最後のキーフレームを採用しても、その先に
    /// キーフレームが無い区間は残る)。実機報告の素材は 90.14 秒で最後のキーフレームが
    /// 87.59 秒。ここでクランプすると **末尾 2.5 秒だけバーが止まって見える**。
    #[test]
    fn keyframe_axis_center_also_runs_to_the_material_end() {
        let axis = StripAxis::KeyframeIndex {
            keyframes: vec![0.0, 40.0, 87.5875],
            adopted: vec![0, 1, 2],
            duration_secs: 90.139_864,
        };
        assert_close(axis.center_index_for_time(87.5875), 2.0);
        assert_close(axis.center_index_for_time(90.139_864), 3.0);
        assert_close(axis.time_for_center_index(3.0), 90.139_864);
        // 行き過ぎはクランプする。
        assert_close(axis.center_index_for_time(999.0), 3.0);
        assert_close(axis.time_for_center_index(9.0), 90.139_864);
    }

    /// 末尾セルが素材の末尾と同時刻なら、伸ばす余地は無い。従来どおりクランプする。
    #[test]
    fn axis_without_a_tail_still_clamps_at_the_last_cell() {
        let axis = StripAxis::KeyframeIndex {
            keyframes: vec![0.0, 10.0, 20.0],
            adopted: vec![0, 1, 2],
            duration_secs: 20.0,
        };
        assert_close(axis.center_index_for_time(20.0), 2.0);
        assert_close(axis.center_index_for_time(999.0), 2.0);
        assert_close(axis.time_for_center_index(2.0), 20.0);
        assert_close(axis.time_for_center_index(9.0), 20.0);
    }
    #[test]
    fn time_grid_retained_tail_cell_keeps_a_full_interval_to_material_end() {
        let duration_secs = 172.733_243_f64;
        let interval_secs = 5.0_f64;
        let axis = StripAxis::TimeGrid {
            interval_secs,
            fallback_interval_secs: interval_secs,
            duration_secs,
        };
        let last_index = axis.cell_count() - 1;
        let last = axis.cell(last_index).unwrap();
        // 末尾セルの右端が動画の末尾と一致する。
        assert!(
            (last + interval_secs - duration_secs).abs() < 1.0e-9,
            "last={last}"
        );
        // 直前のセルは通常どおりで、同時刻にはならない。
        let previous = axis.cell(last_index - 1).unwrap();
        assert!((previous - (last_index - 1) as f64 * interval_secs).abs() < 1.0e-9);
        assert!(previous < last, "previous={previous} last={last}");
        // どのセルからも最低 1 間隔ぶん再生できる。
        for index in 0..=last_index {
            let secs = axis.cell(index).unwrap();
            assert!(
                secs + interval_secs <= duration_secs + 1.0e-9,
                "cell {index} at {secs} leaves less than one interval"
            );
        }
    }

    /// 尺が 1 間隔に満たない素材。末尾セルを手前へ寄せる余地が無いので 0 のまま。
    #[test]
    fn time_grid_shorter_than_one_interval_keeps_a_single_cell_at_zero() {
        let axis = StripAxis::TimeGrid {
            interval_secs: 15.0,
            fallback_interval_secs: 15.0,
            duration_secs: 4.0,
        };
        assert_eq!(axis.cell_count(), 1);
        assert_eq!(axis.cell(0), Some(0.0));
        assert_eq!(axis.cell(1), None);
    }
    #[test]
    fn center_index_mapping_interpolates_and_clamps_without_changing_window_position() {
        let axis = keyframe_axis(&[0.0, 2.0, 7.0, 10.0], &[0, 2, 3]);
        assert_close(axis.time_for_center_index(0.5), 3.5);
        assert_close(axis.time_for_center_index(1.5), 8.5);
        assert_close(axis.time_for_center_index(-1.25), 0.0);
        assert_close(axis.time_for_center_index(9.0), 10.0);

        assert_close(axis.center_index_for_time(3.5), 0.5);
        assert_close(axis.center_index_for_time(8.5), 1.5);
        assert_close(axis.center_index_for_time(-1.0), 0.0);
        assert_close(axis.center_index_for_time(99.0), 2.0);

        let outside =
            compute_strip_window(9.0, 3, StripLookahead::default(), axis.cell_count(), None);
        assert_eq!(outside.ready, None);
    }

    #[test]
    fn center_index_and_time_round_trip_on_variable_gop_axis() {
        let axis = keyframe_axis(&[0.0, 0.5, 2.1, 6.8, 7.0, 12.0], &[0, 2, 3, 5]);
        for center in [0.0, 0.25, 1.0, 1.75, 2.5, 3.0] {
            let time = axis.time_for_center_index(center);
            let round_trip = time.and_then(|value| axis.center_index_for_time(value));
            assert_close(round_trip, center);
        }
    }

    #[test]
    fn axis_decision_requires_entries_and_credible_coverage() {
        assert_eq!(
            decide_strip_axis(&[], 100.0),
            StripAxisDecision::TimeGrid(TimeGridReason::TooFewEntries)
        );
        assert_eq!(
            decide_strip_axis(&[95.0], 100.0),
            StripAxisDecision::TimeGrid(TimeGridReason::TooFewEntries)
        );
        assert_eq!(
            decide_strip_axis(&evenly_spaced_keyframes(20, 98.0), 100.0),
            StripAxisDecision::KeyframeIndex
        );
        assert_eq!(
            decide_strip_axis(&evenly_spaced_keyframes(20, 40.0), 100.0),
            StripAxisDecision::TimeGrid(TimeGridReason::IncompleteCoverage)
        );
        assert_eq!(
            decide_strip_axis(&[0.0, f64::NAN], 100.0),
            StripAxisDecision::TimeGrid(TimeGridReason::InvalidCoverage)
        );
    }

    #[test]
    fn enumerated_axis_rejects_backward_index_timestamps_before_sort_can_hide_them() {
        let index = normalize_index_keyframes(vec![0.0, 10.0, 5.0, 15.0]);
        assert_eq!(index.keyframes, vec![0.0, 5.0, 10.0, 15.0]);
        assert!(!index.monotonic);
        assert_eq!(index.inversion_count, 1);
        assert_eq!(
            decide_enumerated_strip_axis(&index, 16.0),
            StripAxisDecision::TimeGrid(TimeGridReason::NonMonotonicTimestamps)
        );
    }

    #[test]
    fn unknown_duration_keeps_a_non_sparse_index() {
        assert_eq!(
            decide_strip_axis(&evenly_spaced_keyframes(8, 14.0), 0.0),
            StripAxisDecision::KeyframeIndex
        );
    }

    #[test]
    fn axis_decision_allows_one_observed_variable_gop_at_the_unindexed_tail() {
        let mut keyframes: Vec<f64> = (0..=40).map(|index| index as f64 * 0.5).collect();
        keyframes.extend((0..=10).map(|index| 29.5 + index as f64 * 2.0));

        assert_eq!(
            decide_strip_axis(&keyframes, 57.5),
            StripAxisDecision::KeyframeIndex,
            "the 8s tail is shorter than the observed 9.5s GOP"
        );
        assert_eq!(
            decide_strip_axis(&keyframes, 60.0),
            StripAxisDecision::TimeGrid(TimeGridReason::IncompleteCoverage),
            "a tail longer than every observed GOP remains incomplete"
        );

        let adopted = thin_keyframes(&keyframes, 2.0);
        assert!(
            adopted.windows(2).any(|pair| pair[1] - pair[0] >= 4),
            "the regression axis must include adopted cells several raw entries apart"
        );
    }

    #[test]
    fn axis_decision_accepts_complete_short_long_gop_index_below_eighty_percent() {
        let keyframes = [0.0, 8.34, 16.68, 23.4];

        assert_eq!(
            decide_strip_axis(&keyframes, 30.1),
            StripAxisDecision::KeyframeIndex,
            "the 6.7s tail is within the observed 8.34s GOP"
        );
    }

    #[test]
    fn axis_decision_declines_sparse_material_before_axis_fallback() {
        assert_eq!(
            decide_strip_axis(&[0.0, 15.0, 30.0], 44.0),
            StripAxisDecision::KeyframeIndex
        );
        assert_eq!(
            decide_strip_axis(&[0.0, 15.001, 30.002], 44.0),
            StripAxisDecision::Unavailable(StripAxisUnavailableReason::KeyframesTooSparse)
        );
    }

    #[test]
    fn axis_decision_rejects_index_that_stops_one_third_of_the_way_in() {
        let keyframes = [0.0, 8.34, 16.68, 23.4];

        assert_eq!(
            decide_strip_axis(&keyframes, 70.2),
            StripAxisDecision::TimeGrid(TimeGridReason::IncompleteCoverage),
            "the 46.8s unindexed tail is much longer than every observed GOP"
        );
    }

    #[test]
    fn thinning_handles_empty_single_and_zero_gap() {
        assert_eq!(thin_keyframes(&[], 2.0), Vec::<usize>::new());
        assert_eq!(thin_keyframes(&[4.0], 2.0), vec![0]);
        assert_eq!(thin_keyframes(&[0.0, 0.5, 1.0, 3.0], 0.0), vec![0, 1, 2, 3]);
    }

    #[test]
    fn thinning_larger_than_duration_keeps_the_first_and_the_last() {
        // 間隔が尺より長くても、先頭と**末尾**は置く (2026-08-26 の判断。以前は先頭だけだった)。
        // 8 秒の素材に 20 秒を指定した場合、始まりと終わりの 2 枚になる。
        assert_eq!(thin_keyframes(&[0.0, 1.0, 3.0, 8.0], 20.0), vec![0, 3]);
    }

    #[test]
    fn thinning_uses_minimum_gap_for_variable_gop() {
        let keyframes = [0.0, 0.4, 0.9, 2.0, 2.1, 4.2, 7.0, 7.5];
        // 末尾の 7.5 は直前の 7.0 から 0.5 秒しか離れていないが、**終わりは必ず置く**ので
        // 採用する。末尾だけ間隔が詰まるのは承知のうえの判断 (2026-08-26)。
        assert_eq!(thin_keyframes(&keyframes, 2.0), vec![0, 3, 5, 6, 7]);
    }

    #[test]
    fn thinning_treats_rounding_noise_at_the_exact_threshold_as_equal() {
        let epsilon = f64::EPSILON;
        let keyframes = [0.0, 2.0 - epsilon, 4.0 - epsilon * 2.0];
        assert_eq!(thin_keyframes(&keyframes, 2.0), vec![0, 1, 2]);

        let genuinely_short = [0.0, 2.0 - 1.0e-8, 4.0];
        assert_eq!(thin_keyframes(&genuinely_short, 2.0), vec![0, 2]);
    }

    /// 「要求した」を「届く」として扱うと、ワーカーが supersede で捨てたセルへ戻る道が無くなる。
    /// 2026-08-27 実機: 速いドラッグで末尾 5 セルが空のまま固定され、Shift+S で開き直すまで
    /// 埋まらなかった。判定は配達で行い、ワーカーが手を離すまでは待つ。
    #[test]
    fn strip_window_request_follows_delivery_not_the_request_ledger() {
        // 届いているなら頼まない。
        assert!(!should_request_strip_window(false, None, None));
        assert!(!should_request_strip_window(false, Some(7), Some(7)));

        // 一度も頼んでいないなら頼む。
        assert!(should_request_strip_window(true, None, None));

        // 頼んだが、ワーカーはまだ 1 件も終えていない。毎フレーム上書きすると計画が
        // 立て直され続けて前へ進まないので待つ。
        assert!(!should_request_strip_window(true, Some(3), None));
        assert!(!should_request_strip_window(true, Some(3), Some(2)));

        // ワーカーが手を離したのに未着が残っている = supersede で捨てられた。頼み直す。
        assert!(should_request_strip_window(true, Some(3), Some(3)));
        assert!(should_request_strip_window(true, Some(3), Some(9)));
    }

    /// 既定値は、その ladder の段でなければならない。
    ///
    /// 波形の既定は 3 分だが ladder は 2 分の次が 5 分で、**一度ホイールを回すと二度と
    /// 3 分へ戻せなかった** (2026-08-27 Codex レビュー)。既定として選ぶ価値がある値なら、
    /// 選び直せなければならない。
    #[test]
    fn every_persisted_default_is_a_step_on_its_own_ladder() {
        assert!(
            WAVEFORM_RANGE_STEPS_SECS
                .contains(&crate::settings::VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS),
            "波形の既定 {} 秒が ladder {WAVEFORM_RANGE_STEPS_SECS:?} に無い",
            crate::settings::VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS
        );
        assert!(
            THUMBNAIL_RANGE_STEPS_SECS
                .contains(&crate::settings::VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS),
            "サムネイルの既定 {} 秒が ladder に無い",
            crate::settings::VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS
        );

        // 既定から左右へ 1 段動かして、また戻ってこられる。
        let mode = crate::settings::VideoSeekStripMode::Waveform;
        let default = crate::settings::VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS;
        let narrower = step_seek_strip_range(mode, default, SeekStripRangeStep::Narrower)
            .expect("a step below the default");
        assert_eq!(
            step_seek_strip_range(mode, narrower, SeekStripRangeStep::Wider),
            Some(default)
        );
        let wider = step_seek_strip_range(mode, default, SeekStripRangeStep::Wider)
            .expect("a step above the default");
        assert_eq!(
            step_seek_strip_range(mode, wider, SeekStripRangeStep::Narrower),
            Some(default)
        );
    }

    #[test]
    fn range_step_ladders_match_the_persisted_choices() {
        assert_eq!(
            THUMBNAIL_RANGE_STEPS_SECS,
            &[
                0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0,
                1800.0,
            ]
        );
        assert_eq!(
            WAVEFORM_RANGE_STEPS_SECS,
            &[
                5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 180.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
                7200.0, 10800.0,
            ]
        );
        assert_eq!(
            crate::settings::VIDEO_SEEK_STRIP_MIN_INTERVAL_DEFAULT_SECS,
            15.0
        );
        assert_eq!(
            crate::settings::VIDEO_SEEK_STRIP_WAVEFORM_SPAN_DEFAULT_SECS,
            180.0
        );
    }

    #[test]
    fn wheel_direction_and_ladder_ends_are_stable() {
        assert_eq!(
            SeekStripRangeStep::from_wheel_delta(120.0),
            Some(SeekStripRangeStep::Narrower)
        );
        assert_eq!(
            SeekStripRangeStep::from_wheel_delta(-120.0),
            Some(SeekStripRangeStep::Wider)
        );
        assert_eq!(SeekStripRangeStep::from_wheel_delta(0.0), None);

        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Thumbnails,
                0.1,
                SeekStripRangeStep::Narrower,
            ),
            Some(0.1)
        );
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Thumbnails,
                60.0,
                SeekStripRangeStep::Wider,
            ),
            Some(120.0)
        );
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Thumbnails,
                1800.0,
                SeekStripRangeStep::Wider,
            ),
            Some(1800.0)
        );
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Waveform,
                5.0,
                SeekStripRangeStep::Narrower,
            ),
            Some(5.0)
        );
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Waveform,
                10_800.0,
                SeekStripRangeStep::Wider,
            ),
            Some(10_800.0)
        );
    }

    #[test]
    fn old_off_ladder_range_moves_to_the_adjacent_step_in_wheel_direction() {
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Thumbnails,
                7.0,
                SeekStripRangeStep::Narrower,
            ),
            Some(5.0)
        );
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Thumbnails,
                7.0,
                SeekStripRangeStep::Wider,
            ),
            Some(10.0)
        );
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Waveform,
                45.0,
                SeekStripRangeStep::Narrower,
            ),
            Some(30.0)
        );
        assert_eq!(
            step_seek_strip_range(
                crate::settings::VideoSeekStripMode::Waveform,
                45.0,
                SeekStripRangeStep::Wider,
            ),
            Some(60.0)
        );
    }

    #[test]
    fn compact_range_labels_use_seconds_then_whole_minutes() {
        assert_eq!(
            format_seek_strip_range_value(crate::settings::VideoSeekStripMode::Thumbnails, 0.1,),
            "0.1 秒"
        );
        assert_eq!(
            format_seek_strip_range_value(crate::settings::VideoSeekStripMode::Thumbnails, 15.0,),
            "15 秒"
        );
        assert_eq!(
            format_seek_strip_range_value(crate::settings::VideoSeekStripMode::Waveform, 180.0,),
            "3 分"
        );
        assert_eq!(
            format_seek_strip_range_value(crate::settings::VideoSeekStripMode::Waveform, 10_800.0,),
            "180 分"
        );
    }

    #[test]
    fn window_computation_clamps_to_axis_and_reports_initial_range() {
        let window = compute_strip_window(0.25, 5, StripLookahead::new(0, 2), 20, None);
        assert_eq!(window.ready, Some(range(0, 4)));
        assert_eq!(window.new_ranges, vec![range(0, 4)]);

        let tail = compute_strip_window(19.0, 5, StripLookahead::new(2, 0), 20, None);
        assert_eq!(tail.ready, Some(range(14, 19)));
    }

    #[test]
    fn fractional_center_includes_every_partially_visible_cell() {
        let window = compute_strip_window(8.9, 5, StripLookahead::default(), 30, None);
        assert_eq!(window.ready, Some(range(6, 11)));
    }

    #[test]
    fn window_reuse_reports_only_new_ranges() {
        let forward = StripLookahead::new(0, 2);
        let first = compute_strip_window(8.0, 5, forward, 30, None);
        assert_eq!(first.ready, Some(range(5, 12)));

        let shifted = compute_strip_window(10.0, 5, forward, 30, first.ready.as_ref());
        assert_eq!(shifted.ready, Some(range(7, 14)));
        assert_eq!(shifted.new_ranges, vec![range(13, 14)]);

        let contained = compute_strip_window(
            10.0,
            3,
            StripLookahead::default(),
            30,
            shifted.ready.as_ref(),
        );
        assert_eq!(contained.ready, Some(range(8, 11)));
        assert!(contained.new_ranges.is_empty());

        let disjoint = compute_strip_window(
            24.0,
            3,
            StripLookahead::default(),
            30,
            contained.ready.as_ref(),
        );
        assert_eq!(disjoint.new_ranges, vec![range(22, 25)]);
    }

    #[test]
    fn follow_playhead_is_rate_limited_and_drag_detaches_it() {
        let base = SeekStripFollowContext {
            playing: true,
            drag_active: false,
            elapsed_since_recenter: Some(SEEK_STRIP_FOLLOW_INTERVAL),
            current_time_secs: Some(12.0),
            playhead_time_secs: 12.5,
        };
        assert_eq!(decide_follow_playhead_recenter(base), Some(12.5));
        assert_eq!(
            decide_follow_playhead_recenter(SeekStripFollowContext {
                elapsed_since_recenter: Some(SEEK_STRIP_FOLLOW_INTERVAL - Duration::from_millis(1),),
                ..base
            }),
            None
        );
        assert_eq!(
            decide_follow_playhead_recenter(SeekStripFollowContext {
                drag_active: true,
                ..base
            }),
            None
        );
        assert_eq!(
            decide_follow_playhead_recenter(SeekStripFollowContext {
                playing: false,
                ..base
            }),
            None
        );
    }

    #[test]
    fn follow_playhead_skips_sub_display_motion_but_reacts_after_threshold() {
        let context = |playhead_time_secs| SeekStripFollowContext {
            playing: true,
            drag_active: false,
            elapsed_since_recenter: None,
            current_time_secs: Some(20.0),
            playhead_time_secs,
        };
        assert_eq!(decide_follow_playhead_recenter(context(20.039)), None);
        assert_eq!(
            decide_follow_playhead_recenter(context(20.041)),
            Some(20.041)
        );
    }

    #[test]
    fn small_upward_dominant_gesture_remains_undecided() {
        let mut gesture = SeekRowGesture::new(pos2(100.0, 100.0));
        assert_eq!(
            gesture.update(pos2(103.0, 90.0)),
            SeekRowDecision::Undecided
        );
        assert!(matches!(gesture, SeekRowGesture::Undecided { .. }));
    }

    #[test]
    fn upward_vertical_gesture_opens_strip_and_never_redecides() {
        let mut gesture = SeekRowGesture::new(pos2(100.0, 100.0));
        assert_eq!(
            gesture.update(pos2(105.0, 70.0)),
            SeekRowDecision::OpenStrip
        );
        assert_eq!(
            gesture.update(pos2(160.0, 100.0)),
            SeekRowDecision::OpenStrip
        );
        assert!(matches!(gesture, SeekRowGesture::OpenStrip { .. }));
    }

    #[test]
    fn horizontal_gesture_scrubs_and_never_redecides() {
        let mut gesture = SeekRowGesture::new(pos2(100.0, 100.0));
        assert_eq!(gesture.update(pos2(110.0, 98.0)), SeekRowDecision::Scrub);
        assert_eq!(gesture.update(pos2(100.0, 60.0)), SeekRowDecision::Scrub);
        assert!(matches!(gesture, SeekRowGesture::Scrub { .. }));
    }

    #[test]
    fn exactly_flat_movement_scrubs_immediately() {
        let mut gesture = SeekRowGesture::new(pos2(100.0, 100.0));
        assert_eq!(gesture.update(pos2(110.0, 100.0)), SeekRowDecision::Scrub);
    }

    #[test]
    fn pending_upward_gesture_can_turn_horizontal_and_scrub() {
        let mut gesture = SeekRowGesture::new(pos2(100.0, 100.0));
        assert_eq!(
            gesture.update(pos2(102.0, 90.0)),
            SeekRowDecision::Undecided
        );
        assert_eq!(gesture.update(pos2(110.0, 95.0)), SeekRowDecision::Scrub);
        assert_eq!(gesture.update(pos2(100.0, 60.0)), SeekRowDecision::Scrub);
    }

    #[test]
    fn equal_diagonal_gesture_is_scrub() {
        let mut gesture = SeekRowGesture::new(pos2(100.0, 100.0));
        assert_eq!(gesture.update(pos2(75.0, 75.0)), SeekRowDecision::Scrub);
    }

    #[test]
    fn downward_gesture_is_scrub() {
        let mut gesture = SeekRowGesture::new(pos2(100.0, 100.0));
        assert_eq!(gesture.update(pos2(100.0, 125.0)), SeekRowDecision::Scrub);
    }

    #[test]
    fn open_policy_requires_a_ready_exclusive_video_surface() {
        let ready = SeekStripOpenContext {
            has_video: true,
            duration_secs: 120.0,
            tile_mode_open: false,
            audio_only: false,
            hud_dimmed: false,
        };
        assert!(seek_strip_may_open(ready));
        assert!(!seek_strip_may_open(SeekStripOpenContext {
            tile_mode_open: true,
            ..ready
        }));
        assert!(!seek_strip_may_open(SeekStripOpenContext {
            audio_only: true,
            ..ready
        }));
        assert!(!seek_strip_may_open(SeekStripOpenContext {
            hud_dimmed: true,
            ..ready
        }));
        assert!(!seek_strip_may_open(SeekStripOpenContext {
            duration_secs: 0.0,
            ..ready
        }));
        assert!(!seek_strip_may_open(SeekStripOpenContext {
            duration_secs: f64::INFINITY,
            ..ready
        }));
        assert_eq!(
            video_position_controls_notice(true, 0.0),
            Some(UNKNOWN_VIDEO_DURATION_NOTICE)
        );
        assert_eq!(video_position_controls_notice(true, 120.0), None);
        assert_eq!(video_position_controls_notice(false, 0.0), None);
    }

    #[test]
    fn strip_and_tile_surface_transitions_are_mutually_exclusive() {
        let opened = decide_seek_strip_surface(
            SeekStripSurface::Neither,
            SeekStripSurfaceIntent::OpenStrip { may_open: true },
        );
        assert_eq!(opened, SeekStripSurface::Strip);
        assert_eq!(
            decide_seek_strip_surface(opened, SeekStripSurfaceIntent::ToggleTile),
            SeekStripSurface::Tile
        );
        assert_eq!(
            decide_seek_strip_surface(
                SeekStripSurface::Tile,
                SeekStripSurfaceIntent::OpenStrip { may_open: true },
            ),
            SeekStripSurface::Tile
        );
    }

    /// 宣言されている close cause 全部。増やしたらここへ足す。
    const ALL_CLOSE_CAUSES: [SeekStripCloseCause; 7] = [
        SeekStripCloseCause::Toggle,
        SeekStripCloseCause::DownwardDrag,
        SeekStripCloseCause::Escape,
        SeekStripCloseCause::VideoChanged,
        SeekStripCloseCause::FullscreenExit,
        SeekStripCloseCause::TileModeOpened,
        SeekStripCloseCause::Unavailable,
    ];

    #[test]
    fn every_declared_close_cause_closes_an_open_strip() {
        for cause in ALL_CLOSE_CAUSES {
            assert_eq!(
                decide_seek_strip_surface(
                    SeekStripSurface::Strip,
                    SeekStripSurfaceIntent::CloseStrip(cause),
                ),
                SeekStripSurface::Neither
            );
        }
    }

    /// 選択を消すのは利用者が閉じたときだけ。**HUD が勝手に隠れたのは閉じたことではない。**
    ///
    /// 期待値は `match` で書く。網羅が要るので、close cause を増やしたら**ここで
    /// 決めないとコンパイルが通らない**。
    #[test]
    fn only_the_user_retracts_the_remembered_strip_choice() {
        /// `(固定していない, 固定している)`。
        const fn expected(cause: SeekStripCloseCause) -> (bool, bool) {
            match cause {
                // 利用者が閉じた。固定していても外す (`close_video_seek_strip` が固定も解く)。
                SeekStripCloseCause::Toggle
                | SeekStripCloseCause::DownwardDrag
                | SeekStripCloseCause::Escape => (true, true),
                // もう一方の面を明示的に開いた。復帰は tile 側の仕組みが持つ。
                SeekStripCloseCause::TileModeOpened => (true, false),
                // 利用者は何も閉じていない。選択は残す (§1.146)。
                SeekStripCloseCause::Unavailable
                | SeekStripCloseCause::VideoChanged
                | SeekStripCloseCause::FullscreenExit => (false, false),
            }
        }

        for cause in ALL_CLOSE_CAUSES {
            let (unpinned, pinned) = expected(cause);
            assert_eq!(
                cause.clears_persisted_state(false),
                unpinned,
                "固定していないときの {cause:?}"
            );
            assert_eq!(
                cause.clears_persisted_state(true),
                pinned,
                "固定しているときの {cause:?}"
            );
        }
    }

    /// 同じ動画を見続けている境界では、解析済みの粗い波形を手放さない。
    #[test]
    fn only_leaving_the_video_gives_up_the_analysis() {
        const fn expected(cause: SeekStripCloseCause) -> bool {
            match cause {
                SeekStripCloseCause::VideoChanged | SeekStripCloseCause::FullscreenExit => false,
                SeekStripCloseCause::Toggle
                | SeekStripCloseCause::DownwardDrag
                | SeekStripCloseCause::Escape
                | SeekStripCloseCause::TileModeOpened
                | SeekStripCloseCause::Unavailable => true,
            }
        }

        for cause in ALL_CLOSE_CAUSES {
            assert_eq!(
                cause.keeps_viewing_the_same_video(),
                expected(cause),
                "{cause:?}"
            );
        }
    }

    #[test]
    fn drag_mapping_is_continuous_and_leaves_axis_overscroll_unclamped() {
        assert_close(center_index_after_drag(10.5, 75.0, 150.0), 10.0);
        assert_close(center_index_after_drag(0.0, 300.0, 150.0), -2.0);
        assert_close(center_index_at_pointer(4.25, 400.0, 250.0, 150.0), 5.25);
        assert!(strip_drag_closes_downward(
            eframe::egui::pos2(300.0, 472.0),
            eframe::egui::pos2(308.0, 500.0),
            490.0
        ));
        assert!(!strip_drag_closes_downward(
            eframe::egui::pos2(300.0, 472.0),
            eframe::egui::pos2(330.0, 500.0),
            490.0
        ));
    }

    #[test]
    fn left_aligned_cell_x_and_pointer_hit_test_round_trip() {
        let center_index = 4.25;
        let marker_x = 250.0;
        let cell_width = 150.0;
        let cell_count = 12;

        for index in [0, 4, 5, 11] {
            let left_x = x_for_center_index(index as f64, center_index, marker_x, cell_width)
                .expect("finite cell left edge");
            assert_close(
                center_index_at_pointer(center_index, left_x, marker_x, cell_width),
                index as f64,
            );
            assert_eq!(
                cell_index_at_pointer(
                    center_index,
                    left_x + cell_width * 0.75,
                    marker_x,
                    cell_width,
                    cell_count,
                ),
                Some(index),
            );
        }

        let boundary_x =
            x_for_center_index(5.0, center_index, marker_x, cell_width).expect("boundary");
        assert_eq!(
            cell_index_at_pointer(center_index, boundary_x, marker_x, cell_width, cell_count,),
            Some(5),
            "the exact boundary belongs to the cell that starts there",
        );
    }

    #[test]
    fn one_drag_accumulates_from_press_and_advances_monotonically() {
        let origin = SeekStripDragOrigin::new(
            SeekStripCenter::Thumbnails { center_index: 10.0 },
            eframe::egui::pos2(600.0, 100.0),
            100.0,
            1_000.0,
            60.0,
            500.0,
        )
        .expect("valid thumbnail metric");
        let centers = [590.0, 570.0, 535.0, 500.0].map(|pointer_x| {
            let SeekStripCenter::Thumbnails { center_index } =
                seek_strip_center_at_drag_pointer(origin, eframe::egui::pos2(pointer_x, 100.0))
                    .expect("finite drag")
            else {
                panic!("thumbnail origin must stay on the thumbnail axis");
            };
            center_index
        });
        for (actual, expected) in centers.into_iter().zip([10.1, 10.3, 10.65, 11.0]) {
            assert!((actual - expected).abs() < 1.0e-6);
        }
        assert!(centers.windows(2).all(|pair| pair[0] < pair[1]));

        let release = seek_strip_center_at_drag_pointer(origin, eframe::egui::pos2(500.0, 100.0));
        assert_eq!(
            release,
            Some(SeekStripCenter::Thumbnails { center_index: 11.0 })
        );

        let waveform_origin = SeekStripDragOrigin::new(
            SeekStripCenter::Waveform {
                center_time_secs: 90.0,
            },
            eframe::egui::pos2(600.0, 100.0),
            100.0,
            1_000.0,
            60.0,
            500.0,
        )
        .expect("valid waveform metric");
        let waveform_centers = [590.0, 570.0, 535.0, 500.0].map(|pointer_x| {
            let SeekStripCenter::Waveform { center_time_secs } = seek_strip_center_at_drag_pointer(
                waveform_origin,
                eframe::egui::pos2(pointer_x, 100.0),
            )
            .expect("finite drag") else {
                panic!("waveform origin must stay on the waveform axis");
            };
            center_time_secs
        });
        assert!(waveform_centers.windows(2).all(|pair| pair[0] < pair[1]));
        assert!((waveform_centers[3] - 96.0).abs() < 1.0e-6);
    }

    #[test]
    fn drag_uses_press_metric_when_height_or_viewport_changes_mid_gesture() {
        let thumbnail = SeekStripDragOrigin::new(
            SeekStripCenter::Thumbnails { center_index: 10.0 },
            eframe::egui::pos2(600.0, 100.0),
            100.0,
            1_000.0,
            60.0,
            500.0,
        )
        .unwrap();
        assert_eq!(
            seek_strip_center_at_drag_pointer(thumbnail, eframe::egui::pos2(500.0, 100.0)),
            Some(SeekStripCenter::Thumbnails { center_index: 11.0 })
        );

        let waveform = SeekStripDragOrigin::new(
            SeekStripCenter::Waveform {
                center_time_secs: 90.0,
            },
            eframe::egui::pos2(600.0, 100.0),
            100.0,
            1_000.0,
            60.0,
            500.0,
        )
        .unwrap();
        let Some(SeekStripCenter::Waveform { center_time_secs }) =
            seek_strip_center_at_drag_pointer(waveform, eframe::egui::pos2(500.0, 100.0))
        else {
            panic!("waveform drag must remain on its press-time axis");
        };
        assert!((center_time_secs - 96.0).abs() < 1.0e-6);
    }

    #[test]
    fn waveform_drag_is_time_linear_for_the_named_span() {
        assert_close(waveform_center_after_drag(90.0, 300.0, 1_200.0, 60.0), 75.0);
        assert_close(
            waveform_time_at_pointer(90.0, 900.0, 600.0, 1_200.0, 60.0),
            105.0,
        );
    }

    #[test]
    fn switching_modes_preserves_the_time_under_the_center_marker() {
        let axis = keyframe_axis(&[0.0, 5.0, 20.0, 50.0], &[0, 1, 2, 3]);
        let thumbnails = SeekStripCenter::Thumbnails { center_index: 1.5 };
        let waveform = switch_seek_strip_center(
            thumbnails,
            crate::settings::VideoSeekStripMode::Waveform,
            Some(&axis),
        )
        .unwrap();
        assert_close(waveform.time_secs(None), 12.5);

        let round_trip = switch_seek_strip_center(
            waveform,
            crate::settings::VideoSeekStripMode::Thumbnails,
            Some(&axis),
        )
        .unwrap();
        assert_close(round_trip.time_secs(Some(&axis)), 12.5);
    }

    #[test]
    fn repaint_polling_stops_when_visible_cells_are_settled_and_drag_is_idle() {
        assert!(!seek_strip_needs_repaint(SeekStripRepaintContext::default()));
        assert!(seek_strip_needs_repaint(SeekStripRepaintContext {
            visible_cells_pending: true,
            drag_active: false,
        }));
        assert!(seek_strip_needs_repaint(SeekStripRepaintContext {
            visible_cells_pending: false,
            drag_active: true,
        }));
    }

    #[test]
    fn rebuilding_minimum_gap_preserves_full_index_and_changes_only_adoption() {
        let axis = keyframe_axis(&[0.0, 1.0, 2.1, 4.5], &[0, 1, 2, 3]);
        let rebuilt = axis.with_minimum_gap(2.0);
        assert_eq!(
            rebuilt,
            StripAxis::KeyframeIndex {
                keyframes: vec![0.0, 1.0, 2.1, 4.5],
                adopted: vec![0, 2, 3],
                duration_secs: 4.5,
            }
        );
    }
    /// 実機報告 2026-08-26: ストリップが動画の終わりまで届かない動画があった。数値は
    /// `アカリがやってきたぞっ` のもの。最後のキーフレーム 294.795 秒は直前の採用 283.083 秒
    /// から 11.7 秒しか離れておらず、15 秒の間引きで落ちて末尾 18 秒が空いていた。
    #[test]
    fn the_last_keyframe_is_always_adopted() {
        let keyframes = vec![0.0, 15.5, 31.0, 283.083, 294.795];
        let adopted = thin_keyframes(&keyframes, 15.0);
        assert_eq!(
            adopted.last(),
            Some(&(keyframes.len() - 1)),
            "間隔に満たなくても最後のキーフレームは採る"
        );
        assert_eq!(adopted, vec![0, 1, 2, 3, 4]);

        // 既に最後を採っているなら二重に入れない。
        let already = thin_keyframes(&[0.0, 20.0, 40.0], 15.0);
        assert_eq!(already, vec![0, 1, 2]);

        // 1 枚しかない場合も壊れない。
        assert_eq!(thin_keyframes(&[7.0], 15.0), vec![0]);
    }

    /// 実機報告 2026-08-26: 画像間隔を変えてもストリップの一覧が変わらない動画があった。
    /// 索引が不完全で格子軸へ落ちた場合、`with_minimum_gap` が格子には何もしていなかった。
    /// 数値は報告された mp4 のもの (172.7 秒、尺由来の下限は 1 秒)。
    #[test]
    fn changing_the_interval_rebuilds_the_time_grid_too() {
        let grid = StripAxis::TimeGrid {
            interval_secs: 1.0,
            fallback_interval_secs: 1.0,
            duration_secs: 172.733,
        };
        assert_eq!(grid.cell_count(), 173);

        let coarser = grid.with_minimum_gap(15.0);
        assert_eq!(coarser.cell_count(), 12, "15 秒にしたら 12 セルになる");
        assert_eq!(coarser.cell(1), Some(15.0));

        // 元へ戻せる: 尺由来の下限は軸が保持しているので、細かい側へも作り直せる。
        let back = coarser.with_minimum_gap(1.0);
        assert_eq!(back.cell_count(), 173);

        // 上限保護の下限は越えない。
        let capped = StripAxis::TimeGrid {
            interval_secs: 30.0,
            fallback_interval_secs: 30.0,
            duration_secs: 3600.0,
        };
        assert_eq!(capped.with_minimum_gap(0.5).cell_count(), 120);
    }
}
