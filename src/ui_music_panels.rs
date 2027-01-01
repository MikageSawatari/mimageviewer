//! 音楽ビュー (Inc 5) の右パネル (音楽情報 + ★ レーティング + タグ) と
//! 左パネル (ブックマーク一覧)。
//!
//! - 右パネルのタグ UI は画像メタデータパネルと同一のものを再利用する
//!   (`App::draw_music_tag_section`、`ui_metadata_panel.rs`)。★ は `get_rating` / `set_rating`
//!   を共有する (音声も `is_rating_leaf`)。音楽情報は解析ワーカーの軽量 probe
//!   (`music_probe`) を表示する。
//! - 左パネルのブックマークは動画の `VideoBookmarkDb` を **path キーで共有** する
//!   (docs/music-integration-plan.md D5.1)。フォーマット (parse/format) も動画と同じ
//!   `video_bookmarks_parser` を使う。再生中の player がチャプターを持つ場合は、同じ
//!   ジャンプパネルへチャプター節も表示する。
//!
//! フルスクリーン内は黒背景ベース統一なので、両パネルとも常にダーク配色で描く。

use crate::video::playback_controls::PlaybackPopup;
#[cfg(windows)]
use crate::video::playback_controls::{
    PlaybackChildKind, PlaybackControlPlace as MusicControlPlace, finish_moved_control,
    overflow_panel_layout,
};
use std::path::Path;

use crate::app::App;
use crate::fs_animation::FsCacheEntry;
use crate::grid_item::GridItem;
use crate::seekbar_wheel::WheelRemainder;
use crate::ui_fullscreen::MusicChromeViewState;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MusicLeftPanelTab {
    #[default]
    Jump,
    Transcript,
}

/// 音楽ビューの表示セッションだけの状態。App の既存 close 境界からも破棄する。
#[derive(Default)]
pub(crate) struct MusicTranscriptPanelSession {
    owner: Option<egui::Id>,
    tab: MusicLeftPanelTab,
    transcript: crate::transcript_panel::TranscriptPanelState,
}
impl MusicTranscriptPanelSession {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
    fn bind(&mut self, owner: egui::Id) {
        if self.owner != Some(owner) {
            self.reset();
            self.owner = Some(owner);
        }
    }
}

fn draw_music_left_panel_tabs(
    ui: &mut egui::Ui,
    header: egui::Rect,
    session: &mut MusicTranscriptPanelSession,
) {
    let mut header_ui = ui.new_child(egui::UiBuilder::new().max_rect(header));
    header_ui.horizontal(|ui| {
        for (tab, label) in [
            (MusicLeftPanelTab::Jump, "ジャンプ"),
            (MusicLeftPanelTab::Transcript, "文字起こし"),
        ] {
            if ui.selectable_label(session.tab == tab, label).clicked() {
                if session.tab != tab {
                    session.transcript.reset();
                }
                session.tab = tab;
            }
        }
    });
}
#[cfg(test)]
mod transcript_session_tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[cfg(windows)]
    fn music_jump_active_row_harness(
        dark: bool,
        strong: bool,
    ) -> egui_kittest::Harness<'static, MusicTranscriptPanelSession> {
        let mut entries = Vec::new();
        for (time, kind, title) in [
            (
                5.0,
                NativeOverlayTimelineMarkerKind::Bookmark,
                "Opening bookmark",
            ),
            (
                20.0,
                NativeOverlayTimelineMarkerKind::Bookmark,
                "Next bookmark",
            ),
            (
                0.0,
                NativeOverlayTimelineMarkerKind::Chapter,
                "Opening chapter",
            ),
            (
                30.0,
                NativeOverlayTimelineMarkerKind::Chapter,
                "Next chapter",
            ),
        ] {
            entries.push(crate::video::native_presenter::NativeOverlayJumpEntry {
                pts_secs: time,
                kind,
                title: Some(title.into()),
                bookmark_id: None,
                thumbnail: None,
            });
        }
        crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(640.0, 460.0))
            .build_ui_state(
                move |root_ui, session| {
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
                        let left = egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(MUSIC_LEFT_PANEL_WIDTH, 460.0),
                        );
                        root_ui.painter().rect_filled(left, 0.0, PANEL_BG);
                        let mut left_ui = root_ui.new_child(egui::UiBuilder::new().max_rect(left));
                        left_ui.set_clip_rect(left);
                        crate::os_theme::apply_dark_ui(&mut left_ui);
                        draw_music_left_panel_tabs(
                            &mut left_ui,
                            egui::Rect::from_min_max(
                                left.min + egui::vec2(8.0, 4.0),
                                egui::pos2(left.right() - 32.0, 30.0),
                            ),
                            session,
                        );
                        let body =
                            egui::Rect::from_min_max(left.min + egui::vec2(0.0, 34.0), left.max);
                        draw_native_jump_panel_body(
                            &mut left_ui,
                            body,
                            &music_jump_panel_options(true),
                            0.0,
                            10.0,
                            10.0,
                            &entries,
                            &std::collections::HashMap::new(),
                            None,
                            &mut None,
                            &mut None,
                            &mut Vec::new(),
                        );
                        let right = egui::Rect::from_min_size(
                            egui::pos2(320.0, 0.0),
                            egui::vec2(320.0, 460.0),
                        );
                        root_ui.painter().rect_filled(right, 0.0, PANEL_BG);
                        let mut right_ui = root_ui.new_child(
                            egui::UiBuilder::new().max_rect(right.shrink2(egui::vec2(12.0, 8.0))),
                        );
                        right_ui.set_clip_rect(right);
                        crate::os_theme::apply_dark_ui(&mut right_ui);
                        right_ui.label(egui::RichText::new("Information").strong());
                        info_row(&mut right_ui, "File", "sample.flac", &mut None);
                        assert_eq!(ctx.global_style().visuals.dark_mode, dark);
                        assert_eq!(ctx.global_style().visuals.text_color(), main_color);
                    });
                },
                MusicTranscriptPanelSession::default(),
            )
    }

    #[cfg(windows)]
    #[test]
    fn music_jump_active_row_dark() {
        let mut harness = music_jump_active_row_harness(true, false);
        harness.run_steps(8);
        harness.snapshot("music_jump_active_row_dark");
    }

    #[cfg(windows)]
    #[test]
    fn music_jump_active_row_light() {
        let mut harness = music_jump_active_row_harness(false, false);
        harness.run_steps(8);
        harness.snapshot("music_jump_active_row_light");
    }

    #[cfg(windows)]
    #[test]
    fn music_jump_active_row_high_contrast() {
        let mut harness = music_jump_active_row_harness(false, true);
        harness.run_steps(8);
        harness.snapshot("music_jump_active_row_high_contrast");
    }

    fn music_transcript_composite_harness(
        dark: bool,
        missing: bool,
    ) -> egui_kittest::Harness<'static, MusicTranscriptPanelSession> {
        use crate::transcript_display::{TranscriptDataState, TranscriptSnapshot};
        let snapshot = if missing {
            TranscriptSnapshot {
                key: "sample.flac".into(),
                ..Default::default()
            }
        } else {
            TranscriptSnapshot {
                key:"sample.flac".into(),state:TranscriptDataState::Stale,
                segments:std::sync::Arc::new(vec![
                    (1000,4000,"この音声ファイルの文字起こしを表示しています。長い文も途中で省略せず、幅に合わせて折り返します。".into()),
                    (5000,9000,"今再生している行を強調し、再生位置に合わせて一覧を送ります。".into()),
                    (10000,14000,"一覧を手で送った後は、再生位置へ戻るボタンで自動送りを再開できます。".into()),
                ]),
                used_audio_stream:Some(0),applied_audio_stream:Some(0),
                ..Default::default()
            }
        };
        crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(640.0, 460.0))
            .build_ui_state(
                move |root_ui, session| {
                    crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                        let ctx = root_ui.ctx().clone();
                        crate::os_theme::apply_resolved(
                            &ctx,
                            if dark {
                                crate::os_theme::ResolvedTheme::Dark
                            } else {
                                crate::os_theme::ResolvedTheme::Light
                            },
                        );
                        root_ui.painter().rect_filled(
                            ctx.content_rect(),
                            0.0,
                            ctx.global_style().visuals.panel_fill,
                        );
                        let main_text_color = ctx.global_style().visuals.text_color();
                        let left = egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(MUSIC_LEFT_PANEL_WIDTH, 460.0),
                        );
                        let right = egui::Rect::from_min_size(
                            egui::pos2(320.0, 0.0),
                            egui::vec2(320.0, 460.0),
                        );
                        for (panel, is_left) in [(left, true), (right, false)] {
                            root_ui.painter().rect_filled(panel, 0.0, PANEL_BG);
                            let edge = if is_left {
                                [panel.right_top(), panel.right_bottom()]
                            } else {
                                [panel.left_top(), panel.left_bottom()]
                            };
                            root_ui
                                .painter()
                                .line_segment(edge, egui::Stroke::new(1.0, PANEL_DIVIDER));
                        }
                        let mut left_ui = root_ui.new_child(egui::UiBuilder::new().max_rect(left));
                        left_ui.set_clip_rect(left);
                        crate::os_theme::apply_dark_ui(&mut left_ui);
                        draw_music_left_panel_tabs(
                            &mut left_ui,
                            egui::Rect::from_min_max(
                                left.min + egui::vec2(8.0, 4.0),
                                egui::pos2(left.right() - 32.0, 30.0),
                            ),
                            session,
                        );
                        let body = egui::Rect::from_min_max(
                            left.min + egui::vec2(8.0, 40.0),
                            left.max - egui::vec2(8.0, 6.0),
                        );
                        let mut body_ui = left_ui.new_child(egui::UiBuilder::new().max_rect(body));
                        body_ui.set_clip_rect(body);
                        crate::transcript_panel::draw_transcript_panel_body(
                            &mut body_ui,
                            &snapshot,
                            1.5,
                            &mut session.transcript,
                        );
                        let mut right_ui = root_ui.new_child(
                            egui::UiBuilder::new().max_rect(right.shrink2(egui::vec2(12.0, 8.0))),
                        );
                        right_ui.set_clip_rect(right);
                        crate::os_theme::apply_dark_ui(&mut right_ui);
                        right_ui.label(egui::RichText::new("情報").strong());
                        right_ui.add_space(12.0);
                        info_row(
                            &mut right_ui,
                            "文字起こし",
                            &crate::transcript_panel::summary_value(&snapshot),
                            &mut None,
                        );
                        assert_eq!(
                            ctx.global_style().visuals.dark_mode,
                            dark,
                            "音楽パネルの暗色設定を main へ漏らさない"
                        );
                        assert_eq!(ctx.global_style().visuals.text_color(), main_text_color);
                    });
                },
                MusicTranscriptPanelSession {
                    tab: MusicLeftPanelTab::Transcript,
                    ..Default::default()
                },
            )
    }

    #[test]
    fn music_transcript_panels_dark_snapshot() {
        let mut harness = music_transcript_composite_harness(true, false);
        harness.run_steps(8);
        harness.snapshot("music_transcript_panels_dark");
    }

    #[test]
    fn music_transcript_panels_light_snapshot() {
        let mut harness = music_transcript_composite_harness(false, false);
        harness.run_steps(8);
        harness.snapshot("music_transcript_panels_light");
    }

    #[test]
    fn music_transcript_missing_composite_keeps_tab_notice_and_right_summary_visible() {
        for dark in [true, false] {
            let mut harness = music_transcript_composite_harness(dark, true);
            harness.run_steps(6);
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 460.0));
            // 右の行ラベルも同じ名前なので、タブを button として特定する。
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
            assert!(notice.right() <= MUSIC_LEFT_PANEL_WIDTH);
            let summary = harness.get_by_label("なし").rect();
            assert!(summary.left() >= 320.0);
            assert!(bounds.contains_rect(summary));
        }
    }

    #[test]
    fn music_transcript_session_is_owned_by_context_and_source_and_resets_on_close() {
        let mut session = MusicTranscriptPanelSession::default();
        let a = egui::Id::unique((1, "a.mp4"));
        session.bind(a);
        session.tab = MusicLeftPanelTab::Transcript;
        session.bind(a);
        assert_eq!(session.tab, MusicLeftPanelTab::Transcript);
        session.bind(egui::Id::unique((2, "a.mp4")));
        assert_eq!(session.tab, MusicLeftPanelTab::Jump);
        session.tab = MusicLeftPanelTab::Transcript;
        session.bind(egui::Id::unique((2, "b.mp4")));
        assert_eq!(session.tab, MusicLeftPanelTab::Jump);
        session.tab = MusicLeftPanelTab::Transcript;
        session.reset();
        assert_eq!(session.tab, MusicLeftPanelTab::Jump);
        assert!(session.owner.is_none());
    }
    #[test]
    fn music_transcript_tab_is_always_visible_and_clickable_in_small_panel() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(320.0, 240.0))
            .build_ui_state(
                |ui, session| {
                    draw_music_left_panel_tabs(
                        ui,
                        egui::Rect::from_min_size(egui::pos2(8.0, 4.0), egui::vec2(270.0, 26.0)),
                        session,
                    );
                },
                MusicTranscriptPanelSession::default(),
            );
        harness.run_steps(4);
        for label in ["ジャンプ", "文字起こし"] {
            assert!(harness.get_by_label(label).rect().right() < 288.0);
        }
        harness.get_by_label("文字起こし").click();
        harness.run_steps(2);
        assert_eq!(harness.state().tab, MusicLeftPanelTab::Transcript);
        harness.get_by_label("ジャンプ").click();
        harness.run_steps(2);
        assert_eq!(harness.state().tab, MusicLeftPanelTab::Jump);
    }

    #[test]
    fn music_transcript_tab_reopens_and_switches_source_at_current_gap() {
        let snapshot = crate::transcript_display::TranscriptSnapshot {
            key: "sample.flac".into(),
            state: crate::transcript_display::TranscriptDataState::Available,
            segments: std::sync::Arc::new(
                (0..300)
                    .map(|row| (row * 2000, row * 2000 + 1000, format!("発話{row}")))
                    .collect(),
            ),
            ..Default::default()
        };
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(320.0, 460.0))
            .build_ui_state(
                |ui,
                 (session, snapshot, position): &mut (
                    MusicTranscriptPanelSession,
                    crate::transcript_display::TranscriptSnapshot,
                    f64,
                )| {
                    session.bind(egui::Id::unique((1, &snapshot.key)));
                    draw_music_left_panel_tabs(
                        ui,
                        egui::Rect::from_min_size(egui::pos2(8.0, 4.0), egui::vec2(270.0, 26.0)),
                        session,
                    );
                    if session.tab == MusicLeftPanelTab::Transcript {
                        let body = egui::Rect::from_min_max(
                            egui::pos2(8.0, 40.0),
                            egui::pos2(312.0, 454.0),
                        );
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
                        child.set_clip_rect(body);
                        crate::transcript_panel::draw_transcript_panel_body(
                            &mut child,
                            snapshot,
                            *position,
                            &mut session.transcript,
                        );
                    }
                },
                (MusicTranscriptPanelSession::default(), snapshot, 119.5),
            );
        harness.run_steps(4);
        for boundary in 0..3 {
            if boundary == 1 {
                // パネルのclose/hideは既存のsession境界で破棄する。
                harness.state_mut().0.reset();
                harness.state_mut().2 = 399.5;
            } else if boundary == 2 {
                harness.state_mut().1.key = "next.flac".into();
            }
            harness.run_steps(2);
            assert_eq!(harness.state().0.tab, MusicLeftPanelTab::Jump);
            harness.get_by_label("文字起こし").click();
            harness.run_steps(2);
            let (following, layout) = harness.state().0.transcript.scroll_state_for_test();
            assert!(following);
            assert!(layout.unwrap().offset.y > if boundary == 0 { 1000.0 } else { 5000.0 });
        }
    }
}
// 音楽ビューはメイン egui ctx (アプリテーマ = Light になり得る) に描くため、egui 既定の
// `on_hover_text` はツールチップが明色になる。動画 native HUD (専用ダーク ctx) と見た目を
// 揃えるため、ctx テーマに依らずダーク枠で描く `hover_tip_dark` を使う。
#[cfg(windows)]
use crate::ui_helpers::HoverTipExt;
// native_presenter (アイコン描画 / ジャンプパネル / ダイアログ helper) は cfg(windows)
// モジュール。これらを使う描画 fn (draw_music_bookmark_ui / draw_music_bottom_hud) も
// cfg(windows) + 非 Windows no-op stub にしている (review-v2.3.0 P3)。
#[cfg(windows)]
use crate::video::native_presenter::overlay_draw::{
    NativeJumpPanelOptions, draw_native_bookmark_title_editor, draw_native_bulk_bookmark_dialog,
    draw_native_jump_panel_body, draw_norm_popup, draw_overlay_arrow_icon,
    draw_overlay_bookmark_icon, draw_overlay_button_bg, draw_overlay_continuous_icon,
    draw_overlay_loop_icon, draw_overlay_pause_icon, draw_overlay_play_icon,
    draw_overlay_replay_icon, draw_overlay_skip_to_marker_icon, draw_overlay_speaker_icon,
    draw_overlay_speed_control, draw_overlay_volume_slider, draw_part_popup,
    finish_part_popup_controls, part_button_color,
};
#[cfg(windows)]
use crate::video::native_presenter::{
    NativeOverlayCommand, NativeOverlayJumpEntry, NativeOverlayTimelineMarkerKind,
    draw_native_audio_track_menu,
};

pub(crate) fn music_audio_track_selector_id(
    ui_id: egui::Id,
    fs_idx: usize,
    path: &std::path::Path,
) -> egui::Id {
    ui_id.with(("music_audio_track_menu", fs_idx, path))
}

pub(crate) fn music_audio_track_popup_open(
    ctx: &egui::Context,
    ui_id: egui::Id,
    fs_idx: usize,
    path: &std::path::Path,
) -> bool {
    let id = music_audio_track_selector_id(ui_id, fs_idx, path);
    ctx.data(|data| data.get_temp::<bool>(id).unwrap_or(false))
}

#[cfg(all(windows, feature = "test-script"))]
pub(crate) fn test_script_music_audio_track_popup_open(ctx: &egui::Context) -> bool {
    ctx.data(|data| {
        data.get_temp::<egui::Id>(egui::Id::unique("test_script_music_audio_track_popup_id"))
            .and_then(|id| data.get_temp::<bool>(id))
            .unwrap_or(false)
    })
}

#[cfg(windows)]
fn consume_music_popup_wheel(ctx: &egui::Context) {
    ctx.input_mut(|input| {
        input.smooth_scroll_delta = egui::Vec2::ZERO;
        input
            .events
            .retain(|event| !matches!(event, egui::Event::MouseWheel { .. }));
    });
}

#[cfg(windows)]
pub(crate) fn draw_music_audio_track_selector(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    rows: &[crate::video::audio_track_ui::AudioTrackRow],
    interactive: bool,
    id: egui::Id,
) -> Option<usize> {
    if rows.len() < 2 {
        return None;
    }
    let mut open = interactive
        && ui
            .ctx()
            .data_mut(|data| data.get_temp::<bool>(id).unwrap_or(false));
    let response = ui.interact(
        rect,
        id.with("button"),
        if interactive {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    #[cfg(feature = "test-script")]
    crate::test_script::register_clickable_widget("music_audio_track_button", &response);
    let painter = ui.painter_at(rect);
    draw_overlay_button_bg(&painter, rect, interactive && response.hovered(), open);
    let ordinal = rows
        .iter()
        .find(|row| row.is_current)
        .map_or(1, |row| row.ordinal);
    painter.text(
        egui::pos2(rect.center().x, rect.center().y + 4.0),
        egui::Align2::CENTER_CENTER,
        format!("音声 {ordinal}"),
        crate::ui_fonts::hud_text_font(12.0),
        egui::Color32::from_gray(226),
    );
    if interactive && response.clicked() {
        open = !open;
    }
    let mut commands = Vec::new();
    let mut menu_rect = None;
    if open {
        let screen = ui.ctx().viewport_rect();
        draw_native_audio_track_menu(
            ui.ctx(),
            screen,
            rect,
            rows,
            id.with("popup"),
            &mut open,
            &mut menu_rect,
            &mut commands,
            #[cfg(feature = "test-script")]
            None,
        );
        if let Some(rect) = menu_rect {
            crate::cvd_sim::add_indicator_obstacle(ui.ctx(), rect);
        }
        // A popup above the HUD owns wheel input for the entire frame.
        let before = ui.ctx().input(|input| input.events.len());
        consume_music_popup_wheel(ui.ctx());
        // This list advances from raw events, unlike the speed popup's ScrollArea.
        ui.ctx().input_mut(|input| {
            if input.events.len() < before {
                crate::wheel_input::finish_raw_wheel_consumption(input);
            }
        });
    }
    ui.ctx().data_mut(|data| data.insert_temp(id, open));
    #[cfg(feature = "test-script")]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("test_script_music_audio_track_popup_id"),
            id,
        )
    });
    commands.into_iter().find_map(|command| match command {
        NativeOverlayCommand::SelectAudioTrack { stream_index } => Some(stream_index),
        _ => None,
    })
}

/// 左パネル (ブックマーク) の幅。画像補正パネル (`LEFT_PANEL_WIDTH`) と揃える。
pub(crate) const MUSIC_LEFT_PANEL_WIDTH: f32 = 292.0;
/// 右パネル (音楽情報 + タグ) の幅。動画 native の右メタデータパネル
/// (`native_metadata_panel_width()` = 430) に揃え、video↔audio 切替で幅が
/// ジャンプしないようにする (Inc 7 ④)。
pub(crate) const MUSIC_RIGHT_PANEL_WIDTH: f32 = 430.0;
/// 下 HUD の高さ (seek 行 + コントロール行、常時表示、Inc 5 FB で動画寄りに)。
pub(crate) const MUSIC_HUD_HEIGHT: f32 = 62.0;

const PANEL_BG: egui::Color32 = egui::Color32::from_rgba_premultiplied(16, 16, 20, 235);
const PANEL_DIVIDER: egui::Color32 = egui::Color32::from_rgba_premultiplied(255, 255, 255, 40);
const TITLE_BG: egui::Color32 = egui::Color32::from_rgba_premultiplied(28, 28, 36, 240);
const LABEL_COLOR: egui::Color32 = egui::Color32::from_rgb(150, 168, 205);
const VALUE_COLOR: egui::Color32 = egui::Color32::from_rgb(228, 230, 236);
const LINK_COLOR: egui::Color32 = egui::Color32::from_rgb(115, 180, 255);
const TITLE_H: f32 = 30.0;

fn draw_music_panel_close_icon(painter: &egui::Painter, rect: egui::Rect) {
    let c = rect.center();
    let d = rect.width().min(rect.height()) * 0.22;
    let stroke = egui::Stroke::new(1.7, egui::Color32::from_gray(225));
    painter.line_segment(
        [egui::pos2(c.x - d, c.y - d), egui::pos2(c.x + d, c.y + d)],
        stroke,
    );
    painter.line_segment(
        [egui::pos2(c.x + d, c.y - d), egui::pos2(c.x - d, c.y + d)],
        stroke,
    );
}

/// ツールチップにショートカットを併記する ("ミュート" + Some("M") → "ミュート [M]")。
/// 動画 native HUD の `native_label_with_shortcut` 相当。未割り当て (None / 空) はラベルのみ。
fn label_with_shortcut(label: &str, chord: Option<&str>) -> String {
    crate::keymap::format_shortcut_label(label, chord)
}

/// 秒を `mm:ss` / `h:mm:ss` に整形する (負値は 0)。
fn format_hms(secs: f64) -> String {
    let total = secs.max(0.0).floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(all(test, windows))]
mod time_millis_1354_tests {
    use super::*;

    #[test]
    fn time_millis_1354_unknown_duration_keeps_position() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let mut chrome = music_hud_snapshot_chrome();
            chrome.video_time_show_millis = true;
            chrome.duration_secs = 0.0;
            let measure = |text: &str| {
                ui.painter()
                    .layout_no_wrap(
                        text.into(),
                        crate::ui_fonts::hud_text_font(14.0),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x
            };
            for (position, expected) in [
                (83.678, "1:23.678"),
                (599.0, "9:59.000"),
                (600.0, "10:00.000"),
                (3600.0, "1:00:00.000"),
                (5025.678, "1:23:45.678"),
            ] {
                chrome.position_secs = position;
                let metrics = measure_music_hud_row(ui, &chrome, &[]);
                assert_eq!(metrics.short_time, expected);
                assert_eq!(metrics.time_text, format!("{expected} / 0:00"));
                assert!(
                    metrics.widths[MusicHudItem::Time as usize].unwrap()
                        >= measure(&metrics.time_text)
                );
                assert!(metrics.short_width >= measure(&metrics.short_time));
                let mut saw_full = false;
                let mut saw_short = false;
                for width in 100..=2000 {
                    let row =
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 28.0));
                    let layout = music_hud_row_layout(row, metrics.clone());
                    if let Some(rect) = layout.rects[MusicHudItem::Time as usize] {
                        assert!(measure(&layout.time_text) <= rect.width() + 0.001);
                        saw_full |= layout.time_text == metrics.time_text;
                        saw_short |= layout.time_text == metrics.short_time;
                    }
                }
                assert!(saw_full && saw_short);
            }
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    fn time_millis_1354_music_full_short_legacy_and_stable_widths() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let mut chrome = music_hud_snapshot_chrome();
            chrome.position_secs = 83.678;
            chrome.duration_secs = 9296.0;
            let legacy = measure_music_hud_row(ui, &chrome, &[]);
            assert_eq!(legacy.time_text, "1:23 / 2:34:56");
            assert_eq!(legacy.short_time, "1:23");
            chrome.video_time_show_millis = true;
            let early = measure_music_hud_row(ui, &chrome, &[]);
            assert_eq!(early.time_text, "1:23.678 / 2:34:56");
            chrome.position_secs = 5025.678;
            let long = measure_music_hud_row(ui, &chrome, &[]);
            assert_eq!(long.time_text, "1:23:45.678 / 2:34:56");
            assert_eq!(early.widths, long.widths);
            assert_eq!(early.short_width, long.short_width);
            let mut saw_short = false;
            for width in 100..=2000 {
                let row =
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width as f32, 28.0));
                let layout = music_hud_row_layout(row, long.clone());
                saw_short |= layout.time_text == "1:23:45.678"
                    && layout.rects[MusicHudItem::Time as usize].is_some();
                for (i, a) in layout.rects.iter().enumerate() {
                    if let Some(a) = a {
                        assert!(a.left() >= -0.001 && a.right() <= width as f32 + 0.001);
                        for b in layout.rects.iter().skip(i + 1).flatten() {
                            let overlap = a.intersect(*b);
                            assert!(overlap.width() <= 0.001 || overlap.height() <= 0.001);
                        }
                    }
                }
            }
            assert!(saw_short);
        });
        crate::egui_output::discard_headless_output(output);
    }
}

/// 音楽ビュー左パネルの表示オプション。
///
/// 通常の音声ファイルは従来どおりブックマークだけを見出しなしで表示する。再生中の
/// player がチャプターを持つ場合だけ、チャプター節と種別見出しを追加する。
#[cfg(windows)]
fn music_jump_panel_options(has_chapters: bool) -> NativeJumpPanelOptions<'static> {
    NativeJumpPanelOptions {
        title: "ブックマーク",
        empty_text: "ブックマークはありません",
        show_pin_button: false,
        show_bulk_button: true,
        show_pins: false,
        show_chapters: has_chapters,
        show_section_headers: has_chapters,
        show_thumbnails: false,
    }
}

/// ブックマークと player のチャプターを共有ジャンプパネル用 entry に変換する。
/// `draw_native_jump_panel_body` は種別ごとに section 化するが、元 entry 自体も時刻順に
/// 揃えておき、各 section 内の順序と同時刻時の扱いを決定的にする。
#[cfg(windows)]
fn build_music_jump_entries(
    bookmarks: &[crate::video_bookmarks::VideoBookmarkMeta],
    chapters: &[crate::video::decoder::Chapter],
) -> Vec<NativeOverlayJumpEntry> {
    let mut entries: Vec<NativeOverlayJumpEntry> = bookmarks
        .iter()
        .map(|bookmark| NativeOverlayJumpEntry {
            pts_secs: bookmark.pts_secs,
            kind: NativeOverlayTimelineMarkerKind::Bookmark,
            title: bookmark.title.clone(),
            bookmark_id: Some(bookmark.id),
            thumbnail: None,
        })
        .collect();
    entries.extend(chapters.iter().map(|chapter| NativeOverlayJumpEntry {
        pts_secs: chapter.start_secs,
        kind: NativeOverlayTimelineMarkerKind::Chapter,
        title: chapter.title.clone(),
        bookmark_id: None,
        thumbnail: None,
    }));
    entries.sort_by(|a, b| {
        a.pts_secs
            .partial_cmp(&b.pts_secs)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    entries
}

/// J/K マーカーナビの seek 結果。`Marker` = 具体的なブックマーク秒へ、`Start` = 前ブックマークが
/// 無い J キーのフォールバックで先頭 0.0 へ。
#[derive(Debug, Clone, Copy, PartialEq)]
enum MusicMarkerJump {
    Marker(f64),
    Start,
}

/// 音楽の表示用の秒へ変換する薄い入口。移動判断は動画と共有する。
fn music_marker_target(
    starts: &[f64],
    pos: f64,
    landed: Option<f64>,
    forward: bool,
) -> Option<MusicMarkerJump> {
    match crate::video_bookmarks::marker_target(starts, pos, landed, forward)? {
        crate::video_bookmarks::MarkerTarget::Marker(i) => Some(MusicMarkerJump::Marker(starts[i])),
        crate::video_bookmarks::MarkerTarget::Start => Some(MusicMarkerJump::Start),
    }
}

/// bitrate (bps) を "320 kbps" / "1.4 Mbps" 風に整形する。
fn format_bitrate(bit_rate_bps: i64) -> String {
    if bit_rate_bps <= 0 {
        return "-".to_string();
    }
    if bit_rate_bps >= 1_000_000 {
        format!("{:.1} Mbps", bit_rate_bps as f64 / 1_000_000.0)
    } else {
        format!("{} kbps", (bit_rate_bps as f64 / 1000.0).round() as i64)
    }
}

fn format_sample_rate(sr: u32) -> String {
    if sr == 0 {
        return "-".to_string();
    }
    if sr % 1000 == 0 {
        format!("{} kHz", sr / 1000)
    } else {
        format!("{:.1} kHz", sr as f64 / 1000.0)
    }
}

fn format_channels(ch: u16) -> String {
    match ch {
        0 => "-".to_string(),
        1 => "1 (モノラル)".to_string(),
        2 => "2 (ステレオ)".to_string(),
        n => format!("{n} ch"),
    }
}

/// ラベル + 値の 1 行を描く。値は折り返しと改行を保持し、HTTP(S) URL をリンク化する。
/// クリックされた最初の URL は `clicked_url` へ返し、呼び出し側で再生停止後に開く。
fn info_row(ui: &mut egui::Ui, label: &str, value: &str, clicked_url: &mut Option<String>) {
    if crate::ui_text_links::find_http_urls(value).is_empty() {
        // URL のない既存行は従来の inline layout を維持する。
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(egui::RichText::new(label).color(LABEL_COLOR).size(12.0));
            ui.label(egui::RichText::new(value).color(VALUE_COLOR).size(13.0));
        });
        ui.add_space(2.0);
        return;
    }

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(egui::RichText::new(label).color(LABEL_COLOR).size(12.0));
        ui.vertical(|ui| {
            ui.set_width(ui.available_width());
            if let Some(url) = crate::ui_text_links::draw_text_with_links(
                ui,
                value,
                crate::ui_fonts::user_text_font(13.0),
                VALUE_COLOR,
                LINK_COLOR,
            ) && clicked_url.is_none()
            {
                *clicked_url = Some(url);
            }
        });
    });
    ui.add_space(2.0);
}

/// 音楽ビューの左右パネルに明示クローズを出すか。
///
/// 判定に使うのは表示モードではなく **open owner**。touch handle は Hover でも明示 open を
/// 作るので、モードで判定すると「タッチで開いたパネルを閉じる手段が無い」経路ができる
/// (実機 2026-08-09、右パネルで実際に起きた)。左右で同じ規則を使うことが不変条件なので、
/// 両パネルの描画をこの 1 関数へ通す。
pub(crate) fn music_side_panel_close_visible(
    mode: crate::settings::FsSidePanelMode,
    open_state: crate::ui_helpers::MetadataPanelOpenState,
) -> bool {
    crate::ui_helpers::metadata_panel_explicit_shown(mode, open_state)
}

/// One geometry source for drawing the existing music HUD arrows and modal shielding.
#[cfg(not(windows))]
pub(crate) fn music_file_navigation_rects(hud: egui::Rect) -> [egui::Rect; 2] {
    let button = 28.0;
    let gap = 8.0;
    let x = hud.left() + 10.0 + 4.0 * (button + gap) + 8.0;
    let y = (hud.top() + 22.0 + hud.bottom()) * 0.5 - button * 0.5;
    [
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(button, button)),
        egui::Rect::from_min_size(egui::pos2(x + button + gap, y), egui::vec2(button, button)),
    ]
}

/// The caller owns the displayed target. A passive snapshot must never consult
/// the projected player's scan just because their context-local indices match.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MusicHudPresentation {
    Interactive,
    Disabled,
    Passive,
    NormalizeScan,
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MusicHudItem {
    Start,
    Play,
    Loop,
    AbRepeat,
    Continuous,
    Prev,
    Next,
    PrevMarker,
    NextMarker,
    Time,
    Speed,
    Track,
    Mute,
    Norm,
    Part,
    Fx,
    Volume,
    Db,
    Limiter,
    More,
}

#[cfg(windows)]
const MUSIC_HUD_ITEMS: [MusicHudItem; 20] = [
    MusicHudItem::Start,
    MusicHudItem::Play,
    MusicHudItem::Loop,
    MusicHudItem::AbRepeat,
    MusicHudItem::Continuous,
    MusicHudItem::Prev,
    MusicHudItem::Next,
    MusicHudItem::PrevMarker,
    MusicHudItem::NextMarker,
    MusicHudItem::Time,
    MusicHudItem::Speed,
    MusicHudItem::Track,
    MusicHudItem::Mute,
    MusicHudItem::Norm,
    MusicHudItem::Part,
    MusicHudItem::Fx,
    MusicHudItem::Volume,
    MusicHudItem::Db,
    MusicHudItem::Limiter,
    MusicHudItem::More,
];

#[cfg(windows)]
#[derive(Clone)]
struct MusicHudRowLayout {
    rects: [Option<egui::Rect>; 20],
    time_text: String,
    full_time: String,
    hidden: Vec<MusicHudItem>,
    nominal_widths: [Option<f32>; 20],
}

#[cfg(windows)]
impl MusicHudRowLayout {
    fn navigation(&self) -> [egui::Rect; 2] {
        [
            self.rects[MusicHudItem::Prev as usize].unwrap(),
            self.rects[MusicHudItem::Next as usize].unwrap(),
        ]
    }
}

/// Text and nominal control widths are measured once per displayed chrome.
#[cfg(windows)]
#[derive(Clone)]
struct MusicHudRowMetrics {
    widths: [Option<f32>; 20],
    time_text: String,
    short_time: String,
    short_width: f32,
}

#[cfg(windows)]
impl MusicHudRowMetrics {
    fn new(
        time_text: String,
        time_width: f32,
        short_time: String,
        short_width: f32,
        has_tracks: bool,
    ) -> Self {
        use MusicHudItem::*;
        let mut widths = [Some(28.0); 20];
        widths[More as usize] = None;
        widths[Time as usize] = Some(time_width.max(132.0));
        widths[Speed as usize] = Some(28.0 * 1.55);
        widths[Track as usize] = has_tracks.then_some(62.0);
        widths[Volume as usize] = Some(144.0);
        widths[Db as usize] = Some(60.0);
        widths[Limiter as usize] = Some(14.0);
        Self {
            widths,
            time_text,
            short_time,
            short_width,
        }
    }
}

