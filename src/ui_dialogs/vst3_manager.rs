//! VST3 プラグイン再生時パネル (= 動画再生中の ON/OFF + GUI トグル UI)。
//!
//! v0.9.0 の途中までは「管理ウィンドウ」として add/remove/reorder/scan の全機能
//! を抱えていたが、ユーザーフィードバックで以下の方針に変更:
//!
//! - **編集 (= 追加・削除・並べ替え) は環境設定→動画タブのチェーンエディタに移動**。
//!   プラグインの選択は腰を据えた作業 (= 起動時に決める) なので環境設定で OK。
//! - **再生中はこのパネル**で、設定済みプラグインの **バイパス ON/OFF + GUI 表示**
//!   だけを高速にトグルする。
//! - 配色は **黒ベースのフレーム** にして、フルスクリーン動画 (黒背景) との違和感
//!   を抑える (egui::Window のデフォルト白フレームだと再生中目立つ問題への対応)。
//!
//! ## レイアウト
//!
//! ```text
//! ┌─────────────────────────────┐
//! │ VST3                    ×  │ ← タイトルバー (黒)
//! ├─────────────────────────────┤
//! │ 動画:  [フル][右上 1/4]      │
//! │ ──────────────────          │
//! │ ☑ 1. Pro-Q 4    [GUI]       │
//! │ ☐ 2. Insight 2  [GUI]       │
//! │ ──────────────────          │
//! │ チェーン編集は 環境設定→動画 │
//! └─────────────────────────────┘
//! ```
//!
//! `☑` = ON (= bypass=false)、`☐` = OFF (= bypass=true)。
//! `[GUI]` ボタンクリックで個別プラグイン GUI を表示・非表示。

#![cfg(windows)]

use crate::adjustment::slot_key_label;
use crate::app::App;
use crate::video::dsp::{DspState, SlotState};

fn vst3_plugin_label_from_path(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .or_else(|| std::path::Path::new(path).file_name())
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "(unknown)".to_string())
}

fn vst3_gui_visibility_button(ui: &mut egui::Ui, visible: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(28.0, 22.0), egui::Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if response.is_pointer_button_down_on() {
            egui::Color32::from_rgb(72, 72, 72)
        } else if response.hovered() {
            egui::Color32::from_rgb(56, 56, 56)
        } else {
            egui::Color32::TRANSPARENT
        };
        if bg != egui::Color32::TRANSPARENT {
            painter.rect_filled(rect, 3.0, bg);
        }

        let icon_color = if visible {
            egui::Color32::from_rgb(245, 132, 28)
        } else {
            egui::Color32::from_gray(118)
        };
        let icon_fill = if visible {
            egui::Color32::from_rgba_unmultiplied(245, 132, 28, 34)
        } else {
            egui::Color32::from_rgba_unmultiplied(118, 118, 118, 20)
        };
        let icon_rect = egui::Rect::from_center_size(rect.center(), egui::vec2(15.0, 12.0));
        painter.rect_filled(icon_rect, 2.0, icon_fill);
        painter.rect_stroke(
            icon_rect,
            2.0,
            egui::Stroke::new(1.8, icon_color),
            egui::StrokeKind::Inside,
        );
    }
    response
}

fn finite_vst3_panel_pos(pos: [f32; 2]) -> Option<egui::Pos2> {
    if pos[0].is_finite() && pos[1].is_finite() {
        Some(egui::pos2(pos[0], pos[1]))
    } else {
        None
    }
}

fn clamp_vst3_panel_pos_to_rect(
    pos: egui::Pos2,
    size: egui::Vec2,
    bounds: egui::Rect,
) -> egui::Pos2 {
    let max_x = (bounds.max.x - size.x).max(bounds.min.x);
    let max_y = (bounds.max.y - size.y).max(bounds.min.y);
    egui::pos2(
        pos.x.clamp(bounds.min.x, max_x),
        pos.y.clamp(bounds.min.y, max_y),
    )
}

