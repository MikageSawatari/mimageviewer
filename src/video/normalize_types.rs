//! 音量ノーマライズ機能で video / app / native_presenter の各層が共有する POD 型。
//!
//! ## 配置理由
//! `NormalizeUiState` 等を `src/app/normalize.rs` に置くと、native_presenter から
//! 参照する際に video → app の依存逆転が発生する。共有 POD 型は video 層に置き、
//! app 層 (`src/app/normalize.rs`) には worker handle や mpsc rx 等の制御専用構造体
//! (`PlaybackPreparation / NormalizeScan`) のみを置く。
//!
//! ## 設計方針
//! - 全て `Clone + Copy + Debug + PartialEq + Send + Sync + 'static` の軽量 POD
//! - mpsc / Arc 等で multi-thread 経由しても安全
//! - 状態判定は **enum で行う** (gain 値ではない、Codex P1 review 反映)。
//!   理由: -14 LUFS 近辺の動画は `gain_db = 0.0` = `gain = 1.0` で測定済みになるため、
//!   gain 値だけでは「未測定」と「測定済みで補正不要」が区別できない。

/// ノーマライズボタンの 5 状態。
///
/// 動画 1 本ごと (= fs_idx ごと) に App 側 `normalize_ui_states: HashMap<usize, _>`
/// で持つ。`Off` 以外はグローバル設定 ON が前提。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NormalizeUiState {
    /// グローバル設定が OFF、または現在トラックの表示状態が未取得。
    Off,
    /// グローバル ON + DB ヒットで gain を適用済み。ボタンは強調色 (黄)。
    OnApplied {
        /// 適用中のゲイン (dB)。表示用 (0 dB ぴったりもありうる)。
        gain_db: f32,
    },
    /// 長尺動画の先頭側だけで仮 gain を適用済み。最終 scan はバックグラウンド継続中。
    /// DB には保存せず、確定値が届いたら `OnApplied` に遷移する。
    ProvisionalApplied {
        /// 適用中の仮ゲイン (dB)。表示用。
        gain_db: f32,
    },
    /// グローバル ON + DB ミス。gain は 1.0 (素通し) のまま、ボタンはオレンジ点滅。
    OnUnmeasured,
    /// スキャン中の一時状態。ボタンは disable。ESC でキャンセル可。
    Scanning,
}

impl NormalizeUiState {
    pub fn modal_active(self) -> bool {
        matches!(self, Self::Scanning)
    }

    /// 現在プレイヤーに適用中のゲイン (dB)。適用していない状態 (Off / Scanning / Unmeasured) は
    /// 0.0 (= 等倍)。スペクトラム鍵盤の明るさ反映などに使う。
    pub fn applied_gain_db(self) -> f32 {
        match self {
            NormalizeUiState::OnApplied { gain_db }
            | NormalizeUiState::ProvisionalApplied { gain_db } => gain_db,
            _ => 0.0,
        }
    }
}

impl Default for NormalizeUiState {
    fn default() -> Self {
        Self::Off
    }
}

/// スキャン進捗の即時 snapshot。App 側の atomic 構造体から `update` 毎に作られて
/// native overlay に渡される。
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct NormalizeProgressSnapshot {
    pub pts_processed_ms: u64,
    pub duration_ms: u64,
    /// ライブストリーム / duration 不明動画では true (= 進捗バーではなくスピナー表示)。
    pub indeterminate: bool,
    pub stem: bool,
}

/// native overlay にまとめて渡す状態。`SetNormalizeOverlayState` command で送る。
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct NormalizeOverlayState {
    pub ui_state: NormalizeUiState,
    pub popup: NormPopupState,
    /// `Scanning` 中のみ Some。それ以外では None。
    pub progress: Option<NormalizeProgressSnapshot>,
}