#[cfg(windows)]
fn measure_music_hud_row(
    ui: &egui::Ui,
    chrome: &MusicChromeViewState,
    tracks: &[crate::video::audio_track_ui::AudioTrackRow],
) -> MusicHudRowMetrics {
    use MusicHudItem::*;
    let measure = |text: &str, size| {
        ui.painter()
            .layout_no_wrap(
                text.into(),
                crate::ui_fonts::hud_text_font(size),
                egui::Color32::WHITE,
            )
            .size()
            .x
    };
    let text = format!(
        "{} / {}",
        crate::video_jump::format_playback_position(
            chrome.position_secs,
            chrome.video_time_show_millis,
            format_hms
        ),
        format_hms(chrome.duration_secs)
    );
    let short = crate::video_jump::format_playback_position(
        chrome.position_secs,
        chrome.video_time_show_millis,
        format_hms,
    );
    let (time_width, short_width) = if chrome.video_time_show_millis {
        crate::video_jump::playback_time_widths(
            ui.painter(),
            chrome.position_secs,
            chrome.duration_secs,
            &format_hms(chrome.duration_secs),
        )
    } else {
        (measure(&text, 14.0), measure(&short, 14.0))
    };
    let mut metrics = MusicHudRowMetrics::new(
        text.clone(),
        time_width,
        short.clone(),
        short_width,
        tracks.len() >= 2,
    );
    for (item, text, size) in [
        (
            Speed,
            crate::video::clock::format_playback_speed(chrome.playback_speed),
            12.0,
        ),
        (Norm, "Norm".into(), 11.0),
        (Part, "Part".into(), 11.0),
        (
            Db,
            crate::video::native_presenter::format_video_volume_db_compact(chrome.volume),
            13.0,
        ),
        (
            Track,
            format!(
                "音声 {}",
                tracks
                    .iter()
                    .find(|row| row.is_current)
                    .map_or(1, |row| row.ordinal)
            ),
            12.0,
        ),
    ] {
        if let Some(width) = &mut metrics.widths[item as usize] {
            *width = width.max(measure(&text, size));
        }
    }
    let control_width = metrics.widths[Norm as usize]
        .unwrap()
        .max(metrics.widths[Part as usize].unwrap());
    metrics.widths[Norm as usize] = Some(control_width);
    metrics.widths[Part as usize] = Some(control_width);
    metrics
}

/// Keep the released pixel positions when the complete playback row fits.
/// Both clusters are resolved here; draw and input never allocate their own slots.
#[cfg(windows)]
fn music_hud_legacy_playback_layout(
    hud: egui::Rect,
    metrics: &MusicHudRowMetrics,
) -> Option<MusicHudRowLayout> {
    use MusicHudItem::*;
    let cy = (hud.top() + 22.0 + hud.bottom()) * 0.5;
    let rect =
        |x, width| egui::Rect::from_min_size(egui::pos2(x, cy - 14.0), egui::vec2(width, 28.0));
    let mut slots = [None; 20];
    let mut x = hud.left() + 10.0;
    for item in MUSIC_HUD_ITEMS.into_iter().take(9) {
        if matches!(item, Loop | PrevMarker) {
            x += 8.0;
        }
        let width = metrics.widths[item as usize]?;
        slots[item as usize] = Some(rect(x, width));
        x += width + 8.0;
    }
    let mut right = hud.right() - 10.0;
    for item in MUSIC_HUD_ITEMS.into_iter().skip(9).rev() {
        if let Some(width) = metrics.widths[item as usize] {
            slots[item as usize] = Some(rect(right - width, width));
            right -= width;
            if !matches!(item, Limiter | Time) {
                right -= 8.0;
            }
        }
    }
    if slots[Time as usize]?.left() >= x {
        Some(MusicHudRowLayout {
            rects: slots,
            time_text: metrics.time_text.clone(),
            full_time: metrics.time_text.clone(),
            hidden: Vec::new(),
            nominal_widths: metrics.widths,
        })
    } else {
        // Any omission belongs to the shared priority order, including tracks.
        None
    }
}

/// One frame-local layout owner for playback, passive chrome, and modal scanning.
/// No stored compact state or viewport minimum width is needed.
#[cfg(windows)]
fn music_hud_row_layout(hud: egui::Rect, metrics: MusicHudRowMetrics) -> MusicHudRowLayout {
    music_hud_row_layout_reserved(hud, metrics, false)
}

#[cfg(windows)]
fn music_hud_row_layout_reserved(
    hud: egui::Rect,
    metrics: MusicHudRowMetrics,
    reserve_more: bool,
) -> MusicHudRowLayout {
    use MusicHudItem::*;
    if let Some(layout) = music_hud_legacy_playback_layout(hud, &metrics) {
        return layout;
    }
    let area = hud.width().max(0.0);
    let padding = 10.0_f32.min(area * 0.1);
    let available = (area - 2.0 * padding).max(0.0);
    let core_count = 4.0
        + f32::from(u8::from(reserve_more))
        + usize::from(metrics.widths[Track as usize].is_some()) as f32;
    let gap = 8.0_f32.min(available / (core_count + 1.0));
    let mut widths = metrics.widths;
    widths[More as usize] = reserve_more.then_some(28.0);
    let total = |widths: &[Option<f32>; 20]| {
        widths.iter().flatten().sum::<f32>()
            + gap * widths.iter().flatten().count().saturating_sub(1) as f32
    };
    let drop_order = [
        Part, Fx, Limiter, Db, Speed, Norm, Continuous, AbRepeat, Loop, Volume, NextMarker,
        PrevMarker, Start,
    ];
    for item in drop_order {
        if total(&widths) <= available {
            break;
        }
        widths[item as usize] = None;
    }
    if !reserve_more
        && drop_order.into_iter().any(|item| {
            !matches!(item, Limiter | Db)
                && metrics.widths[item as usize].is_some()
                && widths[item as usize].is_none()
        })
    {
        return music_hud_row_layout_reserved(hud, metrics, true);
    }
    let full_time = metrics.time_text.clone();
    let mut time_text = metrics.time_text;
    if total(&widths) > available {
        widths[Time as usize] = Some(metrics.short_width);
        time_text = metrics.short_time;
    }
    if total(&widths) > available {
        widths[Time as usize] = None;
    }
    if total(&widths) > available {
        let button = (available - gap * (core_count - 1.0)).max(0.0) / core_count;
        for width in widths.iter_mut().flatten() {
            *width = button;
        }
    }
    let cy = (hud.top() + 22.0 + hud.bottom()) * 0.5;
    let mut rects = [None; 20];
    let mut x = hud.left() + padding;
    for item in MUSIC_HUD_ITEMS.into_iter().take(9) {
        if let Some(width) = widths[item as usize] {
            rects[item as usize] = Some(egui::Rect::from_min_size(
                egui::pos2(x, cy - 14.0),
                egui::vec2(width, 28.0),
            ));
            x += width + gap;
        }
    }
    let mut right = hud.right() - padding;
    for item in MUSIC_HUD_ITEMS.into_iter().skip(9).rev() {
        if let Some(width) = widths[item as usize] {
            rects[item as usize] = Some(egui::Rect::from_min_size(
                egui::pos2(right - width, cy - 14.0),
                egui::vec2(width, 28.0),
            ));
            right -= width + gap;
        }
    }
    let hidden = MUSIC_HUD_ITEMS
        .into_iter()
        .filter(|item| {
            metrics.widths[*item as usize].is_some()
                && (rects[*item as usize].is_none()
                    || matches!(item, Time) && time_text != full_time)
        })
        .collect();
    MusicHudRowLayout {
        rects,
        time_text,
        full_time,
        hidden,
        nominal_widths: metrics.widths,
    }
}

/// Shared by the real HUD and snapshots. Only arrows are registered later by
/// the existing producer above the progress overlay; all other widgets are inert.
#[cfg(windows)]
fn draw_music_scan_row(
    ui: &mut egui::Ui,
    hud: egui::Rect,
    fs_idx: usize,
    chrome: &MusicChromeViewState,
    layout: &MusicHudRowLayout,
    tracks: &[crate::video::audio_track_ui::AudioTrackRow],
    track_id: egui::Id,
    limiter_visible: bool,
) -> [egui::Rect; 2] {
    let _ = draw_music_playback_row(
        ui,
        hud,
        fs_idx,
        chrome,
        layout,
        tracks,
        track_id,
        limiter_visible,
        MusicHudPresentation::NormalizeScan,
        &crate::keymap::Keymap::empty(),
        &mut None,
        &mut false,
    );
    layout.navigation()
}

/// The same HUD widgets are drawn once: in normal playback, or above the scan overlay.
#[cfg(windows)]
fn draw_music_file_navigation(
    ui: &egui::Ui,
    rects: [egui::Rect; 2],
    fs_idx: usize,
    sense: egui::Sense,
    shortcuts: [Option<&str>; 2],
    scan_overlay: bool,
) -> Option<i32> {
    let mut navigation = None;
    for (index, (name, label, delta)) in [
        ("music_hud_prevfile", "前の項目", -1),
        ("music_hud_nextfile", "次の項目", 1),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = rects[index];
        let response = ui
            .interact(rect, ui.scope_id().with((name, fs_idx)), sense)
            .hover_tip_dark(label_with_shortcut(label, shortcuts[index]));
        // Scan layout can allocate less than the icon's fixed 12pt width.
        // Paint and input must stay within the same slot at every HUD width.
        let painter = if scan_overlay || rect.width() < 12.0 {
            ui.painter().with_clip_rect(rect)
        } else {
            ui.painter().clone()
        };
        if scan_overlay {
            // Keep navigation legible above the dimmed progress backdrop. Its
            // reserved slot does not overlap any other bottom-row item.
            painter.rect_filled(rect, 4.0, egui::Color32::from_gray(20));
        }
        draw_overlay_button_bg(&painter, rect, response.hovered(), false);
        draw_overlay_arrow_icon(&painter, rect, delta);
        if response.clicked() {
            navigation = Some(delta);
        }
    }
    navigation
}

impl App {
    // ───────────────────────── ブックマークのデータ操作 ─────────────────────────

    /// 現在の音声パスのブックマークをキャッシュへ読み込む (path 変化時のみ再取得)。
    /// 動画と同じ `VideoBookmarkDb` を path キーで共有する (D5.1)。
    pub(crate) fn ensure_music_bookmarks_loaded(&mut self, path: &Path) {
        if self.music_bookmarks_loaded_for.as_deref() == Some(path) {
            return;
        }
        self.reload_music_bookmarks(path);
    }

    fn reload_music_bookmarks(&mut self, path: &Path) {
        self.music_bookmarks = self
            .video_bookmark_db
            .as_ref()
            .map(|db| db.list_marker_entries(path))
            .unwrap_or_default();
        self.music_bookmarks_loaded_for = Some(path.to_path_buf());
        // 改名ダイアログ中の項目が消えていたら編集状態を解除する。
        // (ダイアログ state は native_presenter 型のため cfg(windows))
        #[cfg(windows)]
        if let Some(edit) = self.music_bookmark_title_edit.as_ref()
            && !self.music_bookmarks.iter().any(|b| b.id == edit.id)
        {
            self.music_bookmark_title_edit = None;
        }
    }

    fn music_player_position(&self, fs_idx: usize) -> Option<f64> {
        match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => Some(player.position().max(0.0)),
            _ => None,
        }
    }

    /// 音楽ビューの全 seek はこの helper に集約する (HUD シークバー / ブックマークジャンプ /
    /// timeline クリック / コマンド翻訳)。seek 後にブックマーク区間ループの `loop_target_secs`
    /// を再計算するため `apply_music_loop_mode` を必ず通す (旧区間の target 残留を防ぐ、Codex P2)。
    pub(crate) fn music_seek_to(&mut self, fs_idx: usize, secs: f64) {
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.seek(
                secs.max(0.0),
                crate::video::SeekPlayback::PreserveIntent,
                crate::video::SeekOrigin::User,
            );
        }
        self.apply_music_loop_mode(fs_idx);
    }

    /// A direct waveform gesture acknowledges all moves through its own resulting seek.
    pub(crate) fn music_seek_waveform(&mut self, fs_idx: usize, secs: f64) {
        self.music_seek_to(fs_idx, secs);
        if self.music_timeline_is_current_source(fs_idx)
            && let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx)
        {
            self.music_timeline_cache
                .note_moves(player.playback_moves());
            self.music_timeline_reanchor_playhead_once = false;
        }
    }

    /// Sample without consuming: hidden views, invalid layout and waveform gestures keep backlog.
    pub(crate) fn music_timeline_center_sample(
        &self,
        fs_idx: usize,
        duration: f64,
        row_secs: f64,
        viewport_h: f32,
    ) -> Option<(
        Option<crate::video::playback_moves::PlaybackMoves>,
        Option<f32>,
    )> {
        if !self.music_timeline_owns_source(fs_idx)
            || ((!duration.is_finite() || duration <= 0.0)
                && !self.music_timeline_reanchor_playhead_once)
        {
            return None;
        }
        let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) else {
            return None;
        };
        let ready = player.info().is_some() && self.music_timeline_is_current_source(fs_idx);
        if !ready && !self.music_timeline_reanchor_playhead_once {
            return None;
        }
        let position = player.marker_selection_position_secs();
        let offset = crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
            position, duration, row_secs, viewport_h,
        )?;
        let moves = ready.then(|| player.playback_moves());
        let center = self.music_timeline_reanchor_playhead_once
            || moves
                .is_some_and(|moves| self.music_timeline_cache.needs_move_center(moves, position));
        Some((moves, center.then_some(offset)))
    }

    pub(crate) fn music_timeline_consume_sample(
        &mut self,
        fs_idx: usize,
        moves: Option<crate::video::playback_moves::PlaybackMoves>,
    ) {
        if !self.music_timeline_owns_source(fs_idx) {
            return;
        }
        if let Some(moves) = moves {
            if !self.music_timeline_is_current_source(fs_idx) {
                return;
            }
            self.music_timeline_cache.note_moves(moves);
        }
        self.music_timeline_reanchor_playhead_once = false;
    }

    /// 相対シーク (現在位置 + delta を [0, duration] にクランプして seek)。←→ シークキーの実体で、
    /// 動画 `seek_relative` の音声版。seek 後のループ target 再計算のため `music_seek_to` に集約する。
    pub(crate) fn music_seek_relative(&mut self, fs_idx: usize, delta_secs: f64) {
        let (pos, dur) = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => (
                player.user_seek_base_secs().max(0.0),
                player.duration().max(0.0),
            ),
            _ => return,
        };
        let target = if dur > 0.0 {
            (pos + delta_secs).clamp(0.0, dur)
        } else {
            (pos + delta_secs).max(0.0)
        };
        self.music_seek_to(fs_idx, target);
    }

    /// 頭出し (先頭 0.0 へ seek + 即再生)。下 HUD の 頭出しボタンと W キー (VideoSeekStart) の
    /// 共通実体。明示的な再生開始として seek する。先に内部 Play を送ると
    /// EOF が Seeking へ進んでしまい、UserPlay の登録境界を失うため送らない。
    pub(crate) fn music_seek_start(&mut self, fs_idx: usize) {
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            player.seek(
                0.0,
                crate::video::SeekPlayback::StartPlayback,
                crate::video::SeekOrigin::User,
            );
        }
        self.apply_music_loop_mode(fs_idx);
    }

    /// 音楽ビューの下 HUD の前/次ファイルボタンの実体。動画 HUD の ↑↓ ボタン
    /// (`VideoPrevFile` / `VideoNextFile`) およびキーボードの ↑↓ と同一挙動で、表示順
    /// (`current_grid_order`) の隣接する移動可能アイテム (画像 / 動画 / 音声) へ移動する。
    /// キーボード経路 (ui_fullscreen.rs の `FsPageNav` → `adjacent_navigable_idx` →
    /// `open_fullscreen_from_fs_navigation`) をそのまま踏襲する。境界では中央にヒントを出す。
    /// `delta`: -1 = 前, +1 = 次。
    pub(crate) fn music_navigate_file(&mut self, ctx: &egui::Context, fs_idx: usize, delta: i32) {
        if delta != 0
            && self
                .settings
                .fullscreen_manual_nav_end_action()
                .moves_folder()
            && self.fullscreen_folder_navigation_in_progress()
        {
            self.note_fullscreen_nav_request_dropped();
            crate::logger::log("[NAV] music page input dropped during context navigation");
            return;
        }
        // ユーザー入力起点のナビなので input_seq を bump する (キーボード nav の "fs_key" と同様、
        // perf 帰属 / last_input_at ベースの idle 判定を今回の操作に紐付ける、Codex P3)。
        self.bump_input_seq("music_nav_file", Some(&format!("delta={delta}")));
        let display_order = self.current_grid_order().to_vec();
        self.start_manual_media_navigation(
            ctx,
            &display_order,
            fs_idx,
            delta,
            self.manual_nav_wrap_enabled(),
            "music_window_manual",
            crate::app::ManualMediaNavigationLanding::Fullscreen,
        );
    }

    /// J/K マーカーナビ (ブックマーク間の前後ジャンプ)。動画 `VideoMarkerPrev`/`VideoMarkerNext`
    /// の音声版。音声はチャプター/ピンを持たないのでブックマークのみ対象。seek 先の決定は副作用
    /// ゼロの純関数 `music_marker_target` に集約 (= unit test 可能)。マーカー集合は freshness gate
    /// 付きの `music_bookmark_starts_for` (現在の音声パスに読み込み済みのブックマークだけ、昇順・
    /// filter/dedup 済み) を使う。
    pub(crate) fn music_marker_jump(&mut self, fs_idx: usize, forward: bool) {
        let starts = self.music_bookmark_starts_for(fs_idx);
        let pos = self
            .fs_video_player(fs_idx)
            .map(|player| player.user_seek_base_secs().max(0.0))
            .unwrap_or(0.0);
        let landed = self
            .fs_video_player(fs_idx)
            .and_then(|p| p.marker_landed_secs());
        let starts: Vec<_> = starts
            .into_iter()
            .map(|t| {
                self.fs_video_player(fs_idx)
                    .map_or(t, |p| p.clamp_seek_target(t))
            })
            .collect();
        match music_marker_target(&starts, pos, landed, forward) {
            Some(MusicMarkerJump::Marker(t)) => {
                self.music_seek_to(fs_idx, t);
                let dir = if forward { "次の" } else { "前の" };
                self.show_feedback_toast(format!("{} {dir}ブックマーク", format_hms(t)));
            }
            Some(MusicMarkerJump::Start) => {
                self.music_seek_to(fs_idx, 0.0);
                self.show_feedback_toast(format!("{} 先頭", format_hms(0.0)));
            }
            None => {}
        }
    }

    /// 音楽ビューで解析 / タイムライン / スペクトラム / ブックマークの対象にする「音源」のパス
    /// (3 概念分離のうち解析ソース、[`Self::fs_music_view_active`] は表示/ゲート判定)。
    ///
    /// 音声ファイルはそのパスを返す。Inc 7 (動画→音声モード) では、音声モードにトグルされた
    /// 動画 (`video_audio_mode == Some(fs_idx)`) の場合にその動画ファイルのパスを返す
    /// (その動画の音声トラックを解析する)。名前が「audio_path」ではなく「source」なのは、
    /// 動画パスも返し得るため。stale index 対策で動画アームは `fullscreen_idx == Some(fs_idx)`
    /// も確認する ([`Self::fs_music_view_active`] と揃える、Codex 7c 設計レビュー)。
    pub(crate) fn fs_music_source_for_idx(&self, fs_idx: usize) -> Option<std::path::PathBuf> {
        match self.items.get(fs_idx) {
            Some(GridItem::Audio(p)) => Some(p.clone()),
            Some(GridItem::Video(p))
                if self.video_audio_mode == Some(fs_idx) && self.fullscreen_idx == Some(fs_idx) =>
            {
                Some(p.clone())
            }
            _ => None,
        }
    }

    /// 現在の再生位置にブックマークを追加する (B キー)。同じ位置には重ねない。
    pub(crate) fn add_music_bookmark_at_current(&mut self, fs_idx: usize) {
        let Some(player) = self.fs_video_player(fs_idx) else {
            return;
        };
        let pos = player.user_seek_base_secs().max(0.0);
        self.add_music_bookmark_at(fs_idx, pos);
    }

    /// 指定秒にブックマークを追加する。同じ位置には重ねない。パネルヘッダの
    /// 任意位置を指定する `AddBookmarkAt { target_secs }` コマンドからも使う。
    fn add_music_bookmark_at(&mut self, fs_idx: usize, secs: f64) {
        let Some(path) = self.fs_music_source_for_idx(fs_idx) else {
            return;
        };
        let pos = secs.max(0.0);
        if self.video_bookmark_db.is_none() {
            crate::logger::log("bookmark add failed: DB not open".to_string());
            self.show_feedback_warning("ブックマークを追加できませんでした".to_string());
            return;
        }
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        match db.add_unless_same_position(&path, pos) {
            Ok(Some(_)) => {}
            Ok(None) => {
                self.show_feedback_warning("同じ位置にブックマークがあります".to_string());
                return;
            }
            Err(e) => {
                crate::logger::log(format!("music bookmark add failed: {e}"));
                self.show_feedback_warning("ブックマークを追加できませんでした".to_string());
                return;
            }
        };
        self.reload_music_bookmarks(&path);
        // 境界集合が変わったのでブックマーク区間ループの target / baseline を再計算する
        // (でないと初回ブックマーク追加時に stale baseline で誤ループする、Codex P2)。
        self.apply_music_loop_mode(fs_idx);
        self.notify_bookmarks_changed();
        self.show_feedback_toast(format!("ブックマークを追加: {}", format_hms(pos)));
    }

    fn delete_music_bookmark(&mut self, fs_idx: usize, id: i64) {
        let Some(path) = self.fs_music_source_for_idx(fs_idx) else {
            return;
        };
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        let _ = db.remove(id);
        #[cfg(windows)]
        if self.music_bookmark_title_edit.as_ref().map(|e| e.id) == Some(id) {
            self.music_bookmark_title_edit = None;
        }
        self.reload_music_bookmarks(&path);
        self.apply_music_loop_mode(fs_idx);
        self.notify_bookmarks_changed();
    }

    fn rename_music_bookmark(&mut self, fs_idx: usize, id: i64, title: &str) {
        let Some(path) = self.fs_music_source_for_idx(fs_idx) else {
            return;
        };
        let trimmed = title.trim();
        let new_title = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        let _ = db.update_title(id, new_title);
        self.reload_music_bookmarks(&path);
    }

    /// 一括ブックマーク登録 (中央モーダルの `BulkAddBookmarks { entries }` コマンドを翻訳)。
    /// 時刻の表記精度を保って、動画と共通の DB の重複判定で追加する。
    fn bulk_add_music_bookmarks(
        &mut self,
        fs_idx: usize,
        entries: Vec<crate::video_bookmarks_parser::ParsedEntry>,
    ) {
        let Some(path) = self.fs_music_source_for_idx(fs_idx) else {
            return;
        };
        if entries.is_empty() {
            self.show_feedback_warning("登録できる行がありません".to_string());
            return;
        }
        // DB エラー / DB 未オープンは黙って捨てずに通知する (Codex P3、動画と同流儀)。
        if self.video_bookmark_db.is_none() {
            self.show_feedback_warning("ブックマーク DB を開けませんでした".to_string());
            return;
        }
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        let result = db.bulk_add_if_no_duplicate(&path, &entries);
        match result {
            Ok(s) => {
                self.reload_music_bookmarks(&path);
                self.apply_music_loop_mode(fs_idx);
                if s.added > 0 {
                    self.notify_bookmarks_changed();
                }
                self.show_feedback_result(
                    format!(
                        "一括登録: {} 件追加 / 重複 {} / エラー {}",
                        s.added, s.skipped_duplicates, s.errors
                    ),
                    crate::feedback::FeedbackKind::result(s.errors > 0),
                );
            }
            Err(e) => {
                self.show_feedback_error(format!("ブックマークの保存に失敗しました: {e}"));
            }
        }
    }

    /// ブックマークをクリップボードへエクスポート (`ExportBookmarksToClipboard { seconds_only }`
    /// コマンドを翻訳、動画と同じ `format_chapter_lines`)。
    fn export_music_bookmarks(&mut self, fs_idx: usize, ctx: &egui::Context, seconds_only: bool) {
        let Some(path) = self.fs_music_source_for_idx(fs_idx) else {
            return;
        };
        let entries: Vec<(f64, Option<String>)> = self
            .video_bookmark_db
            .as_ref()
            .map(|db| db.list_marker_meta(&path))
            .unwrap_or_default();
        if entries.is_empty() {
            self.show_feedback_warning("ブックマークがありません".to_string());
            return;
        }
        let text = crate::video_bookmarks_parser::format_chapter_lines(&entries, seconds_only);
        ctx.copy_text(text);
        self.show_feedback_toast(format!(
            "{} 件をクリップボードへコピーしました",
            entries.len()
        ));
    }

    /// この音声のブックマークを全削除 (`ClearAllBookmarksForCurrent` コマンドを翻訳)。
    fn clear_all_music_bookmarks(&mut self, fs_idx: usize) {
        let Some(path) = self.fs_music_source_for_idx(fs_idx) else {
            return;
        };
        if self.video_bookmark_db.is_none() {
            self.show_feedback_warning("ブックマーク DB を開けませんでした".to_string());
            return;
        }
        let Some(db) = self.user_video_bookmark_db() else {
            return;
        };
        let result = db.clear_for(&path);
        #[cfg(windows)]
        {
            self.music_bookmark_title_edit = None;
        }
        self.reload_music_bookmarks(&path);
        self.apply_music_loop_mode(fs_idx);
        match result {
            Ok(()) => {
                self.notify_bookmarks_changed();
                self.show_feedback_toast("ブックマークをすべて削除しました".to_string())
            }
            Err(e) => self.show_feedback_error(format!("削除に失敗しました: {e}")),
        }
    }

    // ───────────────────────── 右パネル (音楽情報 + ★ + タグ) ─────────────────────────

    /// 音楽ビュー右パネルを描く。音楽情報 (probe) + ★ レーティング + タグ。
    pub(crate) fn draw_fs_music_right_panel(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        panel_rect: egui::Rect,
        fs_idx: usize,
    ) {
        // 背景 + 左端区切り線。
        crate::cvd_sim::exclude_indicator_right_panel(ctx, panel_rect);
        ui.painter().rect_filled(panel_rect, 0.0, PANEL_BG);
        ui.painter().line_segment(
            [panel_rect.left_top(), panel_rect.left_bottom()],
            egui::Stroke::new(1.0, PANEL_DIVIDER),
        );
        // 背面のタイムライン/スペクトラムへクリック/ドラッグを漏らさない。
        let _ = ui.interact(
            panel_rect,
            ui.scope_id().with(("music_right_bg", fs_idx)),
            egui::Sense::click_and_drag(),
        );

        // タイトルバー。
        let title_rect =
            egui::Rect::from_min_size(panel_rect.min, egui::vec2(panel_rect.width(), TITLE_H));
        ui.painter().rect_filled(title_rect, 0.0, TITLE_BG);
        ui.painter().text(
            title_rect.left_center() + egui::vec2(10.0, 0.0),
            egui::Align2::LEFT_CENTER,
            "音楽情報",
            egui::FontId::proportional(13.0),
            egui::Color32::from_gray(205),
        );
        // 鍵ボタン。静止画・動画と同じ状態を触り、固定中はタイムラインへ重ねず領域を確保する
        // (利用者要望 2026-09-02、backlog §1.158)。
        let locked_now = self.fs_info_panel.locked;
        let lock_rect = egui::Rect::from_center_size(
            egui::pos2(title_rect.right() - 16.0, title_rect.center().y),
            egui::vec2(24.0, 24.0),
        );
        let lock_response = ui
            .interact(
                lock_rect,
                ui.scope_id().with(("music_right_lock", fs_idx)),
                egui::Sense::click(),
            )
            .on_hover_text(crate::ui_helpers::chrome_lock_hint(
                if locked_now {
                    "固定を解除 (重ねる一時表示に戻す)"
                } else {
                    "パネルを固定 (重ねず、前後へ移動しても表示したまま)"
                },
                locked_now && !self.resolved_still_chrome().info_locked,
            ));
        if locked_now || lock_response.hovered() {
            ui.painter().rect_filled(
                lock_rect,
                4.0,
                if locked_now {
                    egui::Color32::from_rgba_unmultiplied(90, 110, 150, 220)
                } else {
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                },
            );
        }
        // 鍵の形は上下バー / 動画と同じ共有ベクターを使う (複製しない)。
        crate::ui_fullscreen::draw_icons::draw_seek_lock_icon(
            ui.painter(),
            lock_rect.center(),
            lock_rect.width() * 0.34,
            locked_now,
        );
        if lock_response.clicked() {
            self.fs_info_panel.locked = !locked_now;
            if !self.fs_info_panel.locked {
                self.fs_info_panel.open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
            }
        }

        let mut close_requested = false;
        if !self.resolved_still_chrome().info_locked
            && music_side_panel_close_visible(
                self.settings.fullscreen_side_panel_mode,
                self.fs_info_panel.open,
            )
        {
            let close_rect = egui::Rect::from_center_size(
                egui::pos2(title_rect.right() - 44.0, title_rect.center().y),
                egui::vec2(24.0, 24.0),
            );
            let close_response = ui
                .interact(
                    close_rect,
                    ui.scope_id().with(("music_right_close", fs_idx)),
                    egui::Sense::click(),
                )
                .on_hover_text("閉じる");
            if close_response.hovered() {
                ui.painter().rect_filled(
                    close_rect,
                    4.0,
                    egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                );
            }
            draw_music_panel_close_icon(ui.painter(), close_rect);
            close_requested = close_response.clicked();
        }

        let content_rect = egui::Rect::from_min_max(
            egui::pos2(panel_rect.left(), title_rect.bottom()),
            panel_rect.max,
        );
        let inner = content_rect.shrink2(egui::vec2(12.0, 8.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        child.set_clip_rect(content_rect);
        crate::os_theme::apply_dark_ui(&mut child);

        let probe = self.music_probe.clone();
        // probe がまだ届いていない理由が「解析ワーカーが動作中」か「終了したが probe 失敗」かで
        // メッセージを変える (Codex P3: probe 失敗時に「取得しています…」で固着しないように)。
        let still_probing = self.music_analysis_pending.is_some();
        let name = self
            .items
            .get(fs_idx)
            .map(|it| it.name().to_string())
            .unwrap_or_default();
        let stars = self.get_rating(fs_idx);
        let transcript_summary = crate::transcript_panel::summary_value(
            &self.transcript_snapshot_for_player(ctx, fs_idx),
        );
        let mut set_rating: Option<u8> = None;
        let mut open_external_url: Option<String> = None;

        egui::ScrollArea::vertical()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .id_salt(("music_right_scroll", fs_idx))
            .auto_shrink([false, false])
            .show(&mut child, |ui| {
                ui.set_width(ui.available_width());

                // 統一順序 (画像/動画/音声共通): ★ → タグ → 内容 (★ は固定高で先頭、
                // 可変高のタグを中間に置く。ユーザー確定 2026-07-02)。
                // ── ★ レーティング ──
                set_rating = crate::ui_helpers::draw_rating_stars(ui, stars);

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                // ── タグ (画像パネルと同一 UI を再利用) ──
                self.draw_music_tag_section(ui, ctx);

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(8.0);

                // ── 内容 (音楽情報) ──
                ui.label(
                    egui::RichText::new(&name)
                        .color(VALUE_COLOR)
                        .size(14.0)
                        .strong(),
                );
                ui.add_space(6.0);
                info_row(
                    ui,
                    "文字起こし",
                    &transcript_summary,
                    &mut open_external_url,
                );
                if let Some(p) = probe.as_ref() {
                    if !p.format_name.is_empty() {
                        info_row(ui, "形式", &p.format_name, &mut open_external_url);
                    }
                    if !p.codec_name.is_empty() {
                        info_row(ui, "コーデック", &p.codec_name, &mut open_external_url);
                    }
                    if p.duration_secs > 0.0 {
                        info_row(
                            ui,
                            "長さ",
                            &format_hms(p.duration_secs),
                            &mut open_external_url,
                        );
                    }
                    info_row(
                        ui,
                        "サンプルレート",
                        &format_sample_rate(p.sample_rate),
                        &mut open_external_url,
                    );
                    info_row(
                        ui,
                        "チャンネル",
                        &format_channels(p.channels),
                        &mut open_external_url,
                    );
                    if p.bit_rate_bps > 0 {
                        info_row(
                            ui,
                            "ビットレート",
                            &format_bitrate(p.bit_rate_bps),
                            &mut open_external_url,
                        );
                    }
                    if !p.tags.is_empty() {
                        ui.add_space(4.0);
                        for (label, value) in &p.tags {
                            info_row(ui, label, value, &mut open_external_url);
                        }
                    }
                } else {
                    let msg = if still_probing {
                        "情報を取得しています…"
                    } else {
                        "情報を取得できませんでした"
                    };
                    ui.label(egui::RichText::new(msg).color(LABEL_COLOR).size(12.0));
                }
            });

        if let Some(new_stars) = set_rating {
            // draw_rating_stars が「同★再クリック=0」を解決済み。
            self.set_rating(fs_idx, new_stars);
        }
        if let Some(url) = open_external_url {
            // 動画 native 右パネルの OpenExternalUrl と同じく、外部ブラウザへ移る前に
            // 音声を一時停止する。音声ファイル／動画→音声モードはいずれも同じ player 経路。
            #[cfg(windows)]
            self.relinquish_preparation_resume(fs_idx);
            if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
                player.set_playing(false);
            }
            crate::ui_helpers::open_url(&url);
        }
        if close_requested {
            crate::ime_focus::record_side_panel_close(ctx, "ui_music_panels:explicit_info_close");
            self.close_fullscreen_info_panel();
        }
    }

    // ───────────────────────── 左パネル (ブックマーク一覧) ─────────────────────────

    /// 音楽ビューのブックマーク UI (Inc 5c-A、動画のジャンプ/ブックマークパネルを共有)。
    ///
    /// - 表示モードに従って出す一覧パネル本体 (`show_panel`) は `draw_native_jump_panel_body` を
    ///   音楽ビュー用オプションで呼ぶ。通常音声は従来どおりブックマークだけ、player に
    ///   チャプターがある場合はチャプター節と種別見出しも出す (ピン/サムネは出さない)。
    /// - 改名ダイアログ / 一括登録ダイアログは動画と同一の中央モーダル
    ///   (`draw_native_bookmark_title_editor` / `draw_native_bulk_bookmark_dialog`) を使う。
    ///   IME・貼り付けも動画実装に揃う (Inc 5 FB のインポート欄 IME 不具合を解消)。
    /// - パネル本体・ダイアログが発行する `NativeOverlayCommand` を music の実操作へ翻訳する。
    ///
    /// `panel_rect` = 左端ホバー領域。`full_rect` = 音楽ビュー全域 (中央モーダルの中心決めと、
    /// 背後 timeline/パネルへのクリック漏れを防ぐバックドロップ用)。改名/一括ダイアログは
    /// ホバーに依らず開いている間常に描画する。
    /// 非 Windows stub: パネル描画は native_presenter helper (cfg(windows)) 依存。
    #[cfg(not(windows))]
    pub(crate) fn draw_music_bookmark_ui(
        &mut self,
        _ctx: &egui::Context,
        _panel_rect: egui::Rect,
        _full_rect: egui::Rect,
        _fs_idx: usize,
        _show_panel: bool,
        _left_locked: bool,
    ) {
    }

    #[cfg(windows)]
    pub(crate) fn draw_music_bookmark_ui(
        &mut self,
        ctx: &egui::Context,
        panel_rect: egui::Rect,
        full_rect: egui::Rect,
        fs_idx: usize,
        show_panel: bool,
        left_locked: bool,
    ) {
        let Some(path) = self.fs_music_source_for_idx(fs_idx) else {
            return;
        };
        self.ensure_music_bookmarks_loaded(&path);

        let position_secs = self.music_player_position(fs_idx).unwrap_or(0.0);
        let marker_selection_position_secs = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player.marker_selection_position_secs(),
            _ => position_secs,
        };
        let chapters = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => player
                .info()
                .map(|info| info.chapters.clone())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let has_chapters = !chapters.is_empty();
        let entries = build_music_jump_entries(&self.music_bookmarks, &chapters);
        let transcript_snapshot = self.transcript_snapshot_for_player(ctx, fs_idx);
        let owner = egui::Id::unique((self.virtual_list_context_id(), &transcript_snapshot.key));
        let mut panel_session = std::mem::take(&mut *self.music_transcript_panel);
        panel_session.bind(owner);
        if !show_panel {
            panel_session.reset();
        }

        // 借用衝突を避けるためダイアログ state を self から取り出し、末尾で書き戻す。
        let mut title_edit = self.music_bookmark_title_edit.take();
        let mut bulk = self.music_bulk_bookmark_dialog.take();
        let mut commands: Vec<NativeOverlayCommand> = Vec::new();
        let explicit_open = !left_locked
            && music_side_panel_close_visible(
                self.settings.fullscreen_side_panel_mode,
                self.music_left_panel_open,
            );
        let mut close_left_requested = false;
        // 音楽ビューではサムネを出さないので空の texture マップを渡す
        // (show_thumbnails=false で未参照)。
        let empty_tex: std::collections::HashMap<usize, egui::TextureId> =
            std::collections::HashMap::new();

        // ── 左端ホバー一覧パネル本体 ──
        if show_panel {
            let opts = music_jump_panel_options(has_chapters);
            let left_panel = egui::Area::new(egui::Id::unique(("music_jump_panel", fs_idx)))
                .order(egui::Order::Foreground)
                .fixed_pos(panel_rect.min)
                .show(ctx, |ui| {
                    crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
                    ui.set_min_size(panel_rect.size());
                    // ScrollArea スクロールバー等の ambient テーマ依存要素を、動画 overlay
                    // (既定ダーク ctx) と揃えてダーク描画する。メイン ctx が Light テーマでも
                    // 暗いパネル上に明色スクロールバーが出ないようにする。
                    crate::os_theme::apply_dark_ui(ui);
                    ui.painter().rect_filled(panel_rect, 0.0, PANEL_BG);
                    let header = egui::Rect::from_min_max(
                        panel_rect.min + egui::vec2(8.0, 4.0),
                        egui::pos2(
                            panel_rect.right() - if explicit_open { 60.0 } else { 32.0 },
                            panel_rect.top() + 30.0,
                        ),
                    );
                    let lock_rect = egui::Rect::from_min_size(
                        panel_rect.right_top()
                            + egui::vec2(if explicit_open { -58.0 } else { -30.0 }, 6.0),
                        egui::vec2(24.0, 24.0),
                    );
                    let lock_response = ui.interact(
                        lock_rect,
                        ui.scope_id().with("music_left_lock"),
                        egui::Sense::click(),
                    );
                    if self.fs_info_panel.left_locked || lock_response.hovered() {
                        ui.painter().rect_filled(
                            lock_rect,
                            4.0,
                            if self.fs_info_panel.left_locked {
                                egui::Color32::from_rgba_unmultiplied(90, 110, 150, 220)
                            } else {
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                            },
                        );
                    }
                    crate::ui_fullscreen::draw_icons::draw_seek_lock_icon(
                        ui.painter(),
                        lock_rect.center(),
                        8.0,
                        self.fs_info_panel.left_locked,
                    );
                    if lock_response
                        .hover_tip_dark(crate::ui_helpers::media_left_panel_lock_hint(
                            self.fs_info_panel.left_locked,
                            self.viewer_chrome_surface().is_f11_fullscreen()
                                && self.settings.fullscreen_chrome_suppression.info,
                            left_locked,
                            false,
                        ))
                        .clicked()
                    {
                        self.fs_info_panel.left_locked = !self.fs_info_panel.left_locked;
                        if !self.fs_info_panel.left_locked {
                            let touch =
                                crate::touch_correlation::observe_primary_pointer_provenance(ctx);
                            self.music_left_panel_open = if touch
                                .correlated_primary_release_positions()
                                .any(|p| lock_rect.contains(p))
                            {
                                crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
                            } else if self.settings.fullscreen_side_panel_mode.normalized()
                                == crate::settings::FsSidePanelMode::ClickToShow
                            {
                                crate::ui_helpers::MetadataPanelOpenState::ByPointer
                            } else {
                                crate::ui_helpers::MetadataPanelOpenState::Closed
                            };
                            self.music_left_panel_active = ctx.input(|i| {
                                i.pointer
                                    .latest_pos()
                                    .is_some_and(|p| panel_rect.contains(p))
                            });
                        }
                    }
                    draw_music_left_panel_tabs(ui, header, &mut panel_session);
                    let body_rect = egui::Rect::from_min_max(
                        panel_rect.min + egui::vec2(0.0, 34.0),
                        panel_rect.max,
                    );
                    match panel_session.tab {
                        MusicLeftPanelTab::Jump => draw_native_jump_panel_body(
                            ui,
                            body_rect,
                            &opts,
                            0.0,
                            position_secs,
                            marker_selection_position_secs,
                            &entries,
                            &empty_tex,
                            None,
                            &mut title_edit,
                            &mut bulk,
                            &mut commands,
                        ),
                        MusicLeftPanelTab::Transcript => {
                            let body_rect = body_rect.shrink2(egui::vec2(8.0, 6.0));
                            let mut child =
                                ui.new_child(egui::UiBuilder::new().max_rect(body_rect));
                            child.set_clip_rect(body_rect);
                            if let Some(target_secs) =
                                crate::transcript_panel::draw_transcript_panel_body(
                                    &mut child,
                                    &transcript_snapshot,
                                    position_secs,
                                    &mut panel_session.transcript,
                                )
                            {
                                commands.push(NativeOverlayCommand::Seek { target_secs });
                            }
                        }
                    }
                    if explicit_open {
                        // 本文の登録ボタンとは分け、タブ行の右端に明示クローズを置く。
                        let close_rect = egui::Rect::from_min_size(
                            panel_rect.right_top() + egui::vec2(-30.0, 6.0),
                            egui::vec2(24.0, 24.0),
                        );
                        let close_response = ui
                            .interact(
                                close_rect,
                                ui.scope_id().with(("music_left_close", fs_idx)),
                                egui::Sense::click(),
                            )
                            .hover_tip_dark("閉じる");
                        if close_response.hovered() {
                            ui.painter().rect_filled(
                                close_rect,
                                4.0,
                                egui::Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                            );
                        }
                        draw_music_panel_close_icon(ui.painter(), close_rect);
                        close_left_requested = close_response.clicked();
                    }
                });
            crate::cvd_sim::exclude_indicator_left_panel(ctx, left_panel.response.rect);
        }
        if close_left_requested {
            self.music_left_panel_open = crate::ui_helpers::MetadataPanelOpenState::Closed;
            panel_session.reset();
        }
        *self.music_transcript_panel = panel_session;

        // ── 中央モーダル (改名 / 一括登録) は開いている間常に描く ──
        // 背後 timeline / パネルへクリックが漏れないよう半透明バックドロップで吸収する。
        // バックドロップは `Order::Middle` (base の timeline/HUD より上、ダイアログの
        // `Order::Foreground` より下) に置き、ダイアログのクリックを塞がないようにする。
        let modal_open = title_edit.is_some() || bulk.is_some();
        if modal_open {
            egui::Area::new(egui::Id::unique(("music_modal_backdrop", fs_idx)))
                .order(egui::Order::Middle)
                .fixed_pos(full_rect.min)
                .show(ctx, |ui| {
                    crate::cvd_sim::mark_indicator_surface(ctx, ui.layer_id());
                    ui.painter().rect_filled(
                        full_rect,
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120),
                    );
                    let _ = ui.interact(
                        full_rect,
                        egui::Id::unique(("music_modal_backdrop_sink", fs_idx)),
                        egui::Sense::click_and_drag(),
                    );
                });
        }
        if title_edit.is_some() {
            draw_native_bookmark_title_editor(
                ctx,
                full_rect.width(),
                full_rect.height(),
                &mut title_edit,
                &mut commands,
            );
        }
        if bulk.is_some() {
            draw_native_bulk_bookmark_dialog(
                ctx,
                full_rect.width(),
                full_rect.height(),
                "音声",
                &mut bulk,
                &mut commands,
            );
        }

        // 書き戻し。
        self.music_bookmark_title_edit = title_edit;
        self.music_bulk_bookmark_dialog = bulk;

        // ── 発行コマンドを music の実操作へ翻訳する ──
        for cmd in commands {
            self.handle_music_bookmark_command(ctx, fs_idx, cmd);
        }
    }

    #[cfg(windows)]
    fn handle_music_bookmark_command(
        &mut self,
        ctx: &egui::Context,
        fs_idx: usize,
        cmd: NativeOverlayCommand,
    ) {
        match cmd {
            NativeOverlayCommand::Seek { target_secs } => self.music_seek_to(fs_idx, target_secs),
            NativeOverlayCommand::AddBookmarkAt { target_secs } => {
                self.add_music_bookmark_at(fs_idx, target_secs)
            }
            NativeOverlayCommand::AddBookmarkCurrent => self.add_music_bookmark_at_current(fs_idx),
            NativeOverlayCommand::DeleteBookmark { id } => self.delete_music_bookmark(fs_idx, id),
            NativeOverlayCommand::SetBookmarkTitle { id, title } => {
                self.rename_music_bookmark(fs_idx, id, &title)
            }
            NativeOverlayCommand::BulkAddBookmarks { entries } => {
                self.bulk_add_music_bookmarks(fs_idx, entries)
            }
            NativeOverlayCommand::ExportBookmarksToClipboard { seconds_only } => {
                self.export_music_bookmarks(fs_idx, ctx, seconds_only)
            }
            NativeOverlayCommand::ClearAllBookmarksForCurrent => {
                self.clear_all_music_bookmarks(fs_idx)
            }
            // ピン留めや動画専用コマンドは音声パネルでは発行されない。
            _ => {}
        }
    }

    /// 音楽ビューでブックマーク改名 / 一括登録の中央モーダルが開いているか
    /// (キー・シーク入力を抑止するモーダル判定用)。
    pub(crate) fn music_bookmark_modal_open(&self) -> bool {
        #[cfg(windows)]
        {
            self.music_bookmark_title_edit.is_some() || self.music_bulk_bookmark_dialog.is_some()
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    // ───────────────────────── 下 HUD (seek 行 + コントロール行) ─────────────────────────

    /// 音楽ビュー下 HUD (Inc 5 FB): seek 行 + コントロール行 (動画のレイアウトに寄せる)。
    /// 頭出し / 再生・一時停止 / 前後ブックマークジャンプ / ループ / 位置・長さ / 再生速度 /
    /// ミュート / 音量スライダー + シークバー上のブックマークマーカー。常時表示。
    ///
    /// 音量ノーマライズは動画と同じ状態・操作を HUD に載せ、必要な場合は音声用の
    /// スキャン UI を重ねる。
    /// 非 Windows stub: HUD 描画は native_presenter のアイコン helper (cfg(windows)) 依存。
    #[cfg(not(windows))]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_music_bottom_hud(
        &mut self,
        _ui: &mut egui::Ui,
        _hud_rect: egui::Rect,
        _fs_idx: usize,
        _chrome: &MusicChromeViewState,
        _dark: bool,
        _presentation: MusicHudPresentation,
    ) -> [egui::Rect; 2] {
        music_file_navigation_rects(_hud_rect)
    }

    #[cfg(windows)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_music_bottom_hud(
        &mut self,
        ui: &mut egui::Ui,
        hud_rect: egui::Rect,
        fs_idx: usize,
        chrome: &MusicChromeViewState,
        dark: bool,
        // Disabled / NormalizeScan は非操作表示。HUD の見た目は描くが、操作 (seek /
        // play / volume / bookmark ジャンプ) は適用しない。半透明バックドロップも入力を吸収
        // するが、モーダル仕様として HUD 側でも明示的に止める (Codex 5c-A P2、多層防御)。
        presentation: MusicHudPresentation,
    ) -> [egui::Rect; 2] {
        crate::cvd_sim::add_indicator_obstacle(ui.ctx(), hud_rect);
        let interactive = presentation == MusicHudPresentation::Interactive;
        let pos = chrome.position_secs;
        let dur = chrome.duration_secs;
        // 現在状態を先に読む (player 借用を短く保つ)。
        let muted = chrome.muted;
        // リミッター作動インジケータ (動画 native HUD と同じ挙動): player の
        // limiter_ceiling_hit_seq の増加を検知したら赤ドットを一定時間点灯する。
        // normalize が有効なときだけ右クラスタにスロットを確保する (点灯有無で幅が
        // ジッタしないように、有効時は常にスロット確保・ドットは作動時のみ描画)。
        let now = std::time::Instant::now();
        let cur_limiter_seq = if interactive {
            match self.fs_cache.get(&fs_idx) {
                Some(FsCacheEntry::Video { player, .. }) => player.limiter_ceiling_hit_seq(),
                _ => self.music_limiter_last_seq,
            }
        } else {
            self.music_limiter_last_seq
        };
        if cur_limiter_seq > self.music_limiter_last_seq {
            self.music_limiter_visible_until =
                now.checked_add(std::time::Duration::from_millis(1500));
        } else if cur_limiter_seq < self.music_limiter_last_seq {
            // 別プレイヤー (曲切替) で seq が 0 に巻き戻ったら stale な赤ドットを消灯する
            // (動画 native HUD と同じ、Codex P3)。
            self.music_limiter_visible_until = None;
        }
        self.music_limiter_last_seq = cur_limiter_seq;
        let limiter_visible = self
            .music_limiter_visible_until
            .is_some_and(|until| now < until);
        let marker_secs = chrome.bookmark_secs.clone();

        let painter = ui.painter_at(hud_rect);
        painter.rect_filled(
            hud_rect,
            0.0,
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, if dark { 150 } else { 60 }),
        );

        let seek_row_h = 22.0;
        let side_pad = 10.0;
        let seek_sense = if interactive {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        };

        // 収集する操作 (描画中は self を可変借用しないため、末尾でまとめて適用)。
        let mut seek_to: Option<f64> = None;
        let (audio_track_rows, audio_track_selector_id) = self
            .fs_cache
            .get(&fs_idx)
            .and_then(|entry| match entry {
                FsCacheEntry::Video { player, .. } => player.info().map(|info| {
                    (
                        crate::video::audio_track_ui::audio_track_rows(
                            info,
                            player.audio_track_selection(),
                            matches!(
                                player.audio_track_display_state(),
                                Some(crate::video::AudioTrackSelectionDisplayState::Deferred)
                            ),
                        ),
                        music_audio_track_selector_id(ui.scope_id(), fs_idx, player.path()),
                    )
                }),
                _ => None,
            })
            .unwrap_or_else(|| {
                (
                    Vec::new(),
                    ui.scope_id().with(("music_audio_track_menu", fs_idx)),
                )
            });
        // 前/次ファイル移動 intent (-1 = 前, +1 = 次)。動画 HUD の ↑↓ = VideoPrevFile/NextFile
        // と同一挙動 (末尾でまとめて適用)。
        // 音量ノーマライズボタン (Norm) の左クリック intent。スキャン機構が windows 限定の
        // ため windows でのみ収集・適用する。右クリックは音楽 HUD では使わない (背後の
        // フルスクリーン右クリックハンドラにも届いて二重動作するため。音量/速度と同方針、
        // 実機 FB 2026-07-02)。
        // `set_speed` は速度ボタン描画時に `draw_overlay_speed_control` の返り値で一度だけ
        // 束縛する (他フラグと違い条件付き更新ではないため、代入時点で宣言する)。

        // ── seek 行 (バー + ブックマークマーカー + クリック/ドラッグ seek) ──
        // シークバーの見た目は動画 native HUD (native_presenter/mod.rs) に揃える (Inc 7 ③):
        // トラック gray(74) / 角丸 2.0 / 太さ 8、fill は白 (228,228,228)。動画と video↔audio
        // 切替で視覚ジャンプしないようにする。
        let bar_margin = side_pad;
        let bar_h = 8.0;
        let bar_cy = hud_rect.top() + seek_row_h * 0.5;
        let bar_rect = egui::Rect::from_min_max(
            egui::pos2(hud_rect.left() + bar_margin, bar_cy - bar_h * 0.5),
            egui::pos2(hud_rect.right() - bar_margin, bar_cy + bar_h * 0.5),
        );
        painter.rect_filled(bar_rect, 2.0, egui::Color32::from_gray(74));
        let frac = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        if frac > 0.0 {
            let filled = egui::Rect::from_min_max(
                bar_rect.min,
                egui::pos2(bar_rect.left() + bar_rect.width() * frac, bar_rect.bottom()),
            );
            painter.rect_filled(filled, 2.0, egui::Color32::from_rgb(228, 228, 228));
        }
        for tick in crate::seek_ruler::duration_ruler_ticks(
            dur,
            bar_rect.width(),
            crate::seek_ruler::SEEK_RULER_TIME_MIN_SPACING,
        ) {
            let x = bar_rect.min.x + bar_rect.width() * tick.fraction;
            let top = bar_rect.bottom() + crate::seek_ruler::SEEK_RULER_GAP;
            let (height, gray) = if tick.major {
                (
                    crate::seek_ruler::SEEK_RULER_MAJOR_HEIGHT,
                    crate::seek_ruler::SEEK_RULER_MAJOR_GRAY,
                )
            } else {
                (
                    crate::seek_ruler::SEEK_RULER_MINOR_HEIGHT,
                    crate::seek_ruler::SEEK_RULER_MINOR_GRAY,
                )
            };
            painter.line_segment(
                [egui::pos2(x, top), egui::pos2(x, top + height)],
                egui::Stroke::new(
                    crate::seek_ruler::SEEK_RULER_STROKE_WIDTH,
                    egui::Color32::from_gray(gray),
                ),
            );
        }
        crate::video::native_presenter::overlay_draw::draw_ab_repeat_range(
            &painter,
            bar_rect,
            dur,
            chrome.ab_repeat,
            chrome.continuous_mode.is_enabled(),
        );
        if dur > 0.0 {
            let marker_color = egui::Color32::from_rgb(255, 220, 82);
            for &s in &marker_secs {
                let f = (s / dur).clamp(0.0, 1.0) as f32;
                let mx = bar_rect.left() + bar_rect.width() * f;
                painter.line_segment(
                    [
                        egui::pos2(mx, bar_rect.top() - 4.0),
                        egui::pos2(mx, bar_rect.bottom() + 4.0),
                    ],
                    egui::Stroke::new(2.0, marker_color),
                );
            }
        }
        let seek_resp = ui.interact(
            music_seek_hit_rect(hud_rect),
            ui.scope_id().with(("music_hud_seek", fs_idx)),
            seek_sense,
        );
        if (seek_resp.clicked() || seek_resp.dragged())
            && dur > 0.0
            && let Some(p) = seek_resp.interact_pointer_pos()
        {
            let f = ((p.x - bar_rect.left()) / bar_rect.width()).clamp(0.0, 1.0) as f64;
            seek_to = Some(f * dur);
        }
        // ホバー表現も動画 native HUD に揃える (実機 FB 2026-07-30): 左右矢印カーソルと、
        // シーク行内に閉じた赤い縦線。色・太さ・上下 4.0 の余白は render_core.rs の動画
        // シークバーと同値。音声にはシーク先サムネが無いので preview パネルは持たない。
        if interactive && seek_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            if dur > 0.0
                && let Some(p) = seek_resp.hover_pos()
            {
                let hx = p.x.clamp(bar_rect.left(), bar_rect.right());
                painter.line_segment(
                    [
                        egui::pos2(hx, hud_rect.top() + 4.0),
                        egui::pos2(hx, hud_rect.top() + seek_row_h - 4.0),
                    ],
                    egui::Stroke::new(1.5, egui::Color32::from_rgb(255, 88, 88)),
                );
            }
        }

        if presentation == MusicHudPresentation::Passive {
            let layout = music_hud_row_layout(
                hud_rect,
                measure_music_hud_row(ui, chrome, &audio_track_rows),
            );
            let navigation = layout.navigation();
            let _ = draw_music_playback_row(
                ui,
                hud_rect,
                fs_idx,
                chrome,
                &layout,
                &audio_track_rows,
                audio_track_selector_id,
                limiter_visible,
                presentation,
                &self.keymap,
                &mut None,
                &mut false,
            );
            painter.rect_filled(hud_rect, 0.0, egui::Color32::from_black_alpha(84));
            return navigation;
        }
        if !interactive {
            let frame = self.music_hud_runtime.frame.take();
            if presentation == MusicHudPresentation::NormalizeScan {
                self.suspend_music_playback_controls();
            } else {
                self.close_music_playback_controls();
            }
            self.music_hud_runtime.frame = frame;
        }
        self.prepare_music_hud_for_wheel(ui, ui.max_rect(), hud_rect, fs_idx);
        let frame = self
            .music_hud_runtime
            .frame
            .take()
            .expect("current music HUD geometry");
        let layout = frame.layout;
        let panel = frame.panel;
        if presentation == MusicHudPresentation::NormalizeScan {
            // Preserve the existing disabled selector's popup-close behavior even
            // when its slot is omitted by narrow compaction.
            ui.ctx()
                .data_mut(|data| data.insert_temp(audio_track_selector_id, false));
            let navigation = draw_music_scan_row(
                ui,
                hud_rect,
                fs_idx,
                chrome,
                &layout,
                &audio_track_rows,
                audio_track_selector_id,
                limiter_visible,
            );
            painter.rect_filled(hud_rect, 0.0, egui::Color32::from_black_alpha(84));
            return navigation;
        }

        let navigation_rects = layout.navigation();
        let MusicHudRowActions {
            seek_to: row_seek_to,
            marker_jump,
            seek_start,
            toggle_play,
            cycle_loop,
            advance_ab_repeat,
            cycle_continuous,
            toggle_mute,
            set_vol,
            vol_persist,
            set_speed,
            selected_audio_track,
            nav_file,
            norm_action,
            part_action,
            toggle_effects,
        } = draw_music_playback_row_with_popup(
            ui,
            hud_rect,
            fs_idx,
            chrome,
            &layout,
            &audio_track_rows,
            audio_track_selector_id,
            limiter_visible,
            presentation,
            &self.keymap,
            &mut self.music_hud_last_volume_target,
            &mut self.music_playback_popup,
            &mut self.music_hud_runtime,
            &mut self.music_speed_wheel_remainder,
            panel.as_ref(),
        );
        let seek_to = row_seek_to.or(seek_to);

        // ── 操作を適用 (self / player の可変借用を分離) ──
        // Scan navigation is drawn/applied by the same HUD widgets above the modal.
        if !interactive {
            painter.rect_filled(
                hud_rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 84),
            );
            return navigation_rects;
        }
        if let Some(stream_index) = selected_audio_track {
            self.select_video_audio_track(fs_idx, stream_index);
        }
        let ctx = ui.ctx().clone();
        if let Some(change) = set_speed {
            self.handle_video_playback_speed_change(&ctx, fs_idx, change, now);
        }
        if toggle_effects {
            self.toggle_audio_effects_bypass(
                ui.ctx(),
                crate::app::VideoKeyActionSurface::EguiMusic,
            );
        }
        if toggle_mute {
            self.video_session_muted = !muted;
        }
        if let Some(v) = set_vol {
            self.settings.video_volume = v;
        }
        // 確定時 (drag_stopped / click) のみ save する (毎フレーム save を回避)。release frame は
        // set_vol=None だが settings.video_volume は直前 frame までに更新済みなので、ここで
        // save すればドラッグ確定分も永続化される (Codex P3)。
        if vol_persist {
            self.settings.save();
        }
        // player 直操作 (seek はループ target 再計算のため music_seek_to に集約するので除く)。
        if let Some(FsCacheEntry::Video { player, .. }) = self.fs_cache.get(&fs_idx) {
            if toggle_play {
                player.toggle_play();
            }
            if toggle_mute {
                player.set_muted(!muted);
            }
            if let Some(v) = set_vol {
                player.set_volume(v);
            }
        }
        // seek はブックマーク区間ループの target 再計算を伴うので専用 helper に寄せる
        // (全 seek 経路を単一化、Codex 設計 P2)。頭出し (seek_start) は seek(0.0) + 即再生を
        // 束ねた `music_seek_start` に寄せ、W キー (VideoSeekStart) と実体を共有する。
        if seek_start {
            self.music_seek_start(fs_idx);
        } else if let Some(s) = seek_to {
            self.music_seek_to(fs_idx, s);
        }
        // ループ / 連続再生の切替 (共有 video_loop_mode / video_continuous_mode)。
        if advance_ab_repeat {
            self.execute_video_key_action(
                &ctx,
                fs_idx,
                crate::keymap::KeyAction::VideoAbRepeat,
                crate::app::VideoKeyActionSurface::EguiMusic,
            );
        }
        if cycle_loop {
            self.cycle_music_loop_mode(&ctx, fs_idx);
        }
        if let Some(forward) = marker_jump {
            self.music_marker_jump(fs_idx, forward);
        }
        if cycle_continuous {
            self.cycle_music_continuous_mode(&ctx, fs_idx);
        }
        if let Some(action) = part_action {
            if self.handle_part_popup_action(&ctx, fs_idx, action) {
                self.music_view_close_requested = true;
                return navigation_rects;
            }
        }
        if let Some(action) = norm_action {
            self.handle_norm_popup_action(&ctx, fs_idx, action);
        }
        if self.music_normalize_modal_active(fs_idx) {
            self.suspend_music_playback_controls();
        }

        // 前/次ファイル移動 (動画 HUD の ↑↓ = VideoPrevFile/NextFile と同じ経路)。表示順の
        // 隣接する移動可能アイテム (Audio/Video/画像) へ移動する。ビューを切り替えるので他 intent
        // とは排他 (単一クリック)。
        if let Some(delta) = nav_file {
            self.music_navigate_file(&ctx, fs_idx, delta);
        }
        navigation_rects
    }

    /// 再生前ノーマライズスキャンがモーダル段階 (= 仮 gain 適用前) で、かつ現在の音楽ビュー
    /// (fs_idx) のスキャンかどうか。true の間は左右パネル / timeline seek / HUD 操作 / FS
    /// ショートカットを抑止する (既存HUD↑↓とkeymap項目移動・取消は除く)。windows 限定なので
    /// 非 windows では常に false。
    pub(crate) fn music_normalize_modal_active(&self, fs_idx: usize) -> bool {
        #[cfg(windows)]
        {
            self.preparation_blocks_input(fs_idx)
        }
        #[cfg(not(windows))]
        {
            let _ = fs_idx;
            false
        }
    }

    /// 音楽ビューの再生前スキャン中に出すモーダル進捗パネル (動画 native の
    /// `draw_native_normalize_progress` の egui 版)。背後の操作は
    /// `music_normalize_modal_active` 経由で別途抑止済み。backdropは描画と同じHUD↑↓矩形だけ
    /// 入力を通し、× / ESC で取消できる。`draw_fs_music_view` の最後 (最前面) で呼ぶ。
    #[cfg(windows)]
    pub(crate) fn draw_music_normalize_modal(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        rect: egui::Rect,
        fs_idx: usize,
        navigation_rects: [egui::Rect; 2],
        content_rect: egui::Rect,
    ) {
        let Some(progress) = self.preparation_progress(fs_idx) else {
            return;
        };

        if draw_music_normalize_progress(
            ui,
            ctx,
            rect,
            content_rect,
            fs_idx,
            navigation_rects,
            &progress,
        ) {
            self.handle_cancel_normalize_scan(ctx, fs_idx);
        } else if !self.music_bookmark_modal_open() {
            let prev = self
                .keymap
                .first_chord_label(crate::keymap::KeyAction::VideoPrevFile);
            let next = self
                .keymap
                .first_chord_label(crate::keymap::KeyAction::VideoNextFile);
            if let Some(delta) = draw_music_file_navigation(
                ui,
                navigation_rects,
                fs_idx,
                egui::Sense::click(),
                [prev.as_deref(), next.as_deref()],
                true,
            ) {
                self.music_navigate_file(ctx, fs_idx, delta);
            }
        }
    }
}

