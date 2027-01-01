use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::ui_helpers::HoverTipExt;
use crate::video::normalize_types::{NormPopupAction, NormPopupState, NormTrackState};

use super::{
    NativeBookmarkTitleEdit, NativeBulkBookmarkDialog, NativeFrameStepHold, NativeOverlayCommand,
    NativeOverlayJumpEntry, NativeOverlayMetadata, NativeOverlayNavigationPreview,
    NativeOverlayPerfSample, NativeOverlayPerfSnapshot, NativeOverlayRingGuide,
    NativeOverlayRingPicker, NativeOverlayShortcutHelp, NativeOverlayShortcutLabels,
    NativeOverlayTagDef, NativeOverlayThumbnail, NativeOverlayTileOverlay,
    NativeOverlayTimelineMarker, NativeOverlayTimelineMarkerKind, NativeOverlayToast,
    NativeOverlayVst3ChainSlot, NativeOverlayVst3Panel, NativeOverlayVst3Slot,
    NativeOverlayVst3SlotState,
};

const NATIVE_VST3_EFFECTS_NOTE_HEIGHT: f32 = 22.0;

const NATIVE_PERF_GRAPH_SECS: f32 = 6.0;
const NATIVE_PERF_AV_OFFSET_NORMAL_MS: f32 = 100.0;
const NATIVE_PERF_AV_OFFSET_SEVERE_MS: f32 = 500.0;

pub(super) fn native_label_with_shortcut(label: &str, shortcut: Option<&str>) -> String {
    crate::keymap::format_shortcut_label(label, shortcut)
}

pub(super) fn native_joined_shortcuts(shortcuts: &[Option<&str>]) -> Option<String> {
    let labels = shortcuts
        .iter()
        .flatten()
        .map(|label| label.trim())
        .filter(|label| !label.is_empty())
        .collect::<Vec<_>>();
    (!labels.is_empty()).then(|| labels.join(" / "))
}

pub(super) fn draw_native_perf_overlay(
    ctx: &egui::Context,
    overlay_width_points: f32,
    _overlay_height_points: f32,
    history: &[NativeOverlayPerfSample],
    latest: NativeOverlayPerfSnapshot,
    origin: egui::Pos2,
) {
    egui::Area::new(egui::Id::unique("native_video_perf_overlay"))
        .order(egui::Order::Middle)
        .fixed_pos(origin)
        .show(ctx, |ui| {
            let width = overlay_width_points.min(460.0).max(300.0);
            let panel_rect =
                egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(width, 158.0));
            ui.set_min_size(panel_rect.size());
            crate::cvd_sim::add_indicator_obstacle(ctx, panel_rect);
            let painter = ui.painter().clone();
            painter.rect_filled(
                panel_rect,
                5.0,
                egui::Color32::from_rgba_unmultiplied(8, 10, 14, 218),
            );
            painter.rect_stroke(
                panel_rect,
                5.0,
                egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(255, 255, 255, 42)),
                egui::StrokeKind::Inside,
            );

            let graph = egui::Rect::from_min_max(
                panel_rect.min + egui::vec2(10.0, 48.0),
                panel_rect.max - egui::vec2(10.0, 34.0),
            );
            let display_fps = native_perf_visible_fps(history).unwrap_or(0.0);
            let title = format!(
                "native {:.1} fps  frames {}  GPU {} CPU {}",
                display_fps, latest.presented, latest.gpu, latest.cpu
            );
            painter.text(
                panel_rect.min + egui::vec2(10.0, 9.0),
                egui::Align2::LEFT_TOP,
                title,
                egui::FontId::monospace(12.0),
                egui::Color32::from_rgb(235, 238, 244),
            );
            let warn = if latest.late_drop > 0 || latest.wait_timeout > 0 {
                egui::Color32::from_rgb(255, 112, 112)
            } else {
                egui::Color32::from_rgb(154, 236, 178)
            };
            painter.text(
                panel_rect.min + egui::vec2(panel_rect.width() - 10.0, 9.0),
                egui::Align2::RIGHT_TOP,
                format!("drop {} timeout {}", latest.late_drop, latest.wait_timeout),
                egui::FontId::monospace(12.0),
                warn,
            );
            // ── ヘッダ 2 行目: clock 統計 + A/V offset + audio lead + UNDERRUN ──
            // `A/V` は **体感の音映像差** (av_offset_ms = video_pts − audio_audible_pts) を
            // 主指標とする。当初使っていた `av_drift_ms` (= video_pts − master_clock) は
            // Norm clear バグなど audio が clock から乖離した場面で値が変わらず、
            // 「音と映像がズレているのに数値が動かない」という体感と乖離する。
            // 詳細は `docs/video-architecture.md` の「A/V drift 計装」節参照。
            const LEAD_VISIBLE_MIN_WIDTH: f32 = 380.0;
            const GROUP_GAP: f32 = 24.0; // A/V グループと lead / UNDERRUN グループの間
            let audio_active = latest.audio_active;
            let underrun_active = audio_active && latest.audio_underrun_active;
            let wide_enough_for_status = panel_rect.width() >= LEAD_VISIBLE_MIN_WIDTH;
            let clock_text = if underrun_active && !wide_enough_for_status {
                format!("late {:.1}ms", latest.max_late_ms)
            } else {
                format!(
                    "clock late {:.1}ms  max dt {:.1}ms",
                    latest.max_late_ms, latest.max_interval_ms
                )
            };
            painter.text(
                panel_rect.min + egui::vec2(10.0, 25.0),
                egui::Align2::LEFT_TOP,
                clock_text,
                egui::FontId::monospace(10.0),
                egui::Color32::from_rgb(168, 176, 188),
            );

            // ── 右端の値表示: label + value を分けて描く ──
            //
            // **桁ぶれ問題への対応** (= 2026-05-11):
            // 旧版は `format!("A/V {:>+8.1}ms", v)` の 1 行で右寄せしていたが、mIV の
            // monospace family は `ui_fonts.rs` で先頭に Yu Gothic Medium (proportional)
            // が挿入されているため、leading space と digit の advance 幅が違って
            // 桁数変化のたびにテキスト全体が左右に動いていた。
            //
            // 対策: label 部分と value 部分を **別の painter.text** で描き、value 部分は
            // **固定 right edge** で右寄せする。これで value 文字数が変わっても
            // value の右端 / label の位置は動かない (= 視覚的に「動かない」)。
            // 各 value slot は ~10 char (~70px) で「±9999.9ms」までを含意する余裕。
            const VALUE_SLOT_W: f32 = 70.0; // 約 10 char @ 7px (monospace)
            const LABEL_VALUE_GAP: f32 = 4.0;

            let av_offset_finite = latest.av_offset_ms.is_finite();
            let display_value = if av_offset_finite {
                latest.av_offset_ms
            } else {
                // audio inactive または seek 直後など offset 未確定のときは
                // video pacing drift にフォールバックする。
                latest.av_drift_ms
            };
            let av_color = native_perf_av_value_color(display_value);
            let av_label = if av_offset_finite { "A/V" } else { "vid" };
            // value は padding なし。slot 右端で右寄せ → 文字数変化で左端だけ動く (= label と干渉せず)。
            let av_value_text = format!("{:+.1}ms", display_value);
            let av_value_right = panel_rect.min.x + panel_rect.width() - 10.0;
            let av_value_left = av_value_right - VALUE_SLOT_W;
            let row_y = panel_rect.min.y + 25.0;
            painter.text(
                egui::pos2(av_value_right, row_y),
                egui::Align2::RIGHT_TOP,
                &av_value_text,
                egui::FontId::monospace(10.0),
                av_color,
            );
            // label の右端 = value_slot 左端 - gap (= label の位置は完全に固定)
            painter.text(
                egui::pos2(av_value_left - LABEL_VALUE_GAP, row_y),
                egui::Align2::RIGHT_TOP,
                av_label,
                egui::FontId::monospace(10.0),
                av_color,
            );

            // 右端 2 (A/V の左): audio が master clock より何 ms 先行しているか。
            // 通常 ≈ 0、Norm clear バグ時は +5000ms 級。
            // panel width が狭いと左の「clock late ...」と重なるので、380px 未満は省略。
            //
            // ⚠ レイアウト: label "lead" + value_slot (= A/V と同じ 70px slot)。
            // av_label の左端から GROUP_GAP 左に lead value slot の右端を置く。
            // UNDERRUN は critical warning なので狭幅でも表示し、左の clock 表示を短縮して
            // 重なりを避ける。lead は通常診断値なので狭幅では省略する。
            let show_underrun = underrun_active;
            let show_lead = audio_active && !show_underrun && wide_enough_for_status;
            // av_label の x 位置を保守的に概算 (3 char ≈ 21px)。
            let av_label_left_approx = av_value_left - LABEL_VALUE_GAP - 24.0;
            let status_right = av_label_left_approx - GROUP_GAP;
            if show_lead {
                let lead_value_right = av_label_left_approx - GROUP_GAP;
                let lead_value_left = lead_value_right - VALUE_SLOT_W;
                let lead_value_text = format!("{:+.1}ms", latest.audio_lead_ms);
                let lead_color = if latest.audio_lead_ms.abs() < 50.0 {
                    egui::Color32::from_rgb(168, 176, 188) // グレー (= 通常)
                } else {
                    egui::Color32::from_rgb(255, 152, 60) // 橙 (= clock 乖離)
                };
                painter.text(
                    egui::pos2(lead_value_right, row_y),
                    egui::Align2::RIGHT_TOP,
                    &lead_value_text,
                    egui::FontId::monospace(10.0),
                    lead_color,
                );
                painter.text(
                    egui::pos2(lead_value_left - LABEL_VALUE_GAP, row_y),
                    egui::Align2::RIGHT_TOP,
                    "lead",
                    egui::FontId::monospace(10.0),
                    lead_color,
                );
            }

            // 右側ステータス: UNDERRUN は lead と同じ枠で排他的に描く。
            // 絵文字は使わない (CLAUDE.md 遵守)。
            if show_underrun {
                painter.text(
                    egui::pos2(status_right, row_y),
                    egui::Align2::RIGHT_TOP,
                    "UNDERRUN",
                    egui::FontId::monospace(10.0),
                    egui::Color32::from_rgb(255, 95, 95),
                );
            }

            painter.rect_filled(
                graph,
                2.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 16),
            );
            let expected_ms = native_perf_expected_frame_ms(history);
            let y_max_ms = (expected_ms * 2.0).clamp(8.0, 160.0);
            let y_for_ms = |ms: f32| {
                graph.max.y - (ms.clamp(0.0, y_max_ms) / y_max_ms) * graph.height()
            };
            let grid_lines = [
                (expected_ms * 0.5, format!("{:.1}", expected_ms * 0.5)),
                (expected_ms, format!("{:.1}", expected_ms)),
                (expected_ms * 2.0, format!("{:.0}", expected_ms * 2.0)),
            ];
            for (ms, label) in grid_lines {
                let y = y_for_ms(ms);
                painter.line_segment(
                    [egui::pos2(graph.min.x, y), egui::pos2(graph.max.x, y)],
                    egui::Stroke::new(
                        1.0,
                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 34),
                    ),
                );
                painter.text(
                    egui::pos2(graph.max.x - 2.0, y - 1.0),
                    egui::Align2::RIGHT_BOTTOM,
                    label,
                    egui::FontId::monospace(9.0),
                    egui::Color32::from_rgb(160, 166, 176),
                );
            }

            // ── A/V offset サブトラック用の Y スケール (±200ms 中心) ──
            // graph 中央が offset=0、上端が +200ms、下端が −200ms。
            // Norm clear バグ時は ±5000ms 級になるが、グラフは ±200 で saturate するので
            // 「飽和して上端 / 下端に張り付く」=「異常」のサインとして読める。
            let drift_y_max_ms: f32 = 200.0;
            let drift_center_y = (graph.min.y + graph.max.y) * 0.5;
            let drift_half_h = graph.height() * 0.5;
            let drift_y_for_ms = |ms: f32| {
                let clamped = ms.clamp(-drift_y_max_ms, drift_y_max_ms);
                drift_center_y - (clamped / drift_y_max_ms) * drift_half_h
            };
            // 0ms ライン (= drift センター) を点線で示す。
            {
                let y0 = drift_center_y;
                let dash_w: f32 = 6.0;
                let gap_w: f32 = 4.0;
                let mut x = graph.min.x;
                while x < graph.max.x {
                    let x_end = (x + dash_w).min(graph.max.x);
                    painter.line_segment(
                        [egui::pos2(x, y0), egui::pos2(x_end, y0)],
                        egui::Stroke::new(
                            1.0,
                            egui::Color32::from_rgba_unmultiplied(110, 220, 240, 80),
                        ),
                    );
                    x = x_end + gap_w;
                }
            }

            if let Some(last) = history.last() {
                let now = last.arrival;
                let px_per_sec = graph.width() / NATIVE_PERF_GRAPH_SECS;
                let mut prev_interval = None;
                let mut prev_total = None;
                let mut prev_drift = None;
                let mut last_draw_x = f32::INFINITY;
                let clipped = painter.with_clip_rect(graph);
                for (idx, sample) in history.iter().enumerate() {
                    let age = now.saturating_duration_since(sample.arrival).as_secs_f32();
                    if age > NATIVE_PERF_GRAPH_SECS {
                        continue;
                    }
                    let x = graph.max.x - age * px_per_sec;
                    if native_perf_should_thin_sample(sample, last_draw_x, x, idx, history.len()) {
                        continue;
                    }
                    last_draw_x = x;

                    // underrun 区間は橙色背景帯。赤縦線は frame drop 専用なので、
                    // audio 側の警告は別色で帯として見せる。
                    if native_perf_sample_has_audio_underrun_band(sample) {
                        clipped.line_segment(
                            [egui::pos2(x, graph.min.y), egui::pos2(x, graph.max.y)],
                            egui::Stroke::new(
                                2.0,
                                egui::Color32::from_rgba_unmultiplied(255, 165, 60, 70),
                            ),
                        );
                    }

                    let interval_y = y_for_ms(sample.interval_ms);
                    let total_y = y_for_ms(sample.total_ms);
                    let copy_y = y_for_ms(sample.copy_ms);
                    // サブトラック描画は av_offset (= 体感ズレ) を主とする。audio inactive
                    // または offset 未確定の sample は NaN なので skip (= prev_drift を更新しない)。
                    let drift_value = if sample.av_offset_ms.is_finite() {
                        Some(sample.av_offset_ms)
                    } else {
                        None
                    };
                    let interval_point = egui::pos2(x, interval_y);
                    let total_point = egui::pos2(x, total_y);
                    let drift_point = drift_value.map(|v| egui::pos2(x, drift_y_for_ms(v)));
                    if let Some(prev) = prev_interval {
                        clipped.line_segment(
                            [prev, interval_point],
                            egui::Stroke::new(1.8, egui::Color32::from_rgb(111, 211, 255)),
                        );
                    }
                    if let Some(prev) = prev_total {
                        clipped.line_segment(
                            [prev, total_point],
                            egui::Stroke::new(1.2, egui::Color32::from_rgb(255, 194, 87)),
                        );
                    }
                    if let (Some(prev), Some(curr)) = (prev_drift, drift_point) {
                        // av_offset サブトラック: 薄シアン (interval の濃い水色と区別)。
                        clipped.line_segment(
                            [prev, curr],
                            egui::Stroke::new(
                                1.4,
                                egui::Color32::from_rgba_unmultiplied(180, 240, 250, 200),
                            ),
                        );
                    }
                    clipped.circle_filled(
                        egui::pos2(x, copy_y),
                        1.4,
                        egui::Color32::from_rgb(178, 236, 135),
                    );
                    if native_perf_sample_has_late_drop(sample) {
                        clipped.line_segment(
                            [egui::pos2(x, graph.min.y), egui::pos2(x, graph.max.y)],
                            egui::Stroke::new(1.0, egui::Color32::from_rgb(255, 95, 95)),
                        );
                    }
                    prev_interval = Some(interval_point);
                    prev_total = Some(total_point);
                    if let Some(curr) = drift_point {
                        prev_drift = Some(curr);
                    } else {
                        prev_drift = None;
                    }
                }
            }

            let latest_sample = history.last().copied();
            let interval = latest_sample.map(|s| s.interval_ms).unwrap_or(0.0);
            let total = latest_sample.map(|s| s.total_ms).unwrap_or(0.0);
            let copy = latest_sample.map(|s| s.copy_ms).unwrap_or(0.0);
            let waitable = latest_sample.map(|s| s.present_waitable_ms).unwrap_or(0.0);
            let present = latest_sample.map(|s| s.present_call_ms).unwrap_or(0.0);
            let source = latest_sample.map(|s| s.source_delta_ms).unwrap_or(0.0);
            let footer = format!(
                "dt {:>4.1}  total {:>4.1}  copy {:>4.1}  wait {:>4.1}  present {:>4.1}  src {:>4.1}",
                interval, total, copy, waitable, present, source
            );
            painter.text(
                panel_rect.min + egui::vec2(10.0, 137.0),
                egui::Align2::LEFT_TOP,
                footer,
                egui::FontId::monospace(11.0),
                egui::Color32::from_rgb(212, 216, 224),
            );
        });
}

/// ジャンプ / ブックマークパネル本体 (`draw_native_jump_panel_body`) の描画オプション。
///
/// 動画は全機能 (ピン / チャプター / サムネイル) を出す。音楽ビュー (Inc 5c-A) は
/// **ブックマークのみ** を出すため `show_pins` / `show_chapters` / `show_thumbnails` /
/// `show_pin_button` を false にして同じ本体を共有する。これにより動画↔音声で
/// パネルの見た目・行レイアウト・一括登録ダイアログが同一コードで揃う (Inc 7 の
/// 動画→音声モードで切替前後の視覚ジャンプを防ぐ、docs §5.8)。
pub(crate) struct NativeJumpPanelOptions<'a> {
    /// パネル左上のタイトル ("ジャンプ" / "ブックマーク")。
    pub title: &'a str,
    /// エントリが空のときの案内文。
    pub empty_text: &'a str,
    /// ヘッダのピン留めボタンを出すか (音声は false)。
    pub show_pin_button: bool,
    /// ヘッダの一括登録ボタンを出すか。
    pub show_bulk_button: bool,
    /// ピン留めセクションを出すか (音声は false)。
    pub show_pins: bool,
    /// チャプターセクションを出すか (音声は false)。
    pub show_chapters: bool,
    /// 種別セクション見出し ("ブックマーク" 等) を出すか。音声はブックマークのみで
    /// 見出しが冗長なので false にしてフラットな一覧にする。
    pub show_section_headers: bool,
    /// 行の代表サムネイル列を出すか (音声は false)。
    pub show_thumbnails: bool,
}

/// 動画 native overlay 用のパネルオプション (従来挙動と完全一致)。
const VIDEO_JUMP_PANEL_OPTIONS: NativeJumpPanelOptions<'static> = NativeJumpPanelOptions {
    title: "ジャンプ",
    empty_text: "ピン・ブックマーク・チャプターはまだありません",
    show_pin_button: true,
    show_bulk_button: true,
    show_pins: true,
    show_chapters: true,
    show_section_headers: true,
    show_thumbnails: true,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeVideoLeftPanelTab {
    Jump,
    Transcript,
    Adjustment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeVideoAdjustmentTab {
    ColorTone,
    Filter,
}

#[cfg(test)]
mod transcript_tab_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;
    #[test]
    fn native_transcript_tab_is_always_visible_and_routes_selection() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(640.0, 650.0))
            .build_ui_state(
                |ui, tab| {
                    draw_native_video_left_panel(
                        ui.ctx(),
                        native_jump_panel_rect(650.0, 64.0),
                        0.0,
                        0.0,
                        &[],
                        &HashMap::new(),
                        None,
                        &mut None,
                        &mut None,
                        tab,
                        &crate::transcript_display::TranscriptSnapshot::default(),
                        &mut crate::transcript_panel::TranscriptPanelState::default(),
                        &mut NativeVideoAdjustmentTab::ColorTone,
                        &mut crate::creative_lut::VideoAdjustments::default(),
                        &mut crate::settings::VideoScaleFilter::OsDefault,
                        &mut 0,
                        None,
                        &mut crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
                        &super::super::NativeVideoAnime4kStatus::Waiting,
                        &[],
                        &[],
                        &mut Vec::new(),
                        true,
                        false,
                        false,
                        false,
                        None,
                    );
                },
                NativeVideoLeftPanelTab::Jump,
            );
        harness.run_steps(4);
        for label in ["ジャンプ", "文字起こし", "画像補正"] {
            let rect = harness.get_by_label(label).rect();
            assert!(
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 650.0))
                    .contains_rect(rect)
            );
        }
        harness.get_by_label("文字起こし").click();
        harness.run_steps(2);
        assert_eq!(*harness.state(), NativeVideoLeftPanelTab::Transcript);
        harness.get_by_label("ジャンプ").click();
        harness.run_steps(2);
        assert_eq!(*harness.state(), NativeVideoLeftPanelTab::Jump);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_native_video_left_panel(
    ctx: &egui::Context,
    panel_rect: egui::Rect,
    position_secs: f64,
    marker_selection_position_secs: f64,
    entries: &[NativeOverlayJumpEntry],
    jump_texture_ids: &HashMap<usize, egui::TextureId>,
    shortcut_labels: Option<&NativeOverlayShortcutLabels>,
    bookmark_title_edit: &mut Option<NativeBookmarkTitleEdit>,
    bulk_bookmark_dialog: &mut Option<NativeBulkBookmarkDialog>,
    panel_tab: &mut NativeVideoLeftPanelTab,
    transcript: &crate::transcript_display::TranscriptSnapshot,
    transcript_state: &mut crate::transcript_panel::TranscriptPanelState,
    adjustment_tab: &mut NativeVideoAdjustmentTab,
    adjustments: &mut crate::creative_lut::VideoAdjustments,
    scale_filter: &mut crate::settings::VideoScaleFilter,
    downscale_smoothing_percent: &mut u32,
    scale_outside_note: Option<&str>,
    anime4k_budget: &mut crate::video::anime4k_policy::VideoAnime4kBudgetPreset,
    anime4k_status: &super::NativeVideoAnime4kStatus,
    preset_slots: &[Option<String>],
    creative_luts: &[crate::creative_lut::CreativeLutChoice],
    commands: &mut Vec<NativeOverlayCommand>,
    click_to_show: bool,
    raw_locked: bool,
    effective_locked: bool,
    suppressed: bool,
    painted_rect_out: Option<&mut Option<egui::Rect>>,
) -> bool {
    let click_to_show = click_to_show && !effective_locked;
    let mut close_clicked = false;

    egui::Area::new(egui::Id::unique("native_video_jump_panel"))
        .order(egui::Order::Foreground)
        .fixed_pos(panel_rect.min)
        .show(ctx, |ui| {
            // This fixed panel supplies free.min.x to the overlay's layout. Do
            // not expand it back into that free region as a floating obstacle.
            crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
            ui.set_min_size(panel_rect.size());
            if let Some(out) = painted_rect_out {
                *out = Some(panel_rect);
            }
            let painter = ui.painter().clone();
            painter.rect_filled(
                panel_rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(14, 14, 18, 232),
            );
            painter.line_segment(
                [panel_rect.right_top(), panel_rect.right_bottom()],
                egui::Stroke::new(
                    1.0,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 55),
                ),
            );
            let tab_y = panel_rect.min.y + 6.0;
            let close_reserved = if click_to_show { 60.0 } else { 28.0 };
            let tab_gap = 4.0;
            let tab_width =
                ((panel_rect.width() - 20.0 - close_reserved - tab_gap * 2.0) / 3.0).max(1.0);
            for (index, (tab, label)) in [
                (NativeVideoLeftPanelTab::Jump, "ジャンプ"),
                (NativeVideoLeftPanelTab::Transcript, "文字起こし"),
                (NativeVideoLeftPanelTab::Adjustment, "画像補正"),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(
                        panel_rect.min.x + 10.0 + index as f32 * (tab_width + tab_gap),
                        tab_y,
                    ),
                    egui::vec2(tab_width, 24.0),
                );
                let response = ui.interact(
                    rect,
                    egui::Id::unique(("native_video_left_panel_tab", index)),
                    egui::Sense::click(),
                );
                draw_overlay_button_bg(&painter, rect, response.hovered(), *panel_tab == tab);
                response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    label,
                    egui::FontId::proportional(12.0),
                    if *panel_tab == tab {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::from_gray(190)
                    },
                );
                if response.clicked() {
                    if *panel_tab != tab {
                        transcript_state.reset();
                    }
                    *panel_tab = tab;
                }
            }

            let lock_rect = egui::Rect::from_min_size(
                panel_rect.right_top() + egui::vec2(if click_to_show { -58.0 } else { -30.0 }, 6.0),
                egui::vec2(24.0, 24.0),
            );
            let response = ui.interact(
                lock_rect,
                egui::Id::unique("native_left_lock"),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(ui.painter(), lock_rect, response.hovered(), raw_locked);
            crate::ui_fullscreen::draw_icons::draw_seek_lock_icon(
                ui.painter(),
                lock_rect.center(),
                8.0,
                raw_locked,
            );
            if response
                .on_hover_text(crate::ui_helpers::media_left_panel_lock_hint(
                    raw_locked,
                    suppressed,
                    effective_locked,
                    true,
                ))
                .clicked()
            {
                commands.push(NativeOverlayCommand::ToggleLeftPanelLock);
            }

            let content_rect =
                egui::Rect::from_min_max(panel_rect.min + egui::vec2(0.0, 36.0), panel_rect.max);
            match *panel_tab {
                NativeVideoLeftPanelTab::Transcript => {
                    let inner = content_rect.shrink2(egui::vec2(8.0, 6.0));
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                    child.set_clip_rect(inner);
                    if let Some(target_secs) = crate::transcript_panel::draw_transcript_panel_body(
                        &mut child,
                        transcript,
                        position_secs,
                        transcript_state,
                    ) {
                        commands.push(NativeOverlayCommand::Seek { target_secs });
                    }
                }
                NativeVideoLeftPanelTab::Jump => draw_native_jump_panel_body(
                    ui,
                    content_rect,
                    &VIDEO_JUMP_PANEL_OPTIONS,
                    0.0,
                    position_secs,
                    marker_selection_position_secs,
                    entries,
                    jump_texture_ids,
                    shortcut_labels,
                    bookmark_title_edit,
                    bulk_bookmark_dialog,
                    commands,
                ),
                NativeVideoLeftPanelTab::Adjustment => draw_native_video_adjustment_body(
                    shortcut_labels,
                    ui,
                    content_rect,
                    adjustment_tab,
                    preset_slots,
                    adjustments,
                    scale_filter,
                    downscale_smoothing_percent,
                    scale_outside_note,
                    anime4k_budget,
                    anime4k_status,
                    creative_luts,
                    commands,
                ),
            }
            if click_to_show {
                let close_rect = egui::Rect::from_min_size(
                    panel_rect.right_top() + egui::vec2(-30.0, 6.0),
                    egui::vec2(24.0, 24.0),
                );
                let response = ui.interact(
                    close_rect,
                    egui::Id::unique("native_jump_close"),
                    egui::Sense::click(),
                );
                draw_overlay_button_bg(ui.painter(), close_rect, response.hovered(), false);
                draw_overlay_close_icon(ui.painter(), close_rect);
                close_clicked = response.on_hover_text("左パネルを閉じる").clicked();
            }
        });
    if close_clicked {
        transcript_state.reset();
    }
    close_clicked
}

fn register_native_combo_indicator_obstacle(combo: &egui::InnerResponse<Option<()>>) {
    if combo.inner.is_some() {
        // The vendored ComboBox stores its completed popup Area at button_id.with("popup").
        // Read it only when show_ui drew that popup in this pass, never from old memory.
        let ctx = &combo.response.ctx;
        if let Some(rect) = ctx.memory(|memory| memory.area_rect(combo.response.id.with("popup"))) {
            crate::cvd_sim::add_indicator_obstacle(ctx, rect);
        }
    }
}

fn draw_native_video_adjustment_body(
    shortcut_labels: Option<&NativeOverlayShortcutLabels>,
    ui: &mut egui::Ui,
    rect: egui::Rect,
    tab: &mut NativeVideoAdjustmentTab,
    preset_slots: &[Option<String>],
    adjustments: &mut crate::creative_lut::VideoAdjustments,
    scale_filter: &mut crate::settings::VideoScaleFilter,
    downscale_smoothing_percent: &mut u32,
    scale_outside_note: Option<&str>,
    anime4k_budget: &mut crate::video::anime4k_policy::VideoAnime4kBudgetPreset,
    anime4k_status: &super::NativeVideoAnime4kStatus,
    creative_luts: &[crate::creative_lut::CreativeLutChoice],
    commands: &mut Vec<NativeOverlayCommand>,
) {
    let painter = ui.painter().clone();
    let _ = ui.interact(
        rect,
        egui::Id::unique("native_video_adjustment_panel_bg"),
        egui::Sense::click(),
    );
    let tab_gap = 4.0;
    let tab_width = ((rect.width() - 24.0 - tab_gap) * 0.5).max(80.0);
    for (index, (value, label)) in [
        (NativeVideoAdjustmentTab::ColorTone, "色調"),
        (NativeVideoAdjustmentTab::Filter, "フィルタ"),
    ]
    .into_iter()
    .enumerate()
    {
        let tab_rect = egui::Rect::from_min_size(
            rect.min + egui::vec2(10.0 + index as f32 * (tab_width + tab_gap), 6.0),
            egui::vec2(tab_width, 24.0),
        );
        let response = ui.interact(
            tab_rect,
            egui::Id::unique(("native_video_adjustment_tab", index)),
            egui::Sense::click(),
        );
        draw_overlay_button_bg(&painter, tab_rect, response.hovered(), *tab == value);
        painter.text(
            tab_rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(12.0),
            if *tab == value {
                egui::Color32::WHITE
            } else {
                egui::Color32::from_gray(190)
            },
        );
        if response.clicked() {
            *tab = value;
        }
    }

    let body_rect = egui::Rect::from_min_max(
        rect.min + egui::vec2(10.0, 38.0),
        rect.max - egui::vec2(8.0, 0.0),
    );
    let mut body = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(body_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    let mut changed = false;
    let mut persist = false;
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("native_video_adjustment_scroll")
        .auto_shrink([false; 2])
        .max_height(body_rect.height())
        .show(&mut body, |ui| {
            ui.set_width((body_rect.width() - 12.0).max(120.0));
            match *tab {
                NativeVideoAdjustmentTab::ColorTone => {
                    let defaults = crate::creative_lut::VideoAdjustments::default();
                    video_grade_slider(
                        ui,
                        "明るさ",
                        &mut adjustments.brightness,
                        -100.0..=100.0,
                        defaults.brightness,
                        &mut changed,
                        &mut persist,
                    );
                    video_grade_slider(
                        ui,
                        "コントラスト",
                        &mut adjustments.contrast,
                        -100.0..=100.0,
                        defaults.contrast,
                        &mut changed,
                        &mut persist,
                    );
                    video_grade_slider(
                        ui,
                        "ガンマ",
                        &mut adjustments.gamma,
                        0.2..=5.0,
                        defaults.gamma,
                        &mut changed,
                        &mut persist,
                    );
                    video_grade_slider(
                        ui,
                        "彩度",
                        &mut adjustments.saturation,
                        -100.0..=100.0,
                        defaults.saturation,
                        &mut changed,
                        &mut persist,
                    );
                    video_grade_slider(
                        ui,
                        "色温度",
                        &mut adjustments.temperature,
                        -100.0..=100.0,
                        defaults.temperature,
                        &mut changed,
                        &mut persist,
                    );
                    ui.add_space(6.0);
                    ui.separator();
                    ui.label(egui::RichText::new("レベル補正").strong());
                    let mut black = adjustments.black_point as f32;
                    video_grade_slider(
                        ui,
                        "黒点",
                        &mut black,
                        0.0..=254.0,
                        defaults.black_point as f32,
                        &mut changed,
                        &mut persist,
                    );
                    adjustments.black_point = black.round() as u8;
                    let mut white = adjustments.white_point as f32;
                    video_grade_slider(
                        ui,
                        "白点",
                        &mut white,
                        1.0..=255.0,
                        defaults.white_point as f32,
                        &mut changed,
                        &mut persist,
                    );
                    adjustments.white_point = white.round() as u8;
                    video_grade_slider(
                        ui,
                        "中間点",
                        &mut adjustments.midtone,
                        0.1..=10.0,
                        defaults.midtone,
                        &mut changed,
                        &mut persist,
                    );
                }
                NativeVideoAdjustmentTab::Filter => {
                    let filter_label = ui.label(egui::RichText::new("動画の拡大方法").strong());
                    let previous_filter = *scale_filter;
                    let combo = egui::ComboBox::from_id_salt("native_video_scale_filter")
                        .selected_text(scale_filter.label())
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for filter in crate::settings::VideoScaleFilter::ALL {
                                ui.selectable_value(scale_filter, filter, filter.label());
                            }
                        });
                    register_native_combo_indicator_obstacle(&combo);
                    let _ = combo.response.labelled_by(filter_label.id);
                    if *scale_filter != previous_filter {
                        commands.push(NativeOverlayCommand::RequestVideoScaleSettings {
                            filter: *scale_filter,
                            smoothing_percent: *downscale_smoothing_percent,
                        });
                    }

                    if *scale_filter == crate::settings::VideoScaleFilter::Anime {
                        ui.add_space(6.0);
                        let budget_label = ui.label(egui::RichText::new("品質の余裕").strong());
                        let previous_budget = *anime4k_budget;
                        let combo = egui::ComboBox::from_id_salt("native_video_anime4k_budget")
                            .selected_text(anime4k_budget.label())
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for budget in crate::video::anime4k_policy::VideoAnime4kBudgetPreset::ALL {
                                    ui.selectable_value(anime4k_budget, budget, budget.label());
                                }
                            });
                        register_native_combo_indicator_obstacle(&combo);
                        let _ = combo.response.labelled_by(budget_label.id);
                        if *anime4k_budget != previous_budget {
                            commands.push(NativeOverlayCommand::SetVideoAnime4kBudget {
                                budget: *anime4k_budget,
                            });
                        }
                        ui.add_space(4.0);
                        match anime4k_status {
                            super::NativeVideoAnime4kStatus::Waiting => {
                                ui.label("測定待ち / 現在は「標準」で表示");
                            }
                            super::NativeVideoAnime4kStatus::Measuring { completed, total } => {
                                ui.label(format!("測定中 ({completed}/{total})"));
                                ui.label(egui::RichText::new("測定中は現在の表示を維持します").small().weak());
                            }
                            super::NativeVideoAnime4kStatus::Active { variant, predicted_us, budget_us } => {
                                let predicted_ms = *predicted_us as f64 / 1000.0;
                                if let Some(budget_us) = budget_us {
                                    ui.label(format!("Anime4K {} / 予測 {:.1}ms / 予算 {:.1}ms", variant.label(), predicted_ms, *budget_us as f64 / 1000.0));
                                } else {
                                    ui.label(format!("Anime4K {} / 固定", variant.label()));
                                }
                            }
                            super::NativeVideoAnime4kStatus::Fallback(reason) => {
                                match reason {
                                    crate::video::anime4k_policy::VideoAnime4kFallbackReason::SourceTooLarge { max_pixels, .. } => {
                                        ui.label(crate::ui_helpers::processing_size_outside_note_for("Anime4K", &format!("総画素数 {max_pixels}px 以下")));
                                    }
                                    crate::video::anime4k_policy::VideoAnime4kFallbackReason::MeasuredTooSlow { predicted_us, budget_us } => {
                                        ui.label(format!("Anime4K S / 予測 {:.1}ms / 予算 {:.1}ms", *predicted_us as f64 / 1000.0, *budget_us as f64 / 1000.0));
                                        ui.label("再生の余裕を確保するため「標準」で表示します");
                                    }
                                    crate::video::anime4k_policy::VideoAnime4kFallbackReason::InsufficientVideoMemory { .. } => {
                                        ui.label("必要な余裕を確保できないため「標準」で表示します");
                                    }
                                    crate::video::anime4k_policy::VideoAnime4kFallbackReason::MeasurementUnavailable => {
                                        ui.label("測定結果がないため「標準」で表示します");
                                    }
                                    crate::video::anime4k_policy::VideoAnime4kFallbackReason::MeasurementFailed => {
                                        ui.label("測定できなかったため「標準」で表示します");
                                    }
                                }
                            }
                            super::NativeVideoAnime4kStatus::Failed => {
                                ui.label("測定できなかったため「標準」で表示します");
                            }
                        }
                        if ui
                            .add_enabled(
                                !matches!(anime4k_status, super::NativeVideoAnime4kStatus::Measuring { .. }),
                                egui::Button::new("もう一度測定"),
                            )
                            .clicked()
                        {
                            commands.push(NativeOverlayCommand::RemeasureVideoAnime4k);
                        }
                    }

                    if *scale_filter != crate::settings::VideoScaleFilter::OsDefault {
                        ui.add_space(4.0);
                        let response = ui.add(
                            crate::ui_helpers::PanelSlider::new(
                                downscale_smoothing_percent,
                                crate::settings::DOWNSCALE_SMOOTHING_PERCENT_MIN
                                    ..=crate::settings::DOWNSCALE_SMOOTHING_PERCENT_MAX,
                            ).id_salt("video_downscale_smoothing")
                            .step_by(crate::settings::DOWNSCALE_SMOOTHING_PERCENT_STEP as f64)
                            .suffix("%")
                            .text("縮小時のなめらかさ"),
                        );
                        if response.changed() {
                            *downscale_smoothing_percent =
                                crate::settings::sanitize_downscale_smoothing_percent(
                                    *downscale_smoothing_percent,
                                );
                            commands.push(NativeOverlayCommand::RequestVideoScaleSettings {
                                filter: *scale_filter,
                                smoothing_percent: *downscale_smoothing_percent,
                            });
                        }
                    }
                    if let Some(note) = scale_outside_note {
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(note)
                                .small()
                                .color(egui::Color32::from_rgb(255, 190, 100)),
                        );
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(6.0);
                    let lut_label = ui.label(egui::RichText::new("Creative LUT").strong());
                    ui.label(
                        egui::RichText::new("環境設定 > 表示 > LUT で登録した .cube を適用")
                            .small()
                            .weak(),
                    );
                    let selected_name = adjustments
                        .creative_lut
                        .id
                        .and_then(|id| creative_luts.iter().find(|entry| entry.id == id))
                        .map(|entry| entry.name.as_str())
                        .unwrap_or_else(|| {
                            if adjustments.creative_lut.id.is_some() {
                                "（未登録）"
                            } else {
                                "なし"
                            }
                        });
                    let before = adjustments.creative_lut.id;
                    let combo = egui::ComboBox::from_id_salt("native_video_creative_lut")
                        .selected_text(selected_name)
                        .width(ui.available_width())
                        .height(420.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut adjustments.creative_lut.id, None, "なし");
                            for entry in creative_luts {
                                let label = if entry.builtin {
                                    format!("プリセット: {}", entry.name)
                                } else {
                                    entry.name.clone()
                                };
                                ui.selectable_value(
                                    &mut adjustments.creative_lut.id,
                                    Some(entry.id),
                                    label,
                                )
                                .on_hover_text(&entry.path);
                            }
                        });
                    register_native_combo_indicator_obstacle(&combo);
                    let _ = combo.response.labelled_by(lut_label.id);
                    if adjustments.creative_lut.id != before {
                        changed = true;
                        persist = true;
                    }
                    if let Some(id) = adjustments.creative_lut.id {
                        let strength_label = ui.horizontal(|ui| {
                            let label = ui.label("適用量");
                            if (adjustments.creative_lut.strength - 1.0).abs() > 0.001
                                && ui.small_button("↩").clicked()
                            {
                                adjustments.creative_lut.strength = 1.0;
                                changed = true;
                                persist = true;
                            }
                            label
                        }).inner;
                        let mut percent = adjustments.creative_lut.strength * 100.0;
                        let response =
                            ui.add(crate::ui_helpers::PanelSlider::new(&mut percent, 0.0..=100.0).id_salt("video_lut_strength").reset_to(100.0).accessibility_label("適用量").suffix("%"))
                                .labelled_by(strength_label.id);
                        if response.changed() {
                            adjustments.creative_lut.strength = percent / 100.0;
                            changed = true;
                        }
                        persist |=
                            response.drag_stopped() || (response.changed() && !response.dragged());
                        if let Some(choice) = creative_luts.iter().find(|entry| entry.id == id) {
                            if let Some(error) = choice.error.as_deref() {
                                ui.colored_label(
                                    ui.visuals().error_fg_color,
                                    egui::RichText::new(format!("LUTを読み込めません: {error}"))
                                        .small(),
                                );
                            } else if !choice.loaded {
                                ui.label(egui::RichText::new("LUTを読み込み中…").small().weak());
                            }
                        }
                    }
                }
            }
            ui.add_space(10.0);
            if ui.button("すべてリセット").clicked() {
                *adjustments = crate::creative_lut::VideoAdjustments::default();
                changed = true;
                persist = true;
            }

            ui.add_space(10.0);
            ui.separator();
            ui.label(egui::RichText::new("保存スロット").small().strong());
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("読込").small());
                for slot_idx in 0..10 {
                    let key = crate::adjustment::slot_key_label(slot_idx);
                    let name = preset_slots.get(slot_idx).and_then(Option::as_ref);
                    let response = ui
                        .add_enabled(name.is_some(), egui::Button::new(key.as_str()).small())
                        .on_hover_text(match name {
                            Some(name) => shortcut_labels.and_then(|labels| labels.adjust_slots.get(slot_idx)).and_then(|key| key.as_deref()).map(|key| format!("{name}\n{key} で読み込む")).unwrap_or_else(|| name.to_owned()),
                            None => format!("スロット{key} は空です"),
                        });
                    if response.clicked() {
                        commands.push(NativeOverlayCommand::VideoAdjustLoadSlot { slot_idx });
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("保存").small());
                for slot_idx in 0..10 {
                    let key = crate::adjustment::slot_key_label(slot_idx);
                    let name = preset_slots.get(slot_idx).and_then(Option::as_ref);
                    let response = ui
                        .add(egui::Button::new(key.as_str()).small())
                        .on_hover_text(match name {
                            Some(name) => {
                                format!("現在の動画補正をスロット{key}に保存\n現在: {name}")
                            }
                            None => format!("現在の動画補正をスロット{key}に保存"),
                        });
                    if response.clicked() {
                        commands.push(NativeOverlayCommand::VideoAdjustSaveSlot { slot_idx });
                    }
                }
            });
        });
    adjustments.sanitize();
    if changed || persist {
        commands.push(NativeOverlayCommand::SetVideoAdjustments {
            adjustments: adjustments.clone(),
            persist,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn video_grade_slider(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default: f32,
    changed: &mut bool,
    persist: &mut bool,
) {
    let label_response = ui
        .horizontal(|ui| {
            let label_response = ui.label(label);
            if (*value - default).abs() > 0.001 && ui.small_button("↩").clicked() {
                *value = default;
                *changed = true;
                *persist = true;
            }
            label_response
        })
        .inner;
    let response = ui
        .add(
            crate::ui_helpers::PanelSlider::new(value, range)
                .id_salt(("video_grade", label))
                .reset_to(default)
                .accessibility_label(label),
        )
        .labelled_by(label_response.id);
    *changed |= response.changed();
    *persist |= response.drag_stopped() || (response.changed() && !response.dragged());
}

/// ジャンプ / ブックマークパネルの本体描画 (背景 + ヘッダボタン + スクロール一覧)。
///
/// `panel_rect` は呼び出し側が確定した実 rect (動画は `native_jump_panel_rect`、音楽ビューは
/// 端ホバーの overlay rect)。動画は自前の `egui::Area` の中でこれを呼び、音楽ビューも
/// 同様に Area を作ってから呼ぶ。発行される `NativeOverlayCommand` を、音楽側は music の
/// 実操作へ翻訳するアダプタで受ける (docs §5.8)。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_native_jump_panel_body(
    ui: &mut egui::Ui,
    panel_rect: egui::Rect,
    opts: &NativeJumpPanelOptions,
    header_trailing_reserved: f32,
    position_secs: f64,
    marker_selection_position_secs: f64,
    entries: &[NativeOverlayJumpEntry],
    jump_texture_ids: &HashMap<usize, egui::TextureId>,
    shortcut_labels: Option<&NativeOverlayShortcutLabels>,
    bookmark_title_edit: &mut Option<NativeBookmarkTitleEdit>,
    bulk_bookmark_dialog: &mut Option<NativeBulkBookmarkDialog>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    let rect = panel_rect;
    let painter = ui.painter().clone();
    painter.rect_filled(
        rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(14, 14, 18, 232),
    );
    painter.line_segment(
        [rect.right_top(), rect.right_bottom()],
        egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(255, 255, 255, 55),
        ),
    );
    let _ = ui.interact(
        rect,
        egui::Id::unique("native_video_jump_panel_bg"),
        egui::Sense::click(),
    );
    painter.text(
        rect.min + egui::vec2(10.0, 10.0),
        egui::Align2::LEFT_TOP,
        opts.title,
        egui::FontId::proportional(13.0),
        egui::Color32::from_rgb(238, 238, 238),
    );

    // 一括ブックマーク登録ダイアログを開くボタン。
    // 配置 (実機フィードバック反映 2026-05-26): 左から右に「Pin (- 100pt) →
    // Bookmark (- 68pt) → 一括 Bookmark (- 36pt)」。ユーザー要求: ピン留めを左端、
    // ブックマーク系を右側にまとめる。一括は低頻度なので右端維持。
    if opts.show_bulk_button {
        let bulk_rect = egui::Rect::from_min_size(
            rect.min + egui::vec2(rect.width() - 36.0 - header_trailing_reserved, 6.0),
            egui::vec2(26.0, 24.0),
        );
        let bulk_resp = ui.interact(
            bulk_rect,
            egui::Id::unique("native_jump_bulk_bookmark"),
            egui::Sense::click(),
        );
        draw_overlay_button_bg(&painter, bulk_rect, bulk_resp.hovered(), false);
        draw_overlay_bulk_bookmark_icon(
            &painter,
            bulk_rect.center(),
            7.5,
            egui::Color32::from_rgb(255, 220, 82),
        );
        let bulk_resp = bulk_resp
            .hover_tip_dark("ブックマークを一括登録 (動画コメント等のチャプター形式の貼り付け)");
        if bulk_resp.clicked() && bulk_bookmark_dialog.is_none() {
            *bulk_bookmark_dialog = Some(NativeBulkBookmarkDialog {
                request_focus: true,
                ..Default::default()
            });
        }
    }

    if opts.show_pin_button {
        let pin_rect = egui::Rect::from_min_size(
            rect.min + egui::vec2(rect.width() - 100.0 - header_trailing_reserved, 6.0),
            egui::vec2(26.0, 24.0),
        );
        let pin_resp = ui.interact(
            pin_rect,
            egui::Id::unique("native_jump_pin_here"),
            egui::Sense::click(),
        );
        draw_overlay_button_bg(&painter, pin_rect, pin_resp.hovered(), false);
        draw_overlay_pin_icon(
            &painter,
            pin_rect.center(),
            7.0,
            egui::Color32::from_rgb(140, 245, 170),
        );
        let pin_resp = pin_resp.hover_tip_dark(native_label_with_shortcut(
            "現在位置をピン留め",
            shortcut_labels.and_then(|s| s.pin.as_deref()),
        ));
        if pin_resp.clicked() {
            commands.push(NativeOverlayCommand::SetPinCurrent {
                clicked_secs: position_secs,
            });
        }
    }

    let bm_rect = egui::Rect::from_min_size(
        rect.min + egui::vec2(rect.width() - 68.0 - header_trailing_reserved, 6.0),
        egui::vec2(26.0, 24.0),
    );
    let bm_resp = ui.interact(
        bm_rect,
        egui::Id::unique("native_jump_bookmark_here"),
        egui::Sense::click(),
    );
    draw_overlay_button_bg(&painter, bm_rect, bm_resp.hovered(), false);
    draw_overlay_bookmark_icon(
        &painter,
        bm_rect.center(),
        7.0,
        egui::Color32::from_rgb(255, 220, 82),
    );
    let bm_resp = bm_resp.hover_tip_dark(native_label_with_shortcut(
        "現在位置をブックマーク",
        shortcut_labels.and_then(|s| s.bookmark.as_deref()),
    ));
    if bm_resp.clicked() {
        commands.push(NativeOverlayCommand::AddBookmarkCurrent);
    }

    let active_bookmark = find_active_jump_row(
        entries,
        marker_selection_position_secs,
        NativeOverlayTimelineMarkerKind::Bookmark,
    );
    let active_chapter = find_active_jump_row(
        entries,
        marker_selection_position_secs,
        NativeOverlayTimelineMarkerKind::Chapter,
    );
    let content_rect = egui::Rect::from_min_max(rect.min + egui::vec2(0.0, 34.0), rect.max);
    let mut content_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .auto_shrink([false; 2])
        .max_height(content_rect.height())
        .show(&mut content_ui, |ui| {
            ui.add_space(6.0);
            if entries.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(egui::RichText::new(opts.empty_text).weak());
                });
                return;
            }

            for kind in [
                NativeOverlayTimelineMarkerKind::Pin,
                NativeOverlayTimelineMarkerKind::Bookmark,
                NativeOverlayTimelineMarkerKind::Chapter,
            ] {
                let show_kind = match kind {
                    NativeOverlayTimelineMarkerKind::Pin => opts.show_pins,
                    NativeOverlayTimelineMarkerKind::Bookmark => true,
                    NativeOverlayTimelineMarkerKind::Chapter => opts.show_chapters,
                };
                if !show_kind {
                    continue;
                }
                let section_entries: Vec<_> = entries
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| entry.kind == kind)
                    .collect();
                if section_entries.is_empty() {
                    continue;
                }
                if opts.show_section_headers {
                    let (label, color) = match kind {
                        NativeOverlayTimelineMarkerKind::Pin => {
                            ("ピン留め", egui::Color32::from_rgb(140, 245, 170))
                        }
                        NativeOverlayTimelineMarkerKind::Bookmark => {
                            ("ブックマーク", egui::Color32::from_rgb(255, 220, 82))
                        }
                        NativeOverlayTimelineMarkerKind::Chapter => {
                            ("チャプター", egui::Color32::from_rgb(115, 210, 255))
                        }
                    };
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.colored_label(color, egui::RichText::new(label).size(12.0));
                    });
                    ui.add_space(3.0);
                }
                for (idx, entry) in section_entries {
                    let time_text = format_native_jump_entry_time(entry, entries);
                    draw_native_jump_row(
                        ui,
                        idx,
                        entry,
                        &time_text,
                        active_bookmark == Some(idx) || active_chapter == Some(idx),
                        opts.show_thumbnails,
                        jump_texture_ids,
                        bookmark_title_edit,
                        commands,
                    );
                }
                ui.add_space(8.0);
            }
        });
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_native_jump_row(
    ui: &mut egui::Ui,
    idx: usize,
    entry: &NativeOverlayJumpEntry,
    time_text: &str,
    active: bool,
    show_thumbnail: bool,
    jump_texture_ids: &HashMap<usize, egui::TextureId>,
    bookmark_title_edit: &mut Option<NativeBookmarkTitleEdit>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    // 行レイアウト: タイトルが長いと自動で複数行に折り返し、最大 5 行 (= 約 80pt)
    // まで row を縦に伸ばす。ホバー時はツールチップで全文を表示する。
    // 旧版は固定 76pt + 1 行 truncate (`…`) だったが、PHASE 表記付きチャプター等の
    // 長いタイトルが見切れていた (実機 fb 2026-05-26)。
    //
    // サムネ表示時は左に 120pt のサムネ列があり、テキストはその右 (+136pt) から始まる。
    // 音声ビュー (show_thumbnail=false, Inc 5c-A) はサムネ列が無いので、テキストを左端
    // (+12pt) から始めて行高も詰める。
    let row_h_min: f32 = if show_thumbnail { 76.0 } else { 52.0 };
    let row_w = (ui.available_width() - 12.0).max(260.0);
    let title_color = ui.visuals().text_color();
    let title_font = egui::FontId::proportional(12.0);
    let title_y_offset = 38.0; // BM ラベル (y +14) の下、サムネ下端 (y +72) より少し上から
    let title_bottom_pad = 6.0;
    let title_max_lines = 5;
    // text_x = (サムネ有) thumb_rect.max.x + 10 = row.min.x + 6 + 120 + 10 = +136
    //          (サムネ無) row.min.x + 12
    // title_max_w = row_rect.max.x - text_x - 6
    let text_x_offset = if show_thumbnail { 136.0 } else { 12.0 };
    let title_max_w = (row_w - text_x_offset - 6.0).max(40.0);
    // タイトルをここで一度 layout してその高さで行の縦サイズを決める。
    // painter 取得のためだけに ui.painter() を借りる (allocate 前の参照は OK)。
    let title_layout = entry
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|t| {
            layout_wrapped_with_max_lines(
                ui.painter(),
                t,
                title_font.clone(),
                title_color,
                title_max_w,
                title_max_lines,
            )
        });
    let title_h = title_layout
        .as_ref()
        .map(|(g, _)| g.size().y)
        .unwrap_or(0.0);
    let row_h = row_h_min.max(title_y_offset + title_h + title_bottom_pad);
    ui.horizontal(|ui| {
        ui.add_space(6.0);
        let (row_rect, resp) =
            ui.allocate_exact_size(egui::vec2(row_w, row_h), egui::Sense::click());
        let painter = ui.painter().clone();
        if active {
            painter.rect_filled(row_rect, 3.0, ui.visuals().selection.bg_fill);
        }
        if resp.hovered() {
            painter.rect_filled(
                row_rect,
                4.0,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 22),
            );
        }
        if active {
            painter.line_segment(
                [
                    row_rect.left_top() + egui::vec2(1.0, 3.0),
                    row_rect.left_bottom() + egui::vec2(1.0, -3.0),
                ],
                egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
            );
        }
        if show_thumbnail {
            let thumb_rect = egui::Rect::from_min_size(
                row_rect.min + egui::vec2(6.0, 4.0),
                egui::vec2(120.0, 68.0),
            );
            painter.rect_filled(thumb_rect, 3.0, egui::Color32::from_rgb(30, 30, 35));
            if let Some(texture_id) = jump_texture_ids.get(&idx) {
                // 枠は固定 (行の高さとテキスト開始位置がこれに揃っている) だが、画像は
                // 自分の比率で内接させる。回転メタデータを持つ縦長動画のサムネイルは
                // 横長の枠へ引き伸ばすと明らかに歪む。ホバー時のシークサムネイルは
                // 元から同じ helper で内接させていた。
                let fitted = entry
                    .thumbnail
                    .as_ref()
                    .map(|thumb| {
                        fit_rect_in_rect(
                            egui::vec2(thumb.width as f32, thumb.height as f32),
                            thumb_rect,
                        )
                    })
                    .unwrap_or(thumb_rect);
                painter.image(
                    *texture_id,
                    fitted,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            } else {
                painter.text(
                    thumb_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "...",
                    egui::FontId::proportional(14.0),
                    egui::Color32::from_gray(140),
                );
            }
            painter.rect_stroke(
                thumb_rect,
                3.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(72)),
                egui::StrokeKind::Inside,
            );
        }

        let text_x = row_rect.min.x + text_x_offset;
        let (kind_label, kind_color) = match entry.kind {
            NativeOverlayTimelineMarkerKind::Pin => ("PIN", egui::Color32::from_rgb(140, 245, 170)),
            NativeOverlayTimelineMarkerKind::Bookmark => {
                ("BM", egui::Color32::from_rgb(255, 220, 82))
            }
            NativeOverlayTimelineMarkerKind::Chapter => {
                ("CH", egui::Color32::from_rgb(115, 210, 255))
            }
        };
        painter.text(
            egui::pos2(text_x, row_rect.min.y + 14.0),
            egui::Align2::LEFT_CENTER,
            kind_label,
            egui::FontId::monospace(11.0),
            kind_color,
        );
        painter.text(
            egui::pos2(text_x + 36.0, row_rect.min.y + 14.0),
            egui::Align2::LEFT_CENTER,
            time_text,
            egui::FontId::proportional(12.0),
            egui::Color32::from_rgb(232, 232, 232),
        );
        // 上で pre-compute した multi-line galley をここで描画する (allocate 前に layout
        // 済みなので row_h が title 高さに追従済み)。長すぎて 5 行で切れたタイトルは
        // ホバー時のツールチップで全文を出す (下の `needs_tooltip` 経路で実装)。
        if let Some((galley, _)) = title_layout.as_ref() {
            painter.galley(
                egui::pos2(text_x, row_rect.min.y + title_y_offset),
                galley.clone(),
                title_color,
            );
        }

        let mut delete_clicked = false;
        let mut edit_clicked = false;
        if let Some(id) = entry.bookmark_id {
            let edit_rect = egui::Rect::from_min_size(
                egui::pos2(row_rect.max.x - 56.0, row_rect.min.y + 8.0),
                egui::vec2(22.0, 22.0),
            );
            let edit_resp = ui.interact(
                edit_rect,
                egui::Id::unique(("native_jump_edit", id)),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(&painter, edit_rect, edit_resp.hovered(), false);
            draw_overlay_pencil_icon(
                &painter,
                edit_rect,
                if edit_resp.hovered() {
                    egui::Color32::from_rgb(255, 235, 160)
                } else {
                    egui::Color32::from_rgb(225, 210, 150)
                },
            );
            let edit_resp = edit_resp.hover_tip_dark("ブックマーク名を編集");
            if edit_resp.clicked() {
                edit_clicked = true;
                *bookmark_title_edit = Some(NativeBookmarkTitleEdit {
                    id,
                    title: entry.title.clone().unwrap_or_default(),
                    request_focus: true,
                });
            }

            let delete_rect = egui::Rect::from_min_size(
                egui::pos2(row_rect.max.x - 28.0, row_rect.min.y + 8.0),
                egui::vec2(22.0, 22.0),
            );
            let delete_resp = ui.interact(
                delete_rect,
                egui::Id::unique(("native_jump_delete", id)),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(&painter, delete_rect, delete_resp.hovered(), false);
            painter.text(
                delete_rect.center(),
                egui::Align2::CENTER_CENTER,
                "X",
                egui::FontId::monospace(12.0),
                egui::Color32::from_rgb(240, 190, 190),
            );
            let delete_resp = delete_resp.hover_tip_dark("ブックマークを削除");
            if delete_resp.clicked() {
                delete_clicked = true;
                commands.push(NativeOverlayCommand::DeleteBookmark { id });
            }
        } else if entry.kind == NativeOverlayTimelineMarkerKind::Pin {
            let delete_rect = egui::Rect::from_min_size(
                egui::pos2(row_rect.max.x - 28.0, row_rect.min.y + 8.0),
                egui::vec2(22.0, 22.0),
            );
            let delete_resp = ui.interact(
                delete_rect,
                egui::Id::unique("native_jump_delete_pin"),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(&painter, delete_rect, delete_resp.hovered(), false);
            painter.text(
                delete_rect.center(),
                egui::Align2::CENTER_CENTER,
                "X",
                egui::FontId::monospace(12.0),
                egui::Color32::from_rgb(240, 190, 190),
            );
            let delete_resp = delete_resp.hover_tip_dark("ピン留めを解除");
            if delete_resp.clicked() {
                delete_clicked = true;
                commands.push(NativeOverlayCommand::DeletePin);
            }
        }

        // タイトルが truncate されたか、もしくは複数行に wrap されたケースで、ホバー時に
        // 全文をツールチップで出す。短い 1 行タイトルは行内で全文見えているので tooltip
        // を抑止 (= ノイズ回避)。`was_truncated` は helper 戻り値の bool で判定。
        let needs_tooltip = title_layout
            .as_ref()
            .is_some_and(|(g, was_truncated)| *was_truncated || g.rows.len() > 1);
        let resp = if needs_tooltip {
            if let Some(full_title) = entry.title.as_deref() {
                resp.hover_tip_dark(full_title.to_owned())
            } else {
                resp
            }
        } else {
            resp
        };
        if resp.clicked() && !delete_clicked && !edit_clicked {
            commands.push(NativeOverlayCommand::Seek {
                target_secs: entry.pts_secs,
            });
        }
    });
}

/// 戻り値は実際に描画したダイアログ rect。呼び出し側は `SetWindowRgn` の region に
/// この rect を使う (中央固定の概算 region だとダイアログ上端がクリップされるため)。
pub(crate) fn draw_native_bookmark_title_editor(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    edit: &mut Option<NativeBookmarkTitleEdit>,
    commands: &mut Vec<NativeOverlayCommand>,
) -> Option<egui::Rect> {
    let Some(state) = edit.as_mut() else {
        return None;
    };
    let dialog_w = 360.0_f32.min((overlay_width_points - 32.0).max(260.0));
    let dialog_h = 142.0;
    let pos = egui::pos2(
        (overlay_width_points - dialog_w) * 0.5,
        (overlay_height_points - dialog_h) * 0.5,
    );
    let mut save = false;
    let mut clear = false;
    let mut cancel = false;

    let area_response = egui::Area::new(egui::Id::unique("native_video_bookmark_title_editor"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            // ボタン / TextEdit など ambient テーマ依存ウィジェットをダーク配色で描く。
            // 動画 native overlay は egui 既定 (= ダーク) の ctx なので no-op = バイト等価。
            // 音楽ビューはメイン ctx でアプリテーマが Light だと既定 Light になり、暗い
            // ダイアログ枠に白ボタン/白 TextEdit が乗る不具合になるため明示する (Inc 5c-A FB)。
            crate::os_theme::apply_dark_ui(ui);
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(18, 18, 24, 244))
                .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(112)))
                .corner_radius(egui::CornerRadius::same(5))
                .inner_margin(egui::Margin::same(12))
                .show(ui, |ui| {
                    ui.set_min_width(dialog_w - 24.0);
                    ui.label(
                        egui::RichText::new("ブックマーク名")
                            .size(14.0)
                            .color(egui::Color32::from_rgb(238, 238, 238)),
                    );
                    ui.add_space(6.0);
                    let _response = crate::ime_focus::add_singleline(
                        ui,
                        &mut state.title,
                        Some(&mut state.request_focus),
                        |edit| edit.desired_width(dialog_w - 24.0).hint_text("未設定"),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("保存").clicked() {
                            save = true;
                        }
                        if ui.button("名称なし").clicked() {
                            clear = true;
                        }
                        if ui.button("キャンセル").clicked() {
                            cancel = true;
                        }
                    });
                });
        });

    if save || clear {
        let state = edit.take().expect("bookmark title edit exists");
        commands.push(NativeOverlayCommand::SetBookmarkTitle {
            id: state.id,
            title: if clear { String::new() } else { state.title },
        });
    } else if cancel {
        *edit = None;
    }
    Some(area_response.response.rect)
}

/// 一括ブックマーク登録ダイアログの (width, height) を overlay サイズから算出する。
///
/// 計算ルール (Codex C6/C10):
/// - **width**: 560pt 目安 / 上限 = overlay_w - 32 / 下限 = 360 (overlay が狭くてもこの幅)
///   ただし overlay_w 自体が下限 360 未満なら overlay_w 全体を使う。
/// - **height**: overlay_h - 64pt 目安 / 上限 720 / 下限 360。
///   ただし overlay_h が 360 未満の場合 overlay_h - 16 で off-screen 防止。
///
/// 実描画と HUD region 計算 (compute_hud_regions) の両方からこの関数を呼び、両者が
/// 食い違って下部ボタンが SetWindowRgn 外に落ちる事故を防ぐ。
pub(crate) fn native_bulk_bookmark_dialog_size(
    overlay_width_points: f32,
    overlay_height_points: f32,
) -> (f32, f32) {
    let max_w = (overlay_width_points - 32.0).max(0.0);
    let dialog_w = if overlay_width_points <= 360.0 {
        overlay_width_points
    } else {
        560.0_f32.min(max_w).max(360.0)
    };
    let dialog_h = if overlay_height_points < 360.0 {
        // 小画面: off-screen 防止。overlay_h - 16 で上下 8pt のマージンを残す。
        (overlay_height_points - 16.0).max(120.0)
    } else {
        ((overlay_height_points - 64.0).min(720.0)).max(360.0)
    };
    (dialog_w, dialog_h)
}

pub(super) fn native_shortcut_help_dialog_size(
    overlay_width_points: f32,
    overlay_height_points: f32,
) -> (f32, f32) {
    let dialog_w = overlay_width_points.min(680.0).max(360.0);
    let dialog_h = if overlay_height_points < 420.0 {
        (overlay_height_points - 16.0).max(160.0)
    } else {
        ((overlay_height_points - 72.0).min(640.0)).max(360.0)
    };
    (dialog_w, dialog_h)
}

fn native_video_touch_help_shows_scaling_hint(ui_scale: f32) -> bool {
    (crate::settings::normalize_ui_scale_factor(ui_scale) - 1.0).abs() < f32::EPSILON
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct NativeVideoTouchFirstRunHelpLayout {
    full_rect: egui::Rect,
    left_half: egui::Rect,
    right_half: egui::Rect,
    center_tap_rect: egui::Rect,
    /// Where each side label is centred. This is the middle of the strip the
    /// label describes, not of the screen half: a half is centred at 25% / 75%
    /// while the centre rectangle starts at 34%, so a label placed there runs
    /// under the rectangle at ordinary widths.
    left_label_x: f32,
    right_label_x: f32,
}

fn native_video_touch_first_run_help_layout(
    full_rect: egui::Rect,
) -> NativeVideoTouchFirstRunHelpLayout {
    let center_tap_rect = crate::touch_input::center_tap_rect(full_rect);
    NativeVideoTouchFirstRunHelpLayout {
        full_rect,
        left_half: egui::Rect::from_min_max(
            full_rect.min,
            egui::pos2(full_rect.center().x, full_rect.max.y),
        ),
        right_half: egui::Rect::from_min_max(
            egui::pos2(full_rect.center().x, full_rect.min.y),
            full_rect.max,
        ),
        center_tap_rect,
        left_label_x: (full_rect.min.x + center_tap_rect.min.x) * 0.5,
        right_label_x: (center_tap_rect.max.x + full_rect.max.x) * 0.5,
    }
}

fn paint_native_video_touch_first_run_help(
    painter: &egui::Painter,
    full_rect: egui::Rect,
    show_scaling_hint: bool,
) {
    // The dim and tap-zone diagram are the surface; its text registers precise
    // obstacles below, rather than excluding the entire viewport.
    crate::cvd_sim::mark_indicator_surface(painter.ctx(), painter.layer_id());
    let layout = native_video_touch_first_run_help_layout(full_rect);
    painter.rect_filled(
        layout.full_rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 178),
    );
    for side in [layout.left_half, layout.right_half] {
        painter.rect_filled(
            side,
            0.0,
            egui::Color32::from_rgba_unmultiplied(54, 90, 132, 58),
        );
    }
    painter.rect_filled(
        layout.center_tap_rect,
        8.0,
        egui::Color32::from_rgba_unmultiplied(45, 112, 185, 128),
    );
    painter.rect_stroke(
        layout.center_tap_rect,
        8.0,
        egui::Stroke::new(3.0, egui::Color32::from_rgb(170, 218, 255)),
        egui::StrokeKind::Inside,
    );

    let label_y = layout.center_tap_rect.center().y;
    for (label_x, title, detail) in [
        (layout.left_label_x, "左をタップ", "中シークで戻る"),
        (layout.right_label_x, "右をタップ", "中シークで進む"),
    ] {
        paint_native_video_touch_side_label(painter, egui::pos2(label_x, label_y), title, detail);
    }
    paint_native_video_touch_center_label(painter, layout.center_tap_rect);
    if show_scaling_hint {
        paint_native_video_touch_scaling_hint(painter, full_rect);
    }
}

fn paint_native_video_touch_side_label(
    painter: &egui::Painter,
    center: egui::Pos2,
    title: &str,
    detail: &str,
) {
    let title_rect = painter.text(
        center - egui::vec2(0.0, 18.0),
        egui::Align2::CENTER_CENTER,
        title,
        egui::FontId::proportional(19.0),
        egui::Color32::WHITE,
    );
    crate::cvd_sim::add_indicator_obstacle(painter.ctx(), title_rect);
    let detail_rect = painter.text(
        center + egui::vec2(0.0, 12.0),
        egui::Align2::CENTER_CENTER,
        detail,
        egui::FontId::proportional(14.0),
        egui::Color32::from_gray(224),
    );
    crate::cvd_sim::add_indicator_obstacle(painter.ctx(), detail_rect);
}

fn paint_native_video_touch_center_label(painter: &egui::Painter, center_rect: egui::Rect) {
    let title_rect = painter.text(
        center_rect.center() - egui::vec2(0.0, 12.0),
        egui::Align2::CENTER_CENTER,
        "中央をタップ",
        egui::FontId::proportional(18.0),
        egui::Color32::WHITE,
    );
    crate::cvd_sim::add_indicator_obstacle(painter.ctx(), title_rect);
    let detail_rect = painter.text(
        center_rect.center() + egui::vec2(0.0, 14.0),
        egui::Align2::CENTER_CENTER,
        "HUD を表示 / 非表示",
        egui::FontId::proportional(14.0),
        egui::Color32::from_gray(224),
    );
    crate::cvd_sim::add_indicator_obstacle(painter.ctx(), detail_rect);
}

fn paint_native_video_touch_scaling_hint(painter: &egui::Painter, full_rect: egui::Rect) {
    let hint_rect = painter.text(
        full_rect.center_bottom() - egui::vec2(0.0, 16.0),
        egui::Align2::CENTER_BOTTOM,
        "UI が小さい場合はメニューの「スケーリング」から変更できます",
        egui::FontId::proportional(12.0),
        egui::Color32::from_gray(198),
    );
    crate::cvd_sim::add_indicator_obstacle(painter.ctx(), hint_rect);
}

pub(super) fn draw_native_video_touch_first_run_help(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    ui_scale: f32,
) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("native_video_touch_first_run_help"),
    ));
    paint_native_video_touch_first_run_help(
        &painter,
        egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(overlay_width_points, overlay_height_points),
        ),
        native_video_touch_help_shows_scaling_hint(ui_scale),
    );
}

/// Visual-only fixture for native-video first-run touch-help snapshots.
#[doc(hidden)]
pub fn draw_native_video_touch_first_run_help_snapshot_fixture(
    ui: &mut egui::Ui,
    learned: bool,
    ui_scale: f32,
) {
    let full_rect = ui.max_rect();
    ui.painter()
        .rect_filled(full_rect, 0.0, egui::Color32::BLACK);
    if !learned {
        paint_native_video_touch_first_run_help(
            ui.painter(),
            full_rect,
            native_video_touch_help_shows_scaling_hint(ui_scale),
        );
    }
}

pub(super) fn draw_native_shortcut_help_dialog(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    help: &NativeOverlayShortcutHelp,
    show_video_zoom_rows: bool,
    show_touch_rows: bool,
    open: &mut bool,
) -> Option<egui::Rect> {
    if !*open {
        return None;
    }
    let (dialog_w, dialog_h) =
        native_shortcut_help_dialog_size(overlay_width_points, overlay_height_points);
    let pos = egui::pos2(
        (overlay_width_points - dialog_w) * 0.5,
        (overlay_height_points - dialog_h) * 0.5,
    );
    let mut close_requested = false;
    let scroll_max_h = (dialog_h - 104.0).max(120.0);

    let area_response = egui::Area::new(egui::Id::unique("native_video_shortcut_help_dialog"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(18, 18, 24, 244))
                .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(112)))
                .corner_radius(egui::CornerRadius::same(5))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_min_width(dialog_w - 28.0);
                    ui.set_max_width(dialog_w - 28.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("ショートカット")
                                .size(15.0)
                                .color(egui::Color32::from_rgb(238, 238, 238)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (close_rect, close_resp) = ui
                                .allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::click());
                            draw_overlay_button_bg(
                                ui.painter(),
                                close_rect,
                                close_resp.hovered(),
                                false,
                            );
                            draw_overlay_close_icon(ui.painter(), close_rect);
                            if close_resp.hover_tip_dark("閉じる").clicked() {
                                close_requested = true;
                            }
                        });
                    });
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("現在のコンテキスト: 動画フルスクリーン")
                            .size(12.0)
                            .color(ui.visuals().text_color()),
                    );
                    ui.add_space(6.0);

                    let scroll = egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt("native_video_shortcut_help_scroll")
                        .max_height(scroll_max_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for section in &help.sections {
                                if section.rows.is_empty() {
                                    continue;
                                }
                                ui.add_space(6.0);
                                ui.label(
                                    egui::RichText::new(&section.title)
                                        .strong()
                                        .color(egui::Color32::from_rgb(232, 232, 236)),
                                );
                                ui.add_space(2.0);
                                egui::Grid::new((
                                    "native_video_shortcut_help_section",
                                    section.title.as_str(),
                                ))
                                .num_columns(2)
                                .spacing([18.0, 4.0])
                                .striped(true)
                                .show(ui, |ui| {
                                    for row in &section.rows {
                                        ui.monospace(&row.keys);
                                        ui.label(&row.description);
                                        ui.end_row();
                                    }
                                });
                            }

                            if show_video_zoom_rows && !help.video_zoom_rows.is_empty() {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("拡大表示中")
                                        .strong()
                                        .color(egui::Color32::from_rgb(232, 232, 236)),
                                );
                                ui.add_space(2.0);
                                egui::Grid::new("native_video_shortcut_help_zoom")
                                    .num_columns(2)
                                    .spacing([18.0, 4.0])
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for row in &help.video_zoom_rows {
                                            ui.monospace(&row.keys);
                                            ui.label(&row.description);
                                            ui.end_row();
                                        }
                                    });
                            }

                            if show_touch_rows && !help.touch_rows.is_empty() {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("タッチ操作")
                                        .strong()
                                        .color(egui::Color32::from_rgb(232, 232, 236)),
                                );
                                ui.add_space(2.0);
                                egui::Grid::new("native_video_shortcut_help_touch")
                                    .num_columns(2)
                                    .spacing([18.0, 4.0])
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for row in &help.touch_rows {
                                            ui.monospace(&row.keys);
                                            ui.label(&row.description);
                                            ui.end_row();
                                        }
                                    });
                            }

                            if !help.fixed_rows.is_empty() {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("固定キー")
                                        .strong()
                                        .color(egui::Color32::from_rgb(232, 232, 236)),
                                );
                                ui.add_space(2.0);
                                egui::Grid::new("native_video_shortcut_help_fixed")
                                    .num_columns(2)
                                    .spacing([18.0, 4.0])
                                    .striped(true)
                                    .show(ui, |ui| {
                                        for row in &help.fixed_rows {
                                            ui.monospace(&row.keys);
                                            ui.label(&row.description);
                                            ui.end_row();
                                        }
                                    });
                            }
                        });

                    #[cfg(test)]
                    ctx.data_mut(|data| {
                        data.insert_temp(
                            egui::Id::unique("native_help_scroll_probe"),
                            (scroll.inner_rect, scroll.state.clamped_offset()),
                        )
                    });
                    #[cfg(not(test))]
                    let _ = scroll;

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    if ui.button("閉じる").clicked() {
                        close_requested = true;
                    }
                });
        });

    if close_requested {
        *open = false;
    }
    Some(area_response.response.rect)
}

/// 一括ブックマーク登録ダイアログ。中央モーダル。
/// 戻り値は実描画 rect (region 計算用)。`None` ならダイアログ非表示。
///
/// レイアウト方針 (2026-05-24 ユーザー報告):
/// - **ダイアログ全体の高さは画面高に対して固定**。長文ペーストで textarea が膨らんでも
///   下部の「登録」「キャンセル」ボタンが画面外に逃げないようにする。
/// - textarea は ScrollArea で囲い、`max_height` 制約をかけて中身がはみ出たら
///   textarea 内側でスクロールさせる。
pub(crate) fn draw_native_bulk_bookmark_dialog(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    // 「現在の{subject_noun}に登録されている…」「この{subject_noun}のブックマークをすべて削除」で
    // 使う対象メディアの名詞。動画は "動画" (従来どおり = バイト等価)、音楽ビューは "音声"。
    subject_noun: &str,
    dialog: &mut Option<NativeBulkBookmarkDialog>,
    commands: &mut Vec<NativeOverlayCommand>,
) -> Option<egui::Rect> {
    let Some(state) = dialog.as_mut() else {
        return None;
    };
    // Ctrl+V で押されたテキストを focus 状態に依存せず textarea へ取り込む (Codex C8)。
    // 末尾追記方式: 連続貼り付け時は改行で区切る。
    if let Some(text) = state.pending_paste.take() {
        if !state.textarea.is_empty() && !state.textarea.ends_with('\n') {
            state.textarea.push('\n');
        }
        state.textarea.push_str(&text);
    }
    let (dialog_w, dialog_h) =
        native_bulk_bookmark_dialog_size(overlay_width_points, overlay_height_points);
    let pos = egui::pos2(
        (overlay_width_points - dialog_w) * 0.5,
        (overlay_height_points - dialog_h) * 0.5,
    );

    let (entries, errors) = crate::video_bookmarks_parser::parse_chapter_text(&state.textarea);
    let entry_count = entries.len();
    let error_count = errors.len();

    let mut register = false;
    let mut cancel = false;
    let mut request_clear_all = false;
    let mut confirm_clear_now = false;
    let mut request_export = false;

    // textarea ScrollArea の最大高さ: ダイアログ高から固定要素 (header / footer / frame
    // margin) を引いた残り。固定要素は実測値ベースの保守的見積もり。
    // 内訳: タイトル 22 + 説明文 3行 約 50 + textarea 上下スペース 16 + プレビュー 22 +
    //       登録/キャンセル行 32 + separator+「現在のブックマーク」+ コピー+チェックボックス行 約 70 +
    //       separator+「誤登録対策」+ ボタン 約 70 + frame margin 28 ≒ 310。
    // 余裕を見て 340。これで残りが textarea に割り当てられる。
    let textarea_max_h = (dialog_h - 340.0).max(80.0);

    let area_response = egui::Area::new(egui::Id::unique("native_video_bulk_bookmark_dialog"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            // ボタン / TextEdit / checkbox など ambient テーマ依存ウィジェットをダーク配色で
            // 描く。動画は egui 既定 (ダーク) ctx なので no-op = バイト等価。音楽ビューは
            // メイン ctx で Light テーマだと白ウィジェットになるため明示する (Inc 5c-A FB)。
            crate::os_theme::apply_dark_ui(ui);
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(18, 18, 24, 244))
                .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(112)))
                .corner_radius(egui::CornerRadius::same(5))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_min_width(dialog_w - 28.0);
                    ui.set_max_width(dialog_w - 28.0);
                    // タイトル行: 左にタイトル、右端に × クローズボタン。
                    // 「キャンセル」ボタンが「登録」のすぐ隣にあって全体終了との結び付きが
                    // 弱いという報告 (2026-05-24) に対し、ダイアログ全体を閉じる統一動作を
                    // 右上に置く。エクスポートや一括削除を済ませた後の「閉じ方が分からない」
                    // 状態を解消する目的。
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("ブックマーク一括登録")
                                .size(15.0)
                                .color(egui::Color32::from_rgb(238, 238, 238)),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let (close_rect, close_resp) = ui.allocate_exact_size(
                                    egui::vec2(22.0, 22.0),
                                    egui::Sense::click(),
                                );
                                draw_overlay_button_bg(
                                    ui.painter(),
                                    close_rect,
                                    close_resp.hovered(),
                                    false,
                                );
                                draw_overlay_close_icon(ui.painter(), close_rect);
                                if close_resp.hover_tip_dark("閉じる").clicked() {
                                    cancel = true;
                                }
                            },
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "1 行 1 件、「hh:mm:ss タイトル」または「mm:ss タイトル」形式で\n\
                             貼り付けると一括登録できます (動画コメント等のチャプター記法に対応)。\n\
                             同じ位置にブックマークがある行は、重複として飛ばします。",
                        )
                        .size(11.5)
                        .weak(),
                    );
                    ui.add_space(8.0);

                    // textarea を ScrollArea で囲い、長文ペースト時の高さ膨張を抑える。
                    // `desired_rows(6)` は ScrollArea 内の初期高さ目安 (= 中身が増えれば
                    // TextEdit 自体は高くなるが、ScrollArea の `max_height` でクリップ +
                    // 内部スクロールさせる)。
                    //
                    // `desired_width` は有限値 (dialog 内幅) を渡す。`f32::INFINITY` を渡すと
                    // `ScrollArea::vertical()` (= horizontal は scroll しない設計) と組み合
                    // わせたとき layout が壊れて TextEdit のクリック判定が崩れ、結果として
                    // フォーカスが取れず Ctrl+V (Event::Paste) が無視される (egui の TextEdit
                    // は `has_focus(id)` のときだけ Paste を処理する仕様、2026-05-24 ユーザー報告)。
                    egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt("bulk_bookmark_textarea_scroll")
                        .max_height(textarea_max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            // スクロールバー (~16pt) の上に textarea 右端が乗らないよう
                            // 18pt を予約してから desired_width を決める (Codex C13)。
                            let inner_w = (dialog_w - 28.0 - 18.0).max(120.0);
                            let response = ui.add(
                                egui::TextEdit::multiline(&mut state.textarea)
                                    .desired_width(inner_w)
                                    .desired_rows(6)
                                    .hint_text(
                                        "例:\n0:13 メインテーマ\n2:13 希望に満ちるアナザーデイ\n1:00:08 魏々たる丹砂",
                                    ),
                            );
                            if state.request_focus {
                                response.request_focus();
                                state.request_focus = false;
                            }
                            // ダイアログ表示中の focus 自動救済。
                            // Codex C7 反映: 確認削除モード (confirm_clear_all=true) のときは
                            // 救済を **抑止** する: 「削除を実行」/「やめる」ボタンに focus を
                            // 渡したいので、Tab / Enter / マウスクリックで一時的に focus が
                            // 離れても textarea へ戻さない。
                            // Codex C8 反映: Ctrl+V の first-paste race は `pending_paste` の
                            // direct-write 経路 (push_native_event 側) で吸収済みなので、
                            // ここでの focus 救済は「Enter キー / Tab 後の textarea 入力継続」
                            // 程度の役割。
                            if !state.confirm_clear_all {
                                let any_focus =
                                    ui.ctx().memory(|m| m.focused().is_some());
                                if !any_focus {
                                    response.request_focus();
                                }
                            }
                        });

                    ui.add_space(6.0);
                    // プレビュー (パース結果の件数 + エラー行の通知)。
                    let preview_text = if state.textarea.trim().is_empty() {
                        "貼り付け待ち".to_string()
                    } else if error_count == 0 {
                        format!("解釈成功: {entry_count} 件")
                    } else {
                        format!(
                            "解釈成功: {entry_count} 件 / 解釈できなかった行: {error_count} 件 (行番号: {})",
                            errors
                                .iter()
                                .take(8)
                                .map(|n| n.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    };
                    let preview_color = if error_count == 0 {
                        egui::Color32::from_rgb(170, 220, 170)
                    } else {
                        egui::Color32::from_rgb(240, 200, 130)
                    };
                    ui.colored_label(preview_color, egui::RichText::new(preview_text).size(11.5));
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        let register_enabled = entry_count > 0;
                        let register_btn = egui::Button::new(
                            egui::RichText::new(format!("登録 ({entry_count} 件)")).size(13.0),
                        );
                        let register_resp = ui.add_enabled(register_enabled, register_btn);
                        if register_resp.clicked() {
                            register = true;
                        }
                        if ui.button("キャンセル").clicked() {
                            cancel = true;
                        }
                    });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("現在のブックマーク一覧をエクスポート")
                            .size(12.0)
                            .color(ui.visuals().text_color()),
                    );
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui
                            .button("一覧をクリップボードにコピー")
                            .on_hover_text(format!(
                                "現在の{subject_noun}に登録されているブックマークを「mm:ss タイトル」\n\
                                 形式の行ごとにクリップボードへコピーします。"
                            ))
                            .clicked()
                        {
                            request_export = true;
                        }
                        ui.checkbox(&mut state.export_seconds_only, "秒単位にする")
                            .on_hover_text(
                                "ON: 整数秒に切り捨てます (動画コメント欄でリンク化される形式)。\n\
                                 OFF: 小数 3 桁 (ミリ秒精度) で書き出します。",
                            );
                    });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("誤登録対策")
                            .size(12.0)
                            .color(ui.visuals().text_color()),
                    );
                    ui.add_space(4.0);
                    if !state.confirm_clear_all {
                        let resp =
                            ui.button(format!("この{subject_noun}のブックマークをすべて削除"));
                        if resp.clicked() {
                            request_clear_all = true;
                        }
                    } else {
                        ui.colored_label(
                            egui::Color32::from_rgb(250, 170, 130),
                            egui::RichText::new("本当にすべて削除しますか? (取り消せません)")
                                .size(12.0),
                        );
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            if ui.button("削除を実行").clicked() {
                                confirm_clear_now = true;
                            }
                            if ui.button("やめる").clicked() {
                                state.confirm_clear_all = false;
                            }
                        });
                    }
                });
        });

    if request_clear_all {
        state.confirm_clear_all = true;
    }
    if request_export {
        // エクスポートはダイアログを閉じずに発火 (チェックボックスを切り替えて再実行できる)。
        commands.push(NativeOverlayCommand::ExportBookmarksToClipboard {
            seconds_only: state.export_seconds_only,
        });
    }
    if confirm_clear_now {
        commands.push(NativeOverlayCommand::ClearAllBookmarksForCurrent);
        // ダイアログを閉じる (Codex C9): textarea にまだ貼り付けた行が残っていると、
        // 直後の誤クリック「登録」で削除した分を再登録してしまうため、削除確定時は
        // 状態ごと破棄して dialog を閉じる。再度開けば textarea も初期化される。
        *dialog = None;
    } else if register {
        commands.push(NativeOverlayCommand::BulkAddBookmarks { entries });
        *dialog = None;
    } else if cancel {
        *dialog = None;
    }

    Some(area_response.response.rect)
}

#[derive(Copy, Clone)]
pub(super) enum NativeTopButtonGlyph {
    TileGrid,
    TileColumnsLess,
    TileColumnsMore,
    PerfGraph,
    Vst3,
    Close,
    WindowToggle,
    Info {
        click_to_show: bool,
    },
    /// 音符 (♪): 動画→音声モードのトグルボタン (Inc 7)。
    AudioMode,
    Panorama,
    VideoZoom,
    PanoramaReset,
}

const NATIVE_PANORAMA_PROJECTION_POPUP_TEXT_LEFT: f32 = 48.0;
const NATIVE_PANORAMA_PROJECTION_POPUP_ROW_HEIGHT: f32 = 40.0;
const NATIVE_TOP_POPUP_SCREEN_MARGIN: f32 = 8.0;

fn native_panorama_projection_popup_size(ctx: &egui::Context) -> egui::Vec2 {
    let label_font = egui::FontId::proportional(13.0);
    let description_font = egui::FontId::proportional(10.0);
    let (content_width, title_width) = ctx.fonts_mut(|fonts| {
        let mut content_width = 0.0_f32;
        for &mode in crate::panorama::PanoProjection::all() {
            for (text, font) in [
                (mode.label(), &label_font),
                (mode.short_description(), &description_font),
            ] {
                let width = fonts
                    .layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE)
                    .rect
                    .width();
                content_width = content_width.max(width);
            }
        }
        let title_width = fonts
            .layout_no_wrap(
                "投影方式".to_owned(),
                egui::FontId::proportional(11.0),
                egui::Color32::WHITE,
            )
            .rect
            .width();
        (content_width, title_width)
    });
    let content_width =
        (NATIVE_PANORAMA_PROJECTION_POPUP_TEXT_LEFT + content_width + 16.0).max(title_width + 24.0);
    egui::vec2(
        content_width,
        crate::panorama::PanoProjection::all().len() as f32
            * NATIVE_PANORAMA_PROJECTION_POPUP_ROW_HEIGHT
            + 36.0,
    )
}

/// 上バーの右寄りのボタンから吊るす popup を、サイズを変えず画面内へ寄せる。
/// 極端に狭く popup 自体が収まらない場合は左上 margin を優先する。
pub(super) fn native_panorama_projection_popup_rect(
    full_rect: egui::Rect,
    anchor_x: f32,
    top: f32,
    size: egui::Vec2,
) -> egui::Rect {
    let margin = NATIVE_TOP_POPUP_SCREEN_MARGIN;
    let min_x = full_rect.min.x + margin;
    let max_x = full_rect.max.x - margin - size.x;
    let x = anchor_x.min(max_x).max(min_x);
    let min_y = full_rect.min.y + margin;
    let max_y = full_rect.max.y - margin - size.y;
    let y = top.min(max_y).max(min_y);
    egui::Rect::from_min_size(egui::pos2(x, y), size)
}

pub(super) fn native_panorama_projection_popup_row_rect(
    popup_rect: egui::Rect,
    row_index: usize,
) -> egui::Rect {
    egui::Rect::from_min_size(
        egui::pos2(
            popup_rect.min.x + 4.0,
            popup_rect.min.y
                + 32.0
                + row_index as f32 * NATIVE_PANORAMA_PROJECTION_POPUP_ROW_HEIGHT,
        ),
        egui::vec2(
            popup_rect.width() - 8.0,
            NATIVE_PANORAMA_PROJECTION_POPUP_ROW_HEIGHT - 4.0,
        ),
    )
}

pub(super) fn draw_native_top_button(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    x: &mut f32,
    y: f32,
    width: f32,
    height: f32,
    gap: f32,
    id: &'static str,
    glyph: NativeTopButtonGlyph,
    active: bool,
    tooltip: &str,
    command: NativeOverlayCommand,
    commands: &mut Vec<NativeOverlayCommand>,
) -> egui::Rect {
    draw_native_top_button_enabled(
        ui,
        painter,
        x,
        y,
        width,
        height,
        gap,
        id,
        glyph,
        active,
        true,
        tooltip,
        command,
        commands,
        #[cfg(feature = "test-script")]
        None,
        #[cfg(feature = "test-script")]
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_native_top_button_enabled(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    x: &mut f32,
    y: f32,
    width: f32,
    height: f32,
    gap: f32,
    id: &'static str,
    glyph: NativeTopButtonGlyph,
    active: bool,
    enabled: bool,
    tooltip: &str,
    command: NativeOverlayCommand,
    commands: &mut Vec<NativeOverlayCommand>,
    #[cfg(feature = "test-script")] observation_out: Option<
        &mut Option<crate::video::native_ui_smoke::NativeUiSmokeControlObservation>,
    >,
    #[cfg(feature = "test-script")] command_attribution_out: Option<(
        crate::video::native_ui_smoke::NativeUiSmokeMessageMetadata,
        &mut Option<crate::video::native_presenter::NativeUiSmokeCommandAttribution>,
    )>,
) -> egui::Rect {
    let rect = egui::Rect::from_min_size(egui::pos2(*x, y), egui::vec2(width, height));
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let resp = ui.interact(rect, egui::Id::unique(id), sense);
    #[cfg(feature = "test-script")]
    if let Some(observation_out) = observation_out {
        *observation_out = Some(
            crate::video::native_ui_smoke::NativeUiSmokeControlObservation {
                rect: resp.rect,
                interact_rect: resp.interact_rect,
                clip_rect: ui.clip_rect(),
                layer_id: resp.layer_id,
                sense: resp.sense,
                enabled: enabled && resp.enabled(),
            },
        );
    }
    draw_overlay_button_bg(painter, rect, enabled && resp.hovered(), active);
    match glyph {
        NativeTopButtonGlyph::TileGrid => draw_overlay_tile_grid_icon(painter, rect),
        NativeTopButtonGlyph::TileColumnsLess => draw_overlay_grid_density_icon(painter, rect, 3),
        NativeTopButtonGlyph::TileColumnsMore => draw_overlay_grid_density_icon(painter, rect, 5),
        NativeTopButtonGlyph::PerfGraph => draw_overlay_perf_graph_icon(painter, rect),
        NativeTopButtonGlyph::Vst3 => draw_overlay_vst3_top_icon(painter, rect),
        NativeTopButtonGlyph::Close => draw_overlay_close_icon(painter, rect),
        NativeTopButtonGlyph::WindowToggle => draw_overlay_window_toggle_icon(painter, rect),
        NativeTopButtonGlyph::Info { click_to_show } => {
            draw_overlay_info_icon(painter, rect, click_to_show)
        }
        NativeTopButtonGlyph::AudioMode => draw_overlay_music_note_icon(painter, rect),
        NativeTopButtonGlyph::Panorama if enabled => {
            crate::ui_fullscreen::draw_icons::draw_panorama_icon(
                painter,
                rect.center(),
                rect.width().min(rect.height()) * 0.28,
            )
        }
        NativeTopButtonGlyph::Panorama => {
            crate::ui_fullscreen::draw_icons::draw_panorama_icon_disabled(
                painter,
                rect.center(),
                rect.width().min(rect.height()) * 0.28,
            )
        }
        NativeTopButtonGlyph::VideoZoom => draw_overlay_video_zoom_icon(painter, rect, enabled),
        NativeTopButtonGlyph::PanoramaReset => {
            draw_overlay_panorama_reset_icon(painter, rect, enabled)
        }
    }
    let resp = resp.hover_tip_dark(tooltip);
    if enabled && resp.clicked() {
        #[cfg(feature = "test-script")]
        if let Some((metadata, attribution_out)) = command_attribution_out {
            *attribution_out = Some(
                crate::video::native_presenter::NativeUiSmokeCommandAttribution {
                    command_index: commands.len(),
                    metadata,
                },
            );
        }
        commands.push(command);
    }
    *x -= width + gap;
    resp.rect
}

fn draw_overlay_video_zoom_icon(painter: &egui::Painter, rect: egui::Rect, enabled: bool) {
    let color = if enabled {
        egui::Color32::WHITE
    } else {
        egui::Color32::from_gray(110)
    };
    let center = rect.center() - egui::vec2(2.0, 2.0);
    painter.circle_stroke(center, 6.0, egui::Stroke::new(1.8, color));
    painter.line_segment(
        [center + egui::vec2(4.5, 4.5), center + egui::vec2(9.0, 9.0)],
        egui::Stroke::new(2.0, color),
    );
}

fn draw_overlay_panorama_reset_icon(painter: &egui::Painter, rect: egui::Rect, enabled: bool) {
    let color = if enabled {
        egui::Color32::WHITE
    } else {
        egui::Color32::from_rgba_unmultiplied(180, 180, 180, 140)
    };
    let radius = rect.width().min(rect.height()) * 0.25;
    let center = rect.center();
    let points = (1..=13)
        .map(|step| {
            let angle =
                -std::f32::consts::PI * 0.75 + std::f32::consts::TAU * 0.82 * step as f32 / 13.0;
            center + egui::vec2(angle.cos(), angle.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(points, egui::Stroke::new(1.8, color)));
    let tip = center
        + egui::vec2(
            (-std::f32::consts::PI * 0.75).cos(),
            (-std::f32::consts::PI * 0.75).sin(),
        ) * radius;
    painter.line_segment(
        [tip, tip + egui::vec2(1.0, 5.0)],
        egui::Stroke::new(1.8, color),
    );
    painter.line_segment(
        [tip, tip + egui::vec2(5.0, 0.5)],
        egui::Stroke::new(1.8, color),
    );
}

pub(super) fn draw_native_bar_lock_button(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
    id: &'static str,
    locked: bool,
    tooltip: &str,
    bar: crate::video::NativeVideoBar,
    commands: &mut Vec<NativeOverlayCommand>,
) -> egui::Rect {
    let resp = ui.interact(rect, egui::Id::unique(id), egui::Sense::click());
    draw_overlay_button_bg(painter, rect, resp.hovered(), locked);
    crate::ui_fullscreen::draw_icons::draw_seek_lock_icon(
        painter,
        rect.center(),
        rect.width().min(rect.height()) * 0.28,
        locked,
    );
    let resp = resp.hover_tip_dark(tooltip);
    // 診断 (2026-08-25): 上の native click log と対で、egui が press を widget へ配ったかを見る。
    // ポインタが矩形の中にある間は毎フレーム出す。press が届かないとき、egui がそもそも
    // ポインタをこの widget の上だと思っていないのか、思っていて配らないのかを分ける。
    if resp.clicked() {
        commands.push(NativeOverlayCommand::ToggleBarLock { bar });
    }
    resp.rect
}

fn native_top_bar_control_rect(overlay_width_points: f32, offset_from_close: usize) -> egui::Rect {
    let button_size = 28.0;
    let gap = 8.0;
    let close_x = overlay_width_points - 12.0 - button_size;
    egui::Rect::from_min_size(
        egui::pos2(
            close_x - (button_size + gap) * offset_from_close as f32,
            13.0,
        ),
        egui::vec2(button_size, button_size),
    )
}

pub(super) fn native_top_bar_lock_button_rect(
    overlay_width_points: f32,
    show_more: bool,
) -> egui::Rect {
    native_top_bar_control_rect(overlay_width_points, 1 + usize::from(show_more))
}

pub(super) fn native_top_bar_more_button_rect(overlay_width_points: f32) -> egui::Rect {
    native_top_bar_control_rect(overlay_width_points, 1)
}

#[allow(dead_code)] // Normal-size compatibility wrapper; fitted HUD callers use the `_in` form.
pub(super) fn native_seek_bar_lock_button_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    bottom_bar_height: f32,
) -> egui::Rect {
    let seek_row_height =
        (bottom_bar_height - crate::video::native_presenter::HUD_CONTROLS_ROW_HEIGHT).max(0.0);
    let controls_top = (overlay_height_points - bottom_bar_height + seek_row_height).max(0.0);
    native_seek_bar_lock_button_rect_in(
        egui::Rect::from_min_max(
            egui::pos2(0.0, controls_top),
            egui::pos2(
                overlay_width_points,
                (controls_top + crate::video::native_presenter::HUD_CONTROLS_ROW_HEIGHT)
                    .min(overlay_height_points),
            ),
        ),
        28.0,
    )
}

pub(super) fn native_seek_bar_lock_button_rect_in(
    controls_rect: egui::Rect,
    requested_button_size: f32,
) -> egui::Rect {
    let button_size = requested_button_size
        .max(0.0)
        .min(controls_rect.width().max(0.0))
        .min(controls_rect.height().max(0.0));
    let side_pad = 10.0_f32.min((controls_rect.width() - button_size).max(0.0));
    let y = controls_rect.center().y - button_size * 0.5;
    egui::Rect::from_min_size(
        egui::pos2(controls_rect.max.x - side_pad - button_size, y),
        egui::vec2(button_size, button_size),
    )
}

#[allow(dead_code)] // Normal-size compatibility wrapper; fitted HUD callers use the `_in` form.
pub(super) fn native_seek_strip_selector_button_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    bottom_bar_height: f32,
) -> egui::Rect {
    let lock = native_seek_bar_lock_button_rect(
        overlay_width_points,
        overlay_height_points,
        bottom_bar_height,
    );
    native_seek_strip_selector_button_rect_in(lock)
}

pub(super) fn native_seek_strip_selector_button_rect_in(lock: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(
        egui::pos2(lock.min.x - lock.width() - 8.0, lock.min.y),
        lock.size(),
    )
}

/// Fixed HUD film-strip icon. Keep this vector-only: symbol/emoji glyphs have repeatedly produced
/// tofu with user-selectable UI fonts.
pub(super) fn draw_seek_strip_film_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    color: egui::Color32,
) {
    let icon = egui::Rect::from_center_size(rect.center(), rect.size() * 0.62);
    let stroke = egui::Stroke::new(1.5, color);
    painter.rect_stroke(icon, 2.0, stroke, egui::StrokeKind::Inside);
    let band_h = icon.height() * 0.24;
    painter.line_segment(
        [
            egui::pos2(icon.min.x, icon.min.y + band_h),
            egui::pos2(icon.max.x, icon.min.y + band_h),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(icon.min.x, icon.max.y - band_h),
            egui::pos2(icon.max.x, icon.max.y - band_h),
        ],
        stroke,
    );
    for fraction in [0.20_f32, 0.50, 0.80] {
        let x = egui::lerp(icon.x_range(), fraction);
        let hole_size = egui::vec2(icon.width() * 0.11, band_h * 0.48);
        painter.rect_filled(
            egui::Rect::from_center_size(egui::pos2(x, icon.min.y + band_h * 0.5), hole_size),
            0.5,
            color,
        );
        painter.rect_filled(
            egui::Rect::from_center_size(egui::pos2(x, icon.max.y - band_h * 0.5), hole_size),
            0.5,
            color,
        );
    }
    for fraction in [1.0_f32 / 3.0, 2.0 / 3.0] {
        let x = egui::lerp(icon.x_range(), fraction);
        painter.line_segment(
            [
                egui::pos2(x, icon.min.y + band_h),
                egui::pos2(x, icon.max.y - band_h),
            ],
            egui::Stroke::new(1.0, color),
        );
    }
}

/// Waveform-state badge drawn over the fixed film-strip icon. Keep this vector-only so the
/// button remains independent of symbol-font coverage.
pub(super) fn draw_seek_strip_waveform_note(
    painter: &egui::Painter,
    rect: egui::Rect,
    color: egui::Color32,
) {
    let scale = rect.width().min(rect.height()) * 0.28;
    let head_radius = scale * 0.30;
    let head = rect.center() + egui::vec2(scale * 0.35, scale * 0.45);
    let stem_x = head.x + head_radius * 0.70;
    let stem_top = egui::pos2(stem_x, head.y - scale * 1.35);
    let stroke = egui::Stroke::new(1.7, color);

    painter.circle_filled(head, head_radius, color);
    painter.line_segment([egui::pos2(stem_x, head.y), stem_top], stroke);
    painter.line_segment(
        [
            stem_top,
            egui::pos2(stem_top.x + scale * 0.58, stem_top.y + scale * 0.48),
        ],
        stroke,
    );
}

fn draw_overlay_info_icon(painter: &egui::Painter, rect: egui::Rect, click_to_show: bool) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.3;
    let color = if click_to_show {
        egui::Color32::from_rgb(95, 175, 255)
    } else {
        egui::Color32::WHITE
    };
    painter.circle_stroke(c, r, egui::Stroke::new(1.5, color));
    let bar_w = r * 0.22;
    painter.line_segment(
        [
            egui::pos2(c.x, c.y - r * 0.05),
            egui::pos2(c.x, c.y + r * 0.55),
        ],
        egui::Stroke::new(bar_w, color),
    );
    painter.circle_filled(egui::pos2(c.x, c.y - r * 0.45), bar_w * 0.7, color);
    if click_to_show {
        let tip = egui::pos2(c.x + r * 0.18, c.y + r * 0.1);
        let size = r * 0.75;
        painter.add(egui::Shape::convex_polygon(
            vec![
                tip,
                tip + egui::vec2(size * 0.12, size),
                tip + egui::vec2(size * 0.42, size * 0.7),
            ],
            egui::Color32::WHITE,
            egui::Stroke::new(1.0, egui::Color32::from_rgb(30, 80, 130)),
        ));
        painter.line_segment(
            [
                tip + egui::vec2(size * 0.35, size * 0.64),
                tip + egui::vec2(size * 0.68, size * 0.95),
            ],
            egui::Stroke::new(size * 0.18, color),
        );
    }
}

/// ClickToShow の最端 hover strip。pointer は physical px から overlay points へ
/// 変換済みなので、共有定数も egui points として使う。
pub(super) fn native_panel_callout_edge_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    left: bool,
) -> egui::Rect {
    let width = crate::ui_helpers::PANEL_CALLOUT_HIT_PX.min(overlay_width_points.max(1.0));
    let x = if left {
        0.0
    } else {
        (overlay_width_points - width).max(0.0)
    };
    egui::Rect::from_min_size(egui::pos2(x, 0.0), egui::vec2(width, overlay_height_points))
}

pub(super) fn native_panel_callout_bar_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    left: bool,
) -> egui::Rect {
    let width = 20.0_f32.min(overlay_width_points.max(1.0));
    let height = (overlay_height_points * 0.24)
        .clamp(96.0, 220.0)
        .min(overlay_height_points.max(1.0));
    let x = if left {
        0.0
    } else {
        (overlay_width_points - width).max(0.0)
    };
    let y = ((overlay_height_points - height) * 0.5).max(0.0);
    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(width, height))
}

/// Phase 3 Step 3h: native video uses the same 48pt touch handle width as the
/// still-image fullscreen surface. This is intentionally local to the native
/// overlay so the still-image geometry remains untouched.
pub(super) const NATIVE_TOUCH_PANEL_HANDLE_WIDTH_PT: f32 = 48.0;

pub(super) fn native_touch_panel_handle_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    bottom_bar_height: f32,
    left: bool,
) -> egui::Rect {
    let safe_top = native_panel_top().min(overlay_height_points.max(0.0));
    let safe_bottom = (overlay_height_points - bottom_bar_height).max(0.0);
    if safe_bottom <= safe_top {
        return egui::Rect::NOTHING;
    }

    let safe_height = safe_bottom - safe_top;
    let height = (overlay_height_points * 0.24)
        .clamp(96.0, 220.0)
        .min(safe_height);
    let width = NATIVE_TOUCH_PANEL_HANDLE_WIDTH_PT.min(overlay_width_points.max(0.0) * 0.5);
    if width <= 0.0 || height <= 0.0 {
        return egui::Rect::NOTHING;
    }

    let x = if left {
        0.0
    } else {
        (overlay_width_points - width).max(0.0)
    };
    egui::Rect::from_min_size(
        egui::pos2(x, (safe_top + safe_bottom - height) * 0.5),
        egui::vec2(width, height),
    )
}

pub(super) fn native_panel_callout_arrow_direction(left: bool, open: bool) -> f32 {
    let inward = if left { 1.0 } else { -1.0 };
    if open { -inward } else { inward }
}

/// Fit the painted widget and its activation/HWND region to the same band.
pub(super) fn native_reach_rect(rect: egui::Rect, band: Option<egui::Rect>) -> Option<egui::Rect> {
    let Some(band) = band else {
        return Some(rect);
    };
    if band.height() < 96.0 {
        return None;
    }
    let height = rect.height().min(band.height());
    Some(egui::Rect::from_min_size(
        egui::pos2(
            rect.left(),
            rect.top().clamp(band.top(), band.bottom() - height),
        ),
        egui::vec2(rect.width(), height),
    ))
}

pub(super) fn draw_native_panel_callout(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    band: Option<egui::Rect>,
    left: bool,
    open: bool,
) -> bool {
    let Some(bar) = native_reach_rect(
        native_panel_callout_bar_rect(overlay_width_points, overlay_height_points, left),
        band,
    ) else {
        return false;
    };
    let mut clicked = false;
    egui::Area::new(egui::Id::unique(if left {
        "native_left_panel_callout"
    } else {
        "native_right_panel_callout"
    }))
    .order(crate::ui_helpers::PANEL_CALLOUT_ORDER)
    .fixed_pos(bar.min)
    .show(ctx, |ui| {
        ui.set_min_size(bar.size());
        let rect = egui::Rect::from_min_size(ui.min_rect().min, bar.size());
        crate::cvd_sim::add_indicator_obstacle(ctx, rect);
        let response = ui.interact(
            rect,
            egui::Id::unique(if left {
                "native_left_panel_callout_hit"
            } else {
                "native_right_panel_callout_hit"
            }),
            egui::Sense::click(),
        );
        let fill = if response.hovered() {
            egui::Color32::from_rgba_unmultiplied(48, 120, 190, 225)
        } else {
            egui::Color32::from_rgba_unmultiplied(20, 36, 54, 205)
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        ui.painter().rect_stroke(
            rect,
            4.0,
            egui::Stroke::new(1.0, egui::Color32::from_rgb(95, 175, 255)),
            egui::StrokeKind::Inside,
        );
        let center = rect.center();
        let direction = native_panel_callout_arrow_direction(left, open);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(center.x + direction * 5.5, center.y),
                egui::pos2(center.x - direction * 5.5, center.y - 8.0),
                egui::pos2(center.x - direction * 5.5, center.y + 8.0),
            ],
            egui::Color32::WHITE,
            egui::Stroke::NONE,
        ));
        clicked = response
            .hover_tip_dark(if left {
                "ジャンプパネルを開閉"
            } else {
                "情報パネルを開閉"
            })
            .clicked();
    });
    clicked
}

pub(super) fn draw_native_touch_panel_handle(
    ctx: &egui::Context,
    rect: egui::Rect,
    left: bool,
) -> bool {
    let mut clicked = false;
    egui::Area::new(egui::Id::unique(if left {
        "native_left_touch_panel_handle"
    } else {
        "native_right_touch_panel_handle"
    }))
    .order(crate::ui_helpers::PANEL_CALLOUT_ORDER)
    .fixed_pos(rect.min)
    .show(ctx, |ui| {
        ui.set_min_size(rect.size());
        let local_rect = egui::Rect::from_min_size(ui.min_rect().min, rect.size());
        crate::cvd_sim::add_indicator_obstacle(ctx, local_rect);
        let response = ui.interact(
            local_rect,
            egui::Id::unique(if left {
                "native_left_touch_panel_handle_hit"
            } else {
                "native_right_touch_panel_handle_hit"
            }),
            egui::Sense::click(),
        );
        let fill = if response.hovered() {
            egui::Color32::from_rgba_unmultiplied(65, 125, 205, 235)
        } else {
            egui::Color32::from_rgba_unmultiplied(35, 70, 115, 210)
        };
        ui.painter().rect_filled(local_rect, 4.0, fill);
        ui.painter().rect_stroke(
            local_rect,
            4.0,
            egui::Stroke::new(1.0, egui::Color32::from_rgb(95, 175, 255)),
            egui::StrokeKind::Inside,
        );
        let center = local_rect.center();
        let direction = native_panel_callout_arrow_direction(left, false);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(center.x + direction * 5.5, center.y),
                egui::pos2(center.x - direction * 5.5, center.y - 8.0),
                egui::pos2(center.x - direction * 5.5, center.y + 8.0),
            ],
            egui::Color32::WHITE,
            egui::Stroke::NONE,
        ));
        clicked = response.hover_tip_dark("パネルを開く").clicked();
    });
    clicked
}

pub(super) fn draw_native_frame_step_button(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
    id: egui::Id,
    direction: i32,
    tooltip: &str,
    hold: &mut Option<NativeFrameStepHold>,
    commands: &mut Vec<NativeOverlayCommand>,
) -> bool {
    let resp = ui.interact(rect, id, egui::Sense::click());
    draw_overlay_button_bg(painter, rect, resp.hovered(), false);
    draw_overlay_frame_step_icon(painter, rect, direction);
    let resp = resp.hover_tip_dark(tooltip);
    let (primary_down, primary_pressed) = ui
        .ctx()
        .input(|i| (i.pointer.primary_down(), i.pointer.primary_pressed()));
    let held_from_this_button = hold
        .as_ref()
        .is_some_and(|state| state.direction == direction);
    if !resp.enabled() {
        if held_from_this_button {
            *hold = None;
        }
        return false;
    }
    // egui can retain the click owner across disabled frames. Only a new press
    // may start a hold; an ended hold must not resume from that retained owner.
    let fresh_press = primary_pressed && resp.is_pointer_button_down_on();
    let down = primary_down && (held_from_this_button || fresh_press);
    let now = Instant::now();
    if down {
        match hold {
            Some(state) if state.direction == direction => {
                if now.saturating_duration_since(state.last_step_at) >= Duration::from_millis(100) {
                    state.last_step_at = now;
                    commands.push(NativeOverlayCommand::FrameStep { direction });
                }
            }
            _ => {
                *hold = Some(NativeFrameStepHold {
                    direction,
                    last_step_at: now,
                });
                commands.push(NativeOverlayCommand::FrameStep { direction });
            }
        }
    }
    down
}

/// 動画 HUD 2 段化リデザイン (Phase 4): 前/次マーカーへスキップするアイコン。
/// `direction < 0` で `|◀` (前マーカー、prev)、`direction > 0` で `▶|` (次マーカー、next)。
/// 縦バー + 三角の組み合わせ。CD プレイヤーや YouTube のチャプター移動慣習に合わせる。
/// `enabled=false` (= マーカー無し) のときは半透明グレーで描く。
pub(crate) fn draw_overlay_skip_to_marker_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    direction: i32,
    enabled: bool,
) {
    let color = if enabled {
        egui::Color32::from_rgb(238, 238, 238)
    } else {
        egui::Color32::from_rgba_unmultiplied(238, 238, 238, 90)
    };
    let stroke = egui::Stroke::new(1.8, color);
    let c = rect.center();
    let sign = if direction < 0 { -1.0 } else { 1.0 };
    // 縦バー: 進行方向側 (prev なら左、next なら右)
    let bar_x = c.x + sign * 7.0;
    painter.line_segment(
        [egui::pos2(bar_x, c.y - 8.0), egui::pos2(bar_x, c.y + 8.0)],
        stroke,
    );
    // 三角: バーへ向かう向き (prev なら左向き ◀、next なら右向き ▶)
    // バーから 2pt 内側に三角の先端を寄せて視覚的にくっつける
    let tip_x = c.x + sign * 5.0;
    let base_x = c.x - sign * 5.0;
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(tip_x, c.y),
            egui::pos2(base_x, c.y - 6.0),
            egui::pos2(base_x, c.y + 6.0),
        ],
        color,
        egui::Stroke::NONE,
    ));
}

pub(super) fn draw_overlay_frame_step_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    direction: i32,
) {
    let color = egui::Color32::from_rgb(238, 238, 238);
    let stroke = egui::Stroke::new(1.8, color);
    let c = rect.center();
    let sign = if direction < 0 { -1.0 } else { 1.0 };
    let bar_outer_x = c.x - sign * 7.0;
    let bar_inner_x = c.x - sign * 3.0;
    painter.line_segment(
        [
            egui::pos2(bar_outer_x, c.y - 8.0),
            egui::pos2(bar_outer_x, c.y + 8.0),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(bar_inner_x, c.y - 8.0),
            egui::pos2(bar_inner_x, c.y + 8.0),
        ],
        stroke,
    );
    let tip = egui::pos2(c.x + sign * 7.0, c.y);
    let back_x = c.x;
    painter.add(egui::Shape::convex_polygon(
        vec![
            tip,
            egui::pos2(back_x, c.y - 8.0),
            egui::pos2(back_x, c.y + 8.0),
        ],
        color,
        egui::Stroke::NONE,
    ));
}

/// 動画 HUD 2 段化リデザイン (Phase 6): 前/次ファイル (前/次項目) ボタン用の単純矢印アイコン。
/// `direction < 0` で上向き ↑ (= 前項目)、`direction > 0` で下向き ↓ (= 次項目)。
/// ファイル切替は上下キーに対応する操作なので、左右矢印 (= シーク操作の慣習) ではなく
/// 上下三角を使う。同じ HUD 行に並ぶ `|◀ ▶|` (skip marker) や `◀ ▶` (frame step) との
/// 衝突を避けつつ、「上=前、下=次」のキーボード規約と一致させる。
pub(crate) fn draw_overlay_arrow_icon(painter: &egui::Painter, rect: egui::Rect, direction: i32) {
    let color = egui::Color32::from_rgb(238, 238, 238);
    let c = rect.center();
    let sign = if direction < 0 { -1.0 } else { 1.0 };
    // 三角: 進行方向側 (prev=上向き、next=下向き)
    let tip_y = c.y + sign * 7.0;
    let base_y = c.y - sign * 4.0;
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(c.x, tip_y),
            egui::pos2(c.x - 6.0, base_y),
            egui::pos2(c.x + 6.0, base_y),
        ],
        color,
        egui::Stroke::NONE,
    ));
    // 軸線 (アイテム列を示唆): 三角の反対側に短い縦線
    let stroke = egui::Stroke::new(1.8, color);
    let line_far = c.y - sign * 8.0;
    painter.line_segment([egui::pos2(c.x, base_y), egui::pos2(c.x, line_far)], stroke);
}

/// 動画 HUD 2 段化リデザイン (Phase 5): キャプチャパレットの「ファイル保存」ボタン用アイコン。
/// 単純な下向き矢印 + ベースライン (ファイル保存の universal アイコン)。
/// フロッピーディスクはレトロすぎる + camera との視覚的衝突を避けるため使わない。
pub(super) fn draw_overlay_save_icon(painter: &egui::Painter, rect: egui::Rect) {
    let color = egui::Color32::from_rgb(238, 238, 238);
    let stroke = egui::Stroke::new(1.8, color);
    let c = rect.center();
    // 縦線 (矢印の軸): center 上下に伸びる
    painter.line_segment(
        [egui::pos2(c.x, c.y - 7.0), egui::pos2(c.x, c.y + 3.0)],
        stroke,
    );
    // 矢印頭 (下向き三角): 線の下端に
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(c.x, c.y + 6.0),
            egui::pos2(c.x - 4.5, c.y + 0.0),
            egui::pos2(c.x + 4.5, c.y + 0.0),
        ],
        color,
        egui::Stroke::NONE,
    ));
    // ベースライン (ファイルを示す横線): 矢印の下に
    painter.line_segment(
        [
            egui::pos2(c.x - 7.0, c.y + 9.0),
            egui::pos2(c.x + 7.0, c.y + 9.0),
        ],
        stroke,
    );
}

pub(super) fn draw_overlay_camera_icon(painter: &egui::Painter, rect: egui::Rect) {
    let color = egui::Color32::from_rgb(238, 238, 238);
    let stroke = egui::Stroke::new(1.6, color);
    let body =
        egui::Rect::from_center_size(rect.center() + egui::vec2(0.0, 2.0), egui::vec2(18.0, 13.0));
    painter.rect_stroke(body, 2.0, stroke, egui::StrokeKind::Inside);
    let hump = egui::Rect::from_min_size(
        egui::pos2(body.min.x + 3.0, body.min.y - 4.0),
        egui::vec2(7.0, 4.0),
    );
    painter.rect_filled(hump, 1.2, color);
    painter.circle_stroke(body.center(), 4.1, stroke);
    painter.circle_filled(body.center(), 1.7, color);
}

pub(super) fn draw_overlay_tile_grid_icon(painter: &egui::Painter, rect: egui::Rect) {
    let cell = 7.0;
    let gap = 3.0;
    let total = cell * 2.0 + gap;
    let start = rect.center() - egui::vec2(total * 0.5, total * 0.5);
    for row in 0..2 {
        for col in 0..2 {
            let min = start + egui::vec2((cell + gap) * col as f32, (cell + gap) * row as f32);
            painter.rect_filled(
                egui::Rect::from_min_size(min, egui::vec2(cell, cell)),
                1.5,
                egui::Color32::from_rgb(238, 238, 238),
            );
        }
    }
}

pub(super) fn draw_overlay_grid_density_icon(painter: &egui::Painter, rect: egui::Rect, n: usize) {
    let n = n.max(2) as f32;
    let inner = 17.0_f32;
    let gap = if n >= 5.0 { 1.2 } else { 2.0 };
    let cell = ((inner - gap * (n - 1.0)) / n).max(1.0);
    let total = cell * n + gap * (n - 1.0);
    let start = rect.center() - egui::vec2(total * 0.5, total * 0.5);
    let rounding = if cell >= 4.0 { 1.0 } else { 0.5 };
    for row in 0..(n as usize) {
        for col in 0..(n as usize) {
            let min = start + egui::vec2((cell + gap) * col as f32, (cell + gap) * row as f32);
            painter.rect_filled(
                egui::Rect::from_min_size(min, egui::vec2(cell, cell)),
                rounding,
                egui::Color32::from_rgb(238, 238, 238),
            );
        }
    }
}

pub(super) fn draw_overlay_perf_graph_icon(painter: &egui::Painter, rect: egui::Rect) {
    let left = rect.min.x + 6.0;
    let right = rect.max.x - 5.0;
    let top = rect.min.y + 7.0;
    let bottom = rect.max.y - 6.0;
    painter.line_segment(
        [egui::pos2(left, bottom), egui::pos2(right, bottom)],
        egui::Stroke::new(1.0, egui::Color32::from_gray(140)),
    );
    let points = [
        egui::pos2(left, bottom - 3.0),
        egui::pos2(left + 5.0, bottom - 9.0),
        egui::pos2(left + 10.0, bottom - 5.0),
        egui::pos2(left + 15.0, top + 2.0),
        egui::pos2(right, bottom - 12.0),
    ];
    painter.add(egui::Shape::line(
        points.to_vec(),
        egui::Stroke::new(1.7, egui::Color32::from_rgb(170, 230, 255)),
    ));
}

pub(crate) fn draw_overlay_vst3_top_icon(painter: &egui::Painter, rect: egui::Rect) {
    // 3 文字を等幅・gap 固定で並べることで proportional font 風の重なりを回避する。
    // 旧実装は V/S/T それぞれ独立座標だったため stroke 込みで S と T が重なっていた。
    let color = egui::Color32::from_rgb(238, 238, 238);
    let stroke = egui::Stroke::new(1.5, color);
    let c = rect.center();
    let char_w = 5.5_f32;
    let gap = 2.0_f32;
    let char_h = 10.0_f32;
    let group_w = 3.0 * char_w + 2.0 * gap;
    let top = c.y - char_h * 0.5;
    let bot = c.y + char_h * 0.5;
    let mid = c.y;
    let left = c.x - group_w * 0.5;

    // V
    let v_x0 = left;
    let v_x1 = v_x0 + char_w;
    let v_xc = (v_x0 + v_x1) * 0.5;
    painter.line_segment([egui::pos2(v_x0, top), egui::pos2(v_xc, bot)], stroke);
    painter.line_segment([egui::pos2(v_x1, top), egui::pos2(v_xc, bot)], stroke);

    // S (zigzag polyline)
    let s_x0 = v_x1 + gap;
    let s_x1 = s_x0 + char_w;
    for [a, b] in [
        [egui::pos2(s_x1, top), egui::pos2(s_x0, top)],
        [egui::pos2(s_x0, top), egui::pos2(s_x0, mid)],
        [egui::pos2(s_x0, mid), egui::pos2(s_x1, mid)],
        [egui::pos2(s_x1, mid), egui::pos2(s_x1, bot)],
        [egui::pos2(s_x1, bot), egui::pos2(s_x0, bot)],
    ] {
        painter.line_segment([a, b], stroke);
    }

    // T
    let t_x0 = s_x1 + gap;
    let t_x1 = t_x0 + char_w;
    let t_xc = (t_x0 + t_x1) * 0.5;
    painter.line_segment([egui::pos2(t_x0, top), egui::pos2(t_x1, top)], stroke);
    painter.line_segment([egui::pos2(t_xc, top), egui::pos2(t_xc, bot)], stroke);
}

pub(crate) fn draw_overlay_close_icon(painter: &egui::Painter, rect: egui::Rect) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.26;
    let stroke = egui::Stroke::new(2.0, egui::Color32::from_rgb(242, 242, 242));
    painter.line_segment([c + egui::vec2(-r, -r), c + egui::vec2(r, r)], stroke);
    painter.line_segment([c + egui::vec2(r, -r), c + egui::vec2(-r, r)], stroke);
}

/// ウィンドウ / 全画面 切り替えボタンのアイコン。タイトルバー付きの矩形 (= 一般的な
/// 「ウィンドウ」表現) を線で描く。トグルなので状態非依存の固定アイコン。
pub(crate) fn draw_overlay_window_toggle_icon(painter: &egui::Painter, rect: egui::Rect) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.30;
    let stroke = egui::Stroke::new(2.0, egui::Color32::from_rgb(242, 242, 242));
    let win = egui::Rect::from_center_size(c, egui::vec2(s * 2.0, s * 1.7));
    painter.line_segment([win.left_top(), win.right_top()], stroke);
    painter.line_segment([win.right_top(), win.right_bottom()], stroke);
    painter.line_segment([win.right_bottom(), win.left_bottom()], stroke);
    painter.line_segment([win.left_bottom(), win.left_top()], stroke);
    let title_y = win.top() + s * 0.55;
    painter.line_segment(
        [
            egui::pos2(win.left(), title_y),
            egui::pos2(win.right(), title_y),
        ],
        stroke,
    );
}

/// 「音声モード」ボタンのアイコン: 8 分音符 (♪)。動画→音声モード (Inc 7) のトグル。
/// フォント非依存に painter で描く (絵文字 tofu 回避、CLAUDE.md グリフポリシー)。
pub(crate) fn draw_overlay_music_note_icon(painter: &egui::Painter, rect: egui::Rect) {
    let color = egui::Color32::from_rgb(242, 242, 242);
    let stroke = egui::Stroke::new(2.0, color);
    let c = rect.center();
    // 符頭 (塗りつぶし円、左下)。
    let head = egui::pos2(c.x - 3.5, c.y + 5.0);
    painter.circle_filled(head, 3.5, color);
    // 符幹 (符頭の右端から上へ)。
    let stem_x = head.x + 3.0;
    let stem_top = egui::pos2(stem_x, c.y - 7.0);
    painter.line_segment([egui::pos2(stem_x, head.y), stem_top], stroke);
    // 旗 (符幹の頂点から右下へ)。
    painter.line_segment(
        [stem_top, egui::pos2(stem_top.x + 5.0, stem_top.y + 5.5)],
        stroke,
    );
}

/// 「動画に戻る」ボタンのアイコン: 画面枠 + 中央の再生三角 (= 映像)。音声モード (Inc 7) の
/// 音楽ビュー上バーから動画表示へ戻すのに使う。フォント非依存に painter で描く。
/// (native HUD 側には「動画に戻る」概念が無く bin の音楽ビューからのみ使うので、lib 側の
/// コピーでは未使用になる = dead_code 抑止。)
#[allow(dead_code)]
pub(crate) fn draw_overlay_video_icon(painter: &egui::Painter, rect: egui::Rect) {
    let color = egui::Color32::from_rgb(242, 242, 242);
    let stroke = egui::Stroke::new(2.0, color);
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.30;
    let screen = egui::Rect::from_center_size(c, egui::vec2(s * 2.0, s * 1.5));
    painter.line_segment([screen.left_top(), screen.right_top()], stroke);
    painter.line_segment([screen.right_top(), screen.right_bottom()], stroke);
    painter.line_segment([screen.right_bottom(), screen.left_bottom()], stroke);
    painter.line_segment([screen.left_bottom(), screen.left_top()], stroke);
    // 中央に小さな再生三角 (▶)。
    let tr = s * 0.5;
    let tri = vec![
        egui::pos2(c.x - tr * 0.5, c.y - tr),
        egui::pos2(c.x - tr * 0.5, c.y + tr),
        egui::pos2(c.x + tr * 0.7, c.y),
    ];
    painter.add(egui::Shape::convex_polygon(tri, color, egui::Stroke::NONE));
}

pub(super) fn draw_overlay_vst3_gui_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    hovered: bool,
    visible: bool,
    enabled: bool,
) {
    draw_overlay_button_bg(painter, rect, hovered, visible);
    let color = if !enabled {
        egui::Color32::from_gray(84)
    } else if visible {
        egui::Color32::from_rgb(245, 132, 28)
    } else {
        egui::Color32::from_gray(132)
    };
    let fill = if visible {
        egui::Color32::from_rgba_unmultiplied(245, 132, 28, 34)
    } else {
        egui::Color32::from_rgba_unmultiplied(132, 132, 132, 20)
    };
    let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(15.0, 12.0));
    painter.rect_filled(icon_rect, 2.0, fill);
    painter.rect_stroke(
        icon_rect,
        2.0,
        egui::Stroke::new(1.8, color),
        egui::StrokeKind::Inside,
    );
}

pub(super) fn native_checkmark_rect(overlay_width_points: f32, top: f32) -> egui::Rect {
    let radius = 18.0;
    let center = egui::pos2((overlay_width_points - 30.0).max(radius), top + radius);
    egui::Rect::from_center_size(center, egui::vec2(radius * 2.2, radius * 2.2))
}

pub(super) fn draw_native_checkmark(ctx: &egui::Context, overlay_width_points: f32, top: f32) {
    egui::Area::new(egui::Id::unique("native_video_checkmark"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            let radius = 18.0;
            let rect = native_checkmark_rect(overlay_width_points, top);
            // The Area starts at the origin; reserve the painted mark, not its
            // large allocation extending from the origin to the mark.
            crate::cvd_sim::add_indicator_obstacle(ctx, rect);
            let center = rect.center();
            ui.allocate_rect(rect, egui::Sense::hover());
            let painter = ui.painter();
            painter.circle_filled(
                center,
                radius,
                egui::Color32::from_rgba_unmultiplied(22, 154, 84, 226),
            );
            painter.circle_stroke(
                center,
                radius,
                egui::Stroke::new(
                    1.0,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 90),
                ),
            );
            painter.line_segment(
                [
                    center + egui::vec2(-7.0, 0.5),
                    center + egui::vec2(-2.0, 6.0),
                ],
                egui::Stroke::new(3.0, egui::Color32::WHITE),
            );
            painter.line_segment(
                [
                    center + egui::vec2(-2.0, 6.0),
                    center + egui::vec2(8.0, -7.0),
                ],
                egui::Stroke::new(3.0, egui::Color32::WHITE),
            );
        });
}

pub(super) fn draw_native_center_status(
    ctx: &egui::Context,
    overlay_height_points: f32,
    content_rect: egui::Rect,
    title: &str,
    body: Option<&str>,
    is_error: bool,
) -> egui::Rect {
    // Passive status only. It must occupy just the box it draws: an `Area` registers a widget
    // at its own rect even with `interactable(false)`, and egui's hit test discards any widget a
    // front widget in another layer fully contains - so a full-screen passive Area makes every
    // HUD button under it unclickable while it shows. Same defect as the toast; see
    // `draw_native_toast`. `interactable(false)` stays: it also keeps the box itself from eating
    // the right-click release that closes a broken video.
    let available_w = (content_rect.width() - 48.0).max(120.0);
    let box_w = if body.is_some() {
        content_rect.width().clamp(360.0, 720.0).min(available_w)
    } else {
        (title.chars().count() as f32 * 18.0 + 72.0)
            .clamp(180.0, 420.0)
            .min(available_w)
    };
    let title_color = if is_error {
        egui::Color32::from_rgb(255, 120, 120)
    } else {
        egui::Color32::from_rgb(238, 238, 238)
    };
    let body_color = ctx.global_style().visuals.text_color();
    let (title_galley, body_galley) = ctx.fonts_mut(|fonts| {
        let mut job = egui::text::LayoutJob::simple(
            title.to_owned(),
            egui::FontId::proportional(if body.is_some() { 22.0 } else { 20.0 }),
            title_color,
            box_w - 24.0,
        );
        job.halign = egui::Align::Center;
        if body.is_some() {
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
        }
        (
            fonts.layout_job(job),
            body.map(|body| {
                let mut job = egui::text::LayoutJob::simple(
                    body.to_owned(),
                    egui::FontId::proportional(14.0),
                    body_color,
                    box_w - 44.0,
                );
                job.halign = egui::Align::Center;
                let galley = fonts.layout_job(job.clone());
                let max_body_height = (overlay_height_points - 48.0).max(132.0) - 52.0 - 14.0;
                if galley.size().y <= max_body_height {
                    galley
                } else {
                    // Use actual row bounds so fallback fonts and explicit newlines
                    // obey the same height limit as the box and HUD region.
                    job.wrap.max_rows = galley
                        .rows
                        .iter()
                        .take_while(|row| row.rect().bottom() <= max_body_height)
                        .count();
                    fonts.layout_job(job)
                }
            }),
        )
    });
    let box_h = if let Some(body) = &body_galley {
        (body.size().y + 52.0 + 14.0)
            .max(132.0)
            .min((overlay_height_points - 48.0).max(132.0))
    } else {
        // One row retains the 62pt box; row heights depend on the font.
        (title_galley.size().y + 12.0).max(62.0)
    };
    // T28: decide once during paint; the HUD region uses this returned rectangle.
    let rect = egui::Rect::from_center_size(
        egui::pos2(content_rect.center().x, overlay_height_points * 0.5),
        egui::vec2(box_w, box_h),
    );
    let area = egui::Area::new(egui::Id::unique("native_video_center_status"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            let painter = ui.painter().clone();
            let painter = &painter;
            painter.rect_filled(
                rect,
                8.0,
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 214),
            );
            let title_center = if body.is_some() {
                egui::pos2(rect.center().x, rect.top() + 26.0)
            } else {
                rect.center()
            };
            painter.galley(
                title_center - egui::vec2(0.0, title_galley.size().y * 0.5),
                title_galley.clone(),
                title_color,
            );
            if let Some(galley) = &body_galley {
                painter.galley(
                    egui::pos2(rect.center().x, rect.top() + 52.0),
                    galley.clone(),
                    ui.visuals().text_color(),
                );
            }
        });
    crate::cvd_sim::add_indicator_obstacle(ctx, area.response.rect);
    rect
}

pub(super) fn draw_native_toast(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    toast: &NativeOverlayToast,
) -> Option<egui::Rect> {
    let elapsed = toast.started_at.elapsed().as_secs_f32();
    let alpha = toast.opacity_at(elapsed);
    if alpha <= 0.0 {
        return None;
    }
    // **この Area は自分が描く矩形ぶんだけを占める。画面全体にしない。**
    // egui の `Area` は `interactable(false)` でも自分の矩形にウィジェットを 1 つ登録する
    // (sense が click から hover に下がるだけ)。そして egui の hit test は「別レイヤーの
    // 手前のウィジェットに完全に覆われたウィジェット」を捨てる。画面全体を占める受動的な
    // Area があると、その下の HUD ボタンがトースト表示中ずっと hover もクリックもできなく
    // なる (実機報告 2026-08-25: 固定トグルのトースト直後、下部バーの鍵が 1 回目のクリック
    // で反応しない)。`interactable(false)` だけでは足りず、矩形も実描画に合わせる必要がある。
    let full_rect = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(overlay_width_points, overlay_height_points),
    );
    let font = egui::FontId::proportional(if toast.centered { 24.0 } else { 16.0 });
    let galley = ctx.fonts_mut(|fonts| {
        fonts.layout_no_wrap(toast.text.clone(), font.clone(), egui::Color32::WHITE)
    });
    let padding = if toast.centered {
        egui::vec2(28.0, 18.0)
    } else {
        egui::vec2(16.0, 10.0)
    };
    let max_w = (overlay_width_points - 40.0).max(160.0);
    let size = egui::vec2(
        (galley.size().x + padding.x * 2.0).min(max_w),
        galley.size().y + padding.y * 2.0,
    );
    let rect = if toast.centered {
        // 中央 (full_rect.center().y) はレジューム picker の二重円
        // (半径 56) と完全に被る。HUD top バー (上端 ~60px) と picker top
        // (center_y - 56) の間に収めるため、上から 30% の位置に置く。
        // 最小 80px は極端に低い窓 (= 30% が HUD バーに食い込む) 用の床。
        let centered_y = (full_rect.min.y + full_rect.height() * 0.30).max(full_rect.min.y + 80.0);
        egui::Rect::from_center_size(egui::pos2(full_rect.center().x, centered_y), size)
    } else {
        egui::Rect::from_min_size(
            egui::pos2(full_rect.max.x - size.x - 20.0, full_rect.min.y + 62.0),
            size,
        )
    };
    let area_rect = rect.expand(4.0);
    egui::Area::new(egui::Id::unique("native_video_toast"))
        .order(egui::Order::Tooltip)
        .fixed_pos(area_rect.min)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_min_size(area_rect.size());
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                8.0,
                egui::Color32::from_rgba_unmultiplied(24, 24, 28, (alpha * 224.0) as u8),
            );
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                &toast.text,
                font,
                egui::Color32::from_rgba_unmultiplied(255, 255, 255, (alpha * 255.0) as u8),
            );
        });
    Some(area_rect)
}

pub(super) fn native_ring_guide_overlay_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    pixels_per_point: f32,
    guide: &NativeOverlayRingGuide,
) -> egui::Rect {
    let margin = 16.0;
    let usable_w = (overlay_width_points - margin * 2.0).max(120.0);
    let usable_h = (overlay_height_points - margin * 2.0).max(120.0);
    let radius = ring_guide_radius(overlay_width_points, overlay_height_points);
    let size = ((radius + 116.0) * 2.0).min(usable_w).min(usable_h);
    let center = guide.center_client_px.map_or_else(
        || egui::pos2(overlay_width_points * 0.5, overlay_height_points * 0.5),
        |pos| {
            let ppp = pixels_per_point;
            egui::pos2(pos.x / ppp, pos.y / ppp)
        },
    );
    egui::Rect::from_center_size(center, egui::vec2(size, size))
}

pub(super) fn draw_native_ring_guide_overlay(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    pixels_per_point: f32,
    guide: &NativeOverlayRingGuide,
) -> Option<egui::Rect> {
    let outer_rect = native_ring_guide_overlay_rect(
        overlay_width_points,
        overlay_height_points,
        pixels_per_point,
        guide,
    );
    let radius = ((outer_rect.width().min(outer_rect.height()) - 224.0) * 0.5).clamp(120.0, 164.0);
    let area_response = egui::Area::new(egui::Id::unique("native_video_ring_guide_overlay"))
        .order(egui::Order::Foreground)
        .fixed_pos(outer_rect.min)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_min_size(outer_rect.size());
            let panel_rect = egui::Rect::from_min_size(ui.min_rect().min, outer_rect.size());
            let center = panel_rect.center();
            let painter = ui.painter();
            let inner_radius = 62.0_f32;
            let outer_radius = radius + 46.0;
            let label_radius = (inner_radius + outer_radius) * 0.5;
            for (idx, unit) in native_ring_direction_units().iter().enumerate() {
                let is_selected = guide.selected_slot == Some(idx);
                let fill = if is_selected {
                    egui::Color32::from_rgba_unmultiplied(72, 126, 190, 218)
                } else {
                    egui::Color32::from_black_alpha(118)
                };
                let stroke = if is_selected {
                    egui::Stroke::new(2.0, egui::Color32::WHITE)
                } else {
                    egui::Stroke::new(1.0, egui::Color32::from_white_alpha(120))
                };
                draw_native_annular_segment(
                    painter,
                    center,
                    inner_radius,
                    outer_radius,
                    idx,
                    fill,
                    stroke,
                );
                let action_label = guide
                    .slots
                    .get(idx)
                    .map(|slot| slot.action_label.as_str())
                    .unwrap_or("");
                draw_native_ring_segment_label(
                    painter,
                    center + *unit * label_radius,
                    &truncate_overlay_text(action_label, 11),
                    is_selected,
                );
            }
        });

    Some(area_response.response.rect)
}

fn ring_guide_radius(overlay_width_points: f32, overlay_height_points: f32) -> f32 {
    (overlay_width_points.min(overlay_height_points) * 0.20).clamp(144.0, 164.0)
}

fn draw_native_annular_segment(
    painter: &egui::Painter,
    center: egui::Pos2,
    inner_radius: f32,
    outer_radius: f32,
    idx: usize,
    fill: egui::Color32,
    stroke: egui::Stroke,
) {
    let mid = native_ring_direction_angle_rad(idx);
    let half = std::f32::consts::PI / 8.0;
    let start = mid - half;
    let end = mid + half;
    let steps = 8;
    let mut outer_points = Vec::with_capacity(steps + 1);
    let mut inner_points = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = start + (end - start) * i as f32 / steps as f32;
        outer_points.push(native_ring_point(center, outer_radius, t));
        inner_points.push(native_ring_point(center, inner_radius, t));
    }
    for i in 0..steps {
        painter.add(egui::Shape::convex_polygon(
            vec![
                outer_points[i],
                outer_points[i + 1],
                inner_points[i + 1],
                inner_points[i],
            ],
            fill,
            egui::Stroke::NONE,
        ));
    }
    painter.add(egui::Shape::line(outer_points.clone(), stroke));
    painter.add(egui::Shape::line(inner_points.clone(), stroke));
    painter.line_segment([outer_points[0], inner_points[0]], stroke);
    painter.line_segment(
        [*outer_points.last().unwrap(), *inner_points.last().unwrap()],
        stroke,
    );
}

fn draw_native_ring_segment_label(
    painter: &egui::Painter,
    center: egui::Pos2,
    text: &str,
    selected: bool,
) {
    let font = egui::FontId::proportional(if selected { 14.5 } else { 13.5 });
    let color = egui::Color32::WHITE;
    let galley = painter.layout_no_wrap(text.to_string(), font, color);
    let padding = egui::vec2(8.0, 4.0);
    let rect = egui::Rect::from_center_size(center, galley.size() + padding * 2.0);
    painter.rect_filled(
        rect,
        4.0,
        if selected {
            egui::Color32::from_rgba_unmultiplied(22, 44, 72, 232)
        } else {
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, 214)
        },
    );
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(
            if selected { 1.4 } else { 1.0 },
            egui::Color32::from_white_alpha(if selected { 210 } else { 150 }),
        ),
        egui::StrokeKind::Outside,
    );
    painter.galley(rect.min + padding, galley, color);
}

fn native_ring_direction_angle_rad(idx: usize) -> f32 {
    match idx {
        0 => -std::f32::consts::FRAC_PI_2,
        1 => -std::f32::consts::FRAC_PI_4,
        2 => 0.0,
        3 => std::f32::consts::FRAC_PI_4,
        4 => std::f32::consts::FRAC_PI_2,
        5 => std::f32::consts::FRAC_PI_4 * 3.0,
        6 => std::f32::consts::PI,
        _ => -std::f32::consts::FRAC_PI_4 * 3.0,
    }
}

fn native_ring_point(center: egui::Pos2, radius: f32, angle: f32) -> egui::Pos2 {
    center + egui::vec2(angle.cos() * radius, angle.sin() * radius)
}

fn native_ring_direction_units() -> &'static [egui::Vec2; 8] {
    const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
    const UNITS: [egui::Vec2; 8] = [
        egui::Vec2::new(0.0, -1.0),
        egui::Vec2::new(D, -D),
        egui::Vec2::new(1.0, 0.0),
        egui::Vec2::new(D, D),
        egui::Vec2::new(0.0, 1.0),
        egui::Vec2::new(-D, D),
        egui::Vec2::new(-1.0, 0.0),
        egui::Vec2::new(-D, -D),
    ];
    &UNITS
}

#[cfg(test)]
mod ring_guide_tests {
    use super::*;

    #[test]
    fn calculated_native_ring_picker_height_fits_and_selected_end_is_reachable() {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
        use std::sync::{Arc, Mutex};
        for ppp in [1.0, 2.0] {
            for size in [egui::vec2(720.0, 900.0), egui::vec2(360.0, 240.0)] {
                for drill in [false, true] {
                    let captured = Arc::new(Mutex::new(None));
                    let captured_draw = Arc::clone(&captured);
                    let picker = NativeOverlayRingPicker {
                        style: crate::video::native_presenter::NativeOverlayRingPickerStyle::Picker,
                        title: "ピッカー / 動画の表示と補正と画質設定を確認する見出し".into(),
                        rows: (0..14)
                            .map(|idx| super::super::NativeOverlayRingPickerRow {
                                label: format!("設定 {idx}"),
                                value: "現在の値".into(),
                            })
                            .collect(),
                        selected_row: Some(13),
                        footer: "上下:選択  左右:変更  A:一覧  B/X:確定".into(),
                        drill: drill.then(|| super::super::NativeOverlayRingPickerDrill {
                            title: "項目一覧の表示と補正と画質設定を確認する長い見出し".into(),
                            items: (0..14).map(|idx| format!("項目 {idx}")).collect(),
                            selected: 13,
                            footer: "上下:選択  A:選択  B/X:確定して閉じる".into(),
                        }),
                    };
                    let mut fonts_ready = false;
                    let mut harness = crate::test_ui::builder()
                        .with_size(size)
                        .with_pixels_per_point(ppp)
                        .build_ui(move |root_ui| {
                            let ctx = &root_ui.ctx().clone();

                            if !fonts_ready {
                                crate::ui_fonts::configure_fonts(ctx);
                                fonts_ready = true;
                                ctx.request_repaint();
                                return;
                            }
                            *captured_draw.lock().unwrap() =
                                Some(draw_native_ring_picker_overlay_layout(
                                    ctx, size.x, size.y, &picker,
                                ));
                        });
                    harness.run();
                    let layout = captured.lock().unwrap().unwrap();
                    if size.y == 900.0 {
                        assert_eq!(layout.drawn_rows, 14, "ample space must show every row");
                    } else {
                        assert!(
                            (1..14).contains(&layout.drawn_rows),
                            "constrained picker must paginate"
                        );
                    }
                    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
                    let inner = layout.panel.shrink(15.0); // frame margin + stroke
                    ScrollLayout {
                        inner,
                        content: layout.content.size(),
                        offset: egui::Vec2::ZERO,
                    }
                    .assert_height(HeightExpectation::Fits, bounds, ppp);
                    assert!(
                        inner.expand(1.0 / ppp).contains_rect(layout.content),
                        "content escaped calculated panel"
                    );
                    assert!(
                        layout
                            .panel
                            .expand(1.0 / ppp)
                            .contains_rect(layout.actual_panel),
                        "Area grew beyond calculated height"
                    );
                    assert!(
                        inner.contains_rect(
                            layout.selected.expect("selected final item must be drawn")
                        ),
                        "final item clipped"
                    );
                }
            }
        }
    }

    #[test]
    fn native_ring_guide_center_converts_client_pixels_to_points() {
        let guide = NativeOverlayRingGuide {
            heading: String::new(),
            detail: String::new(),
            selected_slot: None,
            center_client_px: Some(egui::pos2(300.0, 150.0)),
            slots: Vec::new(),
        };

        let rect = native_ring_guide_overlay_rect(800.0, 600.0, 1.5, &guide);

        assert!((rect.center().x - 200.0).abs() < 0.01, "{rect:?}");
        assert!((rect.center().y - 100.0).abs() < 0.01, "{rect:?}");
    }

    #[test]
    fn native_video_touch_help_uses_the_shared_center_tap_rectangle() {
        let viewport = egui::Rect::from_min_size(egui::pos2(17.0, 23.0), egui::vec2(1200.0, 800.0));
        let layout = native_video_touch_first_run_help_layout(viewport);

        assert_eq!(
            layout.center_tap_rect,
            crate::touch_input::center_tap_rect(viewport)
        );
    }

    /// The side labels must sit in the strip they describe. Centring them in
    /// the screen half puts them under the centre rectangle, because a half is
    /// centred at 25% / 75% and the rectangle already starts at 34%.
    #[test]
    fn native_video_touch_help_side_labels_stay_clear_of_the_centre_rectangle() {
        for width in [480.0_f32, 800.0, 1200.0, 3840.0] {
            let viewport =
                egui::Rect::from_min_size(egui::pos2(17.0, 23.0), egui::vec2(width, 800.0));
            let layout = native_video_touch_first_run_help_layout(viewport);

            assert!(
                layout.left_label_x < layout.center_tap_rect.min.x,
                "left label at {} runs into the centre rect starting at {} (width {width})",
                layout.left_label_x,
                layout.center_tap_rect.min.x,
            );
            assert!(
                layout.right_label_x > layout.center_tap_rect.max.x,
                "right label at {} runs into the centre rect ending at {} (width {width})",
                layout.right_label_x,
                layout.center_tap_rect.max.x,
            );
            // Each label is the midpoint of its own strip, so it has the same
            // room on both sides as the strip allows.
            let left_room = layout.left_label_x - viewport.min.x;
            assert!(
                (left_room - (layout.center_tap_rect.min.x - layout.left_label_x)).abs() < 0.01,
                "left label is not centred in its strip (width {width})",
            );
        }
    }
}

// Before the first draw there is no font/layout pass. Keep this existing size
// estimate only for that initial native HWND region; subsequent regions use
// the actual rectangle returned by draw_native_ring_picker_overlay.
pub(super) fn native_ring_picker_overlay_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    picker: &NativeOverlayRingPicker,
) -> egui::Rect {
    let margin = 16.0;
    let usable_w = (overlay_width_points - margin * 2.0).max(120.0);
    let usable_h = (overlay_height_points - margin * 2.0).max(120.0);
    let row_h = 32.0;
    let desired_w = (overlay_width_points * 0.60).clamp(340.0, 560.0);
    let panel_w = desired_w.min(usable_w);
    let desired_h = if let Some(drill) = picker.drill.as_ref() {
        104.0 + row_h * drill.items.len().max(1) as f32
    } else {
        96.0 + row_h * picker.rows.len() as f32
    };
    let panel_h = desired_h.min(usable_h);
    egui::Rect::from_center_size(
        egui::pos2(overlay_width_points * 0.5, overlay_height_points * 0.5),
        egui::vec2(panel_w, panel_h),
    )
}

pub(super) fn draw_native_ring_picker_overlay(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    picker: &NativeOverlayRingPicker,
) -> Option<egui::Rect> {
    Some(
        draw_native_ring_picker_overlay_layout(
            ctx,
            overlay_width_points,
            overlay_height_points,
            picker,
        )
        .actual_panel,
    )
}

#[allow(dead_code)] // Actual content/selection geometry is also checked headlessly.
#[derive(Clone, Copy)]
struct RingPickerDrawnLayout {
    panel: egui::Rect,
    actual_panel: egui::Rect,
    content: egui::Rect,
    selected: Option<egui::Rect>,
    drawn_rows: usize,
}

fn draw_native_ring_picker_overlay_layout(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    picker: &NativeOverlayRingPicker,
) -> RingPickerDrawnLayout {
    let fallback_rect =
        native_ring_picker_overlay_rect(overlay_width_points, overlay_height_points, picker);
    let frame = egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(0, 0, 0, 224))
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_white_alpha(90)))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::same(14));
    let frame_margin = frame.total_margin().sum();
    let inner_w = (fallback_rect.width() - frame_margin.x).max(1.0);
    let layout_text = |text: String, size, color| {
        ctx.fonts_mut(|fonts| fonts.layout(text, egui::FontId::proportional(size), color, inner_w))
    };
    let heading = layout_text(
        truncate_overlay_text(&picker.title, 36),
        17.0,
        egui::Color32::WHITE,
    );
    let subtitle = picker.drill.as_ref().map(|drill| {
        layout_text(
            truncate_overlay_text(&drill.title, 36),
            14.0,
            egui::Color32::from_white_alpha(200),
        )
    });
    let footer = layout_text(
        truncate_overlay_text(
            picker
                .drill
                .as_ref()
                .map_or(&picker.footer, |drill| &drill.footer),
            54,
        ),
        12.0,
        egui::Color32::from_white_alpha(190),
    );
    let row_h = 32.0;
    // All widgets below use these very galleys and zero item spacing. The
    // frame (including its stroke), gaps and text are therefore counted once.
    let chrome_h = frame_margin.y
        + heading.size().y
        + 6.0
        + footer.size().y
        + 8.0
        + subtitle
            .as_ref()
            .map_or(0.0, |galley| galley.size().y + 8.0);
    let row_count = picker
        .drill
        .as_ref()
        .map_or(picker.rows.len(), |drill| drill.items.len());
    let panel_h =
        (chrome_h + row_h * row_count.max(1) as f32).min((overlay_height_points - 32.0).max(120.0));
    let panel_rect = egui::Rect::from_center_size(
        fallback_rect.center(),
        egui::vec2(fallback_rect.width(), panel_h),
    );
    let visible_rows = (((panel_h - chrome_h).max(row_h) / row_h).floor() as usize)
        .max(1)
        .min(row_count.max(1));
    let mut content_rect = egui::Rect::NOTHING;
    let mut selected_rect = None;
    let mut drawn_rows = 0;
    let selected_row = picker
        .selected_row
        .map(|row| row.min(picker.rows.len().saturating_sub(1)));

    let area_response = egui::Area::new(egui::Id::unique("native_video_ring_picker_overlay"))
        .order(egui::Order::Foreground)
        .fixed_pos(panel_rect.min)
        .interactable(false)
        .show(ctx, |ui| {
            ui.set_min_size(panel_rect.size());
            frame.show(ui, |ui| {
                ui.set_width(inner_w);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(heading.clone());
                ui.add_space(6.0);
                if let Some(drill) = picker.drill.as_ref() {
                    ui.label(subtitle.as_ref().unwrap().clone());
                    ui.add_space(8.0);
                    let selected = drill.selected.min(drill.items.len().saturating_sub(1));
                    let start = selected
                        .saturating_sub(visible_rows / 2)
                        .min(drill.items.len().saturating_sub(visible_rows));
                    let end = (start + visible_rows).min(drill.items.len());
                    let mut first_row_rect = None;
                    let mut last_row_rect = None;
                    let scrollbar_gutter = if drill.items.len() > visible_rows {
                        18.0
                    } else {
                        0.0
                    };
                    for (idx, item) in drill.items.iter().enumerate().take(end).skip(start) {
                        drawn_rows += 1;
                        let is_selected = idx == selected;
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), row_h),
                            egui::Sense::hover(),
                        );
                        first_row_rect.get_or_insert(rect);
                        last_row_rect = Some(rect);
                        if is_selected {
                            selected_rect = Some(rect);
                        }
                        let rect = egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2((rect.max.x - scrollbar_gutter).max(rect.min.x), rect.max.y),
                        );
                        ui.painter().rect_filled(
                            rect,
                            5.0,
                            if is_selected {
                                egui::Color32::from_rgb(56, 94, 138)
                            } else {
                                egui::Color32::TRANSPARENT
                            },
                        );
                        ui.painter().text(
                            egui::pos2(rect.min.x + 10.0, rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            truncate_overlay_text(item, 44),
                            egui::FontId::proportional(if is_selected { 15.5 } else { 14.5 }),
                            egui::Color32::from_white_alpha(if is_selected { 255 } else { 215 }),
                        );
                    }
                    if let (Some(first), Some(last)) = (first_row_rect, last_row_rect) {
                        draw_native_overlay_scrollbar(
                            ui.painter(),
                            egui::Rect::from_min_max(first.min, last.max),
                            drill.items.len(),
                            visible_rows,
                            start,
                        );
                    }
                    ui.add_space(8.0);
                    ui.label(footer.clone());
                } else {
                    let focus_row = selected_row.unwrap_or(0);
                    let start = focus_row
                        .saturating_sub(visible_rows / 2)
                        .min(picker.rows.len().saturating_sub(visible_rows));
                    let end = (start + visible_rows).min(picker.rows.len());
                    let mut first_row_rect = None;
                    let mut last_row_rect = None;
                    let has_scrollbar = picker.rows.len() > visible_rows;
                    let scrollbar_gutter = if has_scrollbar { 18.0 } else { 0.0 };
                    for (idx, row) in picker.rows.iter().enumerate().take(end).skip(start) {
                        drawn_rows += 1;
                        let selected = selected_row == Some(idx);
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), row_h),
                            egui::Sense::hover(),
                        );
                        first_row_rect.get_or_insert(rect);
                        last_row_rect = Some(rect);
                        if selected {
                            selected_rect = Some(rect);
                        }
                        let row_rect = egui::Rect::from_min_max(
                            rect.min,
                            egui::pos2((rect.max.x - scrollbar_gutter).max(rect.min.x), rect.max.y),
                        );
                        let fill = if selected {
                            egui::Color32::from_rgb(56, 94, 138)
                        } else {
                            egui::Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(row_rect, 5.0, fill);
                        if picker.style == super::NativeOverlayRingPickerStyle::Gesture {
                            crate::ui_helpers::gesture_guide_row_text(
                                ui.painter(),
                                row_rect,
                                &row.label,
                                &row.value,
                                selected,
                            );
                        } else {
                            ui.painter().text(
                                egui::pos2(row_rect.left() + 10.0, row_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                truncate_overlay_text(&row.label, 16),
                                egui::FontId::proportional(14.5),
                                egui::Color32::from_white_alpha(if selected { 245 } else { 205 }),
                            );
                            ui.painter().text(
                                egui::pos2(row_rect.right() - 10.0, row_rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                truncate_overlay_text(&row.value, 32),
                                egui::FontId::proportional(14.5),
                                egui::Color32::WHITE,
                            );
                        }
                    }
                    if let (Some(first), Some(last)) = (first_row_rect, last_row_rect) {
                        draw_native_overlay_scrollbar(
                            ui.painter(),
                            egui::Rect::from_min_max(first.min, last.max),
                            picker.rows.len(),
                            visible_rows,
                            start,
                        );
                    }
                    ui.add_space(8.0);
                    ui.label(footer.clone());
                }
                content_rect = ui.min_rect();
            });
        });

    RingPickerDrawnLayout {
        panel: panel_rect,
        actual_panel: area_response.response.rect,
        content: content_rect,
        selected: selected_rect,
        drawn_rows,
    }
}

fn draw_native_overlay_scrollbar(
    painter: &egui::Painter,
    rows_rect: egui::Rect,
    total_rows: usize,
    visible_rows: usize,
    scroll_top: usize,
) {
    if total_rows <= visible_rows || visible_rows == 0 {
        return;
    }
    let track = egui::Rect::from_min_max(
        egui::pos2(rows_rect.max.x - 8.0, rows_rect.min.y + 4.0),
        egui::pos2(rows_rect.max.x - 3.0, rows_rect.max.y - 4.0),
    );
    if track.height() <= 4.0 {
        return;
    }
    painter.rect_filled(track, 2.5, egui::Color32::from_white_alpha(48));
    let ratio = visible_rows as f32 / total_rows as f32;
    let thumb_h = (track.height() * ratio).clamp(18.0, track.height());
    let max_scroll = total_rows.saturating_sub(visible_rows).max(1) as f32;
    let t = (scroll_top as f32 / max_scroll).clamp(0.0, 1.0);
    let thumb_top = track.min.y + (track.height() - thumb_h) * t;
    let thumb = egui::Rect::from_min_max(
        egui::pos2(track.min.x, thumb_top),
        egui::pos2(track.max.x, thumb_top + thumb_h),
    );
    painter.rect_filled(thumb, 2.5, egui::Color32::from_white_alpha(180));
}

/// 音量ノーマライズ スキャン中の進捗パネル (中央表示)。
/// HUD ↑↓の共通描画・入力。進捗パネルには移動ボタンを作らない。
/// The same HUD arrow producer in playback and scan; the modal never recreates it.
pub(super) fn draw_native_file_navigation_ui(
    ui: &mut egui::Ui,
    rects: [egui::Rect; 2],
    shortcuts: Option<&NativeOverlayShortcutLabels>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    for (rect, id, delta, label, shortcut) in [
        (
            rects[0],
            "native_video_prev_file",
            -1,
            "\u{524d}\u{306e}\u{9805}\u{76ee}",
            shortcuts.and_then(|s| s.prev_file.as_deref()),
        ),
        (
            rects[1],
            "native_video_next_file",
            1,
            "\u{6b21}\u{306e}\u{9805}\u{76ee}",
            shortcuts.and_then(|s| s.next_file.as_deref()),
        ),
    ] {
        let response = ui.interact(rect, egui::Id::unique(id), egui::Sense::click());
        let painter = ui.painter().with_clip_rect(rect);
        draw_overlay_button_bg(&painter, rect, response.hovered(), false);
        draw_overlay_arrow_icon(&painter, rect, delta);
        if response
            .hover_tip_dark(native_label_with_shortcut(label, shortcut))
            .clicked()
        {
            commands.push(NativeOverlayCommand::NavigateItem {
                delta,
                via_wheel: false,
            });
        }
    }
}

pub(super) fn draw_native_scan_file_navigation(
    ctx: &egui::Context,
    rects: [egui::Rect; 2],
    shortcuts: Option<&NativeOverlayShortcutLabels>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    egui::Area::new(egui::Id::unique("native_video_file_navigation_hud"))
        .order(egui::Order::Foreground)
        .fixed_pos(rects[0].min)
        .movable(false)
        .show(ctx, |ui| {
            ui.set_min_size(rects[0].union(rects[1]).size());
            draw_native_file_navigation_ui(ui, rects, shortcuts, commands);
        });
}

/// The panel of a running preparation, for the video overlay and the music view.
/// The border keeps its shape visible over dark pictures.
pub(crate) fn paint_preparation_panel(painter: &egui::Painter, rect: egui::Rect, alpha: u8) {
    painter.rect(
        rect,
        10.0,
        egui::Color32::from_rgba_unmultiplied(34, 34, 40, alpha),
        egui::Stroke::new(1.0, egui::Color32::from_gray(110)),
        egui::StrokeKind::Inside,
    );
}

pub(super) fn draw_native_normalize_progress(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    content_rect: egui::Rect,
    progress: &crate::video::normalize_types::NormalizeProgressSnapshot,
    file_nav_rects: Option<[egui::Rect; 2]>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    let full_rect = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(overlay_width_points, overlay_height_points),
    );
    let panel_rect = egui::Rect::from_center_size(
        egui::pos2(content_rect.center().x, full_rect.center().y),
        egui::vec2(
            420.0_f32.min((content_rect.width() - 40.0).max(120.0)),
            110.0,
        ),
    );
    for (index, shield) in crate::ui_helpers::modal_shield_rects(
        full_rect,
        file_nav_rects
            .as_ref()
            .map_or(&[], |rects| rects.as_slice()),
    )
    .into_iter()
    .enumerate()
    {
        egui::Area::new(egui::Id::unique(("native_video_normalize_shield", index)))
            .order(egui::Order::Foreground)
            .fixed_pos(shield.min)
            .movable(false)
            .show(ctx, |ui| {
                crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
                ui.set_min_size(shield.size());
                ui.interact(
                    shield,
                    egui::Id::unique(("native_video_normalize_blocker", index)),
                    egui::Sense::click_and_drag(),
                );
            });
    }
    egui::Area::new(egui::Id::unique("native_video_normalize_progress"))
        .order(egui::Order::Foreground)
        .fixed_pos(panel_rect.min)
        .movable(false)
        .show(ctx, |ui| {
            ui.set_min_size(panel_rect.size());
            // The shields and full-screen dim are background. Only the visible
            // progress panel competes with the passive indicator for space.
            crate::cvd_sim::add_indicator_obstacle(ctx, panel_rect);
            let painter = ui.painter().clone();
            painter.rect_filled(
                full_rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 96),
            );
            paint_preparation_panel(&painter, panel_rect, 232);
            // タイトル
            painter.text(
                egui::pos2(panel_rect.center().x, panel_rect.min.y + 22.0),
                egui::Align2::CENTER_CENTER,
                progress.title(),
                egui::FontId::proportional(16.0),
                egui::Color32::from_rgb(238, 238, 238),
            );
            // プログレスバー or スピナー
            let bar_pad_x = 24.0;
            let bar_y = panel_rect.center().y + 6.0;
            let bar_rect = egui::Rect::from_min_max(
                egui::pos2(panel_rect.min.x + bar_pad_x, bar_y - 4.0),
                egui::pos2(panel_rect.max.x - bar_pad_x, bar_y + 4.0),
            );
            painter.rect_filled(bar_rect, 2.0, egui::Color32::from_gray(60));
            if progress.indeterminate || progress.duration_ms == 0 {
                // スピナー的に動くインジケータ (時間ベース)
                let t = ui.ctx().input(|i| i.time as f32);
                let frac = ((t * 0.7).fract() + 0.0).clamp(0.0, 1.0);
                let lo = (frac - 0.18).clamp(0.0, 1.0);
                let hi = (frac + 0.18).clamp(0.0, 1.0);
                let lo_x = bar_rect.min.x + bar_rect.width() * lo;
                let hi_x = bar_rect.min.x + bar_rect.width() * hi;
                let chunk = egui::Rect::from_min_max(
                    egui::pos2(lo_x, bar_rect.min.y),
                    egui::pos2(hi_x, bar_rect.max.y),
                );
                painter.rect_filled(chunk, 2.0, egui::Color32::from_rgb(255, 198, 62));
                ui.ctx().request_repaint();
            } else {
                let frac = (progress.pts_processed_ms as f32 / progress.duration_ms as f32)
                    .clamp(0.0, 1.0);
                let filled = egui::Rect::from_min_max(
                    bar_rect.min,
                    egui::pos2(bar_rect.min.x + bar_rect.width() * frac, bar_rect.max.y),
                );
                painter.rect_filled(filled, 2.0, egui::Color32::from_rgb(255, 198, 62));
                let pct_text = progress.progress_text();
                painter.text(
                    egui::pos2(panel_rect.center().x, bar_y + 18.0),
                    egui::Align2::CENTER_CENTER,
                    pct_text,
                    egui::FontId::proportional(12.0),
                    egui::Color32::from_gray(200),
                );
            }
            // キャンセルボタン (右下)
            let cancel_size = 24.0;
            let cancel_rect = egui::Rect::from_min_size(
                egui::pos2(panel_rect.max.x - cancel_size - 8.0, panel_rect.min.y + 8.0),
                egui::vec2(cancel_size, cancel_size),
            );
            let cancel_resp = ui.interact(
                cancel_rect,
                egui::Id::unique("native_video_normalize_cancel"),
                egui::Sense::click(),
            );
            let cancel_color = if cancel_resp.hovered() {
                egui::Color32::from_rgb(255, 120, 120)
            } else {
                egui::Color32::from_gray(180)
            };
            painter.text(
                cancel_rect.center(),
                egui::Align2::CENTER_CENTER,
                "\u{00D7}", // U+00D7 multiplication sign (ANSI 安全、glyph lint 通過)
                egui::FontId::proportional(20.0),
                cancel_color,
            );
            let cancel_resp = cancel_resp.hover_tip_dark("キャンセル [ESC]");
            if cancel_resp.clicked() || ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
                commands.push(NativeOverlayCommand::CancelNormalizeScan);
            }
        });
}

pub(super) fn draw_top_bar_background(painter: &egui::Painter, overlay_width_points: f32) {
    let rect = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(
            overlay_width_points,
            crate::video::native_presenter::HUD_TOP_HEIGHT,
        ),
    );
    painter.rect_filled(
        rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 186),
    );
}

pub(super) fn native_hud_dim_color() -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 86)
}

const NATIVE_TOP_BAR_TEXT_LEFT: f32 = 14.0;
const NATIVE_TOP_BAR_TEXT_RIGHT_GAP: f32 = 8.0;
const NATIVE_TOP_BAR_RIGHT_PAD: f32 = 12.0;

#[derive(Clone, Debug)]
// The render routes return this witness so layout tests exercise their actual control responses.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct NativeTopBarLayout {
    pub(super) painted_rect: Option<egui::Rect>,
    pub(super) controls_rect: Option<egui::Rect>,
    pub(super) vst_button_rect: Option<egui::Rect>,
    pub(super) more_button_rect: Option<egui::Rect>,
    pub(super) lock_button_rect: Option<egui::Rect>,
    pub(super) text_rect: egui::Rect,
    pub(super) title_rect: Option<egui::Rect>,
    pub(super) subtitle_rect: Option<egui::Rect>,
    pub(super) title_galley: Option<std::sync::Arc<egui::Galley>>,
    pub(super) subtitle_galley: Option<std::sync::Arc<egui::Galley>>,
    /// Tile mode reserves a header-only space for the passive CVD label.
    pub(super) cvd_indicator_free: Option<egui::Rect>,
}

fn include_native_top_bar_control(bounds: &mut Option<egui::Rect>, rect: egui::Rect) {
    *bounds = Some(bounds.map_or(rect, |bounds| bounds.union(rect)));
}

fn native_top_bar_text_rect(
    overlay_width_points: f32,
    controls_rect: Option<egui::Rect>,
) -> egui::Rect {
    let right = controls_rect
        .map(|rect| rect.min.x - NATIVE_TOP_BAR_TEXT_RIGHT_GAP)
        .unwrap_or(overlay_width_points - NATIVE_TOP_BAR_RIGHT_PAD)
        .max(NATIVE_TOP_BAR_TEXT_LEFT);
    egui::Rect::from_min_max(
        egui::pos2(NATIVE_TOP_BAR_TEXT_LEFT, 0.0),
        egui::pos2(right, crate::video::native_presenter::HUD_TOP_HEIGHT),
    )
}

pub(super) fn draw_top_bar_text_lines(
    painter: &egui::Painter,
    overlay_width_points: f32,
    controls_rect: Option<egui::Rect>,
    title_text: &str,
    sub_text: &str,
    title_soft_char_cap: usize,
    subtitle_soft_char_cap: usize,
) -> NativeTopBarLayout {
    let text_rect = native_top_bar_text_rect(overlay_width_points, controls_rect);
    let clipped = painter.with_clip_rect(text_rect);
    let max_width = text_rect.width();
    let title_color = egui::Color32::from_rgb(240, 240, 240);
    let subtitle_color = egui::Color32::from_rgb(190, 190, 190);

    let title = layout_truncated_to_width(
        &clipped,
        title_text,
        egui::FontId::proportional(15.0),
        title_color,
        max_width,
        title_soft_char_cap,
    )
    .map(|galley| {
        let rect = egui::Rect::from_min_size(
            egui::pos2(text_rect.min.x, 20.0 - galley.size().y * 0.5),
            galley.size(),
        );
        clipped.galley(rect.min, galley.clone(), title_color);
        (rect, galley)
    });
    let subtitle = (!sub_text.is_empty())
        .then(|| {
            layout_truncated_to_width(
                &clipped,
                sub_text,
                crate::ui_fonts::hud_text_font(12.0),
                subtitle_color,
                max_width,
                subtitle_soft_char_cap,
            )
        })
        .flatten()
        .map(|galley| {
            let rect = egui::Rect::from_min_size(
                egui::pos2(text_rect.min.x, 39.0 - galley.size().y * 0.5),
                galley.size(),
            );
            clipped.galley(rect.min, galley.clone(), subtitle_color);
            (rect, galley)
        });

    NativeTopBarLayout {
        painted_rect: None,
        controls_rect,
        vst_button_rect: None,
        more_button_rect: None,
        lock_button_rect: None,
        text_rect,
        title_rect: title.as_ref().map(|(rect, _)| *rect),
        subtitle_rect: subtitle.as_ref().map(|(rect, _)| *rect),
        title_galley: title.map(|(_, galley)| galley),
        subtitle_galley: subtitle.map(|(_, galley)| galley),
        cvd_indicator_free: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_native_panorama_projection_popup(
    ctx: &egui::Context,
    full_rect: egui::Rect,
    button_rect: egui::Rect,
    current: crate::panorama::PanoProjection,
    popup_open: &mut bool,
    popup_rect_out: &mut Option<egui::Rect>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    if !*popup_open {
        return;
    }

    let popup_size = native_panorama_projection_popup_size(ctx);
    let popup_rect = native_panorama_projection_popup_rect(
        full_rect,
        button_rect.min.x,
        crate::video::native_presenter::HUD_TOP_HEIGHT + 4.0,
        popup_size,
    );
    let mut selected = None;
    let mut drawn_popup_rect = popup_rect;
    egui::Area::new(egui::Id::unique("native_panorama_projection_popup"))
        .order(egui::Order::Foreground)
        .fixed_pos(popup_rect.min)
        .show(ctx, |ui| {
            crate::os_theme::apply_dark_ui(ui);
            let (rect, _) = ui.allocate_exact_size(popup_size, egui::Sense::hover());
            drawn_popup_rect = rect;
            let painter = ui.painter().clone();
            painter.rect_filled(
                rect,
                6.0,
                egui::Color32::from_rgba_unmultiplied(30, 30, 30, 240),
            );
            painter.rect_stroke(
                rect,
                6.0,
                egui::Stroke::new(
                    1.0,
                    egui::Color32::from_rgba_unmultiplied(100, 100, 100, 180),
                ),
                egui::StrokeKind::Outside,
            );
            painter.text(
                egui::pos2(rect.min.x + 12.0, rect.min.y + 16.0),
                egui::Align2::LEFT_CENTER,
                "投影方式",
                egui::FontId::proportional(11.0),
                egui::Color32::from_gray(150),
            );

            let label_font = egui::FontId::proportional(13.0);
            let description_font = egui::FontId::proportional(10.0);
            for (row_index, &mode) in crate::panorama::PanoProjection::all().iter().enumerate() {
                let item_rect = native_panorama_projection_popup_row_rect(rect, row_index);
                let item_resp = ui.interact(
                    item_rect,
                    egui::Id::unique(("native_panorama_projection_item", mode.shader_code())),
                    egui::Sense::click(),
                );
                if item_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let is_current = current.normalized() == mode;
                let background = if is_current {
                    egui::Color32::from_rgba_unmultiplied(80, 140, 220, 200)
                } else if item_resp.hovered() {
                    egui::Color32::from_rgba_unmultiplied(80, 80, 80, 200)
                } else {
                    egui::Color32::TRANSPARENT
                };
                painter.rect_filled(item_rect, 4.0, background);
                crate::ui_fullscreen::draw_icons::draw_panorama_projection_icon(
                    &painter,
                    egui::pos2(item_rect.min.x + 20.0, item_rect.center().y),
                    8.0,
                    mode,
                );
                let text_x = item_rect.min.x + NATIVE_PANORAMA_PROJECTION_POPUP_TEXT_LEFT - 4.0;
                painter.text(
                    egui::pos2(text_x, item_rect.center().y - 7.0),
                    egui::Align2::LEFT_CENTER,
                    mode.label(),
                    label_font.clone(),
                    egui::Color32::from_gray(220),
                );
                painter.text(
                    egui::pos2(text_x, item_rect.center().y + 8.0),
                    egui::Align2::LEFT_CENTER,
                    mode.short_description(),
                    description_font.clone(),
                    egui::Color32::from_gray(150),
                );
                if item_resp.clicked() {
                    selected = Some(mode);
                }
            }
        });

    if let Some(mode) = selected {
        commands.push(NativeOverlayCommand::SetPanoramaProjection(mode));
        *popup_open = false;
    } else if let Some(pos) = ctx.input(crate::ui_helpers::any_button_press_origin)
        && !drawn_popup_rect.contains(pos)
        && !button_rect.contains(pos)
        && ctx.input(|input| input.pointer.any_pressed())
    {
        *popup_open = false;
    }
    if *popup_open {
        *popup_rect_out = Some(drawn_popup_rect);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_native_more_popup(
    ctx: &egui::Context,
    full_rect: egui::Rect,
    button_rect: egui::Rect,
    current: crate::settings::VideoDeinterlaceMode,
    detached_viewer_on: bool,
    detached_viewer_shortcut: Option<&str>,
    display_mirror_on: bool,
    display_mirror_shortcut: Option<&str>,
    popup_open: &mut bool,
    popup_rect_out: &mut Option<egui::Rect>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    if !*popup_open {
        return;
    }
    let note_font = egui::FontId::proportional(11.0);
    let note = ctx.fonts_mut(|fonts| {
        fonts.layout(
            "この動画を閉じると環境設定の値に戻ります".to_owned(),
            note_font,
            egui::Color32::from_gray(180),
            (full_rect.width() - 40.0).clamp(120.0, 360.0),
        )
    });
    let detached_label = native_label_with_shortcut("別ウィンドウ表示", detached_viewer_shortcut);
    let detached_font = egui::FontId::proportional(13.0);
    let detached_label = ctx.fonts_mut(|fonts| {
        fonts.layout_no_wrap(detached_label, detached_font.clone(), egui::Color32::WHITE)
    });
    let mirror_label = native_label_with_shortcut("左右反転", display_mirror_shortcut);
    let mirror_label = ctx.fonts_mut(|fonts| {
        fonts.layout_no_wrap(mirror_label, detached_font.clone(), egui::Color32::WHITE)
    });
    let popup_size = egui::vec2(
        (note.size().x + 24.0)
            .max(detached_label.size().x + 72.0)
            .max(mirror_label.size().x + 72.0)
            .max(180.0)
            .min((full_rect.width() - 16.0).max(180.0)),
        64.0 + 5.0 * NATIVE_MORE_POPUP_ROW_HEIGHT + 12.0 + note.size().y + 12.0,
    );
    let popup_rect = native_panorama_projection_popup_rect(
        full_rect,
        button_rect.min.x,
        crate::video::native_presenter::HUD_TOP_HEIGHT + 4.0,
        popup_size,
    );
    let mut drawn_popup_rect = popup_rect;
    let mut selected = None;
    egui::Area::new(egui::Id::unique("native_video_more_popup"))
        .order(egui::Order::Foreground)
        .fixed_pos(popup_rect.min)
        .show(ctx, |ui| {
            crate::os_theme::apply_dark_ui(ui);
            let (rect, _) = ui.allocate_exact_size(popup_size, egui::Sense::hover());
            drawn_popup_rect = rect;
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                6.0,
                egui::Color32::from_rgba_unmultiplied(30, 30, 30, 240),
            );
            painter.rect_stroke(
                rect,
                6.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(100)),
                egui::StrokeKind::Outside,
            );
            for (label, y, size) in [
                ("その他の機能", 16.0, 11.0),
                (
                    "デインターレース",
                    46.0 + 2.0 * NATIVE_MORE_POPUP_ROW_HEIGHT,
                    13.0,
                ),
            ] {
                painter.text(
                    rect.min + egui::vec2(12.0, y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(size),
                    ui.visuals().text_color(),
                );
            }
            let detached_rect = native_more_popup_detached_row_rect(rect);
            let response = ui.interact(
                detached_rect,
                egui::Id::unique("native_video_detached_viewer"),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(
                painter,
                detached_rect,
                response.hovered(),
                detached_viewer_on,
            );
            let label_rect = egui::Rect::from_min_max(
                detached_rect.min + egui::vec2(8.0, 0.0),
                detached_rect.max - egui::vec2(48.0, 0.0),
            );
            painter.with_clip_rect(label_rect).galley(
                egui::pos2(
                    label_rect.left(),
                    detached_rect.center().y - detached_label.size().y / 2.0,
                ),
                detached_label.clone(),
                ui.visuals().text_color(),
            );
            painter.text(
                egui::pos2(detached_rect.right() - 8.0, detached_rect.center().y),
                egui::Align2::RIGHT_CENTER,
                if detached_viewer_on { "ON" } else { "OFF" },
                detached_font.clone(),
                ui.visuals().text_color(),
            );
            if response.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                commands.push(NativeOverlayCommand::ToggleDetachedViewerMode);
                *popup_open = false;
            }
            let mirror_rect = native_more_popup_display_mirror_row_rect(rect);
            let response = ui.interact(
                mirror_rect,
                egui::Id::unique("native_video_display_mirror"),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(painter, mirror_rect, response.hovered(), display_mirror_on);
            let label_rect = egui::Rect::from_min_max(
                mirror_rect.min + egui::vec2(8.0, 0.0),
                mirror_rect.max - egui::vec2(48.0, 0.0),
            );
            painter.with_clip_rect(label_rect).galley(
                egui::pos2(
                    label_rect.left(),
                    mirror_rect.center().y - mirror_label.size().y / 2.0,
                ),
                mirror_label.clone(),
                ui.visuals().text_color(),
            );
            painter.text(
                egui::pos2(mirror_rect.right() - 8.0, mirror_rect.center().y),
                egui::Align2::RIGHT_CENTER,
                if display_mirror_on { "ON" } else { "OFF" },
                detached_font.clone(),
                ui.visuals().text_color(),
            );
            if response.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                commands.push(NativeOverlayCommand::ToggleDisplayMirror);
                *popup_open = false;
            }
            for (row, &mode) in crate::settings::VideoDeinterlaceMode::all()
                .iter()
                .enumerate()
            {
                let item_rect = native_more_popup_row_rect(rect, row);
                let response = ui.interact(
                    item_rect,
                    egui::Id::unique(("native_video_deinterlace_mode", row)),
                    egui::Sense::click(),
                );
                let active = mode == current;
                draw_overlay_button_bg(painter, item_rect, response.hovered(), active);
                if active {
                    painter.circle_filled(
                        egui::pos2(item_rect.min.x + 14.0, item_rect.center().y),
                        3.0,
                        ui.visuals().text_color(),
                    );
                }
                painter.text(
                    egui::pos2(item_rect.min.x + 28.0, item_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    mode.label(),
                    egui::FontId::proportional(13.0),
                    ui.visuals().text_color(),
                );
                if response.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.clicked() {
                    selected = Some(mode);
                }
            }
            painter.galley(
                egui::pos2(rect.min.x + 12.0, rect.max.y - 12.0 - note.size().y),
                note.clone(),
                egui::Color32::from_gray(180),
            );
        });
    if let Some(mode) = selected {
        commands.push(NativeOverlayCommand::SetDeinterlaceMode { mode });
        *popup_open = false;
    } else if let Some(pos) = ctx.input(crate::ui_helpers::any_button_press_origin)
        && !drawn_popup_rect.contains(pos)
        && !button_rect.contains(pos)
        && ctx.input(|input| input.pointer.any_pressed())
    {
        *popup_open = false;
    }
    if *popup_open {
        *popup_rect_out = Some(drawn_popup_rect);
    }
}

const NATIVE_MORE_POPUP_ROW_HEIGHT: f32 = 32.0;

pub(super) fn native_more_popup_detached_row_rect(rect: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_size(
        rect.min + egui::vec2(4.0, 30.0),
        egui::vec2(rect.width() - 8.0, NATIVE_MORE_POPUP_ROW_HEIGHT - 4.0),
    )
}

pub(super) fn native_more_popup_display_mirror_row_rect(rect: egui::Rect) -> egui::Rect {
    native_more_popup_detached_row_rect(rect)
        .translate(egui::vec2(0.0, NATIVE_MORE_POPUP_ROW_HEIGHT))
}

pub(super) fn native_more_popup_row_rect(rect: egui::Rect, row: usize) -> egui::Rect {
    egui::Rect::from_min_size(
        rect.min + egui::vec2(4.0, 96.0 + (row + 1) as f32 * NATIVE_MORE_POPUP_ROW_HEIGHT),
        egui::vec2(rect.width() - 8.0, NATIVE_MORE_POPUP_ROW_HEIGHT - 4.0),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_native_top_bar(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    position_secs: f64,
    duration_secs: f64,
    show_millis: bool,
    metadata: Option<&NativeOverlayMetadata>,
    panorama_pose: Option<crate::panorama::PanoPose>,
    video_zoom_scale: Option<f32>,
    panorama_projection_popup_open: &mut bool,
    panorama_projection_popup_rect_out: &mut Option<egui::Rect>,
    more_popup_open: &mut bool,
    more_popup_rect_out: &mut Option<egui::Rect>,
    fallback_file_name: &str,
    perf_visible: bool,
    vst3_available: bool,
    vst3_panel_visible: bool,
    // 音声のみ native シェル (music Inc 6 ②): タイル一覧 / Perf グラフ (動画専用) を出さず、
    // 音楽ビュー上バーと同じ VST・フルスクリーン切替・閉じるだけにする。
    audio_only: bool,
    side_panel_mode: crate::settings::FsSidePanelMode,
    top_bar_locked: bool,
    lock_suppressed: bool,
    dimmed: bool,
    commands: &mut Vec<NativeOverlayCommand>,
    #[cfg(feature = "test-script")] native_top_panorama_observation_out: &mut Option<
        crate::video::native_ui_smoke::NativeUiSmokeControlObservation,
    >,
    #[cfg(feature = "test-script")] native_top_panorama_button_up_metadata: Option<
        crate::video::native_ui_smoke::NativeUiSmokeMessageMetadata,
    >,
    #[cfg(feature = "test-script")] native_top_panorama_command_attribution_out: &mut Option<
        crate::video::native_presenter::NativeUiSmokeCommandAttribution,
    >,
) -> NativeTopBarLayout {
    *panorama_projection_popup_rect_out = None;
    *more_popup_rect_out = None;
    if audio_only {
        *more_popup_open = false;
    }
    if panorama_pose.is_none() || audio_only {
        *panorama_projection_popup_open = false;
    }
    let mut panorama_projection_button_rect = None;
    let mut vst_button_rect = None;
    let mut more_button_rect = None;
    let mut lock_button_rect = None;
    let layout = egui::Area::new(egui::Id::unique("native_video_top_bar"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            let rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(
                    overlay_width_points,
                    crate::video::native_presenter::HUD_TOP_HEIGHT,
                ),
            );
            ui.set_min_size(rect.size());
            let painter = ui.painter().clone();
            draw_top_bar_background(&painter, overlay_width_points);
            let fallback = fallback_file_name.trim();
            let name = metadata
                .and_then(|m| {
                    m.title
                        .as_ref()
                        .map(String::as_str)
                        .filter(|title| !title.trim().is_empty())
                        .or_else(|| {
                            let file_name = m.file_name.as_str();
                            (!file_name.trim().is_empty()).then_some(file_name)
                        })
                })
                .unwrap_or_else(|| {
                    if fallback.is_empty() {
                        "video"
                    } else {
                        fallback
                    }
                });
            // 音声のみ native シェル (music Inc 6 ②): 2 行目は動画専用情報 (解像度 / fps /
            // コーデック) で音声には無意味なので出さない (ユーザー要望、音楽ビュー上バーと揃える)。
            let sub = if audio_only {
                String::new()
            } else if let Some(m) = metadata {
                format!(
                    "{}x{}  {}  {}  {}",
                    m.width,
                    m.height,
                    format_fps(m.avg_fps),
                    m.video_codec,
                    crate::video_jump::format_playback_position(
                        position_secs,
                        show_millis,
                        format_overlay_time
                    )
                )
            } else {
                format!(
                    "{} / {}",
                    crate::video_jump::format_playback_position(
                        position_secs,
                        show_millis,
                        format_overlay_time
                    ),
                    format_overlay_time(duration_secs)
                )
            };
            let btn_size = 28.0;
            let gap = 8.0;
            let mut x = overlay_width_points - 12.0 - btn_size;
            let y = 13.0;
            let shortcuts = metadata.map(|m| &m.shortcuts);
            let mut controls_rect = None;

            let close_rect = draw_native_top_button(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_top_close",
                NativeTopButtonGlyph::Close,
                false,
                "動画を終了",
                NativeOverlayCommand::CloseFullscreen,
                commands,
            );
            include_native_top_bar_control(&mut controls_rect, close_rect);
            if !audio_only {
                let more_rect = native_top_bar_more_button_rect(overlay_width_points);
                let response = ui.interact(
                    more_rect,
                    egui::Id::unique("native_top_more"),
                    egui::Sense::click(),
                );
                draw_overlay_button_bg(&painter, more_rect, response.hovered(), *more_popup_open);
                crate::ui_fullscreen::draw_icons::draw_more_icon(
                    &painter,
                    more_rect.center(),
                    btn_size * 0.28,
                );
                let response = response.hover_tip_dark("その他の機能");
                if response.clicked() {
                    *more_popup_open = !*more_popup_open;
                    if *more_popup_open {
                        *panorama_projection_popup_open = false;
                    }
                }
                more_button_rect = Some(response.rect);
                include_native_top_bar_control(&mut controls_rect, response.rect);
            }
            let lock_rect = native_top_bar_lock_button_rect(overlay_width_points, !audio_only);
            let lock_rect = draw_native_bar_lock_button(
                ui,
                &painter,
                lock_rect,
                "native_top_bar_lock",
                top_bar_locked,
                &crate::ui_helpers::chrome_lock_hint(
                    if top_bar_locked {
                        "上部情報バー固定を解除"
                    } else {
                        "上部情報バーを固定表示"
                    },
                    lock_suppressed,
                ),
                crate::video::NativeVideoBar::Top,
                commands,
            );
            include_native_top_bar_control(&mut controls_rect, lock_rect);
            lock_button_rect = Some(lock_rect);
            x = lock_rect.min.x - btn_size - gap;
            let window_rect = draw_native_top_button(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_top_window_toggle",
                NativeTopButtonGlyph::WindowToggle,
                false,
                &native_label_with_shortcut(
                    "ウィンドウ / 全画面 切り替え",
                    shortcuts.and_then(|s| s.window_mode.as_deref()),
                ),
                NativeOverlayCommand::ToggleWindowMode,
                commands,
            );
            include_native_top_bar_control(&mut controls_rect, window_rect);
            let panorama_detection = metadata.and_then(|metadata| metadata.panorama_detection);
            let panorama_enabled = matches!(panorama_detection, Some(Ok(_)));
            let panorama_active = panorama_enabled && panorama_pose.is_some();
            let video_zoom_available = matches!(panorama_detection, Some(Err(_))) && !audio_only;
            let video_zoom_active = video_zoom_available && video_zoom_scale.is_some();
            if !panorama_active {
                *panorama_projection_popup_open = false;
            }
            let display_mode_tooltip = match panorama_detection {
                None => "360 度動画の情報を読み込み中".to_owned(),
                Some(Ok(crate::video::spherical_metadata::VideoPanoramaTrigger::Auto)) => {
                    native_label_with_shortcut(
                        "360 度表示",
                        shortcuts.and_then(|shortcuts| shortcuts.panorama.as_deref()),
                    )
                }
                Some(Ok(crate::video::spherical_metadata::VideoPanoramaTrigger::Hint)) => {
                    native_label_with_shortcut(
                        "360 度表示 (2:1 候補)",
                        shortcuts.and_then(|shortcuts| shortcuts.panorama.as_deref()),
                    )
                }
                Some(Err(_)) => native_label_with_shortcut(
                    "拡大表示",
                    shortcuts.and_then(|shortcuts| shortcuts.panorama.as_deref()),
                ),
            };
            let panorama_rect = draw_native_top_button_enabled(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_top_panorama",
                if video_zoom_available {
                    NativeTopButtonGlyph::VideoZoom
                } else {
                    NativeTopButtonGlyph::Panorama
                },
                panorama_active || video_zoom_active,
                panorama_enabled || video_zoom_available,
                &display_mode_tooltip,
                NativeOverlayCommand::TogglePanorama,
                commands,
                #[cfg(feature = "test-script")]
                Some(native_top_panorama_observation_out),
                #[cfg(feature = "test-script")]
                native_top_panorama_button_up_metadata
                    .map(|metadata| (metadata, native_top_panorama_command_attribution_out)),
            );
            include_native_top_bar_control(&mut controls_rect, panorama_rect);
            if let Some(pose) = panorama_pose.filter(|_| panorama_active) {
                let panorama_controls_enabled = !audio_only;
                let projection_tooltip = if panorama_controls_enabled {
                    native_label_with_shortcut(
                        &format!(
                            "投影方式: {}\nクリックで一覧から選択",
                            pose.projection.label()
                        ),
                        shortcuts.and_then(|shortcuts| shortcuts.panorama_projection.as_deref()),
                    )
                } else {
                    "音声モード中は投影方式を変更できません".to_owned()
                };
                let projection_rect =
                    egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(btn_size, btn_size));
                let projection_sense = if panorama_controls_enabled {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let projection_resp = ui.interact(
                    projection_rect,
                    egui::Id::unique("native_top_panorama_projection"),
                    projection_sense,
                );
                draw_overlay_button_bg(
                    &painter,
                    projection_rect,
                    panorama_controls_enabled && projection_resp.hovered(),
                    *panorama_projection_popup_open,
                );
                crate::ui_fullscreen::draw_icons::draw_panorama_projection_icon(
                    &painter,
                    projection_rect.center(),
                    projection_rect.width().min(projection_rect.height()) * 0.28,
                    pose.projection,
                );
                let projection_resp = projection_resp.hover_tip_dark(&projection_tooltip);
                panorama_projection_button_rect = Some(projection_resp.rect);
                include_native_top_bar_control(&mut controls_rect, projection_resp.rect);
                if panorama_controls_enabled && projection_resp.clicked() {
                    *panorama_projection_popup_open = !*panorama_projection_popup_open;
                    if *panorama_projection_popup_open {
                        *more_popup_open = false;
                    }
                }
                x -= btn_size + gap;
                let reset_rect = draw_native_top_button_enabled(
                    ui,
                    &painter,
                    &mut x,
                    y,
                    btn_size,
                    btn_size,
                    gap,
                    "native_top_panorama_reset",
                    NativeTopButtonGlyph::PanoramaReset,
                    false,
                    panorama_controls_enabled,
                    if panorama_controls_enabled {
                        "初期視点に戻す"
                    } else {
                        "音声モード中は視点をリセットできません"
                    },
                    NativeOverlayCommand::ResetPanorama,
                    commands,
                    #[cfg(feature = "test-script")]
                    None,
                    #[cfg(feature = "test-script")]
                    None,
                );
                include_native_top_bar_control(&mut controls_rect, reset_rect);
            }
            if let Some(scale) = video_zoom_scale.filter(|_| video_zoom_active) {
                let reset_rect = draw_native_top_button_enabled(
                    ui,
                    &painter,
                    &mut x,
                    y,
                    btn_size,
                    btn_size,
                    gap,
                    "native_top_video_zoom_reset",
                    NativeTopButtonGlyph::PanoramaReset,
                    false,
                    true,
                    "表示位置と倍率をリセット",
                    NativeOverlayCommand::ResetVideoZoom,
                    commands,
                    #[cfg(feature = "test-script")]
                    None,
                    #[cfg(feature = "test-script")]
                    None,
                );
                include_native_top_bar_control(&mut controls_rect, reset_rect);
                let scale_width = 48.0;
                let scale_rect = egui::Rect::from_min_size(
                    egui::pos2(x + btn_size - scale_width, y),
                    egui::vec2(scale_width, btn_size),
                );
                painter.text(
                    scale_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{:.0}%", scale * 100.0),
                    egui::FontId::proportional(13.0),
                    egui::Color32::WHITE,
                );
                include_native_top_bar_control(&mut controls_rect, scale_rect);
                x -= scale_width + gap;
            }
            let side_panel_mode = side_panel_mode.normalized();
            let click_to_show = side_panel_mode == crate::settings::FsSidePanelMode::ClickToShow;
            let info_tip = format!(
                "パネル表示: {}\nクリックで「{}」に切り替え",
                side_panel_mode.label(),
                side_panel_mode.toggled().label()
            );
            let side_panel_rect = draw_native_top_button(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_top_side_panel_mode",
                NativeTopButtonGlyph::Info { click_to_show },
                click_to_show,
                &info_tip,
                NativeOverlayCommand::ToggleSidePanelMode,
                commands,
            );
            include_native_top_bar_control(&mut controls_rect, side_panel_rect);
            // タイル一覧 / Perf グラフ / 音声モードは動画専用。音声のみ native シェルでは出さない
            // (music Inc 6 ②、音楽ビュー上バーと内容を揃える)。
            if !audio_only {
                // 音声モード (Inc 7): 映像を切って音楽ビュー (DJ 波形 + spectrum) へ。音声は無中断。
                let audio_mode_rect = draw_native_top_button(
                    ui,
                    &painter,
                    &mut x,
                    y,
                    btn_size,
                    btn_size,
                    gap,
                    "native_top_audio_mode",
                    NativeTopButtonGlyph::AudioMode,
                    false,
                    &native_label_with_shortcut(
                        "音声モード (映像を切って波形表示)",
                        shortcuts.and_then(|s| s.toggle_audio_mode.as_deref()),
                    ),
                    NativeOverlayCommand::ToggleAudioMode,
                    commands,
                );
                include_native_top_bar_control(&mut controls_rect, audio_mode_rect);
                let tile_rect = draw_native_top_button_enabled(
                    ui,
                    &painter,
                    &mut x,
                    y,
                    btn_size,
                    btn_size,
                    gap,
                    "native_top_tile",
                    NativeTopButtonGlyph::TileGrid,
                    false,
                    panorama_pose.is_none() && video_zoom_scale.is_none(),
                    if panorama_pose.is_some() || video_zoom_scale.is_some() {
                        "表示モード中はサムネイル一覧を開けません".to_owned()
                    } else {
                        native_label_with_shortcut(
                            "サムネイル一覧",
                            shortcuts.and_then(|s| s.tile_mode.as_deref()),
                        )
                    }
                    .as_str(),
                    NativeOverlayCommand::ToggleTileMode,
                    commands,
                    #[cfg(feature = "test-script")]
                    None,
                    #[cfg(feature = "test-script")]
                    None,
                );
                include_native_top_bar_control(&mut controls_rect, tile_rect);
                let perf_rect = draw_native_top_button(
                    ui,
                    &painter,
                    &mut x,
                    y,
                    btn_size,
                    btn_size,
                    gap,
                    "native_top_perf",
                    NativeTopButtonGlyph::PerfGraph,
                    perf_visible,
                    &native_label_with_shortcut(
                        "Perfグラフ",
                        shortcuts.and_then(|s| s.perf_overlay.as_deref()),
                    ),
                    NativeOverlayCommand::TogglePerfOverlay,
                    commands,
                );
                include_native_top_bar_control(&mut controls_rect, perf_rect);
            }
            if vst3_available {
                let vst3_rect = draw_native_top_button(
                    ui,
                    &painter,
                    &mut x,
                    y,
                    btn_size,
                    btn_size,
                    gap,
                    "native_top_vst3",
                    NativeTopButtonGlyph::Vst3,
                    vst3_panel_visible,
                    "VST3 パネル表示/非表示",
                    NativeOverlayCommand::ToggleVst3Gui,
                    commands,
                );
                vst_button_rect = Some(vst3_rect);
                include_native_top_bar_control(&mut controls_rect, vst3_rect);
            }
            let mut layout = draw_top_bar_text_lines(
                &painter,
                overlay_width_points,
                controls_rect,
                name,
                &sub,
                88,
                120,
            );
            if dimmed {
                painter.rect_filled(rect, 0.0, native_hud_dim_color());
            }
            layout.painted_rect = Some(rect);
            layout
        });

    if let (Some(button_rect), Some(pose)) = (panorama_projection_button_rect, panorama_pose) {
        draw_native_panorama_projection_popup(
            ctx,
            egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(overlay_width_points, overlay_height_points),
            ),
            button_rect,
            pose.projection,
            panorama_projection_popup_open,
            panorama_projection_popup_rect_out,
            commands,
        );
    } else {
        *panorama_projection_popup_open = false;
    }
    if let Some(button_rect) = more_button_rect {
        draw_native_more_popup(
            ctx,
            egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(overlay_width_points, overlay_height_points),
            ),
            button_rect,
            metadata.map_or(crate::settings::VideoDeinterlaceMode::Auto, |metadata| {
                metadata.deinterlace_mode
            }),
            metadata.is_some_and(|metadata| metadata.detached_viewer_on),
            metadata.and_then(|metadata| metadata.shortcuts.detached_viewer.as_deref()),
            metadata.is_some_and(|metadata| metadata.display_mirror_on),
            metadata.and_then(|metadata| metadata.shortcuts.display_mirror.as_deref()),
            more_popup_open,
            more_popup_rect_out,
            commands,
        );
    }
    let mut layout = layout.inner;
    layout.vst_button_rect = vst_button_rect;
    layout.more_button_rect = more_button_rect;
    layout.lock_button_rect = lock_button_rect;
    layout
}

pub(super) fn draw_native_top_bar_tile(
    ctx: &egui::Context,
    overlay_width_points: f32,
    metadata: Option<&NativeOverlayMetadata>,
    tile_state: &NativeOverlayTileOverlay,
    cvd_label: Option<&str>,
    dimmed: bool,
    commands: &mut Vec<NativeOverlayCommand>,
) -> NativeTopBarLayout {
    egui::Area::new(egui::Id::unique("native_video_tile_top_bar"))
        // Fixed chrome belongs above the Background grid and below floating
        // Foreground popups. Its owner reserves CVD space inside this header.
        .order(egui::Order::Middle)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
            let rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(
                    overlay_width_points,
                    crate::video::native_presenter::HUD_TOP_HEIGHT,
                ),
            );
            ui.set_min_size(rect.size());
            let painter = ui.painter().clone();
            draw_top_bar_background(&painter, overlay_width_points);

            // タイトル: title (空白除去) → file_name → fallback_file_name → "video"
            let fallback = tile_state.fallback_file_name.trim();
            let title_text: &str = metadata
                .and_then(|m| {
                    m.title
                        .as_ref()
                        .map(String::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            let fname = m.file_name.as_str();
                            if fname.trim().is_empty() {
                                None
                            } else {
                                Some(fname)
                            }
                        })
                })
                .unwrap_or_else(|| {
                    if fallback.is_empty() {
                        "video"
                    } else {
                        fallback
                    }
                });

            // サブ行: 真空状態を最優先で「タイルを準備中...」、それ以外は metadata 有無で分岐
            let progress_total = tile_state.progress_total;
            let progress_done = tile_state.progress_done;
            let finished = tile_state.finished;
            let interval_secs = tile_state.interval_secs;
            let show_counter = progress_total > 0 && !finished;
            let counter_suffix = if show_counter {
                format!("  {progress_done}/{progress_total}")
            } else {
                String::new()
            };

            let sub_text = if let Some(open_status) = tile_state.video_open_status {
                crate::video::avio_progress::build_preparing_message(open_status)
            } else if interval_secs <= 0.0 && progress_total == 0 {
                String::from("タイルを準備中...")
            } else if let Some(m) = metadata {
                format!(
                    "{}x{}  {}  {}  {}  間隔 {}{}",
                    m.width,
                    m.height,
                    format_fps(m.avg_fps),
                    m.video_codec,
                    format_overlay_time(m.duration_secs),
                    format_tile_interval(interval_secs),
                    counter_suffix
                )
            } else {
                format!(
                    "間隔 {}{}",
                    format_tile_interval(interval_secs),
                    counter_suffix
                )
            };

            let btn_size = 28.0;
            let gap = 8.0;
            let mut x = overlay_width_points - 12.0 - btn_size;
            let y = 13.0;
            let mut controls_rect = None;
            let shortcuts = metadata.map(|m| &m.shortcuts);
            let return_shortcut = native_joined_shortcuts(&[
                shortcuts.and_then(|s| s.tile_mode.as_deref()),
                Some("Esc"),
            ]);

            let close_rect = draw_native_top_button(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_tile_top_close",
                NativeTopButtonGlyph::Close,
                false,
                &native_label_with_shortcut("動画に戻る", return_shortcut.as_deref()),
                NativeOverlayCommand::ToggleTileMode,
                commands,
            );
            include_native_top_bar_control(&mut controls_rect, close_rect);
            let more_rect = draw_native_top_button(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_tile_columns_more",
                NativeTopButtonGlyph::TileColumnsMore,
                false,
                "サムネ列数を増やす [Ctrl+ホイール下]",
                NativeOverlayCommand::TileColumnsDelta { delta: 1 },
                commands,
            );
            include_native_top_bar_control(&mut controls_rect, more_rect);
            let less_rect = draw_native_top_button(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_tile_columns_less",
                NativeTopButtonGlyph::TileColumnsLess,
                false,
                "サムネ列数を減らす [Ctrl+ホイール上]",
                NativeOverlayCommand::TileColumnsDelta { delta: -1 },
                commands,
            );
            include_native_top_bar_control(&mut controls_rect, less_rect);
            // Keep the grid and every header control at their existing positions. When CVD
            // is enabled, reserve the right end of the already ellipsizable text region.
            let text_rect = native_top_bar_text_rect(overlay_width_points, controls_rect);
            let indicator_free = cvd_label.and_then(|text| {
                let short = crate::cvd_sim::short_label(text);
                [text, short.as_str()].into_iter().find_map(|candidate| {
                    let size = crate::cvd_sim::indicator_label_size(ctx, candidate);
                    crate::cvd_sim::indicator_rect(text_rect, &[], size).map(|rect| {
                        egui::Rect::from_min_max(
                            egui::pos2(rect.left(), text_rect.top()),
                            text_rect.max,
                        )
                    })
                })
            });
            let text_controls = indicator_free.map_or(controls_rect, |rect| Some(rect));
            let mut layout = draw_top_bar_text_lines(
                &painter,
                overlay_width_points,
                text_controls,
                title_text,
                &sub_text,
                70,
                95,
            );
            layout.controls_rect = controls_rect;
            layout.cvd_indicator_free = indicator_free;
            if dimmed {
                painter.rect_filled(rect, 0.0, native_hud_dim_color());
            }
            layout.painted_rect = Some(rect);
            layout
        })
        .inner
}

/// 切替中のプレビュー画像を置く矩形。**映像が出る場所と同じ**でなければならない。
/// ここを overlay 全体にすると、固定表示のバーを無視した全画面の絵が一瞬出てから
/// 映像がバーの内側へ縮む (backlog §1.162)。
pub(super) fn navigation_preview_image_rect(
    content_rect: egui::Rect,
    image_width: u32,
    image_height: u32,
) -> egui::Rect {
    let img_w = image_width.max(1) as f32;
    let img_h = image_height.max(1) as f32;
    let scale = (content_rect.width() / img_w)
        .min(content_rect.height() / img_h)
        .max(0.0);
    egui::Rect::from_center_size(
        content_rect.center(),
        egui::vec2(img_w * scale, img_h * scale),
    )
}

pub(super) fn draw_native_navigation_preview(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    content_rect: egui::Rect,
    preview: &NativeOverlayNavigationPreview,
    preview_texture_id: Option<egui::TextureId>,
    commands: &mut Vec<NativeOverlayCommand>,
) -> NativeTopBarLayout {
    egui::Area::new(egui::Id::unique("native_video_navigation_preview"))
        .order(egui::Order::Background)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
            let full_rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(overlay_width_points, overlay_height_points),
            );
            ui.set_min_size(full_rect.size());
            let painter = ui.painter();
            // ナビプレビュー表示中は常に黒背景で埋め、スワップ中の中間フレーム (= 直前の
            // 動画の最終フレーム) を隠す。旧実装はサムネイル未キャッシュ時に透過させて
            // 黒点滅を避けていたが、その間「新ファイル名の上バー + 旧動画の映像」に見えて
            // 別ファイルの内容と誤認しうるため、一瞬の黒を挟む方を採る
            // (review-v2.3.0 hunt P3、ユーザー判断 2026-07-09)。
            painter.rect_filled(full_rect, 0.0, egui::Color32::BLACK);
            let _ = ui.interact(
                full_rect,
                egui::Id::unique("native_video_navigation_preview_bg"),
                egui::Sense::click(),
            );

            if let (Some(texture_id), Some(thumbnail)) =
                (preview_texture_id, preview.thumbnail.as_ref())
            {
                let dst_rect =
                    navigation_preview_image_rect(content_rect, thumbnail.width, thumbnail.height);
                painter.image(
                    texture_id,
                    dst_rect,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
        });

    egui::Area::new(egui::Id::unique("native_video_navigation_preview_top_bar"))
        .order(egui::Order::Foreground)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            let rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(
                    overlay_width_points,
                    crate::video::native_presenter::HUD_TOP_HEIGHT,
                ),
            );
            ui.set_min_size(rect.size());
            let painter = ui.painter().clone();
            draw_top_bar_background(&painter, overlay_width_points);
            let title = if preview.file_name.trim().is_empty() {
                "video"
            } else {
                preview.file_name.as_str()
            };
            let btn_size = 28.0;
            let gap = 8.0;
            let mut x = overlay_width_points - 12.0 - btn_size;
            let y = 13.0;
            let close_rect = draw_native_top_button(
                ui,
                &painter,
                &mut x,
                y,
                btn_size,
                btn_size,
                gap,
                "native_preview_top_close",
                NativeTopButtonGlyph::Close,
                false,
                "動画を終了",
                NativeOverlayCommand::CloseFullscreen,
                commands,
            );
            let mut layout = draw_top_bar_text_lines(
                &painter,
                overlay_width_points,
                Some(close_rect),
                title,
                &preview.subtitle,
                88,
                120,
            );
            layout.painted_rect = Some(rect);
            layout
        })
        .inner
}

/// Returns the actual drawn rect (after user drag). `compute_hud_regions` uses this to
/// keep the `SetWindowRgn` region in sync with the panel position.
pub(super) fn draw_native_vst3_panel(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    bottom_bar_height: f32,
    panel: &NativeOverlayVst3Panel,
    commands: &mut Vec<NativeOverlayCommand>,
    last_emitted_panel_pos: &mut Option<[f32; 2]>,
) -> Option<egui::Rect> {
    let rect = native_vst3_panel_rect(
        overlay_width_points,
        overlay_height_points,
        bottom_bar_height,
        panel,
    );
    // 実機修正 (2026-05-12 A): `fixed_pos` → `default_pos` + `movable(true)` でドラッグ可能化。
    // egui が internal memory に position を保存するので、`Id` が同じ限りフレーム間で位置維持。
    // 戻り値の actual rect を `compute_hud_regions` に渡して region を実位置に追従させる。
    //
    // 実機修正 (Codex 続編 P2 反映): `constrain_to(overlay_rect)` で画面外に出ないよう clamp。
    // 旧版は default の `constrain: true` だが、`ctx.content_rect()` は完全に画面いっぱいに
    // なるとは限らず (= viewport 設定次第)、解像度/DPI 変更や誤ドラッグでパネルが見えなく
    // なる懸念があった。明示的に overlay 全体を境界に指定する。
    let overlay_bounds = egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(overlay_width_points, overlay_height_points),
    );
    let saved_pos = panel.panel_pos.and_then(finite_panel_pos);
    let requested_pos = saved_pos.unwrap_or(rect.min);
    let default_pos = clamp_panel_pos_to_bounds(requested_pos, rect.size(), overlay_bounds);
    let persistent_size = native_vst3_panel_rect_with_note(
        overlay_width_points,
        overlay_height_points,
        bottom_bar_height,
        panel,
        false,
    )
    .size();
    let persistent_pos = clamp_panel_pos_to_bounds(requested_pos, persistent_size, overlay_bounds);
    let saved_pos_was_clamped = saved_pos
        .map(|pos| (pos - persistent_pos).length_sq() > 0.25)
        .unwrap_or(false);
    let inner = egui::Area::new(egui::Id::unique("native_video_vst3_panel"))
        .order(egui::Order::Foreground)
        .default_pos(default_pos)
        .movable(true)
        .constrain_to(overlay_bounds)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            ui.set_max_size(rect.size());
            let frame = egui::Frame::new()
                .fill(egui::Color32::from_rgba_unmultiplied(14, 14, 18, 238))
                .stroke(egui::Stroke::new(
                    1.0,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 58),
                ))
                .inner_margin(egui::Margin::same(10));
            frame.show(ui, |ui| {
                ui.set_max_size(rect.size() - egui::vec2(20.0, 20.0));
                // 実機修正 (2026-05-12 UX): X (閉じる) ボタンを削除。
                // 旧版は X で panel だけ非表示 → VST ボタン再押下で panel 再表示、もう一度で
                // VST ウィンドウ消去、という 3 状態 toggle で複雑だった。
                // 新版は VST ボタン 1 押下で panel + GUI を一緒に on/off するシンプルな 2 状態 toggle。
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("VST3")
                            .strong()
                            .color(egui::Color32::from_rgb(242, 242, 242)),
                    );
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(&panel.state_text)
                            .small()
                            .color(egui::Color32::from_rgb(178, 188, 202)),
                    );
                });

                if panel.effects_bypassed {
                    // This slot includes all added spacing: label font metrics must not
                    // change the increment shared with native_vst3_panel_rect_with_note.
                    let item_spacing = ui.spacing().item_spacing;
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let (note_rect, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), NATIVE_VST3_EFFECTS_NOTE_HEIGHT),
                        egui::Sense::hover(),
                    );
                    ui.spacing_mut().item_spacing = item_spacing;
                    ui.painter_at(note_rect).text(
                        note_rect.left_center(),
                        egui::Align2::LEFT_CENTER,
                        "音響調整を一時的にオフにしています",
                        egui::TextStyle::Body.resolve(ui.style()),
                        ui.visuals().text_color(),
                    );
                }

                if let Some(reason) = panel.disabled_reason.as_ref() {
                    ui.add_space(6.0);
                    ui.colored_label(
                        egui::Color32::from_rgb(238, 184, 88),
                        "このセッションでは VST3 が一時停止しています",
                    );
                    ui.label(
                        egui::RichText::new(reason)
                            .small()
                            .color(egui::Color32::from_rgb(208, 208, 208)),
                    );
                    return;
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("動画").small());
                    let full_resp = ui.selectable_label(!panel.video_compact, "フル");
                    if full_resp
                        .hover_tip_dark("動画をフルスクリーン全体に表示します")
                        .clicked()
                    {
                        commands.push(NativeOverlayCommand::SetVst3VideoCompact { compact: false });
                    }
                    let compact_resp = ui.selectable_label(panel.video_compact, "右上 1/4");
                    if compact_resp
                        .hover_tip_dark("動画を右上 1/4 に縮小し、プラグイン GUI の領域を空けます")
                        .clicked()
                    {
                        commands.push(NativeOverlayCommand::SetVst3VideoCompact { compact: true });
                    }
                });

                ui.separator();
                let scroll = egui::ScrollArea::vertical()
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: egui::scroll_area::DragScroll::Always,
                        ..Default::default()
                    })
                    .id_salt("native_vst3_panel_scroll")
                    .max_height(native_vst3_slot_list_height(panel))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if panel.slots.is_empty() {
                            ui.label(
                                egui::RichText::new("プラグイン未設定")
                                    .color(egui::Color32::from_rgb(190, 190, 190)),
                            );
                            ui.label(
                                egui::RichText::new(
                                    "環境設定の VST3 ページでチェーンに追加してください。",
                                )
                                .small()
                                .color(egui::Color32::from_rgb(160, 160, 160)),
                            );
                        }
                        for slot in &panel.slots {
                            draw_native_vst3_slot_row(ui, slot, commands);
                        }
                    });

                #[cfg(test)]
                ctx.data_mut(|data| {
                    data.insert_temp(
                        egui::Id::unique("native_vst_scroll_probe"),
                        (scroll.inner_rect, scroll.state.clamped_offset()),
                    )
                });
                #[cfg(not(test))]
                let _ = scroll;
                ui.separator();
                ui.label(
                    egui::RichText::new("チェーンスロット")
                        .small()
                        .strong()
                        .color(egui::Color32::from_rgb(210, 210, 210)),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("読込").small());
                    for chain in &panel.chain_slots {
                        let response = ui
                            .add_enabled(
                                chain.name.is_some(),
                                egui::Button::new(chain.key_label.clone()).small(),
                            )
                            .hover_tip_dark(native_vst3_chain_slot_tooltip(chain));
                        if response.clicked() {
                            commands.push(NativeOverlayCommand::Vst3LoadChainSlot {
                                slot_idx: chain.idx,
                            });
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("保存").small());
                    for chain in &panel.chain_slots {
                        let response = ui
                            .add(egui::Button::new(chain.key_label.clone()).small())
                            .hover_tip_dark(native_vst3_chain_slot_tooltip(chain));
                        if response.clicked() {
                            commands.push(NativeOverlayCommand::Vst3SaveChainSlot {
                                slot_idx: chain.idx,
                            });
                        }
                    }
                });
            });
        });
    let actual_pos = if inner.response.drag_stopped() {
        inner.response.rect.min
    } else {
        persistent_pos
    };
    if (inner.response.drag_stopped() || saved_pos_was_clamped)
        && panel_pos_changed(panel.panel_pos, actual_pos)
        && panel_pos_changed(*last_emitted_panel_pos, actual_pos)
    {
        let pos = [actual_pos.x, actual_pos.y];
        *last_emitted_panel_pos = Some(pos);
        commands.push(NativeOverlayCommand::SetVst3PanelPos { pos });
    }
    Some(inner.response.rect)
}

fn finite_panel_pos(pos: [f32; 2]) -> Option<egui::Pos2> {
    if pos[0].is_finite() && pos[1].is_finite() {
        Some(egui::pos2(pos[0], pos[1]))
    } else {
        None
    }
}

fn clamp_panel_pos_to_bounds(pos: egui::Pos2, size: egui::Vec2, bounds: egui::Rect) -> egui::Pos2 {
    let max_x = (bounds.max.x - size.x).max(bounds.min.x);
    let max_y = (bounds.max.y - size.y).max(bounds.min.y);
    egui::pos2(
        pos.x.clamp(bounds.min.x, max_x),
        pos.y.clamp(bounds.min.y, max_y),
    )
}

fn panel_pos_changed(saved: Option<[f32; 2]>, actual: egui::Pos2) -> bool {
    saved
        .and_then(finite_panel_pos)
        .map(|pos| (pos - actual).length_sq() > 0.25)
        .unwrap_or(true)
}

pub(super) fn draw_native_vst3_slot_row(
    ui: &mut egui::Ui,
    slot: &NativeOverlayVst3Slot,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    ui.horizontal(|ui| {
        let mut enabled = !slot.bypass;
        let label = format!("{}. {}", slot.idx + 1, slot.name);
        let checkbox = ui.add_enabled(
            !slot.placeholder,
            egui::Checkbox::new(&mut enabled, truncate_overlay_text(&label, 42)),
        );
        if checkbox.hover_tip_dark("ON/OFF を切り替えます").changed() {
            commands.push(NativeOverlayCommand::Vst3SetBypass {
                idx: slot.idx,
                path: slot.path.clone(),
                bypass: !enabled,
            });
        }
        if slot.placeholder {
            ui.label(
                egui::RichText::new("読込中")
                    .small()
                    .color(egui::Color32::from_rgb(170, 170, 170)),
            );
        } else if slot.state == NativeOverlayVst3SlotState::Loading {
            ui.label(
                egui::RichText::new("loading")
                    .small()
                    .color(egui::Color32::from_rgb(170, 200, 255)),
            );
        } else if slot.state == NativeOverlayVst3SlotState::Error {
            ui.label(
                egui::RichText::new("error")
                    .small()
                    .color(egui::Color32::from_rgb(245, 120, 120)),
            );
        }
        if let Some(ms) = slot.latency_ms
            && ms > 0.0
            && !slot.bypass
        {
            ui.label(
                egui::RichText::new(format!("{ms:.1}ms"))
                    .small()
                    .color(egui::Color32::from_rgb(255, 206, 116)),
            );
        }
        if slot.auto_bypassed_for_latency && slot.bypass {
            ui.label(
                egui::RichText::new("auto-OFF")
                    .small()
                    .strong()
                    .color(egui::Color32::from_rgb(255, 150, 150)),
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
            draw_overlay_vst3_gui_icon(
                ui.painter(),
                rect,
                response.hovered(),
                slot.gui_visible,
                !slot.placeholder,
            );
            if response
                .hover_tip_dark(if slot.gui_visible {
                    "プラグイン GUI を閉じる"
                } else {
                    "プラグイン GUI を表示"
                })
                .clicked()
                && !slot.placeholder
            {
                if slot.gui_visible {
                    commands.push(NativeOverlayCommand::Vst3HideSlotGui {
                        idx: slot.idx,
                        path: slot.path.clone(),
                    });
                } else {
                    commands.push(NativeOverlayCommand::Vst3ShowSlotGui {
                        idx: slot.idx,
                        path: slot.path.clone(),
                    });
                }
            }
        });
    });
}

pub(super) fn native_vst3_chain_slot_tooltip(slot: &NativeOverlayVst3ChainSlot) -> String {
    match slot.name.as_ref() {
        Some(name) => format!("{}\n{} 件", name, slot.plugin_count),
        None => format!("VST3 Slot {} は空です", slot.key_label),
    }
}

fn draw_native_tag_panel(
    ui: &mut egui::Ui,
    metadata: &NativeOverlayMetadata,
    tag_picker_open: &mut bool,
    tag_picker_input: &mut String,
    tag_picker_focus_request: &mut bool,
    tag_picker_recent_tab: &mut bool,
    _sticky_item_key: &mut Option<String>,
    sticky_tags: &mut Vec<NativeOverlayTagDef>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    let visible_tags = native_visible_tag_choices(metadata, sticky_tags);

    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("タグ")
                .color(egui::Color32::WHITE)
                .size(13.0)
                .strong(),
        );
        let plus_label = if *tag_picker_open { "×" } else { "＋" };
        let plus_resp = ui
            .small_button(plus_label)
            .on_hover_text(if *tag_picker_open {
                "タグ入力を閉じる"
            } else {
                "タグを検索/入力して付ける"
            });
        if plus_resp.clicked() {
            *tag_picker_open = !*tag_picker_open;
            if *tag_picker_open {
                tag_picker_input.clear();
                *tag_picker_focus_request = true;
                *tag_picker_recent_tab = false;
            } else {
                tag_picker_input.clear();
                *tag_picker_focus_request = false;
                *tag_picker_recent_tab = false;
            }
        }
    });
    ui.add_space(4.0);

    if !visible_tags.is_empty() {
        crate::ui_helpers::indented_wrapped(ui, 14.0, |ui| {
            for def in &visible_tags {
                let with_hash = format!("#{}", def.name);
                let is_on = native_tag_is_on(&metadata.current_tags, &def.tag_key);
                let (text_color, fill_color, stroke_color) = native_tag_button_visuals(is_on);
                let label = egui::RichText::new(&with_hash).color(text_color).strong();
                let button = egui::Button::new(label)
                    .fill(fill_color)
                    .stroke(egui::Stroke::new(1.15, stroke_color));
                let resp = ui.add(button);
                let resp = resp.on_hover_text(if is_on {
                    format!("クリックで `{with_hash}` を削除")
                } else {
                    format!("クリックで `{with_hash}` を付与")
                });
                let clicked = resp.clicked();
                if let Some(menu) = resp.context_menu(|ui| {
                    if ui.button("このタグで探す").clicked() {
                        commands.push(NativeOverlayCommand::OpenTagViewForTag {
                            name: def.name.clone(),
                        });
                        ui.close();
                    }
                }) {
                    crate::cvd_sim::add_indicator_obstacle(ui.ctx(), menu.response.rect);
                }
                if clicked {
                    commands.push(NativeOverlayCommand::ToggleTag {
                        name: def.name.clone(),
                    });
                }
            }
        });
    } else {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.label(egui::RichText::new("（タグなし）").size(11.0).weak());
        });
    }
}

fn sync_native_tag_sticky(
    metadata: &NativeOverlayMetadata,
    sticky_item_key: &mut Option<String>,
    sticky_tags: &mut Vec<NativeOverlayTagDef>,
) -> bool {
    let changed = sticky_item_key.as_deref() != Some(metadata.item_key.as_str());
    if changed {
        *sticky_item_key = Some(metadata.item_key.clone());
        sticky_tags.clear();
    }
    for tag in &metadata.current_tags {
        let tag_key = crate::tags_db::normalize_tag_key(tag);
        if tag_key.is_empty()
            || metadata
                .shortcut_tags
                .iter()
                .any(|def| def.tag_key == tag_key)
            || sticky_tags.iter().any(|def| def.tag_key == tag_key)
        {
            continue;
        }
        sticky_tags.push(NativeOverlayTagDef {
            name: native_tag_display_name(metadata, &tag_key, tag),
            tag_key,
            count: 0,
            pinned: false,
            last_applied_at: 0,
        });
    }
    changed
}

fn native_visible_tag_choices(
    metadata: &NativeOverlayMetadata,
    sticky_tags: &[NativeOverlayTagDef],
) -> Vec<NativeOverlayTagDef> {
    let mut out = Vec::new();
    let mut seen = Vec::<String>::new();
    for def in metadata.shortcut_tags.iter() {
        if !def.tag_key.is_empty() && !seen.iter().any(|key| key == &def.tag_key) {
            seen.push(def.tag_key.clone());
            out.push(def.clone());
        }
    }
    for def in sticky_tags {
        if !def.tag_key.is_empty() && !seen.iter().any(|key| key == &def.tag_key) {
            seen.push(def.tag_key.clone());
            out.push(def.clone());
        }
    }
    for tag in &metadata.current_tags {
        let tag_key = crate::tags_db::normalize_tag_key(tag);
        if !tag_key.is_empty() && !seen.iter().any(|key| key == &tag_key) {
            seen.push(tag_key.clone());
            out.push(NativeOverlayTagDef {
                name: native_tag_display_name(metadata, &tag_key, tag),
                tag_key,
                count: 0,
                pinned: false,
                last_applied_at: 0,
            });
        }
    }
    out
}

fn native_tag_display_name(
    metadata: &NativeOverlayMetadata,
    tag_key: &str,
    fallback: &str,
) -> String {
    metadata
        .tag_choices
        .iter()
        .chain(metadata.shortcut_tags.iter())
        .find(|def| def.tag_key == tag_key)
        .map(|def| def.name.clone())
        .unwrap_or_else(|| crate::tags_db::strip_display_hash(fallback).to_string())
}

fn native_tag_is_on(current_tags: &[String], tag_key: &str) -> bool {
    current_tags
        .iter()
        .any(|tag| crate::tags_db::normalize_tag_key(tag) == tag_key)
}

fn native_tag_button_visuals(is_on: bool) -> (egui::Color32, egui::Color32, egui::Color32) {
    if is_on {
        (
            egui::Color32::from_rgb(236, 255, 238),
            egui::Color32::from_rgba_unmultiplied(26, 108, 62, 246),
            egui::Color32::from_rgb(132, 236, 156),
        )
    } else {
        (
            egui::Color32::from_rgb(248, 250, 255),
            egui::Color32::from_rgba_unmultiplied(35, 38, 50, 246),
            egui::Color32::from_rgb(132, 146, 174),
        )
    }
}

fn draw_native_tag_picker_panel(
    ui: &mut egui::Ui,
    metadata: &NativeOverlayMetadata,
    tag_picker_open: &mut bool,
    tag_picker_input: &mut String,
    tag_picker_focus_request: &mut bool,
    tag_picker_recent_tab: &mut bool,
    tag_picker_enter_pressed: bool,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("タグを選択")
                .color(egui::Color32::WHITE)
                .size(13.0)
                .strong(),
        );
        if ui.button("戻る").clicked() {
            close_native_tag_picker(
                tag_picker_open,
                tag_picker_input,
                tag_picker_focus_request,
                tag_picker_recent_tab,
            );
        }
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        // 長いタイトル / ファイル名は単一行 (Extend) だとパネル右端を越えて描かれて
        // しまうため、パネル幅で折り返して最大 2 行に収める。超過分は末尾 `…` + ホバーで
        // 全文を出す (jump panel のブックマーク タイトルと同じ方針)。
        let max_w = (ui.available_width() - 4.0).max(40.0);
        let (galley, truncated) = layout_wrapped_with_max_lines(
            ui.painter(),
            &metadata.file_name,
            egui::FontId::proportional(11.0),
            egui::Color32::from_rgb(168, 176, 188),
            max_w,
            2,
        );
        let resp = ui.add(egui::Label::new(galley));
        if truncated {
            resp.on_hover_text(&metadata.file_name);
        }
    });

    let mut close_after_apply = false;
    draw_native_tag_picker(
        ui,
        metadata,
        tag_picker_input,
        tag_picker_focus_request,
        tag_picker_recent_tab,
        tag_picker_enter_pressed,
        commands,
        &mut close_after_apply,
    );
    if close_after_apply {
        close_native_tag_picker(
            tag_picker_open,
            tag_picker_input,
            tag_picker_focus_request,
            tag_picker_recent_tab,
        );
    }
}

fn close_native_tag_picker(
    tag_picker_open: &mut bool,
    tag_picker_input: &mut String,
    tag_picker_focus_request: &mut bool,
    tag_picker_recent_tab: &mut bool,
) {
    *tag_picker_open = false;
    tag_picker_input.clear();
    *tag_picker_focus_request = false;
    *tag_picker_recent_tab = false;
}

fn draw_native_tag_picker(
    ui: &mut egui::Ui,
    metadata: &NativeOverlayMetadata,
    input: &mut String,
    focus_request: &mut bool,
    recent_tab: &mut bool,
    enter_pressed: bool,
    commands: &mut Vec<NativeOverlayCommand>,
    close_after_apply: &mut bool,
) {
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        let input_resp = crate::ime_focus::add_sized_singleline(
            ui,
            egui::vec2(174.0, 22.0),
            input,
            Some(focus_request),
            |edit| {
                edit.hint_text("タグを検索/入力")
                    .return_key(None::<egui::KeyboardShortcut>)
            },
        );
        let normalized = crate::tags_db::normalize_tag_display_name(input.trim());
        let valid = native_tag_input_valid(&normalized);
        let add_clicked = ui.add_enabled(valid, egui::Button::new("付ける")).clicked();
        let enter_pressed = input_resp.has_focus() && enter_pressed;
        if valid && (add_clicked || enter_pressed) {
            commands.push(NativeOverlayCommand::AddTag {
                name: normalized.clone(),
            });
            input.clear();
            *focus_request = true;
            *close_after_apply = true;
        }
    });
    let normalized = crate::tags_db::normalize_tag_display_name(input.trim());
    let input_too_long = normalized.chars().count() > 64;
    let input_has_whitespace = crate::tags_db::tag_display_name_has_whitespace(&normalized);
    if input_too_long || input_has_whitespace {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.label(
                egui::RichText::new(if input_too_long {
                    "タグ名は64文字以内です。"
                } else {
                    "タグ名に空白は使えません。"
                })
                .size(11.0)
                .color(egui::Color32::from_rgb(220, 120, 90)),
            );
        });
    }

    let query_key = crate::tags_db::normalize_tag_key(&normalized);
    draw_native_tag_picker_tabs(ui, recent_tab);
    let mut choices = native_picker_choices(metadata, &query_key, *recent_tab);
    choices.truncate(12);
    ui.add_space(4.0);
    if choices.is_empty() {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            ui.label(egui::RichText::new("候補なし").size(11.0).weak());
        });
        return;
    }

    for choice in choices {
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let tag = format!("#{}", choice.name);
            let label_w = (ui.available_width() - 118.0).max(96.0);
            // タグ名は固定幅 label_w を確保しつつ左揃えにする。`add_sized` は中央寄せ +
            // 引き伸ばしになり、行ごとに `#` の x がずれて読みづらい。`set_min_width` で
            // label_w を必ず消費し、右側の件数 / ボタン列の右揃えを保つ。
            let resp = ui
                .allocate_ui_with_layout(
                    egui::vec2(label_w, 20.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(label_w);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&tag)
                                    .monospace()
                                    .color(egui::Color32::from_rgb(246, 248, 252)),
                            )
                            .truncate(),
                        )
                    },
                )
                .inner;
            resp.on_hover_text(tag);
            let meta = if choice.count > 0 {
                format!("{}件", choice.count)
            } else if choice.pinned {
                "ピン".to_string()
            } else {
                String::new()
            };
            ui.add_sized(
                [34.0, 20.0],
                egui::Label::new(
                    egui::RichText::new(meta)
                        .size(11.0)
                        .color(egui::Color32::from_rgb(188, 198, 214)),
                ),
            );
            let is_on = native_tag_is_on(&metadata.current_tags, &choice.tag_key);
            let button_label = if is_on { "外す" } else { "付ける" };
            if ui.button(button_label).clicked() {
                if is_on {
                    commands.push(NativeOverlayCommand::RemoveTag {
                        name: choice.name.clone(),
                    });
                    *close_after_apply = true;
                } else {
                    commands.push(NativeOverlayCommand::AddTag {
                        name: choice.name.clone(),
                    });
                    *close_after_apply = true;
                }
            }
        });
    }
}

fn native_tag_input_valid(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 64
        && !crate::tags_db::tag_display_name_has_whitespace(name)
}

fn draw_native_tag_picker_tabs(ui: &mut egui::Ui, recent_tab: &mut bool) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        if ui.selectable_label(!*recent_tab, "ピン留め").clicked() {
            *recent_tab = false;
        }
        if ui.selectable_label(*recent_tab, "最近").clicked() {
            *recent_tab = true;
        }
    });
}

fn native_picker_choices(
    metadata: &NativeOverlayMetadata,
    query_key: &str,
    recent_tab: bool,
) -> Vec<NativeOverlayTagDef> {
    let mut out = Vec::new();
    let mut seen = Vec::<String>::new();
    for choice in metadata.tag_choices.iter() {
        if choice.tag_key.is_empty() || seen.iter().any(|key| key == &choice.tag_key) {
            continue;
        }
        if !query_key.is_empty() {
            if !choice.tag_key.starts_with(query_key) {
                continue;
            }
        } else if recent_tab {
            if choice.last_applied_at <= 0 {
                continue;
            }
        } else if !choice.pinned {
            continue;
        }
        seen.push(choice.tag_key.clone());
        out.push(choice.clone());
    }
    if !query_key.is_empty() {
        out.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.last_applied_at.cmp(&a.last_applied_at))
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    } else if recent_tab {
        out.sort_by(|a, b| {
            b.last_applied_at
                .cmp(&a.last_applied_at)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
    }
    out
}

pub(super) fn draw_native_metadata_panel(
    ctx: &egui::Context,
    rect: egui::Rect,
    metadata: &NativeOverlayMetadata,
    transcript: &crate::transcript_display::TranscriptSnapshot,
    tag_picker_open: &mut bool,
    tag_picker_input: &mut String,
    tag_picker_focus_request: &mut bool,
    sticky_item_key: &mut Option<String>,
    sticky_tags: &mut Vec<NativeOverlayTagDef>,
    tag_picker_recent_tab: &mut bool,
    tag_picker_enter_pressed: bool,
    tag_picker_escape_pressed: bool,
    commands: &mut Vec<NativeOverlayCommand>,
    click_to_show: bool,
    info_panel_locked: bool,
    effective_info_panel_locked: bool,
    painted_rect_out: Option<&mut Option<egui::Rect>>,
) {
    egui::Area::new(egui::Id::unique("native_video_metadata_panel"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            ui.set_min_size(rect.size());
            let rect = ui.min_rect();
            if let Some(out) = painted_rect_out {
                *out = Some(rect);
            }
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(14, 14, 18, 232),
            );
            painter.line_segment(
                [rect.left_top(), rect.left_bottom()],
                egui::Stroke::new(
                    1.0,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 55),
                ),
            );
            let _ = ui.interact(
                rect,
                egui::Id::unique("native_video_metadata_panel_bg"),
                egui::Sense::click(),
            );
            painter.text(
                rect.min + egui::vec2(14.0, 14.0),
                egui::Align2::LEFT_TOP,
                "動画メタ情報",
                egui::FontId::proportional(13.0),
                egui::Color32::from_rgb(238, 238, 238),
            );
            // 鍵ボタン。静止画と同じ状態を触り、固定中は映像へ重ねず右へ領域を確保する
            // (利用者要望 2026-09-02: タグ付けしながら前後へ送りたい。backlog §1.158)。
            let lock_rect = egui::Rect::from_min_size(
                rect.right_top() + egui::vec2(-30.0, 6.0),
                egui::vec2(24.0, 24.0),
            );
            let lock_response = ui.interact(
                lock_rect,
                egui::Id::unique("native_metadata_lock"),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(
                painter,
                lock_rect,
                lock_response.hovered(),
                info_panel_locked,
            );
            crate::ui_fullscreen::draw_icons::draw_seek_lock_icon(
                painter,
                lock_rect.center(),
                lock_rect.width() * 0.34,
                info_panel_locked,
            );
            let lock_hint = if info_panel_locked {
                "固定を解除 (映像へ重ねる一時表示に戻す)"
            } else {
                "パネルを固定 (映像に重ねず、前後へ移動しても表示したまま)"
            };
            if lock_response
                .on_hover_text(crate::ui_helpers::chrome_lock_hint(
                    lock_hint,
                    info_panel_locked && !effective_info_panel_locked,
                ))
                .clicked()
            {
                commands.push(NativeOverlayCommand::ToggleInfoPanelLock);
            }
            if click_to_show && !effective_info_panel_locked {
                let close_rect = egui::Rect::from_min_size(
                    rect.right_top() + egui::vec2(-58.0, 6.0),
                    egui::vec2(24.0, 24.0),
                );
                let response = ui.interact(
                    close_rect,
                    egui::Id::unique("native_metadata_close"),
                    egui::Sense::click(),
                );
                draw_overlay_button_bg(painter, close_rect, response.hovered(), false);
                draw_overlay_close_icon(painter, close_rect);
                if response.on_hover_text("情報パネルを閉じる").clicked() {
                    *tag_picker_open = false;
                    commands.push(NativeOverlayCommand::CloseInfoPanel);
                }
            }

            let title = metadata
                .title
                .as_deref()
                .filter(|title| !title.trim().is_empty())
                .unwrap_or(if metadata.probe_info_available {
                    &metadata.file_name
                } else {
                    ""
                });
            // 「GPU経路」は ファイル open 時の能力フラグ (= GPU video device が
            // 利用可能か)。per-frame の実プレゼン経路は別行「フレーム表示」で動的に
            // 表示する。
            let gpu_path_kind = if metadata.gpu_path_active {
                "利用可能"
            } else {
                "未利用"
            };
            let decode_kind = if metadata.hw_decode_active {
                "HW"
            } else {
                "SW"
            };
            let d3d11va = if metadata.d3d11va_supported {
                "対応"
            } else {
                "非対応"
            };
            let frame_path_kind = match metadata.last_present_path {
                crate::video::decoder::PresentPathSnapshot::Gpu => "GPU (D3D11)",
                crate::video::decoder::PresentPathSnapshot::Cpu => "CPU (アップロード)",
                crate::video::decoder::PresentPathSnapshot::Pending => "確認中",
            };
            let deinterlace_text = format_deinterlace_status(
                metadata.deinterlace_mode,
                metadata.deinterlace_status,
                metadata.interlace_detected,
                metadata.deinterlace_manual,
            );
            let audio_label = metadata
                .audio_track_rows
                .iter()
                .find(|row| row.is_current)
                .map_or_else(
                    || match metadata.audio_codec.as_deref() {
                        Some(codec) if metadata.audio_bit_rate_bps > 0 => format!(
                            "{} ({})",
                            codec,
                            format_bitrate(metadata.audio_bit_rate_bps)
                        ),
                        Some(codec) => codec.to_owned(),
                        None => "なし".to_owned(),
                    },
                    |row| {
                        let mut label = row.label.clone();
                        if metadata.opened_audio_stream_index == Some(row.stream_index)
                            && metadata.audio_bit_rate_bps > 0
                        {
                            label.push_str(&format!(
                                " ({})",
                                format_bitrate(metadata.audio_bit_rate_bps)
                            ));
                        }
                        label
                    },
                );
            let mut rows = vec![
                (
                    "出力",
                    metadata
                        .audio_output_status
                        .strip_prefix("出力: ")
                        .unwrap_or(&metadata.audio_output_status)
                        .to_owned(),
                ),
                (
                    "文字起こし",
                    crate::transcript_panel::summary_value(transcript),
                ),
                ("ファイル", metadata.file_name.clone()),
                ("タイトル", title.to_string()),
                ("アーティスト", metadata.artist.clone().unwrap_or_default()),
                (
                    "元動画URL",
                    metadata.original_url.clone().unwrap_or_default(),
                ),
                ("説明", metadata.description.clone().unwrap_or_default()),
                (
                    "解像度",
                    if metadata.probe_info_available {
                        format!("{}x{}", metadata.width, metadata.height)
                    } else {
                        String::new()
                    },
                ),
                (
                    "フレームレート",
                    if metadata.probe_info_available {
                        format_fps(metadata.avg_fps)
                    } else {
                        String::new()
                    },
                ),
                ("コーデック", metadata.video_codec.clone()),
                ("デコーダ", metadata.video_decoder.clone()),
                (
                    "音声",
                    if metadata.probe_info_available {
                        audio_label
                    } else {
                        String::new()
                    },
                ),
                (
                    "音声トラック",
                    if metadata.audio_track_count >= 2 {
                        format!("{} 本", metadata.audio_track_count)
                    } else {
                        String::new()
                    },
                ),
                (
                    "総ビットレート",
                    if metadata.probe_info_available {
                        format_bitrate(metadata.bit_rate_bps)
                    } else {
                        String::new()
                    },
                ),
                (
                    "長さ",
                    if metadata.probe_info_available {
                        format_overlay_time(metadata.duration_secs)
                    } else {
                        String::new()
                    },
                ),
                (
                    "チャプター",
                    if metadata.probe_info_available {
                        metadata.chapter_count.to_string()
                    } else {
                        String::new()
                    },
                ),
                (
                    "GPU経路",
                    if metadata.probe_info_available {
                        gpu_path_kind.to_string()
                    } else {
                        String::new()
                    },
                ),
                (
                    "デコード",
                    if metadata.probe_info_available {
                        decode_kind.to_string()
                    } else {
                        String::new()
                    },
                ),
                (
                    "フレーム表示",
                    if metadata.probe_info_available {
                        frame_path_kind.to_string()
                    } else {
                        String::new()
                    },
                ),
                (
                    "デインターレース",
                    if metadata.probe_info_available {
                        deinterlace_text
                    } else {
                        String::new()
                    },
                ),
                (
                    "D3D11VA",
                    if metadata.probe_info_available {
                        d3d11va.to_string()
                    } else {
                        String::new()
                    },
                ),
            ];
            rows.retain(|(_, value)| !metadata_clean_text(value).is_empty());

            let content_rect = egui::Rect::from_min_max(rect.min + egui::vec2(0.0, 38.0), rect.max);
            let mut content_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(content_rect)
                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
            );
            content_ui.spacing_mut().scroll = native_metadata_panel_scroll_style();
            egui::ScrollArea::vertical()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .id_salt("native_video_metadata_scroll")
                .auto_shrink([false; 2])
                .max_height(content_rect.height())
                .show(&mut content_ui, |ui| {
                    ui.add_space(6.0);
                    if sync_native_tag_sticky(metadata, sticky_item_key, sticky_tags) {
                        close_native_tag_picker(
                            tag_picker_open,
                            tag_picker_input,
                            tag_picker_focus_request,
                            tag_picker_recent_tab,
                        );
                    }
                    if *tag_picker_open {
                        // Escape でピッカーを閉じる (静止画右パネルと挙動を揃える)。
                        // IME 変換キャンセルの Escape は呼び出し側で除外済み。
                        if tag_picker_escape_pressed {
                            close_native_tag_picker(
                                tag_picker_open,
                                tag_picker_input,
                                tag_picker_focus_request,
                                tag_picker_recent_tab,
                            );
                            return;
                        }
                        draw_native_tag_picker_panel(
                            ui,
                            metadata,
                            tag_picker_open,
                            tag_picker_input,
                            tag_picker_focus_request,
                            tag_picker_recent_tab,
                            tag_picker_enter_pressed,
                            commands,
                        );
                        return;
                    }
                    // ── ★ レーティング (最上段。★ → タグ → 内容 の統一順序、Inc 5 FB) ──
                    // タイトル/タグ/メタ行と同じ 14px の左インデントを付ける (Inc 5 FB: 動画は
                    // ★行だけ左余白が無く音楽ビューと食い違っていた)。
                    let star_cmd = ui
                        .horizontal(|ui| {
                            ui.add_space(14.0);
                            crate::ui_helpers::draw_rating_stars(ui, metadata.rating)
                        })
                        .inner;
                    if let Some(new_stars) = star_cmd {
                        commands.push(NativeOverlayCommand::SetRating { stars: new_stars });
                    }
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);
                    draw_native_tag_panel(
                        ui,
                        metadata,
                        tag_picker_open,
                        tag_picker_input,
                        tag_picker_focus_request,
                        tag_picker_recent_tab,
                        sticky_item_key,
                        sticky_tags,
                        commands,
                    );
                    if (!metadata.shortcut_tags.is_empty()
                        || !metadata.current_tags.is_empty()
                        || *tag_picker_open)
                        && !rows.is_empty()
                    {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(8.0);
                    }
                    for (label, value) in rows {
                        let value = metadata_clean_text(&value);
                        ui.horizontal_top(|ui| {
                            ui.add_space(14.0);
                            ui.add_sized(
                                egui::vec2(88.0, 18.0),
                                egui::Label::new(
                                    egui::RichText::new(label).monospace().size(11.0).weak(),
                                ),
                            );
                            ui.vertical(|ui| {
                                ui.set_width((rect.width() - 118.0).max(160.0));
                                if let Some(url) = crate::ui_text_links::draw_text_with_links(
                                    ui,
                                    &value,
                                    crate::ui_fonts::user_text_font(12.0),
                                    egui::Color32::from_rgb(230, 230, 230),
                                    egui::Color32::from_rgb(115, 180, 255),
                                ) {
                                    commands.push(NativeOverlayCommand::OpenExternalUrl { url });
                                }
                            });
                        });
                        ui.add_space(7.0);
                    }
                });
        });
}

pub(super) fn native_metadata_panel_scroll_style() -> egui::style::ScrollStyle {
    let mut scroll = egui::style::ScrollStyle::solid();
    scroll.bar_width = 8.0;
    scroll.bar_inner_margin = 4.0;
    scroll.bar_outer_margin = 2.0;
    scroll.foreground_color = true;
    scroll
}

pub(super) fn draw_native_tile_overlay(
    ctx: &egui::Context,
    overlay_width_points: f32,
    overlay_height_points: f32,
    state: &NativeOverlayTileOverlay,
    tile_texture_ids: &HashMap<usize, egui::TextureId>,
    commands: &mut Vec<NativeOverlayCommand>,
) {
    // タイルグリッドは `Order::Background` で描く。固定ヘッダー (Middle) と
    // 浮動 UI (toast / popup = Foreground) より必ず下に置くため。
    // grid をヘッダーと同じ Order にすると、egui の `Area` は click されたレイヤを `move_to_top`
    // するので、グリッド背景を 1 回クリックしただけで grid が上バーの上に昇格し、
    // grid 先頭の全画面不透明黒塗りが上バーを丸ごと隠してしまう (= 上バーのボタンも
    // 押せなくなる)。Order を分ければ描画順は固定で `move_to_top` の影響を受けない。
    egui::Area::new(egui::Id::unique("native_video_tile_overlay"))
        .order(egui::Order::Background)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
            let full_rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(overlay_width_points, overlay_height_points),
            );
            ui.set_min_size(full_rect.size());
            let painter = ui.painter();
            painter.rect_filled(full_rect, 0.0, egui::Color32::BLACK);
            let _ = ui.interact(
                full_rect,
                egui::Id::unique("native_video_tile_overlay_bg"),
                egui::Sense::click(),
            );

            // ヘッダー (タイトル / メタデータ / ボタン列) は draw_native_top_bar_tile が
            // 描画する。タイルオーバーレイは中央の preparing 文言とグリッドだけを担う。

            if state.progress_done == 0 && !state.finished {
                let message = state
                    .video_open_status
                    .map(crate::video::avio_progress::build_preparing_message)
                    .unwrap_or_else(|| "タイルを準備中...".to_string());
                painter.text(
                    full_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    message,
                    egui::FontId::proportional(20.0),
                    egui::Color32::from_gray(180),
                );
            }

            let columns = state.columns.max(1);
            let label_h = 16.0;
            let label_text_y_offset = 3.0;
            let cell_pad = 3.0;
            let cell_bottom_pad = 5.0;
            let gap_x = 6.0;
            let gap_y = 6.0;
            let grid_left = 16.0;
            let total_grid_w = (overlay_width_points - grid_left * 2.0).max(240.0);
            let tile_w = ((total_grid_w - gap_x * columns.saturating_sub(1) as f32)
                / columns as f32)
                .floor()
                .max(40.0);
            let aspect_h = if state.tile_w > 0 && state.tile_h > 0 {
                state.tile_h as f32 / state.tile_w as f32
            } else {
                9.0 / 16.0
            };
            let tile_h = (tile_w * aspect_h).round().max(30.0);
            let grid_top = 56.0;
            let selected_idx = state
                .selected_idx
                .filter(|idx| *idx < state.timestamps.len());

            for idx in 0..state.timestamps.len() {
                let col = idx % columns;
                let row = idx / columns;
                let x0 = grid_left + (tile_w + gap_x) * col as f32;
                let y0 = grid_top + (tile_h + label_h + gap_y) * row as f32;
                let tile_rect =
                    egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(tile_w, tile_h));
                if tile_rect.max.y > overlay_height_points - (label_h + cell_bottom_pad) {
                    continue;
                }
                let label_rect = egui::Rect::from_min_max(
                    egui::pos2(tile_rect.min.x, tile_rect.max.y),
                    egui::pos2(tile_rect.max.x, tile_rect.max.y + label_h),
                );
                let cell_rect = egui::Rect::from_min_max(
                    tile_rect.min - egui::vec2(cell_pad, cell_pad),
                    label_rect.max + egui::vec2(cell_pad, cell_bottom_pad),
                );
                let selected = selected_idx == Some(idx);

                if selected {
                    painter.rect_filled(cell_rect, 6.0, egui::Color32::from_rgb(255, 194, 62));
                }
                painter.rect_filled(tile_rect, 4.0, egui::Color32::from_rgb(28, 28, 32));
                if let Some(texture_id) = tile_texture_ids.get(&idx) {
                    painter.image(
                        *texture_id,
                        tile_rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                } else {
                    painter.text(
                        tile_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "...",
                        egui::FontId::proportional(20.0),
                        egui::Color32::from_gray(120),
                    );
                }
                painter.rect_stroke(
                    tile_rect,
                    4.0,
                    egui::Stroke::new(1.0, egui::Color32::from_gray(82)),
                    egui::StrokeKind::Inside,
                );

                let pts = state.timestamps.get(idx).copied().unwrap_or(0.0);
                painter.text(
                    label_rect.center() + egui::vec2(0.0, label_text_y_offset),
                    egui::Align2::CENTER_CENTER,
                    format_overlay_time(pts),
                    egui::FontId::proportional(12.0),
                    if selected {
                        egui::Color32::from_rgb(28, 22, 8)
                    } else {
                        egui::Color32::from_rgb(220, 220, 220)
                    },
                );

                let resp = ui.interact(
                    cell_rect,
                    egui::Id::unique(("native_video_tile", idx)),
                    egui::Sense::click(),
                );
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    painter.rect_stroke(
                        tile_rect.expand(1.0),
                        4.0,
                        egui::Stroke::new(2.0, egui::Color32::from_rgb(235, 235, 235)),
                        egui::StrokeKind::Inside,
                    );
                }
                if selected {
                    painter.rect_stroke(
                        tile_rect.expand(1.0),
                        5.0,
                        egui::Stroke::new(2.0, egui::Color32::from_rgb(28, 22, 8)),
                        egui::StrokeKind::Inside,
                    );
                    painter.rect_stroke(
                        cell_rect,
                        6.0,
                        egui::Stroke::new(3.0, egui::Color32::from_rgb(255, 223, 96)),
                        egui::StrokeKind::Inside,
                    );
                }
                if resp.clicked() {
                    commands.push(NativeOverlayCommand::TileSeek { target_secs: pts });
                }
            }
        });
}

/// `source_delta_ms` を再生速度で正規化した「実 frame interval (ms)」を返す。
/// 0.5x なら 2 倍、2x なら半分。speed が NaN や 0 近傍なら 1.0 倍として扱う。
pub(super) fn native_perf_effective_interval_ms(sample: &NativeOverlayPerfSample) -> f32 {
    let speed = if sample.playback_speed.is_finite() && sample.playback_speed > 0.05 {
        sample.playback_speed
    } else {
        1.0
    };
    sample.source_delta_ms / speed
}

pub(super) fn native_perf_expected_frame_ms(history: &[NativeOverlayPerfSample]) -> f32 {
    native_perf_expected_frame_ms_from_values(
        history
            .iter()
            .rev()
            .take(180)
            .map(native_perf_effective_interval_ms),
    )
    .unwrap_or(16.67)
}

pub(super) fn native_perf_expected_frame_ms_from_samples<I>(samples: I) -> Option<f32>
where
    I: IntoIterator<Item = NativeOverlayPerfSample>,
{
    native_perf_expected_frame_ms_from_values(
        samples
            .into_iter()
            .map(|sample| native_perf_effective_interval_ms(&sample)),
    )
}

pub(super) fn native_perf_expected_frame_ms_from_values<I>(values: I) -> Option<f32>
where
    I: IntoIterator<Item = f32>,
{
    // Upper bound 250ms は MIN_PLAYBACK_SPEED=0.25 × 24fps (= 166.7ms) に余裕を持たせた値。
    // filter (= 入力 reject) と clamp (= 出力丸め) で同じ値にしておくと、24fps を 0.25x で
    // 再生した時に median が input を通過しても出力で潰れる、という不整合を防げる。
    const EXPECTED_MS_MAX: f32 = 250.0;
    let mut values: Vec<f32> = values
        .into_iter()
        .filter(|value| value.is_finite() && *value > 0.5 && *value < EXPECTED_MS_MAX)
        .collect();
    if values.is_empty() {
        return None;
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(values[values.len() / 2].clamp(1.0, EXPECTED_MS_MAX))
}

pub(super) fn native_perf_visible_fps(history: &[NativeOverlayPerfSample]) -> Option<f32> {
    let last = history.last()?;
    let now = last.arrival;
    let mut prev_visible = false;
    let mut interval_sum_ms = 0.0_f32;
    let mut interval_count = 0_u32;
    for sample in history {
        let age = now.saturating_duration_since(sample.arrival).as_secs_f32();
        if age > NATIVE_PERF_GRAPH_SECS {
            continue;
        }
        if prev_visible && sample.interval_ms.is_finite() && sample.interval_ms > 0.0 {
            interval_sum_ms += sample.interval_ms;
            interval_count = interval_count.saturating_add(1);
        }
        prev_visible = true;
    }
    if interval_count == 0 || interval_sum_ms <= 0.0 {
        return None;
    }
    Some((interval_count as f32 * 1000.0) / interval_sum_ms)
}

pub(super) fn native_perf_av_value_color(value_ms: f32) -> egui::Color32 {
    let abs = value_ms.abs();
    if !abs.is_finite() || abs < NATIVE_PERF_AV_OFFSET_NORMAL_MS {
        egui::Color32::from_rgb(168, 176, 188)
    } else if abs < NATIVE_PERF_AV_OFFSET_SEVERE_MS {
        egui::Color32::from_rgb(255, 152, 60)
    } else {
        egui::Color32::from_rgb(255, 112, 112)
    }
}

pub(super) fn native_perf_sample_has_late_drop(sample: &NativeOverlayPerfSample) -> bool {
    sample.late_drop_delta > 0
}

pub(super) fn native_perf_sample_has_audio_underrun_band(sample: &NativeOverlayPerfSample) -> bool {
    sample.audio_active && sample.audio_underrun_active
}

pub(super) fn native_perf_should_thin_sample(
    sample: &NativeOverlayPerfSample,
    last_draw_x: f32,
    x: f32,
    idx: usize,
    history_len: usize,
) -> bool {
    !native_perf_sample_has_late_drop(sample)
        && (last_draw_x - x).abs() < 0.75
        && idx + 1 < history_len
}

pub(super) fn thumbnail_rgba_key(thumbnail: &NativeOverlayThumbnail) -> u64 {
    let ptr = Arc::as_ptr(&thumbnail.rgba) as usize as u64;
    ptr ^ thumbnail.target_secs.to_bits()
}

pub(super) fn fit_rect_in_rect(content_size: egui::Vec2, outer: egui::Rect) -> egui::Rect {
    if content_size.x <= 0.0 || content_size.y <= 0.0 {
        return outer;
    }
    let scale = (outer.width() / content_size.x).min(outer.height() / content_size.y);
    let size = content_size * scale;
    egui::Rect::from_center_size(outer.center(), size)
}

pub(super) fn native_jump_panel_width() -> f32 {
    crate::ui_helpers::VIDEO_LEFT_PANEL_WIDTH
}

pub(super) fn native_metadata_panel_width() -> f32 {
    crate::ui_helpers::VIDEO_RIGHT_PANEL_WIDTH
}

pub(super) fn native_panel_top() -> f32 {
    56.0
}

pub(super) fn native_jump_panel_rect(
    overlay_height_points: f32,
    bottom_bar_height: f32,
) -> egui::Rect {
    let top = native_panel_top();
    // パネル底辺 = 受け取った占有高 (下バーとストリップ) の上端 - 2pt の隙間。
    // 呼び出し側で解決済みの下バーとストリップの占有高を受け取る。
    let panel_h = (overlay_height_points - top - (bottom_bar_height + 2.0)).max(240.0);
    egui::Rect::from_min_size(
        egui::pos2(0.0, top),
        egui::vec2(native_jump_panel_width(), panel_h),
    )
}

pub(super) fn native_metadata_panel_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    bottom_bar_height: f32,
) -> egui::Rect {
    let panel_w = native_metadata_panel_width().min(overlay_width_points * 0.5);
    let top = native_panel_top();
    let panel_h = (overlay_height_points - top - (bottom_bar_height + 2.0)).max(260.0);
    egui::Rect::from_min_size(
        egui::pos2(overlay_width_points - panel_w, top),
        egui::vec2(panel_w, panel_h),
    )
}

pub(super) fn native_vst3_panel_rect(
    overlay_width_points: f32,
    overlay_height_points: f32,
    bottom_bar_height: f32,
    panel: &NativeOverlayVst3Panel,
) -> egui::Rect {
    native_vst3_panel_rect_with_note(
        overlay_width_points,
        overlay_height_points,
        bottom_bar_height,
        panel,
        panel.effects_bypassed,
    )
}

fn native_vst3_panel_rect_with_note(
    overlay_width_points: f32,
    overlay_height_points: f32,
    bottom_bar_height: f32,
    panel: &NativeOverlayVst3Panel,
    effects_bypassed: bool,
) -> egui::Rect {
    let width = 380.0_f32.min((overlay_width_points - 32.0).max(260.0));
    let row_count = panel.slots.len().max(1).min(10) as f32;
    let desired_height = 154.0
        + row_count * 28.0
        + if effects_bypassed {
            NATIVE_VST3_EFFECTS_NOTE_HEIGHT
        } else {
            0.0
        };
    // パネル下端 = 解決済みの通常バー上端 - 10pt の隙間。
    // 通常バーを隠す場合も、同じ bottom_bar_height から最大高を解く。
    let max_height =
        (overlay_height_points - native_panel_top() - (bottom_bar_height + 10.0)).max(240.0);
    let height = desired_height.clamp(236.0, max_height.min(620.0));
    egui::Rect::from_min_size(
        egui::pos2(18.0, native_panel_top() + 10.0),
        egui::vec2(width, height),
    )
}

pub(super) fn native_vst3_slot_list_height(panel: &NativeOverlayVst3Panel) -> f32 {
    let row_count = panel.slots.len().max(1).min(10) as f32;
    (row_count * 28.0 + 8.0).min(288.0)
}

pub(super) fn metadata_clean_text(value: &str) -> String {
    let normalized = value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace("\\r\\n", "\n")
        .replace("\\n", "\n");
    let mut lines = Vec::new();
    let mut last_was_blank = true;
    for line in normalized.lines() {
        let cleaned = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() {
            if !last_was_blank {
                lines.push(String::new());
                last_was_blank = true;
            }
        } else {
            lines.push(cleaned);
            last_was_blank = false;
        }
    }
    while lines.last().is_some_and(|line| line.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

pub(super) fn timeline_markers_match(
    a: &[NativeOverlayTimelineMarker],
    b: &[NativeOverlayTimelineMarker],
) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b.iter())
            .all(|(a, b)| a.kind == b.kind && (a.pts_secs - b.pts_secs).abs() <= f64::EPSILON)
}

// Select a single interval row per kind, using the last list entry to break ties.
// Pins represent frames and never own an active interval.
fn find_active_jump_row(
    entries: &[NativeOverlayJumpEntry],
    position_secs: f64,
    kind: NativeOverlayTimelineMarkerKind,
) -> Option<usize> {
    if kind == NativeOverlayTimelineMarkerKind::Pin {
        return None;
    }
    entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.kind == kind && entry.pts_secs <= position_secs)
        .max_by(|(_, a), (_, b)| a.pts_secs.total_cmp(&b.pts_secs))
        .map(|(idx, _)| idx)
}

/// 現在再生位置の **直前にある最後のチャプター/ブックマーク** を返す。
///
/// 「現在再生中」の判定基準: `entry.pts_secs <= position_secs` を満たすマーカー群から
/// `pts_secs` が最大のものを選ぶ (= ユーザーが「ここから先まで進んだ」最後のマーカー)。
/// Pin は含めない (= ユーザーが付けたフレームピンであり「再生中の区間」を表さないため)。
///
/// 種別優先順位: 「(s) 直近の方を表示」を採用。Chapter / Bookmark の区別なく **pts_secs
/// が最大** のものを返す (= 種別関係なく時間的に直前のマーカー)。
///
/// すべてのマーカーが現在位置より後 / 一覧が空 / 該当 kind が無い場合は None。
pub(super) fn find_now_playing_marker(
    entries: &[NativeOverlayJumpEntry],
    position_secs: f64,
) -> Option<&NativeOverlayJumpEntry> {
    entries
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                NativeOverlayTimelineMarkerKind::Chapter
                    | NativeOverlayTimelineMarkerKind::Bookmark
            )
        })
        .filter(|entry| entry.pts_secs <= position_secs)
        .max_by(|a, b| {
            a.pts_secs
                .partial_cmp(&b.pts_secs)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

pub(super) fn jump_entries_match(
    a: &[NativeOverlayJumpEntry],
    b: &[NativeOverlayJumpEntry],
) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(a, b)| {
            a.kind == b.kind
                && a.bookmark_id == b.bookmark_id
                && a.title == b.title
                && (a.pts_secs - b.pts_secs).abs() <= f64::EPSILON
                && a.thumbnail.as_ref().map(thumbnail_rgba_key)
                    == b.thumbnail.as_ref().map(thumbnail_rgba_key)
        })
}

pub(super) fn target_has_marker(
    markers: &[NativeOverlayTimelineMarker],
    target_secs: f64,
    duration_secs: f64,
    kind_matches: impl Fn(NativeOverlayTimelineMarkerKind) -> bool,
) -> bool {
    let tolerance = (duration_secs / 300.0).clamp(0.15, 1.5);
    markers.iter().any(|marker| {
        kind_matches(marker.kind) && (marker.pts_secs - target_secs).abs() <= tolerance
    })
}

pub(super) fn draw_timeline_marker(
    painter: &egui::Painter,
    bar_rect: egui::Rect,
    duration_secs: f64,
    marker: NativeOverlayTimelineMarker,
) {
    if duration_secs <= 0.0 || !marker.pts_secs.is_finite() {
        return;
    }
    let frac = (marker.pts_secs / duration_secs).clamp(0.0, 1.0) as f32;
    let x = bar_rect.min.x + bar_rect.width() * frac;
    let (height, color) = match marker.kind {
        NativeOverlayTimelineMarkerKind::Pin => (30.0, egui::Color32::from_rgb(140, 245, 170)),
        NativeOverlayTimelineMarkerKind::Bookmark => {
            (28.0, crate::video_jump::BOOKMARK_MARKER_COLOR)
        }
        NativeOverlayTimelineMarkerKind::Chapter => (24.0, crate::video_jump::CHAPTER_MARKER_COLOR),
    };
    let top = bar_rect.center().y - height * 0.5;
    let bottom = bar_rect.center().y + height * 0.5;
    painter.line_segment(
        [egui::pos2(x, top), egui::pos2(x, bottom)],
        egui::Stroke::new(2.0, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 150)),
    );
    painter.line_segment(
        [egui::pos2(x, top), egui::pos2(x, bottom)],
        egui::Stroke::new(1.0, color),
    );
}

pub(crate) fn draw_overlay_button_bg(
    painter: &egui::Painter,
    rect: egui::Rect,
    hovered: bool,
    active: bool,
) {
    let bg = if active {
        egui::Color32::from_rgba_unmultiplied(80, 140, 220, 190)
    } else if hovered {
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 34)
    } else {
        egui::Color32::TRANSPARENT
    };
    painter.rect_filled(rect, 4.0, bg);
}

pub(crate) fn draw_overlay_play_icon(painter: &egui::Painter, c: egui::Pos2, r: f32) {
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(c.x - r * 0.45, c.y - r * 0.70),
            egui::pos2(c.x - r * 0.45, c.y + r * 0.70),
            egui::pos2(c.x + r * 0.65, c.y),
        ],
        egui::Color32::WHITE,
        egui::Stroke::NONE,
    ));
}

pub(crate) fn draw_overlay_pause_icon(painter: &egui::Painter, c: egui::Pos2, r: f32) {
    let stroke = egui::Stroke::new((r * 0.34).max(2.0), egui::Color32::WHITE);
    painter.line_segment(
        [
            egui::pos2(c.x - r * 0.35, c.y - r),
            egui::pos2(c.x - r * 0.35, c.y + r),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(c.x + r * 0.35, c.y - r),
            egui::pos2(c.x + r * 0.35, c.y + r),
        ],
        stroke,
    );
}

pub(crate) fn draw_overlay_replay_icon(painter: &egui::Painter, c: egui::Pos2, r: f32) {
    use std::f32::consts::PI;

    let white = egui::Color32::WHITE;
    let stroke_w = (r * 0.18).max(1.8);
    let stroke = egui::Stroke::new(stroke_w, white);
    let radius = r * 0.78;

    // Draw a counter-clockwise replay arc, leaving room for the arrow head near 12 o'clock.
    let gap_half = 0.45;
    let start_angle = -PI / 2.0 + gap_half;
    let end_angle = start_angle - (2.0 * PI - 2.0 * gap_half);
    let segments = 40;
    let mut arc_points = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let angle = start_angle + (end_angle - start_angle) * t;
        arc_points.push(egui::pos2(
            c.x + radius * angle.cos(),
            c.y + radius * angle.sin(),
        ));
    }
    painter.add(egui::Shape::line(arc_points, stroke));

    let arrow_size = r * 0.32;
    let end_pos = egui::pos2(
        c.x + radius * end_angle.cos(),
        c.y + radius * end_angle.sin(),
    );
    let tangent = end_angle - PI / 2.0;
    let tip = egui::pos2(
        end_pos.x + arrow_size * tangent.cos(),
        end_pos.y + arrow_size * tangent.sin(),
    );
    let base_offset = arrow_size * 0.55;
    let base_a = egui::pos2(
        end_pos.x + base_offset * end_angle.cos(),
        end_pos.y + base_offset * end_angle.sin(),
    );
    let base_b = egui::pos2(
        end_pos.x - base_offset * end_angle.cos(),
        end_pos.y - base_offset * end_angle.sin(),
    );
    painter.add(egui::Shape::convex_polygon(
        vec![tip, base_a, base_b],
        white,
        egui::Stroke::NONE,
    ));

    let tri_x = r * 0.38;
    let tri_y = r * 0.42;
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(c.x + tri_x, c.y),
            egui::pos2(c.x - tri_x * 0.65, c.y - tri_y),
            egui::pos2(c.x - tri_x * 0.65, c.y + tri_y),
        ],
        white,
        egui::Stroke::NONE,
    ));
}

pub(crate) fn draw_overlay_loop_icon(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    color: egui::Color32,
) {
    let stroke = egui::Stroke::new((r * 0.16).max(1.5), color);
    let left = c.x - r * 0.78;
    let right = c.x + r * 0.78;
    let top = c.y - r * 0.42;
    let bottom = c.y + r * 0.42;
    painter.line_segment([egui::pos2(left, top), egui::pos2(right, top)], stroke);
    painter.line_segment(
        [egui::pos2(right, bottom), egui::pos2(left, bottom)],
        stroke,
    );
    painter.line_segment(
        [egui::pos2(left, top), egui::pos2(left, c.y - r * 0.12)],
        stroke,
    );
    painter.line_segment(
        [egui::pos2(right, bottom), egui::pos2(right, c.y + r * 0.12)],
        stroke,
    );
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(right + r * 0.03, top),
            egui::pos2(right - r * 0.34, top - r * 0.25),
            egui::pos2(right - r * 0.34, top + r * 0.25),
        ],
        color,
        egui::Stroke::NONE,
    ));
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(left - r * 0.03, bottom),
            egui::pos2(left + r * 0.34, bottom - r * 0.25),
            egui::pos2(left + r * 0.34, bottom + r * 0.25),
        ],
        color,
        egui::Stroke::NONE,
    ));
}

pub(crate) fn draw_overlay_continuous_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    mode: crate::video::VideoContinuousMode,
) {
    fn draw_triangle(painter: &egui::Painter, c: egui::Pos2, w: f32, h: f32, color: egui::Color32) {
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(c.x + w * 0.45, c.y),
                egui::pos2(c.x - w * 0.45, c.y - h * 0.5),
                egui::pos2(c.x - w * 0.45, c.y + h * 0.5),
            ],
            color,
            egui::Stroke::NONE,
        ));
    }
    fn draw_arrow_head(
        painter: &egui::Painter,
        tip: egui::Pos2,
        dir: egui::Vec2,
        size: f32,
        color: egui::Color32,
    ) {
        let dir = dir.normalized();
        let normal = egui::vec2(-dir.y, dir.x);
        let base = tip - dir * size;
        painter.add(egui::Shape::convex_polygon(
            vec![
                tip,
                base + normal * size * 0.55,
                base - normal * size * 0.55,
            ],
            color,
            egui::Stroke::NONE,
        ));
    }

    let c = rect.center();
    let side = rect.width().min(rect.height());
    let base = egui::Color32::from_rgb(238, 238, 238);
    let accent = egui::Color32::from_rgb(35, 175, 225);
    let stroke = egui::Stroke::new((side * 0.055).max(1.25), base);
    let row_gap = side * 0.24;
    let y0 = c.y - row_gap;
    let y1 = c.y;
    let y2 = c.y + row_gap;
    let line_x0 = c.x - side * 0.12;
    let line_x1 = c.x + side * 0.08;
    let dot_x = c.x - side * 0.34;
    let dot_r = side * 0.035;

    draw_triangle(
        painter,
        egui::pos2(dot_x, y0),
        side * 0.22,
        side * 0.25,
        base,
    );
    painter.line_segment([egui::pos2(line_x0, y0), egui::pos2(line_x1, y0)], stroke);
    for y in [y1, y2] {
        painter.circle_filled(egui::pos2(dot_x, y), dot_r, base);
        painter.line_segment([egui::pos2(line_x0, y), egui::pos2(line_x1, y)], stroke);
    }

    let arrow_stroke = egui::Stroke::new((side * 0.075).max(1.65), accent);
    let arrow_size = side * 0.15;
    match mode {
        crate::video::VideoContinuousMode::Off => {}
        crate::video::VideoContinuousMode::Continuous => {
            let elbow_x = c.x + side * 0.40;
            let start = egui::pos2(line_x1 + side * 0.10, y0);
            let elbow = egui::pos2(elbow_x, y0);
            let tip = egui::pos2(elbow_x, y1 + side * 0.13);
            painter.line_segment([start, elbow], arrow_stroke);
            painter.line_segment([elbow, tip], arrow_stroke);
            draw_arrow_head(painter, tip, egui::vec2(0.0, 1.0), arrow_size, accent);
        }
        crate::video::VideoContinuousMode::ContinuousLoop => {
            let right_x = c.x + side * 0.43;
            let tail_x = line_x1 + side * 0.10;
            let tip = egui::pos2(line_x1 + side * 0.06, y0);
            let top_right = egui::pos2(right_x, y0);
            let bottom_right = egui::pos2(right_x, y2);
            let bottom_start = egui::pos2(tail_x, y2);
            painter.line_segment([bottom_start, bottom_right], arrow_stroke);
            painter.line_segment([bottom_right, top_right], arrow_stroke);
            painter.line_segment([top_right, tip], arrow_stroke);
            draw_arrow_head(painter, tip, egui::vec2(-1.0, 0.0), arrow_size, accent);
        }
    }
}

pub(crate) fn draw_overlay_bookmark_icon(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    fill: egui::Color32,
) {
    let rect = egui::Rect::from_center_size(c, egui::vec2(r * 1.10, r * 1.55));
    let notch = egui::pos2(rect.center().x, rect.max.y - r * 0.35);
    painter.add(egui::Shape::convex_polygon(
        vec![
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            notch,
            rect.left_bottom(),
        ],
        fill,
        egui::Stroke::new(1.2, egui::Color32::from_rgb(255, 245, 190)),
    ));
}

/// 一括ブックマーク登録用のアイコン。
/// 左側に小さなブックマーク、右側に「リスト」を示す 3 本の横線。
pub(super) fn draw_overlay_bulk_bookmark_icon(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    fill: egui::Color32,
) {
    // 左側の小さなブックマーク (個別 bookmark の縮小版)
    let mark_w = r * 0.85;
    let mark_h = r * 1.30;
    let mark_center = egui::pos2(c.x - r * 0.55, c.y);
    let rect = egui::Rect::from_center_size(mark_center, egui::vec2(mark_w, mark_h));
    let notch = egui::pos2(rect.center().x, rect.max.y - r * 0.28);
    painter.add(egui::Shape::convex_polygon(
        vec![
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            notch,
            rect.left_bottom(),
        ],
        fill,
        egui::Stroke::new(1.0, egui::Color32::from_rgb(255, 245, 190)),
    ));
    // 右側のリスト線 (3 本)
    let line_color = fill;
    let stroke = egui::Stroke::new(1.4, line_color);
    let x0 = c.x + r * 0.15;
    let x1 = c.x + r * 0.85;
    for i in 0..3 {
        let y = c.y + (i as f32 - 1.0) * r * 0.45;
        painter.line_segment([egui::pos2(x0, y), egui::pos2(x1, y)], stroke);
    }
}

pub(super) fn draw_overlay_pencil_icon(
    painter: &egui::Painter,
    rect: egui::Rect,
    color: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.6, color);
    let a = egui::pos2(
        rect.min.x + rect.width() * 0.30,
        rect.max.y - rect.height() * 0.28,
    );
    let b = egui::pos2(
        rect.max.x - rect.width() * 0.24,
        rect.min.y + rect.height() * 0.34,
    );
    painter.line_segment([a, b], stroke);
    painter.line_segment(
        [
            egui::pos2(a.x - 2.2, a.y + 2.2),
            egui::pos2(a.x + 3.2, a.y + 3.2),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(b.x - 2.8, b.y - 1.6),
            egui::pos2(b.x + 1.8, b.y + 2.8),
        ],
        stroke,
    );
}

pub(super) fn draw_overlay_pin_icon(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    color: egui::Color32,
) {
    let stroke = egui::Stroke::new((r * 0.18).max(1.5), color);
    let head = egui::Rect::from_center_size(
        egui::pos2(c.x - r * 0.05, c.y - r * 0.32),
        egui::vec2(r * 0.95, r * 0.48),
    );
    painter.rect_filled(head, 1.5, color);
    painter.line_segment(
        [
            egui::pos2(c.x - r * 0.06, c.y - r * 0.05),
            egui::pos2(c.x + r * 0.32, c.y + r * 0.44),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(c.x + r * 0.32, c.y + r * 0.44),
            egui::pos2(c.x + r * 0.08, c.y + r * 0.72),
        ],
        stroke,
    );
    painter.line_segment(
        [
            egui::pos2(c.x + r * 0.10, c.y + r * 0.26),
            egui::pos2(c.x - r * 0.48, c.y + r * 0.84),
        ],
        egui::Stroke::new((r * 0.12).max(1.2), color),
    );
}

pub(crate) fn draw_overlay_speaker_icon(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: f32,
    muted: bool,
) {
    let white = egui::Color32::WHITE;
    let body = egui::Rect::from_min_max(
        egui::pos2(c.x - r * 0.75, c.y - r * 0.38),
        egui::pos2(c.x - r * 0.40, c.y + r * 0.38),
    );
    painter.rect_filled(body, 1.0, white);
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(body.max.x, body.min.y),
            egui::pos2(c.x + r * 0.10, c.y - r * 0.68),
            egui::pos2(c.x + r * 0.10, c.y + r * 0.68),
            egui::pos2(body.max.x, body.max.y),
        ],
        white,
        egui::Stroke::NONE,
    ));
    if muted {
        let stroke = egui::Stroke::new((r * 0.16).max(2.0), egui::Color32::from_rgb(240, 100, 100));
        painter.line_segment(
            [
                egui::pos2(c.x + r * 0.30, c.y - r * 0.50),
                egui::pos2(c.x + r * 0.85, c.y + r * 0.50),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(c.x + r * 0.85, c.y - r * 0.50),
                egui::pos2(c.x + r * 0.30, c.y + r * 0.50),
            ],
            stroke,
        );
    } else {
        let stroke = egui::Stroke::new((r * 0.13).max(1.4), white);
        painter.line_segment(
            [
                egui::pos2(c.x + r * 0.35, c.y - r * 0.35),
                egui::pos2(c.x + r * 0.35, c.y + r * 0.35),
            ],
            stroke,
        );
        painter.line_segment(
            [
                egui::pos2(c.x + r * 0.62, c.y - r * 0.55),
                egui::pos2(c.x + r * 0.62, c.y + r * 0.55),
            ],
            stroke,
        );
    }
}

pub(super) fn finite_nonnegative(value: f64) -> f64 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        0.0
    }
}

pub(super) fn finite_video_volume(value: f64) -> f64 {
    if value.is_finite() {
        crate::settings::clamp_video_volume(value)
    } else {
        0.0
    }
}

/// 音量 dB フェーダースライダー (動画 HUD / 音楽 HUD 共有、Inc 5c-B1)。
///
/// `vol_rect` にトラック背景 + fill (0dB 未満 = グレー / 0dB 超 = ブースト黄) +
/// `VIDEO_VOLUME_FADER_DB_MARKS` の目盛りを painter だけで描き、クリック / ドラッグ /
/// ダブルクリック (= 0dB リセット) を解釈する。右クリックは扱わず、フルスクリーンの通常
/// 右クリック挙動に譲る (実機 FB 2026-07-02)。フェーダーマッピングは
/// `crate::settings::video_volume_*_fader_pos` (= -80..+18dB) を使う。
///
/// 返り値 `Some((volume, persist))` = 呼び出し側が発行すべき音量変更 (`persist` は
/// `settings` へ保存すべきかどうか = ドラッグ確定 / クリック / ダブルクリックで true、
/// ドラッグ中は false)。動画は `NativeOverlayCommand::SetVolume` へ、音楽は
/// `settings.video_volume` + `player.set_volume` へ翻訳する。
///
/// `last_volume_target` はドラッグ確定 (`drag_stopped`) 時に最後のドラッグ値を
/// 永続化するための frame 跨ぎ state。呼び出し側 (App / overlay) が所有する。
/// `tooltip` が `Some` ならダーク配色のホバーチップを付ける (`None` = 付けない)。
pub(crate) fn draw_overlay_volume_slider(
    ui: &egui::Ui,
    painter: &egui::Painter,
    vol_rect: egui::Rect,
    volume: f64,
    id: egui::Id,
    tooltip: Option<String>,
    last_volume_target: &mut Option<f64>,
) -> Option<(f64, bool)> {
    painter.rect_filled(vol_rect, 2.0, egui::Color32::from_gray(74));
    let volume = finite_video_volume(volume);
    let volume_pos = crate::settings::video_volume_linear_to_fader_pos(volume) as f32;
    let zero_frac = crate::settings::video_volume_db_to_fader_pos(0.0) as f32;
    let normal_fill_frac = volume_pos.min(zero_frac);
    if normal_fill_frac > 0.0 {
        let normal_fill = egui::Rect::from_min_max(
            vol_rect.min,
            egui::pos2(
                vol_rect.min.x + vol_rect.width() * normal_fill_frac,
                vol_rect.max.y,
            ),
        );
        painter.rect_filled(normal_fill, 2.0, egui::Color32::from_rgb(220, 220, 220));
    }
    if volume_pos > zero_frac {
        let boost_fill = egui::Rect::from_min_max(
            egui::pos2(
                vol_rect.min.x + vol_rect.width() * zero_frac,
                vol_rect.min.y,
            ),
            egui::pos2(
                vol_rect.min.x + vol_rect.width() * volume_pos,
                vol_rect.max.y,
            ),
        );
        painter.rect_filled(boost_fill, 2.0, egui::Color32::from_rgb(255, 198, 62));
    }
    for &db in &crate::settings::VIDEO_VOLUME_FADER_DB_MARKS {
        let frac = crate::settings::video_volume_db_to_fader_pos(db) as f32;
        let x = vol_rect.min.x + vol_rect.width() * frac;
        let tick_h = if db == 0.0 {
            8.0
        } else if db > 0.0 {
            6.0
        } else {
            4.0
        };
        let color = if db == 0.0 {
            egui::Color32::from_gray(170)
        } else if db > 0.0 {
            egui::Color32::from_rgb(220, 170, 70)
        } else {
            egui::Color32::from_gray(118)
        };
        painter.line_segment(
            [
                egui::pos2(x, vol_rect.center().y - tick_h * 0.5),
                egui::pos2(x, vol_rect.center().y + tick_h * 0.5),
            ],
            egui::Stroke::new(1.0, color),
        );
    }
    let vol_resp = ui.interact(
        vol_rect.expand2(egui::vec2(0.0, 10.0)),
        id,
        egui::Sense::click_and_drag(),
    );
    if vol_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let vol_resp = match tooltip {
        Some(text) => vol_resp.hover_tip_dark(text),
        None => vol_resp,
    };
    let mut out = None;
    // リセットはダブルクリックのみ。右クリック (secondary) はフルスクリーンの通常
    // 右クリック挙動 (リング/ジェスチャ/閉じる) に譲り、ここでは扱わない。以前は
    // secondary_clicked でも 0dB リセットしていたが、同じ右クリックが背後のフルスクリーン
    // ハンドラにも届いて「リセット後に再生終了」する二重動作になっていた (実機 FB 2026-07-02)。
    if vol_resp.double_clicked() {
        *last_volume_target = Some(1.0);
        out = Some((1.0, true));
    } else if (vol_resp.clicked() || vol_resp.dragged())
        && let Some(pos) = vol_resp.interact_pointer_pos()
    {
        let value = crate::settings::video_volume_fader_pos_to_linear(
            ((pos.x - vol_rect.min.x) / vol_rect.width()).clamp(0.0, 1.0) as f64,
        );
        *last_volume_target = Some(value);
        out = Some((value, vol_resp.clicked() && !vol_resp.dragged()));
    }
    if vol_resp.drag_stopped() {
        let value = last_volume_target.take().unwrap_or(volume);
        out = Some((value, true));
    }
    out
}

struct ChildPopupLayout {
    pos: egui::Pos2,
    inner_size: egui::Vec2,
    content_w: f32,
}

/// Measure at the full content width first; reserve a scrollbar only if the
/// initial height does not fit and measure again at the reduced width.
#[allow(clippy::too_many_arguments)]
fn child_popup_layout(
    anchor_x: f32,
    container_left: f32,
    container_width: f32,
    preferred_width: f32,
    hud_top: f32,
    popup_top: f32,
    screen_top: f32,
    margin: egui::Vec2,
    scroll: &egui::style::ScrollStyle,
    height_for: impl Fn(f32) -> f32,
) -> ChildPopupLayout {
    let popup_w = preferred_width.min((container_width - 16.0).max(0.0));
    let inner_w = (popup_w - margin.x).max(0.0);
    let mut natural_h = height_for(inner_w) + margin.y;
    let above = popup_top - 6.0 - natural_h >= screen_top + 8.0;
    let max_h = if above {
        (popup_top - screen_top - 8.0).max(0.0)
    } else {
        (hud_top - screen_top - 14.0).max(0.0)
    };
    let needs_scroll = natural_h > max_h;
    let content_w = if needs_scroll {
        (inner_w - scroll.bar_width - scroll.bar_inner_margin - scroll.bar_outer_margin).max(0.0)
    } else {
        inner_w
    };
    if needs_scroll {
        natural_h = height_for(content_w) + margin.y;
    }
    let popup_h = natural_h.min(max_h);
    let popup_min_x = container_left + 8.0;
    let popup_max_x = (container_left + container_width - popup_w - 8.0).max(popup_min_x);
    let popup_x = (anchor_x - popup_w * 0.5).clamp(popup_min_x, popup_max_x);
    let popup_y = if above {
        popup_top - popup_h - 6.0
    } else {
        screen_top + 8.0
    };
    ChildPopupLayout {
        pos: egui::pos2(popup_x, popup_y),
        inner_size: egui::vec2(inner_w, (popup_h - margin.y).max(0.0)),
        content_w,
    }
}

/// Shared child popup frame. The height callback excludes frame margins;
/// the drawing callback receives the final content width.
#[allow(clippy::too_many_arguments)]
fn draw_child_popup(
    ctx: &egui::Context,
    popup_area_id: egui::Id,
    anchor_x: f32,
    container_left: f32,
    container_width: f32,
    preferred_width: f32,
    hud_top: f32,
    popup_top: f32,
    gap: egui::Vec2,
    height_for: impl Fn(f32) -> f32,
    draw_contents: impl FnOnce(&mut egui::Ui, f32),
) -> (egui::Rect, egui::scroll_area::ScrollAreaOutput<()>) {
    let frame = egui::Frame::new()
        .fill(egui::Color32::from_rgba_unmultiplied(0, 0, 0, 225))
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(110)))
        .corner_radius(egui::CornerRadius::same(4))
        .inner_margin(egui::Margin::same(6));
    let margin = frame.total_margin().sum();
    let scroll = native_metadata_panel_scroll_style();
    let layout = child_popup_layout(
        anchor_x,
        container_left,
        container_width,
        preferred_width,
        hud_top,
        popup_top,
        ctx.content_rect().top(),
        margin,
        &scroll,
        height_for,
    );
    let popup = egui::Area::new(popup_area_id)
        .order(egui::Order::Foreground)
        .fixed_pos(layout.pos)
        .show(ctx, |ui| {
            // popup は `ctx` 直下の独立 Area なので、コンテキストの既定 visuals を継承する。
            // 音楽ビューのフルスクリーンコンテキストは os_theme で light になり得るため、
            // 選択ボタンの `interact_selectable` 色が崩れる (実機 FB 2026-07-02)。dark 固定に
            // することで動画 (既定 dark) と音楽で見た目を揃える。
            crate::os_theme::apply_dark_ui(ui);
            ui.spacing_mut().item_spacing = gap;
            ui.style_mut().spacing.scroll = scroll;
            frame
                .show(ui, |ui| {
                    ui.allocate_ui_with_layout(
                        layout.inner_size,
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt(popup_area_id.with("choices_scroll"))
                                .max_height(layout.inner_size.y)
                                .min_scrolled_height(0.0)
                                .min_scrolled_width(0.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| draw_contents(ui, layout.content_w))
                        },
                    )
                    .inner
                })
                .inner
        });
    (popup.response.rect, popup.inner)
}

enum QuantizedSliderInput {
    Step(usize),
    Reset,
}

const QUANTIZED_SLIDER_FILL_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 194, 62);
const NORM_POPUP_ACCENT: egui::Color32 = egui::Color32::from_rgb(255, 198, 62);
const NORM_POPUP_KNOB_RADIUS: f32 = 6.5;

struct QuantizedSliderAppearance {
    fill_color: egui::Color32,
    knob_color: egui::Color32,
    enabled: bool,
    knob_radius: f32,
    track_half_height: f32,
}

/// Draw the position under the pointer while it owns the slider. Send the
/// first step of each press, and deduplicate subsequent steps within that
/// press. The receiver must ignore a step equal to its actual current value.
/// Return the command and the pointer's displayed step independently.
fn draw_quantized_slider(
    ui: &egui::Ui,
    rect: egui::Rect,
    id: egui::Id,
    steps: usize,
    position: f32,
    reset_position: f32,
    appearance: QuantizedSliderAppearance,
) -> (Option<QuantizedSliderInput>, Option<usize>) {
    let QuantizedSliderAppearance {
        fill_color,
        knob_color,
        enabled,
        knob_radius,
        track_half_height,
    } = appearance;
    debug_assert!(steps >= 2);
    if !enabled {
        crate::video::playback_controls::finish_moved_control(ui.ctx(), id);
    }
    let was_drawn = ui.ctx().read_response(id).is_some();
    let response = ui.interact(
        rect,
        id,
        if enabled {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        },
    );
    if enabled && (response.hovered() || response.dragged()) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    let radius = knob_radius.min(rect.width() * 0.5);
    let track = egui::Rect::from_min_max(
        egui::pos2(rect.left() + radius, rect.center().y - track_half_height),
        egui::pos2(rect.right() - radius, rect.center().y + track_half_height),
    );
    let (primary_down, primary_pressed) = ui
        .ctx()
        .input(|i| (i.pointer.primary_down(), i.pointer.primary_pressed()));
    let held = (response.is_pointer_button_down_on() && primary_down)
        || response.dragged_by(egui::PointerButton::Primary);
    // A fresh press or a missing popup invalidates the previous command.
    let last_sent_step = ui.ctx().data_mut(|data| {
        if primary_pressed || !was_drawn {
            data.remove::<usize>(id);
        }
        data.get_temp::<usize>(id)
    });
    let mut shown_step = None;
    let (position, input) = if !enabled {
        (position, None)
    } else if response.double_clicked() || response.triple_clicked() {
        (reset_position, Some(QuantizedSliderInput::Reset))
    } else if (held || response.drag_stopped_by(egui::PointerButton::Primary) || response.clicked())
        && track.width() > 0.0
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let fraction = ((pointer.x - track.left()) / track.width()).clamp(0.0, 1.0);
        let index = (fraction * (steps - 1) as f32).round() as usize;
        shown_step = Some(index);
        let changed = last_sent_step != Some(index);
        (
            index as f32 / (steps - 1) as f32,
            changed.then_some(QuantizedSliderInput::Step(index)),
        )
    } else {
        (position, None)
    };
    if held && shown_step.is_some() {
        if let Some(QuantizedSliderInput::Step(index)) = &input {
            ui.ctx().data_mut(|data| data.insert_temp(id, *index));
        }
    } else {
        ui.ctx().data_mut(|data| data.remove::<usize>(id));
    }
    let x = track.left() + track.width() * position;
    let painter = ui.painter();
    painter.rect_filled(track, 2.0, egui::Color32::from_gray(74));
    painter.rect_filled(
        egui::Rect::from_min_max(track.min, egui::pos2(x, track.bottom())),
        2.0,
        fill_color,
    );
    painter.circle_filled(
        egui::pos2(x, track.center().y),
        radius,
        if enabled {
            knob_color
        } else {
            egui::Color32::from_gray(120)
        },
    );
    (input, shown_step)
}

const SPEED_FINE_VALUE_FONT_SIZE: f32 = 19.0;
const SPEED_FINE_VALUE_HEIGHT: f32 = 32.0;
const SPEED_FINE_CONTROL_HEIGHT: f32 = 28.0;
const SPEED_FINE_HINT_HEIGHT: f32 = 14.0;
const SPEED_FINE_HINT: &str = "0.05 刻み。音の高さは変わりません";

struct NormPopupLine {
    text: String,
    amount: String,
    effective: bool,
    measure: bool,
}

fn norm_popup_line(state: NormPopupState, video: bool) -> NormPopupLine {
    use crate::video::normalize_boost::{available_boost_db, boost_db, boost_share, rounded_range};
    let kind = if video { "動画" } else { "曲" };
    let mut amount = String::new();
    let mut effective = false;
    let mut measure = false;
    let text = match state.track {
        NormTrackState::Off => "オフのため変わりません".to_owned(),
        NormTrackState::Measuring => "強弱の幅を測定中 (再生は続きます)".to_owned(),
        NormTrackState::Unmeasured => {
            measure = true;
            "未測定".to_owned()
        }
        NormTrackState::Short => format!("短い{kind}のため対象外"),
        NormTrackState::Failed => "強弱の幅を測れませんでした".to_owned(),
        NormTrackState::Missing => "強弱の幅 未測定".to_owned(),
        NormTrackState::Range(raw) => {
            let width = rounded_range(raw);
            let available = available_boost_db(raw);
            let description = if width <= 5.0 {
                "狭い"
            } else if width < 10.0 {
                "ふつう"
            } else {
                "広い"
            };
            let extra = boost_db(available, boost_share(state.level));
            effective = state.enabled && extra > 0.0;
            let suffix = if available == 0.0 {
                "対象外"
            } else if state.level == 0 {
                "+0 dB"
            } else {
                amount = format!("+{extra:.1} dB");
                ""
            };
            format!("強弱の幅 {width:.1} LU（{description}）→ {suffix}")
        }
    };
    NormPopupLine {
        text: format!("この{kind}: {text}"),
        amount,
        effective,
        measure,
    }
}

/// Draw the same normalization controls above either HUD, using a fixed row
/// geometry and the child frame's scrolling/clamping rules.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_norm_popup(
    ctx: &egui::Context,
    id: egui::Id,
    anchor_x: f32,
    container_left: f32,
    container_width: f32,
    hud_top: f32,
    popup_top: f32,
    state: NormPopupState,
    video: bool,
    rect_out: &mut Option<egui::Rect>,
) -> Option<NormPopupAction> {
    let mut action = None;
    let (rect, _) = draw_child_popup(
        ctx,
        id,
        anchor_x,
        container_left,
        container_width,
        328.0,
        hud_top,
        popup_top,
        egui::Vec2::ZERO,
        |_| 98.0,
        |ui, width| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 98.0), egui::Sense::hover());
            let padding = 5.0_f32.min(width * 0.1);
            let x = rect.left() + padding;
            let right = (rect.right() - padding).max(x);
            let inner_width = right - x;
            let y = rect.top();
            let painter = ui.painter();
            let ink = egui::Color32::from_gray(238);
            let weak = egui::Color32::from_gray(205);
            let off = egui::Color32::from_gray(110);
            let label_color = if state.enabled { ink } else { off };
            let body_color = if state.enabled { weak } else { off };
            let font = |size| crate::ui_fonts::hud_text_font(size);
            // The HUD font has more space below its glyphs than above. One
            // reference glyph keeps every text of a row on the same line.
            let glyph_center_y = |size| {
                painter
                    .layout_no_wrap("静".to_owned(), font(size), ink)
                    .mesh_bounds
                    .center()
                    .y
            };
            let fitted_text =
                |pos: egui::Pos2, align: egui::Align, text: &str, size, color, max_width: f32| {
                    if max_width > 0.0 {
                        let natural = painter
                            .layout_no_wrap(text.to_owned(), font(size), color)
                            .size()
                            .x;
                        let fitted = size * (max_width / natural.max(1.0)).min(1.0);
                        let galley = painter.layout_no_wrap(text.to_owned(), font(fitted), color);
                        let left = pos.x - galley.size().x * align.to_factor();
                        painter.galley(
                            egui::pos2(left, pos.y - glyph_center_y(fitted)),
                            galley,
                            color,
                        );
                    }
                };
            let check_size = 14.0_f32.min(inner_width * 0.2);
            let checkbox = egui::Rect::from_min_size(
                egui::pos2(x, y + 11.0 - check_size * 0.5),
                egui::Vec2::splat(check_size),
            );
            let check_row = egui::Rect::from_min_max(checkbox.min, egui::pos2(right, y + 22.0));
            let check = ui.interact(check_row, id.with("enable"), egui::Sense::CLICK);
            painter.rect_filled(
                checkbox,
                3.0,
                if state.enabled {
                    egui::Color32::from_rgb(0, 92, 128)
                } else {
                    egui::Color32::from_gray(60)
                },
            );
            painter.rect_stroke(
                checkbox,
                3.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(140)),
                egui::StrokeKind::Inside,
            );
            if state.enabled {
                let scale = check_size / 14.0;
                painter.line(
                    vec![
                        checkbox.min + egui::vec2(3.0, 7.0) * scale,
                        checkbox.min + egui::vec2(6.0, 10.0) * scale,
                        checkbox.min + egui::vec2(11.0, 3.0) * scale,
                    ],
                    egui::Stroke::new(2.0 * scale, ink),
                );
            }
            let check_label_x = checkbox.right() + 7.0_f32.min(inner_width * 0.1);
            fitted_text(
                egui::pos2(check_label_x, y + 11.0),
                egui::Align::Min,
                "音量ノーマライズ",
                12.5,
                ink,
                right - check_label_x,
            );
            if check.clicked() {
                action = Some(if state.enabled {
                    NormPopupAction::Disable
                } else {
                    NormPopupAction::Enable
                });
            }
            painter.hline(
                x..=right,
                y + 27.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(62)),
            );
            let left_slot = 27.5_f32.min(inner_width * 0.25);
            let right_slot = 31.5_f32.min(inner_width * 0.25);
            let slider = egui::Rect::from_min_max(
                egui::pos2(x + left_slot, y + 50.0),
                egui::pos2(right - right_slot, y + 78.0),
            );
            let line = norm_popup_line(
                NormPopupState {
                    level: 100,
                    ..state
                },
                video,
            );
            let fill = if line.effective {
                NORM_POPUP_ACCENT
            } else {
                egui::Color32::from_gray(if state.enabled { 140 } else { 74 })
            };
            let (input, shown) = draw_quantized_slider(
                ui,
                slider,
                id.with("level"),
                21,
                state.level.min(100) as f32 / 100.0,
                0.0,
                QuantizedSliderAppearance {
                    fill_color: fill,
                    knob_color: ink,
                    enabled: state.enabled,
                    knob_radius: NORM_POPUP_KNOB_RADIUS,
                    track_half_height: 2.5,
                },
            );
            let level = match input {
                Some(QuantizedSliderInput::Reset) => {
                    action = Some(NormPopupAction::SetLevel(0));
                    0
                }
                Some(QuantizedSliderInput::Step(step)) => {
                    let value = step as u32 * 5;
                    action = Some(NormPopupAction::SetLevel(value));
                    value
                }
                None => shown.map_or(state.level.min(100), |step| step as u32 * 5),
            };
            let percent_slot = 40.0_f32.min(inner_width * 0.3);
            let end_color = if state.enabled {
                egui::Color32::from_gray(165)
            } else {
                off
            };
            fitted_text(
                egui::pos2(x, y + 41.0),
                egui::Align::Min,
                "静かな所を持ち上げる",
                12.5,
                label_color,
                inner_width - percent_slot,
            );
            fitted_text(
                egui::pos2(right, y + 41.0),
                egui::Align::Max,
                &format!("{level}%"),
                12.5,
                label_color,
                percent_slot,
            );
            fitted_text(
                egui::pos2(x, y + 64.0),
                egui::Align::Min,
                "なし",
                11.0,
                end_color,
                left_slot,
            );
            fitted_text(
                egui::pos2(right, y + 64.0),
                egui::Align::Max,
                "最大",
                11.0,
                end_color,
                right_slot,
            );
            let radius = NORM_POPUP_KNOB_RADIUS.min(slider.width() * 0.5);
            for i in 0..5 {
                let tx = egui::lerp(
                    (slider.left() + radius)..=(slider.right() - radius),
                    i as f32 / 4.0,
                );
                painter.vline(
                    tx,
                    (y + 69.0)..=(y + 72.0),
                    egui::Stroke::new(1.0, egui::Color32::from_gray(110)),
                );
            }
            let line = norm_popup_line(NormPopupState { level, ..state }, video);
            let button_width = 66.0_f32.min(inner_width * 0.4);
            let line_right = if line.measure {
                right - button_width - 4.0_f32.min(inner_width * 0.05)
            } else {
                right
            };
            let row =
                egui::Rect::from_min_max(egui::pos2(x, y + 79.0), egui::pos2(line_right, y + 98.0));
            let mut job = egui::text::LayoutJob::default();
            let color = if line.effective {
                NORM_POPUP_ACCENT
            } else {
                body_color
            };
            let full = format!("{}{}", line.text, line.amount);
            let natural_width = painter
                .layout_no_wrap(full, font(11.5), body_color)
                .size()
                .x;
            let size = 11.5 * (row.width() / natural_width.max(1.0)).min(1.0).max(0.01);
            job.append(
                &line.text,
                0.0,
                egui::TextFormat {
                    font_id: font(size),
                    color: body_color,
                    ..Default::default()
                },
            );
            job.append(
                &line.amount,
                0.0,
                egui::TextFormat {
                    font_id: font(size),
                    color,
                    ..Default::default()
                },
            );
            let galley = painter.layout_job(job);
            painter.galley(
                egui::pos2(x, row.center().y - glyph_center_y(size)),
                galley,
                body_color,
            );
            ui.interact(row, id.with("range"), egui::Sense::hover())
                .hover_tip_dark(if video {
                    "動画の静かな所と大きい所の、音量の差です。LU は dB と同じ大きさの単位です。"
                } else {
                    "曲の静かな所と大きい所の、音量の差です。LU は dB と同じ大きさの単位です。"
                });
            if line.measure {
                let button = egui::Rect::from_min_max(
                    egui::pos2(right - button_width, y + 78.0),
                    egui::pos2(right, y + 98.0),
                );
                let response = ui.interact(button, id.with("measure"), egui::Sense::CLICK);
                let visuals = ui.style().interact(&response);
                painter.rect_filled(button, 3.0, visuals.weak_bg_fill);
                painter.rect_stroke(
                    button,
                    3.0,
                    egui::Stroke::new(
                        1.0,
                        egui::Color32::from_gray(if response.hovered() { 170 } else { 110 }),
                    ),
                    egui::StrokeKind::Inside,
                );
                fitted_text(
                    button.center(),
                    egui::Align::Center,
                    "測定する",
                    11.5,
                    ink,
                    button_width,
                );
                if response.clicked() {
                    action = Some(NormPopupAction::Measure);
                }
            }
        },
    );
    *rect_out = Some(rect);
    action
}

pub(crate) fn part_button_color(
    state: crate::video::normalize_types::PartPopupState,
    scanning: bool,
) -> egui::Color32 {
    if scanning {
        egui::Color32::from_gray(120)
    } else if state.enabled {
        NORM_POPUP_ACCENT
    } else {
        egui::Color32::from_gray(180)
    }
}

fn part_mode_control_ids(
    id: egui::Id,
    mode: crate::stem::StemMode,
) -> impl Iterator<Item = egui::Id> {
    (0..mode.part_names().len())
        .flat_map(move |part| {
            [
                id.with(("level", mode.index(), part)),
                id.with(("ms", mode.index(), part, 0usize)),
                id.with(("ms", mode.index(), part, 1usize)),
            ]
        })
        .chain([part_bottom_action_id(id, Some(mode))])
}

pub(crate) fn part_popup_control_ids(id: egui::Id) -> impl Iterator<Item = egui::Id> {
    [crate::stem::StemMode::Vocals, crate::stem::StemMode::Four]
        .into_iter()
        .flat_map(move |mode| part_mode_control_ids(id, mode))
        .chain([part_bottom_action_id(id, None)])
}

pub(crate) fn finish_part_popup_controls(ctx: &egui::Context, id: egui::Id) {
    if let Some(owner) =
        crate::video::playback_controls::record_pressed_control(ctx, part_popup_control_ids(id))
    {
        crate::video::playback_controls::queue_control_finish(ctx, owner);
    }
    for control in part_popup_control_ids(id) {
        crate::video::playback_controls::finish_moved_control(ctx, control);
    }
}

fn part_bottom_action_id(id: egui::Id, reset: Option<crate::stem::StemMode>) -> egui::Id {
    match reset {
        Some(mode) => id.with(("reset_levels", mode.index())),
        None => id.with("prepare_stems"),
    }
}

fn finish_part_bottom_actions_except(ctx: &egui::Context, id: egui::Id, active: Option<egui::Id>) {
    // A held click must end when its action disappears, even if that same
    // action is displayed again before the physical release.
    let retired = [
        Some(crate::stem::StemMode::Vocals),
        Some(crate::stem::StemMode::Four),
        None,
    ]
    .into_iter()
    .map(|reset| part_bottom_action_id(id, reset))
    .filter(|control| Some(*control) != active);
    if let Some(owner) = crate::video::playback_controls::record_pressed_control(ctx, retired) {
        crate::video::playback_controls::queue_control_finish(ctx, owner);
    }
}

fn part_popup_line(
    state: crate::video::normalize_types::PartPopupState,
    video: bool,
) -> (
    String,
    Option<(
        &'static str,
        crate::video::normalize_types::PartPopupAction,
        bool,
    )>,
) {
    use crate::video::normalize_types::{PartPopupAction as Action, PartTrackState as Track};
    let noun = if video { "動画" } else { "曲" };
    let reset = Some(("100% に戻す", Action::Reset(state.mode), true));
    let prepare = Some(("準備する", Action::Prepare, state.can_prepare));
    match state.track {
        Track::Off => ("オフ: もとの音のまま".into(), None),
        Track::Checking => (format!("この{noun}: 確認中"), reset),
        Track::Ready => (format!("この{noun}: 準備済み"), reset),
        Track::Unprepared => (
            format!("この{noun}: 未準備 (再生すると準備します)"),
            prepare,
        ),
        Track::Cancelled => ("準備を中止: もとの音のまま".into(), prepare),
        Track::Yielded => ("別の窓で準備: もとの音のまま".into(), prepare),
        Track::Failed => ("準備できませんでした: もとの音のまま".into(), prepare),
        Track::LongerThanTenMinutes => (format!("10 分より長い{noun}: もとの音のまま"), prepare),
        Track::LongerThanTwoHours => (format!("2 時間より長い{noun}: もとの音のまま"), None),
        Track::MissingAudio => (format!("この{noun}: 音声がありません"), None),
        Track::Unavailable => ("使えない: もとの音のまま".into(), None),
    }
}

fn part_mode_tooltip(
    state: crate::video::normalize_types::PartPopupState,
    mode: crate::stem::StemMode,
) -> String {
    use crate::stem_addon::PartAvailability as A;
    match state.availability_for(mode) {
        A::Checking => "追加モデル・GPU を確認中です".into(),
        A::Busy => "追加モデルを取得・削除中です".into(),
        A::Gpu(gpu) => gpu.reason().unwrap_or_default(),
        A::Missing => "クリックすると追加モデルの取得を確認します".into(),
        A::Available if state.mode == mode => format!("{}を選択中", mode.label()),
        A::Available => format!("{}に切り替えます", mode.label()),
    }
}

fn part_unavailable_heading(
    state: crate::video::normalize_types::PartPopupState,
    video: bool,
) -> String {
    use crate::stem_addon::PartAvailability as A;
    let both_missing = state.offered_modes.len() > 1
        && state
            .offered_modes
            .iter()
            .all(|&mode| state.availability_for(mode) == A::Missing);
    if both_missing {
        return "使うには、どちらかの追加モデルが必要です".into();
    }
    let message = match state.availability {
        A::Checking if state.enabled => {
            format!("この{}: 確認中", if video { "動画" } else { "曲" })
        }
        A::Checking => "追加モデル・GPU を確認中です".into(),
        A::Busy => "追加モデルを取得・削除中です".into(),
        A::Missing if state.offered_modes.len() == 1 => "使うには、追加モデルが必要です".into(),
        A::Missing => "追加モデルが必要です".into(),
        A::Gpu(crate::stem_addon::StemGpuAvailability::Insufficient(bytes)) => format!(
            "GPU メモリ ({:.1} GB) が足りません",
            bytes as f64 / (1u64 << 30) as f64
        ),
        A::Gpu(gpu) => gpu.reason().unwrap_or_default(),
        A::Available => unreachable!(),
    };
    if state.offered_modes.len() > 1 {
        format!("{}: {message}", state.mode.label())
    } else {
        message
    }
}

fn part_mode_detail(
    state: crate::video::normalize_types::PartPopupState,
    mode: crate::stem::StemMode,
) -> String {
    use crate::stem_addon::{PartAvailability as Availability, StemModelKind};
    let kind = StemModelKind::from_mode(mode);
    let availability = state.availability_for(mode);
    let other_mode = mode != state.mode;
    match availability {
        Availability::Gpu(gpu) if other_mode => gpu.reason().unwrap_or_default(),
        Availability::Checking if other_mode => "確認中です".into(),
        Availability::Busy if other_mode => "取得・削除中です".into(),
        Availability::Available => "導入済みです".into(),
        _ => format!(
            "約 {} MB・GPU メモリ {} GB 以上の製品",
            kind.model_bytes().div_ceil(1_000_000),
            kind.product_gb()
        ),
    }
}

pub(crate) fn draw_part_popup(
    ctx: &egui::Context,
    id: egui::Id,
    anchor_x: f32,
    container_left: f32,
    container_width: f32,
    hud_top: f32,
    popup_top: f32,
    state: crate::video::normalize_types::PartPopupState,
    video: bool,
    music_visuals: bool,
    rect_out: &mut Option<egui::Rect>,
) -> Option<crate::video::normalize_types::PartPopupAction> {
    use crate::stem_addon::PartAvailability as Availability;
    use crate::video::normalize_types::PartPopupAction as Action;
    let mut action = None;
    let available = state.available();
    let parts = state.mode.part_names();
    use crate::video::stem_source::StemPartState;
    let music_hint = music_visuals && state.enabled;
    let hint_height = if music_hint { 18.0 } else { 0.0 };
    let content_height = if available {
        58.0 + 27.0 * parts.len() as f32
    } else {
        58.0 + 42.0 * state.offered_modes.len() as f32
    };
    let height = content_height + hint_height;
    if !available || !state.enabled {
        finish_part_popup_controls(ctx, id);
    } else {
        let retired = [crate::stem::StemMode::Vocals, crate::stem::StemMode::Four]
            .into_iter()
            .filter(|&mode| mode != state.mode)
            .flat_map(|mode| part_mode_control_ids(id, mode));
        if let Some(owner) = crate::video::playback_controls::record_pressed_control(ctx, retired) {
            crate::video::playback_controls::queue_control_finish(ctx, owner);
        }
    }
    let (rect, _) = draw_child_popup(
        ctx,
        id,
        anchor_x,
        container_left,
        container_width,
        328.0,
        hud_top,
        popup_top,
        egui::Vec2::ZERO,
        |_| height,
        |ui, width| {
            let (body, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
            let pad = 5.0_f32.min(width * 0.1);
            let left = body.left() + pad;
            let right = body.right() - pad;
            let w = (right - left).max(0.0);
            let y = body.top();
            let ink = egui::Color32::from_gray(238);
            let gray = egui::Color32::from_gray(130);
            let painter = ui.painter();
            let text = |pos: egui::Pos2,
                        align: egui::Align,
                        value: &str,
                        size: f32,
                        color,
                        max_width: f32| {
                let font = crate::ui_fonts::hud_text_font(size);
                let ideal = painter
                    .layout_no_wrap(value.to_owned(), font, color)
                    .size()
                    .x;
                if max_width > 0.0 {
                    let fitted = size * (max_width / ideal.max(1.0)).min(1.0);
                    let font = crate::ui_fonts::hud_text_font(fitted);
                    let offset = painter
                        .layout_no_wrap("静".into(), font.clone(), color)
                        .mesh_bounds
                        .center()
                        .y;
                    let galley = painter.layout_no_wrap(value.to_owned(), font, color);
                    painter.galley(
                        egui::pos2(pos.x - galley.size().x * align.to_factor(), pos.y - offset),
                        galley,
                        color,
                    );
                }
            };
            let mode_width = if state.offered_modes.len() > 1 {
                52.0_f32.min(w * 0.22)
            } else {
                0.0
            };
            let mode_left = right - mode_width * state.offered_modes.len() as f32;
            let check_size = 14.0_f32.min(w * 0.2);
            let check_rect = egui::Rect::from_min_size(
                egui::pos2(left, y + 11.0 - check_size / 2.0),
                egui::Vec2::splat(check_size),
            );
            let check_enabled = state.enabled || available;
            let check = ui.interact(
                egui::Rect::from_min_max(egui::pos2(left, y), egui::pos2(mode_left, y + 22.0)),
                id.with("enable"),
                if check_enabled {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                },
            );
            painter.rect_filled(
                check_rect,
                3.0,
                if state.enabled {
                    egui::Color32::from_rgb(0, 92, 128)
                } else {
                    egui::Color32::from_gray(60)
                },
            );
            painter.rect_stroke(
                check_rect,
                3.0,
                egui::Stroke::new(1.0, gray),
                egui::StrokeKind::Inside,
            );
            if state.enabled {
                let scale = check_size / 14.0;
                painter.line(
                    vec![
                        check_rect.min + egui::vec2(3.0, 7.0) * scale,
                        check_rect.min + egui::vec2(6.0, 10.0) * scale,
                        check_rect.min + egui::vec2(11.0, 3.0) * scale,
                    ],
                    egui::Stroke::new(2.0 * scale, ink),
                );
            }
            let label_x = check_rect.right() + 7.0_f32.min(w * 0.1);
            text(
                egui::pos2(label_x, y + 11.0),
                egui::Align::Min,
                "パート別の音量",
                12.5,
                if check_enabled { ink } else { gray },
                mode_left - label_x,
            );
            if check.clicked() {
                action = Some(if state.enabled {
                    Action::Disable
                } else {
                    Action::Enable
                });
            }
            if mode_width > 0.0 {
                for (i, &mode) in state.offered_modes.iter().enumerate() {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(mode_left + i as f32 * mode_width, y + 1.0),
                        egui::vec2(mode_width, 20.0),
                    );
                    let enabled = matches!(
                        state.availability_for(mode),
                        Availability::Available | Availability::Missing
                    );
                    let response = ui.interact(
                        r,
                        id.with(("mode", mode.index())),
                        if enabled {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    painter.rect_filled(
                        r,
                        3.0,
                        if state.mode == mode {
                            egui::Color32::from_rgb(59, 99, 157)
                        } else {
                            egui::Color32::from_gray(55)
                        },
                    );
                    painter.rect_stroke(
                        r,
                        3.0,
                        egui::Stroke::new(1.0, gray),
                        egui::StrokeKind::Inside,
                    );
                    text(
                        r.center(),
                        egui::Align::Center,
                        mode.label(),
                        11.0,
                        if enabled { ink } else { gray },
                        mode_width,
                    );
                    if response.hovered() {
                        response
                            .clone()
                            .hover_tip_dark(part_mode_tooltip(state, mode));
                    }
                    if response.clicked()
                        && (state.mode != mode
                            || state.availability_for(mode) == Availability::Missing)
                    {
                        action = Some(Action::SelectMode(mode));
                    }
                }
            }
            painter.hline(
                left..=right,
                y + 27.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(62)),
            );
            if !available {
                let message = part_unavailable_heading(state, video);
                let color = match state.availability {
                    Availability::Gpu(_) => NORM_POPUP_ACCENT,
                    Availability::Missing => egui::Color32::from_gray(205),
                    _ => gray,
                };
                text(
                    egui::pos2(left, y + 43.0),
                    egui::Align::Min,
                    &message,
                    12.5,
                    color,
                    w,
                );
                for (i, &mode) in state.offered_modes.iter().enumerate() {
                    let availability = state.availability_for(mode);
                    let top = y + 56.0 + i as f32 * 42.0;
                    let button_w = 52.0_f32.min(w * 0.3);
                    let label_w = (w - button_w - 4.0).max(0.0);
                    let label = format!("{}   {}", mode.label(), mode.part_names().join(" / "));
                    text(
                        egui::pos2(left, top + 9.0),
                        egui::Align::Min,
                        &label,
                        11.5,
                        if matches!(availability, Availability::Gpu(_)) {
                            gray
                        } else {
                            ink
                        },
                        label_w,
                    );
                    // The heading already tells the state of the selected mode.
                    let other_mode = mode != state.mode;
                    let detail = part_mode_detail(state, mode);
                    text(
                        egui::pos2(left, top + 28.0),
                        egui::Align::Min,
                        &detail,
                        11.0,
                        if other_mode && matches!(availability, Availability::Gpu(_)) {
                            NORM_POPUP_ACCENT
                        } else {
                            gray
                        },
                        label_w,
                    );
                    let r = egui::Rect::from_min_size(
                        egui::pos2(right - button_w, top + 5.0),
                        egui::vec2(button_w, 21.0),
                    );
                    let enabled = availability == Availability::Missing;
                    let response = ui.interact(
                        r,
                        id.with(("download", mode.index())),
                        if enabled {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    painter.rect_filled(
                        r,
                        3.0,
                        egui::Color32::from_gray(if enabled && response.hovered() {
                            80
                        } else {
                            50
                        }),
                    );
                    painter.rect_stroke(
                        r,
                        3.0,
                        egui::Stroke::new(1.0, gray),
                        egui::StrokeKind::Inside,
                    );
                    text(
                        r.center(),
                        egui::Align::Center,
                        "取得…",
                        11.5,
                        if enabled { ink } else { gray },
                        button_w,
                    );
                    if response.clicked() {
                        action = Some(Action::Download(mode));
                    }
                }
                if music_hint {
                    text(
                        egui::pos2(left, y + height - 9.0),
                        egui::Align::Min,
                        "鍵盤と波形の表示は、もとの曲のままです",
                        10.5,
                        gray,
                        w,
                    );
                }
                return;
            }
            for (part, name) in parts.iter().enumerate() {
                let center = y + 42.0 + part as f32 * 27.0;
                let name_w = 52.0_f32.min(w * 0.24);
                let percent_w = 46.0_f32.min(w * 0.24);
                let ms_w = 25.0_f32.min(w * 0.14);
                let ms_gap = 4.0_f32.min(w * 0.02);
                let amount_right = right - 2.0 * (ms_w + ms_gap);
                let slider = egui::Rect::from_min_max(
                    egui::pos2(left + name_w, center - 12.0),
                    egui::pos2(amount_right - percent_w, center + 12.0),
                );
                let muted = state.muted(part);
                let effective = state.levels_effective() && !muted;
                let (input, shown) = draw_quantized_slider(
                    ui,
                    slider,
                    id.with(("level", state.mode.index(), part)),
                    21,
                    state.levels[part].min(100) as f32 / 100.0,
                    1.0,
                    QuantizedSliderAppearance {
                        fill_color: if effective {
                            NORM_POPUP_ACCENT
                        } else if state.enabled {
                            gray
                        } else {
                            egui::Color32::from_gray(74)
                        },
                        knob_color: if state.enabled && !muted { ink } else { gray },
                        enabled: state.enabled,
                        knob_radius: NORM_POPUP_KNOB_RADIUS,
                        track_half_height: 2.5,
                    },
                );
                let value = match input {
                    Some(QuantizedSliderInput::Reset) => {
                        action = Some(Action::SetLevel(state.mode, part, 100));
                        100
                    }
                    Some(QuantizedSliderInput::Step(step)) => {
                        let value = step as u32 * 5;
                        action = Some(Action::SetLevel(state.mode, part, value));
                        value
                    }
                    None => shown.map_or(state.levels[part], |step| step as u32 * 5),
                };
                let color = if state.enabled && !muted { ink } else { gray };
                text(
                    egui::pos2(left, center),
                    egui::Align::Min,
                    name,
                    12.5,
                    color,
                    name_w,
                );
                text(
                    egui::pos2(amount_right, center),
                    egui::Align::Max,
                    &if muted {
                        "消音中".to_owned()
                    } else {
                        format!("{value}%")
                    },
                    12.5,
                    color,
                    percent_w,
                );
                for (i, (label, selected, intent, tip)) in [
                    (
                        "M",
                        state.states[part] == StemPartState::Mute,
                        Action::ToggleMute(state.mode, part),
                        "ミュート: このパートの音を消します。もう一度押すと戻ります",
                    ),
                    (
                        "S",
                        state.states[part] == StemPartState::Solo,
                        Action::ToggleSolo(state.mode, part),
                        "ソロ: このパートだけを鳴らします。もう一度押すと戻ります",
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let r = egui::Rect::from_center_size(
                        egui::pos2(
                            amount_right + ms_gap + ms_w / 2.0 + i as f32 * (ms_w + ms_gap),
                            center,
                        ),
                        egui::vec2(ms_w, 20.0),
                    );
                    let response = ui.interact(
                        r,
                        id.with(("ms", state.mode.index(), part, i)),
                        if state.enabled {
                            egui::Sense::click()
                        } else {
                            egui::Sense::hover()
                        },
                    );
                    let highlight = if !state.enabled {
                        gray
                    } else if i == 0 {
                        egui::Color32::from_rgb(255, 113, 84)
                    } else {
                        egui::Color32::from_rgb(170, 204, 245)
                    };
                    if !(i == 0 && selected) {
                        painter.rect_filled(
                            r,
                            3.0,
                            if selected && state.enabled {
                                egui::Color32::from_rgb(59, 99, 157)
                            } else {
                                egui::Color32::from_gray(
                                    if selected || state.enabled && response.hovered() {
                                        80
                                    } else {
                                        50
                                    },
                                )
                            },
                        );
                    }
                    painter.rect_stroke(
                        r,
                        3.0,
                        egui::Stroke::new(
                            if selected && i == 0 { 2.0 } else { 1.0 },
                            if selected { highlight } else { gray },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    text(
                        r.center(),
                        egui::Align::Center,
                        label,
                        12.0,
                        if selected && (i == 0 || !state.enabled) {
                            highlight
                        } else if state.enabled {
                            ink
                        } else {
                            gray
                        },
                        ms_w,
                    );
                    if response.hovered() {
                        response.clone().hover_tip_dark(tip);
                    }
                    if response.clicked() && state.enabled {
                        action = Some(intent);
                    }
                }
            }
            let (message, button) = part_popup_line(state, video);
            let bottom = y + content_height - 11.0;
            let button_w = 82.0_f32.min(w * 0.42);
            let text_w = if button.is_some() {
                w - button_w - 4.0_f32.min(w * 0.05)
            } else {
                w
            };
            text(
                egui::pos2(left, bottom),
                egui::Align::Min,
                &message,
                11.5,
                if state.enabled { ink } else { gray },
                text_w,
            );
            let bottom_id = |intent| {
                part_bottom_action_id(
                    id,
                    match intent {
                        Action::Reset(mode) => Some(mode),
                        _ => None,
                    },
                )
            };
            finish_part_bottom_actions_except(
                ui.ctx(),
                id,
                button
                    .filter(|(_, _, enabled)| *enabled)
                    .map(|(_, intent, _)| bottom_id(intent)),
            );
            if let Some((label, intent, enabled)) = button {
                let rect = egui::Rect::from_center_size(
                    egui::pos2(right - button_w / 2.0, bottom),
                    egui::vec2(button_w, 20.0),
                );
                let response = ui.interact(
                    rect,
                    bottom_id(intent),
                    if enabled {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    },
                );
                painter.rect_filled(
                    rect,
                    3.0,
                    egui::Color32::from_gray(if enabled && response.hovered() {
                        80
                    } else {
                        50
                    }),
                );
                painter.rect_stroke(
                    rect,
                    3.0,
                    egui::Stroke::new(1.0, gray),
                    egui::StrokeKind::Inside,
                );
                text(
                    rect.center(),
                    egui::Align::Center,
                    label,
                    11.5,
                    if enabled { ink } else { gray },
                    button_w,
                );
                if response.clicked() {
                    action = Some(intent);
                }
            }
            if music_hint {
                text(
                    egui::pos2(left, y + height - 9.0),
                    egui::Align::Min,
                    "鍵盤と波形の表示は、もとの曲のままです",
                    10.5,
                    gray,
                    w,
                );
            }
        },
    );
    *rect_out = Some(rect);
    action
}

#[doc(hidden)]
pub fn draw_norm_popup_states_snapshot_fixture(ui: &mut egui::Ui) {
    use NormTrackState::*;
    let states = [
        (Range(15.6), 0),
        (Range(15.6), 100),
        (Range(9.0), 70),
        (Range(4.7), 70),
        (Short, 70),
        (Measuring, 70),
        (Missing, 0),
        (Unmeasured, 70),
        (Off, 70),
        (Failed, 70),
    ];
    let ctx = ui.ctx().clone();
    for (i, (track, level)) in states.into_iter().enumerate() {
        let x = ui.max_rect().left() + (i % 2) as f32 * 352.0;
        let bottom = ui.max_rect().top() + 130.0 + (i / 2) as f32 * 128.0;
        draw_norm_popup(
            &ctx,
            egui::Id::unique(("norm_popup_state", i)),
            x + 176.0,
            x,
            352.0,
            bottom,
            bottom,
            NormPopupState {
                enabled: track != Off,
                level,
                track,
            },
            false,
            &mut None,
        );
    }
}

#[doc(hidden)]
pub fn draw_part_popup_states_snapshot_fixture(ui: &mut egui::Ui) {
    use crate::stem_addon::{PartAvailability as Availability, StemGpuAvailability};
    use crate::video::normalize_types::{PartPopupState, PartTrackState::*};
    use crate::video::stem_source::StemPartState::{Mute, Normal, Solo};
    let mut states: Vec<_> = [
        (Ready, 0, Availability::Available),
        (Ready, 60, Availability::Available),
        (Checking, 0, Availability::Available),
        (Unprepared, 0, Availability::Available),
        (Cancelled, 0, Availability::Available),
        (LongerThanTenMinutes, 0, Availability::Available),
        (Off, 60, Availability::Available),
        (Off, 100, Availability::Missing),
        (
            Off,
            100,
            Availability::Gpu(StemGpuAvailability::Insufficient(2 << 30)),
        ),
        (LongerThanTwoHours, 0, Availability::Available),
        (Failed, 100, Availability::Available),
        (Yielded, 100, Availability::Available),
        (MissingAudio, 100, Availability::Available),
        (Off, 100, Availability::Checking),
        (Off, 100, Availability::Busy),
    ]
    .into_iter()
    .map(|(track, level, availability)| PartPopupState {
        enabled: track != Off,
        availability,
        track,
        levels: [level, 100, 100, 100],
        can_prepare: true,
        ..Default::default()
    })
    .collect();
    for (track, enabled, parts) in [
        (Ready, true, [Mute, Normal, Normal, Normal]),
        (Ready, true, [Solo, Normal, Normal, Normal]),
        (Ready, true, [Solo, Solo, Normal, Normal]),
        (Checking, true, [Mute, Solo, Normal, Normal]),
        (Off, false, [Mute, Solo, Normal, Normal]),
    ] {
        states.push(PartPopupState {
            enabled,
            track,
            availability: Availability::Available,
            states: parts,
            ..Default::default()
        });
    }
    states.push(PartPopupState {
        mode: crate::stem::StemMode::Four,
        availability: Availability::Gpu(StemGpuAvailability::Insufficient(12 << 30)),
        other_availability: Availability::Available,
        ..Default::default()
    });
    let ctx = ui.ctx().clone();
    for (i, state) in states.into_iter().enumerate() {
        let x = ui.max_rect().left() + (i % 2) as f32 * 352.0;
        let bottom = ui.max_rect().top() + 166.0 + (i / 2) as f32 * 164.0;
        draw_part_popup(
            &ctx,
            egui::Id::unique(("part_popup_state", i)),
            x + 176.0,
            x,
            352.0,
            bottom,
            bottom,
            state,
            false,
            true,
            &mut None,
        );
    }
}

#[doc(hidden)]
pub fn draw_part_popup_four_snapshot_fixture(ui: &mut egui::Ui) {
    use crate::stem::StemMode;
    use crate::stem_addon::PartAvailability::Available;
    use crate::video::normalize_types::{PartPopupState, PartTrackState};
    use crate::video::stem_source::StemPartState::{Mute, Normal, Solo};
    let rect = ui.max_rect();
    let state = PartPopupState {
        enabled: true,
        availability: Available,
        other_availability: Available,
        mode: StemMode::Four,
        offered_modes: &[StemMode::Vocals, StemMode::Four],
        track: PartTrackState::Ready,
        levels: [100, 60, 100, 35],
        states: [Mute, Solo, Solo, Normal],
        can_prepare: true,
    };
    use crate::stem_addon::{PartAvailability, StemGpuAvailability};
    for (index, state) in [
        state,
        PartPopupState {
            mode: StemMode::Vocals,
            other_availability: PartAvailability::Gpu(StemGpuAvailability::Insufficient(8 << 30)),
            ..state
        },
        PartPopupState {
            enabled: false,
            mode: StemMode::Vocals,
            availability: PartAvailability::Missing,
            other_availability: PartAvailability::Missing,
            track: PartTrackState::Off,
            ..state
        },
    ]
    .into_iter()
    .enumerate()
    {
        let width = rect.width() / 3.0;
        let left = rect.left() + index as f32 * width;
        draw_part_popup(
            ui.ctx(),
            egui::Id::unique(("part_popup_four", index)),
            left + width / 2.0,
            left,
            width,
            rect.bottom(),
            rect.bottom(),
            state,
            false,
            true,
            &mut None,
        );
    }
}

#[cfg(test)]
mod norm_popup_1377_tests {
    use super::*;

    #[test]
    fn stem_1406_part_status_table() {
        use crate::video::normalize_types::{
            PartPopupAction as A, PartPopupState, PartTrackState as T,
        };
        for (track, text, action) in [
            (T::Off, "オフ: もとの音のまま", None),
            (
                T::Checking,
                "この曲: 確認中",
                Some(A::Reset(crate::stem::StemMode::Vocals)),
            ),
            (
                T::Ready,
                "この曲: 準備済み",
                Some(A::Reset(crate::stem::StemMode::Vocals)),
            ),
            (
                T::Unprepared,
                "この曲: 未準備 (再生すると準備します)",
                Some(A::Prepare),
            ),
            (T::Cancelled, "準備を中止: もとの音のまま", Some(A::Prepare)),
            (T::Yielded, "別の窓で準備: もとの音のまま", Some(A::Prepare)),
            (
                T::Failed,
                "準備できませんでした: もとの音のまま",
                Some(A::Prepare),
            ),
            (
                T::LongerThanTenMinutes,
                "10 分より長い曲: もとの音のまま",
                Some(A::Prepare),
            ),
            (
                T::LongerThanTwoHours,
                "2 時間より長い曲: もとの音のまま",
                None,
            ),
            (T::MissingAudio, "この曲: 音声がありません", None),
        ] {
            let state = PartPopupState {
                enabled: track != T::Off,
                track,
                can_prepare: true,
                ..Default::default()
            };
            assert_eq!(state.levels_effective(), track == T::Ready);
            let (actual, button) = part_popup_line(state, false);
            assert_eq!(actual, text);
            assert_eq!(button.map(|b| b.1), action);
            if action == Some(A::Prepare) {
                let (_, button) = part_popup_line(
                    PartPopupState {
                        can_prepare: false,
                        ..state
                    },
                    true,
                );
                assert!(!button.unwrap().2);
            }
        }
    }

    #[test]
    fn norm_popup_1377_text_color_and_measure_button() {
        use NormTrackState::*;
        for (video, kind) in [(false, "曲"), (true, "動画")] {
            for (track, suffix, measure) in [
                (Off, "オフのため変わりません".to_owned(), false),
                (
                    Measuring,
                    "強弱の幅を測定中 (再生は続きます)".to_owned(),
                    false,
                ),
                (Unmeasured, "未測定".to_owned(), true),
                (Short, format!("短い{kind}のため対象外"), false),
                (Failed, "強弱の幅を測れませんでした".to_owned(), false),
                (Missing, "強弱の幅 未測定".to_owned(), false),
            ] {
                let line = norm_popup_line(
                    NormPopupState {
                        enabled: track != Off,
                        level: 70,
                        track,
                    },
                    video,
                );
                assert_eq!(line.text, format!("この{kind}: {suffix}"));
                assert_eq!(line.measure, measure);
                assert!(!line.effective);
                assert!(line.amount.is_empty());
            }
            for (raw, word, available) in [
                (5.0, "狭い", 0.0),
                (5.1, "ふつう", 0.1),
                (9.9, "ふつう", 4.9),
                (10.0, "広い", 5.0),
                (15.6, "広い", 10.6),
                (25.0, "広い", 16.0),
            ] {
                for level in [0, 5, 100] {
                    let line = norm_popup_line(
                        NormPopupState {
                            enabled: true,
                            level,
                            track: Range(raw),
                        },
                        video,
                    );
                    let expected_head = format!("この{kind}: 強弱の幅 {raw:.1} LU（{word}）→ ");
                    if available == 0.0 {
                        assert_eq!(line.text, format!("{expected_head}対象外"));
                    } else if level == 0 {
                        assert_eq!(line.text, format!("{expected_head}+0 dB"));
                    } else {
                        assert_eq!(line.text, expected_head);
                        assert_eq!(
                            line.amount,
                            format!(
                                "+{:.1} dB",
                                crate::video::normalize_boost::boost_db(
                                    crate::video::normalize_boost::available_boost_db(raw),
                                    level as f64 / 100.0
                                )
                            )
                        );
                    }
                    assert_eq!(line.effective, available > 0.0 && level > 0);
                    assert!(!line.measure);
                }
            }
        }
    }

    #[test]
    fn norm_popup_1377_geometry_is_independent_of_state_and_level() {
        use NormTrackState::*;
        let id = egui::Id::unique("norm_geometry");
        for (width, height, scale) in [
            (1093.0, 614.0, 1.0),
            (543.0, 307.0, 2.0),
            (260.0, 307.0, 1.0),
        ] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let mut expected = None;
            for track in [
                Off,
                Measuring,
                Unmeasured,
                Short,
                Range(15.6),
                Failed,
                Missing,
            ] {
                for level in (0..=100).step_by(5) {
                    let mut popup = None;
                    // Outside a pass, responses come from the previous one, and
                    // the first pass only measures the area.
                    for _ in 0..3 {
                        let mut input = egui::RawInput {
                            screen_rect: Some(screen),
                            ..Default::default()
                        };
                        input
                            .viewports
                            .get_mut(&egui::ViewportId::ROOT)
                            .unwrap()
                            .native_pixels_per_point = Some(scale);
                        let output = ctx.run_ui(input, |_| {
                            draw_norm_popup(
                                &ctx,
                                id,
                                width - 40.0,
                                0.0,
                                width,
                                height - 62.0,
                                height - 62.0,
                                NormPopupState {
                                    enabled: track != Off,
                                    level,
                                    track,
                                },
                                true,
                                &mut popup,
                            );
                        });
                        crate::egui_output::discard_headless_output(output);
                    }
                    let rect = popup.unwrap();
                    let check = ctx.read_response(id.with("enable")).unwrap().rect;
                    let slider = ctx.read_response(id.with("level")).unwrap().rect;
                    assert!(screen.contains_rect(rect));
                    assert!(rect.contains_rect(check));
                    assert!(rect.contains_rect(slider));
                    assert!((rect.width() - 328.0_f32.min(width - 16.0)).abs() <= 1.0);
                    assert!((rect.height() - 112.0).abs() <= 1.0);
                    let actual = (rect, check, slider);
                    if let Some(expected) = expected {
                        assert_eq!(actual, expected);
                    } else {
                        expected = Some(actual);
                    }
                }
            }
        }
    }

    #[test]
    fn stem_1406_four_mode_tooltip_and_heading_table() {
        use crate::stem::StemMode;
        use crate::stem_addon::{PartAvailability as A, StemGpuAvailability as G};
        use crate::video::normalize_types::PartPopupState;
        let mut failures = Vec::new();
        for mode in [StemMode::Vocals, StemMode::Four] {
            let other = if mode == StemMode::Vocals {
                StemMode::Four
            } else {
                StemMode::Vocals
            };
            let base = PartPopupState {
                mode,
                offered_modes: &[StemMode::Vocals, StemMode::Four],
                availability: A::Available,
                ..Default::default()
            };
            for (availability, tip) in [
                (A::Available, format!("{}に切り替えます", other.label())),
                (
                    A::Missing,
                    "クリックすると追加モデルの取得を確認します".into(),
                ),
                (A::Checking, "追加モデル・GPU を確認中です".into()),
                (A::Busy, "追加モデルを取得・削除中です".into()),
                (
                    A::Gpu(G::Insufficient(8 << 30)),
                    "この PC の GPU メモリ (8.0 GB) では使えません".into(),
                ),
                (A::Gpu(G::Unavailable), "使える GPU がありません".into()),
                (
                    A::Gpu(G::NoDedicatedMemory),
                    "専用 GPU メモリがありません".into(),
                ),
            ] {
                let state = PartPopupState {
                    other_availability: availability,
                    ..base
                };
                let actual = part_mode_tooltip(state, other);
                if actual != tip {
                    failures.push(format!("{mode:?} {availability:?}: {actual} != {tip}"));
                }
                if availability != A::Available {
                    for other_availability in [
                        A::Available,
                        A::Missing,
                        A::Checking,
                        A::Busy,
                        A::Gpu(G::Unavailable),
                    ] {
                        let state = PartPopupState {
                            availability,
                            other_availability,
                            ..base
                        };
                        let expected =
                            if availability == A::Missing && other_availability == A::Missing {
                                "使うには、どちらかの追加モデルが必要です".into()
                            } else {
                                let detail = match availability {
                                    A::Missing => "追加モデルが必要です".into(),
                                    A::Gpu(G::Insufficient(_)) => {
                                        "GPU メモリ (8.0 GB) が足りません".into()
                                    }
                                    A::Checking | A::Busy | A::Gpu(_) => tip.clone(),
                                    A::Available => unreachable!(),
                                };
                                format!("{}: {detail}", mode.label())
                            };
                        let actual = part_unavailable_heading(state, false);
                        if actual != expected {
                            failures.push(format!("{mode:?} {availability:?} {other_availability:?}: {actual} != {expected}"));
                        }
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_unavailable_text_fits_hud_font() {
        use crate::stem::StemMode;
        use crate::stem_addon::{PartAvailability as A, StemGpuAvailability as G};
        use crate::video::normalize_types::PartPopupState;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut failures = Vec::new();
        let output = ctx.run_ui(egui::RawInput::default(), |ui| {
            // The 328-point popup has a 1-point stroke, 6-point inner
            // margins and 5-point body padding on each side.
            let heading_w = 328.0 - 2.0 * (1.0 + 6.0 + 5.0);
            let detail_w = heading_w - 52.0 - 4.0;
            let availabilities = [
                A::Missing, A::Busy, A::Checking, A::Gpu(G::Unavailable),
                A::Gpu(G::NoDedicatedMemory),
                A::Gpu(G::Insufficient(2 << 30)), A::Gpu(G::Insufficient(8 << 30)),
                A::Gpu(G::Insufficient(12 << 30)),
                A::Gpu(G::Insufficient((15.9 * (1u64 << 30) as f64) as u64)), A::Available,
            ];
            let width = |text: &str, size| {
                ui.painter().layout_no_wrap(text.to_owned(), crate::ui_fonts::hud_text_font(size), egui::Color32::WHITE).size().x
            };
            for mode in [StemMode::Vocals, StemMode::Four] {
                for availability in availabilities.into_iter().filter(|&a| a != A::Available) {
                    for other_availability in availabilities {
                        for enabled in [false, true] {
                            for video in [false, true] {
                                let state = PartPopupState {
                                    mode, availability, other_availability, enabled,
                                    offered_modes: &[StemMode::Vocals, StemMode::Four],
                                    ..Default::default()
                                };
                                let heading = part_unavailable_heading(state, video);
                                let measured = width(&heading, 12.5);
                                if measured > heading_w {
                                    failures.push(format!("{mode:?} {availability:?} {other_availability:?} enabled={enabled} video={video}: heading {heading} ({measured} > {heading_w})"));
                                }
                                for &row in state.offered_modes {
                                    let detail = part_mode_detail(state, row);
                                    let natural = width(&detail, 11.0);
                                    let fitted = 11.0 * (detail_w / natural.max(1.0)).min(1.0);
                                    let measured = width(&detail, fitted);
                                    if measured > detail_w + 0.5 {
                                        failures.push(format!("{mode:?} {availability:?} {other_availability:?} row={row:?}: detail {detail} ({measured} > {detail_w})"));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });
        crate::egui_output::discard_headless_output(output);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_part_buttons_and_four_mode_fixture_actions() {
        use crate::stem::StemMode;
        use crate::stem_addon::{PartAvailability as Availability, StemGpuAvailability};
        use crate::video::normalize_types::{
            PartPopupAction as A, PartPopupState, PartTrackState as T,
        };
        use crate::video::stem_source::StemPartState::{Mute, Normal, Solo};
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let id = egui::Id::unique("stem_part_buttons");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(550.0, 340.0));
        let mut state = PartPopupState {
            enabled: true,
            availability: Availability::Available,
            other_availability: Availability::Available,
            offered_modes: &[StemMode::Vocals, StemMode::Four],
            track: T::Ready,
            states: [Mute, Solo, Normal, Normal],
            ..Default::default()
        };
        let run = |state: PartPopupState, events| {
            let mut action = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |_| {
                    action = draw_part_popup(
                        &ctx,
                        id,
                        285.0,
                        0.0,
                        screen.width(),
                        300.0,
                        300.0,
                        state,
                        false,
                        true,
                        &mut None,
                    );
                },
            );
            crate::egui_output::discard_headless_output(output);
            action
        };
        let click = |state, widget| {
            for _ in 0..3 {
                run(state, vec![]);
            }
            let pos = ctx.read_response(widget).unwrap().rect.center();
            let event = |pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            };
            run(state, event(true));
            run(state, event(false))
        };
        assert!(state.muted(0) && !state.muted(1));
        assert_eq!(
            click(state, id.with(("ms", state.mode.index(), 0usize, 0usize))),
            Some(A::ToggleMute(crate::stem::StemMode::Vocals, 0))
        );
        assert_eq!(
            click(state, id.with(("ms", state.mode.index(), 1usize, 1usize))),
            Some(A::ToggleSolo(crate::stem::StemMode::Vocals, 1))
        );
        assert_eq!(
            click(state, id.with(("mode", 1usize))),
            Some(A::SelectMode(StemMode::Four))
        );
        state.track = T::Checking;
        assert!(!state.muted(0));
        state.enabled = false;
        assert_eq!(
            click(state, id.with(("ms", state.mode.index(), 0usize, 0usize))),
            None
        );
        state.mode = StemMode::Four;
        state.enabled = true;
        assert_eq!(
            click(state, id.with(("ms", state.mode.index(), 3usize, 0usize))),
            Some(A::ToggleMute(crate::stem::StemMode::Four, 3))
        );
        state.enabled = false;
        state.availability = Availability::Missing;
        assert_eq!(
            click(state, id.with(("download", 1usize))),
            Some(A::Download(StemMode::Four))
        );
        state.availability = Availability::Gpu(StemGpuAvailability::Insufficient(2 << 30));
        assert_eq!(click(state, id.with(("download", 1usize))), None);
    }

    #[test]
    fn stem_1406_part_bottom_action_press_cannot_switch_intent() {
        use crate::video::normalize_types::{PartPopupState, PartTrackState as Track};
        let mut failures = Vec::new();
        for (initial, replacement, reset) in [
            (Track::Ready, Track::Cancelled, true),
            (Track::Cancelled, Track::Ready, false),
        ] {
            for restore in [false, true] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let id = egui::Id::unique("stem-bottom-action-switch");
                let mut state = PartPopupState {
                    enabled: true,
                    availability: crate::stem_addon::PartAvailability::Available,
                    track: initial,
                    can_prepare: true,
                    ..Default::default()
                };
                let run = |state: PartPopupState, events| {
                    let mut action = None;
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(543.0, 307.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |_| {
                            action = draw_part_popup(
                                &ctx, id, 400.0, 0.0, 543.0, 245.0, 245.0, state, true, false,
                                &mut None,
                            );
                        },
                    );
                    crate::egui_output::discard_headless_output(output);
                    action
                };
                for _ in 0..3 {
                    run(state, vec![]);
                }
                let pos = ctx
                    .read_response(part_bottom_action_id(id, reset.then_some(state.mode)))
                    .unwrap()
                    .rect
                    .center();
                let edge = |pressed| {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                };
                run(state, edge(true));
                state.track = replacement;
                for _ in 0..3 {
                    run(state, vec![]);
                }
                if restore {
                    state.track = initial;
                    for _ in 0..3 {
                        run(state, vec![]);
                    }
                }
                if let Some(action) = run(state, edge(false)) {
                    failures.push(format!(
                        "{initial:?} -> {replacement:?} restore={restore}: {action:?}"
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_four_same_prepare_press_invalidated_when_disabled() {
        use crate::video::normalize_types::{PartPopupState, PartTrackState as Track};
        let mut failures = Vec::new();
        for initial in [Track::Cancelled, Track::Failed] {
            for restore in [false, true] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let id = egui::Id::unique("stem-bottom-action-switch");
                let mut state = PartPopupState {
                    enabled: true,
                    availability: crate::stem_addon::PartAvailability::Available,
                    track: initial,
                    can_prepare: true,
                    ..Default::default()
                };
                let run = |state: PartPopupState, events| {
                    let mut action = None;
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(543.0, 307.0),
                            )),
                            events,
                            ..Default::default()
                        },
                        |_| {
                            action = draw_part_popup(
                                &ctx, id, 400.0, 0.0, 543.0, 245.0, 245.0, state, true, false,
                                &mut None,
                            );
                        },
                    );
                    crate::egui_output::discard_headless_output(output);
                    action
                };
                for _ in 0..3 {
                    run(state, vec![]);
                }
                let pos = ctx
                    .read_response(part_bottom_action_id(id, None))
                    .unwrap()
                    .rect
                    .center();
                let edge = |pressed| {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                };
                run(state, edge(true));
                if !ctx
                    .read_response(part_bottom_action_id(id, None))
                    .is_some_and(|response| response.is_pointer_button_down_on())
                {
                    failures.push(format!(
                        "{initial:?} restore={restore}: prepare press was not captured"
                    ));
                }
                state.can_prepare = false;
                for _ in 0..3 {
                    run(state, vec![]);
                }
                if restore {
                    state.can_prepare = true;
                    for _ in 0..3 {
                        run(state, vec![]);
                    }
                }
                if let Some(action) = run(state, edge(false)) {
                    failures.push(format!("{initial:?} restore={restore}: {action:?}"));
                }
                if restore {
                    for _ in 0..3 {
                        run(state, vec![]);
                    }
                    run(state, edge(true));
                    if run(state, edge(false))
                        != Some(crate::video::normalize_types::PartPopupAction::Prepare)
                    {
                        failures.push(format!("{initial:?}: fresh prepare press did not work"));
                    }
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_part_slider_steps_reset_and_disabled_input() {
        use crate::video::normalize_types::{PartPopupAction as A, PartPopupState, PartTrackState};
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let id = egui::Id::unique("part-slider-test");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(543.0, 307.0));
        let mut state = PartPopupState {
            enabled: true,
            track: PartTrackState::Ready,
            availability: crate::stem_addon::PartAvailability::Available,
            ..Default::default()
        };
        let run = |state, events, time| {
            let mut action = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |_| {
                    action = draw_part_popup(
                        &ctx, id, 400.0, 0.0, 543.0, 245.0, 245.0, state, true, false, &mut None,
                    );
                },
            );
            crate::egui_output::discard_headless_output(output);
            action
        };
        for time in [0.0, 0.1, 0.2] {
            run(state, vec![], time);
        }
        let slider = ctx
            .read_response(id.with(("level", state.mode.index(), 0usize)))
            .unwrap()
            .rect;
        let second = ctx
            .read_response(id.with(("level", state.mode.index(), 1usize)))
            .unwrap()
            .rect;
        assert!(!slider.intersects(second));
        let at = |fraction| {
            egui::pos2(
                slider.left()
                    + NORM_POPUP_KNOB_RADIUS
                    + (slider.width() - 2.0 * NORM_POPUP_KNOB_RADIUS) * fraction,
                slider.center().y,
            )
        };
        let button = |pos, pressed, button| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        assert_eq!(
            run(
                state,
                button(at(0.23), true, egui::PointerButton::Primary),
                1.0
            ),
            Some(A::SetLevel(crate::stem::StemMode::Vocals, 0, 25))
        );
        state.levels[0] = 25;
        assert_eq!(
            run(state, vec![egui::Event::PointerMoved(at(0.72))], 1.1),
            Some(A::SetLevel(crate::stem::StemMode::Vocals, 0, 70))
        );
        state.levels[0] = 70;
        run(
            state,
            button(at(0.72), false, egui::PointerButton::Primary),
            1.3,
        );
        for time in [2.0, 2.1, 2.2] {
            run(state, vec![], time);
        }
        run(
            state,
            button(at(0.72), true, egui::PointerButton::Secondary),
            3.0,
        );
        assert_eq!(
            run(
                state,
                button(at(0.72), false, egui::PointerButton::Secondary),
                3.1
            ),
            None
        );
        let mut failures = Vec::new();
        for (time, expected_reset) in [(4.0, false), (4.1, true), (4.2, true)] {
            run(
                state,
                button(at(0.72), true, egui::PointerButton::Primary),
                time,
            );
            let action = run(
                state,
                button(at(0.72), false, egui::PointerButton::Primary),
                time + 0.01,
            );
            if (action == Some(A::SetLevel(crate::stem::StemMode::Vocals, 0, 100)))
                != expected_reset
            {
                failures.push(format!(
                    "click at {time}: {action:?}, expected reset={expected_reset}"
                ));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        state.enabled = false;
        state.track = PartTrackState::Off;
        run(state, vec![], 5.0);
        assert!(
            run(
                state,
                button(at(0.0), true, egui::PointerButton::Primary),
                5.1
            )
            .is_none()
        );
    }

    #[test]
    fn norm_popup_1377_slider_steps_reset_and_disabled_input() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let id = egui::Id::unique("norm_slider");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(543.0, 307.0));
        let mut state = NormPopupState {
            enabled: true,
            level: 0,
            track: NormTrackState::Range(15.6),
        };
        let run = |state, events, time| {
            let mut action = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    time: Some(time),
                    ..Default::default()
                },
                |_| {
                    action = draw_norm_popup(
                        &ctx, id, 400.0, 0.0, 543.0, 245.0, 245.0, state, true, &mut None,
                    );
                },
            );
            let cursor = output.platform_output.cursor_icon;
            crate::egui_output::discard_headless_output(output);
            (action, cursor)
        };
        // Outside a pass, responses come from the previous one, and the first
        // pass only measures the area.
        for time in [0.0, 0.1, 0.2] {
            run(state, vec![], time);
        }
        let check = ctx.read_response(id.with("enable")).unwrap();
        assert!(!check.sense.is_focusable());
        let slider = ctx.read_response(id.with("level")).unwrap().rect;
        let at = |fraction| {
            egui::pos2(
                slider.left()
                    + NORM_POPUP_KNOB_RADIUS
                    + (slider.width() - 2.0 * NORM_POPUP_KNOB_RADIUS) * fraction,
                slider.center().y,
            )
        };
        let button = |pos, pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        let (action, _) = run(state, button(at(0.23), true), 1.0);
        assert_eq!(action, Some(NormPopupAction::SetLevel(25)));
        state.level = 25;
        let (action, _) = run(state, vec![egui::Event::PointerMoved(at(0.72))], 1.1);
        assert_eq!(action, Some(NormPopupAction::SetLevel(70)));
        state.level = 70;
        run(state, button(at(0.72), false), 1.2);
        run(state, button(at(0.72), true), 2.0);
        run(state, button(at(0.72), false), 2.05);
        run(state, button(at(0.72), true), 2.10);
        assert_eq!(
            run(state, button(at(0.72), false), 2.15).0,
            Some(NormPopupAction::SetLevel(0))
        );
        state.track = NormTrackState::Unmeasured;
        run(state, vec![], 3.0);
        run(state, vec![], 3.1);
        assert!(
            !ctx.read_response(id.with("measure"))
                .unwrap()
                .sense
                .is_focusable()
        );
        state.enabled = false;
        state.track = NormTrackState::Off;
        run(state, vec![], 4.0);
        for pressed in [true, false] {
            let (action, cursor) = run(
                state,
                button(at(1.0), pressed),
                4.1 + if pressed { 0.0 } else { 0.1 },
            );
            assert!(action.is_none());
            assert_ne!(cursor, egui::CursorIcon::ResizeHorizontal);
        }
    }

    #[test]
    fn norm_popup_1377_low_viewport_scroll_reaches_measure_button() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let id = egui::Id::unique("norm_low");
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(543.0, 120.0));
        let run = |events| {
            let mut rect = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |_| {
                    draw_norm_popup(
                        &ctx,
                        id,
                        400.0,
                        0.0,
                        543.0,
                        92.0,
                        92.0,
                        NormPopupState {
                            enabled: true,
                            level: 70,
                            track: NormTrackState::Unmeasured,
                        },
                        true,
                        &mut rect,
                    );
                },
            );
            crate::egui_output::discard_headless_output(output);
            rect.unwrap()
        };
        run(vec![]);
        run(vec![]);
        let popup = run(vec![]);
        let before = ctx.read_response(id.with("measure")).unwrap().rect;
        assert!(popup.height() < 112.0);
        assert!(before.bottom() > popup.bottom());
        run(vec![
            egui::Event::PointerMoved(popup.center()),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -240.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            },
        ]);
        for _ in 0..20 {
            run(vec![]);
        }
        let after = ctx.read_response(id.with("measure")).unwrap().rect;
        assert!(after.center().y < before.center().y);
        assert!(popup.contains(after.center()));
    }
}

fn speed_preset_selected(current: f64, preset: f64) -> bool {
    (current - preset).abs() < 1.0e-6
}

/// Center by the visible glyphs: the HUD font has more space below than above.
/// `height_of` fixes the height, so changing digits do not move the text.
fn paint_text_centered_by_glyphs(
    painter: &egui::Painter,
    rect: egui::Rect,
    text: &str,
    height_of: &str,
    font: egui::FontId,
    color: egui::Color32,
) {
    let glyphs = painter
        .layout_no_wrap(height_of.to_owned(), font.clone(), color)
        .mesh_bounds;
    let galley = painter.layout_no_wrap(text.to_owned(), font, color);
    let pos = egui::pos2(
        rect.center().x - galley.mesh_bounds.center().x,
        rect.center().y - glyphs.center().y,
    );
    painter.galley(pos, galley, color);
}

fn draw_speed_fine_controls(
    ui: &mut egui::Ui,
    content_w: f32,
    popup_id: egui::Id,
    speed: f64,
    show_hint: bool,
) -> Option<crate::video::clock::PlaybackSpeedChange> {
    use crate::video::clock::{
        PLAYBACK_SPEED_FINE_STEPS, PlaybackSpeedChange, playback_speed_fine_position,
        playback_speed_fine_value,
    };
    let (value_rect, _) = ui.allocate_exact_size(
        egui::vec2(content_w, SPEED_FINE_VALUE_HEIGHT),
        egui::Sense::hover(),
    );
    let (row, _) = ui.allocate_exact_size(
        egui::vec2(content_w, SPEED_FINE_CONTROL_HEIGHT),
        egui::Sense::hover(),
    );
    let button_w = 28.0;
    let gap = ui.spacing().item_spacing.x;
    let minus = egui::Rect::from_min_size(row.min, egui::vec2(button_w, row.height()));
    let slider_w = (row.width() - 2.0 * (button_w + gap)).max(0.0);
    let slider = egui::Rect::from_min_size(
        egui::pos2(minus.right() + gap, row.top()),
        egui::vec2(slider_w, row.height()),
    );
    let plus = egui::Rect::from_min_size(egui::pos2(slider.right() + gap, row.top()), minus.size());
    let mut change = None;
    for (rect, symbol, delta) in [(minus, "−", -1), (plus, "＋", 1)] {
        let response = ui.interact(
            rect,
            popup_id.with(("fine_step", delta)),
            egui::Sense::click(),
        );
        let visuals = ui.style().interact(&response);
        ui.painter().rect_filled(rect, 3.0, visuals.weak_bg_fill);
        ui.painter()
            .rect_stroke(rect, 3.0, visuals.bg_stroke, egui::StrokeKind::Inside);
        paint_text_centered_by_glyphs(
            ui.painter(),
            rect,
            symbol,
            symbol,
            crate::ui_fonts::hud_text_font(14.0),
            visuals.fg_stroke.color,
        );
        if response.clicked() {
            change = Some(PlaybackSpeedChange::StepFine(delta));
        }
    }
    let (input, shown_step) = draw_quantized_slider(
        ui,
        slider,
        popup_id.with("fine_slider"),
        PLAYBACK_SPEED_FINE_STEPS,
        playback_speed_fine_position(speed),
        playback_speed_fine_position(1.0),
        QuantizedSliderAppearance {
            fill_color: QUANTIZED_SLIDER_FILL_COLOR,
            knob_color: ui.visuals().widgets.noninteractive.fg_stroke.color,
            enabled: true,
            knob_radius: 6.0,
            track_half_height: 3.0,
        },
    );
    let shown = match input {
        Some(QuantizedSliderInput::Reset) => {
            change = Some(PlaybackSpeedChange::Set(1.0));
            1.0
        }
        Some(QuantizedSliderInput::Step(index)) => {
            let value = playback_speed_fine_value(index);
            change = Some(PlaybackSpeedChange::Continuous(value));
            value
        }
        None => shown_step.map(playback_speed_fine_value).unwrap_or(speed),
    };
    paint_text_centered_by_glyphs(
        ui.painter(),
        value_rect,
        &format!("x{shown:.2}"),
        "0",
        crate::ui_fonts::hud_text_font(SPEED_FINE_VALUE_FONT_SIZE),
        ui.visuals().strong_text_color(),
    );
    if show_hint {
        let (hint_rect, _) = ui.allocate_exact_size(
            egui::vec2(content_w, SPEED_FINE_HINT_HEIGHT),
            egui::Sense::hover(),
        );
        ui.painter().text(
            egui::pos2(minus.left(), hint_rect.center().y),
            egui::Align2::LEFT_CENTER,
            SPEED_FINE_HINT,
            crate::ui_fonts::hud_text_font(11.0),
            ui.visuals().weak_text_color(),
        );
    }
    change
}

/// 再生速度ボタン + プリセット popup (動画 HUD / 音楽 HUD 共有、Inc 5c-B2)。
///
/// `speed_rect` にボタン背景 (`draw_overlay_button_bg`) + 現在速度ラベル
/// (`format_playback_speed`) を描き、左クリックで popup をトグル、ダブルクリックで x1
/// リセット。右クリックは扱わず、フルスクリーンの通常右クリック挙動に譲る (実機 FB
/// 2026-07-02)。`popup_open` が true の間は `speed_rect` の上に `PLAYBACK_SPEED_CHOICES`
/// の選択 popup を Area で出す。popup 外クリックで閉じる。
///
/// 返り値は固定値、相対的な細かい刻み、つまみの値のいずれか。
/// `popup_open` は helper が直接書き換える (frame 跨ぎ state、呼び出し側が所有)。popup を
/// 描いた frame はその rect を `popup_rect_out` へ書く。native HWND の入力領域
/// (SetWindowRgn) と、動画・音楽の CVD 表示の配置に使う。
///
/// popup の位置は `container_left`/`container_width` (= 描画コンテナの左端 + 幅) と
/// `hud_top` (= HUD 上端 Y) から算出する。動画は overlay 座標 (left=0, width=overlay 幅)、
/// 音楽は `hud_rect` の座標をそのまま渡す。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_overlay_speed_control(
    ctx: &egui::Context,
    ui: &egui::Ui,
    painter: &egui::Painter,
    speed_rect: egui::Rect,
    text_center_y: f32,
    playback_speed: f64,
    measured_label: Option<&std::sync::Arc<egui::Galley>>,
    button_id: egui::Id,
    popup_area_id: egui::Id,
    container_left: f32,
    container_width: f32,
    hud_top: f32,
    popup_top: f32,
    tooltip: Option<String>,
    popup_open: &mut bool,
    popup_rect_out: &mut Option<egui::Rect>,
) -> Option<crate::video::clock::PlaybackSpeedChange> {
    use crate::video::clock::{PLAYBACK_SPEED_CHOICES, PlaybackSpeedChange, format_playback_speed};

    let mut result = None;
    let mut speed_resp = ui.interact(speed_rect, button_id, egui::Sense::click());
    draw_overlay_button_bg(painter, speed_rect, speed_resp.hovered(), false);
    let center = egui::pos2(speed_rect.center().x, text_center_y);
    let color = egui::Color32::from_rgb(238, 238, 238);
    if let Some(label) = measured_label {
        painter.galley_with_override_text_color(center - label.size() * 0.5, label.clone(), color);
    } else {
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            format_playback_speed(playback_speed),
            crate::ui_fonts::hud_text_font(12.0),
            color,
        );
    }
    // リセットはダブルクリックのみ (音量スライダーと同じ理由。右クリックは背後の
    // フルスクリーン右クリック挙動に譲る。実機 FB 2026-07-02)。
    if speed_resp.double_clicked() {
        *popup_open = false;
        result = Some(PlaybackSpeedChange::Set(1.0));
    } else if speed_resp.clicked() {
        *popup_open = !*popup_open;
    }
    if !*popup_open {
        speed_resp = speed_resp.hover_tip_dark(
            tooltip.unwrap_or_else(|| "再生速度 (ホイールで変更、ダブルクリックで x1)".into()),
        );
    }
    if *popup_open {
        let gap = ui.spacing().item_spacing;
        let hint_width = painter
            .layout_no_wrap(
                SPEED_FINE_HINT.to_owned(),
                crate::ui_fonts::hud_text_font(11.0),
                ui.visuals().weak_text_color(),
            )
            .size()
            .x;
        let columns_for = |width: f32| (((width + gap.x) / (46.0 + gap.x)).floor() as usize).max(1);
        let height_for = |width: f32| {
            let rows = PLAYBACK_SPEED_CHOICES.len().div_ceil(columns_for(width));
            rows as f32 * 24.0
                + rows.saturating_sub(1) as f32 * gap.y
                + 2.0 * gap.y
                + SPEED_FINE_VALUE_HEIGHT
                + SPEED_FINE_CONTROL_HEIGHT
                + if hint_width <= width {
                    gap.y + SPEED_FINE_HINT_HEIGHT
                } else {
                    0.0
                }
        };
        let mut selected_speed = None;
        let (popup_rect, scroll) = draw_child_popup(
            ctx,
            popup_area_id,
            speed_rect.center().x,
            container_left,
            container_width,
            356.0,
            hud_top,
            popup_top,
            gap,
            height_for,
            |ui, content_w| {
                let columns = columns_for(content_w);
                let speed_choice_size = egui::vec2(46.0_f32.min(content_w), 24.0);
                let speed_choice_text_y = 4.0;
                for row in PLAYBACK_SPEED_CHOICES.chunks(columns) {
                    ui.horizontal(|ui| {
                        for speed in row {
                            let selected = speed_preset_selected(playback_speed, *speed);
                            let label = format_playback_speed(*speed);
                            let (button_rect, button_resp) =
                                ui.allocate_exact_size(speed_choice_size, egui::Sense::click());
                            if button_resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }
                            let visuals = ui.style().interact_selectable(&button_resp, selected);
                            let painter = &ui
                                .painter()
                                .with_clip_rect(button_rect.intersect(ui.clip_rect()));
                            painter.rect_filled(button_rect, 3.0, visuals.weak_bg_fill);
                            painter.rect_stroke(
                                button_rect,
                                3.0,
                                visuals.bg_stroke,
                                egui::StrokeKind::Inside,
                            );
                            painter.text(
                                button_rect.center() + egui::vec2(0.0, speed_choice_text_y),
                                egui::Align2::CENTER_CENTER,
                                label,
                                crate::ui_fonts::hud_text_font(12.0),
                                visuals.fg_stroke.color,
                            );
                            if button_resp.clicked() {
                                selected_speed = Some(*speed);
                            }
                        }
                    });
                }
                if let Some(change) = draw_speed_fine_controls(
                    ui,
                    content_w,
                    popup_area_id,
                    playback_speed,
                    hint_width <= content_w,
                ) {
                    result = Some(change);
                }
            },
        );
        #[cfg(test)]
        ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("speed_popup_scroll_probe"),
                (scroll.inner_rect, scroll.state.clamped_offset()),
            )
        });
        #[cfg(not(test))]
        let _ = scroll;
        *popup_rect_out = Some(popup_rect);
        if ctx.input(|i| i.pointer.any_click())
            && !speed_resp.hovered()
            && let Some(pos) = ctx.input(|i| i.pointer.interact_pos())
            && !popup_rect.contains(pos)
        {
            *popup_open = false;
        }
        if let Some(speed) = selected_speed {
            let speed = crate::video::clock::clamp_playback_speed(speed);
            *popup_open = false;
            result = Some(PlaybackSpeedChange::Set(speed));
        }
    }
    result
}

pub(crate) fn ab_repeat_tooltip(state: crate::video::AbRepeatState) -> String {
    use crate::video::AbRepeatState;
    match state {
        AbRepeatState::Off => "A-B リピート: A を決める".into(),
        AbRepeatState::APending { a } => format!(
            "A-B リピート: A {} / B を決める",
            crate::video_jump::format_jump_entry_time(a, [a])
        ),
        AbRepeatState::Active { a, b } => format!(
            "A-B リピート: {} - {} / 解除する",
            crate::video_jump::format_jump_entry_time(a, [a, b]),
            crate::video_jump::format_jump_entry_time(b, [a, b])
        ),
    }
}

pub(crate) fn draw_ab_repeat_button(
    painter: &egui::Painter,
    rect: egui::Rect,
    state: crate::video::AbRepeatState,
    disabled: bool,
    hovered: bool,
) {
    let painter = painter.with_clip_rect(rect);
    draw_overlay_button_bg(
        &painter,
        rect,
        hovered && !disabled,
        !disabled && matches!(state, crate::video::AbRepeatState::Active { .. }),
    );
    let color = if disabled {
        egui::Color32::from_gray(120)
    } else if !state.is_off() {
        egui::Color32::from_rgb(170, 230, 255)
    } else {
        egui::Color32::from_rgb(238, 238, 238)
    };
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        if matches!(state, crate::video::AbRepeatState::APending { .. }) {
            "A"
        } else {
            "A-B"
        },
        crate::ui_fonts::hud_text_font(11.0),
        color,
    );
}

pub(crate) fn draw_ab_repeat_range(
    painter: &egui::Painter,
    bar: egui::Rect,
    duration: f64,
    state: crate::video::AbRepeatState,
    disabled: bool,
) {
    if !duration.is_finite() || duration <= 0.0 {
        return;
    }
    let (a, b) = match state {
        crate::video::AbRepeatState::Off => return,
        crate::video::AbRepeatState::APending { a } => (a, None),
        crate::video::AbRepeatState::Active { a, b } => (a, Some(b)),
    };
    let (line_color, band_color) = if disabled {
        (
            egui::Color32::from_gray(120),
            egui::Color32::from_rgba_unmultiplied(120, 120, 120, 96),
        )
    } else {
        (
            egui::Color32::from_rgb(255, 158, 64),
            egui::Color32::from_rgba_unmultiplied(255, 158, 64, 96),
        )
    };
    let x = |secs: f64| bar.left() + bar.width() * (secs / duration).clamp(0.0, 1.0) as f32;
    if let Some(b) = b {
        painter.rect_filled(
            egui::Rect::from_min_max(egui::pos2(x(a), bar.top()), egui::pos2(x(b), bar.bottom())),
            0.0,
            band_color,
        );
    }
    for secs in std::iter::once(a).chain(b) {
        painter.line_segment(
            [
                egui::pos2(x(secs), bar.top() - 7.0),
                egui::pos2(x(secs), bar.bottom() + 7.0),
            ],
            egui::Stroke::new(2.0, line_color),
        );
    }
}

#[cfg(test)]
mod ab_repeat_overlap_tests {
    use super::*;

    #[test]
    fn continuous_ab_range_keeps_endpoints_and_uses_gray_for_pending_and_active() {
        let ctx = egui::Context::default();
        let bar = egui::Rect::from_min_max(egui::pos2(10.0, 30.0), egui::pos2(110.0, 38.0));
        for state in [
            crate::video::AbRepeatState::APending { a: 2.0 },
            crate::video::AbRepeatState::Active { a: 2.0, b: 8.0 },
        ] {
            let output = ctx.run_ui(Default::default(), |ui| {
                draw_ab_repeat_range(ui.painter(), bar, 10.0, state, true);
            });
            let lines = output
                .shapes
                .iter()
                .filter_map(|clipped| match &clipped.shape {
                    egui::Shape::LineSegment { points, stroke }
                        if stroke.color == egui::Color32::from_gray(120) =>
                    {
                        Some(points[0].x)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(
                lines,
                if matches!(state, crate::video::AbRepeatState::Active { .. }) {
                    vec![30.0, 90.0]
                } else {
                    vec![30.0]
                }
            );
            if matches!(state, crate::video::AbRepeatState::Active { .. }) {
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|s| matches!(&s.shape, egui::Shape::Rect(r)
                    if r.fill == egui::Color32::from_rgba_unmultiplied(120, 120, 120, 96)))
                );
            }
            crate::egui_output::discard_headless_output(output);
        }
    }

    #[test]
    fn ab_pending_line_extends_beyond_coincident_bookmark_drawn_after_it() {
        let ctx = egui::Context::default();
        let bar = egui::Rect::from_min_max(egui::pos2(10.0, 30.0), egui::pos2(110.0, 38.0));
        let output = ctx.run_ui(Default::default(), |ui| {
            draw_ab_repeat_range(
                ui.painter(),
                bar,
                10.0,
                crate::video::AbRepeatState::APending { a: 5.0 },
                false,
            );
            // Same order and geometry as the music seek row: bookmark on top.
            ui.painter().line_segment(
                [
                    egui::pos2(60.0, bar.top() - 4.0),
                    egui::pos2(60.0, bar.bottom() + 4.0),
                ],
                egui::Stroke::new(2.0, egui::Color32::from_rgb(255, 220, 82)),
            );
        });
        let orange = egui::Color32::from_rgb(255, 158, 64);
        assert!(output.shapes.iter().any(|clipped| {
            matches!(&clipped.shape, egui::Shape::LineSegment { points, stroke }
                if stroke.color == orange && points[0] == egui::pos2(60.0, 23.0)
                    && points[1] == egui::pos2(60.0, 45.0))
        }));
        crate::egui_output::discard_headless_output(output);
    }
}

pub(super) fn format_overlay_time(secs: f64) -> String {
    crate::video_jump::format_time(secs)
}

pub(super) fn format_native_jump_entry_time(
    entry: &NativeOverlayJumpEntry,
    entries: &[NativeOverlayJumpEntry],
) -> String {
    crate::video_jump::format_jump_entry_time(
        entry.pts_secs,
        entries.iter().map(|other| other.pts_secs),
    )
}

pub(super) fn format_tile_interval(secs: f64) -> String {
    let secs = finite_nonnegative(secs);
    if secs >= 60.0 {
        format!("{}分", (secs / 60.0).round() as u64)
    } else {
        format!("{}秒", secs.round() as u64)
    }
}

pub(super) fn format_fps(fps: f64) -> String {
    if fps.is_finite() && fps > 0.0 {
        format!("{fps:.2}fps")
    } else {
        "fps ?".to_string()
    }
}

pub(super) fn format_bitrate(bit_rate_bps: i64) -> String {
    if bit_rate_bps <= 0 {
        return "unknown".to_string();
    }
    let mbps = bit_rate_bps as f64 / 1_000_000.0;
    if mbps >= 1.0 {
        format!("{mbps:.1}Mbps")
    } else {
        format!("{}kbps", (bit_rate_bps as f64 / 1000.0).round() as i64)
    }
}

/// 右パネル「デインターレース」行の表示文字列を組み立てる。
///
/// 入力は player の現在モード (`mode`) と decoder thread から動的に
/// 更新される `status` / `interlace_detected` の組み合わせ。
pub(super) fn format_deinterlace_status(
    mode: crate::settings::VideoDeinterlaceMode,
    status: crate::video::decoder::DeinterlaceStatusSnapshot,
    interlace_detected: bool,
    manual: bool,
) -> String {
    use crate::settings::VideoDeinterlaceMode;
    use crate::video::decoder::DeinterlaceStatusSnapshot as S;
    let status = match mode {
        VideoDeinterlaceMode::Off => "オフ".to_string(),
        VideoDeinterlaceMode::On => match status {
            S::Active => "常時 (適用中)".to_string(),
            S::Failed => "常時 (初期化失敗)".to_string(),
            S::Pending | S::Inactive => "常時 (準備中)".to_string(),
        },
        VideoDeinterlaceMode::Auto => match status {
            S::Active => "自動 - 適用中".to_string(),
            S::Failed => "自動 - 初期化失敗".to_string(),
            S::Pending => "自動 - 確認中".to_string(),
            S::Inactive => {
                if interlace_detected {
                    "自動 - 待機中".to_string()
                } else {
                    "自動 - プログレッシブ".to_string()
                }
            }
        },
    };
    if manual {
        format!("手動: {status}")
    } else {
        status
    }
}

pub(super) fn truncate_overlay_text(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let mut out = String::new();
    for _ in 0..max_chars {
        let Some(ch) = chars.next() else {
            return out;
        };
        out.push(ch);
    }
    if chars.next().is_some() {
        out.push_str("...");
    }
    out
}

/// `text` を `painter` で `font` レイアウトしたとき、幅が `max_width` を超えない
/// ように末尾を `…` で省略した `Galley` を返す。文字幅は `layout_no_wrap` で実測
/// するので CJK / ASCII / 絵文字混在でも overshoot しない。
///
/// `text` がそのまま収まれば省略なしの Galley を返す。`…` も入らない極小幅は
/// `None`。`ui_helpers::draw_cell_filename` と同じ手法 (平均幅近似が CJK 混在で
/// 使えないので 1 文字ずつ削って再 layout する)。
///
/// `soft_char_cap` は **iterate 開始前の上限** で、ここで先に頭から `soft_char_cap`
/// 文字に切ってから layout / iterate を始める。再 layout は最大でも `soft_char_cap`
/// 回に制限される (Codex P2 反映、`draw_cell_filename` の 18 文字 soft cap と同じ
/// 考え方)。bulk import で極端に長いタイトルが入っていてもフレーム hitch しない。
/// 呼び出し側は panel の物理上限に対して余裕を持った値を渡す。
///
/// 文字数固定で truncate していた既存呼び出し (`truncate_overlay_text(s, N)`) で
/// CJK が多いタイトルが実幅で右にはみ出すのを避けるために導入 (左ジャンプ
/// パネルのブックマークタイトルが panel 右端を越える事象、2026-05)。
///
/// TODO (Codex P3): 切り詰めは Unicode scalar 単位なので emoji ZWJ / variation
/// selector / 結合文字を split する可能性がある。emoji 混じりタイトルが実害になる
/// なら `unicode-segmentation` で grapheme cluster 単位に切る。
/// 指定 max_width で wrap し、max_lines 行までに収まる multi-line Galley を返す。
/// 行数オーバー時は本文を binary-search でカットし末尾 `…` を付けて再 layout する。
///
/// 戻り値: `(galley, was_truncated)`。`was_truncated=true` のとき、ホバー時に全文を
/// ツールチップで表示するなどのフォローを呼び出し側で行う。
///
/// jump panel のブックマーク タイトルなど、横幅制限がある一方で長いタイトル全体を
/// 複数行で見せたい用途で使う。1 行だけ truncate したい場合は
/// `layout_truncated_to_width` を使うこと。
pub(super) fn layout_wrapped_with_max_lines(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
    max_lines: usize,
) -> (std::sync::Arc<egui::Galley>, bool) {
    // `max_lines = 0` は「表示しない」契約 (Codex P3 指摘): 空 galley を返す。
    if max_lines == 0 {
        let empty = painter.layout(String::new(), font, color, max_width.max(1.0));
        return (empty, false);
    }
    // 病的に長い title (bulk import で貼り付けた数千〜数万文字) でも UI スレッドの
    // draw path で O(N) を走らせないよう、入力を `MAX_INPUT_CHARS` で頭打ちにする
    // (Codex P2 指摘)。max_lines × 想定 1 行当たり char 数 (≈ 100) より十分多い 1024
    // を上限とする。これ以上は元々 5 行に絶対収まらないので、cap した時点で truncate
    // 確定 (was_truncated=true)。
    const MAX_INPUT_CHARS: usize = 1024;
    let mut input_truncated = false;
    let mut chars: Vec<char> = text.chars().take(MAX_INPUT_CHARS + 1).collect();
    if chars.len() > MAX_INPUT_CHARS {
        chars.truncate(MAX_INPUT_CHARS);
        input_truncated = true;
    }
    let capped_text: String = if input_truncated {
        chars.iter().collect::<String>() + "…"
    } else {
        chars.iter().collect()
    };

    let full = painter.layout(capped_text.clone(), font.clone(), color, max_width.max(1.0));
    if full.rows.len() <= max_lines {
        return (full, input_truncated);
    }
    if chars.is_empty() {
        return (full, input_truncated);
    }
    // 行数超過 → 二分探索で本文を縮めて末尾 `…` を付けて再 layout。bounded ~log N 回。
    let mut lo: usize = 1;
    let mut hi: usize = chars.len();
    let mut best: Option<std::sync::Arc<egui::Galley>> = None;
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let candidate: String = chars[..mid].iter().collect::<String>() + "…";
        let g = painter.layout(candidate, font.clone(), color, max_width.max(1.0));
        if g.rows.len() <= max_lines {
            best = Some(g);
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    match best {
        Some(g) => (g, true),
        None => (full, true), // 1 文字 + `…` でも溢れる極小幅: 諦めて full を返す
    }
}

/// 単一行で max_width を超えたら末尾 `…` で省略する helper。
/// HUD 上部のファイル名 / メタ情報行と、幅が限られた単一行ラベルで使う。
pub(super) fn layout_truncated_to_width(
    painter: &egui::Painter,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    max_width: f32,
    soft_char_cap: usize,
) -> Option<std::sync::Arc<egui::Galley>> {
    if max_width < 1.0 || soft_char_cap == 0 {
        return None;
    }
    // 入力を **単一パス** で soft_char_cap 文字以内に頭打ちにする (Codex P3 反映)。
    // 旧版は `text.chars().count()` で全文走査していたため、1000 文字級タイトルでは
    // 描画パス上で毎フレーム O(N) が残っていた。`by_ref().take()` で N+1 文字目まで
    // 進めて overflowed を判定するので、N 文字未満なら early stop、超えても N+1 文字で
    // 止まる。
    let mut iter = text.chars();
    let chars: Vec<char> = iter.by_ref().take(soft_char_cap).collect();
    let capped_to_cap = iter.next().is_some();
    let initial: String = if capped_to_cap {
        // 頭から soft_char_cap 文字 + `…` で開始 (= 既にこの時点で truncate 表示)。
        let mut s: String = chars.iter().collect();
        s.push('…');
        s
    } else {
        chars.iter().collect()
    };
    let initial_galley = painter.layout_no_wrap(initial, font.clone(), color);
    if initial_galley.size().x <= max_width {
        return Some(initial_galley);
    }
    // 末尾を 1 文字ずつ削って `…` を足し、初めて max_width に収まったものを採用。
    // iterate 対象は capped 状態の文字列 (= 既に soft_char_cap 以下) なので、再 layout
    // 回数は最大 `min(soft_char_cap, total_chars) - 1` 回に bounded (Codex P2)。
    for take in (1..chars.len()).rev() {
        let candidate: String = chars[..take].iter().collect::<String>() + "…";
        let g = painter.layout_no_wrap(candidate, font.clone(), color);
        if g.size().x <= max_width {
            return Some(g);
        }
    }
    // 1 文字 + `…` でも入らない極小幅: `…` 単独で試して、それでも入らないなら諦め。
    let ellipsis = painter.layout_no_wrap("…".to_string(), font.clone(), color);
    if ellipsis.size().x <= max_width {
        Some(ellipsis)
    } else {
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use egui_kittest::kittest::Queryable;

    fn tag_wrap_1095_harness() -> egui_kittest::Harness<'static, Vec<NativeOverlayCommand>> {
        let mut metadata = test_overlay_metadata(
            String::new(),
            Ok(crate::video::spherical_metadata::VideoPanoramaTrigger::Auto),
        );
        metadata.shortcut_tags = (1..=10)
            .map(|index| NativeOverlayTagDef {
                name: format!("tag{index:02}"),
                tag_key: format!("tag{index:02}"),
                count: 0,
                pinned: false,
                last_applied_at: 0,
            })
            .collect::<Vec<_>>()
            .into();
        metadata.current_tags = (1..=10)
            .filter(|index| index % 2 == 0)
            .map(|index| format!("tag{index:02}"))
            .collect();
        crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .with_size(egui::vec2(260.0, 160.0))
            .build_ui_state(
                move |ui, commands| {
                    crate::test_ui::full_viewport_ui(ui, |ui| {
                        crate::os_theme::apply_dark_ui(ui);
                        ui.painter().rect_filled(
                            ui.max_rect(),
                            0.0,
                            egui::Color32::from_rgba_unmultiplied(14, 14, 18, 232),
                        );
                        draw_native_tag_panel(
                            ui,
                            &metadata,
                            &mut false,
                            &mut String::new(),
                            &mut false,
                            &mut false,
                            &mut None,
                            &mut Vec::new(),
                            commands,
                        );
                    });
                },
                Vec::new(),
            )
    }

    fn assert_tag_wrap_1095_layout(harness: &egui_kittest::Harness<'_, Vec<NativeOverlayCommand>>) {
        let rects: Vec<_> = (1..=10)
            .map(|index| harness.get_by_label(&format!("#tag{index:02}")).rect())
            .collect();
        crate::ui_helpers::wrapped_layout_tests::assert_wrapped_rows(
            &rects,
            harness.ctx.content_rect(),
            14.0,
        );
    }

    #[test]
    fn native_tag_panel_1095_wrapped_rows_and_toggle_click() {
        let mut harness = tag_wrap_1095_harness();
        harness.run();
        assert_tag_wrap_1095_layout(&harness);
        harness.get_by_label("#tag10").click();
        harness.run();
        assert_eq!(harness.state().len(), 1);
        assert!(matches!(
            &harness.state()[0],
            NativeOverlayCommand::ToggleTag { name } if name == "tag10"
        ));
    }

    mod gpu_tests {
        #[test]
        fn native_tag_panel_1095_wrapped_snapshot() {
            let mut harness = super::tag_wrap_1095_harness();
            harness.run();
            super::assert_tag_wrap_1095_layout(&harness);
            harness.snapshot("native_tag_panel_1095_wrapped");
        }
    }

    #[test]
    fn chrome_suppression_native_info_close_draws_hit_and_emits_explicit_close() {
        use std::sync::{Arc, Mutex};
        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_for_ui = Arc::clone(&captured);
        let metadata = test_overlay_metadata(
            String::new(),
            Ok(crate::video::spherical_metadata::VideoPanoramaTrigger::Auto),
        );
        let mut picker_open = false;
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1280.0, 720.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();

                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                egui::CentralPanel::default().show(root_ui, |_| {});
                let mut commands = Vec::new();
                draw_native_metadata_panel(
                    ctx,
                    native_metadata_panel_rect(1280.0, 720.0, 0.0),
                    &metadata,
                    &crate::transcript_display::TranscriptSnapshot::default(),
                    &mut picker_open,
                    &mut String::new(),
                    &mut false,
                    &mut None,
                    &mut Vec::new(),
                    &mut false,
                    false,
                    false,
                    &mut commands,
                    true,
                    true,
                    false,
                    None,
                );
                captured_for_ui.lock().unwrap().extend(commands);
            });
        harness.run();
        let close = harness
            .ctx
            .read_response(egui::Id::unique("native_metadata_close"))
            .expect("raw locked/effective unlocked must expose the close hit")
            .rect
            .center();
        harness.hover_at(close);
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: close,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        harness.run();
        let commands = captured.lock().unwrap();
        assert_eq!(
            commands
                .iter()
                .filter(|command| matches!(command, NativeOverlayCommand::CloseInfoPanel))
                .count(),
            1
        );
        assert!(!commands.iter().any(|command| matches!(
            command,
            NativeOverlayCommand::ToggleInfoPanelLock | NativeOverlayCommand::ToggleClickInfoOpen
        )));
    }
    use super::*;

    #[test]
    fn vst_button_pointer_down_up_emits_one_toggle_command() {
        let commands = vst_button_pointer_commands_for_test();
        assert_eq!(commands.len(), 1);
        assert!(matches!(commands[0], NativeOverlayCommand::ToggleVst3Gui));
    }

    pub(crate) fn vst_button_pointer_commands_for_test() -> Vec<NativeOverlayCommand> {
        use std::sync::{Arc, Mutex};

        {
            let captured = Arc::new(Mutex::new((None::<egui::Rect>, Vec::new())));
            let captured_for_ui = Arc::clone(&captured);
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1_200.0, 80.0))
                .build_ui(move |root_ui| {
                    let ctx = &root_ui.ctx().clone();

                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    let mut commands = Vec::new();
                    let mut popup_open = false;
                    let mut popup_rect = None;
                    let layout = draw_native_top_bar(
                        ctx,
                        1_200.0,
                        80.0,
                        0.0,
                        100.0,
                        false,
                        None,
                        None,
                        None,
                        &mut popup_open,
                        &mut popup_rect,
                        &mut false,
                        &mut None,
                        "test-video.mp4",
                        false,
                        true,
                        true,
                        false,
                        crate::settings::FsSidePanelMode::Hover,
                        false,
                        false,
                        false,
                        &mut commands,
                        #[cfg(feature = "test-script")]
                        &mut None,
                        #[cfg(feature = "test-script")]
                        None,
                        #[cfg(feature = "test-script")]
                        &mut None,
                    );
                    *captured_for_ui.lock().unwrap() = (layout.vst_button_rect, commands);
                });
            harness.step();
            let center = captured
                .lock()
                .unwrap()
                .0
                .expect("VST response rect")
                .center();
            harness.hover_at(center);
            for pressed in [true, false] {
                harness.event(egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            harness.step();
            captured.lock().unwrap().1.clone()
        }
    }

    fn test_normal_top_bar_layout(
        width_points: f32,
        pixels_per_point: f32,
        title: &str,
        audio_only: bool,
        vst3_available: bool,
        top_bar_locked: bool,
        dimmed: bool,
        pointer: Option<egui::Pos2>,
    ) -> NativeTopBarLayout {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width_points, 80.0),
            )),
            events: pointer
                .map(|pos| vec![egui::Event::PointerMoved(pos)])
                .unwrap_or_default(),
            ..Default::default()
        };
        if let Some(viewport) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
            viewport.native_pixels_per_point = Some(pixels_per_point);
        }
        let mut layout = None;
        let mut projection_popup_open = false;
        let mut projection_popup_rect = None;
        let mut commands = Vec::new();
        let output = ctx.run_ui(input, |root_ui| {
            let ctx = root_ui.ctx();
            layout = Some(draw_native_top_bar(
                ctx,
                width_points,
                80.0,
                0.0,
                100.0,
                false,
                None,
                None,
                None,
                &mut projection_popup_open,
                &mut projection_popup_rect,
                &mut false,
                &mut None,
                title,
                false,
                vst3_available,
                false,
                audio_only,
                crate::settings::FsSidePanelMode::Hover,
                top_bar_locked,
                false,
                dimmed,
                &mut commands,
                #[cfg(feature = "test-script")]
                &mut None,
                #[cfg(feature = "test-script")]
                None,
                #[cfg(feature = "test-script")]
                &mut None,
            ));
        });
        crate::egui_output::discard_headless_output(output);
        layout.expect("the native top bar must publish its drawn layout")
    }

    fn native_jump_active_row_harness(
        dark: bool,
        strong: bool,
    ) -> egui_kittest::Harness<'static, ()> {
        let entries = vec![
            entry(2.0, NativeOverlayTimelineMarkerKind::Pin, "Pinned frame"),
            entry(
                5.0,
                NativeOverlayTimelineMarkerKind::Bookmark,
                "Opening bookmark",
            ),
            entry(
                20.0,
                NativeOverlayTimelineMarkerKind::Bookmark,
                "Next bookmark",
            ),
            entry(
                0.0,
                NativeOverlayTimelineMarkerKind::Chapter,
                "Opening chapter",
            ),
            entry(
                30.0,
                NativeOverlayTimelineMarkerKind::Chapter,
                "Next chapter",
            ),
        ];
        let metadata = test_overlay_metadata(
            "Jump list selection".into(),
            Ok(crate::video::spherical_metadata::VideoPanoramaTrigger::Auto),
        );
        crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(640.0, 720.0))
            .build_ui_state(
                move |root_ui, _| {
                    crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                        let ctx = root_ui.ctx().clone();
                        crate::os_theme::apply_resolved_with_contrast(
                            &ctx,
                            if dark {
                                crate::os_theme::ResolvedTheme::Dark
                            } else {
                                crate::os_theme::ResolvedTheme::Light
                            },
                            if strong {
                                crate::settings::TextContrast::Strong
                            } else {
                                crate::settings::TextContrast::Standard
                            },
                        );
                        root_ui.painter().rect_filled(
                            ctx.content_rect(),
                            0.0,
                            ctx.global_style().visuals.panel_fill,
                        );
                        let main_color = ctx.global_style().visuals.text_color();
                        crate::os_theme::with_dark_context_style(&ctx, || {
                            draw_native_video_left_panel(
                            &ctx,
                            native_jump_panel_rect(720.0, 64.0), 10.0, 10.0, &entries, &HashMap::new(), None,
                            &mut None, &mut None, &mut NativeVideoLeftPanelTab::Jump,
                            &crate::transcript_display::TranscriptSnapshot::default(),
                            &mut crate::transcript_panel::TranscriptPanelState::default(),
                            &mut NativeVideoAdjustmentTab::ColorTone,
                            &mut crate::creative_lut::VideoAdjustments::default(),
                            &mut crate::settings::VideoScaleFilter::OsDefault, &mut 0, None,
                            &mut crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
                            &super::super::NativeVideoAnime4kStatus::Waiting, &[], &[],
                            &mut Vec::new(), true, false, false, false, None,
                        );
                            draw_native_metadata_panel(
                                &ctx,
                                native_metadata_panel_rect(640.0, 720.0, 64.0),
                                &metadata,
                                &crate::transcript_display::TranscriptSnapshot::default(),
                                &mut false,
                                &mut String::new(),
                                &mut false,
                                &mut None,
                                &mut Vec::new(),
                                &mut false,
                                false,
                                false,
                                &mut Vec::new(),
                                true,
                                false,
                                false,
                                None,
                            );
                        });
                        assert_eq!(ctx.global_style().visuals.dark_mode, dark);
                        assert_eq!(ctx.global_style().visuals.text_color(), main_color);
                    });
                },
                (),
            )
    }

    #[test]
    fn native_jump_active_row_dark() {
        let mut harness = native_jump_active_row_harness(true, false);
        harness.run_steps(8);
        harness.snapshot("native_jump_active_row_dark");
    }

    #[test]
    fn native_jump_active_row_light() {
        let mut harness = native_jump_active_row_harness(false, false);
        harness.run_steps(8);
        harness.snapshot("native_jump_active_row_light");
    }

    #[test]
    fn native_jump_active_row_high_contrast() {
        let mut harness = native_jump_active_row_harness(false, true);
        harness.run_steps(8);
        harness.snapshot("native_jump_active_row_high_contrast");
    }

    fn native_transcript_composite_harness(
        dark: bool,
        missing: bool,
    ) -> egui_kittest::Harness<'static, crate::transcript_panel::TranscriptPanelState> {
        use crate::transcript_display::{TranscriptDataState, TranscriptSnapshot};
        let snapshot = if missing {
            TranscriptSnapshot {
                key: "test-video".into(),
                ..Default::default()
            }
        } else {
            TranscriptSnapshot {
                key:"test-video".into(),state:TranscriptDataState::Available,
                segments:Arc::new(vec![
                    (1000,4000,"今日の予定について、日本語で順番に説明します。長い文章もパネルの幅に合わせて折り返して表示します。".into()),
                    (5000,9000,"次は、動画の文字起こしから聞きたい場所へ移動します。".into()),
                    (10000,14000,"行の時刻を押すと、その言葉の少し前から再生します。".into()),
                ]),
                used_audio_stream:Some(1),applied_audio_stream:Some(2),
                ..Default::default()
            }
        };
        let metadata = test_overlay_metadata(
            "文字起こしの表示例".into(),
            Ok(crate::video::spherical_metadata::VideoPanoramaTrigger::Auto),
        );
        crate::test_ui::builder().with_context_setup(crate::ui_fonts::configure_fonts).with_size(egui::vec2(640.0,650.0)).build_ui_state(move |root_ui,state| {
            crate::test_ui::full_viewport_ui(root_ui,|root_ui| {
                let ctx = root_ui.ctx().clone();
                crate::os_theme::apply_resolved(&ctx,if dark {crate::os_theme::ResolvedTheme::Dark} else {crate::os_theme::ResolvedTheme::Light});
                root_ui.painter().rect_filled(ctx.content_rect(),0.0,ctx.global_style().visuals.panel_fill);
                let main_text_color = ctx.global_style().visuals.text_color();
                // native の独立した暗色 Context を、実 window を作らず同じ描画関数で再現する。
                crate::os_theme::with_dark_context_style(&ctx,|| {
                    draw_native_video_left_panel(&ctx,
                        native_jump_panel_rect(650.0,64.0),1.5,1.5,&[],&HashMap::new(),None,&mut None,&mut None,
                        &mut NativeVideoLeftPanelTab::Transcript,&snapshot,state,&mut NativeVideoAdjustmentTab::ColorTone,
                        &mut crate::creative_lut::VideoAdjustments::default(),&mut crate::settings::VideoScaleFilter::OsDefault,
                        &mut 0,None,&mut crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
                        &super::super::NativeVideoAnime4kStatus::Waiting,&[],&[],&mut Vec::new(),true, false, false, false,None);
                    draw_native_metadata_panel(&ctx,
                        native_metadata_panel_rect(640.0,650.0,64.0),&metadata,&snapshot,&mut false,&mut String::new(),
                        &mut false,&mut None,&mut Vec::new(),&mut false,false,false,&mut Vec::new(),true,false,false,None);
                });
                assert_eq!(ctx.global_style().visuals.dark_mode,dark,"native の暗色設定を main へ漏らさない");
                assert_eq!(ctx.global_style().visuals.text_color(),main_text_color);
            });
        },crate::transcript_panel::TranscriptPanelState::default())
    }

    #[test]
    fn native_transcript_panels_dark_snapshot() {
        let mut harness = native_transcript_composite_harness(true, false);
        harness.run_steps(8);
        harness.snapshot("native_transcript_panels_dark");
    }

    #[test]
    fn native_transcript_panels_light_snapshot() {
        let mut harness = native_transcript_composite_harness(false, false);
        harness.run_steps(8);
        harness.snapshot("native_transcript_panels_light");
    }

    #[test]
    fn native_transcript_missing_composite_keeps_tab_notice_and_right_summary_visible() {
        use egui_kittest::kittest::Queryable;
        for dark in [true, false] {
            let mut harness = native_transcript_composite_harness(dark, true);
            harness.run_steps(6);
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 650.0));
            assert!(
                bounds.contains_rect(
                    harness
                        .get_by_role_and_label(egui::accesskit::Role::Button, "文字起こし")
                        .rect()
                )
            );
            let notice = harness
                .get_by_label("文字起こしはまだありません。一覧の右クリックで作れます")
                .rect();
            assert!(bounds.contains_rect(notice));
            assert!(notice.right() <= 320.0);
            let right_summary = harness
                .get_all_by_label("なし")
                .map(|node| node.rect())
                .find(|rect| rect.left() >= 320.0)
                .expect("右パネルに文字起こしの状態を出す");
            assert!(bounds.contains_rect(right_summary));
        }
    }

    fn test_overlay_metadata(
        title: String,
        panorama_detection: Result<
            crate::video::spherical_metadata::VideoPanoramaTrigger,
            crate::video::spherical_metadata::VideoPanoramaRejection,
        >,
    ) -> NativeOverlayMetadata {
        NativeOverlayMetadata {
            audio_effects: Default::default(),
            audio_output_status: "出力: 共有 / テスト機器 / 48 kHz 32 bit float".into(),
            item_key: "test-video".to_owned(),
            file_name: "test-video.mp4".to_owned(),
            title: Some(title),
            artist: None,
            original_url: None,
            description: None,
            probe_info_available: true,
            rating: 0,
            current_tags: Vec::new(),
            shortcut_tags: Arc::<[NativeOverlayTagDef]>::from([]),
            tag_choices: Arc::<[NativeOverlayTagDef]>::from([]),
            width: 1920,
            height: 1080,
            duration_secs: 100.0,
            video_codec: "h264".to_owned(),
            video_decoder: "test".to_owned(),
            audio_codec: Some("aac".to_owned()),
            audio_bit_rate_bps: 192_000,
            audio_track_rows: Vec::new(),
            audio_track_count: 0,
            opened_audio_stream_index: None,
            avg_fps: 23.976,
            bit_rate_bps: 4_000_000,
            chapter_count: 0,
            hw_decode_active: true,
            gpu_path_active: true,
            d3d11va_supported: true,
            deinterlace_mode: crate::settings::VideoDeinterlaceMode::Auto,
            deinterlace_manual: false,
            detached_viewer_on: false,
            display_mirror_on: false,
            last_present_path: crate::video::decoder::PresentPathSnapshot::Gpu,
            deinterlace_status: crate::video::decoder::DeinterlaceStatusSnapshot::Inactive,
            interlace_detected: false,
            touch_video_chrome_learned: true,
            panorama_detection: Some(panorama_detection),
            shortcuts: NativeOverlayShortcutLabels::default(),
            shortcut_help: Arc::new(NativeOverlayShortcutHelp::default()),
        }
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn native_top_panorama_observer_captures_the_actual_response_immediately() {
        fn observe(
            metadata: Option<&NativeOverlayMetadata>,
        ) -> crate::video::native_ui_smoke::NativeUiSmokeControlObservation {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1_200.0, 80.0),
                )),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(1.5);
            let mut observation = None;
            let mut popup_open = false;
            let mut popup_rect = None;
            let mut commands = Vec::new();
            for frame in 0..2 {
                let output = ctx.run_ui(input.clone(), |root_ui| {
                    let ctx = root_ui.ctx();
                    let _ = draw_native_top_bar(
                        ctx,
                        1_200.0,
                        80.0,
                        0.0,
                        100.0,
                        false,
                        metadata,
                        None,
                        None,
                        &mut popup_open,
                        &mut popup_rect,
                        &mut false,
                        &mut None,
                        "test-video.mp4",
                        false,
                        false,
                        false,
                        false,
                        crate::settings::FsSidePanelMode::Hover,
                        false,
                        false,
                        false,
                        &mut commands,
                        &mut observation,
                        None,
                        &mut None,
                    );
                });
                crate::egui_output::discard_headless_output(output);
                if frame == 0 {
                    assert!(
                        !observation.as_ref().unwrap().enabled,
                        "sizing pass is not interactive"
                    );
                }
            }
            observation.expect("native_top_panorama response observation")
        }

        let disabled = observe(None);
        assert!(!disabled.enabled);
        assert!(!disabled.sense.senses_click());
        assert_eq!(disabled.rect, disabled.interact_rect);
        assert!(disabled.clip_rect.contains(disabled.rect.center()));
        assert_eq!(disabled.layer_id.order, egui::Order::Foreground);

        let metadata = test_overlay_metadata(
            "test".to_string(),
            Err(crate::video::spherical_metadata::VideoPanoramaRejection::NotPanoramic),
        );
        let enabled = observe(Some(&metadata));
        assert!(enabled.enabled);
        assert!(enabled.sense.senses_click());
        assert_eq!(enabled.rect.size(), egui::vec2(28.0, 28.0));
        assert_eq!(enabled.rect, enabled.interact_rect);
        assert!(enabled.clip_rect.contains(enabled.rect.center()));
        assert_eq!(enabled.layer_id.order, egui::Order::Foreground);
    }

    #[cfg(feature = "test-script")]
    #[test]
    fn native_top_panorama_click_attributes_only_its_exact_response_command_index() {
        use std::sync::{Arc, Mutex};

        let metadata = test_overlay_metadata(
            "test".to_string(),
            Err(crate::video::spherical_metadata::VideoPanoramaRejection::NotPanoramic),
        );
        let metadata_state = Arc::new(Mutex::new(Some(metadata)));
        let message_metadata = crate::video::native_ui_smoke::NativeUiSmokeMessageMetadata {
            token: 0x4455,
            receiver_hwnd: 0x200,
            receiver_process_id: 17,
            receiver_thread_id: 18,
        };
        let captured = Arc::new(Mutex::new((
            Vec::<NativeOverlayCommand>::new(),
            None::<crate::video::native_presenter::NativeUiSmokeCommandAttribution>,
            None::<crate::video::native_ui_smoke::NativeUiSmokeControlObservation>,
        )));
        let captured_for_ui = Arc::clone(&captured);
        let metadata_for_ui = Arc::clone(&metadata_state);
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(1_200.0, 80.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();

                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                let mut commands = vec![NativeOverlayCommand::TogglePanorama];
                let mut observation = None;
                let mut attribution = None;
                let mut popup_open = false;
                let mut popup_rect = None;
                let metadata = metadata_for_ui.lock().unwrap().clone();
                let _ = draw_native_top_bar(
                    ctx,
                    1_200.0,
                    80.0,
                    0.0,
                    100.0,
                    false,
                    metadata.as_ref(),
                    None,
                    None,
                    &mut popup_open,
                    &mut popup_rect,
                    &mut false,
                    &mut None,
                    "test-video.mp4",
                    false,
                    false,
                    false,
                    false,
                    crate::settings::FsSidePanelMode::Hover,
                    false,
                    false,
                    false,
                    &mut commands,
                    &mut observation,
                    Some(message_metadata),
                    &mut attribution,
                );
                *captured_for_ui.lock().unwrap() = (commands, attribution, observation);
            });
        harness.step();
        let center = captured
            .lock()
            .unwrap()
            .2
            .expect("actual native_top_panorama Response")
            .rect
            .center();
        harness.hover_at(center);
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        harness.step();
        {
            let captured = captured.lock().unwrap();
            assert_eq!(captured.0.len(), 2);
            assert!(
                captured
                    .0
                    .iter()
                    .all(|command| matches!(command, NativeOverlayCommand::TogglePanorama))
            );
            assert_eq!(
                captured.1,
                Some(
                    crate::video::native_presenter::NativeUiSmokeCommandAttribution {
                        command_index: 1,
                        metadata: message_metadata,
                    }
                )
            );
        }

        harness.run();
        assert_eq!(
            captured.lock().unwrap().1,
            None,
            "tag metadata must not attach to an unrelated later frame without Response.clicked()"
        );

        *metadata_state.lock().unwrap() = None;
        harness.step();
        let center = captured
            .lock()
            .unwrap()
            .2
            .expect("disabled native_top_panorama Response")
            .rect
            .center();
        harness.hover_at(center);
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        harness.step();
        let captured = captured.lock().unwrap();
        assert_eq!(captured.0.len(), 1);
        assert!(matches!(
            captured.0.first(),
            Some(NativeOverlayCommand::TogglePanorama)
        ));
        assert_eq!(
            captured.1, None,
            "a disabled Response must not produce or inherit button attribution"
        );
    }

    fn test_conditional_top_bar_layout(
        metadata: &NativeOverlayMetadata,
        panorama_pose: Option<crate::panorama::PanoPose>,
        video_zoom_scale: Option<f32>,
    ) -> NativeTopBarLayout {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut layout = None;
        let mut projection_popup_open = false;
        let mut projection_popup_rect = None;
        let mut commands = Vec::new();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1_200.0, 80.0),
                )),
                ..Default::default()
            },
            |root_ui| {
                let ctx = root_ui.ctx();
                layout = Some(draw_native_top_bar(
                    ctx,
                    1_200.0,
                    80.0,
                    0.0,
                    metadata.duration_secs,
                    false,
                    Some(metadata),
                    panorama_pose,
                    video_zoom_scale,
                    &mut projection_popup_open,
                    &mut projection_popup_rect,
                    &mut false,
                    &mut None,
                    &metadata.file_name,
                    false,
                    true,
                    false,
                    false,
                    crate::settings::FsSidePanelMode::Hover,
                    false,
                    false,
                    false,
                    &mut commands,
                    #[cfg(feature = "test-script")]
                    &mut None,
                    #[cfg(feature = "test-script")]
                    None,
                    #[cfg(feature = "test-script")]
                    &mut None,
                ));
            },
        );
        crate::egui_output::discard_headless_output(output);
        layout.expect("conditional native top bar must publish its drawn layout")
    }

    fn assert_top_bar_text_clears_controls(layout: &NativeTopBarLayout) {
        let controls = layout
            .controls_rect
            .expect("every native top bar route has at least one control");
        assert!(
            layout.text_rect.max.x <= controls.min.x - NATIVE_TOP_BAR_TEXT_RIGHT_GAP + 0.01,
            "text reservation {:?} overlaps controls {:?}",
            layout.text_rect,
            controls
        );
        for text in [layout.title_rect, layout.subtitle_rect]
            .into_iter()
            .flatten()
        {
            assert!(
                text.max.x <= layout.text_rect.max.x + 0.01,
                "drawn text {:?} escapes reservation {:?}",
                text,
                layout.text_rect
            );
        }
    }

    #[test]
    fn native_top_bar_long_title_is_ellipsized_before_actual_video_controls() {
        // 88 文字未満でも CJK の実幅ではボタン列へ届く、報告と同型の入力。
        let title = "【配信クリップ】魔法の姉妹ルルットリリィ・ライブシーン".repeat(3);
        assert!(title.chars().count() < 88);
        let layout =
            test_normal_top_bar_layout(1_444.0, 1.0, &title, false, true, false, false, None);

        assert_top_bar_text_clears_controls(&layout);
        let drawn = layout.title_galley.as_ref().expect("title remains visible");
        assert_ne!(drawn.text(), title);
        assert!(drawn.text().ends_with('…'));
    }

    #[test]
    fn native_top_bar_short_text_keeps_content_and_alignment() {
        let layout = test_normal_top_bar_layout(
            1_444.0,
            1.0,
            "short-video.mp4",
            false,
            true,
            false,
            false,
            None,
        );

        assert_top_bar_text_clears_controls(&layout);
        assert_eq!(
            layout.title_galley.as_ref().unwrap().text(),
            "short-video.mp4"
        );
        assert_eq!(
            layout.subtitle_galley.as_ref().unwrap().text(),
            format!(
                "{} / {}",
                format_overlay_time(0.0),
                format_overlay_time(100.0)
            )
        );
        assert_eq!(layout.title_rect.unwrap().min.x, NATIVE_TOP_BAR_TEXT_LEFT);
        assert!((layout.title_rect.unwrap().center().y - 20.0).abs() < 0.01);
        assert!((layout.subtitle_rect.unwrap().center().y - 39.0).abs() < 0.01);
    }

    #[test]
    fn native_top_bar_narrow_width_drops_only_text_and_preserves_control_response_extent() {
        let wide = test_normal_top_bar_layout(
            1_444.0,
            1.0,
            "short-video.mp4",
            false,
            true,
            false,
            false,
            None,
        );
        let narrow = test_normal_top_bar_layout(
            300.0,
            1.0,
            "short-video.mp4",
            false,
            true,
            false,
            false,
            None,
        );

        assert_eq!(narrow.text_rect.width(), 0.0);
        assert!(narrow.title_rect.is_none());
        assert!(narrow.subtitle_rect.is_none());
        assert_eq!(
            narrow.controls_rect.unwrap().size(),
            wide.controls_rect.unwrap().size(),
            "title starvation must not hide or shrink any response rect"
        );
        assert_eq!(narrow.controls_rect.unwrap().max.x, 300.0 - 12.0);
    }

    #[test]
    fn native_top_bar_text_and_controls_remain_separate_across_dpi_scales() {
        let physical_width = 1_440.0;
        for pixels_per_point in [1.0_f32, 1.25, 1.5, 2.0] {
            let width_points = physical_width / pixels_per_point;
            let layout = test_normal_top_bar_layout(
                width_points,
                pixels_per_point,
                &"長い動画ファイル名".repeat(12),
                false,
                true,
                false,
                false,
                None,
            );
            assert_top_bar_text_clears_controls(&layout);
            let text_right_px = layout.text_rect.max.x * pixels_per_point;
            let controls_left_px = layout.controls_rect.unwrap().min.x * pixels_per_point;
            assert!(
                text_right_px
                    <= controls_left_px - NATIVE_TOP_BAR_TEXT_RIGHT_GAP * pixels_per_point + 0.01
            );
        }
    }

    #[test]
    fn native_top_bar_locked_dimmed_and_hovered_keep_the_same_layout() {
        let baseline =
            test_normal_top_bar_layout(1_200.0, 1.0, "video.mp4", false, true, false, false, None);
        let hovered_locked = test_normal_top_bar_layout(
            1_200.0,
            1.0,
            "video.mp4",
            false,
            true,
            true,
            false,
            Some(egui::pos2(1_174.0, 27.0)),
        );
        let dimmed =
            test_normal_top_bar_layout(1_200.0, 1.0, "video.mp4", false, true, false, true, None);

        for layout in [&hovered_locked, &dimmed] {
            assert_eq!(layout.controls_rect, baseline.controls_rect);
            assert_eq!(layout.text_rect, baseline.text_rect);
            assert_eq!(layout.title_rect, baseline.title_rect);
            assert_eq!(layout.subtitle_rect, baseline.subtitle_rect);
        }
    }

    #[test]
    fn native_top_bar_active_panorama_and_video_zoom_reserve_every_conditional_control() {
        let long_title = "条件付きコントロールでも重ならない長い動画タイトル".repeat(8);
        let panorama_metadata = test_overlay_metadata(
            long_title.clone(),
            Ok(crate::video::spherical_metadata::VideoPanoramaTrigger::Auto),
        );
        let panorama = test_conditional_top_bar_layout(
            &panorama_metadata,
            Some(crate::panorama::PanoPose::new(
                0.0,
                0.0,
                crate::panorama::FOV_DEFAULT,
                crate::panorama::PanoProjection::Perspective,
            )),
            None,
        );
        let zoom_metadata = test_overlay_metadata(
            long_title,
            Err(crate::video::spherical_metadata::VideoPanoramaRejection::NotPanoramic),
        );
        let zoom = test_conditional_top_bar_layout(&zoom_metadata, None, Some(1.5));

        for layout in [&panorama, &zoom] {
            assert_top_bar_text_clears_controls(layout);
            assert!(layout.title_galley.as_ref().unwrap().text().ends_with('…'));
        }
        // Baseline video row is 352pt wide. Panorama adds projection + reset (72pt),
        // while zoom adds reset (36pt) + its 48pt readout and two 8pt gaps (92pt).
        assert_eq!(panorama.controls_rect.unwrap().width(), 424.0);
        assert_eq!(zoom.controls_rect.unwrap().width(), 444.0);
    }

    #[test]
    fn native_cvd_tile_header_reservation_clears_controls_and_text() {
        for width in [640.0, 1093.0] {
            for pixels_per_point in [1.0, 1.5] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 614.0),
                    )),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(pixels_per_point);
                let text = crate::cvd_sim::label(crate::cvd_sim::CvdSimKind::Deutan, 100);
                let tiles = NativeOverlayTileOverlay::preparing_with_filename(
                    "長い動画タイトル".repeat(30),
                );
                let mut commands = Vec::new();
                let mut layout = None;
                let mut indicator = None;
                for frame in 0..5 {
                    let mut input = input.clone();
                    if matches!(frame, 2 | 3) {
                        let pos = egui::pos2(300.0, 350.0);
                        input.events = vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed: frame == 2,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ];
                    }
                    let output = ctx.run_ui(input, |root_ui| {
                    let ctx = root_ui.ctx();
                    draw_native_tile_overlay(
                        ctx, width, 614.0, &tiles, &HashMap::new(), &mut commands,
                    );
                    let top = draw_native_top_bar_tile(
                        ctx,
                        width,
                        None,
                        &tiles,
                        Some(&text),
                        false,
                        &mut commands,
                    );
                    let free = top.cvd_indicator_free.expect("CVD reserves header space");
                    let popup = egui::Area::new(egui::Id::unique("native_cvd_tile_test_popup"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(egui::pos2(24.0, 80.0))
                        .show(ctx, |ui| { ui.label("popup"); });
                    let window = egui::Area::new(egui::Id::unique("native_cvd_tile_test_window"))
                        .order(egui::Order::Middle)
                        .fixed_pos(egui::pos2(24.0, 130.0))
                        .show(ctx, |ui| { ui.label("window"); });
                    let mut placement = crate::cvd_sim::IndicatorLayout {
                        free,
                        obstacles: Vec::new(),
                    };
                    crate::cvd_sim::collect_floating_indicator_obstacles(ctx, &mut placement);
                    if frame >= 2 {
                        assert!(placement.obstacles.contains(&popup.response.rect));
                        assert!(placement.obstacles.contains(&window.response.rect),
                            "Middle UI without a surface declaration remains an obstacle");
                        assert!(!placement.obstacles.contains(&top.painted_rect.unwrap()),
                            "the real header owner declares its surface instead of excluding all Middle UI");
                    }
                    indicator = crate::cvd_sim::paint_indicator_label(
                        ctx,
                        &text,
                        &crate::cvd_sim::short_label(&text),
                        &placement,
                    );
                    layout = Some(top);
                });
                    crate::egui_output::discard_headless_output(output);
                }
                let header = ctx
                    .read_response(egui::Id::unique("native_tile_top_close"))
                    .expect("the real tile header close control is drawn")
                    .layer_id;
                let grid = ctx
                    .read_response(egui::Id::unique("native_video_tile_overlay_bg"))
                    .expect("the real tile grid background is drawn")
                    .layer_id;
                assert_eq!(header.order, egui::Order::Middle);
                assert_eq!(grid.order, egui::Order::Background);
                assert!(
                    grid.order < header.order && header.order < egui::Order::Foreground,
                    "clicking the grid keeps header above it and floating popups above the header"
                );
                let layout = layout.unwrap();
                let indicator = indicator.expect("CVD fits the header reservation");
                assert!(!indicator.intersects(layout.controls_rect.unwrap().expand(5.0)));
                assert!(layout.title_rect.is_some(), "the title remains visible");
                assert!(
                    layout.subtitle_rect.is_some(),
                    "the progress line remains visible"
                );
                for rect in [layout.title_rect, layout.subtitle_rect]
                    .into_iter()
                    .flatten()
                {
                    assert!(!indicator.intersects(rect.expand(5.0)));
                }
                assert!(
                    indicator.bottom() < 53.0,
                    "the existing tile grid is not moved"
                );
                assert!(commands.is_empty());
            }
        }
    }

    #[test]
    fn native_top_bar_audio_tile_and_navigation_use_their_actual_control_extents() {
        let long_title = "長い動画ファイル名とタイトル".repeat(12);
        let audio =
            test_normal_top_bar_layout(900.0, 1.0, &long_title, true, true, false, false, None);

        let tile_ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&tile_ctx);
        let mut tile_layout = None;
        let mut tile_commands = Vec::new();
        let tile_state = NativeOverlayTileOverlay::preparing_with_filename(long_title.clone());
        let tile_output = tile_ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 80.0),
                )),
                ..Default::default()
            },
            |root_ui| {
                let ctx = root_ui.ctx();
                tile_layout = Some(draw_native_top_bar_tile(
                    ctx,
                    900.0,
                    None,
                    &tile_state,
                    None,
                    false,
                    &mut tile_commands,
                ));
            },
        );
        crate::egui_output::discard_headless_output(tile_output);
        let tile = tile_layout.unwrap();

        let preview_ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&preview_ctx);
        let mut preview_layout = None;
        let mut preview_commands = Vec::new();
        let preview = NativeOverlayNavigationPreview {
            file_name: long_title,
            subtitle: "次の動画を準備中".to_owned(),
            thumbnail: None,
        };
        let output = preview_ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(900.0, 80.0),
                )),
                ..Default::default()
            },
            |root_ui| {
                let ctx = root_ui.ctx();
                preview_layout = Some(draw_native_navigation_preview(
                    ctx,
                    900.0,
                    80.0,
                    egui::Rect::from_min_size(
                        egui::pos2(0.0, crate::video::native_presenter::HUD_TOP_HEIGHT),
                        egui::vec2(900.0, 80.0 - crate::video::native_presenter::HUD_TOP_HEIGHT),
                    ),
                    &preview,
                    None,
                    &mut preview_commands,
                ));
            },
        );
        crate::egui_output::discard_headless_output(output);
        let preview = preview_layout.unwrap();

        for layout in [&audio, &tile, &preview] {
            assert!(layout.more_button_rect.is_none());
            assert_top_bar_text_clears_controls(layout);
            assert!(layout.title_galley.as_ref().unwrap().text().ends_with('…'));
        }
        assert_eq!(audio.controls_rect.unwrap().width(), 208.0);
        assert_eq!(tile.controls_rect.unwrap().width(), 100.0);
        assert_eq!(preview.controls_rect.unwrap().width(), 28.0);
    }

    #[test]
    fn native_top_bar_long_title_snapshot() {
        let mut fonts_ready = false;
        let title = "【配信クリップ】魔法の姉妹ルルットリリィ・ライブシーン".repeat(3);
        let mut projection_popup_open = false;
        let mut projection_popup_rect = None;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(720.0, 64.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();

                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |_| {});
                    let mut commands = Vec::new();
                    let _ = draw_native_top_bar(
                        ctx,
                        720.0,
                        64.0,
                        71.0,
                        100.0,
                        false,
                        None,
                        None,
                        None,
                        &mut projection_popup_open,
                        &mut projection_popup_rect,
                        &mut false,
                        &mut None,
                        &title,
                        false,
                        true,
                        false,
                        false,
                        crate::settings::FsSidePanelMode::Hover,
                        false,
                        false,
                        false,
                        &mut commands,
                        #[cfg(feature = "test-script")]
                        &mut None,
                        #[cfg(feature = "test-script")]
                        None,
                        #[cfg(feature = "test-script")]
                        &mut None,
                    );
                });
            });
        harness.run();
        harness.snapshot("native_video_top_bar_long_title");
    }

    #[test]
    fn native_bar_lock_button_click_emits_the_selected_toggle_command() {
        use std::sync::{Arc, Mutex};

        let captured = Arc::new(Mutex::new(Vec::new()));
        let captured_for_ui = Arc::clone(&captured);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(80.0, 80.0))
            .build_ui(move |root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let painter = ui.painter().clone();
                    let mut commands = Vec::new();
                    draw_native_bar_lock_button(
                        ui,
                        &painter,
                        egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(28.0, 28.0)),
                        "native_bar_lock_click_test",
                        false,
                        "シークバーを固定表示",
                        crate::video::NativeVideoBar::Seek,
                        &mut commands,
                    );
                    captured_for_ui.lock().unwrap().extend(commands);
                });
            });
        harness.run();
        let center = egui::pos2(24.0, 24.0);
        harness.hover_at(center);
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton {
                pos: center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        harness.run();

        assert!(captured.lock().unwrap().iter().any(|command| matches!(
            command,
            NativeOverlayCommand::ToggleBarLock {
                bar: crate::video::NativeVideoBar::Seek
            }
        )));
    }

    fn snapshot_video_adjustment_panel(
        name: &str,
        adjustment_tab: NativeVideoAdjustmentTab,
        mut adjustments: crate::creative_lut::VideoAdjustments,
        creative_luts: Vec<crate::creative_lut::CreativeLutChoice>,
        initial_scale_filter: crate::settings::VideoScaleFilter,
        initial_downscale_smoothing_percent: u32,
        scale_outside_note: Option<String>,
    ) {
        let mut fonts_ready = false;
        let mut panel_tab = NativeVideoLeftPanelTab::Adjustment;
        let mut adjustment_tab = adjustment_tab;
        let mut bookmark_title_edit = None;
        let mut bulk_bookmark_dialog = None;
        let entries = Vec::new();
        let jump_texture_ids = HashMap::new();
        let preset_slots = vec![None; 10];
        let mut scale_filter = initial_scale_filter;
        let mut downscale_smoothing_percent = initial_downscale_smoothing_percent;
        let mut anime4k_budget = crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default();
        let anime4k_status = crate::video::native_presenter::NativeVideoAnime4kStatus::Active {
            variant: crate::video::anime4k_policy::VideoAnime4kVariant::Large,
            predicted_us: 6_200,
            budget_us: Some(16_700),
        };
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(340.0, 650.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();

                    crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |_| {});
                    let mut commands = Vec::new();
                    draw_native_video_left_panel(
                        ctx,
                        native_jump_panel_rect(
                            650.0,
                            crate::video::native_presenter::HUD_BOTTOM_HEIGHT,
                        ),
                        0.0,
                        0.0,
                        &entries,
                        &jump_texture_ids,
                        None,
                        &mut bookmark_title_edit,
                        &mut bulk_bookmark_dialog,
                        &mut panel_tab,
                        &crate::transcript_display::TranscriptSnapshot::default(),
                        &mut crate::transcript_panel::TranscriptPanelState::default(),
                        &mut adjustment_tab,
                        &mut adjustments,
                        &mut scale_filter,
                        &mut downscale_smoothing_percent,
                        scale_outside_note.as_deref(),
                        &mut anime4k_budget,
                        &anime4k_status,
                        &preset_slots,
                        &creative_luts,
                        &mut commands,
                        false,
                        false,
                        false,
                        false,
                        None,
                    );
                });
            });

        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn native_video_adjustment_tone_panel_snapshot() {
        snapshot_video_adjustment_panel(
            "native_video_adjustment_tone_panel",
            NativeVideoAdjustmentTab::ColorTone,
            crate::creative_lut::VideoAdjustments {
                brightness: 18.0,
                saturation: 12.0,
                ..Default::default()
            },
            Vec::new(),
            crate::settings::VideoScaleFilter::OsDefault,
            0,
            None,
        );
    }

    #[test]
    fn native_video_adjustment_lut_panel_snapshot() {
        let lut_id = uuid::Uuid::from_u128(1);
        snapshot_video_adjustment_panel(
            "native_video_adjustment_lut_panel",
            NativeVideoAdjustmentTab::Filter,
            crate::creative_lut::VideoAdjustments {
                creative_lut: crate::creative_lut::CreativeLutSelection {
                    id: Some(lut_id),
                    strength: 0.75,
                },
                ..Default::default()
            },
            vec![crate::creative_lut::CreativeLutChoice {
                id: lut_id,
                name: "ウォームフィルム".to_string(),
                path: "組み込みプリセット".to_string(),
                builtin: true,
                loaded: true,
                error: None,
            }],
            crate::settings::VideoScaleFilter::Sharp,
            35,
            Some(crate::ui_helpers::processing_size_outside_note_for(
                "動画",
                "長辺 8192px 以下・総画素数 16777216px 以下",
            )),
        );
    }

    #[test]
    fn native_video_adjustment_anime4k_panel_snapshot() {
        snapshot_video_adjustment_panel(
            "native_video_adjustment_anime4k_panel",
            NativeVideoAdjustmentTab::Filter,
            crate::creative_lut::VideoAdjustments::default(),
            Vec::new(),
            crate::settings::VideoScaleFilter::Anime,
            0,
            None,
        );
    }

    /// Snapshot シナリオで使う `NativeOverlayJumpEntry` を最小フィールドだけで組み立てる。
    /// thumbnail は None (= 表示しないテスト)、bookmark_id も None (= 任意)。
    fn entry(
        pts: f64,
        kind: NativeOverlayTimelineMarkerKind,
        title: &str,
    ) -> NativeOverlayJumpEntry {
        NativeOverlayJumpEntry {
            pts_secs: pts,
            kind,
            title: Some(title.to_string()),
            bookmark_id: None,
            thumbnail: None,
        }
    }

    /// 通常 case: チャプター/ブックマーク混在で、現在位置 30 秒の直前にあるのは
    /// 25 秒の Chapter (= pts 最大)。
    #[test]
    fn active_jump_row_keeps_text_positions_and_row_geometry() {
        fn render(active: bool, thumbnail: bool) -> (egui::Rect, Vec<egui::Pos2>, usize) {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut geometry = egui::Rect::NOTHING;
            let mut selection_fills = 0;
            let output = ctx.run_ui(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                ..Default::default()
            }, |ui| {
                crate::os_theme::apply_dark_ui(ui);
                draw_native_jump_row(ui, 0,
                    &entry(10.0, NativeOverlayTimelineMarkerKind::Bookmark, "A long bookmark title that wraps across several lines without moving the row"),
                    "00:10", active, thumbnail, &HashMap::new(), &mut None, &mut Vec::new());
                geometry = ui.min_rect();
            });
            let selection_color =
                crate::os_theme::dark_visuals(crate::settings::TextContrast::Standard)
                    .selection
                    .bg_fill;
            let text_positions = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) => Some(text.pos),
                    egui::Shape::Rect(rect) => {
                        if rect.fill == selection_color {
                            selection_fills += 1;
                        }
                        None
                    }
                    _ => None,
                })
                .collect();
            crate::egui_output::discard_headless_output(output);
            (geometry, text_positions, selection_fills)
        }
        for thumbnail in [true, false] {
            let inactive = render(false, thumbnail);
            let active = render(true, thumbnail);
            assert_eq!(inactive.0, active.0);
            assert_eq!(inactive.1, active.1);
            assert!(!active.1.is_empty());
            assert_eq!(inactive.2, 0);
            assert_eq!(active.2, 1);
        }
    }

    #[test]
    fn active_jump_rows_track_independent_intervals_and_exact_boundaries() {
        use NativeOverlayTimelineMarkerKind::{Bookmark, Chapter, Pin};
        // Intentionally mixed and unsorted: selection depends on time, not section order.
        let entries = vec![
            entry(20.0, Bookmark, "B2"),
            entry(5.0, Chapter, "C1"),
            entry(10.0, Bookmark, "B1"),
            entry(15.0, Chapter, "C2"),
            entry(25.0, Pin, "Pin"),
        ];
        for (position, bookmark, chapter) in [
            (0.0, None, None),
            (5.0, None, Some(1)),
            (9.9997, None, Some(1)),
            (10.0, Some(2), Some(1)),
            (14.9997, Some(2), Some(1)),
            (15.0, Some(2), Some(3)),
            (20.0, Some(0), Some(3)),
            (100.0, Some(0), Some(3)),
        ] {
            assert_eq!(find_active_jump_row(&entries, position, Bookmark), bookmark);
            assert_eq!(find_active_jump_row(&entries, position, Chapter), chapter);
            assert_eq!(find_active_jump_row(&entries, position, Pin), None);
        }
        assert!(find_active_jump_row(&[], 10.0, Bookmark).is_none());
        assert!(find_active_jump_row(&entries[4..], 100.0, Chapter).is_none());
    }

    #[test]
    fn active_jump_rows_select_one_tied_entry_per_kind() {
        use NativeOverlayTimelineMarkerKind::{Bookmark, Chapter};
        let entries = vec![
            entry(10.0, Bookmark, "B1"),
            entry(10.0, Chapter, "C1"),
            entry(10.0, Bookmark, "B2"),
            entry(10.0, Chapter, "C2"),
        ];
        assert_eq!(find_active_jump_row(&entries, 10.0, Bookmark), Some(2));
        assert_eq!(find_active_jump_row(&entries, 10.0, Chapter), Some(3));
    }

    #[test]
    fn active_jump_rows_and_now_playing_use_requested_position_during_preroll() {
        use NativeOverlayTimelineMarkerKind::{Bookmark, Chapter};
        let entries = vec![
            entry(0.0, Bookmark, "B1"),
            entry(10.0, Bookmark, "B2"),
            entry(0.0, Chapter, "C1"),
            entry(10.0, Chapter, "C2"),
        ];
        let clock =
            crate::video::clock::AvClock::new(1.0, Arc::new(std::sync::atomic::AtomicU64::new(0)));
        clock.set_paused_position(9.9997);
        clock.request_seek(9.9997);
        let state = crate::video::UserSeekCoalesceState {
            last_issued: Some(crate::video::IssuedUserSeek {
                target_secs: 10.0,
                serial: clock.current_seek_serial(),
                at: std::time::Instant::now(),
                displayed_seq: 0,
                preserve_loop_baseline: false,
            }),
            ..Default::default()
        };
        let requested_position = crate::video::loop_selection_position(&clock, &state);
        assert_eq!(
            find_active_jump_row(&entries, requested_position, Bookmark),
            Some(1)
        );
        assert_eq!(
            find_active_jump_row(&entries, requested_position, Chapter),
            Some(3)
        );
        assert_eq!(
            find_now_playing_marker(&entries, requested_position)
                .unwrap()
                .pts_secs,
            10.0
        );
        clock.mark_seek_interrupted(clock.current_seek_serial());
        let interrupted_position = crate::video::loop_selection_position(&clock, &state);
        assert_eq!(
            find_active_jump_row(&entries, interrupted_position, Bookmark),
            Some(0)
        );
        assert_eq!(
            find_active_jump_row(&entries, interrupted_position, Chapter),
            Some(2)
        );
    }

    #[test]
    fn find_now_playing_returns_latest_marker_before_position() {
        let entries = vec![
            entry(0.0, NativeOverlayTimelineMarkerKind::Chapter, "OP"),
            entry(15.0, NativeOverlayTimelineMarkerKind::Bookmark, "サビ"),
            entry(25.0, NativeOverlayTimelineMarkerKind::Chapter, "Aメロ"),
            entry(60.0, NativeOverlayTimelineMarkerKind::Chapter, "Bメロ"),
        ];
        let now = find_now_playing_marker(&entries, 30.0).unwrap();
        assert_eq!(now.pts_secs, 25.0);
        assert_eq!(now.title.as_deref(), Some("Aメロ"));
    }

    /// 「(s) 直近の方を表示」: 種別を問わず pts_secs が最大のものが勝つ。
    /// Bookmark (20.0) と Chapter (15.0) では Bookmark が選ばれる。
    #[test]
    fn find_now_playing_picks_closest_regardless_of_kind() {
        let entries = vec![
            entry(15.0, NativeOverlayTimelineMarkerKind::Chapter, "前章"),
            entry(
                20.0,
                NativeOverlayTimelineMarkerKind::Bookmark,
                "ハイライト",
            ),
        ];
        let now = find_now_playing_marker(&entries, 25.0).unwrap();
        assert_eq!(now.pts_secs, 20.0);
        assert_eq!(now.title.as_deref(), Some("ハイライト"));
    }

    /// Pin は除外される (= 「再生中の区間」を表さないため)。
    /// Pin (30.0) の方が新しくても、Chapter (10.0) が選ばれる。
    #[test]
    fn find_now_playing_excludes_pins() {
        let entries = vec![
            entry(10.0, NativeOverlayTimelineMarkerKind::Chapter, "OP"),
            entry(30.0, NativeOverlayTimelineMarkerKind::Pin, "Pinned frame"),
        ];
        let now = find_now_playing_marker(&entries, 60.0).unwrap();
        assert_eq!(now.pts_secs, 10.0);
        assert_eq!(now.title.as_deref(), Some("OP"));
    }

    /// 全マーカーが現在位置より後 → None (= 表示しない)。
    #[test]
    fn find_now_playing_returns_none_when_all_markers_in_future() {
        let entries = vec![
            entry(60.0, NativeOverlayTimelineMarkerKind::Chapter, "Bメロ"),
            entry(90.0, NativeOverlayTimelineMarkerKind::Chapter, "サビ"),
        ];
        assert!(find_now_playing_marker(&entries, 30.0).is_none());
    }

    /// 該当 kind 無し (= Pin のみ) → None。
    #[test]
    fn find_now_playing_returns_none_when_only_pins_exist() {
        let entries = vec![
            entry(5.0, NativeOverlayTimelineMarkerKind::Pin, "Pin 1"),
            entry(15.0, NativeOverlayTimelineMarkerKind::Pin, "Pin 2"),
        ];
        assert!(find_now_playing_marker(&entries, 60.0).is_none());
    }

    /// 空 entries → None。
    #[test]
    fn find_now_playing_returns_none_for_empty_entries() {
        let entries: Vec<NativeOverlayJumpEntry> = vec![];
        assert!(find_now_playing_marker(&entries, 30.0).is_none());
    }

    /// 境界条件: pts_secs == position_secs はちょうど「直前」とみなして含める。
    /// (= 「今、ここを通過したばかり」を反映)
    #[test]
    fn find_now_playing_includes_marker_at_exact_position() {
        let entries = vec![entry(
            30.0,
            NativeOverlayTimelineMarkerKind::Chapter,
            "ちょうど 30 秒",
        )];
        let now = find_now_playing_marker(&entries, 30.0).unwrap();
        assert_eq!(now.pts_secs, 30.0);
    }

    /// `layout_truncated_to_width` テスト用の painter を作る。egui Context を一度
    /// run して fonts を初期化し、background layer の painter を返す。実フォントは
    /// egui デフォルト (Yu Gothic ではない) だが、本ヘルパーの保証は「戻り値の
    /// galley size が max_width 以下になること」なので、フォントが何であっても
    /// 検証可能。
    fn test_painter() -> (egui::Context, egui::Painter) {
        let ctx = egui::Context::default();
        // Run one no-op pass so fonts are initialized.
        let output = ctx.run_ui(egui::RawInput::default(), |_| {});
        crate::egui_output::discard_headless_output(output);
        let painter = ctx.layer_painter(egui::LayerId::background());
        (ctx, painter)
    }

    #[test]
    fn layout_truncated_to_width_returns_full_when_fits() {
        let (_ctx, painter) = test_painter();
        let font = egui::FontId::proportional(12.0);
        let color = egui::Color32::WHITE;
        // 十分広い max_width なら原文 (省略なし) がそのまま返る。
        let galley =
            layout_truncated_to_width(&painter, "hello", font, color, 10_000.0, 48).unwrap();
        assert_eq!(galley.text(), "hello");
    }

    #[test]
    fn layout_truncated_to_width_bounds_galley_by_max_width() {
        let (_ctx, painter) = test_painter();
        let font = egui::FontId::proportional(12.0);
        let color = egui::Color32::WHITE;
        // 狭い max_width: 必ず max_width 以下に収まる (実フォント幅で省略される)。
        let max_w = 40.0;
        let galley =
            layout_truncated_to_width(&painter, "abcdefghijklmnopqrstuv", font, color, max_w, 48)
                .unwrap();
        assert!(
            galley.size().x <= max_w,
            "galley width {} exceeds max_width {}",
            galley.size().x,
            max_w
        );
        // 原文より短くなっているはず (省略マーカーが入っている前提)。
        assert!(galley.text().len() < 22);
    }

    #[test]
    fn layout_truncated_to_width_caps_long_input_without_full_walk() {
        let (_ctx, painter) = test_painter();
        let font = egui::FontId::proportional(12.0);
        let color = egui::Color32::WHITE;
        // 1000 文字の入力に soft_char_cap=16 を渡しても、内部 iterate は 16 回以下に
        // bounded で完了する (Codex P2/P3 反映)。戻り値の文字数は cap+省略マーカーを
        // 超えないこと、かつ max_width で実幅 bounded であることを確認。
        let long = "a".repeat(1000);
        let max_w = 200.0;
        let galley = layout_truncated_to_width(&painter, &long, font, color, max_w, 16).unwrap();
        assert!(galley.size().x <= max_w);
        // text() は `…` 1 文字 + 0..=16 文字、合計 17 文字以下。
        assert!(
            galley.text().chars().count() <= 17,
            "galley text {:?} exceeds soft cap + ellipsis",
            galley.text()
        );
    }

    #[test]
    fn layout_truncated_to_width_handles_cjk_mixed_width() {
        let (_ctx, painter) = test_painter();
        let font = egui::FontId::proportional(12.0);
        let color = egui::Color32::WHITE;
        // 全角混じりタイトル: 旧 truncate_overlay_text(_, 16) は文字数で切るので
        // overshoot していた。実幅省略なので max_w を必ず守る。
        let mixed = "モンドの夕暮れ Dusk in Mondstadt";
        let max_w = 80.0;
        let galley = layout_truncated_to_width(&painter, mixed, font, color, max_w, 48).unwrap();
        assert!(
            galley.size().x <= max_w,
            "CJK galley width {} exceeds max_width {}",
            galley.size().x,
            max_w
        );
    }

    #[test]
    fn layout_truncated_to_width_returns_none_for_invalid_args() {
        let (_ctx, painter) = test_painter();
        let font = egui::FontId::proportional(12.0);
        let color = egui::Color32::WHITE;
        // max_width が 0 (= 1.0 未満) なら None。
        assert!(layout_truncated_to_width(&painter, "abc", font.clone(), color, 0.0, 48).is_none());
        // soft_char_cap = 0 でも None (caller の設定ミスを silently 描画しない)。
        assert!(layout_truncated_to_width(&painter, "abc", font, color, 100.0, 0).is_none());
    }

    /// ストリップ非表示時は jump / metadata 両パネルの底辺がホバー判定の底辺と一致し、シーク HUD
    /// (top y = overlay_h - HUD_BOTTOM_HEIGHT) の上に 2pt の隙間が空くことを保証する
    /// 回帰テスト。上ホバーバー bottom y = 54 と panel top y = 56 の 2pt 隙間と対称になる前提。
    /// 動画 HUD 2 段化リデザイン (Phase 3) で HUD 高さが 46 → 64 に変わったので、
    /// パネル底辺も連動して `overlay_h - 66 (= HUD_BOTTOM_HEIGHT + 2)` になる。
    #[test]
    fn side_panel_bottoms_match_hover_bottom() {
        use crate::video::native_presenter::HUD_BOTTOM_HEIGHT;
        let overlay_h = 1080.0_f32;
        let overlay_w = 1920.0_f32;

        let hover_bottom = overlay_h - HUD_BOTTOM_HEIGHT - 2.0;
        let jump = native_jump_panel_rect(overlay_h, HUD_BOTTOM_HEIGHT);
        let meta = native_metadata_panel_rect(overlay_w, overlay_h, HUD_BOTTOM_HEIGHT);

        assert_eq!(hover_bottom, overlay_h - (HUD_BOTTOM_HEIGHT + 2.0));
        assert_eq!(jump.max.y, hover_bottom);
        assert_eq!(meta.max.y, hover_bottom);
    }

    /// 動画を切り替えると、次の動画のサムネイルが一瞬だけ出る。これを overlay 全体に
    /// 敷くと、固定表示のバーを無視した全画面の絵が出てから映像がバーの内側へ縮む。
    /// プレビューは映像と同じ場所に置く (backlog §1.162)。
    #[test]
    fn the_navigation_preview_stays_inside_the_place_the_video_will_use() {
        use crate::settings::BottomBarLock;
        use crate::video::native_presenter::render_core::{
            HUD_BOTTOM_HEIGHT, VideoVisualLayout, video_bar_reserved_points,
        };

        let overlay_w = 1920.0_f32;
        let overlay_h = 1080.0_f32;
        let (top, bottom) = video_bar_reserved_points(
            VideoVisualLayout {
                compact: false,
                pixels_per_point: 1.0,
                top_bar_locked: true,
                bottom_lock: BottomBarLock::BarAndStrip,
                bottom_bar_height: HUD_BOTTOM_HEIGHT,
                seek_strip_visible_points: crate::video::seek_strip_layout::SeekStripHeight::Large
                    .points(),
                fixed_bar_gap_px: 0,
                side_panels_reserved: [false; 2],
            },
            overlay_h,
        );
        assert!(top > 0.0 && bottom > 0.0, "この設定では上下とも確保される");

        let content_rect = egui::Rect::from_min_max(
            egui::pos2(0.0, top),
            egui::pos2(overlay_w, overlay_h - bottom),
        );
        let preview = navigation_preview_image_rect(content_rect, 1920, 1080);

        assert!(
            preview.min.y >= content_rect.min.y - 0.01,
            "上の固定バーに食い込んでいる: {preview:?}"
        );
        assert!(
            preview.max.y <= content_rect.max.y + 0.01,
            "下の固定バー / ストリップに食い込んでいる: {preview:?}"
        );
        // 16:9 を 16:9 より低い枠に入れるので、高さで律速して横は余る。
        assert!((preview.height() - content_rect.height()).abs() < 0.01);
        assert!(preview.width() < overlay_w);
    }

    #[test]
    fn metadata_panel_scrollbar_stays_visible_without_hover() {
        let scroll = native_metadata_panel_scroll_style();
        assert!(!scroll.floating);
        assert!(scroll.foreground_color);
        assert!(scroll.bar_width >= 8.0);
        assert!(scroll.allocated_width() >= 10.0);
    }

    fn jump_entry(pts_secs: f64) -> NativeOverlayJumpEntry {
        NativeOverlayJumpEntry {
            pts_secs,
            kind: NativeOverlayTimelineMarkerKind::Chapter,
            title: None,
            bookmark_id: None,
            thumbnail: None,
        }
    }

    #[test]
    fn native_jump_time_uses_millis_for_fractional_or_duplicate_seconds() {
        let entries = vec![
            jump_entry(80.0),
            jump_entry(80.04),
            jump_entry(597.88),
            jump_entry(600.0),
        ];

        assert_eq!(
            format_native_jump_entry_time(&entries[0], &entries),
            "1:20.000"
        );
        assert_eq!(
            format_native_jump_entry_time(&entries[1], &entries),
            "1:20.040"
        );
        assert_eq!(
            format_native_jump_entry_time(&entries[2], &entries),
            "9:57.880"
        );
        assert_eq!(
            format_native_jump_entry_time(&entries[3], &entries),
            "10:00"
        );
    }

    fn perf_sample(late_drop_delta: u32, interval_ms: f32) -> NativeOverlayPerfSample {
        NativeOverlayPerfSample {
            arrival: Instant::now(),
            interval_ms,
            total_ms: 0.0,
            copy_ms: 0.0,
            present_waitable_ms: 0.0,
            present_call_ms: 0.0,
            late_ms: 0.0,
            late_drop_delta,
            source_delta_ms: 16.67,
            playback_speed: 1.0,
            av_drift_ms: 0.0,
            av_offset_ms: 0.0,
            audio_active: true,
            audio_lead_ms: 0.0,
            audio_underrun_active: false,
        }
    }

    #[test]
    fn perf_red_marker_follows_drop_delta_not_interval_gap() {
        assert!(!native_perf_sample_has_late_drop(&perf_sample(0, 73.3)));
        assert!(native_perf_sample_has_late_drop(&perf_sample(1, 16.7)));
    }

    #[test]
    fn perf_thinning_preserves_drop_marker() {
        let normal = perf_sample(0, 16.7);
        let dropped = perf_sample(1, 16.7);
        assert!(native_perf_should_thin_sample(&normal, 100.0, 99.5, 3, 10));
        assert!(!native_perf_should_thin_sample(
            &dropped, 100.0, 99.5, 3, 10
        ));
    }

    #[test]
    fn perf_visible_fps_uses_visible_intervals_only() {
        let base = Instant::now();
        let mut old = perf_sample(0, 0.0);
        old.arrival = base;
        let mut after_gap = perf_sample(0, 7000.0);
        after_gap.arrival = base + Duration::from_millis(7000);
        let mut current = perf_sample(0, 16.0);
        current.arrival = base + Duration::from_millis(7016);

        let fps = native_perf_visible_fps(&[old, after_gap, current]).unwrap();
        assert!((fps - 62.5).abs() < 0.01, "fps={fps}");
    }

    #[test]
    fn perf_av_value_color_keeps_normal_jitter_gray() {
        let gray = egui::Color32::from_rgb(168, 176, 188);
        assert_eq!(native_perf_av_value_color(0.0), gray);
        assert_eq!(native_perf_av_value_color(19.9), gray);
        assert_eq!(native_perf_av_value_color(-99.9), gray);
        assert_eq!(native_perf_av_value_color(f32::NAN), gray);
    }

    #[test]
    fn perf_av_value_color_warns_only_outside_normal_range() {
        let warning = egui::Color32::from_rgb(255, 152, 60);
        let severe = egui::Color32::from_rgb(255, 112, 112);
        assert_eq!(native_perf_av_value_color(100.0), warning);
        assert_eq!(native_perf_av_value_color(-499.9), warning);
        assert_eq!(native_perf_av_value_color(500.0), severe);
        assert_eq!(native_perf_av_value_color(-5000.0), severe);
    }

    #[test]
    fn perf_underrun_band_requires_active_audio() {
        let mut audio_active = perf_sample(0, 16.7);
        audio_active.audio_underrun_active = true;
        audio_active.audio_active = true;
        audio_active.av_offset_ms = f32::NAN;
        let mut audio_inactive = audio_active;
        audio_inactive.audio_active = false;

        assert!(native_perf_sample_has_audio_underrun_band(&audio_active));
        assert!(!native_perf_sample_has_audio_underrun_band(&audio_inactive));
    }

    #[test]
    fn a_portrait_thumbnail_keeps_its_shape_inside_the_landscape_jump_slot() {
        // ジャンプパネルの枠は 120x68 固定。回転メタデータを持つ縦長動画のサムネイルを
        // そこへ引き伸ばすと歪む (実機 FB 2026-08-13)。
        let slot = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(120.0, 68.0));

        let portrait = fit_rect_in_rect(egui::vec2(720.0, 1280.0), slot);
        assert!(
            (portrait.aspect_ratio() - 720.0 / 1280.0).abs() < 1e-3,
            "got {portrait:?}"
        );
        assert!(slot.contains_rect(portrait));
        assert!((portrait.center() - slot.center()).length() < 1e-3);

        // 横長は従来どおり枠いっぱいに近く収まる。
        let landscape = fit_rect_in_rect(egui::vec2(1280.0, 720.0), slot);
        assert!((landscape.width() - slot.width()).abs() < 1e-3);
        assert!(slot.contains_rect(landscape));
    }

    #[test]
    fn native_deinterlace_status_manual_prefix_preserves_every_existing_status() {
        use crate::settings::VideoDeinterlaceMode as M;
        use crate::video::decoder::DeinterlaceStatusSnapshot as S;
        let statuses = [S::Pending, S::Inactive, S::Active, S::Failed];
        for (mode, detected, expected) in [
            (M::Off, false, ["オフ", "オフ", "オフ", "オフ"]),
            (M::Off, true, ["オフ", "オフ", "オフ", "オフ"]),
            (
                M::On,
                false,
                [
                    "常時 (準備中)",
                    "常時 (準備中)",
                    "常時 (適用中)",
                    "常時 (初期化失敗)",
                ],
            ),
            (
                M::On,
                true,
                [
                    "常時 (準備中)",
                    "常時 (準備中)",
                    "常時 (適用中)",
                    "常時 (初期化失敗)",
                ],
            ),
            (
                M::Auto,
                false,
                [
                    "自動 - 確認中",
                    "自動 - プログレッシブ",
                    "自動 - 適用中",
                    "自動 - 初期化失敗",
                ],
            ),
            (
                M::Auto,
                true,
                [
                    "自動 - 確認中",
                    "自動 - 待機中",
                    "自動 - 適用中",
                    "自動 - 初期化失敗",
                ],
            ),
        ] {
            for (status, expected) in statuses.into_iter().zip(expected) {
                for manual in [false, true] {
                    assert_eq!(
                        format_deinterlace_status(mode, status, detected, manual),
                        if manual {
                            format!("手動: {expected}")
                        } else {
                            expected.to_owned()
                        },
                        "mode={mode:?}, status={status:?}, detected={detected}, manual={manual}",
                    );
                }
            }
        }
    }

    #[test]
    fn native_top_more_and_lock_use_the_same_drawn_control_layout() {
        for width in [720.0, 1200.0] {
            let video = test_normal_top_bar_layout(
                width,
                1.0,
                "video.mp4",
                false,
                false,
                false,
                false,
                None,
            );
            let audio = test_normal_top_bar_layout(
                width,
                1.0,
                "audio.flac",
                true,
                false,
                false,
                false,
                None,
            );
            assert_eq!(
                video.more_button_rect,
                Some(native_top_bar_more_button_rect(width))
            );
            assert_eq!(
                video.lock_button_rect,
                Some(native_top_bar_lock_button_rect(width, true))
            );
            assert_eq!(audio.more_button_rect, None);
            assert_eq!(
                audio.lock_button_rect,
                Some(native_top_bar_lock_button_rect(width, false))
            );
            assert_eq!(
                video.lock_button_rect.unwrap().min.x + 36.0,
                audio.lock_button_rect.unwrap().min.x
            );
            assert!(video.lock_button_rect.unwrap().max.x < video.more_button_rect.unwrap().min.x);
        }
    }

    #[test]
    fn native_video_more_popup_snapshot() {
        let mut fonts_ready = false;
        let mut popup_open = true;
        let mut popup_rect = None;
        let mut metadata = test_overlay_metadata(
            "sample.mp4".into(),
            Err(crate::video::spherical_metadata::VideoPanoramaRejection::NotPanoramic),
        );
        metadata.deinterlace_mode = crate::settings::VideoDeinterlaceMode::On;
        metadata.deinterlace_manual = true;
        metadata.display_mirror_on = true;
        metadata.shortcuts.detached_viewer = Some("F12".into());
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(540.0, 330.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    if !fonts_ready {
                        crate::ui_fonts::configure_fonts(ctx);
                        fonts_ready = true;
                        ctx.request_repaint();
                        return;
                    }
                    egui::CentralPanel::default().show(root_ui, |_| {});
                    draw_native_top_bar(
                        ctx,
                        540.0,
                        330.0,
                        71.0,
                        100.0,
                        false,
                        Some(&metadata),
                        None,
                        None,
                        &mut false,
                        &mut None,
                        &mut popup_open,
                        &mut popup_rect,
                        "sample.mp4",
                        false,
                        false,
                        false,
                        false,
                        crate::settings::FsSidePanelMode::Hover,
                        false,
                        false,
                        false,
                        &mut Vec::new(),
                        #[cfg(feature = "test-script")]
                        &mut None,
                        #[cfg(feature = "test-script")]
                        None,
                        #[cfg(feature = "test-script")]
                        &mut None,
                    );
                });
            });
        harness.run();
        harness.snapshot("native_video_more_popup");
    }

    #[test]
    fn panorama_projection_popup_and_rows_stay_on_screen_from_right_edge_button() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
        // `size.x` represents the measured font-dependent content width, not a UI constant.
        let popup = native_panorama_projection_popup_rect(
            screen,
            1220.0,
            crate::video::native_presenter::HUD_TOP_HEIGHT + 4.0,
            egui::vec2(484.0, 196.0),
        );
        assert!(popup.min.x >= screen.min.x + NATIVE_TOP_POPUP_SCREEN_MARGIN);
        assert!(popup.max.x <= screen.max.x - NATIVE_TOP_POPUP_SCREEN_MARGIN);
        assert!(popup.min.y >= screen.min.y + NATIVE_TOP_POPUP_SCREEN_MARGIN);
        assert!(popup.max.y <= screen.max.y - NATIVE_TOP_POPUP_SCREEN_MARGIN);

        for row_index in 0..crate::panorama::PanoProjection::all().len() {
            let row = native_panorama_projection_popup_row_rect(popup, row_index);
            assert!(
                popup.contains_rect(row),
                "row {row_index} escaped popup: {row:?}"
            );
            assert!(
                screen.contains_rect(row),
                "row {row_index} escaped screen: {row:?}"
            );
        }
    }

    #[test]
    fn native_top_popups_close_on_outside_press_and_release_in_one_pass() {
        for projection in [true, false] {
            for button in [egui::PointerButton::Primary, egui::PointerButton::Secondary] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 720.0));
                let button_rect =
                    egui::Rect::from_min_size(egui::pos2(1200.0, 4.0), egui::vec2(28.0, 28.0));
                let outside = egui::pos2(1.0, 1.0);
                let mut open = true;
                let mut popup_rect: Option<egui::Rect> = None;
                let mut commands = Vec::new();
                // Let the Area finish its sizing passes before the outside click.
                for pass in 0..4 {
                    let events = if pass == 3 {
                        assert!(!button_rect.contains(outside));
                        assert!(!popup_rect.unwrap().contains(outside));
                        vec![
                            egui::Event::PointerMoved(outside),
                            egui::Event::PointerButton {
                                pos: outside,
                                button,
                                pressed: true,
                                modifiers: egui::Modifiers::NONE,
                            },
                            egui::Event::PointerButton {
                                pos: outside,
                                button,
                                pressed: false,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]
                    } else {
                        Vec::new()
                    };
                    ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(full),
                            events,
                            ..Default::default()
                        },
                        |_| {
                            if pass == 3 {
                                ctx.input(|input| {
                                    assert!(input.pointer.any_pressed());
                                    assert!(input.pointer.any_released());
                                    assert!(input.pointer.press_origin().is_none());
                                });
                            }
                            popup_rect = None;
                            if projection {
                                draw_native_panorama_projection_popup(
                                    &ctx,
                                    full,
                                    button_rect,
                                    crate::panorama::PanoProjection::Perspective,
                                    &mut open,
                                    &mut popup_rect,
                                    &mut commands,
                                );
                            } else {
                                draw_native_more_popup(
                                    &ctx,
                                    full,
                                    button_rect,
                                    crate::settings::VideoDeinterlaceMode::On,
                                    false,
                                    None,
                                    false,
                                    None,
                                    &mut open,
                                    &mut popup_rect,
                                    &mut commands,
                                );
                            }
                        },
                    )
                    .drop_without_applying_deltas();
                    assert_eq!(open, pass < 3, "projection={projection}, button={button:?}");
                    assert_eq!(popup_rect.is_some(), pass < 3);
                    assert!(
                        commands.is_empty(),
                        "outside input must only dismiss the popup"
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod panel_slider_g_tests {
    use super::*;
    use crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows;

    #[test]
    fn panel_slider_g_native_video_real_tone_body_keeps_each_character_and_reset_rows() {
        for (label, input, expected) in [
            ("明るさ", "12.5", 12.5),
            ("コントラスト", "12.5", 12.5),
            ("ガンマ", "1.25", 1.25),
            ("彩度", "12.5", 12.5),
            ("色温度", "12.5", 12.5),
            ("黒点", "123", 123.0),
            ("白点", "123", 123.0),
            ("中間点", "1.25", 1.25),
        ] {
            assert_numeric_entry_survives_conditional_rows(
                crate::creative_lut::VideoAdjustments::default(),
                label,
                input,
                expected,
                move |ui, adjustments, row| {
                    // Exercise the real conditional reset row ahead of later editors.
                    if label != "明るさ" {
                        adjustments.brightness = if row { 1.0 } else { 0.0 };
                    }
                    draw_native_video_adjustment_body(
                        None,
                        ui,
                        egui::Rect::from_min_size(
                            ui.next_widget_position(),
                            egui::vec2(340.0, 1000.0),
                        ),
                        &mut NativeVideoAdjustmentTab::ColorTone,
                        &[],
                        adjustments,
                        &mut crate::settings::VideoScaleFilter::Sharp,
                        &mut 0,
                        None,
                        &mut Default::default(),
                        &super::super::NativeVideoAnime4kStatus::Failed,
                        &[],
                        &mut Vec::new(),
                    );
                },
            );
        }
    }

    #[test]
    fn panel_slider_g_native_video_filter_body_keeps_each_character() {
        for (label, input, expected) in [
            ("縮小時のなめらかさ", "100", 100.0),
            ("適用量", "75.0", 75.0),
        ] {
            let mut adjustments = crate::creative_lut::VideoAdjustments::default();
            adjustments.creative_lut.id = Some(uuid::Uuid::from_u128(1));
            assert_numeric_entry_survives_conditional_rows(
                (adjustments, 0_u32),
                label,
                input,
                expected,
                |ui, state, row| {
                    let choices = [crate::creative_lut::CreativeLutChoice {
                        id: uuid::Uuid::from_u128(1),
                        name: "Fixture LUT".into(),
                        path: "fixture.cube".into(),
                        builtin: true,
                        loaded: true,
                        error: None,
                    }];
                    draw_native_video_adjustment_body(
                        None,
                        ui,
                        egui::Rect::from_min_size(
                            ui.next_widget_position(),
                            egui::vec2(340.0, 1000.0),
                        ),
                        &mut NativeVideoAdjustmentTab::Filter,
                        &[],
                        &mut state.0,
                        &mut crate::settings::VideoScaleFilter::Sharp,
                        &mut state.1,
                        row.then_some("Fixture status"),
                        &mut Default::default(),
                        &super::super::NativeVideoAnime4kStatus::Failed,
                        &choices,
                        &mut Vec::new(),
                    );
                },
            );
        }
    }
}

#[cfg(test)]
mod playback_speed_popup_tests {
    #[test]
    fn native_speed_tooltip_bracket_keys_are_readable() {
        assert_eq!(
            native_label_with_shortcut("speed", Some("M / N")),
            "speed [M / N]"
        );
        let map = crate::keymap::Keymap::empty();
        let keys = [
            map.ui_chord_label(crate::keymap::KeyAction::VideoSpeedUp)
                .unwrap(),
            map.ui_chord_label(crate::keymap::KeyAction::VideoSpeedDown)
                .unwrap(),
        ]
        .join(" / ");
        assert_eq!(
            native_label_with_shortcut(
                "再生速度 (ホイールで変更、ダブルクリックで x1)",
                Some(&keys)
            ),
            "再生速度 (ホイールで変更、ダブルクリックで x1) (キー: ] / [)"
        );
        assert_eq!(native_label_with_shortcut("speed", None), "speed");
    }

    use super::*;

    #[test]
    fn popup_1438_layout_matches_previous_speed_geometry() {
        let gap = egui::vec2(8.0, 4.0);
        let margin = egui::vec2(14.0, 14.0);
        let scroll = native_metadata_panel_scroll_style();
        // Expected values are from the original speed popup calculations:
        // 356pt cap, 46x24pt choices, 6pt vertical gap and 8pt side inset.
        for (anchor_x, width, hud_top, popup_top, expected_pos, expected_size, expected_widths) in [
            (
                350.0,
                500.0,
                240.0,
                200.0,
                egui::pos2(172.0, 128.0),
                egui::vec2(342.0, 52.0),
                &[342.0][..],
            ),
            (
                350.0,
                500.0,
                150.0,
                78.0,
                egui::pos2(172.0, 28.0),
                egui::vec2(342.0, 52.0),
                &[342.0][..],
            ),
            (
                100.0,
                500.0,
                240.0,
                200.0,
                egui::pos2(108.0, 128.0),
                egui::vec2(342.0, 52.0),
                &[342.0][..],
            ),
            (
                600.0,
                500.0,
                240.0,
                200.0,
                egui::pos2(236.0, 128.0),
                egui::vec2(342.0, 52.0),
                &[342.0][..],
            ),
            // Reserving the 14pt scrollbar reduces the number of columns from
            // six to five. Measure again before clamping the popup height.
            (
                277.0,
                354.0,
                76.0,
                64.0,
                egui::pos2(108.0, 28.0),
                egui::vec2(324.0, 28.0),
                &[324.0, 310.0][..],
            ),
        ] {
            let measured_widths = std::cell::RefCell::new(Vec::new());
            let layout = child_popup_layout(
                anchor_x,
                100.0,
                width,
                356.0,
                hud_top,
                popup_top,
                20.0,
                margin,
                &scroll,
                |width| {
                    measured_widths.borrow_mut().push(width);
                    let columns = (((width + gap.x) / (46.0 + gap.x)).floor() as usize).max(1);
                    let rows = 11_usize.div_ceil(columns);
                    rows as f32 * 24.0 + rows.saturating_sub(1) as f32 * gap.y
                },
            );
            assert_eq!(layout.pos, expected_pos);
            assert_eq!(layout.inner_size, expected_size);
            assert_eq!(layout.content_w, *expected_widths.last().unwrap());
            assert_eq!(measured_widths.into_inner().as_slice(), expected_widths);
        }
    }

    #[test]
    fn speed_fine_1438_popup_full_height_and_scroll_reaches_slider() {
        for height in [614.0, 120.0] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let width = 1093.0;
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let hud_top = height - 40.0;
            let button =
                egui::Rect::from_min_size(egui::pos2(500.0, hud_top), egui::vec2(43.4, 28.0));
            let id = egui::Id::unique("speed_fine_1438_popup");
            let mut opened = true;
            let mut drawn = None;
            let mut scroll_rect = egui::Rect::NOTHING;
            let mut offset = egui::Vec2::ZERO;
            for pass in 0..28 {
                let events = if height < 200.0 && pass == 5 {
                    vec![
                        egui::Event::PointerMoved(scroll_rect.center()),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -1000.0),
                            modifiers: egui::Modifiers::NONE,
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                        },
                    ]
                } else {
                    vec![]
                };
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(full),
                        time: Some(pass as f64 / 60.0),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        if pass == 0 {
                            let value = ui.painter().layout_no_wrap(
                                "x0.85".to_owned(),
                                crate::ui_fonts::hud_text_font(SPEED_FINE_VALUE_FONT_SIZE),
                                ui.visuals().strong_text_color(),
                            );
                            assert!(value.size().y <= SPEED_FINE_VALUE_HEIGHT);
                        }
                        assert_eq!(
                            draw_overlay_speed_control(
                                &ctx,
                                ui,
                                ui.painter(),
                                button,
                                button.center().y + 4.0,
                                0.85,
                                None,
                                id.with("button"),
                                id,
                                0.0,
                                width,
                                hud_top,
                                hud_top,
                                None,
                                &mut opened,
                                &mut drawn,
                            ),
                            None
                        );
                        (scroll_rect, offset) = ctx
                            .data(|data| {
                                data.get_temp::<(egui::Rect, egui::Vec2)>(egui::Id::unique(
                                    "speed_popup_scroll_probe",
                                ))
                            })
                            .unwrap();
                    },
                );
                crate::egui_output::discard_headless_output(output);
            }
            let slider = ctx.read_response(id.with("fine_slider")).unwrap().rect;
            assert!(opened);
            assert!(scroll_rect.expand(1.0).contains_rect(slider));
            assert_eq!(offset.y > 0.0, height < 200.0);
            if height >= 614.0 {
                assert!(
                    scroll_rect.height()
                        >= 2.0 * 24.0
                            + SPEED_FINE_VALUE_HEIGHT
                            + SPEED_FINE_CONTROL_HEIGHT
                            + SPEED_FINE_HINT_HEIGHT
                            - 1.0
                );
                assert!(scroll_rect.bottom() >= slider.bottom() + SPEED_FINE_HINT_HEIGHT - 1.0);
            }
        }
    }

    #[test]
    fn speed_fine_1438_off_grid_does_not_select_preset() {
        for index in 0..crate::video::clock::PLAYBACK_SPEED_FINE_STEPS {
            let speed = crate::video::clock::playback_speed_fine_value(index);
            let selected = crate::video::clock::PLAYBACK_SPEED_CHOICES
                .into_iter()
                .filter(|&preset| speed_preset_selected(speed, preset))
                .count();
            assert_eq!(selected, usize::from(index % 5 == 0));
        }
    }

    struct SpeedFine1438SliderFixture {
        ctx: egui::Context,
        time: f64,
        opened: bool,
    }

    impl SpeedFine1438SliderFixture {
        fn new() -> Self {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut fixture = Self {
                ctx,
                time: 0.0,
                opened: true,
            };
            for _ in 0..4 {
                assert_eq!(fixture.frame(1.0, vec![]), None);
            }
            fixture
        }

        fn popup_id() -> egui::Id {
            egui::Id::unique("speed_fine_1438_slider_input_popup")
        }

        fn point(&self, speed: f64) -> egui::Pos2 {
            let rect = self
                .ctx
                .read_response(Self::popup_id().with("fine_slider"))
                .unwrap()
                .rect;
            let position = crate::video::clock::playback_speed_fine_position(speed);
            egui::pos2(
                rect.left() + 6.0 + (rect.width() - 12.0) * position,
                rect.center().y,
            )
        }

        fn frame(
            &mut self,
            speed: f64,
            events: Vec<egui::Event>,
        ) -> Option<crate::video::clock::PlaybackSpeedChange> {
            self.time += 1.0 / 60.0;
            let ctx = &self.ctx;
            let opened = &mut self.opened;
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0));
            let hud_top = full.bottom() - 40.0;
            let button =
                egui::Rect::from_min_size(egui::pos2(500.0, hud_top), egui::vec2(43.4, 28.0));
            let id = Self::popup_id();
            let mut commands = Vec::new();
            let mut drawn = None;
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(full),
                    time: Some(self.time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    if let Some(change) = draw_overlay_speed_control(
                        ctx,
                        ui,
                        ui.painter(),
                        button,
                        button.center().y + 4.0,
                        speed,
                        None,
                        id.with("button"),
                        id,
                        0.0,
                        full.width(),
                        hud_top,
                        hud_top,
                        None,
                        opened,
                        &mut drawn,
                    ) {
                        commands.push(change);
                    }
                },
            );
            crate::egui_output::discard_headless_output(output);
            assert!(
                commands.len() <= 1,
                "duplicate commands within a single frame: {commands:?}"
            );
            commands.pop()
        }
    }

    fn speed_fine_1438_slider_button(
        pos: egui::Pos2,
        button: egui::PointerButton,
        pressed: bool,
    ) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn speed_fine_1438_slider_sends_final_position_on_drag_release() {
        use crate::video::clock::PlaybackSpeedChange::Continuous;
        use egui::{Event::PointerMoved, PointerButton::Primary};
        let mut fixture = SpeedFine1438SliderFixture::new();
        let start = fixture.point(1.0);
        let middle = fixture.point(1.25);
        let end = fixture.point(1.5);
        assert_eq!(
            fixture.frame(
                1.0,
                vec![
                    PointerMoved(start),
                    speed_fine_1438_slider_button(start, Primary, true)
                ]
            ),
            Some(Continuous(1.0))
        );
        assert_eq!(
            fixture.frame(1.0, vec![PointerMoved(middle)]),
            Some(Continuous(1.25))
        );
        assert_eq!(
            fixture.frame(
                1.25,
                vec![
                    PointerMoved(end),
                    speed_fine_1438_slider_button(end, Primary, false)
                ]
            ),
            Some(Continuous(1.5))
        );
        assert_eq!(fixture.frame(1.25, vec![]), None);
        assert!(fixture.opened);
    }

    #[test]
    fn speed_fine_1438_slider_sends_each_step_once_with_delayed_player_value() {
        use crate::video::clock::PlaybackSpeedChange::Continuous;
        use egui::{Event::PointerMoved, PointerButton::Primary};
        let mut fixture = SpeedFine1438SliderFixture::new();
        let start = fixture.point(1.0);
        let away = fixture.point(1.25);
        for (events, expected) in [
            (
                vec![
                    PointerMoved(start),
                    speed_fine_1438_slider_button(start, Primary, true),
                ],
                Some(Continuous(1.0)),
            ),
            (vec![PointerMoved(away)], Some(Continuous(1.25))),
            (vec![], None),
            (vec![PointerMoved(away)], None),
            (vec![PointerMoved(start)], Some(Continuous(1.0))),
            (vec![], None),
            (
                vec![speed_fine_1438_slider_button(start, Primary, false)],
                None,
            ),
            (vec![], None),
        ] {
            assert_eq!(fixture.frame(1.0, events), expected);
        }
        assert!(fixture.opened);
    }

    #[test]
    fn speed_fine_1438_slider_stationary_click_and_next_press_clear_sent_step() {
        use crate::video::clock::PlaybackSpeedChange::Continuous;
        use egui::{Event::PointerMoved, PointerButton::Primary};
        let mut fixture = SpeedFine1438SliderFixture::new();
        let away = fixture.point(1.25);
        let current = fixture.point(1.0);
        assert_eq!(
            fixture.frame(
                1.0,
                vec![
                    PointerMoved(away),
                    speed_fine_1438_slider_button(away, Primary, true)
                ]
            ),
            Some(Continuous(1.25))
        );
        assert_eq!(fixture.frame(1.0, vec![]), None);
        assert_eq!(
            fixture.frame(
                1.0,
                vec![speed_fine_1438_slider_button(away, Primary, false)]
            ),
            None
        );
        let id = SpeedFine1438SliderFixture::popup_id().with("fine_slider");
        assert_eq!(fixture.ctx.data(|data| data.get_temp::<usize>(id)), None);
        // The player still reports x1.00, although x1.25 has already been sent.
        assert_eq!(
            fixture.frame(
                1.0,
                vec![
                    PointerMoved(current),
                    speed_fine_1438_slider_button(current, Primary, true)
                ]
            ),
            Some(Continuous(1.0))
        );
        assert_eq!(
            fixture.frame(
                1.0,
                vec![speed_fine_1438_slider_button(current, Primary, false)]
            ),
            None
        );
    }

    #[test]
    fn speed_fine_1438_slider_reopen_after_interrupted_drag_forgets_previous_sent_step() {
        use crate::video::clock::PlaybackSpeedChange::Continuous;
        use egui::{Event::PointerMoved, PointerButton::Primary};
        for release_while_closed in [false, true] {
            let mut fixture = SpeedFine1438SliderFixture::new();
            let start = fixture.point(1.0);
            let away = fixture.point(1.25);
            assert_eq!(
                fixture.frame(
                    1.0,
                    vec![
                        PointerMoved(start),
                        speed_fine_1438_slider_button(start, Primary, true)
                    ]
                ),
                Some(Continuous(1.0))
            );
            assert_eq!(
                fixture.frame(1.0, vec![PointerMoved(away)]),
                Some(Continuous(1.25))
            );
            fixture.opened = false;
            assert_eq!(fixture.frame(1.0, vec![]), None);
            assert_eq!(
                fixture.frame(
                    1.0,
                    if release_while_closed {
                        vec![speed_fine_1438_slider_button(away, Primary, false)]
                    } else {
                        vec![]
                    }
                ),
                None
            );
            fixture.opened = true;
            // egui can retain its drag owner while the popup is absent. On
            // reappearance the slider has no previous command to compare with.
            assert_eq!(
                fixture.frame(1.0, vec![PointerMoved(start)]),
                if release_while_closed {
                    None
                } else {
                    Some(Continuous(1.0))
                }
            );
            let id = SpeedFine1438SliderFixture::popup_id().with("fine_slider");
            assert_eq!(
                fixture.ctx.data(|data| data.get_temp::<usize>(id)),
                if release_while_closed { None } else { Some(10) }
            );
            if !release_while_closed {
                assert_eq!(
                    fixture.frame(
                        1.0,
                        vec![speed_fine_1438_slider_button(start, Primary, false)]
                    ),
                    None
                );
            }
            fixture.time += 1.0;
            let current = fixture.point(1.0);
            assert_eq!(
                fixture.frame(
                    1.0,
                    vec![
                        PointerMoved(current),
                        speed_fine_1438_slider_button(current, Primary, true)
                    ]
                ),
                Some(Continuous(1.0))
            );
            assert_eq!(
                fixture.frame(
                    1.0,
                    vec![speed_fine_1438_slider_button(current, Primary, false)]
                ),
                None
            );
        }
    }

    #[test]
    fn speed_fine_1438_slider_one_frame_clicks_send_return_to_stale_current_step() {
        use crate::video::clock::PlaybackSpeedChange::Continuous;
        use egui::{Event::PointerMoved, PointerButton::Primary};
        let mut fixture = SpeedFine1438SliderFixture::new();
        for speed in [1.25, 1.0] {
            let pos = fixture.point(speed);
            assert_eq!(
                fixture.frame(
                    1.0,
                    vec![
                        PointerMoved(pos),
                        speed_fine_1438_slider_button(pos, Primary, true),
                        speed_fine_1438_slider_button(pos, Primary, false),
                    ]
                ),
                Some(Continuous(speed))
            );
            assert_eq!(fixture.frame(1.0, vec![]), None);
        }
        assert!(fixture.opened);
    }

    #[test]
    fn speed_fine_1438_slider_one_frame_click_and_double_click_reset() {
        use crate::video::clock::PlaybackSpeedChange::{Continuous, Set};
        use egui::{Event::PointerMoved, PointerButton::Primary};
        let mut fixture = SpeedFine1438SliderFixture::new();
        let pos = fixture.point(1.25);
        let click = || {
            vec![
                PointerMoved(pos),
                speed_fine_1438_slider_button(pos, Primary, true),
                speed_fine_1438_slider_button(pos, Primary, false),
            ]
        };
        assert_eq!(fixture.frame(1.0, click()), Some(Continuous(1.25)));
        assert_eq!(fixture.frame(1.25, click()), Some(Set(1.0)));
        assert_eq!(fixture.frame(1.25, vec![]), None);
        assert!(fixture.opened);
    }

    #[test]
    fn speed_fine_1438_slider_rapid_clicks_keep_resetting_after_the_second() {
        use crate::video::clock::PlaybackSpeedChange::{Continuous, Set};
        use egui::{Event::PointerMoved, PointerButton::Primary};
        for split_press_and_release in [false, true] {
            let mut fixture = SpeedFine1438SliderFixture::new();
            let pos = fixture.point(1.75);
            let mut speed = 1.0;
            for count in 1..=5 {
                let press = vec![
                    PointerMoved(pos),
                    speed_fine_1438_slider_button(pos, Primary, true),
                ];
                let release = speed_fine_1438_slider_button(pos, Primary, false);
                let result = if split_press_and_release {
                    if let Some(Continuous(value)) = fixture.frame(speed, press) {
                        speed = value;
                    }
                    fixture.frame(speed, vec![release])
                } else {
                    let mut click = press;
                    click.push(release);
                    fixture.frame(speed, click)
                };
                if count == 1 {
                    assert_eq!(
                        result,
                        if split_press_and_release {
                            None
                        } else {
                            Some(Continuous(1.75))
                        }
                    );
                    speed = 1.75;
                } else {
                    assert_eq!(result, Some(Set(1.0)), "click {count}");
                    speed = 1.0;
                }
            }
            assert!(fixture.opened);
        }
    }

    #[test]
    fn speed_fine_1438_slider_ignores_secondary_and_middle_drag() {
        use egui::{Event::PointerMoved, PointerButton};
        for button in [PointerButton::Secondary, PointerButton::Middle] {
            let mut fixture = SpeedFine1438SliderFixture::new();
            let start = fixture.point(1.25);
            let end = fixture.point(1.5);
            for events in [
                vec![
                    PointerMoved(start),
                    speed_fine_1438_slider_button(start, button, true),
                ],
                vec![PointerMoved(end)],
                vec![
                    PointerMoved(start),
                    speed_fine_1438_slider_button(start, button, false),
                ],
            ] {
                assert_eq!(fixture.frame(1.0, events), None);
            }
            assert!(fixture.opened);
        }
    }

    #[test]
    fn playback_speed_popup_measured_rows_stay_above_bar_or_use_scroll_fallback() {
        for (width, height) in [(120.0, 140.0), (200.0, 180.0), (800.0, 400.0)] {
            for from_panel in [false, true] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
                let hud_top = height - 40.0;
                let popup_top = if from_panel { hud_top - 60.0 } else { hud_top };
                let button =
                    egui::Rect::from_min_size(egui::pos2(10.0, popup_top), egui::vec2(43.4, 28.0));
                let mut open = true;
                let mut drawn = None;
                for _ in 0..4 {
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(full),
                            ..Default::default()
                        },
                        |ui| {
                            assert_eq!(
                                draw_overlay_speed_control(
                                    &ctx,
                                    ui,
                                    ui.painter(),
                                    button,
                                    button.center().y + 4.0,
                                    1.0,
                                    None,
                                    egui::Id::unique("popup_test_button"),
                                    egui::Id::unique("popup_test_area"),
                                    0.0,
                                    width,
                                    hud_top,
                                    popup_top,
                                    None,
                                    &mut open,
                                    &mut drawn
                                ),
                                None
                            );
                        },
                    );
                    crate::egui_output::discard_headless_output(output);
                }
                let drawn = drawn.unwrap();
                assert!(open);
                assert!(drawn.width() <= 356.0_f32.min(width - 16.0) + 0.01);
                assert!(drawn.top() >= 7.99);
                assert!(drawn.bottom() <= hud_top - 5.99);
                if width == 800.0 {
                    assert!(drawn.bottom() <= popup_top - 5.99);
                }
            }
        }
    }
}

#[cfg(test)]
mod effects_panel_tests {
    use super::*;
    fn panel() -> NativeOverlayVst3Panel {
        NativeOverlayVst3Panel {
            effects_bypassed: false,
            visible: true,
            video_compact: false,
            panel_pos: None,
            state_text: String::new(),
            disabled_reason: None,
            chain_slots: vec![],
            slots: (0..4)
                .map(|idx| NativeOverlayVst3Slot {
                    idx,
                    path: String::new(),
                    name: "test".into(),
                    state: super::super::NativeOverlayVst3SlotState::Loaded,
                    bypass: false,
                    gui_visible: false,
                    latency_ms: None,
                    auto_bypassed_for_latency: false,
                    placeholder: false,
                })
                .collect(),
        }
    }
    #[test]
    fn effects_vst_panel_note_height_is_22_points_when_unconstrained() {
        let mut panel = panel();
        let normal = native_vst3_panel_rect(1280.0, 900.0, 64.0, &panel);
        panel.effects_bypassed = true;
        assert_eq!(
            native_vst3_panel_rect(1280.0, 900.0, 64.0, &panel).height(),
            normal.height() + 22.0
        );
    }
    #[test]
    fn effects_vst_panel_note_is_drawn_when_disabled_and_matches_height() {
        fn label_count(shape: &egui::Shape, label: &str) -> usize {
            match shape {
                egui::Shape::Text(text) => usize::from(text.galley.text() == label),
                egui::Shape::Vec(children) => {
                    children.iter().map(|shape| label_count(shape, label)).sum()
                }
                _ => 0,
            }
        }
        for disabled in [false, true] {
            let mut actual_heights = [0.0; 2];
            let mut calculated_heights = [0.0; 2];
            for (index, bypassed) in [false, true].into_iter().enumerate() {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let mut panel = panel();
                panel.effects_bypassed = bypassed;
                panel.disabled_reason = disabled.then(|| "Test stop reason".to_string());
                let expected = native_vst3_panel_rect(1280.0, 900.0, 64.0, &panel);
                calculated_heights[index] = expected.height();
                let mut last = None;
                // Let the Area sizing pass finish before inspecting painted text.
                for pass in 0..3 {
                    let mut commands = vec![];
                    let mut actual_rect = None;
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1280.0, 900.0),
                            )),
                            ..Default::default()
                        },
                        |_ui| {
                            actual_rect = draw_native_vst3_panel(
                                &ctx,
                                1280.0,
                                900.0,
                                64.0,
                                &panel,
                                &mut commands,
                                &mut last,
                            );
                        },
                    );
                    if pass == 2 {
                        let count = |label| {
                            output
                                .shapes
                                .iter()
                                .map(|shape| label_count(&shape.shape, label))
                                .sum::<usize>()
                        };
                        assert_eq!(
                            count("音響調整を一時的にオフにしています"),
                            usize::from(bypassed)
                        );
                        assert_eq!(count("Test stop reason"), usize::from(disabled));
                        actual_heights[index] = actual_rect.unwrap().height();
                    }
                    crate::egui_output::discard_headless_output(output);
                }
            }
            // Existing Frame/content layout can exceed the nominal panel height.
            // Compare only the note's increment under the same disabled state.
            let calculated_increment = calculated_heights[1] - calculated_heights[0];
            assert_eq!(calculated_increment, 22.0);
            assert_eq!(
                actual_heights[1] - actual_heights[0],
                calculated_increment,
                "disabled={disabled}"
            );
        }
    }

    #[test]
    fn effects_vst_panel_bottom_toggle_does_not_emit_saved_position() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut panel = panel();
        let height = native_vst3_panel_rect(1280.0, 900.0, 64.0, &panel).height();
        panel.panel_pos = Some([18.0, 900.0 - height]);
        let mut last = None;
        for bypassed in [false, true, false] {
            panel.effects_bypassed = bypassed;
            for _ in 0..3 {
                let mut commands = vec![];
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1280.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |_ui| {
                        draw_native_vst3_panel(
                            &ctx,
                            1280.0,
                            900.0,
                            64.0,
                            &panel,
                            &mut commands,
                            &mut last,
                        );
                    },
                );
                crate::egui_output::discard_headless_output(output);
                assert!(
                    !commands
                        .iter()
                        .any(|cmd| matches!(cmd, NativeOverlayCommand::SetVst3PanelPos { .. }))
                );
            }
        }
    }
}

#[cfg(test)]
mod picker_row_style_tests {
    use super::*;
    #[test]
    fn native_favorite_name_and_path_keep_the_shipped_character_limits() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let label = "長いお気に入りの名前が続いても右側のパスが表示されることを確認します";
        let value = r"C:\Pictures\favorites\a-very-long-directory-name\image.png";
        let picker = NativeOverlayRingPicker {
            style: super::super::NativeOverlayRingPickerStyle::Picker,
            title: "お気に入り".into(),
            rows: vec![super::super::NativeOverlayRingPickerRow {
                label: label.into(),
                value: value.into(),
            }],
            selected_row: Some(0),
            footer: String::new(),
            drill: None,
        };
        fn texts(shape: &egui::Shape, output: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => output.push(t.galley.text().to_owned()),
                egui::Shape::Vec(v) => {
                    for s in v {
                        texts(s, output);
                    }
                }
                _ => {}
            }
        }
        for frame in 0..2 {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1093.0, 614.0),
                    )),
                    time: Some(frame as f64),
                    ..Default::default()
                },
                |ui| {
                    draw_native_ring_picker_overlay_layout(ui.ctx(), 1093.0, 614.0, &picker);
                },
            );
            if frame == 1 {
                let mut painted = Vec::new();
                for s in &output.shapes {
                    texts(&s.shape, &mut painted);
                }
                assert!(painted.contains(&truncate_overlay_text(label, 16)));
                assert!(painted.contains(&truncate_overlay_text(value, 32)));
            }
            output.drop_without_applying_deltas();
        }
    }
}