fn vst3_panel_pos_changed(saved: Option<[f32; 2]>, actual: egui::Pos2) -> bool {
    saved
        .and_then(finite_vst3_panel_pos)
        .map(|pos| (pos - actual).length_sq() > 0.25)
        .unwrap_or(true)
}

impl App {
    pub(crate) fn show_vst3_manager(&mut self, ctx: &egui::Context) {
        if !self.show_vst3_manager {
            return;
        }
        let mut open = self.show_vst3_manager;

        // ── ボタンクリック処理は closure 外で行うため、closure 内ではフラグだけ立てる ──
        // **plugin_path も同時に取る**: bridge slots の idx と `settings.vst3_plugins` の
        // idx は **ロード失敗で詰まるとズレる** (Codex P2 2026-05-01)。bridge を idx で
        // 操作しつつ、settings を path で引くために両方持つ。
        let mut clicked_show_gui: Option<(usize, String)> = None;
        let mut clicked_hide_gui: Option<(usize, String)> = None;
        let mut clicked_toggle_bypass: Option<(usize, String, bool)> = None;
        let mut clicked_load_chain_slot: Option<usize> = None;
        let mut clicked_save_chain_slot: Option<usize> = None;

        let bridge = self.dsp_bridge.clone();
        let state = bridge.state();
        let slots = bridge.slots();
        let display_count = slots.len().max(self.settings.vst3_plugins.len());

        // 動画サイズ切替の初期値
        let video_compact = self.settings.vst3_video_compact;
        let mut clicked_video_size: Option<bool> = None;

        // 動画再生中の使い勝手を考慮した小さめ初期サイズ。チェーン編集を含まない
        // ので幅は狭くて済む (= プラグイン名 + バイパス + GUI ボタンが収まれば OK)。
        // 位置は固定 ID の egui memory でフレーム間保持し、ドラッグ終了時に
        // settings.vst3_panel_pos へ保存する。復元時は現在の viewport 内へ clamp する。
        let fallback_pos = ctx.content_rect().min + egui::vec2(60.0, 60.0);
        let saved_pos = self.settings.vst3_panel_pos.and_then(finite_vst3_panel_pos);
        let estimated_height = (240.0 + display_count.max(1).min(10) as f32 * 28.0)
            .clamp(300.0, ctx.content_rect().height().max(300.0));
        let estimated_size = egui::vec2(280.0, estimated_height);
        let initial_pos = saved_pos
            .map(|pos| clamp_vst3_panel_pos_to_rect(pos, estimated_size, ctx.content_rect()))
            .unwrap_or(fallback_pos);
        let saved_pos_was_clamped = saved_pos
            .map(|pos| (pos - initial_pos).length_sq() > 0.25)
            .unwrap_or(false);

        // ── タイトルバー含めた全体の dark Frame ──
        // egui::Window のタイトルバーは ctx.global_style() の visuals を使うため、
        // .show(ctx, |ui| ui.style_mut().visuals = dark()) では **タイトルバーだけ
        // light のまま** になる (= "再表示すると白背景" の根本原因)。
        // .frame(custom_frame) でウィンドウ全体の outer Frame を黒で塗り、その上に
        // 内側の widget も dark visuals で描画することで、再表示しても黒背景で安定。
        let bg = egui::Color32::from_rgba_unmultiplied(20, 20, 20, 245);
        let stroke = egui::Stroke::new(
            1.0,
            egui::Color32::from_rgba_unmultiplied(120, 120, 120, 200),
        );
        let frame = egui::Frame::window(&ctx.global_style())
            .fill(bg)
            .stroke(stroke);

        let window_response = crate::os_theme::with_dark_context_style(ctx, || {
            egui::Window::new("VST3").drag_area(egui::WindowDrag::Anywhere)
            .id(egui::Id::unique("vst3-playback-panel"))
            .frame(frame)
            .open(&mut open)
            .default_pos(initial_pos)
            .default_width(280.0)
            .min_width(220.0)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                // ── 内側 widget の visuals を dark に ──
                // (タイトルバーの色は frame() で固定済。ここは widget 群の bg/fg)
                crate::os_theme::apply_dark_ui(ui);
                let style = ui.style_mut();
                style.visuals.window_fill = bg;
                style.visuals.panel_fill = bg;
                style.visuals.window_stroke = stroke;
                // ボタン地色を少し明るめにして可読性を確保 (= 黒背景に薄灰ボタン)
                style.visuals.widgets.inactive.weak_bg_fill =
                    egui::Color32::from_rgb(50, 50, 50);
                style.visuals.widgets.inactive.bg_fill =
                    egui::Color32::from_rgb(60, 60, 60);
                style.visuals.widgets.hovered.weak_bg_fill =
                    egui::Color32::from_rgb(80, 80, 80);
                style.visuals.widgets.hovered.bg_fill =
                    egui::Color32::from_rgb(90, 90, 90);
                style.visuals.widgets.active.weak_bg_fill =
                    egui::Color32::from_rgb(100, 100, 100);
                style.visuals.widgets.active.bg_fill =
                    egui::Color32::from_rgb(110, 110, 110);
                // テキストは全状態で白系
                style.visuals.widgets.inactive.fg_stroke.color =
                    egui::Color32::from_rgb(230, 230, 230);
                style.visuals.widgets.hovered.fg_stroke.color = egui::Color32::WHITE;
                style.visuals.widgets.active.fg_stroke.color = egui::Color32::WHITE;
                style.visuals.widgets.noninteractive.fg_stroke.color =
                    egui::Color32::from_rgb(220, 220, 220);

            if matches!(state, DspState::Error(_)) {
                if let DspState::Error(e) = state {
                    ui.colored_label(
                        ui.visuals().error_fg_color,
                        format!("エラー: {e}"),
                    );
                }
                return;
            }
            if matches!(state, DspState::Disabled) {
                if let Some(reason) = bridge.session_disabled_reason() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "VST3 はこのセッションでは一時停止しています。",
                    );
                    ui.label(
                        egui::RichText::new(reason)
                            .small()
                            .color(ui.visuals().text_color()),
                    );
                    ui.label(
                        egui::RichText::new(
                            "応答しないプラグインからアプリを保護するため、VST3 bridge を停止しました。\n問題のプラグインをチェーンから外して再起動してください。",
                        )
                        .small()
                        .color(ui.visuals().weak_text_color()),
                    );
                    return;
                }
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "VST3 機能は環境設定→VST3 プラグイン タブから\n有効にしてください。",
                );
                return;
            }