#[cfg(windows)]
#[derive(Default)]
struct MusicHudRowActions {
    seek_to: Option<f64>,
    marker_jump: Option<bool>,
    seek_start: bool,
    toggle_play: bool,
    cycle_loop: bool,
    advance_ab_repeat: bool,
    cycle_continuous: bool,
    toggle_mute: bool,
    set_vol: Option<f64>,
    vol_persist: bool,
    set_speed: Option<crate::video::clock::PlaybackSpeedChange>,
    selected_audio_track: Option<usize>,
    nav_file: Option<i32>,
    norm_action: Option<crate::video::normalize_types::NormPopupAction>,
    part_action: Option<crate::video::normalize_types::PartPopupAction>,
    toggle_effects: bool,
}

#[derive(Clone, Default)]
pub(crate) struct MusicHudRuntime {
    #[cfg(windows)]
    source: Option<std::path::PathBuf>,
    #[cfg(windows)]
    frame: Option<MusicHudFrame>,
    #[cfg(windows)]
    places: [Option<MusicControlPlace>; 20],
    #[cfg(windows)]
    scope: Option<(egui::Context, egui::Id, usize, egui::ViewportId)>,
    #[cfg(windows)]
    pressed: Option<(egui::ViewportRegistration, egui::Id)>,
    #[cfg(windows)]
    last_drawn_child_popup_rect: Option<egui::Rect>,
    #[cfg(windows)]
    panel_rect: Option<egui::Rect>,
    #[cfg(windows)]
    child_buttons: [Option<egui::Rect>; PlaybackChildKind::ALL.len()],
}

#[cfg(all(test, windows))]
impl MusicHudRuntime {
    pub(crate) fn is_reset_for_test(&self) -> bool {
        self.source.is_none()
            && self.frame.is_none()
            && self.scope.is_none()
            && self.pressed.is_none()
            && self.places.iter().all(Option::is_none)
            && self.last_drawn_child_popup_rect.is_none()
            && self.panel_rect.is_none()
            && self.child_buttons.iter().all(Option::is_none)
    }
}

#[cfg(windows)]
#[derive(Clone)]
struct MusicHudFrame {
    pass: u64,
    viewport: egui::ViewportId,
    fs_idx: usize,
    hud: egui::Rect,
    seek_enabled: bool,
    layout: MusicHudRowLayout,
    panel: Option<crate::video::playback_controls::OverflowPanelLayout>,
}

#[cfg(windows)]
fn music_child_item(kind: PlaybackChildKind) -> MusicHudItem {
    match kind {
        PlaybackChildKind::Speed => MusicHudItem::Speed,
        PlaybackChildKind::Norm => MusicHudItem::Norm,
        PlaybackChildKind::Part => MusicHudItem::Part,
    }
}

#[cfg(windows)]
const MUSIC_FALLING: [MusicHudItem; 14] = {
    use MusicHudItem::*;
    [
        Start, Loop, AbRepeat, Continuous, PrevMarker, NextMarker, Time, Speed, Norm, Part, Fx,
        Volume, Db, Limiter,
    ]
};

#[cfg(windows)]
fn music_placed_id(id: egui::Id, place: MusicControlPlace) -> egui::Id {
    if place == MusicControlPlace::Panel {
        id.with("overflow_panel")
    } else {
        id
    }
}

#[cfg(windows)]
fn music_control_id(
    scope: egui::Id,
    fs_idx: usize,
    item: MusicHudItem,
    place: MusicControlPlace,
) -> egui::Id {
    use MusicHudItem::*;
    let name = match item {
        Start => "music_hud_start",
        Loop => "music_hud_loop",
        AbRepeat => "music_hud_ab_repeat",
        Continuous => "music_hud_continuous",
        PrevMarker => "music_hud_prevbm",
        NextMarker => "music_hud_nextbm",
        Speed => "music_hud_speed",
        Norm => "music_hud_normalize",
        Part => "music_hud_part",
        Fx => "music_hud_fx",
        Volume => "music_hud_vol",
        Db => "music_hud_db",
        Limiter => "music_hud_limiter",
        Time => "music_hud_time",
        _ => unreachable!("bar-only music control"),
    };
    music_placed_id(scope.with((name, fs_idx)), place)
}

#[cfg(windows)]
fn music_overflow_layout(
    layout: &MusicHudRowLayout,
    hud: egui::Rect,
    container: egui::Rect,
) -> Option<crate::video::playback_controls::OverflowPanelLayout> {
    let more = layout.rects[MusicHudItem::More as usize]?;
    let groups = layout
        .hidden
        .iter()
        .map(|item| {
            vec![(
                *item as usize,
                layout.nominal_widths[*item as usize].unwrap(),
            )]
        })
        .collect::<Vec<_>>();
    Some(overflow_panel_layout(&groups, more, container, hud.top()))
}

#[cfg(windows)]
fn clear_music_speed_remainder(remainder: &mut WheelRemainder) {
    if matches!(remainder, WheelRemainder::Speed(_)) {
        *remainder = WheelRemainder::None;
    }
}

/// The click/drag and wheel owners use exactly the same hit rectangle.
#[cfg(windows)]
fn music_seek_hit_rect(hud: egui::Rect) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(hud.left() + 10.0, hud.top()),
        egui::pos2(hud.right() - 10.0, hud.top() + 22.0),
    )
}

#[cfg(windows)]
fn music_speed_wheel(
    ui: &egui::Ui,
    rect: egui::Rect,
    current: f64,
    remainder: &mut WheelRemainder,
) -> Option<f64> {
    let visible = rect.intersect(ui.clip_rect());
    if !ui.is_enabled()
        || !ui.ctx().input(|i| {
            i.pointer
                .hover_pos()
                .is_some_and(|pos| visible.contains(pos))
        })
    {
        clear_music_speed_remainder(remainder);
        return None;
    }
    let options = ui.ctx().options(|o| o.input_options);
    let line_points = options.line_scroll_speed.max(f32::MIN_POSITIVE);
    let page_height = ui.ctx().content_rect().height();
    let mut speed = current;
    let mut stepped = false;
    ui.ctx().input_mut(|input| {
        let before = input.events.len();
        input.events.retain(|event| {
            let egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if modifiers.alt
                || modifiers.ctrl
                || modifiers.shift
                || modifiers.command
                || modifiers.mac_cmd
            {
                return true;
            }
            let lines = match unit {
                egui::MouseWheelUnit::Line => delta.y,
                egui::MouseWheelUnit::Point => delta.y / line_points,
                egui::MouseWheelUnit::Page => delta.y * page_height / line_points,
            };
            if !lines.is_finite() {
                return false;
            }
            if lines != 0.0 {
                let steps = crate::seekbar_wheel::speed_steps(remainder, lines * 120.0);
                for _ in 0..steps.unsigned_abs() {
                    if let Some(next) =
                        crate::video::clock::step_playback_speed(speed, steps.signum())
                    {
                        speed = next;
                        stepped = true;
                    }
                }
            }
            false
        });
        if before != input.events.len() {
            // This raw owner runs inside the panel's ScrollArea, before its end().
            // Rebuild this pass's scroll projection from unowned events only;
            // modified events remain available to the panel and sibling raw routes.
            input.smooth_scroll_delta = crate::wheel_input::remaining_wheel_delta(input, options);
            input.discard_pending_scroll();
            crate::wheel_input::finish_raw_wheel_consumption(input);
        }
    });
    stepped.then_some(speed)
}