/// State of the selected audio track relevant to the normalization controls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum NormTrackState {
    #[default]
    Off,
    Measuring,
    Unmeasured,
    Short,
    Range(f64),
    Failed,
    Missing,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct NormPopupState {
    pub enabled: bool,
    pub level: u32,
    pub track: NormTrackState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormPopupAction {
    Enable,
    Disable,
    SetLevel(u32),
    Measure,
}

impl NormPopupState {
    /// Button description follows the setting even while a lookup is pending.
    pub(crate) fn button_tooltip(
        self,
        state: NormalizeUiState,
        video: bool,
        shortcut: Option<&str>,
    ) -> String {
        let mut text = if !self.enabled {
            "音量ノーマライズ オフ。クリックでオンにして設定".to_owned()
        } else {
            let value = match state {
                NormalizeUiState::OnApplied { gain_db } => format!("{gain_db:+.1} dB"),
                NormalizeUiState::ProvisionalApplied { gain_db } => {
                    format!("仮の値 {gain_db:+.1} dB")
                }
                _ => "未測定".to_owned(),
            };
            format!(
                "音量ノーマライズ オン ({})。クリックで設定",
                value.replace('-', "−")
            )
        };
        if video && self.enabled {
            text.push_str("。右クリックでオフ");
        }
        crate::keymap::format_shortcut_label(&text, shortcut)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_toggle_1377_tooltip_follows_binding_on_both_huds() {
        let action = crate::keymap::KeyAction::VideoNormalizeToggle;
        let assigned = crate::keymap::Keymap::from_ini_str(
            "[FsVideo]\nVideoNormalizeToggle = Ctrl+Alt+Left\n",
        );
        let unassigned =
            crate::keymap::Keymap::from_ini_str("[FsVideo]\nVideoNormalizeToggle = none\n");
        for video in [false, true] {
            for enabled in [false, true] {
                let popup = NormPopupState {
                    enabled,
                    ..Default::default()
                };
                let state = NormalizeUiState::OnApplied { gain_db: -1.9 };
                let expected = match (enabled, video) {
                    (false, _) => "音量ノーマライズ オフ。クリックでオンにして設定",
                    (true, false) => "音量ノーマライズ オン (−1.9 dB)。クリックで設定",
                    (true, true) => {
                        "音量ノーマライズ オン (−1.9 dB)。クリックで設定。右クリックでオフ"
                    }
                };
                assert_eq!(
                    popup.button_tooltip(
                        state,
                        video,
                        unassigned.ui_chord_label(action).as_deref(),
                    ),
                    expected,
                );
                let shortcut = assigned.ui_chord_label(action).unwrap();
                assert_eq!(
                    popup.button_tooltip(state, video, Some(&shortcut)),
                    crate::keymap::format_shortcut_label(expected, Some(&shortcut)),
                );
            }
        }
    }

    #[test]
    fn norm_popup_1377_tooltip_uses_setting_while_lookup_is_pending() {
        let state = NormPopupState {
            enabled: true,
            ..Default::default()
        };
        assert_eq!(
            state.button_tooltip(NormalizeUiState::Off, false, None),
            "音量ノーマライズ オン (未測定)。クリックで設定"
        );
        assert_eq!(
            state.button_tooltip(NormalizeUiState::OnApplied { gain_db: -1.9 }, false, None),
            "音量ノーマライズ オン (−1.9 dB)。クリックで設定"
        );
        assert_eq!(
            state.button_tooltip(
                NormalizeUiState::ProvisionalApplied { gain_db: -1.9 },
                false,
                None,
            ),
            "音量ノーマライズ オン (仮の値 −1.9 dB)。クリックで設定"
        );
        assert_eq!(
            state.button_tooltip(NormalizeUiState::OnApplied { gain_db: 0.5 }, true, None),
            "音量ノーマライズ オン (+0.5 dB)。クリックで設定。右クリックでオフ"
        );
        assert_eq!(
            NormPopupState::default().button_tooltip(NormalizeUiState::Off, true, None),
            "音量ノーマライズ オフ。クリックでオンにして設定"
        );
    }
}

/// 最終値と仮値に共通するゲイン測定値。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalizeResult {
    /// 適用すべきゲイン (dB)。`±24dB` にクランプ済み + true_peak 制限済み。
    pub gain_db: f32,
    /// 元動画の integrated LUFS (BS.1770-4)。
    pub integrated_lufs: f32,
    /// 元動画の true peak (dBTP)。
    pub true_peak_db: f32,
    /// スキャン時のターゲット (LUFS の千分の一単位、整数)。
    /// DB の主キー条件に含まれるため、Settings 経由で値を変えると別エントリ扱いになる。
    pub target_lufs_milli: i32,
}

/// Completed loudness scan only. Provisional gains use NormalizeResult alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalizeMeasurement {
    pub result: NormalizeResult,
    pub range: Option<NormalizeRange>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormalizeRange {
    pub lra_lu: f64,
    pub audio_duration_secs: f64,
}

impl NormalizeMeasurement {
    pub fn without_range(result: NormalizeResult) -> Self {
        Self {
            result,
            range: None,
        }
    }
}