            // ── 動画表示サイズ ──
            ui.horizontal(|ui| {
                ui.label("動画:");
                let mut new_compact = video_compact;
                if ui
                    .selectable_label(!new_compact, "フル")
                    .on_hover_text("動画をフルスクリーン全体に表示する (= 既定)")
                    .clicked()
                {
                    new_compact = false;
                }
                if ui
                    .selectable_label(new_compact, "右上 1/4")
                    .on_hover_text(
                        "動画を右上 1/4 に縮小し、左下 3/4 をプラグイン GUI 用に空ける。",
                    )
                    .clicked()
                {
                    new_compact = true;
                }
                if new_compact != video_compact {
                    clicked_video_size = Some(new_compact);
                }
            });

            ui.separator();

            // ── プラグイン一覧 (ON/OFF + GUI のみ) ──
            if display_count == 0 {
                ui.label(
                    egui::RichText::new("プラグイン未設定")
                        .color(ui.visuals().text_color()),
                );
                ui.label(
                    egui::RichText::new(
                        "環境設定→動画 タブで\nプラグインをチェーンに追加してください。",
                    )
                    .small()
                    .color(ui.visuals().weak_text_color()),
                );
            } else {
                let sample_rate = self.dsp_bridge.sample_rate();
                for idx in 0..display_count {
                    ui.horizontal(|ui| {
                        if let Some(slot) = slots.get(idx) {
                        // ON/OFF: bypass を反転して「ON = 効いている」表示にする
                        let mut on = !slot.bypass;
                        let label = format!(
                            "{}. {}{}",
                            idx + 1,
                            slot.plugin_name.as_deref().unwrap_or("(不明)"),
                            match slot.state {
                                SlotState::Loading => " (…)",
                                SlotState::Loaded => "",
                                SlotState::Error => " (エラー)",
                            },
                        );
                        if ui
                            .checkbox(&mut on, label)
                            .on_hover_text(
                                "ON: このプラグインを通して音声を処理。\n\
                                 OFF: パススルー (= バイパス)。",
                            )
                            .changed()
                        {
                            // on=true → bypass=false に
                            clicked_toggle_bypass =
                                Some((idx, slot.plugin_path.clone(), !on));
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let gui_button = vst3_gui_visibility_button(ui, slot.gui_visible);
                                if slot.gui_visible {
                                    if gui_button.on_hover_text("プラグイン GUI を閉じる").clicked() {
                                        clicked_hide_gui = Some((idx, slot.plugin_path.clone()));
                                    }
                                } else if gui_button.on_hover_text("プラグイン GUI を表示").clicked() {
                                    clicked_show_gui = Some((idx, slot.plugin_path.clone()));
                                }
                                // ── latency 表示 (= プラグインが報告した遅延) ──
                                // bypass=true や Loaded 以外なら表示しない (= 影響しない)
                                if !slot.bypass
                                    && matches!(slot.state, SlotState::Loaded)
                                    && slot.latency_samples > 0
                                {
                                    let ms_text = if sample_rate > 0 {
                                        format!(
                                            "{:.1}ms",
                                            slot.latency_samples as f64 / sample_rate as f64
                                                * 1000.0
                                        )
                                    } else {
                                        format!("{}sm", slot.latency_samples)
                                    };
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(ms_text)
                                            .small()
                                            .color(ui.visuals().warn_fg_color),
                                    )
                                    .on_hover_text(format!(
                                        "プラグインが報告したレイテンシ\n\
                                         {} samples @ {}Hz\n\
                                         (PDC で動画クロックを後ろにずらして同期補正済み)",
                                        slot.latency_samples,
                                        if sample_rate > 0 { sample_rate } else { 48000 },
                                    ));
                                }
                                // ── 自動 OFF バッジ (= 上限超過で auto-bypass) ──
                                // bypass=true && auto_bypassed_for_latency=true の組み合わせで判定。
                                // ユーザーが手動で再 ON にすると set_bypass で auto フラグ解除される。
                                if slot.auto_bypassed_for_latency && slot.bypass {
                                    let latency_ms = if sample_rate > 0 {
                                        slot.latency_samples as f64 / sample_rate as f64 * 1000.0
                                    } else {
                                        0.0
                                    };
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new("[!] auto-OFF")
                                            .small()
                                            .strong()
                                            .background_color(egui::Color32::from_rgb(180, 30, 30))
                                            .color(egui::Color32::WHITE),
                                    )
                                    .on_hover_text(format!(
                                        "レイテンシが上限 (2.0 秒) を超えたため自動 OFF\n\
                                         検出値: {:.1}ms\n\
                                         プラグイン側で遅延を減らしてから手動で再 ON してください。",
                                        latency_ms,
                                    ));
                                }
                            },
                        );
                        } else if let Some(entry) = self.settings.vst3_plugins.get(idx) {
                            let mut on = !entry.bypass;
                            ui.add_enabled(
                                false,
                                egui::Checkbox::new(
                                    &mut on,
                                    format!(
                                        "{}. {} (...)",
                                        idx + 1,
                                        vst3_plugin_label_from_path(&entry.path)
                                    ),
                                ),
                            )
                            .on_hover_text("VST3チェーンを再構築中です");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_enabled_ui(false, |ui| {
                                        let _ =
                                            vst3_gui_visibility_button(ui, !entry.user_hidden);
                                    });
                                },
                            );
                        }
                    });
                }
            }

            ui.separator();
            ui.label(
                egui::RichText::new("チェーンスロット")
                    .small()
                    .strong()
                    .color(ui.visuals().text_color()),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("読込").small());
                for slot_idx in 0..10 {
                    let key = slot_key_label(slot_idx);
                    let slot = self.settings.vst3_chain_slots.slots[slot_idx].as_ref();
                    let response = ui
                        .add_enabled(slot.is_some(), egui::Button::new(key.as_str()).small())
                        .on_hover_text(match slot {
                            Some(slot) => format!(
                                "{}\n{} 件 / GUI: {} / 動画: {}",
                                slot.name,
                                slot.plugins.len(),
                                if slot.gui_visible { "表示" } else { "非表示" },
                                if slot.video_compact { "右上1/4" } else { "フル" }
                            ),
                            None => format!("VST3 Slot {key} は空です"),
                        });
                    if response.clicked() {
                        clicked_load_chain_slot = Some(slot_idx);
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("保存").small());
                for slot_idx in 0..10 {
                    let key = slot_key_label(slot_idx);
                    let slot = self.settings.vst3_chain_slots.slots[slot_idx].as_ref();
                    let response = ui.add(egui::Button::new(key.as_str()).small()).on_hover_text(
                        match slot {
                            Some(slot) => format!(
                                "現在のVST3チェーンで上書き\n{} / {} 件",
                                slot.name,
                                slot.plugins.len()
                            ),
                            None => "現在のVST3チェーンを保存".to_string(),
                        },
                    );
                    if response.clicked() {
                        clicked_save_chain_slot = Some(slot_idx);
                    }
                }
            });

            ui.separator();
            ui.label(
                egui::RichText::new(
                    "プラグインの追加・並べ替えは 環境設定→VST3 プラグイン から行います。",
                )
                .small()
                .color(ui.visuals().weak_text_color()),
            );
            })
        });

        if let Some(inner) = window_response {
            let actual_pos = inner.response.rect.min;
            if (inner.response.drag_stopped() || saved_pos_was_clamped)
                && vst3_panel_pos_changed(self.settings.vst3_panel_pos, actual_pos)
            {
                self.settings.vst3_panel_pos = Some([actual_pos.x, actual_pos.y]);
                self.settings.save();
            }
        }

        // ── ボタンクリック処理 (Window closure 外で実行 = self の借用解放後) ──
        // bridge への命令は **bridge slot idx**、settings 検索は **plugin_path** で行う。
        if let Some(slot_idx) = clicked_save_chain_slot {
            self.save_vst3_chain_slot(slot_idx);
        }
        if let Some(slot_idx) = clicked_load_chain_slot {
            self.load_vst3_chain_slot(slot_idx);
        }
        if let Some((idx, path)) = clicked_show_gui {
            std::sync::Arc::clone(&self.dsp_bridge).show_slot_gui_async(idx);
            // 明示的な show は user_hidden 解除も意味する (= 起動時 settings から
            // 復元した user_hidden=true を、ユーザーが「GUI」ボタンで上書き)。
            let mut changed = !self.settings.vst3_gui_visible;
            self.settings.vst3_gui_visible = true;
            if let Some(entry) = self.find_vst3_entry_mut(&path) {
                if entry.user_hidden {
                    entry.user_hidden = false;
                    changed = true;
                }
            }
            if changed {
                self.settings.save();
            }
        }
        if let Some((idx, path)) = clicked_hide_gui {
            // ユーザーが個別に GUI × した → user_hidden=true をセット
            // (= 以降の VST 全表示でも skip される、再起動後も維持)
            self.dsp_bridge.user_hide_slot_gui(idx);
            if let Some(entry) = self.find_vst3_entry_mut(&path) {
                if !entry.user_hidden {
                    entry.user_hidden = true;
                    self.settings.save();
                }
            }
        }
        if let Some((idx, path, bypass)) = clicked_toggle_bypass {
            self.dsp_bridge.set_bypass(idx, bypass);
            // settings 側も同期 (= 永続化、次回起動時にこの bypass で復元される)
            if let Some(entry) = self.find_vst3_entry_mut(&path) {
                entry.bypass = bypass;
                self.settings.save();
            }
        }
        if let Some(compact) = clicked_video_size {
            self.settings.vst3_video_compact = compact;
            self.settings.save();
        }

        self.show_vst3_manager = open;
    }
}