#[cfg(windows)]
impl MusicHudRowActions {
    fn merge(&mut self, other: Self) {
        self.seek_to = other.seek_to.or(self.seek_to);
        self.marker_jump = other.marker_jump.or(self.marker_jump);
        self.set_vol = other.set_vol.or(self.set_vol);
        self.set_speed = other.set_speed.or(self.set_speed);
        self.selected_audio_track = other.selected_audio_track.or(self.selected_audio_track);
        self.nav_file = other.nav_file.or(self.nav_file);
        self.seek_start |= other.seek_start;
        self.toggle_play |= other.toggle_play;
        self.cycle_loop |= other.cycle_loop;
        self.advance_ab_repeat |= other.advance_ab_repeat;
        self.cycle_continuous |= other.cycle_continuous;
        self.toggle_mute |= other.toggle_mute;
        self.vol_persist |= other.vol_persist;
        self.norm_action = other.norm_action.or(self.norm_action);
        self.part_action = other.part_action.or(self.part_action);
        self.toggle_effects |= other.toggle_effects;
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn draw_music_overflow_controls(
    ui: &mut egui::Ui,
    hud: egui::Rect,
    fs_idx: usize,
    chrome: &MusicChromeViewState,
    layout: &MusicHudRowLayout,
    limiter_visible: bool,
    presentation: MusicHudPresentation,
    keymap: &crate::keymap::Keymap,
    volume: &mut Option<f64>,
    popup: &mut PlaybackPopup,
    runtime: &mut MusicHudRuntime,
    remainder: &mut WheelRemainder,
    prepared_panel: Option<&crate::video::playback_controls::OverflowPanelLayout>,
    actions: &mut MusicHudRowActions,
) {
    use MusicHudItem::*;
    let ctx = ui.ctx().clone();
    let scope = ui.scope_id();
    let owned_popup_wheel = popup.is_open();
    let interactive = presentation == MusicHudPresentation::Interactive;
    let more = layout.rects[More as usize];
    let previous_part = match *popup {
        PlaybackPopup::Child {
            kind: PlaybackChildKind::Part,
            place,
        } => Some(place),
        _ => None,
    };
    if !interactive || more.is_none() && popup.overflow_open() {
        *popup = PlaybackPopup::Closed;
    }
    if popup.is_open()
        && let Some(pos) = ctx.input(crate::ui_helpers::any_button_press_origin)
    {
        let inside = more.is_some_and(|r| r.contains(pos))
            || PlaybackChildKind::ALL.into_iter().any(|kind| {
                layout.rects[music_child_item(kind) as usize].is_some_and(|r| r.contains(pos))
                    || runtime.child_buttons[kind as usize].is_some_and(|r| r.contains(pos))
            })
            || popup.overflow_open() && runtime.panel_rect.is_some_and(|r| r.contains(pos))
            || popup.child_kind().is_some()
                && runtime
                    .last_drawn_child_popup_rect
                    .is_some_and(|r| r.contains(pos));
        if !inside {
            *popup = PlaybackPopup::Closed;
        }
    }
    if let Some(rect) = more {
        ui.add_enabled_ui(interactive, |ui| {
            let response = ui.interact(
                rect,
                scope.with(("music_hud_more", fs_idx)),
                egui::Sense::click(),
            );
            draw_overlay_button_bg(
                ui.painter(),
                rect,
                response.hovered(),
                popup.overflow_open(),
            );
            crate::ui_fullscreen::draw_icons::draw_more_icon(
                ui.painter(),
                rect.center(),
                28.0 * 0.28,
            );
            if response.hover_tip_dark("その他の機能").clicked() {
                popup.toggle_more();
            }
        });
    }
    let mut places = [None; 20];
    for item in MUSIC_FALLING {
        let index = item as usize;
        places[index] = if layout.rects[index].is_some() {
            Some(MusicControlPlace::Bar)
        } else if popup.overflow_open() {
            Some(MusicControlPlace::Panel)
        } else {
            None
        };
        if places[index] != runtime.places[index] || !interactive {
            if let Some(old) = runtime.places[index] {
                let (old_ctx, old_scope, old_idx) = runtime
                    .scope
                    .as_ref()
                    .map(|(ctx, scope, idx, _)| (ctx, *scope, *idx))
                    .unwrap_or((&ctx, scope, fs_idx));
                finish_moved_control(old_ctx, music_control_id(old_scope, old_idx, item, old));
                if item == Norm {
                    finish_moved_control(
                        old_ctx,
                        music_control_id(old_scope, old_idx, item, old)
                            .with("popup")
                            .with("level"),
                    );
                }
                if item == Part {
                    finish_part_popup_controls(
                        old_ctx,
                        music_control_id(old_scope, old_idx, item, old).with("popup"),
                    );
                }
                if item == Speed {
                    finish_moved_control(
                        old_ctx,
                        music_placed_id(old_scope.with(("music_hud_speed_popup", old_idx)), old)
                            .with("fine_slider"),
                    );
                }
            }
            if matches!(item, Volume)
                && let Some(v) = volume.take()
            {
                actions.set_vol = Some(v);
                actions.vol_persist = true;
            }
            if matches!(item, Speed) {
                clear_music_speed_remainder(remainder);
            }
        }
        // Compare with the place itself: see draw_native_falling_controls.
        for kind in PlaybackChildKind::ALL {
            if music_child_item(kind) == item {
                popup.reconcile_child_place(kind, places[index], more.is_some());
            }
        }
    }
    runtime.places = places;
    runtime.scope = Some((ctx.clone(), scope, fs_idx, ctx.viewport_id()));
    for kind in PlaybackChildKind::ALL {
        runtime.child_buttons[kind as usize] = layout.rects[music_child_item(kind) as usize];
    }
    let painter = ui.painter_at(hud);
    let open_item = popup.child_kind().map(music_child_item);
    for item in MUSIC_FALLING
        .into_iter()
        .filter(|item| Some(*item) != open_item)
        .chain(
            MUSIC_FALLING
                .into_iter()
                .filter(|item| Some(*item) == open_item),
        )
    {
        if let Some(rect) = layout.rects[item as usize] {
            actions.merge(draw_music_falling_control(
                ui,
                &painter,
                item,
                rect,
                MusicControlPlace::Bar,
                scope,
                hud,
                hud.top(),
                fs_idx,
                chrome,
                layout,
                limiter_visible,
                presentation,
                keymap,
                volume,
                popup,
                runtime,
                remainder,
            ));
        }
    }
    if popup.overflow_open() {
        // A newly opened panel has no wheel admitted in the early input pass.
        let opening_panel = prepared_panel
            .is_none()
            .then(|| music_overflow_layout(layout, hud, ctx.content_rect()))
            .flatten();
        if let Some(panel) = prepared_panel.or(opening_panel.as_ref()) {
            // The panel owns raw wheel input, including its current pass and tail.
            // Speed removes its events inside the child draw before ScrollArea ends.
            let options = ctx.options(|o| o.input_options);
            ctx.input_mut(|input| {
                input.smooth_scroll_delta =
                    crate::wheel_input::remaining_wheel_delta(input, options);
                input.discard_pending_scroll();
            });
            let drawn = egui::Area::new(scope.with(("music_hud_overflow", fs_idx)))
                .order(egui::Order::Foreground)
                .fixed_pos(panel.frame.min)
                .show(&ctx, |ui| {
                    crate::os_theme::apply_dark_ui(ui);
                    egui::Frame::new()
                        .fill(egui::Color32::from_rgba_unmultiplied(0, 0, 0, 225))
                        .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(110)))
                        .corner_radius(egui::CornerRadius::same(4))
                        .inner_margin(egui::Margin::same(6))
                        .show(ui, |ui| {
                            let size =
                                (panel.frame.size() - egui::vec2(14.0, 14.0)).max(egui::Vec2::ZERO);
                            ui.allocate_ui_with_layout(
                                size,
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    let scroll = egui::ScrollArea::vertical()
                                        .id_salt(("music_overflow_scroll", fs_idx))
                                        .max_height(size.y)
                                        .min_scrolled_height(0.0)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            let origin = ui.cursor().min;
                                            ui.set_min_size(panel.content_size);
                                            let open_index = popup
                                                .child_kind()
                                                .map(|kind| music_child_item(kind) as usize);
                                            for &(index, local) in panel
                                                .items
                                                .iter()
                                                .filter(|(index, _)| Some(*index) != open_index)
                                                .chain(panel.items.iter().filter(|(index, _)| {
                                                    Some(*index) == open_index
                                                }))
                                            {
                                                let item = *MUSIC_FALLING
                                                    .iter()
                                                    .find(|item| **item as usize == index)
                                                    .unwrap();
                                                let rect = local.translate(origin.to_vec2());
                                                let visible = rect.intersect(ui.clip_rect());
                                                for kind in PlaybackChildKind::ALL {
                                                    if music_child_item(kind) == item {
                                                        runtime.child_buttons[kind as usize] =
                                                            visible
                                                                .is_positive()
                                                                .then_some(visible);
                                                    }
                                                }
                                                if !visible.is_positive() && matches!(item, Volume)
                                                {
                                                    finish_moved_control(
                                                        &ctx,
                                                        music_control_id(
                                                            scope,
                                                            fs_idx,
                                                            item,
                                                            MusicControlPlace::Panel,
                                                        ),
                                                    );
                                                    if let Some(v) = volume.take() {
                                                        actions.set_vol = Some(v);
                                                        actions.vol_persist = true;
                                                    }
                                                    runtime.places[index] = None;
                                                }
                                                if visible.is_positive() {
                                                    let painter = ui.painter().clone();
                                                    actions.merge(draw_music_falling_control(
                                                        ui,
                                                        &painter,
                                                        item,
                                                        rect,
                                                        MusicControlPlace::Panel,
                                                        scope,
                                                        hud,
                                                        panel.frame.top(),
                                                        fs_idx,
                                                        chrome,
                                                        layout,
                                                        limiter_visible,
                                                        presentation,
                                                        keymap,
                                                        volume,
                                                        popup,
                                                        runtime,
                                                        remainder,
                                                    ));
                                                }
                                            }
                                        });
                                    #[cfg(test)]
                                    ctx.data_mut(|data| {
                                        data.insert_temp(
                                            egui::Id::unique("music_overflow_scroll_probe"),
                                            (scroll.id, scroll.state.clamped_offset()),
                                        )
                                    });
                                    #[cfg(not(test))]
                                    let _ = scroll;
                                },
                            );
                        });
                });
            runtime.panel_rect = Some(drawn.response.rect);
            crate::cvd_sim::add_indicator_obstacle(&ctx, drawn.response.rect);
        }
    } else {
        runtime.panel_rect = None;
    }
    if !runtime.child_buttons[PlaybackChildKind::Speed as usize]
        .is_some_and(|r| ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| r.contains(p))))
    {
        clear_music_speed_remainder(remainder);
    }
    if !interactive || runtime.places[Volume as usize].is_none() {
        if let Some(v) = volume.take() {
            actions.set_vol = Some(v);
            actions.vol_persist = true;
        }
    }
    for kind in PlaybackChildKind::ALL {
        if runtime.places[music_child_item(kind) as usize].is_none()
            || runtime.child_buttons[kind as usize].is_none()
        {
            popup.child_moved(kind, more.is_some());
        }
    }
    if popup.child_kind().is_none() {
        runtime.last_drawn_child_popup_rect = None;
    }
    if let Some(place) = previous_part
        && *popup != PlaybackPopup::child(PlaybackChildKind::Part, place)
    {
        finish_part_popup_controls(
            &ctx,
            music_control_id(scope, fs_idx, Part, place).with("popup"),
        );
    }
    if owned_popup_wheel || popup.is_open() {
        consume_music_popup_wheel(&ctx);
    }
}

impl App {
    pub(crate) fn visible_music_playback_popup(&self) -> PlaybackPopup {
        self.music_playback_popup.visible(
            self.fullscreen_idx
                .is_some_and(|idx| self.music_normalize_modal_active(idx)),
        )
    }

    #[cfg(windows)]
    fn suspend_music_playback_controls(&mut self) {
        let mut retained = self.music_playback_popup;
        retained.retain_during_modal();
        let source = self.music_hud_runtime.source.clone();
        self.close_music_playback_controls();
        self.music_hud_runtime.source = source;
        self.music_playback_popup = retained;
    }

    pub(crate) fn close_music_playback_controls(&mut self) {
        self.music_playback_popup = PlaybackPopup::Closed;
        self.music_speed_wheel_remainder = WheelRemainder::None;
        #[cfg(windows)]
        {
            let owner = self.music_hud_runtime.pressed.take();
            if let Some(owner) = owner
                && let Some((ctx, _, _, _)) = &self.music_hud_runtime.scope
            {
                crate::video::playback_controls::queue_control_finish(ctx, owner);
            }
        }
        if self.music_hud_last_volume_target.take().is_some() {
            self.settings.save();
        }
        *self.music_hud_runtime = MusicHudRuntime::default();
    }

    #[cfg(windows)]
    pub(crate) fn prepare_music_hud_for_wheel(
        &mut self,
        ui: &egui::Ui,
        container: egui::Rect,
        hud: egui::Rect,
        fs_idx: usize,
    ) {
        let source = self.fs_music_source_for_idx(fs_idx);
        if self.music_hud_runtime.source.is_some() && self.music_hud_runtime.source != source {
            self.close_music_playback_controls();
        }
        self.music_hud_runtime.source = source;
        let pass = ui.ctx().cumulative_pass_nr();
        let viewport = ui.ctx().viewport_id();
        if self.music_hud_runtime.frame.as_ref().is_some_and(|f| {
            f.pass == pass && f.viewport == viewport && f.fs_idx == fs_idx && f.hud == hud
        }) {
            return;
        }
        let (pos, dur, playing, rows, seek_available) = match self.fs_cache.get(&fs_idx) {
            Some(FsCacheEntry::Video { player, .. }) => (
                player.position().max(0.0),
                player.duration().max(0.0),
                player.is_playing(),
                player
                    .info()
                    .map(|info| {
                        crate::video::audio_track_ui::audio_track_rows(
                            info,
                            player.audio_track_selection(),
                            matches!(
                                player.audio_track_display_state(),
                                Some(crate::video::AudioTrackSelectionDisplayState::Deferred)
                            ),
                        )
                    })
                    .unwrap_or_default(),
                player.error().is_none(),
            ),
            _ => (0.0, 0.0, false, Vec::new(), false),
        };
        let chrome =
            self.active_music_chrome_view_state(fs_idx, String::new(), pos, dur, playing, false);
        let layout = music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &rows));
        if matches!(
            chrome.normalize_ui_state,
            crate::video::normalize_types::NormalizeUiState::Scanning
        ) {
            self.suspend_music_playback_controls();
        }
        if layout.rects[MusicHudItem::More as usize].is_none()
            && self.visible_music_playback_popup().overflow_open()
        {
            self.music_playback_popup = PlaybackPopup::Closed;
        }
        if let PlaybackPopup::Child {
            kind,
            place: MusicControlPlace::Bar,
        } = self.visible_music_playback_popup()
            && layout.rects[music_child_item(kind) as usize].is_none()
        {
            self.music_playback_popup
                .child_moved(kind, layout.rects[MusicHudItem::More as usize].is_some());
        }
        let panel = music_overflow_layout(&layout, hud, container);
        self.music_hud_runtime.frame = Some(MusicHudFrame {
            pass,
            viewport,
            fs_idx,
            hud,
            seek_enabled: seek_available
                && dur > 0.0
                && !matches!(
                    chrome.normalize_ui_state,
                    crate::video::normalize_types::NormalizeUiState::Scanning
                ),
            layout,
            panel,
        });
    }

    /// Claim seek-row wheel before normal viewer and timeline wheel routing.
    #[cfg(windows)]
    pub(crate) fn consume_music_seek_wheel(&mut self, ui: &egui::Ui, front_ui: bool) {
        let ctx = ui.ctx();
        let rect = self.music_hud_runtime.frame.as_ref().and_then(|frame| {
            (frame.pass == ctx.cumulative_pass_nr()
                && frame.viewport == ctx.viewport_id()
                && frame.seek_enabled
                && !front_ui
                && !self.music_bookmark_modal_open()
                && !self.music_normalize_modal_active(frame.fs_idx)
                && !self.visible_music_playback_popup().is_open()
                && !egui::Popup::is_any_open(ctx)
                && !self
                    .music_vst_shell
                    .is_some_and(|shell| shell.covers_music_view())
                && !self.video_audio_vst_active_for(frame.fs_idx))
            .then(|| music_seek_hit_rect(frame.hud).intersect(ui.clip_rect()))
        });
        let Some(rect) = rect.filter(|_| ui.is_enabled()) else {
            if matches!(self.music_speed_wheel_remainder, WheelRemainder::Seek(_)) {
                self.music_speed_wheel_remainder = WheelRemainder::None;
            }
            return;
        };
        // The final egui hover position may belong to a later event. Start at
        // the viewport's begin-pass provenance and adjudicate each delivered
        // event in order, including leave-and-return within one frame.
        let mut pointer = crate::ui_fullscreen::fullscreen_pointer_position_before_events(ctx);
        let owns_at = |pointer: Option<egui::Pos2>| {
            pointer.is_some_and(|p| {
                rect.contains(p)
                    && ctx
                        .layer_id_at(p)
                        .is_none_or(|top| top.order <= ui.layer_id().order)
            })
        };
        if !owns_at(pointer) && matches!(self.music_speed_wheel_remainder, WheelRemainder::Seek(_))
        {
            self.music_speed_wheel_remainder = WheelRemainder::None;
        }
        let events = ctx.input(|input| input.events.clone());
        let ownership = events
            .iter()
            .map(|event| {
                match event {
                    egui::Event::PointerMoved(pos) | egui::Event::PointerButton { pos, .. } => {
                        pointer = Some(*pos)
                    }
                    egui::Event::PointerGone => pointer = None,
                    _ => {}
                }
                owns_at(pointer)
            })
            .collect::<Vec<_>>();
        let bounds = ctx.input(|i| i.viewport().inner_rect).and_then(|inner| {
            crate::seekbar_wheel::physical_bounds(rect, inner.min, ctx.pixels_per_point())
        });
        let reverse = self.settings.ring_shortcuts.seekbar_wheel_reverse;
        let width = self.settings.ring_shortcuts.seekbar_wheel_pixels;
        let options = ctx.options(|o| o.input_options);
        let line_points = options.line_scroll_speed.max(f32::MIN_POSITIVE);
        let height = ctx.content_rect().height();
        ctx.input_mut(|input| {
            // egui has already applied the complete batch. A later press may
            // therefore already be held at the OS when this earlier wheel runs.
            let final_button_down = input.pointer.any_down();
            let mut buttons = [
                input.pointer.button_down(egui::PointerButton::Primary),
                input.pointer.button_down(egui::PointerButton::Secondary),
                input.pointer.button_down(egui::PointerButton::Middle),
                input.pointer.button_down(egui::PointerButton::Extra1),
                input.pointer.button_down(egui::PointerButton::Extra2),
            ];
            // Recover the state before this batch, then apply button changes in
            // delivered order. A release before wheel permits cursor motion.
            for event in input.events.iter().rev() {
                if let egui::Event::PointerButton {
                    button, pressed, ..
                } = event
                {
                    buttons[*button as usize] = !pressed;
                } else if let egui::Event::PointerButtonReleased { button, .. } = event {
                    buttons[*button as usize] = true;
                }
            }
            // Touch-generated pointer events can outlive their contact. Protect
            // the complete contact frame, including its terminal event.
            let touch_contact = input.any_touches()
                || input
                    .events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Touch { .. }));
            let before = input.events.len();
            let mut ownership = ownership.into_iter();
            input.events.retain(|event| {
                let owns = ownership
                    .next()
                    .expect("one ownership decision per raw event");
                if !owns && matches!(self.music_speed_wheel_remainder, WheelRemainder::Seek(_)) {
                    self.music_speed_wheel_remainder = WheelRemainder::None;
                }
                if let egui::Event::PointerButton {
                    button, pressed, ..
                } = event
                {
                    buttons[*button as usize] = *pressed;
                } else if let egui::Event::PointerButtonReleased { button, .. } = event {
                    buttons[*button as usize] = false;
                }
                let egui::Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    phase,
                    ..
                } = event
                else {
                    return true;
                };
                if !owns {
                    return true;
                }
                if final_button_down
                    || touch_contact
                    || buttons.iter().any(|down| *down)
                    || bounds.is_none()
                {
                    self.music_speed_wheel_remainder = WheelRemainder::None;
                    return false;
                }
                if *phase == egui::TouchPhase::Move {
                    let lines = match unit {
                        egui::MouseWheelUnit::Line => delta.y,
                        egui::MouseWheelUnit::Point => delta.y / line_points,
                        egui::MouseWheelUnit::Page => delta.y * height / line_points,
                    };
                    let pixels = crate::seekbar_wheel::seek_pixels(
                        &mut self.music_speed_wheel_remainder,
                        lines * 120.0,
                        reverse,
                        width,
                        modifiers.shift,
                        modifiers.ctrl,
                    );
                    if pixels != 0 {
                        crate::seekbar_wheel::move_cursor(pixels, bounds.unwrap());
                    }
                }
                false
            });
            if input.events.len() != before {
                input.smooth_scroll_delta =
                    crate::wheel_input::remaining_wheel_delta(input, options);
                input.discard_pending_scroll();
                crate::wheel_input::finish_raw_wheel_consumption(input);
            }
        });
    }

    #[cfg(windows)]
    pub(crate) fn music_speed_owns_wheel(
        &self,
        ctx: &egui::Context,
        modifiers: egui::Modifiers,
    ) -> bool {
        if modifiers.alt
            || modifiers.ctrl
            || modifiers.shift
            || modifiers.command
            || modifiers.mac_cmd
        {
            return false;
        }
        if self.music_bookmark_modal_open()
            || self
                .fullscreen_idx
                .is_some_and(|idx| self.music_normalize_modal_active(idx))
        {
            return false;
        }
        let Some(frame) = self.music_hud_runtime.frame.as_ref() else {
            return false;
        };
        if self
            .music_vst_shell
            .is_some_and(|shell| shell.covers_music_view())
            || self.video_audio_vst_active_for(frame.fs_idx)
        {
            return false;
        }
        frame.pass == ctx.cumulative_pass_nr()
            && frame.viewport == ctx.viewport_id()
            && ctx.input(|i| {
                i.pointer.hover_pos().is_some_and(|pos| {
                    frame.layout.rects[MusicHudItem::Speed as usize]
                        .is_some_and(|r| r.contains(pos))
                })
            })
    }
}

/// Actual playback widgets, shared with snapshots. App applies the returned
/// intents through the existing owners after the seek row and HUD have drawn.
#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn draw_music_playback_row(
    ui: &mut egui::Ui,
    hud_rect: egui::Rect,
    fs_idx: usize,
    chrome: &MusicChromeViewState,
    layout: &MusicHudRowLayout,
    audio_track_rows: &[crate::video::audio_track_ui::AudioTrackRow],
    audio_track_selector_id: egui::Id,
    limiter_visible: bool,
    presentation: MusicHudPresentation,
    keymap: &crate::keymap::Keymap,
    last_volume_target: &mut Option<f64>,
    speed_popup_state: &mut bool,
) -> MusicHudRowActions {
    // Compatibility entry for the existing pure scan/snapshot fixtures. The App
    // uses its own typed owner through draw_music_playback_row_with_popup.
    let state_id = ui.scope_id().with(("music_hud_fixture_owner", fs_idx));
    let (cached_popup, mut runtime, mut remainder) = ui
        .ctx()
        .data(|data| data.get_temp::<(PlaybackPopup, MusicHudRuntime, WheelRemainder)>(state_id))
        .unwrap_or_default();
    let mut popup = if cached_popup.overflow_open() {
        cached_popup
    } else if *speed_popup_state {
        PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Bar)
    } else {
        PlaybackPopup::Closed
    };
    let mut passive_volume = None;
    let volume = if presentation == MusicHudPresentation::Interactive {
        last_volume_target
    } else {
        &mut passive_volume
    };
    let result = draw_music_playback_row_with_popup(
        ui,
        hud_rect,
        fs_idx,
        chrome,
        layout,
        audio_track_rows,
        audio_track_selector_id,
        limiter_visible,
        presentation,
        keymap,
        volume,
        &mut popup,
        &mut runtime,
        &mut remainder,
        None,
    );
    if presentation == MusicHudPresentation::Interactive {
        *speed_popup_state = popup.child_open(PlaybackChildKind::Speed);
        // Do not store a Context clone inside that same Context's temporary data.
        runtime.scope = None;
        ui.ctx()
            .data_mut(|data| data.insert_temp(state_id, (popup, runtime, remainder)));
    }
    result
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn draw_music_playback_row_with_popup(
    ui: &mut egui::Ui,
    hud_rect: egui::Rect,
    fs_idx: usize,
    chrome: &MusicChromeViewState,
    layout: &MusicHudRowLayout,
    audio_track_rows: &[crate::video::audio_track_ui::AudioTrackRow],
    audio_track_selector_id: egui::Id,
    limiter_visible: bool,
    presentation: MusicHudPresentation,
    keymap: &crate::keymap::Keymap,
    last_volume_target: &mut Option<f64>,
    popup: &mut PlaybackPopup,
    runtime: &mut MusicHudRuntime,
    remainder: &mut WheelRemainder,
    panel: Option<&crate::video::playback_controls::OverflowPanelLayout>,
) -> MusicHudRowActions {
    let interactive = presentation == MusicHudPresentation::Interactive;
    // Passive chrome owns no active input state. App performs any required
    // owner-side cancellation (scan/modal entry) before requesting this draw.
    let mut passive_volume = None;
    let mut passive_popup = PlaybackPopup::Closed;
    let mut passive_runtime = MusicHudRuntime::default();
    let mut passive_remainder = WheelRemainder::None;
    let (last_volume_target, popup, runtime, remainder) = if interactive {
        (last_volume_target, popup, runtime, remainder)
    } else {
        (
            &mut passive_volume,
            &mut passive_popup,
            &mut passive_runtime,
            &mut passive_remainder,
        )
    };
    let owned_popup_wheel = popup.is_open();
    let audio_before = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(audio_track_selector_id))
        .unwrap_or(false);
    let painter = ui.painter_at(hud_rect);
    let bsz = 28.0;
    let playing = chrome.playing;
    let muted = chrome.muted;
    let button_sense = if interactive {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let seek_to = None;
    let seek_start = false;
    let mut toggle_play = false;
    let cycle_loop = false;
    let advance_ab_repeat = false;
    let cycle_continuous = false;
    let mut toggle_mute = false;
    let set_vol = None;
    let vol_persist = false;
    let set_speed = None;
    let mut selected_audio_track = None;
    let norm_action = None;
    let part_action = None;
    let toggle_effects = false;
    let nav_file;
    let sc_play = keymap.first_chord_label(crate::keymap::KeyAction::VideoPlayPause);
    let sc_mute = keymap.first_chord_label(crate::keymap::KeyAction::VideoMute);
    let sc_prev_file = keymap.first_chord_label(crate::keymap::KeyAction::VideoPrevFile);
    let sc_next_file = keymap.first_chord_label(crate::keymap::KeyAction::VideoNextFile);
    // ── コントロール行: 左クラスタ ──
    // 並び順・グループ間隔・左端揃えを動画 native HUD に完全一致させる (Inc 7 ③ 実機 FB):
    //   [頭出し][再生] | [ループ][連続][前ファイル][次ファイル] | [前マーカー][次マーカー]
    // 前/次ファイル (↑↓ = VideoPrevFile/NextFile) は音声でも表示する (実機 FB: 動画と揃える)。
    // 動画のキャプチャパレット (コマ送り ◀▶ / スクショ / 保存) だけは音声では非表示
    // (§5.8「音楽は無視」)。グループ内 = gap、境界 = gap + group_gap_extra、始点 = side_pad。
    // ボタン描画は動画 HUD と共有の primitive を使う (Inc 5c-B3):
    // 背景 = `draw_overlay_button_bg` (hover / active blue)、アイコン = 各
    // `draw_overlay_*_icon`。これで頭出し / 再生 / 前後マーカー / ループの見た目が
    // 動画 HUD と揃う (頭出し = 動画 replay ↺、前後 = |◀ / ▶| skip-to-marker)。

    if let Some(r) = layout.rects[MusicHudItem::Play as usize] {
        let painter = if r.width() < 28.0 {
            painter.with_clip_rect(r)
        } else {
            painter.clone()
        };
        // 再生 / 一時停止

        let resp = ui
            .interact(
                r,
                ui.scope_id().with(("music_hud_play", fs_idx)),
                button_sense,
            )
            .hover_tip_dark(label_with_shortcut(
                if playing { "一時停止" } else { "再生" },
                sc_play.as_deref(),
            ));
        draw_overlay_button_bg(&painter, r, resp.hovered(), false);
        if playing {
            draw_overlay_pause_icon(&painter, r.center(), bsz * 0.30);
        } else {
            draw_overlay_play_icon(&painter, r.center(), bsz * 0.38);
        }
        if resp.clicked() {
            toggle_play = true;
        }
    }

    // グループ境界: [頭出し][再生] | [ループ][連続]

    let navigation_rects = layout.navigation();
    // 前ファイル (↑ = 前の項目、動画 HUD の ↑ = VideoPrevFile と同一)。continuous と同じ
    // group B に含める (gap のみ、境界なし)。前/次フレーム (コマ送り) とキャプチャは非表示。
    if presentation != MusicHudPresentation::NormalizeScan {
        nav_file = draw_music_file_navigation(
            ui,
            navigation_rects,
            fs_idx,
            button_sense,
            [sc_prev_file.as_deref(), sc_next_file.as_deref()],
            false,
        );
    } else {
        nav_file = None;
    }

    // グループ境界: [ループ][連続][前ファイル][次ファイル] | [前マーカー][次マーカー]

    // ── コントロール行: 右クラスタ (右寄せ: リミッター / dB ラベル / 音量 / Norm /
    // ミュート / 速度 / 時間) ──
    if layout.rects[MusicHudItem::Track as usize].is_none() {
        ui.ctx()
            .data_mut(|data| data.insert_temp(audio_track_selector_id, false));
    }
    // リミッター作動ドット (最右、動画 HUD の vol_label の右に置くのと同じ)。
    // スロット幅は Norm ON/OFF に関わらず常に確保し、トグルで右クラスタのボタン位置がずれない
    // ようにする。赤ドットは Norm の有無に関係なく「出力リミッターが作動したとき」に描く
    // (リミッターは VST / 音量>100% / Norm+ で作動しうるので、Norm OFF でもブースト時に点灯する)。

    // ドット中心は rx - limiter_slot_w*0.5。スロットは常に詰めるので、dB ラベル右端が
    // ドット中心の limiter_slot_w*0.5 (=7px) 左に来て、動画 HUD の vol_label→limiter 間隔と一致する。
    // 現在音量の dB 表示ラベル (最右、動画 HUD の「スライダーの右」配置に合わせる)。
    // ミュート状態に関わらず実効音量を dB で示す。共有の
    // `format_video_volume_db_compact` を使い動画と表記を揃える (-∞dB / 0.0dB / +3.0dB)。

    // 音量 dB フェーダーは動画/音楽共有の `draw_overlay_volume_slider` を使う
    // (Inc 5c-B1)。トラック + fill (0dB 未満グレー / 0dB 超ブースト黄) + dB 目盛り +
    // クリック/ドラッグ/ダブルクリック (0dB リセット) が動画 HUD と完全に揃う。
    // フェーダーマッピングは `video_volume_*_fader_pos` (-80..+18dB) を共有し、独自 dB
    // マップだと高ブースト/微小音量がつぶれる問題 (Codex P3) も解消済み。永続化は
    // ドラッグ確定 / クリック / ダブルクリック時のみ (`persist=true`、毎フレーム save 回避)。

    // 音量ノーマライズボタン (Norm、音量スライダーとミュートの間)。動画 native HUD と
    // 同じ 5 状態・配色・ラベルで描く。左クリックのみ (右クリックは背後 FS と二重動作の
    // ため不使用): Off→ON / OnApplied・ProvisionalApplied→OFF / OnUnmeasured→OFF (末尾の
    // apply 参照)。測定は open 時の自動スキャンが担う。スキャン機構が windows 限定のため
    // windows でのみ描く。

    if let Some(mute_r) = layout.rects[MusicHudItem::Mute as usize] {
        let painter = if mute_r.width() < 28.0 {
            painter.with_clip_rect(mute_r)
        } else {
            painter.clone()
        };
        // ミュート
        let mresp = ui
            .interact(
                mute_r,
                ui.scope_id().with(("music_hud_mute", fs_idx)),
                button_sense,
            )
            .hover_tip_dark(label_with_shortcut(
                if muted {
                    "ミュート解除"
                } else {
                    "ミュート"
                },
                sc_mute.as_deref(),
            ));
        draw_overlay_button_bg(&painter, mute_r, mresp.hovered(), muted);
        draw_overlay_speaker_icon(&painter, mute_r.center(), bsz * 0.46, muted);
        if mresp.clicked() {
            toggle_mute = true;
        }
    }

    if let Some(track_rect) = layout.rects[MusicHudItem::Track as usize] {
        selected_audio_track = draw_music_audio_track_selector(
            ui,
            track_rect,
            &audio_track_rows,
            interactive,
            audio_track_selector_id,
        );
    }
    // 再生速度: 動画/音楽共有の speed ボタン + プリセット popup (Inc 5c-B2)。
    // 左クリックで popup をトグル、ダブルクリックで x1。動画と同じ 11
    // プリセット (`PLAYBACK_SPEED_CHOICES`) / ラベル形式 (`format_playback_speed`) に揃う。
    // 速度ボタン幅は動画 native HUD の speed_w (= btn_size * 1.55) に揃える (Inc 7 ③)。

    // 時間表示は動画 native HUD に揃える (Inc 7 ③): 速度ボタンの左に time_w=132 の固定
    // スロットを取り、その左端に LEFT_CENTER・14px・白(238) で置く。旧実装は速度ボタンに
    // 右寄せで密着していて、動画 (左寄せ・スロット左端) と再生時間の x がズレていた。

    let audio_after = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(audio_track_selector_id))
        .unwrap_or(false);
    if !audio_before && audio_after {
        *popup = PlaybackPopup::Closed;
    }
    if interactive && vol_persist {
        *last_volume_target = None;
    }
    let mut actions = MusicHudRowActions {
        seek_to,
        marker_jump: None,
        seek_start,
        toggle_play,
        cycle_loop,
        advance_ab_repeat,
        cycle_continuous,
        toggle_mute,
        set_vol,
        vol_persist,
        set_speed,
        selected_audio_track,
        nav_file,
        norm_action,
        part_action,
        toggle_effects,
    };
    draw_music_overflow_controls(
        ui,
        hud_rect,
        fs_idx,
        chrome,
        layout,
        limiter_visible,
        presentation,
        keymap,
        last_volume_target,
        popup,
        runtime,
        remainder,
        panel,
        &mut actions,
    );
    if popup.is_open() {
        ui.ctx()
            .data_mut(|data| data.insert_temp(audio_track_selector_id, false));
    }
    if owned_popup_wheel {
        consume_music_popup_wheel(ui.ctx());
    }
    if interactive {
        let scope = ui.scope_id();
        let ids = MUSIC_FALLING
            .into_iter()
            .filter_map(|item| {
                runtime.places[item as usize]
                    .map(|place| music_control_id(scope, fs_idx, item, place))
            })
            .chain(
                [MusicControlPlace::Bar, MusicControlPlace::Panel].map(|place| {
                    music_control_id(scope, fs_idx, MusicHudItem::Norm, place)
                        .with("popup")
                        .with("level")
                }),
            )
            .chain(
                [MusicControlPlace::Bar, MusicControlPlace::Panel]
                    .into_iter()
                    .flat_map(|place| {
                        crate::video::native_presenter::overlay_draw::part_popup_control_ids(
                            music_control_id(scope, fs_idx, MusicHudItem::Part, place)
                                .with("popup"),
                        )
                    }),
            )
            .chain(
                [MusicControlPlace::Bar, MusicControlPlace::Panel].map(|place| {
                    music_placed_id(scope.with(("music_hud_speed_popup", fs_idx)), place)
                        .with("fine_slider")
                }),
            )
            .chain(
                layout.rects[MusicHudItem::More as usize]
                    .map(|_| scope.with(("music_hud_more", fs_idx))),
            );
        runtime.pressed = crate::video::playback_controls::record_pressed_control(ui.ctx(), ids);
    }
    actions
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn draw_music_falling_control(
    ui: &mut egui::Ui,
    base_painter: &egui::Painter,
    item: MusicHudItem,
    rect: egui::Rect,
    place: MusicControlPlace,
    bar_scope: egui::Id,
    hud_rect: egui::Rect,
    popup_top: f32,
    fs_idx: usize,
    chrome: &MusicChromeViewState,
    layout: &MusicHudRowLayout,
    limiter_visible: bool,
    presentation: MusicHudPresentation,
    keymap: &crate::keymap::Keymap,
    last_volume_target: &mut Option<f64>,
    popup: &mut PlaybackPopup,
    runtime: &mut MusicHudRuntime,
    remainder: &mut WheelRemainder,
) -> MusicHudRowActions {
    let interactive = presentation == MusicHudPresentation::Interactive;
    // Volume endpoint ticks are centered on the slot edges; retain their stroke.
    let clip_rect = if matches!(item, MusicHudItem::Volume) {
        rect.expand2(egui::vec2(1.0, 0.0))
    } else {
        rect
    };
    let painter = base_painter.with_clip_rect(base_painter.clip_rect().intersect(clip_rect));
    let controls_cy = rect.center().y;
    let text_center_y = controls_cy + 4.0;
    let bsz = 28.0;
    let cur_vol = chrome.volume;
    let speed = chrome.playback_speed;
    let continuous_mode = chrome.continuous_mode;
    let ab_repeat = chrome.ab_repeat;
    let marker_secs = &chrome.bookmark_secs;
    let loop_eff = crate::settings::effective_loop_mode(
        chrome.loop_mode,
        false,
        chrome.bookmarks_loaded && !marker_secs.is_empty(),
    );
    let button_sense = if interactive {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let seek_to = None;
    let mut marker_jump = None;
    let mut seek_start = false;
    let toggle_play = false;
    let mut cycle_loop = false;
    let mut advance_ab_repeat = false;
    let mut cycle_continuous = false;
    let toggle_mute = false;
    let mut set_vol = None;
    let mut vol_persist = false;
    let mut set_speed = None;
    let selected_audio_track = None;
    let mut norm_action = None;
    let mut part_action = None;
    let mut toggle_effects = false;
    let nav_file = None;
    let sc_seek_start = keymap.first_chord_label(crate::keymap::KeyAction::VideoSeekStart);
    let sc_marker_prev = keymap.first_chord_label(crate::keymap::KeyAction::VideoMarkerPrev);
    let sc_marker_next = keymap.first_chord_label(crate::keymap::KeyAction::VideoMarkerNext);
    let sc_loop = keymap.first_chord_label(crate::keymap::KeyAction::VideoLoop);
    let markers_present = !marker_secs.is_empty();
    match item {
        MusicHudItem::Start => {
            let r = rect;

            // 頭出し (動画 replay = 頭出し + 即再生と同義)

            let resp = ui
                .interact(
                    r,
                    music_control_id(bar_scope, fs_idx, item, place),
                    button_sense,
                )
                .hover_tip_dark(label_with_shortcut("頭出し", sc_seek_start.as_deref()));
            draw_overlay_button_bg(&painter, r, resp.hovered(), false);
            draw_overlay_replay_icon(&painter, r.center(), bsz * 0.36);
            if resp.clicked() {
                seek_start = true;
            }
        }
        MusicHudItem::Loop => {
            let r = rect;
            // ループ (Off → 全体 → ブックマーク間 → Off で循環、動画 L キーと共有)。アイコン描画・
            // 配色は動画 HUD (native_presenter) と揃える: 連続再生中は淡色 + no-op、mode_active は
            // 水色、ブックマークモードは「ブックマークアイコン + 小さめループアイコン」の合成表示。
            use crate::settings::VideoLoopMode;
            let continuous_active = continuous_mode.is_enabled() || !ab_repeat.is_off();
            let mode_active = !continuous_active && !matches!(loop_eff, VideoLoopMode::Off);
            let loop_icon_color = if continuous_active {
                egui::Color32::from_gray(120)
            } else if mode_active {
                egui::Color32::from_rgb(170, 230, 255)
            } else {
                egui::Color32::from_rgb(238, 238, 238)
            };
            let loop_tooltip = if continuous_mode.is_enabled() {
                "連続再生中はループ無効"
            } else if !ab_repeat.is_off() {
                "A-B リピート中はループを切り替えられません"
            } else {
                match loop_eff {
                    VideoLoopMode::Off => "ループ再生",
                    VideoLoopMode::Full => "ループ: 全体",
                    VideoLoopMode::Bookmark => "ループ: ブックマーク",
                    VideoLoopMode::Chapter => "ループ: 全体",
                }
            };

            let resp = ui
                .interact(
                    r,
                    music_control_id(bar_scope, fs_idx, item, place),
                    button_sense,
                )
                .hover_tip_dark(label_with_shortcut(loop_tooltip, sc_loop.as_deref()));
            draw_overlay_button_bg(
                &painter,
                r,
                resp.hovered() && !continuous_active,
                mode_active,
            );
            let ir = bsz * 0.36;
            let ic = r.center();
            match loop_eff {
                VideoLoopMode::Bookmark => {
                    // 動画 HUD と同じ「上=ブックマーク / 下=小さめループ」の合成 (Chapter は音声に無い)。
                    draw_overlay_loop_icon(
                        &painter,
                        egui::pos2(ic.x, ic.y + ir * 0.18),
                        ir * 0.65,
                        loop_icon_color,
                    );
                    draw_overlay_bookmark_icon(
                        &painter,
                        egui::pos2(ic.x, ic.y - ir * 0.55),
                        ir * 0.32,
                        if continuous_active {
                            loop_icon_color
                        } else {
                            egui::Color32::from_rgb(255, 220, 82)
                        },
                    );
                }
                _ => {
                    draw_overlay_loop_icon(&painter, ic, ir, loop_icon_color);
                }
            }
            if resp.clicked() {
                cycle_loop = true;
            }
        }
        MusicHudItem::AbRepeat => {
            let r = rect;
            let tooltip = if continuous_mode.is_enabled() {
                "連続再生中は A-B リピート無効".into()
            } else {
                crate::video::native_presenter::overlay_draw::ab_repeat_tooltip(ab_repeat)
            };
            let resp = ui
                .interact(
                    r,
                    music_control_id(bar_scope, fs_idx, item, place),
                    button_sense,
                )
                .hover_tip_dark(label_with_shortcut(
                    &tooltip,
                    keymap
                        .ui_chord_label(crate::keymap::KeyAction::VideoAbRepeat)
                        .as_deref(),
                ));
            crate::video::native_presenter::overlay_draw::draw_ab_repeat_button(
                &painter,
                r,
                ab_repeat,
                continuous_mode.is_enabled(),
                resp.hovered(),
            );
            advance_ab_repeat = resp.clicked();
        }
        MusicHudItem::Continuous => {
            let r = rect;
            // 連続再生 (Off → 連続 → 連続+ループ で循環、動画と共有)。
            let cont_tooltip = match continuous_mode {
                crate::video::VideoContinuousMode::Off => "連続再生: OFF",
                crate::video::VideoContinuousMode::Continuous => "連続再生",
                crate::video::VideoContinuousMode::ContinuousLoop => "連続再生 + ループ",
            };

            let resp = ui
                .interact(
                    r,
                    music_control_id(bar_scope, fs_idx, item, place),
                    button_sense,
                )
                .hover_tip_dark(cont_tooltip);
            draw_overlay_button_bg(&painter, r, resp.hovered(), continuous_mode.is_enabled());
            draw_overlay_continuous_icon(&painter, r, continuous_mode);
            if resp.clicked() {
                cycle_continuous = true;
            }
        }
        MusicHudItem::PrevMarker => {
            let r = rect;
            // 前ブックマーク (|◀)

            let resp = ui
                .interact(
                    r,
                    music_control_id(bar_scope, fs_idx, item, place),
                    button_sense,
                )
                .hover_tip_dark(label_with_shortcut(
                    "前のブックマーク",
                    sc_marker_prev.as_deref(),
                ));
            draw_overlay_button_bg(&painter, r, resp.hovered(), false);
            draw_overlay_skip_to_marker_icon(&painter, r, -1, markers_present);
            if resp.clicked() && markers_present {
                marker_jump = Some(false);
            }
        }
        MusicHudItem::NextMarker => {
            let r = rect;
            // 次ブックマーク (▶|)

            let resp = ui
                .interact(
                    r,
                    music_control_id(bar_scope, fs_idx, item, place),
                    button_sense,
                )
                .hover_tip_dark(label_with_shortcut(
                    "次のブックマーク",
                    sc_marker_next.as_deref(),
                ));
            draw_overlay_button_bg(&painter, r, resp.hovered(), false);
            draw_overlay_skip_to_marker_icon(&painter, r, 1, markers_present);
            if resp.clicked() && markers_present {
                marker_jump = Some(true);
            }
        }
        MusicHudItem::Db => {
            let label_rect = rect;
            let vol_db_label =
                crate::video::native_presenter::format_video_volume_db_compact(cur_vol);
            let vol_label_color = if cur_vol > 1.0 {
                egui::Color32::from_rgb(255, 210, 80)
            } else {
                egui::Color32::from_rgb(238, 238, 238)
            };
            painter.text(
                egui::pos2(label_rect.right(), text_center_y),
                egui::Align2::RIGHT_CENTER,
                vol_db_label,
                crate::ui_fonts::hud_text_font(13.0),
                vol_label_color,
            );
        }
        MusicHudItem::Volume => {
            let volume_slot = rect;
            let vol_rect = egui::Rect::from_center_size(
                volume_slot.center(),
                egui::vec2(volume_slot.width(), 8.0),
            );
            // 音量ツールチップに Shift+↑↓ (`VideoVolumeUp/Down`) のショートカットを併記する
            // (動画 HUD と揃える、実機 FB 2026-07-02)。`&mut self` を握る `vol_target` より前に
            // owned String を作っておき、借用衝突を避ける。
            let vol_shortcut = {
                let up = keymap.first_chord_label(crate::keymap::KeyAction::VideoVolumeUp);
                let down = keymap.first_chord_label(crate::keymap::KeyAction::VideoVolumeDown);
                match (up, down) {
                    (Some(u), Some(d)) => {
                        crate::keymap::format_shortcut_label("", Some(&format!("{u} / {d}")))
                    }
                    (Some(s), None) | (None, Some(s)) => {
                        crate::keymap::format_shortcut_label("", Some(&s))
                    }
                    (None, None) => String::new(),
                }
            };
            let vol_tooltip = format!("音量 (ダブルクリックで 0dB){vol_shortcut}");
            // モーダル表示中 (`!interactive`) は HUD 操作を一切自 state に反映しない不変条件を
            // 守るため、ドラッグ確定用の frame 跨ぎ state をダミーに逃がす (Codex 5c-B1 P3)。
            // set_vol / vol_persist は末尾の early-return で捨てられるが、`last_volume_target` は
            // 自 state なので明示的にガードしないと汚れる (5c-A の多層防御と同趣旨)。
            let mut dummy_vol_target = None;
            let vol_target = if interactive {
                &mut *last_volume_target
            } else {
                &mut dummy_vol_target
            };
            let volume_id = music_control_id(bar_scope, fs_idx, item, place);
            let volume_change = ui
                .add_enabled_ui(interactive, |ui| {
                    draw_overlay_volume_slider(
                        ui,
                        &painter,
                        vol_rect,
                        cur_vol,
                        volume_id,
                        Some(vol_tooltip),
                        vol_target,
                    )
                })
                .inner;
            if let Some((v, persist)) = volume_change {
                set_vol = Some(crate::settings::clamp_video_volume(v));
                vol_persist = persist;
            }
        }
        MusicHudItem::Fx => {
            let state = chrome.audio_effects;
            let shortcut = keymap.ui_chord_label(crate::keymap::KeyAction::VideoAudioEffectsToggle);
            let response = ui
                .interact(
                    rect,
                    music_control_id(bar_scope, fs_idx, item, place),
                    button_sense,
                )
                .hover_tip_dark(state.tooltip(shortcut.as_deref()));
            crate::video::native_presenter::draw_audio_effects_button(
                &painter,
                rect,
                state,
                response.hovered(),
            );
            toggle_effects = response.clicked();
        }
        MusicHudItem::Part => {
            let state = chrome.part_popup;
            let scanning = chrome.normalize_ui_state.modal_active();
            let before = popup.child_open(PlaybackChildKind::Part);
            let mut open = before && interactive;
            let response = ui.interact(
                rect,
                music_control_id(bar_scope, fs_idx, item, place),
                button_sense,
            );
            draw_overlay_button_bg(
                &painter,
                rect,
                response.hovered() && !scanning,
                state.enabled && !scanning,
            );
            painter.text(
                egui::pos2(rect.center().x, text_center_y),
                egui::Align2::CENTER_CENTER,
                "Part",
                crate::ui_fonts::hud_text_font(11.0),
                part_button_color(state, scanning),
            );
            if interactive && !scanning && response.clicked() {
                open = !open;
                if open {
                    part_action = state.open_action();
                }
            }
            let id = music_control_id(bar_scope, fs_idx, item, place).with("popup");
            if open {
                part_action = draw_part_popup(
                    ui.ctx(),
                    id,
                    rect.center().x,
                    hud_rect.left(),
                    hud_rect.width(),
                    hud_rect.top(),
                    popup_top,
                    state,
                    false,
                    true,
                    &mut runtime.last_drawn_child_popup_rect,
                )
                .or(part_action);
                if let Some(rect) = runtime.last_drawn_child_popup_rect {
                    crate::cvd_sim::add_indicator_obstacle(ui.ctx(), rect);
                }
            } else {
                let _ = response.hover_tip_dark(
                    state.button_tooltip(
                        keymap
                            .ui_chord_label(crate::keymap::KeyAction::VideoPartVolumeToggle)
                            .as_deref(),
                    ),
                );
                if before {
                    finish_part_popup_controls(ui.ctx(), id);
                }
            }
            if interactive {
                popup.write_child(PlaybackChildKind::Part, before, open, place);
            }
        }
        MusicHudItem::Norm => {
            let norm_rect = rect;
            use crate::video::normalize_types::NormalizeUiState;
            let norm_ui_state = chrome.normalize_ui_state;
            // Norm ボタン幅は動画 native HUD の norm_w (= btn_size) に揃える (Inc 7 ③)。
            let is_scanning = matches!(norm_ui_state, NormalizeUiState::Scanning);
            let norm_active = matches!(
                norm_ui_state,
                NormalizeUiState::OnApplied { .. } | NormalizeUiState::ProvisionalApplied { .. }
            );
            let norm_unmeasured = matches!(norm_ui_state, NormalizeUiState::OnUnmeasured);
            let before = popup.child_open(PlaybackChildKind::Norm);
            let mut open = before && interactive;
            let norm_resp = ui.interact(
                norm_rect,
                music_control_id(bar_scope, fs_idx, item, place),
                button_sense,
            );
            draw_overlay_button_bg(
                &painter,
                norm_rect,
                norm_resp.hovered() && !is_scanning,
                norm_active,
            );
            let norm_color = if is_scanning {
                egui::Color32::from_gray(120)
            } else if norm_active {
                egui::Color32::from_rgb(255, 198, 62)
            } else if norm_unmeasured {
                // 半透明 blink (時間ベースで alpha 変動、動画と同じ)。
                let t = ui.ctx().input(|i| i.time);
                let blink = (((t * 2.0).sin() + 1.0) * 0.5) as f32;
                let alpha = (180.0 + blink * 75.0) as u8;
                egui::Color32::from_rgba_unmultiplied(255, 150, 60, alpha)
            } else {
                egui::Color32::from_gray(180)
            };
            painter.text(
                egui::pos2(norm_rect.center().x, text_center_y),
                egui::Align2::CENTER_CENTER,
                "Norm",
                crate::ui_fonts::hud_text_font(11.0),
                norm_color,
            );
            if interactive && !is_scanning && norm_resp.clicked() {
                open = !open;
                if open && !chrome.norm_popup.enabled {
                    norm_action = Some(crate::video::normalize_types::NormPopupAction::Enable);
                }
            }
            if !open {
                let shortcut =
                    keymap.ui_chord_label(crate::keymap::KeyAction::VideoNormalizeToggle);
                let _ = norm_resp.hover_tip_dark(
                    chrome
                        .norm_popup
                        .button_tooltip(norm_ui_state, shortcut.as_deref()),
                );
            } else {
                let id = music_control_id(bar_scope, fs_idx, item, place).with("popup");
                norm_action = draw_norm_popup(
                    ui.ctx(),
                    id,
                    norm_rect.center().x,
                    hud_rect.left(),
                    hud_rect.width(),
                    hud_rect.top(),
                    popup_top,
                    chrome.norm_popup,
                    false,
                    &mut runtime.last_drawn_child_popup_rect,
                )
                .or(norm_action);
                if let Some(rect) = runtime.last_drawn_child_popup_rect {
                    crate::cvd_sim::add_indicator_obstacle(ui.ctx(), rect);
                }
            }
            if interactive {
                popup.write_child(PlaybackChildKind::Norm, before, open, place);
            }
            if norm_unmeasured {
                ui.ctx().request_repaint(); // blink アニメーション
            }
        }
        MusicHudItem::Speed => {
            let spd_r = rect;
            let mut dummy_speed_popup = false;
            let before = popup.child_open(PlaybackChildKind::Speed);
            let mut popup_bool = before;
            let speed_popup_open = if interactive {
                &mut popup_bool
            } else {
                &mut dummy_speed_popup
            };
            let mut speed_popup_rect = None;
            let speed_id = music_control_id(bar_scope, fs_idx, item, place);
            let speed_popup_id =
                music_placed_id(bar_scope.with(("music_hud_speed_popup", fs_idx)), place);
            let clicked_speed = ui
                .add_enabled_ui(interactive, |ui| {
                    draw_overlay_speed_control(
                        ui.ctx(),
                        ui,
                        &painter,
                        spd_r,
                        text_center_y,
                        speed,
                        None,
                        speed_id,
                        speed_popup_id,
                        hud_rect.left(),
                        hud_rect.width(),
                        hud_rect.top(),
                        popup_top,
                        Some(label_with_shortcut(
                            "再生速度 (ホイールで変更、ダブルクリックで x1)",
                            {
                                let up =
                                    keymap.ui_chord_label(crate::keymap::KeyAction::VideoSpeedUp);
                                let down =
                                    keymap.ui_chord_label(crate::keymap::KeyAction::VideoSpeedDown);
                                let text = [up, down]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" / ");
                                (!text.is_empty()).then_some(text)
                            }
                            .as_deref(),
                        )),
                        speed_popup_open,
                        &mut speed_popup_rect,
                    )
                })
                .inner;
            set_speed = clicked_speed;
            if interactive {
                // In a low window any open child can cover this button. The
                // open child is drawn last, so another one is still last frame's.
                let child_rect = speed_popup_rect
                    .or_else(|| popup.child_kind().and(runtime.last_drawn_child_popup_rect));
                let over_child = child_rect.is_some_and(|r| {
                    ui.ctx()
                        .input(|i| i.pointer.hover_pos().is_some_and(|p| r.contains(p)))
                });
                if over_child {
                    clear_music_speed_remainder(remainder);
                } else {
                    let wheel_base = match clicked_speed {
                        Some(crate::video::clock::PlaybackSpeedChange::Set(value)) => value,
                        _ => speed,
                    };
                    let wheel_speed = music_speed_wheel(ui, rect, wheel_base, remainder)
                        .map(crate::video::clock::PlaybackSpeedChange::Set);
                    if wheel_speed.is_some() {
                        ui.ctx().request_repaint();
                    }
                    set_speed = wheel_speed.or(set_speed);
                }
            }
            if let Some(rect) = speed_popup_rect {
                crate::cvd_sim::add_indicator_obstacle(ui.ctx(), rect);
                runtime.last_drawn_child_popup_rect = Some(rect);
            }
            if interactive {
                popup.write_child(PlaybackChildKind::Speed, before, *speed_popup_open, place);
            }
        }
        MusicHudItem::Time => {
            let time_rect = rect;
            painter.text(
                egui::pos2(time_rect.left(), text_center_y),
                egui::Align2::LEFT_CENTER,
                if place == MusicControlPlace::Panel {
                    layout.full_time.clone()
                } else {
                    layout.time_text.clone()
                },
                crate::ui_fonts::hud_text_font(14.0),
                egui::Color32::from_rgb(238, 238, 238),
            );
        }
        MusicHudItem::Limiter => {
            let lim_rect = rect;
            if limiter_visible {
                let dot_c = lim_rect.center();
                let lim_resp = ui.interact(
                    lim_rect,
                    music_control_id(bar_scope, fs_idx, item, place),
                    egui::Sense::hover(),
                );
                painter.circle_filled(
                    dot_c,
                    if lim_resp.hovered() { 4.5 } else { 4.0 },
                    egui::Color32::from_rgb(255, 72, 72),
                );
                lim_resp.hover_tip_dark("出力リミッターが作動しました");
                ui.ctx().request_repaint(); // 点灯期限まで消灯を反映するため repaint
            }
        }
        _ => unreachable!("bar-only music control"),
    }
    if interactive && vol_persist {
        *last_volume_target = None;
    }
    MusicHudRowActions {
        seek_to,
        marker_jump,
        seek_start,
        toggle_play,
        cycle_loop,
        advance_ab_repeat,
        cycle_continuous,
        toggle_mute,
        set_vol,
        vol_persist,
        set_speed,
        selected_audio_track,
        nav_file,
        norm_action,
        part_action,
        toggle_effects,
    }
}

#[cfg(windows)]
fn music_normalize_panel_rect(rect: egui::Rect, content_rect: egui::Rect) -> egui::Rect {
    let width = 420.0_f32.min((content_rect.width() - 40.0).max(120.0));
    egui::Rect::from_center_size(
        egui::pos2(content_rect.center().x, rect.center().y),
        egui::vec2(width, 110.0),
    )
}

#[cfg(windows)]
fn draw_music_normalize_progress(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    rect: egui::Rect,
    content_rect: egui::Rect,
    fs_idx: usize,
    navigation_rects: [egui::Rect; 2],
    progress: &crate::video::normalize_types::NormalizeProgressSnapshot,
) -> bool {
    let painter = ui.painter_at(rect);
    // 描画と同じHUD↑↓矩形だけ除外し、他のHUD / timeline / パネル入力を吸収する。
    for (index, shield) in crate::ui_helpers::modal_shield_rects(rect, &navigation_rects)
        .into_iter()
        .enumerate()
    {
        ui.interact(
            shield,
            ui.scope_id()
                .with(("music_normalize_backdrop", fs_idx, index)),
            egui::Sense::click_and_drag(),
        );
    }
    painter.rect_filled(
        rect,
        0.0,
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120),
    );

    // 中央パネル
    let panel_rect = music_normalize_panel_rect(rect, content_rect);
    crate::video::native_presenter::overlay_draw::paint_preparation_panel(
        &painter, panel_rect, 236,
    );
    painter.text(
        egui::pos2(panel_rect.center().x, panel_rect.min.y + 22.0),
        egui::Align2::CENTER_CENTER,
        progress.title(),
        egui::FontId::proportional(16.0),
        egui::Color32::from_rgb(238, 238, 238),
    );
    // プログレスバー / スピナー
    let bar_pad_x = 24.0;
    let bar_y = panel_rect.center().y + 6.0;
    let bar_rect = egui::Rect::from_min_max(
        egui::pos2(panel_rect.min.x + bar_pad_x, bar_y - 4.0),
        egui::pos2(panel_rect.max.x - bar_pad_x, bar_y + 4.0),
    );
    painter.rect_filled(bar_rect, 2.0, egui::Color32::from_gray(60));
    if progress.indeterminate || progress.duration_ms == 0 {
        let t = ctx.input(|i| i.time as f32);
        let frac = (t * 0.7).fract().clamp(0.0, 1.0);
        let lo = (frac - 0.18).clamp(0.0, 1.0);
        let hi = (frac + 0.18).clamp(0.0, 1.0);
        let chunk = egui::Rect::from_min_max(
            egui::pos2(bar_rect.min.x + bar_rect.width() * lo, bar_rect.min.y),
            egui::pos2(bar_rect.min.x + bar_rect.width() * hi, bar_rect.max.y),
        );
        painter.rect_filled(chunk, 2.0, egui::Color32::from_rgb(255, 198, 62));
    } else {
        let frac = (progress.pts_processed_ms as f32 / progress.duration_ms as f32).clamp(0.0, 1.0);
        let filled = egui::Rect::from_min_max(
            bar_rect.min,
            egui::pos2(bar_rect.min.x + bar_rect.width() * frac, bar_rect.max.y),
        );
        painter.rect_filled(filled, 2.0, egui::Color32::from_rgb(255, 198, 62));
        painter.text(
            egui::pos2(panel_rect.center().x, bar_y + 18.0),
            egui::Align2::CENTER_CENTER,
            progress.progress_text(),
            egui::FontId::proportional(12.0),
            egui::Color32::from_gray(200),
        );
    }
    // スキャン中はプログレス更新のため毎フレーム repaint。
    ctx.request_repaint();
    // キャンセル × (右上)
    let cancel_size = 24.0;
    let cancel_rect = egui::Rect::from_min_size(
        egui::pos2(panel_rect.max.x - cancel_size - 8.0, panel_rect.min.y + 8.0),
        egui::vec2(cancel_size, cancel_size),
    );
    let cancel_resp = ui
        .interact(
            cancel_rect,
            ui.scope_id().with(("music_normalize_cancel", fs_idx)),
            egui::Sense::click(),
        )
        .hover_tip_dark("キャンセル [ESC]");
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
    // ESC は消費して背後の FS 閉じ経路へ流さない (音声キー入力側でもモーダル中は
    // early-return するが、二重防御で consume する)。
    let esc = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    cancel_resp.clicked() || esc
}

#[cfg(windows)]
pub(crate) fn music_hud_snapshot_chrome() -> MusicChromeViewState {
    MusicChromeViewState {
        video_time_show_millis: false,
        title: "Music".into(),
        position_secs: 5.0,
        duration_secs: 216.0,
        playing: false,
        video_audio_mode: false,
        playback_speed: 1.0,
        volume: 1.0,
        muted: false,
        loop_mode: crate::settings::VideoLoopMode::Off,
        ab_repeat: crate::video::AbRepeatState::Off,
        continuous_mode: crate::video::VideoContinuousMode::Off,
        row_secs: 30.0,
        audio_effects: Default::default(),
        normalize_ui_state: crate::video::normalize_types::NormalizeUiState::Scanning,
        norm_popup: Default::default(),
        part_popup: Default::default(),
        bookmark_secs: vec![],
        bookmarks_loaded: false,
        show_row_stepper: false,
        show_side_panel_mode: false,
        show_back_to_video: false,
        show_vst: false,
        show_window_toggle: false,
        show_close: false,
    }
}

#[cfg(windows)]
pub fn draw_music_playback_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_playback_snapshot(ui, false, crate::video::AbRepeatState::Off, false);
}

#[cfg(windows)]
pub fn draw_music_multitrack_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_playback_snapshot(ui, true, crate::video::AbRepeatState::Off, false);
}

#[cfg(windows)]
pub fn draw_music_ab_repeat_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_playback_snapshot(
        ui,
        false,
        crate::video::AbRepeatState::APending { a: 35.0 },
        false,
    );
}

#[cfg(windows)]
pub fn draw_music_ab_repeat_continuous_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_playback_snapshot(
        ui,
        false,
        crate::video::AbRepeatState::Active { a: 35.0, b: 80.0 },
        true,
    );
}

#[cfg(windows)]
fn draw_music_playback_snapshot(
    ui: &mut egui::Ui,
    multitrack: bool,
    ab_repeat: crate::video::AbRepeatState,
    continuous: bool,
) {
    draw_music_playback_snapshot_with_popup(
        ui,
        multitrack,
        ab_repeat,
        continuous,
        PlaybackPopup::Closed,
    );
}

#[cfg(windows)]
pub fn draw_music_overflow_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_playback_snapshot_with_popup(
        ui,
        true,
        crate::video::AbRepeatState::Off,
        false,
        PlaybackPopup::Overflow,
    );
}

#[cfg(windows)]
pub fn draw_music_bar_speed_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_playback_snapshot_with_popup(
        ui,
        true,
        crate::video::AbRepeatState::Off,
        false,
        PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Bar),
    );
}

#[cfg(windows)]
pub fn draw_music_overflow_speed_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_playback_snapshot_with_popup(
        ui,
        true,
        crate::video::AbRepeatState::Off,
        false,
        PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Panel),
    );
}

#[cfg(windows)]
#[doc(hidden)]
pub fn draw_music_norm_popup_snapshot_fixture(ui: &mut egui::Ui, overflow: bool) {
    draw_music_playback_snapshot_with_popup(
        ui,
        true,
        crate::video::AbRepeatState::Off,
        false,
        PlaybackPopup::child(
            PlaybackChildKind::Norm,
            if overflow {
                MusicControlPlace::Panel
            } else {
                MusicControlPlace::Bar
            },
        ),
    );
}

#[cfg(windows)]
#[doc(hidden)]
pub fn draw_music_part_popup_snapshot_fixture(ui: &mut egui::Ui, overflow: bool) {
    draw_music_playback_snapshot_with_popup(
        ui,
        true,
        crate::video::AbRepeatState::Off,
        false,
        PlaybackPopup::child(
            PlaybackChildKind::Part,
            if overflow {
                MusicControlPlace::Panel
            } else {
                MusicControlPlace::Bar
            },
        ),
    );
}

#[cfg(windows)]
fn draw_music_playback_snapshot_with_popup(
    ui: &mut egui::Ui,
    multitrack: bool,
    ab_repeat: crate::video::AbRepeatState,
    continuous: bool,
    mut initial_popup: PlaybackPopup,
) {
    let rect = ui.max_rect();
    ui.set_min_size(rect.size());
    let hud = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.bottom() - MUSIC_HUD_HEIGHT),
        rect.max,
    );
    ui.painter()
        .rect_filled(rect, 0.0, crate::ui_music_timeline::MUSIC_VIEW_BG);
    ui.painter()
        .rect_filled(hud, 0.0, egui::Color32::from_black_alpha(150));
    let mut chrome = music_hud_snapshot_chrome();
    chrome.ab_repeat = ab_repeat;
    if continuous {
        chrome.continuous_mode = crate::video::VideoContinuousMode::Continuous;
    }
    chrome.position_secs = 15.0;
    chrome.duration_secs = 156.0;
    chrome.playing = true;
    chrome.normalize_ui_state =
        crate::video::normalize_types::NormalizeUiState::OnApplied { gain_db: 0.0 };
    if initial_popup.child_open(PlaybackChildKind::Norm) {
        chrome.norm_popup = crate::video::normalize_types::NormPopupState {
            enabled: true,
            level: 70,
            track: crate::video::normalize_types::NormTrackState::Range(15.6),
        };
    }
    if initial_popup.child_open(PlaybackChildKind::Part) {
        chrome.part_popup = crate::video::normalize_types::PartPopupState {
            enabled: true,
            availability: crate::stem_addon::PartAvailability::Available,
            mode: crate::stem::StemMode::Four,
            offered_modes: crate::app::stem_preparation::offered_stem_modes(),
            other_availability: crate::stem_addon::PartAvailability::Available,
            levels: [100, 60, 100, 35],
            track: crate::video::normalize_types::PartTrackState::Ready,
            states: [
                crate::video::stem_source::StemPartState::Mute,
                crate::video::stem_source::StemPartState::Normal,
                crate::video::stem_source::StemPartState::Normal,
                crate::video::stem_source::StemPartState::Normal,
            ],
            ..Default::default()
        };
    }
    let bar = egui::Rect::from_min_max(
        egui::pos2(hud.left() + 10.0, hud.top() + 7.0),
        egui::pos2(hud.right() - 10.0, hud.top() + 15.0),
    );
    crate::video::native_presenter::overlay_draw::draw_ab_repeat_range(
        ui.painter(),
        bar,
        chrome.duration_secs,
        chrome.ab_repeat,
        chrome.continuous_mode.is_enabled(),
    );
    let rows = if multitrack {
        music_hud_multitrack_fixture_rows().to_vec()
    } else {
        vec![]
    };
    let layout = music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &rows));
    let mut runtime = MusicHudRuntime::default();
    for item in MUSIC_FALLING {
        runtime.places[item as usize] = if layout.rects[item as usize].is_some() {
            Some(MusicControlPlace::Bar)
        } else if initial_popup.overflow_open() {
            Some(MusicControlPlace::Panel)
        } else {
            None
        };
    }
    let _ = draw_music_playback_row_with_popup(
        ui,
        hud,
        0,
        &chrome,
        &layout,
        &rows,
        ui.scope_id().with("track"),
        false,
        MusicHudPresentation::Interactive,
        &crate::keymap::Keymap::empty(),
        &mut None,
        &mut initial_popup,
        &mut runtime,
        &mut WheelRemainder::None,
        None,
    );
}

#[cfg(windows)]
fn music_hud_multitrack_fixture_rows() -> [crate::video::audio_track_ui::AudioTrackRow; 3] {
    [0, 1, 2].map(|index| crate::video::audio_track_ui::AudioTrackRow {
        label: format!("Track {}", index + 1),
        stream_index: index,
        ordinal: index + 1,
        is_current: index == 0,
        state: crate::video::AudioTrackSelectionDisplayState::Applied,
    })
}

#[cfg(windows)]
pub fn draw_music_normalize_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_preparation_snapshot(ui, false);
}

#[cfg(windows)]
#[doc(hidden)]
pub fn draw_music_part_progress_snapshot_fixture(ui: &mut egui::Ui) {
    draw_music_preparation_snapshot(ui, true);
}

#[cfg(windows)]
fn draw_music_preparation_snapshot(ui: &mut egui::Ui, stem: bool) {
    let rect = ui.max_rect();
    ui.set_min_size(rect.size());
    let hud = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.bottom() - MUSIC_HUD_HEIGHT),
        rect.max,
    );
    ui.painter()
        .rect_filled(rect, 0.0, crate::ui_music_timeline::MUSIC_VIEW_BG);
    ui.painter()
        .rect_filled(hud, 0.0, egui::Color32::from_black_alpha(150));
    let chrome = music_hud_snapshot_chrome();
    let layout = music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
    let nav = draw_music_scan_row(
        ui,
        hud,
        0,
        &chrome,
        &layout,
        &[],
        ui.scope_id().with("track"),
        false,
    );
    let ctx = ui.ctx().clone();
    let _ = draw_music_normalize_progress(
        ui,
        &ctx,
        rect,
        rect,
        0,
        nav,
        &crate::video::normalize_types::NormalizeProgressSnapshot {
            pts_processed_ms: 30_000,
            duration_ms: 120_000,
            indeterminate: false,
            stem,
            elapsed_secs: if stem { 12 } else { 0 },
        },
    );
    let _ = draw_music_file_navigation(ui, nav, 0, egui::Sense::click(), [None; 2], true);
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn bulk_1413_music_overlay_command_duplicate_and_export_round_trip() {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("bulk-1413.flac");
        app.items = vec![GridItem::Audio(path.clone())];
        app.fullscreen_idx = Some(0);
        let ctx = egui::Context::default();
        for case in crate::video_bookmarks::bulk_1413_cases::cases() {
            let entries = case.prepare(app.video_bookmark_db.as_ref().unwrap(), &path);
            let empty = entries.is_empty();
            app.feedback_toasts_for_test.clear();
            app.handle_music_bookmark_command(
                &ctx,
                0,
                NativeOverlayCommand::BulkAddBookmarks { entries },
            );
            case.assert_bookmarks(app.video_bookmark_db.as_ref().unwrap(), &path);
            let expected = if empty {
                "登録できる行がありません".to_string()
            } else {
                format!(
                    "一括登録: {} 件追加 / 重複 {} / エラー 0",
                    case.added_count(),
                    case.skipped
                )
            };
            assert_eq!(
                app.feedback_toasts_for_test
                    .last()
                    .map(|toast| toast.0.as_str()),
                Some(expected.as_str()),
                "{}",
                case.name
            );
        }
    }

    #[test]
    fn near_marker_1359_music_add_and_duplicate_feedback() {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("near.flac");
        app.items = vec![GridItem::Audio(path.clone())];
        app.fullscreen_idx = Some(0);
        app.add_music_bookmark_at(0, 10.0);
        app.add_music_bookmark_at(0, 10.3);
        assert_eq!(app.video_bookmark_db.as_ref().unwrap().list(&path).len(), 2);
        app.fs_feedback_toast = None;
        app.add_music_bookmark_at(0, 10.3);
        assert_eq!(app.video_bookmark_db.as_ref().unwrap().list(&path).len(), 2);
        assert_eq!(
            app.fs_feedback_toast.as_ref().map(|t| t.0.as_str()),
            Some("同じ位置にブックマークがあります")
        );
    }

    #[cfg(windows)]
    #[test]
    fn near_marker_1359_music_jk_and_hud_walk_every_bookmark() {
        let _input = crate::key_input::lock_test_input();
        for hud_button in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let path = app.tmp.path().join("near.flac");
            app.items = vec![GridItem::Audio(path.clone())];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
            app.visible_indices = vec![0];
            app.fullscreen_idx = Some(0);
            let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
            player.set_position_for_test(9.0);
            app.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            let starts = [10.0, 10.2, 10.4, 10.6];
            for t in starts {
                app.add_music_bookmark_at(0, t);
            }
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 360.0));
            let hud = egui::Rect::from_min_max(egui::pos2(0.0, 260.0), full.max);
            let mut time = 0.0;
            for (forward, expected) in [
                (true, 10.0),
                (true, 10.2),
                (true, 10.4),
                (true, 10.6),
                (false, 10.4),
                (false, 10.2),
                (false, 10.0),
            ] {
                let mut center = egui::Pos2::ZERO;
                // Warm layout, press, release. Run the real HUD application path.
                for pass in 0..3 {
                    let mut chrome = music_hud_snapshot_chrome();
                    chrome.position_secs = app.fs_video_player(0).unwrap().user_seek_base_secs();
                    chrome.bookmark_secs = starts.to_vec();
                    chrome.bookmarks_loaded = true;
                    chrome.normalize_ui_state =
                        crate::video::normalize_types::NormalizeUiState::Off;
                    let events = if hud_button && pass > 0 {
                        vec![
                            egui::Event::PointerMoved(center),
                            egui::Event::PointerButton {
                                pos: center,
                                button: egui::PointerButton::Primary,
                                pressed: pass == 1,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ]
                    } else if !hud_button && pass > 0 {
                        vec![egui::Event::Key {
                            key: if forward { egui::Key::K } else { egui::Key::J },
                            physical_key: None,
                            pressed: pass == 1,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        }]
                    } else {
                        vec![]
                    };
                    time += 1.0 / 60.0;
                    let output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(full),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            if hud_button {
                                let layout = music_hud_row_layout(
                                    hud,
                                    measure_music_hud_row(ui, &chrome, &[]),
                                );
                                center = layout.rects[if forward {
                                    MusicHudItem::NextMarker
                                } else {
                                    MusicHudItem::PrevMarker
                                } as usize]
                                    .unwrap()
                                    .center();
                                app.draw_music_bottom_hud(
                                    ui,
                                    hud,
                                    0,
                                    &chrome,
                                    true,
                                    MusicHudPresentation::Interactive,
                                );
                            } else {
                                app.handle_fs_key_input(ui.ctx(), 0, false);
                            }
                        },
                    );
                    crate::egui_output::discard_headless_output(output);
                }
                assert_eq!(
                    app.fs_video_player(0).unwrap().user_seek_base_secs(),
                    expected,
                    "hud={hud_button}"
                );
                assert!(
                    app.fs_feedback_toast
                        .as_ref()
                        .is_some_and(|t| t.0.contains("ブックマーク"))
                );
            }
        }
    }

    #[test]
    fn music_speed_tooltip_bracket_keys_are_readable() {
        assert_eq!(label_with_shortcut("speed", Some("M / N")), "speed [M / N]");
        let map = crate::keymap::Keymap::empty();
        let keys = [
            map.ui_chord_label(crate::keymap::KeyAction::VideoSpeedUp)
                .unwrap(),
            map.ui_chord_label(crate::keymap::KeyAction::VideoSpeedDown)
                .unwrap(),
        ]
        .join(" / ");
        assert_eq!(
            label_with_shortcut(
                "再生速度 (ホイールで変更、ダブルクリックで x1)",
                Some(&keys)
            ),
            "再生速度 (ホイールで変更、ダブルクリックで x1) (キー: ] / [)"
        );
        assert_eq!(label_with_shortcut("speed", None), "speed");
    }

    #[test]
    fn boundary_advance_1023_music_input_during_folder_move_only_drops_in_advance_mode() {
        for advance in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            app.items = (0..2)
                .map(|idx| {
                    crate::grid_item::GridItem::Audio(app.tmp.path().join(format!("{idx}.mp3")))
                })
                .collect();
            app.visible_indices = vec![0, 1];
            app.fullscreen_idx = Some(0);
            app.settings.fullscreen_manual_nav_advance_folder = advance;
            app.fs_nav_locked_gen = Some(app.items_generation);
            let ctx = egui::Context::default();
            if advance {
                app.music_navigate_file(&ctx, 0, 1);
                assert!(app.media_navigation_pending.is_none());
                assert!(app.media_navigation_resolver.is_none());
                assert!(app.fs_boundary_hint.is_none());
            } else {
                let (candidates, count, source) =
                    app.capture_manual_media_request_for_test(|app| {
                        app.music_navigate_file(&ctx, 0, 1);
                    });
                assert_eq!(candidates, vec![1]);
                assert_eq!(count, 1);
                assert_eq!(source, "music_window_manual");
            }
            assert!(app.fs_nav_is_locked());
        }
    }

    #[test]
    fn section1069_music_previous_during_folder_move_is_dropped() {
        let mut app = crate::app::setup_app_for_test();
        app.items = (0..2)
            .map(|idx| crate::grid_item::GridItem::Audio(app.tmp.path().join(format!("{idx}.mp3"))))
            .collect();
        app.visible_indices = vec![0, 1];
        app.fullscreen_idx = Some(0);
        app.settings.fullscreen_manual_nav_advance_folder = true;
        app.settings.fullscreen_manual_nav_advance_backward = true;
        app.fs_nav_locked_gen = Some(app.items_generation);
        app.music_navigate_file(&egui::Context::default(), 0, -1);
        assert!(app.media_navigation_pending.is_none());
        assert!(app.media_navigation_resolver.is_none());
        assert!(app.fs_boundary_hint.is_none());
        assert!(app.fs_nav_is_locked());
    }

    #[test]
    fn manual_nav_wrap_music_hud_sends_finite_rotated_candidates_with_the_setting() {
        for wrap in [false, true] {
            for forward in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                app.items = (0..4)
                    .map(|idx| {
                        let path = app.tmp.path().join(format!("media-{idx}.mp3"));
                        if idx == 2 {
                            crate::grid_item::GridItem::Image(path)
                        } else {
                            crate::grid_item::GridItem::Audio(path)
                        }
                    })
                    .collect();
                app.visible_indices = vec![0, 1, 2, 3];
                app.settings.fullscreen_manual_nav_wrap = wrap;
                let current = if forward { 3 } else { 0 };
                app.fullscreen_idx = Some(current);
                let ctx = egui::Context::default();
                let (candidates, count, source) =
                    app.capture_manual_media_request_for_test(|app| {
                        app.music_navigate_file(&ctx, current, if forward { 1 } else { -1 });
                    });
                let expected = if !wrap {
                    vec![]
                } else if forward {
                    vec![0, 1, 2]
                } else {
                    vec![3, 2, 1]
                };
                assert_eq!(candidates, expected);
                assert_eq!(count, 1);
                assert_eq!(source, "music_window_manual");
                assert!(!candidates.contains(&current));
                assert_eq!(
                    app.fullscreen_idx,
                    Some(current),
                    "the request waits for resolver completion"
                );
            }
        }
    }

    #[test]
    fn section1373_music_bookmark_handlers_share_video_write_admission() {
        use crate::app::book_append_producer_tests::{
            FOLLOWUP_PHASES, assert_followup_terminal, followup_fixture,
        };
        for video_audio in [false, true] {
            for action in ["add", "delete", "title", "bulk", "clear"] {
                for phase in FOLLOWUP_PHASES {
                    let (mut app, append, worker) = followup_fixture(phase);
                    let path = app.tmp.path().join(if video_audio {
                        "video.mp4"
                    } else {
                        "audio.wav"
                    });
                    let id = app
                        .video_bookmark_db
                        .as_ref()
                        .unwrap()
                        .add(&path, 1.0, Some("before"), &[])
                        .unwrap();
                    app.items = vec![if video_audio {
                        crate::grid_item::GridItem::Video(path.clone())
                    } else {
                        crate::grid_item::GridItem::Audio(path.clone())
                    }];
                    app.fullscreen_idx = Some(0);
                    if video_audio {
                        app.video_audio_mode = Some(0);
                    }
                    match action {
                        "add" => app.add_music_bookmark_at(0, 8.0),
                        "delete" => app.delete_music_bookmark(0, id),
                        "title" => app.rename_music_bookmark(0, id, "after"),
                        "bulk" => app.bulk_add_music_bookmarks(
                            0,
                            crate::video_bookmarks_parser::parse_chapter_text("0:08 after").0,
                        ),
                        "clear" => app.clear_all_music_bookmarks(0),
                        _ => unreachable!(),
                    }
                    let bookmarks = app.video_bookmark_db.as_ref().unwrap().list(&path);
                    if phase == "undo" {
                        assert_eq!(bookmarks.len(), 1);
                        assert_eq!(bookmarks[0].title.as_deref(), Some("before"));
                        assert!(app.music_bookmarks_loaded_for.is_none());
                    } else {
                        match action {
                            "add" | "bulk" => assert_eq!(bookmarks.len(), 2),
                            "delete" | "clear" => assert!(bookmarks.is_empty()),
                            "title" => assert_eq!(bookmarks[0].title.as_deref(), Some("after")),
                            _ => unreachable!(),
                        }
                    }
                    assert_followup_terminal(&mut app, &append, worker, phase);
                }
            }
        }
    }

    #[test]
    fn section1373_music_empty_bulk_and_stale_target_preserve_append_receipt() {
        use crate::app::book_append_producer_tests::followup_fixture;
        let (mut app, append, _worker) = followup_fixture("ready");
        let path = app.tmp.path().join("audio.wav");
        app.items = vec![crate::grid_item::GridItem::Audio(path)];
        app.bulk_add_music_bookmarks(0, vec![]);
        app.add_music_bookmark_at(99, 8.0);
        app.delete_music_bookmark(99, 1);
        app.rename_music_bookmark(99, 1, "after");
        app.clear_all_music_bookmarks(99);
        assert_eq!(app.book_append_undo_revision, append.accepted_revision);
        assert!(app.book_append_operation_matches_receipt(append.operation()));
    }

    use super::*;

    #[test]
    #[cfg(windows)]
    fn music_tracks_hud_selector_is_never_dropped() {
        let metrics =
            MusicHudRowMetrics::new("0:05 / 0:30".into(), 132.0, "0:05".into(), 32.0, true);
        for width in 1..=2000 {
            let hud = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width as f32, MUSIC_HUD_HEIGHT),
            );
            let layout = music_hud_row_layout(hud, metrics.clone());
            assert!(
                layout.rects[MusicHudItem::Track as usize].is_some(),
                "track selection dropped at {width}pt"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn music_tracks_hud_real_mouse_and_touch_select_third_at_narrow_widths() {
        for width in [300.0, 360.0, 543.0, 820.0] {
            for touch_input in [false, true] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let rows = music_hud_multitrack_fixture_rows();
                let mut chrome = music_hud_snapshot_chrome();
                chrome.normalize_ui_state = crate::video::normalize_types::NormalizeUiState::Off;
                let mut last_volume = None;
                let mut speed_open = false;
                let selector_id = egui::Id::unique("tracks_hud_selector");
                let mut clock = 0.0;
                let mut frame = |events| {
                    clock += 1.0 / 60.0;
                    let mut result = None;
                    let _ = ctx
                        .run_pass(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(width, 360.0),
                                )),
                                events,
                                time: Some(clock),
                                ..Default::default()
                            },
                            |ctx| {
                                ctx.root_ui(|root_ui| {
                                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                        root_ui,
                                        |ui| {
                                            let hud = egui::Rect::from_min_max(
                                                egui::pos2(0.0, 360.0 - MUSIC_HUD_HEIGHT),
                                                egui::pos2(width, 360.0),
                                            );
                                            let layout = music_hud_row_layout(
                                                hud,
                                                measure_music_hud_row(ui, &chrome, &rows),
                                            );
                                            let actions = draw_music_playback_row(
                                                ui,
                                                hud,
                                                0,
                                                &chrome,
                                                &layout,
                                                &rows,
                                                selector_id,
                                                false,
                                                MusicHudPresentation::Interactive,
                                                &crate::keymap::Keymap::empty(),
                                                &mut last_volume,
                                                &mut speed_open,
                                            );
                                            result = Some((
                                                layout.rects[MusicHudItem::Track as usize].unwrap(),
                                                actions.selected_audio_track,
                                            ));
                                        },
                                    )
                                });
                            },
                        )
                        .drop_without_applying_deltas();
                    result.unwrap()
                };
                for _ in 0..4 {
                    frame(vec![]);
                }
                let pos = frame(vec![]).0.center();
                let events = |pos, down| {
                    let mut events = vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: down,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ];
                    if touch_input {
                        events.push(egui::Event::Touch {
                            device_id: egui::TouchDeviceId(1),
                            id: egui::TouchId(1),
                            phase: if down {
                                egui::TouchPhase::Start
                            } else {
                                egui::TouchPhase::End
                            },
                            pos,
                            force: None,
                        });
                    }
                    events
                };
                frame(events(pos, true));
                frame(events(pos, false));
                for _ in 0..4 {
                    frame(vec![]);
                }
                let pos = ctx
                    .read_response(selector_id.with("popup").with(2usize))
                    .unwrap()
                    .rect
                    .center();
                frame(events(pos, true));
                assert_eq!(
                    frame(events(pos, false)).1,
                    Some(2),
                    "{width}pt touch={touch_input}"
                );
                assert_eq!(frame(vec![]).1, None);
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_layout_real_normal_and_scan_geometry_matches_every_width() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let rows = [0, 1].map(|index| crate::video::audio_track_ui::AudioTrackRow {
            label: format!("Track {}", index + 1),
            stream_index: index,
            ordinal: index + 1,
            is_current: index == 0,
            state: crate::video::AudioTrackSelectionDisplayState::Applied,
        });
        for long in [false, true] {
            let mut chrome = music_hud_snapshot_chrome();
            if long {
                chrome.position_secs = 445556.0;
                chrome.duration_secs = 845556.0;
            }
            for tracks in [&[][..], &rows[..]] {
                for width in 300..=2000 {
                    let mut frames = Vec::new();
                    for scan in [false, true] {
                        let mut navigation = None;
                        let mut slots = None;
                        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(width as f32, 140.0),
                                )),
                                time: Some(0.0),
                                events: vec![egui::Event::PointerGone],
                                ..Default::default()
                            },
                            |ctx| {
                                ctx.root_ui(|root_ui| {
                                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                        root_ui,
                                        |ui| {
                                            let hud = egui::Rect::from_min_max(
                                                egui::pos2(0.0, 140.0 - MUSIC_HUD_HEIGHT),
                                                ui.max_rect().max,
                                            );
                                            let id = ui.scope_id().with("track");
                                            let layout = music_hud_row_layout(
                                                hud,
                                                measure_music_hud_row(ui, &chrome, tracks),
                                            );
                                            let nav = if scan {
                                                let nav = draw_music_scan_row(
                                                    ui, hud, 0, &chrome, &layout, tracks, id, true,
                                                );
                                                let _ = draw_music_file_navigation(
                                                    ui,
                                                    nav,
                                                    0,
                                                    egui::Sense::click(),
                                                    [None; 2],
                                                    true,
                                                );
                                                nav
                                            } else {
                                                let _ = draw_music_playback_row(
                                                    ui,
                                                    hud,
                                                    0,
                                                    &chrome,
                                                    &layout,
                                                    tracks,
                                                    id,
                                                    true,
                                                    MusicHudPresentation::Interactive,
                                                    &crate::keymap::Keymap::empty(),
                                                    &mut None,
                                                    &mut false,
                                                );
                                                layout.navigation()
                                            };
                                            for (index, name) in
                                                ["music_hud_prevfile", "music_hud_nextfile"]
                                                    .into_iter()
                                                    .enumerate()
                                            {
                                                assert_eq!(
                                                    ctx.read_response(
                                                        ui.scope_id().with((name, 0usize))
                                                    )
                                                    .unwrap()
                                                    .rect,
                                                    nav[index]
                                                );
                                            }
                                            navigation = Some(nav);
                                            slots = Some(layout.rects);
                                        },
                                    )
                                });
                            },
                        ));
                        let nav = navigation.unwrap();
                        // Ignore arrow emphasis; inspect every other primitive actually
                        // emitted by the CPU HUD, including text and slider geometry.
                        let mut bounds: Vec<_> = output
                            .shapes
                            .iter()
                            .filter_map(|shape| {
                                let rect = shape
                                    .shape
                                    .visual_bounding_rect()
                                    .intersect(shape.clip_rect);
                                (rect.is_positive() && !nav.iter().any(|n| n.intersects(rect)))
                                    .then_some([
                                        rect.left().to_bits(),
                                        rect.top().to_bits(),
                                        rect.right().to_bits(),
                                        rect.bottom().to_bits(),
                                    ])
                            })
                            .collect();
                        bounds.sort_unstable();
                        frames.push((slots.unwrap(), nav, bounds));

                        output.drop_without_applying_deltas();
                    }
                    assert_eq!(
                        frames[0],
                        frames[1],
                        "real normal / scan geometry differs at {width}pt (long={long}, tracks={})",
                        tracks.len()
                    );
                }
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn speed_fine_1438_music_labels_keep_nominal_width_and_placement() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(Default::default(), |ui| {
            let mut chrome = music_hud_snapshot_chrome();
            chrome.normalize_ui_state = crate::video::normalize_types::NormalizeUiState::Off;
            let rows = music_hud_multitrack_fixture_rows();
            let baseline = measure_music_hud_row(ui, &chrome, &rows);
            for index in 0..crate::video::clock::PLAYBACK_SPEED_FINE_STEPS {
                chrome.playback_speed = crate::video::clock::playback_speed_fine_value(index);
                let metrics = measure_music_hud_row(ui, &chrome, &rows);
                assert_eq!(
                    metrics.widths[MusicHudItem::Speed as usize],
                    baseline.widths[MusicHudItem::Speed as usize]
                );
                for width in [360.0, 543.0, 885.0, 886.0, 1093.0, 1400.0] {
                    let hud = egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, MUSIC_HUD_HEIGHT),
                    );
                    assert_eq!(
                        music_hud_row_layout(hud, metrics.clone()).rects,
                        music_hud_row_layout(hud, baseline.clone()).rects,
                        "{} at {width}",
                        chrome.playback_speed,
                    );
                }
            }
        });
        crate::egui_output::discard_headless_output(output);
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_layout_all_modes_pack_every_width_with_real_font_metrics() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let rows = [0, 1].map(|index| crate::video::audio_track_ui::AudioTrackRow {
            label: "track".into(),
            stream_index: index,
            ordinal: 123456 + index,
            is_current: index == 0,
            state: crate::video::AudioTrackSelectionDisplayState::Applied,
        });
        let mut samples = Vec::new();
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        for long in [false, true] {
                            let mut chrome = music_hud_snapshot_chrome();
                            if long {
                                chrome.position_secs = 445556.0;
                                chrome.duration_secs = 845556.0;
                                chrome.volume = 8.0;
                                chrome.playback_speed = 0.25;
                            }
                            for tracks in [&[][..], &rows[..]] {
                                samples.push(measure_music_hud_row(ui, &chrome, tracks));
                            }
                        }
                    })
                });
            })
            .drop_without_applying_deltas();
        for metrics in samples {
            for width in 1..=2000 {
                let hud = egui::Rect::from_min_size(
                    egui::pos2(17.0, 23.0),
                    egui::vec2(width as f32, MUSIC_HUD_HEIGHT),
                );
                let layout = music_hud_row_layout(hud, metrics.clone());
                let slots: Vec<_> = layout.rects.iter().flatten().copied().collect();
                for (index, rect) in slots.iter().enumerate() {
                    assert!(rect.is_positive());
                    assert!(
                        rect.left() >= hud.left() - 0.001 && rect.right() <= hud.right() + 0.001,
                        "slot escapes {width}pt"
                    );
                    for other in &slots[index + 1..] {
                        assert!(
                            !rect.intersect(*other).is_positive(),
                            "HUD slots overlap at {width}pt"
                        );
                    }
                }

                for item in [
                    MusicHudItem::Play,
                    MusicHudItem::Prev,
                    MusicHudItem::Next,
                    MusicHudItem::Mute,
                ] {
                    assert!(layout.rects[item as usize].is_some());
                }
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_layout_wide_playback_keeps_released_pixel_positions() {
        use MusicHudItem::*;
        // With both A-B (left cluster) and FX (right cluster) the released row needs
        // about 921.4pt with Part (left end 342 + 8 + right cluster 571.4).
        for width in [936.0, 1200.0, 2000.0] {
            let hud =
                egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, MUSIC_HUD_HEIGHT));
            let layout = music_hud_row_layout(
                hud,
                MusicHudRowMetrics::new("0:15 / 2:36".into(), 80.0, "0:15".into(), 32.0, false),
            );
            // v4.4.0 left group boundaries and right-anchored slots, not the new resolver.
            for (item, left) in [
                Start, Play, Loop, AbRepeat, Continuous, Prev, Next, PrevMarker, NextMarker,
            ]
            .into_iter()
            .zip([10.0, 46.0, 90.0, 126.0, 162.0, 198.0, 234.0, 278.0, 314.0])
            {
                let rect = layout.rects[item as usize].unwrap();
                assert_eq!(
                    rect,
                    egui::Rect::from_min_size(egui::pos2(left, 28.0), egui::vec2(28.0, 28.0))
                );
            }
            for (item, left, right) in [
                (Time, 571.4, 439.4),
                (Speed, 431.4, 388.0),
                (Mute, 380.0, 352.0),
                (Norm, 344.0, 316.0),
                (Part, 308.0, 280.0),
                (Fx, 272.0, 244.0),
                (Volume, 236.0, 92.0),
                (Db, 84.0, 24.0),
                (Limiter, 24.0, 10.0),
            ] {
                let rect = layout.rects[item as usize].unwrap();
                assert!((rect.left() - (width - left)).abs() < 0.001);
                assert!((rect.right() - (width - right)).abs() < 0.001);
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_fx_click_returns_toggle_intent() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut chrome = music_hud_snapshot_chrome();
        chrome.normalize_ui_state = crate::video::normalize_types::NormalizeUiState::Off;
        let mut last_volume = None;
        let mut speed_open = false;
        let mut clicked = false;
        let mut center = egui::Pos2::ZERO;
        for step in 0..6 {
            let events = if step == 4 || step == 5 {
                vec![
                    egui::Event::PointerMoved(center),
                    egui::Event::PointerButton {
                        pos: center,
                        button: egui::PointerButton::Primary,
                        pressed: step == 4,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]
            } else {
                vec![]
            };
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 360.0),
                    )),
                    time: Some(step as f64 / 60.0),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default().show(root, |ui| {
                        let hud = egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1400.0, MUSIC_HUD_HEIGHT),
                        );
                        let layout =
                            music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
                        center = layout.rects[MusicHudItem::Fx as usize].unwrap().center();
                        let actions = draw_music_playback_row(
                            ui,
                            hud,
                            0,
                            &chrome,
                            &layout,
                            &[],
                            egui::Id::unique("fx_test_tracks"),
                            false,
                            MusicHudPresentation::Interactive,
                            &crate::keymap::Keymap::empty(),
                            &mut last_volume,
                            &mut speed_open,
                        );
                        clicked |= actions.toggle_effects;
                    });
                },
            );
            crate::egui_output::discard_headless_output(output);
        }
        assert!(clicked);
    }

    #[test]
    #[cfg(windows)]
    fn playback_overflow_music_held_panel_press_cannot_resume_after_relocation() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut volume = None;
        let mut popup = PlaybackPopup::Overflow;
        let mut runtime = MusicHudRuntime::default();
        let mut remainder = WheelRemainder::None;
        let run = |width: f32,
                   events: Vec<egui::Event>,
                   volume: &mut Option<f64>,
                   popup: &mut PlaybackPopup,
                   runtime: &mut MusicHudRuntime,
                   remainder: &mut WheelRemainder| {
            let mut actions = MusicHudRowActions::default();
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 720.0));
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(full),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let hud = egui::Rect::from_min_size(
                        egui::pos2(0.0, 720.0 - MUSIC_HUD_HEIGHT),
                        egui::vec2(width, MUSIC_HUD_HEIGHT),
                    );
                    let chrome = music_hud_snapshot_chrome();
                    let layout = music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
                    let panel = music_overflow_layout(&layout, hud, full);
                    actions = draw_music_playback_row_with_popup(
                        ui,
                        hud,
                        0,
                        &chrome,
                        &layout,
                        &[],
                        egui::Id::unique("held_tracks"),
                        false,
                        MusicHudPresentation::Interactive,
                        &crate::keymap::Keymap::empty(),
                        volume,
                        popup,
                        runtime,
                        remainder,
                        panel.as_ref(),
                    );
                },
            );
            crate::egui_output::discard_headless_output(output);
            actions
        };
        for _ in 0..4 {
            run(
                560.0,
                vec![],
                &mut volume,
                &mut popup,
                &mut runtime,
                &mut remainder,
            );
        }
        let scope = runtime.scope.as_ref().unwrap().1;
        let old = music_control_id(scope, 0, MusicHudItem::Volume, MusicControlPlace::Panel);
        let pos = ctx.read_response(old).unwrap().rect.center();
        assert!(pos.is_finite());
        run(
            560.0,
            vec![egui::Event::PointerMoved(pos)],
            &mut volume,
            &mut popup,
            &mut runtime,
            &mut remainder,
        );
        run(
            560.0,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut volume,
            &mut popup,
            &mut runtime,
            &mut remainder,
        );
        assert!(ctx.read_response(old).unwrap().is_pointer_button_down_on());
        assert_ne!(
            ctx.dragged_id(),
            Some(old),
            "press is still below the drag threshold"
        );
        // Keep More and the panel open at both widths. Volume itself moves
        // Panel -> Bar -> Panel while the original press is still held.
        for width in [620.0, 560.0, 620.0] {
            let actions = run(
                width,
                vec![],
                &mut volume,
                &mut popup,
                &mut runtime,
                &mut remainder,
            );
            assert!(actions.set_vol.is_none() && !actions.vol_persist);
            let place = if width == 560.0 {
                MusicControlPlace::Panel
            } else {
                MusicControlPlace::Bar
            };
            let id = music_control_id(scope, 0, MusicHudItem::Volume, place);
            assert_eq!(popup, PlaybackPopup::Overflow);
            let response = ctx
                .read_response(id)
                .expect("relocated volume must be registered, including the old Panel ID");
            if place == MusicControlPlace::Panel {
                assert_eq!(id, old);
            }
            let target = response.rect.center() + egui::vec2(12.0, 0.0);
            let actions = run(
                width,
                vec![egui::Event::PointerMoved(target)],
                &mut volume,
                &mut popup,
                &mut runtime,
                &mut remainder,
            );
            assert!(actions.set_vol.is_none() && !actions.vol_persist);
            assert!(ctx.input(|i| i.pointer.any_down()));
            if place == MusicControlPlace::Bar {
                assert!(ctx.read_response(old).is_none());
            }
        }
        run(
            620.0,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            &mut volume,
            &mut popup,
            &mut runtime,
            &mut remainder,
        );
    }

    #[test]
    #[cfg(windows)]
    fn playback_overflow_music_sibling_viewport_preserves_app_owner() {
        let mut app = crate::app::setup_app_for_test();
        app.fullscreen_idx = Some(0);
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let hud =
            egui::Rect::from_min_size(egui::pos2(0.0, 200.0), egui::vec2(360.0, MUSIC_HUD_HEIGHT));
        let output = ctx.run_ui(Default::default(), |ui| {
            app.draw_music_bottom_hud(
                ui,
                hud,
                0,
                &music_hud_snapshot_chrome(),
                true,
                MusicHudPresentation::Interactive,
            );
        });
        crate::egui_output::discard_headless_output(output);
        app.music_playback_popup =
            PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Panel);
        app.music_speed_wheel_remainder = WheelRemainder::Speed(0.75);
        app.music_hud_last_volume_target = Some(0.5);
        let places = app.music_hud_runtime.places;
        let frame_pass = app.music_hud_runtime.frame.as_ref().map(|f| f.pass);
        let sibling = egui::ViewportId::from_hash_of("passive_music_sibling");
        let mut raw = egui::RawInput {
            viewport_id: sibling,
            ..Default::default()
        };
        raw.viewports.insert(sibling, Default::default());
        let output = ctx.run_ui(raw, |ui| {
            app.draw_music_bottom_hud(
                ui,
                hud,
                0,
                &music_hud_snapshot_chrome(),
                true,
                MusicHudPresentation::Passive,
            );
        });
        crate::egui_output::discard_headless_output(output);
        assert_eq!(
            app.music_playback_popup,
            PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Panel)
        );
        assert_eq!(app.music_speed_wheel_remainder, WheelRemainder::Speed(0.75));
        assert_eq!(app.music_hud_last_volume_target, Some(0.5));
        assert!(app.music_hud_runtime.places == places);
        assert_eq!(
            app.music_hud_runtime.frame.as_ref().map(|f| f.pass),
            frame_pass
        );
        assert_eq!(
            app.music_hud_runtime.scope.as_ref().unwrap().3,
            egui::ViewportId::ROOT
        );
    }

    #[test]
    #[cfg(windows)]
    fn playback_speed_bar_popup_keeps_smoothing_tail_like_normal_scroll_area() {
        let mut offsets = Vec::new();
        for popup_case in [false, true] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 120.0));
            let mut popup = PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Bar);
            let mut runtime = MusicHudRuntime::default();
            runtime.places[MusicHudItem::Speed as usize] = Some(MusicControlPlace::Bar);
            let mut volume = None;
            let mut remainder = WheelRemainder::None;
            let mut target = egui::pos2(20.0, 20.0);
            let mut last = 0.0;
            for pass in 0..24 {
                let mut events = Vec::new();
                if pass == 4 {
                    events.push(egui::Event::PointerMoved(target));
                }
                if pass == 5 {
                    events.push(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -10.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    });
                }
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        time: Some(pass as f64 / 60.0),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        if popup_case {
                            let hud = egui::Rect::from_min_size(
                                egui::pos2(0.0, 45.0),
                                egui::vec2(1400.0, 70.0),
                            );
                            let chrome = music_hud_snapshot_chrome();
                            let layout =
                                music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
                            draw_music_playback_row_with_popup(
                                ui,
                                hud,
                                0,
                                &chrome,
                                &layout,
                                &[],
                                egui::Id::unique("tail_tracks"),
                                false,
                                MusicHudPresentation::Interactive,
                                &crate::keymap::Keymap::empty(),
                                &mut volume,
                                &mut popup,
                                &mut runtime,
                                &mut remainder,
                                None,
                            );
                            let (rect, offset) = ctx
                                .data(|d| {
                                    d.get_temp::<(egui::Rect, egui::Vec2)>(egui::Id::unique(
                                        "speed_popup_scroll_probe",
                                    ))
                                })
                                .expect("short BarSpeed popup must scroll");
                            target = rect.center();
                            last = offset.y;
                        } else {
                            let output = egui::ScrollArea::vertical()
                                .min_scrolled_height(0.0)
                                .max_height(20.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.set_min_size(egui::vec2(200.0, 500.0));
                                });
                            target = output.inner_rect.center();
                            last = output.state.clamped_offset().y;
                        }
                    },
                );
                crate::egui_output::discard_headless_output(output);
            }
            offsets.push(last);
        }
        assert!(offsets[0] > 9.0);
        assert!(
            (offsets[0] - offsets[1]).abs() < 0.01,
            "BarSpeed must retain the normal tail: {offsets:?}"
        );
    }

    #[test]
    #[cfg(windows)]
    fn playback_overflow_music_speed_wheel_does_not_scroll_parent_but_preserves_modified_wheel() {
        let mut totals = Vec::new();
        for (plain, modified) in [(true, false), (false, true), (true, true)] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 180.0));
            let hud = egui::Rect::from_min_size(
                egui::pos2(0.0, 110.0),
                egui::vec2(360.0, MUSIC_HUD_HEIGHT),
            );
            let mut popup = PlaybackPopup::Overflow;
            let mut runtime = MusicHudRuntime::default();
            let mut volume = None;
            let mut remainder = WheelRemainder::None;
            let mut speed = None;
            let mut run = |events| {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(full),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        let chrome = music_hud_snapshot_chrome();
                        let layout =
                            music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
                        let groups = (0..8)
                            .map(|i| {
                                vec![(
                                    if i == 0 {
                                        MusicHudItem::Speed
                                    } else {
                                        MusicHudItem::Time
                                    } as usize,
                                    280.0,
                                )]
                            })
                            .collect::<Vec<_>>();
                        let panel = crate::video::playback_controls::overflow_panel_layout(
                            &groups,
                            layout.rects[MusicHudItem::More as usize].unwrap(),
                            full,
                            hud.top(),
                        );
                        speed = draw_music_playback_row_with_popup(
                            ui,
                            hud,
                            0,
                            &chrome,
                            &layout,
                            &[],
                            egui::Id::unique("wheel_tracks"),
                            false,
                            MusicHudPresentation::Interactive,
                            &crate::keymap::Keymap::empty(),
                            &mut volume,
                            &mut popup,
                            &mut runtime,
                            &mut remainder,
                            Some(&panel),
                        )
                        .set_speed;
                    },
                );
                crate::egui_output::discard_headless_output(output);
            };
            for _ in 0..3 {
                run(vec![]);
            }
            // The first content row is the visible speed button. Its center is
            // independent of the off-screen rows that provide real scroll room.
            let pos = egui::pos2(180.0, 35.0);
            run(vec![egui::Event::PointerMoved(pos)]);
            let wheel = |modifiers| egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, -1.0),
                modifiers,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            };
            let mut events = Vec::new();
            if plain {
                events.push(wheel(egui::Modifiers::NONE));
            }
            if modified {
                events.push(wheel(egui::Modifiers::ALT));
            }
            run(events);
            drop(run);
            assert_eq!(
                speed,
                if plain {
                    Some(crate::video::clock::PlaybackSpeedChange::Set(0.75))
                } else {
                    None
                }
            );
            // Advance the same real HUD without input; no queued speed delta may leak.
            let mut run_idle = || {
                let output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(full),
                        ..Default::default()
                    },
                    |ui| {
                        let chrome = music_hud_snapshot_chrome();
                        let layout =
                            music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
                        let groups = (0..8)
                            .map(|i| {
                                vec![(
                                    if i == 0 {
                                        MusicHudItem::Speed
                                    } else {
                                        MusicHudItem::Time
                                    } as usize,
                                    280.0,
                                )]
                            })
                            .collect::<Vec<_>>();
                        let panel = crate::video::playback_controls::overflow_panel_layout(
                            &groups,
                            layout.rects[MusicHudItem::More as usize].unwrap(),
                            full,
                            hud.top(),
                        );
                        draw_music_playback_row_with_popup(
                            ui,
                            hud,
                            0,
                            &chrome,
                            &layout,
                            &[],
                            egui::Id::unique("wheel_tracks"),
                            false,
                            MusicHudPresentation::Interactive,
                            &crate::keymap::Keymap::empty(),
                            &mut volume,
                            &mut popup,
                            &mut runtime,
                            &mut remainder,
                            Some(&panel),
                        );
                    },
                );
                crate::egui_output::discard_headless_output(output);
            };
            for _ in 0..12 {
                run_idle();
            }
            drop(run_idle);
            let (_, offset) = ctx
                .data(|d| {
                    d.get_temp::<(egui::Id, egui::Vec2)>(egui::Id::unique(
                        "music_overflow_scroll_probe",
                    ))
                })
                .unwrap();
            totals.push(offset.y);
        }
        assert_eq!(totals[0], 0.0);
        assert!(totals[1] > 0.0);
        assert!(
            (totals[2] - totals[1]).abs() < 0.001,
            "mixed input must scroll only as much as modified input: {totals:?}"
        );
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_passive_typed_popup_preserves_owner_state() {
        for presentation in [
            MusicHudPresentation::Disabled,
            MusicHudPresentation::NormalizeScan,
        ] {
            for initial in [
                PlaybackPopup::Closed,
                PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Bar),
                PlaybackPopup::Overflow,
                PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Panel),
            ] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(120.0, 28.0));
                let mut popup = initial;
                let mut volume = Some(0.5);
                let mut remainder = WheelRemainder::Speed(0.75);
                let mut runtime = MusicHudRuntime::default();
                runtime.places[MusicHudItem::Volume as usize] = Some(MusicControlPlace::Bar);
                runtime.places[MusicHudItem::Speed as usize] = Some(MusicControlPlace::Panel);
                runtime.panel_rect = Some(rect);
                runtime.last_drawn_child_popup_rect = Some(rect);
                runtime.child_buttons[PlaybackChildKind::Speed as usize] = Some(rect);
                runtime.scope = Some((
                    ctx.clone(),
                    egui::Id::unique("active_owner"),
                    9,
                    ctx.viewport_id(),
                ));
                let places = runtime.places;
                let output = ctx.run_ui(Default::default(), |ui| {
                    let hud = egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, MUSIC_HUD_HEIGHT),
                    );
                    let chrome = music_hud_snapshot_chrome();
                    let layout = music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
                    let actions = draw_music_playback_row_with_popup(
                        ui,
                        hud,
                        0,
                        &chrome,
                        &layout,
                        &[],
                        egui::Id::unique("passive_tracks"),
                        false,
                        presentation,
                        &crate::keymap::Keymap::empty(),
                        &mut volume,
                        &mut popup,
                        &mut runtime,
                        &mut remainder,
                        None,
                    );
                    assert!(
                        actions.set_vol.is_none()
                            && !actions.vol_persist
                            && !actions.toggle_effects
                    );
                });
                crate::egui_output::discard_headless_output(output);
                assert_eq!(popup, initial);
                assert_eq!(volume, Some(0.5));
                assert_eq!(remainder, WheelRemainder::Speed(0.75));
                assert!(runtime.places == places);
                assert_eq!(runtime.panel_rect, Some(rect));
                assert_eq!(runtime.last_drawn_child_popup_rect, Some(rect));
                assert_eq!(
                    runtime.child_buttons[PlaybackChildKind::Speed as usize],
                    Some(rect)
                );
                assert_eq!(runtime.scope.as_ref().unwrap().2, 9);
            }
        }
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_layout_omitted_controls_finish_only_interactive_state() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut last_volume = Some(0.5);
        let mut speed_open = true;
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let hud = egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(300.0, MUSIC_HUD_HEIGHT),
                        );
                        let chrome = music_hud_snapshot_chrome();
                        let layout =
                            music_hud_row_layout(hud, measure_music_hud_row(ui, &chrome, &[]));
                        let passive = draw_music_playback_row(
                            ui,
                            hud,
                            0,
                            &chrome,
                            &layout,
                            &[],
                            ui.scope_id().with("track"),
                            false,
                            MusicHudPresentation::Disabled,
                            &crate::keymap::Keymap::empty(),
                            &mut last_volume,
                            &mut speed_open,
                        );
                        assert!(passive.set_vol.is_none());
                        assert_eq!(last_volume, Some(0.5));
                        assert!(
                            speed_open,
                            "passive chrome cannot close the active context's popup"
                        );
                        let active = draw_music_playback_row(
                            ui,
                            hud,
                            0,
                            &chrome,
                            &layout,
                            &[],
                            ui.scope_id().with("track"),
                            false,
                            MusicHudPresentation::Interactive,
                            &crate::keymap::Keymap::empty(),
                            &mut last_volume,
                            &mut speed_open,
                        );
                        assert_eq!(active.set_vol, Some(0.5));
                        assert!(active.vol_persist);
                        assert_eq!(last_volume, None);
                        assert!(!speed_open);
                        let settled = draw_music_playback_row(
                            ui,
                            hud,
                            0,
                            &chrome,
                            &layout,
                            &[],
                            ui.scope_id().with("track"),
                            false,
                            MusicHudPresentation::Interactive,
                            &crate::keymap::Keymap::empty(),
                            &mut last_volume,
                            &mut speed_open,
                        );
                        assert!(!settled.vol_persist, "an omitted gesture commits only once");
                    })
                });
            })
            .drop_without_applying_deltas();
    }

    #[test]
    #[cfg(windows)]
    fn normalize_hud_navigation_music_scan_icons_clip_to_real_hit_rects() {
        for width in [1.0, 2.0, 5.0, 10.0, 16.0, 24.0, 40.0, 80.0, 2000.0] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut navigation = None;
            let output = crate::test_ui::headless_paint_output(ctx.run_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 360.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default()
                            .frame(egui::Frame::NONE)
                            .show(root_ui, |ui| {
                                draw_music_normalize_snapshot_fixture(ui);
                                navigation = Some([
                                    ctx.read_response(
                                        ui.scope_id().with(("music_hud_prevfile", 0usize)),
                                    )
                                    .unwrap()
                                    .rect,
                                    ctx.read_response(
                                        ui.scope_id().with(("music_hud_nextfile", 0usize)),
                                    )
                                    .unwrap()
                                    .rect,
                                ]);
                            })
                    });
                },
            ));
            let navigation = navigation.unwrap();
            let mut visible_icons = Vec::new();
            for (index, rect) in navigation.into_iter().enumerate() {
                let sign = if index == 0 { -1.0 } else { 1.0 };
                let tip = rect.center() + egui::vec2(0.0, sign * 7.0);
                let triangle = output
                    .shapes
                    .iter()
                    .find(|shape| {
                        matches!(&shape.shape, egui::epaint::Shape::Path(path)
                        if path.closed && path.fill == egui::Color32::from_gray(238)
                            && path.points.len() == 3 && path.points[0] == tip)
                    })
                    .expect("real HUD arrow triangle");
                let stem = output
                    .shapes
                    .iter()
                    .find(|shape| {
                        matches!(&shape.shape, egui::epaint::Shape::LineSegment { points, stroke }
                        if stroke.color == egui::Color32::from_gray(238)
                            && points[0] == rect.center() - egui::vec2(0.0, sign * 4.0)
                            && points[1] == rect.center() - egui::vec2(0.0, sign * 8.0))
                    })
                    .expect("real HUD arrow stem");
                for shape in [triangle, stem] {
                    assert_eq!(
                        shape.clip_rect, rect,
                        "scan icon paint must use its real hit rect at {width}pt"
                    );
                    visible_icons.push(
                        shape
                            .shape
                            .visual_bounding_rect()
                            .intersect(shape.clip_rect),
                    );
                }
            }
            for first in &visible_icons[..2] {
                for second in &visible_icons[2..] {
                    assert!(
                        !first.intersects(*second),
                        "painted arrows overlap at {width}pt"
                    );
                }
            }

            output.drop_without_applying_deltas();
        }
    }

    #[test]
    #[cfg(windows)]
    fn normalize_hud_navigation_music_scan_layout_packs_every_width() {
        for width in 1..=2000 {
            for has_tracks in [false, true] {
                let hud = egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width as f32, MUSIC_HUD_HEIGHT),
                );
                let layout = music_hud_row_layout(
                    hud,
                    MusicHudRowMetrics::new(
                        "123:45:56 / 234:56:07".into(),
                        400.0,
                        "123:45:56".into(),
                        160.0,
                        has_tracks,
                    ),
                );
                let slots: Vec<_> = layout.rects.iter().flatten().copied().collect();
                for (index, rect) in slots.iter().enumerate() {
                    assert!(
                        rect.left() >= hud.left() - 0.001 && rect.right() <= hud.right() + 0.001,
                        "slot escapes {width}pt HUD"
                    );
                    for other in &slots[index + 1..] {
                        assert!(
                            !rect.intersect(*other).is_positive(),
                            "bottom-row slots overlap at {width}pt"
                        );
                    }
                }
                assert!(layout.navigation().iter().all(|r| r.width() > 0.0));
            }
        }
    }

    /// タッチで開いたパネルは Hover モードでも閉じられなければならない。
    ///
    /// 左右で別々にモード判定を書いていたため、右パネルだけ「タッチで開いたのに閉じる
    /// ボタンが出ない」状態になっていた (実機 2026-08-09)。左右が同じ 1 関数を通ることを
    /// 前提に、規則そのものをここで固定する。
    #[test]
    fn music_side_panel_close_follows_the_open_owner_not_the_mode() {
        use crate::settings::FsSidePanelMode;
        use crate::ui_helpers::MetadataPanelOpenState;

        for mode in [FsSidePanelMode::Hover, FsSidePanelMode::ClickToShow] {
            assert!(
                music_side_panel_close_visible(mode, MetadataPanelOpenState::ByTouchHandle),
                "touch handle で開いたパネルは {mode:?} でも閉じられること"
            );
            assert!(
                !music_side_panel_close_visible(mode, MetadataPanelOpenState::Closed),
                "閉じているパネルに閉じるボタンを出さないこと ({mode:?})"
            );
        }

        // マウス由来は従来どおり ClickToShow のときだけ明示 open として扱う。
        assert!(!music_side_panel_close_visible(
            FsSidePanelMode::Hover,
            MetadataPanelOpenState::ByPointer
        ));
        assert!(music_side_panel_close_visible(
            FsSidePanelMode::ClickToShow,
            MetadataPanelOpenState::ByPointer
        ));
    }

    #[test]
    fn hms_formats() {
        assert_eq!(format_hms(0.0), "0:00");
        assert_eq!(format_hms(13.7), "0:13");
        assert_eq!(format_hms(62.0), "1:02");
        assert_eq!(format_hms(3608.0), "1:00:08");
        assert_eq!(format_hms(-5.0), "0:00");
    }

    #[test]
    fn bitrate_formats() {
        assert_eq!(format_bitrate(0), "-");
        assert_eq!(format_bitrate(320_000), "320 kbps");
        assert_eq!(format_bitrate(1_411_000), "1.4 Mbps");
    }

    #[test]
    fn sample_rate_formats() {
        assert_eq!(format_sample_rate(0), "-");
        assert_eq!(format_sample_rate(48_000), "48 kHz");
        assert_eq!(format_sample_rate(44_100), "44.1 kHz");
    }

    #[test]
    fn channel_labels() {
        assert_eq!(format_channels(1), "1 (モノラル)");
        assert_eq!(format_channels(2), "2 (ステレオ)");
        assert_eq!(format_channels(6), "6 ch");
        assert_eq!(format_channels(0), "-");
    }

    #[test]
    fn music_info_row_exposes_http_url_as_a_clickable_link() {
        use egui_kittest::kittest::Queryable;
        use std::sync::{Arc, Mutex};

        let clicked = Arc::new(Mutex::new(None));
        let clicked_in_ui = Arc::clone(&clicked);
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(430.0, 120.0))
            .build_ui(move |root_ui| {
                let ctx = &root_ui.ctx().clone();
                if !fonts_ready {
                    crate::ui_fonts::configure_fonts(ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                egui::CentralPanel::default().show(root_ui, |ui| {
                    let mut frame_clicked = None;
                    info_row(
                        ui,
                        "コメント",
                        "配布元 https://example.com/music?id=7 を参照",
                        &mut frame_clicked,
                    );
                    if frame_clicked.is_some() {
                        *clicked_in_ui.lock().expect("clicked URL lock") = frame_clicked;
                    }
                });
            });

        harness.run();
        assert!(
            harness
                .query_by_label("https://example.com/music?id=7")
                .is_some(),
            "音声メタデータ内の URL が独立したクリック要素として描画される"
        );
        harness
            .get_by_label("https://example.com/music?id=7")
            .click();
        harness.run();
        assert_eq!(
            clicked.lock().expect("clicked URL lock").as_deref(),
            Some("https://example.com/music?id=7")
        );
    }

    #[cfg(windows)]
    #[test]
    fn music_jump_panel_without_chapters_keeps_bookmark_only_presentation() {
        let opts = music_jump_panel_options(false);
        assert_eq!(opts.title, "ブックマーク");
        assert_eq!(opts.empty_text, "ブックマークはありません");
        assert!(!opts.show_pin_button);
        assert!(opts.show_bulk_button);
        assert!(!opts.show_pins);
        assert!(!opts.show_chapters);
        assert!(!opts.show_section_headers);
        assert!(!opts.show_thumbnails);
    }

    #[cfg(windows)]
    #[test]
    fn music_jump_panel_adds_sorted_chapters_and_section_headers() {
        let bookmarks = vec![
            crate::video_bookmarks::VideoBookmarkMeta {
                id: 2,
                pts_secs: 30.0,
                title: Some("後のブックマーク".to_string()),
            },
            crate::video_bookmarks::VideoBookmarkMeta {
                id: 1,
                pts_secs: 10.0,
                title: Some("先のブックマーク".to_string()),
            },
        ];
        let chapters = vec![
            crate::video::decoder::Chapter {
                start_secs: 40.0,
                end_secs: 50.0,
                title: Some("第2章".to_string()),
            },
            crate::video::decoder::Chapter {
                start_secs: 20.0,
                end_secs: 30.0,
                title: Some("第1章".to_string()),
            },
        ];

        let entries = build_music_jump_entries(&bookmarks, &chapters);
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.pts_secs)
                .collect::<Vec<_>>(),
            vec![10.0, 20.0, 30.0, 40.0]
        );
        assert_eq!(
            entries.iter().map(|entry| entry.kind).collect::<Vec<_>>(),
            vec![
                NativeOverlayTimelineMarkerKind::Bookmark,
                NativeOverlayTimelineMarkerKind::Chapter,
                NativeOverlayTimelineMarkerKind::Bookmark,
                NativeOverlayTimelineMarkerKind::Chapter,
            ]
        );
        assert_eq!(entries[0].bookmark_id, Some(1));
        assert_eq!(entries[1].bookmark_id, None);
        assert_eq!(entries[1].title.as_deref(), Some("第1章"));

        let opts = music_jump_panel_options(true);
        assert!(opts.show_chapters);
        assert!(opts.show_section_headers);
        assert!(!opts.show_thumbnails);
    }

    #[test]
    fn marker_target_next_finds_first_after_pos() {
        let starts = [10.0, 30.0, 60.0];
        // 15s から K → 次は 30s
        assert_eq!(
            music_marker_target(&starts, 15.0, None, true),
            Some(MusicMarkerJump::Marker(30.0))
        );
        // 直前 (epsilon 内) のマーカーでは足踏みしない: 30.0 ちょうどから K → 60s
        assert_eq!(
            music_marker_target(&starts, 30.0, None, true),
            Some(MusicMarkerJump::Marker(60.0))
        );
        // 末尾以降は no-op
        assert_eq!(music_marker_target(&starts, 60.0, None, true), None);
        assert_eq!(music_marker_target(&starts, 100.0, None, true), None);
    }

    #[test]
    fn marker_target_prev_finds_last_before_pos() {
        let starts = [10.0, 30.0, 60.0];
        // 45s から J → 前は 30s
        assert_eq!(
            music_marker_target(&starts, 45.0, None, false),
            Some(MusicMarkerJump::Marker(30.0))
        );
        // 30.0 ちょうどから J → 足踏みせず 10s
        assert_eq!(
            music_marker_target(&starts, 30.0, None, false),
            Some(MusicMarkerJump::Marker(10.0))
        );
    }

    #[test]
    fn marker_target_prev_falls_back_to_start() {
        let starts = [10.0, 30.0];
        // 最初のマーカーより手前 (かつ先頭でない) → 先頭へ
        assert_eq!(
            music_marker_target(&starts, 5.0, None, false),
            Some(MusicMarkerJump::Start)
        );
        // 既に先頭 (許容 0.05 以内) → no-op
        assert_eq!(music_marker_target(&starts, 0.0, None, false), None);
        assert_eq!(music_marker_target(&starts, 0.02, None, false), None);
        // ブックマーク皆無 + 先頭でない → 先頭へ
        assert_eq!(
            music_marker_target(&[], 42.0, None, false),
            Some(MusicMarkerJump::Start)
        );
        // ブックマーク皆無 + 先頭 → no-op
        assert_eq!(music_marker_target(&[], 0.0, None, false), None);
    }

    #[test]
    #[cfg(windows)]
    fn music_audio_track_selector_open_dark_snapshot() {
        use crate::video::AudioTrackSelectionDisplayState;
        use crate::video::audio_track_ui::AudioTrackRow;

        let rows = vec![
            AudioTrackRow {
                label: "1: 日本語 主音声 — aac 2ch (既定)".into(),
                stream_index: 1,
                ordinal: 1,
                is_current: true,
                state: AudioTrackSelectionDisplayState::Applied,
            },
            AudioTrackRow {
                label: "2: 英語 Commentary — ac3 6ch".into(),
                stream_index: 2,
                ordinal: 2,
                is_current: false,
                state: AudioTrackSelectionDisplayState::Applied,
            },
        ];
        let mut fonts_ready = false;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(480.0, 280.0))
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
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        let id = ui.scope_id().with("fixture_audio_track_popup");
                        ui.ctx().data_mut(|data| data.insert_temp(id, true));
                        let rect = egui::Rect::from_min_size(
                            egui::pos2(235.0, 210.0),
                            egui::vec2(62.0, 28.0),
                        );
                        super::draw_music_audio_track_selector(ui, rect, &rows, true, id);
                        #[cfg(feature = "test-script")]
                        assert!(super::test_script_music_audio_track_popup_open(ui.ctx()));
                    });
                });
            });
        harness.run();
        harness.snapshot("music_audio_track_selector_open_dark");
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_multitrack_width_sweep_follows_documented_drop_order() {
        use MusicHudItem::*;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let rows = [0, 1].map(|index| crate::video::audio_track_ui::AudioTrackRow {
            label: format!("Track {}", index + 1),
            stream_index: index,
            ordinal: index + 1,
            is_current: index == 0,
            state: crate::video::AudioTrackSelectionDisplayState::Applied,
        });
        let mut metrics = None;
        let _ = ctx
            .run_pass(Default::default(), |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        metrics = Some(measure_music_hud_row(
                            ui,
                            &music_hud_snapshot_chrome(),
                            &rows,
                        ));
                    })
                });
            })
            .drop_without_applying_deltas();
        let metrics = metrics.unwrap();
        // Track selection is retained; every optional control follows this order.
        let order = [
            Part, Fx, Limiter, Db, Speed, Norm, Continuous, AbRepeat, Loop, Volume, NextMarker,
            PrevMarker, Start,
        ];

        let mut previous = [true; 20];
        let mut descending = Vec::new();
        for width in (1..=2000).rev() {
            let hud = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width as f32, MUSIC_HUD_HEIGHT),
            );
            let layout = music_hud_row_layout(hud, metrics.clone());
            let visible = layout.rects.map(|rect| rect.is_some());
            let mut retained = false;
            for item in order {
                if visible[item as usize] {
                    retained = true;
                } else {
                    assert!(!retained, "drop order bypassed at {width}pt");
                }
            }
            for (item, (&now, &before)) in visible.iter().zip(&previous).enumerate() {
                if item == More as usize {
                    continue;
                }
                assert!(
                    !now || before,
                    "item {item} reappeared on shrink at {width}pt"
                );
            }
            previous = visible;
            descending.push(visible);
        }
        for width in 1..=2000 {
            let layout = music_hud_row_layout(
                egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width as f32, MUSIC_HUD_HEIGHT),
                ),
                metrics.clone(),
            );
            assert_eq!(
                layout.rects.map(|rect| rect.is_some()),
                descending[2000 - width]
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn music_hud_multitrack_menu_survives_real_row_width_sweep() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let rows = [0, 1].map(|index| crate::video::audio_track_ui::AudioTrackRow {
            label: format!("Track {}", index + 1),
            stream_index: index,
            ordinal: index + 1,
            is_current: index == 0,
            state: crate::video::AudioTrackSelectionDisplayState::Applied,
        });
        let mut chrome = music_hud_snapshot_chrome();
        chrome.normalize_ui_state =
            crate::video::normalize_types::NormalizeUiState::OnApplied { gain_db: 0.0 };
        let mut last_volume = None;
        let mut speed_open = false;
        let mut time = 0.0;
        let mut frame = |width, events| {
            time += 1.0 / 60.0;
            let mut result = None;
            let _ = ctx
                .run_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 360.0),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        ctx.root_ui(|root_ui| {
                            egui::CentralPanel::default().frame(egui::Frame::NONE).show(
                                root_ui,
                                |ui| {
                                    let hud = egui::Rect::from_min_max(
                                        egui::pos2(0.0, 360.0 - MUSIC_HUD_HEIGHT),
                                        egui::pos2(width, 360.0),
                                    );
                                    let layout = music_hud_row_layout(
                                        hud,
                                        measure_music_hud_row(ui, &chrome, &rows),
                                    );
                                    let id = music_audio_track_selector_id(
                                        ui.scope_id(),
                                        0,
                                        Path::new("tracks.mka"),
                                    );
                                    let actions = draw_music_playback_row(
                                        ui,
                                        hud,
                                        0,
                                        &chrome,
                                        &layout,
                                        &rows,
                                        id,
                                        false,
                                        MusicHudPresentation::Interactive,
                                        &crate::keymap::Keymap::empty(),
                                        &mut last_volume,
                                        &mut speed_open,
                                    );
                                    assert!(actions.selected_audio_track.is_none());
                                    result = Some((
                                        layout.rects[MusicHudItem::Track as usize],
                                        music_audio_track_popup_open(
                                            ctx,
                                            ui.scope_id(),
                                            0,
                                            Path::new("tracks.mka"),
                                        ),
                                    ));
                                },
                            )
                        });
                    },
                )
                .drop_without_applying_deltas();
            result.unwrap()
        };
        let _ = frame(950.0, vec![]);
        let (track, open) = frame(950.0, vec![]);
        assert!(!open);
        let pos = track.unwrap().center();
        let _ = frame(
            950.0,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
        assert!(
            frame(
                950.0,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            )
            .1,
            "the real HUD click opens the track menu"
        );
        for width in (700..=950).rev().chain(700..=950) {
            let (track, open) = frame(width as f32, vec![egui::Event::PointerGone]);
            assert!(
                track.is_some(),
                "track button dropped prematurely at {width}pt"
            );
            assert!(open, "visible track menu closed at {width}pt");
        }
        let (track, open) = frame(300.0, vec![]);
        assert!(track.is_some());
        assert!(open, "narrow width must not terminate track selection");
        let (track, open) = frame(950.0, vec![]);
        assert!(track.is_some());
        assert!(open, "the visible track menu survives width restoration");
    }
}

#[cfg(all(test, windows))]
mod playback_overflow_tests {
    use super::*;

    #[test]
    fn stem_1406_part_music_first_drop_and_fx_panel_click() {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut chrome = music_hud_snapshot_chrome();
        chrome.normalize_ui_state = crate::video::normalize_types::NormalizeUiState::Off;
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(912.0, 360.0));
        let hud = egui::Rect::from_min_max(egui::pos2(0.0, 360.0 - MUSIC_HUD_HEIGHT), full.max);
        let mut popup = PlaybackPopup::Closed;
        let mut runtime = MusicHudRuntime::default();
        let mut remainder = WheelRemainder::None;
        let mut volume = None;
        let mut more = egui::Rect::NOTHING;
        let mut fx = egui::Rect::NOTHING;
        let mut toggles = 0;
        for pass in 0..12 {
            let events = match pass {
                4 | 5 | 9 | 10 => {
                    let pos = if pass < 6 { more } else { fx }.center();
                    assert!(pos.is_finite());
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: pass == 4 || pass == 9,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                }
                _ => vec![],
            };
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(full),
                    time: Some(pass as f64 / 60.0),
                    events,
                    ..Default::default()
                },
                |root| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root, |ui| {
                            let metrics = measure_music_hud_row(ui, &chrome, &[]);
                            // Without More, removing Part alone is sufficient at this width.
                            let nominal = metrics.widths.iter().flatten().sum::<f32>()
                                + 8.0 * (metrics.widths.iter().flatten().count() - 1) as f32;
                            assert!(
                                nominal > hud.width() - 20.0
                                    && nominal - 36.0 <= hud.width() - 20.0
                            );
                            let layout = music_hud_row_layout(hud, metrics);
                            assert!(layout.hidden.contains(&MusicHudItem::Part));
                            assert!(layout.hidden.contains(&MusicHudItem::Fx));
                            assert!(layout.hidden.iter().all(|i| matches!(
                                i,
                                MusicHudItem::Part
                                    | MusicHudItem::Fx
                                    | MusicHudItem::Limiter
                                    | MusicHudItem::Db
                            )));
                            more = layout.rects[MusicHudItem::More as usize].unwrap();
                            let panel = music_overflow_layout(&layout, hud, full).unwrap();
                            assert!(
                                panel
                                    .items
                                    .iter()
                                    .any(|(i, _)| *i == MusicHudItem::Fx as usize)
                            );
                            let actions = draw_music_playback_row_with_popup(
                                ui,
                                hud,
                                0,
                                &chrome,
                                &layout,
                                &[],
                                ui.scope_id().with("fx_tracks"),
                                false,
                                MusicHudPresentation::Interactive,
                                &crate::keymap::Keymap::empty(),
                                &mut volume,
                                &mut popup,
                                &mut runtime,
                                &mut remainder,
                                Some(&panel),
                            );
                            toggles += usize::from(actions.toggle_effects);
                            if popup.overflow_open() {
                                fx = ctx
                                    .read_response(music_control_id(
                                        ui.scope_id(),
                                        0,
                                        MusicHudItem::Fx,
                                        MusicControlPlace::Panel,
                                    ))
                                    .unwrap()
                                    .rect;
                            }
                        });
                },
            );
            crate::egui_output::discard_headless_output(output);
        }
        assert_eq!(toggles, 1);
        assert_eq!(popup, PlaybackPopup::Overflow);
    }

    #[test]
    fn stem_1406_part_music_drag_finishes_on_close_modal_and_relocation() {
        use crate::video::normalize_types::{NormalizeUiState, PartTrackState};
        let mut failures = Vec::new();
        for (width, place) in [
            (1200.0, MusicControlPlace::Bar),
            (360.0, MusicControlPlace::Panel),
        ] {
            for reason in ["source", "modal", "move", "mode"] {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let mut app = crate::app::setup_app_for_test();
                    let ctx = egui::Context::default();
                    crate::ui_fonts::configure_fonts(&ctx);
                    app.fullscreen_idx = Some(0);
                    app.stem_setup.part_model_for_test(true);
                    app.settings.audio_stem_enabled = true;
                    app.sync_part_configuration();
                    let player = crate::video::VideoPlayer::stem_ready_disconnected_for_test(
                        std::path::PathBuf::from("stem-music-drag.flac"),
                        app.stem_control.levels.clone(),
                    );
                    app.fs_cache.insert(
                        0,
                        FsCacheEntry::Video {
                            player: Box::new(player),
                            load_seq: 0,
                        },
                    );
                    let run = |app: &mut App, width, events, modal| {
                        let full =
                            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 614.0));
                        let output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(full),
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                let hud = egui::Rect::from_min_max(
                                    egui::pos2(full.left(), full.bottom() - MUSIC_HUD_HEIGHT),
                                    full.max,
                                );
                                let mut chrome = music_hud_snapshot_chrome();
                                chrome.normalize_ui_state = if modal {
                                    NormalizeUiState::Scanning
                                } else {
                                    NormalizeUiState::Off
                                };
                                chrome.part_popup = app.part_popup_state(0);
                                chrome.part_popup.track = PartTrackState::Ready;
                                app.draw_music_bottom_hud(
                                    ui,
                                    hud,
                                    0,
                                    &chrome,
                                    true,
                                    if modal {
                                        MusicHudPresentation::NormalizeScan
                                    } else {
                                        MusicHudPresentation::Interactive
                                    },
                                );
                            },
                        );
                        crate::egui_output::discard_headless_output(output);
                    };
                    let pointer = |pos, pressed| {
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
                    app.music_playback_popup = PlaybackPopup::child(PlaybackChildKind::Part, place);
                    for _ in 0..4 {
                        run(&mut app, width, vec![], false);
                    }
                    let scope = app.music_hud_runtime.scope.as_ref().unwrap().1;
                    let part = usize::from(reason == "mode");
                    let old_id = music_control_id(scope, 0, MusicHudItem::Part, place)
                        .with("popup")
                        .with(("level", crate::stem::StemMode::Vocals.index(), part));
                    let slider = ctx.read_response(old_id).unwrap().rect;
                    let pos = slider.center();
                    run(&mut app, width, vec![egui::Event::PointerMoved(pos)], false);
                    run(&mut app, width, pointer(pos, true), false);
                    let before = app.settings.audio_stem_vocal_levels[part];
                    run(
                        &mut app,
                        width,
                        vec![egui::Event::PointerMoved(pos + egui::vec2(20.0, 0.0))],
                        false,
                    );
                    assert_ne!(app.settings.audio_stem_vocal_levels[part], before);
                    assert_eq!(ctx.dragged_id(), Some(old_id));
                    let level = app.settings.audio_stem_vocal_levels[part];
                    if reason == "mode" {
                        use crate::stem::StemMode;
                        app.stem_setup
                            .part_model_kind_for_test(StemMode::Four, true);
                        assert!(app.select_stem_mode(&ctx, StemMode::Four));
                        let four_before = app.settings.audio_stem_four_levels;
                        for _ in 0..4 {
                            run(&mut app, width, vec![], false);
                        }
                        assert_ne!(ctx.dragged_id(), Some(old_id));
                        // Coming back while still held must not revive the retired drag.
                        for mode in [StemMode::Vocals, StemMode::Four] {
                            assert!(app.select_stem_mode(&ctx, mode));
                            for offset in [-20.0, 0.0, 20.0, -30.0] {
                                let moved =
                                    egui::Event::PointerMoved(pos + egui::vec2(offset, 0.0));
                                run(&mut app, width, vec![moved], false);
                                assert_ne!(ctx.dragged_id(), Some(old_id));
                                assert_eq!(app.settings.audio_stem_vocal_levels[part], level);
                                assert_eq!(app.settings.audio_stem_four_levels, four_before);
                            }
                        }
                        let new_id = music_control_id(scope, 0, MusicHudItem::Part, place)
                            .with("popup")
                            .with(("level", StemMode::Four.index(), part));
                        let new_pos = ctx.read_response(new_id).unwrap().rect.center();
                        run(
                            &mut app,
                            width,
                            vec![egui::Event::PointerMoved(new_pos - egui::vec2(20.0, 0.0))],
                            false,
                        );
                        run(&mut app, width, pointer(new_pos, false), false);
                        assert_eq!(app.settings.audio_stem_vocal_levels[part], level);
                        assert_eq!(app.settings.audio_stem_four_levels, four_before);
                        run(&mut app, width, pointer(new_pos, true), false);
                        run(&mut app, width, pointer(new_pos, false), false);
                        assert_ne!(app.settings.audio_stem_four_levels[part], four_before[part]);
                        assert_eq!(app.settings.audio_stem_vocal_levels[part], level);
                        return;
                    }
                    match reason {
                        "source" => {
                            // A previously mounted source has been replaced by the no-source fixture.
                            app.music_hud_runtime.source =
                                Some(std::path::PathBuf::from("retired.flac"));
                            run(&mut app, width, vec![], false);
                        }
                        "modal" => run(&mut app, width, vec![], true),
                        "move" => run(
                            &mut app,
                            if width == 1200.0 { 360.0 } else { 1200.0 },
                            vec![],
                            false,
                        ),
                        _ => unreachable!(),
                    }
                    // The existing viewport owner may finish a queued press at the next pass.
                    run(&mut app, width, vec![], reason == "modal");
                    assert_ne!(ctx.dragged_id(), Some(old_id));
                    app.music_playback_popup = PlaybackPopup::child(PlaybackChildKind::Part, place);
                    for _ in 0..4 {
                        run(&mut app, width, vec![], false);
                    }
                    run(
                        &mut app,
                        width,
                        vec![egui::Event::PointerMoved(pos - egui::vec2(20.0, 0.0))],
                        false,
                    );
                    assert_eq!(app.settings.audio_stem_vocal_levels[part], level);
                    run(&mut app, width, pointer(pos, false), false);
                    assert_eq!(app.settings.audio_stem_vocal_levels[part], level);
                }));
                if let Err(error) = result {
                    failures.push(format!(
                        "{place:?} {reason}: {}",
                        error
                            .downcast_ref::<String>()
                            .map(String::as_str)
                            .or_else(|| error.downcast_ref::<&str>().copied())
                            .unwrap_or("panic")
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn stem_1406_part_music_width_matches_norm_and_falls_before_it() {
        let metrics =
            MusicHudRowMetrics::new("0:15 / 2:36".into(), 80.0, "0:15".into(), 32.0, false);
        let mut part_falls_before_norm = false;
        for width in 1..=1400 {
            let hud = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width as f32, MUSIC_HUD_HEIGHT),
            );
            let layout = music_hud_row_layout(hud, metrics.clone());
            match (
                layout.rects[MusicHudItem::Norm as usize],
                layout.rects[MusicHudItem::Part as usize],
            ) {
                (Some(norm), Some(part)) => {
                    assert!((norm.width() - part.width()).abs() < 0.001);
                    assert!(norm.right() <= part.left());
                }
                (Some(_), None) => part_falls_before_norm = true,
                (None, Some(_)) => panic!("Norm fell before Part"),
                (None, None) => {}
            }
        }
        assert!(part_falls_before_norm);
    }

    #[test]
    fn playback_overflow_music_legacy_boundary_921_922_and_fx_reservation() {
        use MusicHudItem::*;
        let metrics =
            MusicHudRowMetrics::new("0:15 / 2:36".into(), 80.0, "0:15".into(), 32.0, false);
        let hud = |width| {
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, MUSIC_HUD_HEIGHT))
        };
        assert!(music_hud_legacy_playback_layout(hud(921.0), &metrics).is_none());
        let wide = music_hud_row_layout(hud(922.0), metrics.clone());
        assert_eq!(
            wide.rects,
            music_hud_legacy_playback_layout(hud(922.0), &metrics)
                .unwrap()
                .rects
        );
        assert!(wide.hidden.is_empty() && wide.rects[More as usize].is_none());
        let compact = music_hud_row_layout(hud(921.0), metrics.clone());
        assert!(compact.hidden.is_empty() && compact.rects[More as usize].is_none());
        assert_eq!(compact.rects[Loop as usize].unwrap().left(), 82.0);
        assert_eq!(wide.rects[Loop as usize].unwrap().left(), 90.0);
        let narrow = music_hud_row_layout(hud(912.0), metrics);
        assert!(narrow.rects[More as usize].is_some());
        assert!(narrow.hidden.contains(&Fx));
        // When more items fall, the panel still uses bar order: Norm, Part, FX, Volume.
        let narrow = music_hud_row_layout(
            hud(360.0),
            MusicHudRowMetrics::new("0:15 / 2:36".into(), 80.0, "0:15".into(), 32.0, false),
        );
        let indices: Vec<_> = music_overflow_layout(&narrow, hud(360.0), hud(360.0))
            .unwrap()
            .items
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        let at = |item| indices.iter().position(|i| *i == item as usize).unwrap();
        assert!(at(Norm) < at(Part) && at(Part) < at(Fx) && at(Fx) < at(Volume));
    }

    #[test]
    fn stem_1406_part_music_preserves_previous_drop_boundaries() {
        use MusicHudItem::*;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut failures = Vec::new();
        let output = ctx.run_ui(Default::default(), |ui| {
            let chrome = music_hud_snapshot_chrome();
            let tracks = music_hud_multitrack_fixture_rows();
            for rows in [&[][..], &tracks[..]] {
                let metrics = measure_music_hud_row(ui, &chrome, rows);
                let mut previous = metrics.clone();
                previous.widths[Part as usize] = None;
                previous.widths[Norm as usize] = Some(
                    ui.painter()
                        .layout_no_wrap(
                            "Norm".into(),
                            crate::ui_fonts::hud_text_font(11.0),
                            egui::Color32::WHITE,
                        )
                        .size()
                        .x
                        .max(28.0),
                );
                let layout = |width: i32, metrics| {
                    music_hud_row_layout(
                        egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width.max(1) as f32, MUSIC_HUD_HEIGHT),
                        ),
                        metrics,
                    )
                };
                for width in 1..=2000 {
                    let old = layout(width, previous.clone());
                    let new = layout(width, metrics.clone());
                    let narrower = layout(width - 36, previous.clone());
                    for item in MUSIC_HUD_ITEMS {
                        if !matches!(item, Part | More)
                            && !old.hidden.contains(&item)
                            && new.hidden.contains(&item)
                            && (old.rects[More as usize].is_some()
                                || new.rects[More as usize].is_none()
                                || item != Fx
                                || !narrower.hidden.contains(&item))
                        {
                            failures
                                .push(format!("tracks={} width={width} item={item:?}", rows.len()));
                        }
                    }
                }
            }
        });
        crate::egui_output::discard_headless_output(output);
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn playback_overflow_music_more_legacy_and_reserved_width_sweep() {
        use MusicHudItem::*;
        let order = [
            Part, Fx, Limiter, Db, Speed, Norm, Continuous, AbRepeat, Loop, Volume, NextMarker,
            PrevMarker, Start,
        ];
        let metrics =
            MusicHudRowMetrics::new("0:05 / 0:30".into(), 132.0, "0:05".into(), 42.0, true);
        let old_hidden = |width: f32| {
            let available = (width - 2.0 * 10.0_f32.min(width * 0.1)).max(0.0);
            let core = 4.0 + usize::from(metrics.widths[Track as usize].is_some()) as f32;
            let gap = 8.0_f32.min(available / (core + 1.0));
            let mut slots = metrics.widths;
            let total = |slots: &[Option<f32>; 20]| {
                slots.iter().flatten().sum::<f32>()
                    + gap * slots.iter().flatten().count().saturating_sub(1) as f32
            };
            for item in order {
                if total(&slots) <= available {
                    break;
                }
                slots[item as usize] = None;
            }
            let short = total(&slots) > available;
            if short {
                slots[Time as usize] = Some(metrics.short_width);
            }
            if total(&slots) > available {
                slots[Time as usize] = None;
            }
            std::array::from_fn::<_, 20, _>(|i| {
                metrics.widths[i].is_some() && (slots[i].is_none() || i == Time as usize && short)
            })
        };
        let mut previous = [false; 20];
        for width in 1..=2000 {
            let hud = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width as f32, MUSIC_HUD_HEIGHT),
            );
            let layout = music_hud_row_layout_reserved(hud, metrics.clone(), false);
            assert_eq!(layout.full_time, "0:05 / 0:30");
            if layout.time_text != layout.full_time {
                assert!(layout.hidden.contains(&Time));
            }
            assert_eq!(
                layout.rects[More as usize].is_some(),
                layout
                    .hidden
                    .iter()
                    .any(|i| !matches!(i, Db | Limiter | Time)),
                "More at {width}"
            );
            for (i, rect) in layout.rects.iter().enumerate() {
                if i != More as usize {
                    assert!(
                        !previous[i] || rect.is_some(),
                        "lost item on growing at {width}"
                    );
                }
                if let Some(rect) = rect {
                    for other in layout.rects[..i].iter().flatten() {
                        assert!(!rect.intersect(*other).is_positive(), "overlap at {width}");
                    }
                }
            }
            previous = layout.rects.map(|r| r.is_some());
            if let Some(legacy) = music_hud_legacy_playback_layout(hud, &metrics) {
                assert_eq!(layout.rects, legacy.rects);
                assert_eq!(layout.time_text, legacy.time_text);
            }
            let actual = std::array::from_fn::<_, 20, _>(|i| {
                layout.hidden.iter().any(|item| *item as usize == i)
            });
            let max_shift = if layout.rects[More as usize].is_some() {
                36
            } else {
                0
            };
            assert!(
                (0..=max_shift)
                    .any(|shift| old_hidden((width as f32 - shift as f32).max(0.0)) == actual),
                "More exceeded 36pt reservation at {width}: {actual:?}"
            );
            if layout.rects[Loop as usize].is_none() {
                assert!(layout.rects[AbRepeat as usize].is_none());
            }
            if layout.rects[AbRepeat as usize].is_none() {
                assert!(layout.rects[Continuous as usize].is_none());
            }
        }
    }

    #[test]
    fn playback_overflow_music_current_frame_ownership_resize_and_source_reset() {
        let mut app = crate::app::setup_app_for_test();
        app.fullscreen_idx = Some(0);
        app.settings.audio_normalize_enabled = false;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut old_speed = None;
        for width in [1400.0, 360.0, 1400.0] {
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 540.0));
            let hud = egui::Rect::from_min_max(egui::pos2(0.0, 540.0 - MUSIC_HUD_HEIGHT), full.max);
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(full),
                    events: old_speed
                        .map(|r: egui::Rect| egui::Event::PointerMoved(r.center()))
                        .into_iter()
                        .collect(),
                    ..Default::default()
                },
                |ui| {
                    app.prepare_music_hud_for_wheel(ui, full, hud, 0);
                    let prepared = app.music_hud_runtime.frame.as_ref().unwrap();
                    let expected = prepared.layout.rects[MusicHudItem::Speed as usize];
                    assert_eq!(
                        app.music_speed_owns_wheel(&ctx, egui::Modifiers::NONE),
                        old_speed
                            .is_some_and(|r| expected.is_some_and(|now| now.contains(r.center())))
                    );
                    for modifiers in [
                        egui::Modifiers::ALT,
                        egui::Modifiers::CTRL,
                        egui::Modifiers::SHIFT,
                    ] {
                        assert!(!app.music_speed_owns_wheel(&ctx, modifiers));
                    }
                    if width == 360.0 {
                        assert!(
                            expected.is_none(),
                            "use this frame's compact layout before normal wheel"
                        );
                        assert!(prepared.panel.is_some());
                    } else {
                        old_speed = expected;
                    }
                },
            );
            crate::egui_output::discard_headless_output(output);
        }
        app.music_playback_popup =
            PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Bar);
        let output = ctx.run_ui(Default::default(), |ui| {
            let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 540.0));
            let hud = egui::Rect::from_min_size(
                egui::pos2(0.0, 540.0 - MUSIC_HUD_HEIGHT),
                egui::vec2(360.0, MUSIC_HUD_HEIGHT),
            );
            app.prepare_music_hud_for_wheel(ui, full, hud, 0);
            assert_eq!(app.music_playback_popup, PlaybackPopup::Closed);
        });
        crate::egui_output::discard_headless_output(output);
        app.music_playback_popup =
            PlaybackPopup::child(PlaybackChildKind::Speed, MusicControlPlace::Panel);
        app.music_speed_wheel_remainder = WheelRemainder::Speed(0.75);
        app.music_hud_runtime.source = Some(std::path::PathBuf::from("old.flac"));
        let output = ctx.run_ui(Default::default(), |ui| {
            let full = ui.max_rect();
            let hud = egui::Rect::from_min_max(
                egui::pos2(full.left(), full.bottom() - MUSIC_HUD_HEIGHT),
                full.max,
            );
            app.prepare_music_hud_for_wheel(ui, full, hud, 0);
        });
        crate::egui_output::discard_headless_output(output);
        assert_eq!(app.music_playback_popup, PlaybackPopup::Closed);
        assert_eq!(app.music_speed_wheel_remainder, WheelRemainder::None);
    }

    #[test]
    fn norm_secondary_1377_music_matches_speed_without_changing_normalize_or_popup() {
        use crate::ring_shortcut::{RightDragContext, RightDragMode, ViewerShortRightClickAction};
        use crate::ui_fullscreen::side_panel_secondary_input_tests::{
            frame_with_seek_panel, right,
        };

        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 800.0));
        let hud = egui::Rect::from_min_max(
            egui::pos2(full.left(), full.bottom() - MUSIC_HUD_HEIGHT),
            full.max,
        );
        for enabled in [false, true] {
            for initial_popup in [
                PlaybackPopup::Closed,
                PlaybackPopup::child(PlaybackChildKind::Norm, MusicControlPlace::Bar),
            ] {
                for short_action in [
                    ViewerShortRightClickAction::ContextMenu,
                    ViewerShortRightClickAction::CloseFullscreen,
                ] {
                    let mut destinations = Vec::new();
                    for item in [MusicHudItem::Norm, MusicHudItem::Speed] {
                        let mut app = crate::app::setup_app_for_test();
                        let path = app.tmp.path().join("1377.flac");
                        app.items = vec![GridItem::Audio(path)];
                        app.fullscreen_idx = Some(0);
                        app.settings.audio_normalize_enabled = enabled;
                        let boost_level = app.settings.audio_normalize_boost_level;
                        assert!(!app.fullscreen_seek_overlay_allowed(0, false));
                        app.music_playback_popup = initial_popup;
                        app.settings.ring_shortcuts.set_right_drag_mode(
                            RightDragContext::VideoFullscreen,
                            RightDragMode::Disabled,
                        );
                        app.settings
                            .ring_shortcuts
                            .set_viewer_short_right_click_action(
                                RightDragContext::VideoFullscreen,
                                short_action.clone(),
                            );
                        let ctx = egui::Context::default();
                        crate::ui_fonts::configure_fonts(&ctx);
                        let mut pos = egui::Pos2::ZERO;
                        let mut release_destination = None;
                        for step in 0..6 {
                            let events = match step {
                                4 => vec![egui::Event::PointerMoved(pos), right(pos, true)],
                                5 => vec![right(pos, false)],
                                _ => Vec::new(),
                            };
                            let (facts, output) = frame_with_seek_panel(
                                &mut app,
                                &ctx,
                                step as f64 / 60.0,
                                events,
                                full,
                                hud,
                                // Audio has no interactive still-image seek overlay.
                                false,
                                true,
                                |app, ui| {
                                    app.prepare_music_hud_for_wheel(ui, full, hud, 0);
                                    let prepared = app.music_hud_runtime.frame.as_ref().unwrap();
                                    pos = prepared.layout.rects[item as usize].unwrap().center();
                                    let mut chrome = app.active_music_chrome_view_state(
                                        0,
                                        String::new(),
                                        0.0,
                                        0.0,
                                        false,
                                        false,
                                    );
                                    chrome.normalize_ui_state = if enabled {
                                        crate::video::normalize_types::NormalizeUiState::OnApplied {
                                            gain_db: -1.0,
                                        }
                                    } else {
                                        crate::video::normalize_types::NormalizeUiState::Off
                                    };
                                    app.draw_music_bottom_hud(
                                        ui,
                                        hud,
                                        0,
                                        &chrome,
                                        true,
                                        MusicHudPresentation::Interactive,
                                    );
                                },
                            );
                            crate::egui_output::discard_headless_output(output);
                            assert_eq!(app.settings.audio_normalize_enabled, enabled);
                            assert_eq!(app.settings.audio_normalize_boost_level, boost_level);
                            assert_eq!(app.music_playback_popup, initial_popup);
                            if step == 5 {
                                assert_eq!(facts.egui_click_at, Some(pos));
                                release_destination = Some((
                                    facts.short_tap_at == Some(pos),
                                    facts.close_requested,
                                    facts.continued,
                                    app.fs_context_menu_idx == Some(0),
                                ));
                            }
                        }
                        destinations.push(release_destination.unwrap());
                    }
                    assert_eq!(destinations[0], destinations[1]);
                    let expected = match short_action {
                        ViewerShortRightClickAction::ContextMenu => (true, false, true, true),
                        ViewerShortRightClickAction::CloseFullscreen => (true, true, false, false),
                        _ => unreachable!(),
                    };
                    assert_eq!(destinations[0], expected);
                }
            }
        }
    }

    #[test]
    fn norm_popup_1377_suspended_music_child_does_not_follow_source_change() {
        let mut app = crate::app::setup_app_for_test();
        let old = std::path::PathBuf::from("old.flac");
        let new = std::path::PathBuf::from("new.flac");
        app.items = vec![GridItem::Audio(old.clone()), GridItem::Audio(new)];
        app.fullscreen_idx = Some(0);
        app.music_hud_runtime.source = Some(old);
        for place in [MusicControlPlace::Bar, MusicControlPlace::Panel] {
            app.fullscreen_idx = Some(0);
            app.music_hud_runtime.source = app.fs_music_source_for_idx(0);
            app.music_playback_popup = PlaybackPopup::child(PlaybackChildKind::Norm, place);
            app.suspend_music_playback_controls();
            assert_eq!(
                app.music_playback_popup,
                PlaybackPopup::child(PlaybackChildKind::Norm, place)
            );
            app.fullscreen_idx = Some(1);
            let ctx = egui::Context::default();
            let output = ctx.run_ui(Default::default(), |ui| {
                let full = ui.max_rect();
                let hud = egui::Rect::from_min_max(
                    egui::pos2(full.left(), full.bottom() - MUSIC_HUD_HEIGHT),
                    full.max,
                );
                app.prepare_music_hud_for_wheel(ui, full, hud, 1);
            });
            crate::egui_output::discard_headless_output(output);
            assert_eq!(app.music_playback_popup, PlaybackPopup::Closed);
        }
    }

    #[test]
    fn playback_speed_music_raw_line_and_point_order_remainder_and_modifiers() {
        for unit in [egui::MouseWheelUnit::Line, egui::MouseWheelUnit::Point] {
            let ctx = egui::Context::default();
            let points = ctx.options(|o| o.input_options.line_scroll_speed);
            let scale = if unit == egui::MouseWheelUnit::Line {
                1.0
            } else {
                points
            };
            let rect = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(60.0, 28.0));
            let mut remainder = WheelRemainder::None;
            let mut speed = 3.0;
            // At the upper endpoint, +2 then -1 must finish at 2.75, not 3.0.
            for (inside, deltas, modifier, expected, expected_remainder, left) in [
                (true, vec![2.0, -1.0], egui::Modifiers::NONE, 2.75, 0.0, 0),
                (true, vec![0.25, 0.25], egui::Modifiers::NONE, 2.75, 0.5, 0),
                (true, vec![0.5], egui::Modifiers::NONE, 3.0, 0.0, 0),
                (
                    true,
                    vec![0.75, -0.25],
                    egui::Modifiers::NONE,
                    3.0,
                    -0.25,
                    0,
                ),
                (false, vec![], egui::Modifiers::NONE, 3.0, 0.0, 0),
                (true, vec![-0.75], egui::Modifiers::NONE, 3.0, -0.75, 0),
                (true, vec![-0.25], egui::Modifiers::NONE, 2.75, 0.0, 0),
                (true, vec![1.0], egui::Modifiers::ALT, 2.75, 0.0, 1),
                (true, vec![1.0], egui::Modifiers::CTRL, 2.75, 0.0, 1),
                (true, vec![1.0], egui::Modifiers::SHIFT, 2.75, 0.0, 1),
                (true, vec![-20.0], egui::Modifiers::NONE, 0.5, 0.0, 0),
                (true, vec![-1.0], egui::Modifiers::NONE, 0.5, 0.0, 0),
                (true, vec![1.0], egui::Modifiers::NONE, 0.75, 0.0, 0),
            ] {
                let mut events = vec![egui::Event::PointerMoved(if inside {
                    rect.center()
                } else {
                    egui::pos2(100.0, 100.0)
                })];
                events.extend(deltas.into_iter().map(|d| egui::Event::MouseWheel {
                    unit,
                    delta: egui::vec2(0.0, d * scale),
                    modifiers: modifier,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                }));
                let output = ctx.run_ui(
                    egui::RawInput {
                        events,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(300.0, 200.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        if let Some(next) = music_speed_wheel(ui, rect, speed, &mut remainder) {
                            speed = next;
                        }
                        assert_eq!(
                            ui.ctx().input(|i| i
                                .events
                                .iter()
                                .filter(|e| matches!(e, egui::Event::MouseWheel { .. }))
                                .count()),
                            left
                        );
                    },
                );
                crate::egui_output::discard_headless_output(output);
                assert_eq!(speed, expected);
                let actual = match remainder {
                    WheelRemainder::Speed(value) => value / 120.0,
                    WheelRemainder::None => 0.0,
                    WheelRemainder::Seek(_) => panic!("speed must own its fraction"),
                };
                assert!((actual - expected_remainder).abs() < 1e-5);
            }
        }
    }
}

#[cfg(all(test, windows))]
#[test]
fn left_panel_lock_music_normalize_box_uses_content_rect_only() {
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 840.0));
    for (left, right) in [(0.0, 0.0), (292.0, 0.0), (0.0, 430.0), (292.0, 430.0)] {
        let content = egui::Rect::from_min_max(
            full.min + egui::vec2(left, 60.0),
            full.max - egui::vec2(right, 100.0),
        );
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(full),
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE)
                        .show(root, |ui| {
                            draw_music_normalize_progress(
                                ui,
                                ctx,
                                full,
                                content,
                                0,
                                [egui::Rect::NOTHING; 2],
                                &Default::default(),
                            );
                        });
                })
            },
        );
        let panel = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r)
                    if r.fill == egui::Color32::from_rgba_unmultiplied(34, 34, 40, 236) =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("actual modal box");
        assert!(content.contains_rect(panel));
        assert_eq!(
            panel.center(),
            egui::pos2(content.center().x, full.center().y)
        );
        if left == 0.0 && right == 0.0 {
            assert_eq!(
                panel,
                egui::Rect::from_center_size(full.center(), egui::vec2(420.0, 110.0))
            );
        }
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.rect == full && r.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120))));
        crate::egui_output::discard_headless_output(output);
    }
}

#[cfg(all(test, windows))]
mod seekbar_wheel_music_tests {
    use super::*;

    fn wheel(lines: f32, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, lines),
            modifiers,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run(
        app: &mut App,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        scale: f32,
        inner_known: bool,
        enabled: bool,
        front: bool,
        mut configure: impl FnMut(&mut App),
    ) -> (Vec<(i32, i32)>, usize) {
        crate::ui_fullscreen::install_fs_navigator_input_tracking(ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(301.0, 200.0));
        let hud = egui::Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(301.0, 100.0));
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            events,
            ..Default::default()
        };
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.native_pixels_per_point = Some(scale);
        viewport.inner_rect = inner_known.then(|| screen.translate(egui::vec2(-200.0, -100.0)));
        let mut remaining = 0;
        let (_, commands) = crate::seekbar_wheel::with_test_cursor(
            ((-100.0 * scale) as i32, (11.0 * scale) as i32),
            || {
                let output = ctx.run_ui(input, |ui| {
                    app.prepare_music_hud_for_wheel(ui, screen, hud, 0);
                    // No media decoder or OS window is needed to exercise the
                    // actual raw owner. Unknown-duration behavior is checked below.
                    app.music_hud_runtime.frame.as_mut().unwrap().seek_enabled = enabled;
                    configure(app);
                    app.consume_music_seek_wheel(ui, front);
                    remaining = ctx.input(|i| {
                        i.events
                            .iter()
                            .filter(|e| matches!(e, egui::Event::MouseWheel { .. }))
                            .count()
                    });
                });
                crate::egui_output::discard_headless_output(output);
            },
        );
        (commands, remaining)
    }

    #[test]
    fn seekbar_wheel_music_default_down_moves_right() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        assert!(app.settings.ring_shortcuts.seekbar_wheel_reverse);
        let (moves, remaining) = run(
            &mut app,
            &ctx,
            at_seek(vec![wheel(-1.0, egui::Modifiers::NONE)]),
            1.0,
            true,
            true,
            false,
            |_| {},
        );
        assert_eq!(moves, vec![(-95, 11)]);
        assert_eq!(remaining, 0);
    }

    #[test]
    fn seekbar_wheel_music_never_seeks_or_requests_centering() {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("wheel-center.flac");
        app.items = vec![GridItem::Audio(path.clone())];
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
        player.set_duration_for_test(600.0);
        player.set_position_for_test(50.0);
        let serial = player.current_seek_serial();
        let initial_moves = player.playback_moves();
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        for pending in [false, true] {
            app.music_timeline_reanchor_playhead_once = pending;
            let (moves, remaining) = run(
                &mut app,
                &ctx,
                at_seek(vec![wheel(1.0, egui::Modifiers::NONE)]),
                1.0,
                true,
                true,
                false,
                |_| {},
            );
            assert!(!moves.is_empty());
            assert_eq!(remaining, 0);
            assert_eq!(app.music_timeline_reanchor_playhead_once, pending);
            let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
                panic!()
            };
            assert_eq!(player.current_seek_serial(), serial);
            assert_eq!(player.playback_moves(), initial_moves);
            assert_eq!(player.user_seek_base_secs(), 50.0);
        }
    }

    fn at_seek(events: Vec<egui::Event>) -> Vec<egui::Event> {
        std::iter::once(egui::Event::PointerMoved(egui::pos2(100.0, 111.0)))
            .chain(events)
            .collect()
    }

    #[test]
    fn seekbar_wheel_music_modifiers_order_physical_pixels_and_edges() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for reverse in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                app.settings.ring_shortcuts.seekbar_wheel_reverse = reverse;
                app.settings.ring_shortcuts.seekbar_wheel_pixels = 5;
                let mut events = Vec::new();
                let mut expected_steps = Vec::new();
                for bits in 0..8 {
                    let modifiers = egui::Modifiers {
                        shift: bits & 1 != 0,
                        ctrl: bits & 2 != 0,
                        alt: bits & 4 != 0,
                        ..Default::default()
                    };
                    events.push(wheel(1.0, modifiers));
                    expected_steps.push(if modifiers.ctrl {
                        1
                    } else if modifiers.shift {
                        10
                    } else {
                        5
                    });
                }
                let (commands, remaining) = run(
                    &mut app,
                    &ctx,
                    at_seek(events),
                    scale,
                    true,
                    true,
                    false,
                    |_| {},
                );
                assert_eq!(
                    remaining, 0,
                    "all modifiers must be owned before normal wheel"
                );
                let mut x = (-100.0 * scale) as i32;
                let y = (11.0 * scale) as i32;
                let expected = expected_steps
                    .into_iter()
                    .map(|step| {
                        x += if reverse { -step } else { step };
                        (x, y)
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    commands, expected,
                    "each raw event moves from the preceding cursor position"
                );
                let (commands, remaining) = run(
                    &mut app,
                    &ctx,
                    at_seek(vec![
                        wheel(1000.0, egui::Modifiers::NONE),
                        wheel(1.0, egui::Modifiers::SHIFT),
                    ]),
                    scale,
                    true,
                    true,
                    false,
                    |_| {},
                );
                assert_eq!(remaining, 0);
                let last = commands.last().unwrap().0;
                let left = ((10.0 - 200.0) * scale).ceil() as i32;
                let right = ((291.0 - 200.0) * scale).floor() as i32;
                assert_eq!(last, if reverse { left } else { right });
            }
        }
    }

    #[test]
    fn seekbar_wheel_music_front_scope_duration_and_origin() {
        for case in 0..8 {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            app.music_speed_wheel_remainder = WheelRemainder::Seek(-60.0);
            let events = if case == 7 {
                vec![
                    egui::Event::PointerMoved(egui::pos2(100.0, 50.0)),
                    wheel(1.0, egui::Modifiers::CTRL),
                ]
            } else {
                at_seek(vec![wheel(1.0, egui::Modifiers::CTRL)])
            };
            let (commands, remaining) = run(
                &mut app,
                &ctx,
                events,
                1.0,
                case != 6,
                case != 0,
                case == 1,
                |app| {
                    let frame = app.music_hud_runtime.frame.as_mut().unwrap();
                    match case {
                        2 => frame.pass = u64::MAX,
                        3 => frame.viewport = egui::ViewportId::from_hash_of("other_music_window"),
                        4 => {
                            app.music_playback_popup = PlaybackPopup::child(
                                PlaybackChildKind::Speed,
                                MusicControlPlace::Bar,
                            )
                        }
                        5 => app.music_playback_popup = PlaybackPopup::Overflow,
                        _ => {}
                    }
                },
            );
            assert!(commands.is_empty(), "case {case}");
            assert_eq!(
                remaining,
                usize::from(case != 6),
                "missing origin still claims wheel: case {case}"
            );
            assert_eq!(app.music_speed_wheel_remainder, WheelRemainder::None);
        }
    }

    #[test]
    fn seekbar_wheel_music_fractions_speed_switch_and_contact() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        app.settings.ring_shortcuts.seekbar_wheel_pixels = 5;
        app.music_speed_wheel_remainder = WheelRemainder::Speed(90.0);
        let (commands, remaining) = run(
            &mut app,
            &ctx,
            at_seek(vec![
                wheel(0.1, egui::Modifiers::NONE),
                wheel(0.1, egui::Modifiers::NONE),
                wheel(0.1, egui::Modifiers::NONE),
                wheel(-0.1, egui::Modifiers::NONE),
            ]),
            1.0,
            true,
            true,
            false,
            |_| {},
        );
        assert_eq!(commands, vec![(-101, 11)]);
        assert_eq!(remaining, 0);
        assert_eq!(app.music_speed_wheel_remainder, WheelRemainder::Seek(60.0));
        // Drawing speed controls while seek owns its fraction must preserve it.
        clear_music_speed_remainder(&mut app.music_speed_wheel_remainder);
        assert_eq!(app.music_speed_wheel_remainder, WheelRemainder::Seek(60.0));
        for button in [
            egui::PointerButton::Primary,
            egui::PointerButton::Secondary,
            egui::PointerButton::Middle,
            egui::PointerButton::Extra1,
            egui::PointerButton::Extra2,
        ] {
            app.close_music_playback_controls();
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let press = |pressed| egui::Event::PointerButton {
                pos: egui::pos2(100.0, 111.0),
                button,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            let (commands, remaining) = run(
                &mut app,
                &ctx,
                at_seek(vec![
                    press(true),
                    wheel(1.0, egui::Modifiers::NONE),
                    press(false),
                    wheel(1.0, egui::Modifiers::NONE),
                ]),
                1.0,
                true,
                true,
                false,
                |_| {},
            );
            assert_eq!(commands, vec![(-105, 11)]);
            assert_eq!(remaining, 0);
        }
        app.close_music_playback_controls();
        let press_ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&press_ctx);
        let (commands, remaining) = run(
            &mut app,
            &press_ctx,
            at_seek(vec![
                wheel(1.0, egui::Modifiers::NONE),
                egui::Event::PointerButton {
                    pos: egui::pos2(100.0, 111.0),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ]),
            1.0,
            true,
            true,
            false,
            |_| {},
        );
        assert!(
            commands.is_empty(),
            "a later press is already down when egui handles the wheel"
        );
        assert_eq!(remaining, 0);
        app.close_music_playback_controls();
        let touch = egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(1),
            phase: egui::TouchPhase::Start,
            pos: egui::pos2(100.0, 111.0),
            force: None,
        };
        let (commands, remaining) = run(
            &mut app,
            &ctx,
            at_seek(vec![touch, wheel(1.0, egui::Modifiers::NONE)]),
            1.0,
            true,
            true,
            false,
            |_| {},
        );
        assert!(commands.is_empty());
        assert_eq!(remaining, 0);
    }
    #[test]
    fn seekbar_wheel_music_uses_each_events_pointer_position() {
        let inside = egui::pos2(100.0, 111.0);
        let outside = egui::pos2(100.0, 50.0);
        for (events, count, remaining) in [
            (
                vec![
                    egui::Event::PointerMoved(inside),
                    wheel(1.0, egui::Modifiers::NONE),
                    egui::Event::PointerMoved(outside),
                ],
                1,
                0,
            ),
            (
                vec![
                    egui::Event::PointerMoved(outside),
                    wheel(1.0, egui::Modifiers::NONE),
                    egui::Event::PointerMoved(inside),
                ],
                0,
                1,
            ),
            (
                vec![
                    egui::Event::PointerMoved(inside),
                    egui::Event::PointerGone,
                    wheel(1.0, egui::Modifiers::NONE),
                    egui::Event::PointerMoved(inside),
                ],
                0,
                1,
            ),
            (
                vec![
                    egui::Event::PointerMoved(outside),
                    egui::Event::PointerButton {
                        pos: outside,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: inside,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                    wheel(1.0, egui::Modifiers::NONE),
                ],
                1,
                0,
            ),
        ] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let (commands, left) = run(&mut app, &ctx, events, 1.0, true, true, false, |_| {});
            assert_eq!(commands.len(), count);
            assert_eq!(left, remaining);
        }
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        // The first wheel in a frame belongs to the preceding frame's pointer,
        // even if the final event moves out or removes the pointer entirely.
        run(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(inside)],
            1.0,
            true,
            true,
            false,
            |_| {},
        );
        let (commands, left) = run(
            &mut app,
            &ctx,
            vec![wheel(1.0, egui::Modifiers::NONE), egui::Event::PointerGone],
            1.0,
            true,
            true,
            false,
            |_| {},
        );
        assert_eq!(commands.len(), 1);
        assert_eq!(left, 0);
        let (commands, left) = run(
            &mut app,
            &ctx,
            vec![
                wheel(1.0, egui::Modifiers::NONE),
                egui::Event::PointerMoved(inside),
            ],
            1.0,
            true,
            true,
            false,
            |_| {},
        );
        assert!(commands.is_empty());
        assert_eq!(left, 1);
    }

    #[test]
    fn seekbar_wheel_music_delivers_later_waveform_wheel_exactly_once() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
        let hud = egui::Rect::from_min_size(egui::pos2(0.0, 100.0), egui::vec2(640.0, 100.0));
        let later = wheel(-20.0, egui::Modifiers::NONE);
        let mut total_scroll = 0.0;
        let expected = -20.0 * ctx.options(|o| o.input_options.line_scroll_speed);
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(0.0),
            events: vec![
                egui::Event::PointerMoved(egui::pos2(100.0, 111.0)),
                wheel(1.0, egui::Modifiers::NONE),
                egui::Event::PointerMoved(egui::pos2(100.0, 50.0)),
                later.clone(),
            ],
            ..Default::default()
        };
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.inner_rect = Some(screen);
        viewport.native_pixels_per_point = Some(1.0);
        let (_, moves) = crate::seekbar_wheel::with_test_cursor((100, 111), || {
            let output = ctx.run_ui(input, |ui| {
                app.prepare_music_hud_for_wheel(ui, screen, hud, 0);
                app.music_hud_runtime.frame.as_mut().unwrap().seek_enabled = true;
                app.consume_music_seek_wheel(ui, false);
                let options = ctx.options(|o| o.input_options);
                ctx.input(|i| {
                    let events = i
                        .events
                        .iter()
                        .filter(|e| matches!(e, egui::Event::MouseWheel { .. }))
                        .collect::<Vec<_>>();
                    assert_eq!(events, vec![&later]);
                    let remaining = crate::wheel_input::remaining_wheel_inputs(i, options);
                    assert_eq!(remaining.len(), 1);
                    assert_eq!(remaining[0].delta.y, expected);
                    total_scroll += i.smooth_scroll_delta.y;
                });
            });
            crate::egui_output::discard_headless_output(output);
        });
        assert_eq!(moves, vec![(95, 111)]);
        // Count the current pass and twelve idle passes: retaining the smoothing
        // tail double-counts the rebuilt delta, while clearing the current delta loses it.
        for frame in 1..=12 {
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    time: Some(f64::from(frame) / 60.0),
                    ..Default::default()
                },
                |ui| {
                    total_scroll += ui.input(|i| i.smooth_scroll_delta.y);
                },
            );
            crate::egui_output::discard_headless_output(output);
        }
        assert!(
            (total_scroll - expected).abs() < 0.001,
            "expected {expected}, received {total_scroll}"
        );
    }

    #[test]
    fn seekbar_wheel_music_leaving_and_returning_discards_fraction_in_order() {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        app.settings.ring_shortcuts.seekbar_wheel_pixels = 5;
        let inside = egui::pos2(100.0, 111.0);
        for leave in [
            egui::Event::PointerMoved(egui::pos2(100.0, 50.0)),
            egui::Event::PointerGone,
        ] {
            let (commands, left) = run(
                &mut app,
                &ctx,
                vec![
                    egui::Event::PointerMoved(inside),
                    wheel(0.1, egui::Modifiers::NONE),
                    leave,
                    egui::Event::PointerMoved(inside),
                    wheel(0.1, egui::Modifiers::NONE),
                ],
                1.0,
                true,
                true,
                false,
                |_| {},
            );
            assert!(commands.is_empty());
            assert_eq!(left, 0);
            assert_eq!(app.music_speed_wheel_remainder, WheelRemainder::Seek(-60.0));
            app.music_speed_wheel_remainder = WheelRemainder::None;
        }
    }
}

#[cfg(all(test, windows))]
mod music_timeline_center_tests {
    use super::*;

    fn fixture(ready: bool) -> crate::app::AppTestEnvForTest {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("center.flac");
        app.items = vec![GridItem::Audio(path.clone())];
        app.fullscreen_idx = Some(0);
        let mut player = if ready {
            crate::video::VideoPlayer::stream_ready_disconnected_for_test(path)
        } else {
            crate::video::VideoPlayer::disconnected_for_test(path, 50.0)
        };
        player.set_position_for_test(50.0);
        // The unready player has no metadata at all, as before the stream opens.
        if ready {
            player.set_duration_for_test(600.0);
        }
        app.fs_cache.insert(
            0,
            FsCacheEntry::Video {
                player: Box::new(player),
                load_seq: 0,
            },
        );
        if ready {
            let FsCacheEntry::Video { player, load_seq } = app.fs_cache.get(&0).unwrap() else {
                panic!()
            };
            app.music_analysis_source = Some(crate::app::MusicAnalysisSource {
                owner_context_id: app.projected_viewer_context_id_for_test(),
                fs_idx: 0,
                player_addr: player.as_ref() as *const crate::video::VideoPlayer as usize,
                load_seq: *load_seq,
                path: player.path().clone(),
                stream_index: player.applied_audio_stream_index().unwrap(),
            });
        }
        app
    }

    fn sample(app: &App) -> (crate::video::playback_moves::PlaybackMoves, Option<f32>) {
        let (moves, offset) = app
            .music_timeline_center_sample(0, 600.0, 30.0, 300.0)
            .unwrap();
        (moves.unwrap(), offset)
    }

    fn consume(app: &mut App) {
        let (moves, _) = sample(app);
        app.music_timeline_consume_sample(0, Some(moves));
    }

    #[test]
    fn music_timeline_unknown_player_duration_uses_analysis_duration_for_seek_and_row_length() {
        let mut app = fixture(true);
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() else {
            panic!()
        };
        player.set_duration_for_test(0.0);
        app.music_seek_to(0, 420.0);
        assert_eq!(
            sample(&app).1,
            crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
                420.0, 600.0, 30.0, 300.0
            )
        );
        consume(&mut app);
        app.music_timeline_reanchor_playhead_once = true;
        let row = app
            .music_timeline_center_sample(0, 600.0, 15.0, 300.0)
            .unwrap();
        assert_eq!(
            row.1,
            crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
                420.0, 600.0, 15.0, 300.0
            )
        );
    }

    #[test]
    fn music_timeline_row_length_without_metadata_preserves_baseline_reanchor() {
        let mut app = fixture(false);
        app.music_timeline_reanchor_playhead_once = true;
        let (moves, offset) = app
            .music_timeline_center_sample(0, 600.0, 15.0, 300.0)
            .unwrap();
        assert_eq!(moves, None);
        assert_eq!(
            offset,
            crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
                50.0, 600.0, 15.0, 300.0
            )
        );
        app.music_timeline_consume_sample(0, moves);
        assert!(!app.music_timeline_reanchor_playhead_once);
        assert!(
            app.music_timeline_center_sample(0, 600.0, 15.0, 300.0)
                .is_none()
        );
    }

    #[test]
    fn music_timeline_pending_seek_cancellation_centers_actual_position() {
        let mut app = fixture(true);
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            panic!()
        };
        player.set_playing(false);
        player.seek(
            120.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        player.seek(
            420.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        assert_eq!(player.marker_selection_position_secs(), 420.0);
        let before_cancel = player.playback_moves();
        player.set_playing(false);
        assert_eq!(
            player.playback_moves().moves,
            before_cancel.moves.wrapping_add(1)
        );
        assert_eq!(player.marker_selection_position_secs(), 120.0);
        assert_eq!(
            sample(&app).1,
            crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
                120.0, 600.0, 30.0, 300.0
            )
        );
        consume(&mut app);
        assert_eq!(sample(&app).1, None);
    }

    #[test]
    fn music_timeline_move_counters_center_clamped_request_once() {
        let mut app = fixture(true);
        for (request, expected) in [(400.0, 400.0), (-4.0, 0.0), (999.0, 599.9)] {
            app.music_seek_to(0, request);
            let expected_offset =
                crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
                    expected, 600.0, 30.0, 300.0,
                )
                .unwrap();
            assert_eq!(sample(&app).1, Some(expected_offset));
            consume(&mut app);
            assert_eq!(sample(&app).1, None);
        }
    }

    #[test]
    fn music_timeline_move_counters_accumulate_relative_seeks() {
        let mut app = fixture(true);
        app.music_seek_relative(0, 100.0);
        app.music_seek_relative(0, 100.0);
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            panic!()
        };
        assert_eq!(player.marker_selection_position_secs(), 250.0);
        assert_eq!(sample(&app).0.moves, 2);
        assert!(sample(&app).1.is_some());
        app.music_seek_relative(0, 900.0);
        assert_eq!(
            sample(&app).1,
            crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
                599.9, 600.0, 30.0, 300.0
            )
        );
    }

    #[test]
    fn music_timeline_waveform_syncs_postseek_and_clears_open_backlog() {
        let mut app = fixture(true);
        app.music_seek_to(0, 400.0);
        app.music_timeline_reanchor_playhead_once = true;
        app.music_seek_waveform(0, 90.0);
        assert!(!app.music_timeline_reanchor_playhead_once);
        assert_eq!(sample(&app).1, None);
        app.music_seek_start(0);
        assert_eq!(sample(&app).1, Some(0.0));
    }

    #[test]
    fn music_timeline_hidden_vst_and_future_transport_callbacks_need_no_publishers() {
        let mut app = fixture(true);
        consume(&mut app);
        // No waveform drawing while a hidden/VST view is active: direct transport seeks accumulate.
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            panic!()
        };
        player.seek(
            180.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        player.seek(
            420.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::Internal(crate::video::InternalContinuation::Transport),
        );
        assert_eq!(sample(&app).0.moves, 2);
        assert!(sample(&app).1.is_some());
        // Previewing a blocked waveform frame does not acknowledge either movement.
        assert_eq!(sample(&app), sample(&app));
        consume(&mut app);
        assert_eq!(sample(&app).1, None);
    }

    #[test]
    fn music_timeline_hidden_seek_centers_current_clock_without_displayed_frame_progress() {
        let mut app = fixture(true);
        consume(&mut app);
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            panic!()
        };
        let displayed = player.displayed_frame_seq();
        // The waveform stays hidden through seek completion and later audio clock progression.
        player.seek(
            420.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::User,
        );
        player.complete_seek_for_test(420.0);
        player.consume_post_seek_output_for_test();
        player.set_frozen_position_for_test(450.0);
        assert_eq!(player.displayed_frame_seq(), displayed);
        assert_eq!(player.marker_selection_position_secs(), 450.0);
        let (_, offset) = sample(&app);
        let current = crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
            450.0, 600.0, 30.0, 300.0,
        );
        let old_target = crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
            420.0, 600.0, 30.0, 300.0,
        );
        assert_ne!(current, old_target);
        assert_eq!(offset, current);
        consume(&mut app);
        assert_eq!(sample(&app).1, None);
    }

    #[test]
    fn music_timeline_source_baseline_acknowledges_old_loops_and_open_uses_current_position() {
        let mut app = fixture(true);
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get(&0).unwrap() else {
            panic!()
        };
        player.seek(
            90.0,
            crate::video::SeekPlayback::PreserveIntent,
            crate::video::SeekOrigin::Internal(crate::video::InternalContinuation::Loop),
        );
        player.complete_seek_for_test(90.0);
        player.consume_post_seek_output_for_test();
        player.set_frozen_position_for_test(450.0);
        let moves = player.playback_moves();
        assert_eq!(moves.loop_returns, 1);
        // Match the new-analysis-source baseline, then the separate open reanchor.
        app.music_timeline_cache.clear();
        app.music_timeline_cache.note_moves(moves);
        assert_eq!(sample(&app).1, None);
        app.music_timeline_reanchor_playhead_once = true;
        assert_eq!(
            sample(&app).1,
            crate::ui_music_timeline::music_timeline_playhead_center_scroll_offset(
                450.0, 600.0, 30.0, 300.0,
            )
        );
        consume(&mut app);
        assert_eq!(sample(&app).1, None);
    }

    #[test]
    fn music_timeline_counters_require_same_context_player_and_source() {
        for foreign in ["context", "player", "index"] {
            let mut app = fixture(true);
            app.music_seek_to(0, 400.0);
            app.music_timeline_reanchor_playhead_once = true;
            let original = app.music_analysis_source.clone();
            let source = app.music_analysis_source.as_mut().unwrap();
            match foreign {
                "context" => source.owner_context_id = crate::app::ViewerContextId::for_test(999),
                "player" => source.player_addr = 0,
                "index" => source.fs_idx = 999,
                _ => unreachable!(),
            }
            assert!(
                app.music_timeline_center_sample(0, 600.0, 30.0, 300.0)
                    .is_none()
            );
            app.music_seek_to(0, 90.0);
            app.music_seek_waveform(0, 180.0);
            app.music_seek_start(0);
            app.music_timeline_consume_sample(0, Default::default());
            assert!(app.music_timeline_reanchor_playhead_once);
            app.music_analysis_source = original;
            assert!(sample(&app).1.is_some());
        }
    }

    #[test]
    fn music_timeline_moves_wait_for_metadata_layout_and_new_source_baseline() {
        let mut app = fixture(true);
        app.music_seek_to(0, 400.0);
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() else {
            panic!()
        };
        player.set_duration_for_test(0.0);
        assert!(
            app.music_timeline_center_sample(0, 600.0, 30.0, 300.0)
                .is_some()
        );
        let FsCacheEntry::Video { player, .. } = app.fs_cache.get_mut(&0).unwrap() else {
            panic!()
        };
        player.set_duration_for_test(600.0);
        assert!(
            app.music_timeline_center_sample(0, 600.0, 30.0, 0.0)
                .is_none()
        );
        assert!(sample(&app).1.is_some());
        let (moves, _) = sample(&app);
        app.music_timeline_cache.clear();
        app.music_timeline_cache.note_moves(moves);
        assert_eq!(sample(&app).1, None);
        app.music_timeline_reanchor_playhead_once = true;
        assert!(sample(&app).1.is_some());
        consume(&mut app);
        app.clear_music_view_state();
        assert!(!app.music_timeline_reanchor_playhead_once);
    }
}
