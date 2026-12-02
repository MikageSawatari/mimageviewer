//! 選択中アイテムへ自由記入タグを付ける/外すダイアログ。
//!
//! 「ピン留めタグの管理」はピン留めタグの語彙管理、このダイアログは現在の選択への
//! 付与/削除操作に限定する。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui;

use crate::app::App;

#[derive(Clone)]
pub(crate) struct TagChoice {
    pub(crate) name: String,
    pub(crate) tag_key: String,
    pub(crate) count: usize,
    pub(crate) pinned: bool,
    pub(crate) last_applied_at: i64,
}

impl App {
    pub(crate) fn open_tag_apply_dialog(&mut self) {
        let paths = self.tag_target_paths(crate::app::ActionSurface::MainWindow);
        if paths.is_empty() {
            self.show_feedback_warning("[タグ対象なし]".to_string());
            return;
        }
        self.hydrate_tags_cache_for_paths(&paths);
        self.tag_apply_input.clear();
        self.invalidate_tag_apply_suggestions();
        self.show_tag_apply = true;
    }

    pub(crate) fn invalidate_tag_apply_suggestions(&mut self) {
        self.tag_apply_suggestion_key = None;
        self.tag_apply_suggestions.clear();
        self.auto_tag_suggestions.invalidate();
        self.tag_choice_catalog_cache = None;
        // 動画 native overlay 用の変換済みタグ Arc キャッシュも同時に落とす
        // (タグ件数 / last_applied_at / ピン状態が変わるため)。
        #[cfg(windows)]
        {
            self.native_overlay_tag_choices_cache = None;
            self.native_overlay_shortcut_tags_cache = None;
        }
        self.tag_apply_selection_cache = None;
        // facet メニュー側のキャッシュも同じタイミング (タグデータ変更) で破棄する。
        self.facet_tag_suggestion_cache = None;
        self.facet_tag_counts_cache = None;
    }

    pub(crate) fn show_tag_apply_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_tag_apply {
            return;
        }

        // ダイアログは開いている間毎フレーム描画される。tag_target_paths (選択全件の
        // PathBuf clone) と current_selection_tags (パスごとの item_key 正規化 + タグ
        // ごとの NFKC + ソート) を毎フレーム回すと、5k 件チェック時に入力がもたつく。
        // 選択フィンガープリントが変わるか、タグデータが変わる
        // (invalidate_tag_apply_suggestions) まではキャッシュを使う。
        let fingerprint = tag_apply_selection_fingerprint(self);
        let cache_valid = self
            .tag_apply_selection_cache
            .as_ref()
            .is_some_and(|(fp, _, _)| *fp == fingerprint);
        if !cache_valid {
            let paths = self.tag_target_paths(crate::app::ActionSurface::MainWindow);
            self.hydrate_tags_cache_for_paths(&paths);
            let current = current_selection_tags(self, &paths)
                .into_iter()
                .map(|choice| (choice.name, choice.tag_key, choice.count))
                .collect();
            self.tag_apply_selection_cache = Some((fingerprint, paths, current));
        }
        let (_, cached_paths, cached_tags) = self
            .tag_apply_selection_cache
            .as_ref()
            .expect("tag_apply_selection_cache set above");
        if cached_paths.is_empty() {
            self.show_tag_apply = false;
            self.tag_apply_selection_cache = None;
            return;
        }
        let target_count = cached_paths.len();
        let current_tags: Vec<TagChoice> = cached_tags
            .iter()
            .map(|(name, tag_key, count)| TagChoice {
                name: name.clone(),
                tag_key: tag_key.clone(),
                count: *count,
                pinned: false,
                last_applied_at: 0,
            })
            .collect();
        let current_keys: HashSet<String> = current_tags
            .iter()
            .map(|choice| choice.tag_key.clone())
            .collect();

        let mut open = true;
        let mut close = false;
        let mut add_tag: Option<String> = None;
        let mut add_auto_tag: Option<String> = None;
        let mut remove_tag: Option<String> = None;
        let enter_pressed = self.dialog_enter_pressed(ctx);
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let dialog_pos = ctx.content_rect().min + egui::vec2(70.0, 60.0);

        egui::Window::new("タグを付ける/外す")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_pos(dialog_pos)
            .min_width(580.0)
            .default_size(egui::vec2(640.0, 520.0))
            .show(ctx, |ui| {
                ui.set_min_width(560.0);
                ui.set_min_height(420.0);
                ui.label(
                    egui::RichText::new(format!("対象: {target_count} 件"))
                        .size(11.0)
                        .weak(),
                );
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.label("タグ:");
                    let input_resp = crate::ime_focus::add_sized_singleline(
                        ui,
                        egui::vec2(280.0, 22.0),
                        &mut self.tag_apply_input,
                        None,
                        |edit| edit.hint_text("作品名・作者名など"),
                    );
                    if !input_resp.has_focus()
                        && ctx.input(|i| i.focused)
                        && !ui.memory(|m| m.focused().is_some())
                    {
                        input_resp.request_focus();
                    }
                    let normalized_input =
                        crate::tags_db::normalize_tag_display_name(self.tag_apply_input.trim());
                    let input_len = normalized_input.chars().count();
                    let input_has_whitespace =
                        crate::tags_db::tag_display_name_has_whitespace(&normalized_input);
                    let input_valid =
                        !normalized_input.is_empty() && input_len <= 64 && !input_has_whitespace;
                    if input_valid
                        && enter_pressed
                        && (input_resp.has_focus() || input_resp.lost_focus())
                    {
                        add_tag = Some(normalized_input.clone());
                    }
                    if ui
                        .add_enabled(input_valid, egui::Button::new("付ける"))
                        .clicked()
                    {
                        add_tag = Some(normalized_input.clone());
                    }
                    if ui
                        .add_enabled(input_valid, egui::Button::new("外す"))
                        .clicked()
                    {
                        remove_tag = Some(normalized_input.clone());
                    }
                });
                let normalized_input =
                    crate::tags_db::normalize_tag_display_name(self.tag_apply_input.trim());
                let input_len = normalized_input.chars().count();
                let input_too_long = input_len > 64;
                let input_has_whitespace =
                    crate::tags_db::tag_display_name_has_whitespace(&normalized_input);
                if input_too_long {
                    ui.label(
                        egui::RichText::new("タグ名は 64 文字以内にしてください。")
                            .size(11.0)
                            .color(ui.visuals().error_fg_color),
                    );
                } else if input_has_whitespace {
                    ui.label(
                        egui::RichText::new("タグ名に空白は使えません。")
                            .size(11.0)
                            .color(ui.visuals().error_fg_color),
                    );
                }

                ui.add_space(8.0);
                ui.label(egui::RichText::new("現在の選択タグ").strong());
                ui.add_space(2.0);
                if current_tags.is_empty() {
                    ui.label(egui::RichText::new("（タグなし）").weak());
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for choice in &current_tags {
                            let label = if choice.count == target_count {
                                format!("× #{}", choice.name)
                            } else {
                                format!("× #{} ({}/{target_count})", choice.name, choice.count)
                            };
                            if ui.small_button(label).clicked() {
                                remove_tag = Some(choice.name.clone());
                            }
                        }
                    });
                }

                ui.add_space(10.0);
                let suggestions = self.cached_tag_apply_suggestions(&normalized_input);
                let auto_suggestions =
                    self.cached_auto_tag_apply_suggestions(ctx, &normalized_input);
                let pinned_choices: Vec<_> = suggestions
                    .iter()
                    .filter(|choice| choice.pinned)
                    .cloned()
                    .collect();
                let recent_choices: Vec<_> = suggestions
                    .iter()
                    .filter(|choice| !choice.pinned)
                    .cloned()
                    .collect();
                let suggestion_title = if normalized_input.is_empty() {
                    "タグ候補"
                } else {
                    "候補"
                };
                ui.label(egui::RichText::new(suggestion_title).strong());
                ui.add_space(2.0);
                let available_for_suggestions = ui.available_height();
                let suggestion_height = if available_for_suggestions.is_finite() {
                    (available_for_suggestions - 52.0).max(280.0)
                } else {
                    360.0
                };
                if normalized_input.is_empty() {
                    egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt("tag_apply_suggestions")
                        .max_height(suggestion_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.columns(2, |columns| {
                                draw_tag_choice_pane(
                                    &mut columns[0],
                                    "ピン留めしたタグ",
                                    "（ピン留めタグなし）",
                                    "tag_apply_pinned_rows",
                                    &pinned_choices,
                                    &current_keys,
                                    &mut add_tag,
                                    &mut remove_tag,
                                );
                                draw_tag_choice_pane(
                                    &mut columns[1],
                                    "最近使ったタグ",
                                    "（最近使ったタグなし）",
                                    "tag_apply_recent_rows",
                                    &recent_choices,
                                    &current_keys,
                                    &mut add_tag,
                                    &mut remove_tag,
                                );
                            });
                            draw_auto_tag_choices(ui, &auto_suggestions, &mut add_auto_tag);
                        });
                } else if suggestions.is_empty() && auto_suggestions.is_empty() {
                    ui.label(egui::RichText::new("（候補なし）").weak());
                } else {
                    egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt("tag_apply_suggestions")
                        .max_height(suggestion_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            draw_tag_choice_rows(
                                ui,
                                "tag_apply_suggestion_rows",
                                &suggestions,
                                &current_keys,
                                &mut add_tag,
                                &mut remove_tag,
                            );
                            draw_auto_tag_choices(ui, &auto_suggestions, &mut add_auto_tag);
                        });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("閉じる").clicked() {
                        close = true;
                    }
                });

                if escape_pressed {
                    close = true;
                }
            });

        if let Some(name) = add_tag {
            self.request_tag_add_for_selection(&name, crate::app::ActionSurface::MainWindow);
            self.tag_apply_input.clear();
            self.invalidate_tag_apply_suggestions();
        }
        if let Some(name) = add_auto_tag {
            self.request_auto_tag_add_for_selection(&name, crate::app::ActionSurface::MainWindow);
            self.tag_apply_input.clear();
            self.invalidate_tag_apply_suggestions();
        }
        if let Some(name) = remove_tag {
            self.request_tag_remove_for_selection(&name, crate::app::ActionSurface::MainWindow);
            self.invalidate_tag_apply_suggestions();
        }
        if close || !open {
            self.show_tag_apply = false;
            self.tag_apply_input.clear();
            self.invalidate_tag_apply_suggestions();
        }
    }

    fn cached_auto_tag_apply_suggestions(
        &mut self,
        ctx: &egui::Context,
        input: &str,
    ) -> Vec<crate::auto_tag_suggestions::AutoTagSuggestion> {
        let Some(context) = self.auto_tag_read_context() else {
            return Vec::new();
        };
        if input.chars().count() > 64 {
            self.auto_tag_suggestions.invalidate();
            return Vec::new();
        }
        if let Err(error) = self.auto_tag_suggestions.request(
            ctx,
            input,
            std::sync::Arc::new(context),
            self.settings.auto_tag_name_mode,
        ) {
            crate::logger::log(format!("auto_tag suggestions: {error}"));
            self.show_feedback_warning(format!("AI のタグ候補を読めませんでした: {error}"));
        }
        if let Some(error) = self.auto_tag_suggestions.poll() {
            self.show_feedback_warning(format!("AI のタグ候補を読めませんでした: {error}"));
        }
        self.auto_tag_suggestions.choices().to_vec()
    }

    fn cached_tag_apply_suggestions(&mut self, normalized_input: &str) -> Vec<TagChoice> {
        let cache_key = crate::tags_db::normalize_tag_key(normalized_input);
        if self.tag_apply_suggestion_key.as_deref() != Some(cache_key.as_str()) {
            #[cfg(test)]
            crate::ime_focus::typing_probe::job(
                "tag-apply",
                normalized_input,
                crate::ime_focus::typing_probe::Outcome::Started,
            );
            let suggestions = tag_suggestions(self, normalized_input);
            self.tag_apply_suggestions = suggestions
                .iter()
                .map(|choice| {
                    (
                        choice.name.clone(),
                        choice.tag_key.clone(),
                        choice.count,
                        choice.pinned,
                        choice.last_applied_at,
                    )
                })
                .collect();
            self.tag_apply_suggestion_key = Some(cache_key);
            #[cfg(test)]
            crate::ime_focus::typing_probe::job(
                "tag-apply",
                normalized_input,
                crate::ime_focus::typing_probe::Outcome::Delivered(
                    self.tag_apply_suggestions.len(),
                ),
            );
        }
        self.tag_apply_suggestions
            .iter()
            .map(
                |(name, tag_key, count, pinned, last_applied_at)| TagChoice {
                    name: name.clone(),
                    tag_key: tag_key.clone(),
                    count: *count,
                    pinned: *pinned,
                    last_applied_at: *last_applied_at,
                },
            )
            .collect()
    }

    pub(crate) fn cached_tag_choice_catalog(&mut self) -> Vec<TagChoice> {
        if self.tag_choice_catalog_cache.is_none() {
            let catalog = tag_choice_catalog(self);
            self.tag_choice_catalog_cache = Some(
                catalog
                    .iter()
                    .map(|choice| {
                        (
                            choice.name.clone(),
                            choice.tag_key.clone(),
                            choice.count,
                            choice.pinned,
                            choice.last_applied_at,
                        )
                    })
                    .collect(),
            );
        }
        self.tag_choice_catalog_cache
            .as_ref()
            .map(|catalog| {
                catalog
                    .iter()
                    .map(
                        |(name, tag_key, count, pinned, last_applied_at)| TagChoice {
                            name: name.clone(),
                            tag_key: tag_key.clone(),
                            count: *count,
                            pinned: *pinned,
                            last_applied_at: *last_applied_at,
                        },
                    )
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn draw_auto_tag_choices(
    ui: &mut egui::Ui,
    choices: &[crate::auto_tag_suggestions::AutoTagSuggestion],
    add_tag: &mut Option<String>,
) {
    if choices.is_empty() {
        return;
    }
    ui.separator();
    ui.label(egui::RichText::new("AI のタグ").strong());
    ui.push_id("auto-tag-completion", |ui| {
        for choice in choices {
            ui.push_id(&choice.english, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("AI #{}", choice.name))
                            .color(ui.visuals().hyperlink_color),
                    )
                    .on_hover_text(&choice.english);
                    ui.weak(format!("{}件", choice.count));
                    if ui.button("付ける").clicked() {
                        *add_tag = Some(choice.name.clone());
                    }
                });
            });
        }
    });
}

fn draw_tag_choice_pane(
    ui: &mut egui::Ui,
    title: &str,
    empty_text: &str,
    id_salt: &'static str,
    choices: &[TagChoice],
    current_keys: &HashSet<String>,
    add_tag: &mut Option<String>,
    remove_tag: &mut Option<String>,
) {
    ui.label(egui::RichText::new(title).strong());
    ui.add_space(2.0);
    if choices.is_empty() {
        ui.label(egui::RichText::new(empty_text).weak());
    } else {
        draw_tag_choice_rows(ui, id_salt, choices, current_keys, add_tag, remove_tag);
    }
}

fn tag_apply_selection_fingerprint(app: &App) -> (Vec<usize>, Option<usize>, Option<usize>) {
    let mut checked: Vec<_> = app.checked.iter().copied().collect();
    checked.sort_unstable();

    (checked, app.selected, app.fullscreen_idx)
}

fn draw_tag_choice_rows(
    ui: &mut egui::Ui,
    id_salt: &'static str,
    choices: &[TagChoice],
    current_keys: &HashSet<String>,
    add_tag: &mut Option<String>,
    remove_tag: &mut Option<String>,
) {
    ui.push_id(id_salt, |ui| {
        let row_h = ui.spacing().interact_size.y;
        for choice in choices {
            let assigned = current_keys.contains(&choice.tag_key);
            let tag = format!("#{}", choice.name);
            ui.horizontal(|ui| {
                let spacing = ui.spacing().item_spacing.x * 3.0;
                let label_w = (ui.available_width() - 144.0 - spacing).max(96.0);
                ui.add_sized(
                    [label_w, row_h],
                    egui::Label::new(egui::RichText::new(&tag).monospace()).truncate(),
                )
                .on_hover_text(tag);

                let count_text = if choice.count > 0 {
                    format!("{}件", choice.count)
                } else if choice.pinned {
                    "ピン".to_string()
                } else {
                    String::new()
                };
                ui.add_sized(
                    [36.0, row_h],
                    egui::Label::new(egui::RichText::new(count_text).size(11.0).weak()),
                );

                if ui
                    .add(egui::Button::new("付ける").min_size(egui::vec2(50.0, row_h)))
                    .clicked()
                {
                    *add_tag = Some(choice.name.clone());
                }
                if ui
                    .add_enabled(
                        assigned,
                        egui::Button::new("外す").min_size(egui::vec2(42.0, row_h)),
                    )
                    .clicked()
                {
                    *remove_tag = Some(choice.name.clone());
                }
            });
        }
    });
}

fn current_selection_tags(app: &App, paths: &[PathBuf]) -> Vec<TagChoice> {
    let mut by_key: HashMap<String, TagChoice> = HashMap::new();
    for path in paths {
        let item_key = crate::tags_db::item_key_for_path(path);
        let Some(tags) = app.tags_cache.get(&item_key) else {
            continue;
        };
        for tag in tags {
            let tag_key = crate::tags_db::normalize_tag_key(tag);
            if tag_key.is_empty() {
                continue;
            }
            let name = tag_display_name(app, &tag_key, tag);
            by_key
                .entry(tag_key.clone())
                .and_modify(|choice| choice.count += 1)
                .or_insert(TagChoice {
                    name,
                    tag_key,
                    count: 1,
                    pinned: false,
                    last_applied_at: 0,
                });
        }
    }
    let mut out: Vec<_> = by_key.into_values().collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

fn tag_suggestions(app: &App, query: &str) -> Vec<TagChoice> {
    const QUERY_LIMIT: usize = 24;
    const RECENT_LIMIT: usize = 24;

    let query_key = crate::tags_db::normalize_tag_key(query);
    let registered: HashMap<String, (String, bool)> = app
        .settings
        .tags
        .iter()
        .map(|tag| (tag.tag_key.clone(), (tag.name.clone(), tag.show_shortcut)))
        .collect();
    let mut summaries = if let Some(db) = app.tags_db.as_ref() {
        if query_key.is_empty() {
            let mut summaries = db.tag_summaries();
            summaries.sort_by(|a, b| {
                b.last_applied_at
                    .cmp(&a.last_applied_at)
                    .then_with(|| a.tag.to_lowercase().cmp(&b.tag.to_lowercase()))
            });
            summaries
        } else {
            db.find_by_prefix(query, 24)
        }
    } else {
        Vec::new()
    };

    let mut out: Vec<TagChoice> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let add_registered =
        |out: &mut Vec<TagChoice>, seen: &mut HashSet<String>, pinned_only: bool| {
            for tag in &app.settings.tags {
                if pinned_only && !tag.show_shortcut {
                    continue;
                }
                if !query_key.is_empty() && !tag.tag_key.starts_with(&query_key) {
                    continue;
                }
                if seen.insert(tag.tag_key.clone()) {
                    out.push(TagChoice {
                        name: tag.name.clone(),
                        tag_key: tag.tag_key.clone(),
                        count: 0,
                        pinned: tag.show_shortcut,
                        last_applied_at: 0,
                    });
                }
            }
        };
    let add_summaries = |out: &mut Vec<TagChoice>,
                         seen: &mut HashSet<String>,
                         summaries: &mut Vec<crate::tags_db::TagSummary>,
                         limit: usize| {
        let mut added = 0usize;
        for summary in summaries.drain(..) {
            if added >= limit {
                break;
            }
            if !seen.insert(summary.tag_key.clone()) {
                if let Some(choice) = out.iter_mut().find(|c| c.tag_key == summary.tag_key) {
                    choice.count = summary.count;
                    choice.last_applied_at = summary.last_applied_at;
                }
                continue;
            }
            let (name, pinned) = registered
                .get(&summary.tag_key)
                .cloned()
                .unwrap_or_else(|| (summary.tag.clone(), false));
            out.push(TagChoice {
                name,
                tag_key: summary.tag_key,
                count: summary.count,
                pinned,
                last_applied_at: summary.last_applied_at,
            });
            added += 1;
        }
    };

    if query_key.is_empty() {
        add_registered(&mut out, &mut seen, true);
        add_summaries(&mut out, &mut seen, &mut summaries, RECENT_LIMIT);
    } else {
        add_registered(&mut out, &mut seen, false);
        let remaining = QUERY_LIMIT.saturating_sub(out.len());
        add_summaries(&mut out, &mut seen, &mut summaries, remaining);
        out.truncate(QUERY_LIMIT);
    }

    out
}

fn tag_choice_catalog(app: &App) -> Vec<TagChoice> {
    const RECENT_LIMIT: usize = 256;

    let mut summaries = app
        .tags_db
        .as_ref()
        .map(|db| db.tag_summaries())
        .unwrap_or_default();
    summaries.sort_by(|a, b| {
        b.last_applied_at
            .cmp(&a.last_applied_at)
            .then_with(|| a.tag.to_lowercase().cmp(&b.tag.to_lowercase()))
    });
    let summary_by_key: HashMap<String, crate::tags_db::TagSummary> = summaries
        .iter()
        .map(|summary| (summary.tag_key.clone(), summary.clone()))
        .collect();

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for tag in &app.settings.tags {
        if seen.insert(tag.tag_key.clone()) {
            let count = summary_by_key
                .get(&tag.tag_key)
                .map(|summary| summary.count)
                .unwrap_or(0);
            out.push(TagChoice {
                name: tag.name.clone(),
                tag_key: tag.tag_key.clone(),
                count,
                pinned: tag.show_shortcut,
                last_applied_at: summary_by_key
                    .get(&tag.tag_key)
                    .map(|summary| summary.last_applied_at)
                    .unwrap_or(0),
            });
        }
    }

    let mut recent_added = 0usize;
    for summary in summaries {
        if recent_added >= RECENT_LIMIT {
            break;
        }
        if seen.insert(summary.tag_key.clone()) {
            out.push(TagChoice {
                name: summary.tag,
                tag_key: summary.tag_key,
                count: summary.count,
                pinned: false,
                last_applied_at: summary.last_applied_at,
            });
            recent_added += 1;
        }
    }

    out
}

fn tag_display_name(app: &App, tag_key: &str, fallback: &str) -> String {
    app.settings
        .tags
        .iter()
        .find(|tag| tag.tag_key == tag_key)
        .map(|tag| tag.name.clone())
        .unwrap_or_else(|| crate::tags_db::strip_display_hash(fallback).to_string())
}

#[cfg(test)]
mod auto_tag_tests {
    use super::*;
    use crate::auto_tag_suggestions::AutoTagSuggestion;
    use egui_kittest::kittest::Queryable;

    fn choices() -> Vec<AutoTagSuggestion> {
        vec![AutoTagSuggestion {
            english: "long_hair".into(),
            name: "長い髪".into(),
            count: 12,
        }]
    }

    #[test]
    fn auto_tag_completion_paints_readable_semantic_colours_on_window_in_every_theme_and_contrast()
    {
        use crate::os_theme::ResolvedTheme::{Dark, Light};
        use crate::settings::TextContrast::{Standard, Strong};

        fn flatten<'a>(shape: &'a egui::Shape, flat: &mut Vec<&'a egui::Shape>) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        flatten(shape, flat);
                    }
                }
                _ => flat.push(shape),
            }
        }

        for theme in [Light, Dark] {
            for contrast in [Standard, Strong] {
                let mut harness = crate::test_ui::builder()
                    .with_theme(match theme {
                        Light => egui::Theme::Light,
                        Dark => egui::Theme::Dark,
                    })
                    .with_context_setup(move |ctx| {
                        crate::os_theme::apply_resolved_with_contrast(ctx, theme, contrast);
                        crate::ui_fonts::configure_fonts(ctx);
                    })
                    .with_size(egui::vec2(800.0, 600.0))
                    .build_ui(|ui| {
                        egui::Window::new("タグを付ける/外す")
                            .fade_in(false)
                            .fade_out(false)
                            .default_pos(egui::pos2(70.0, 60.0))
                            .show(ui.ctx(), |ui| {
                                draw_auto_tag_choices(ui, &choices(), &mut None);
                            });
                    });
                harness.run();
                let mut shapes = Vec::new();
                for shape in &harness.output().shapes {
                    flatten(&shape.shape, &mut shapes);
                }
                let visuals = crate::os_theme::app_visuals(theme, contrast);
                for (label, expected) in [
                    ("AI のタグ", visuals.strong_text_color()),
                    ("AI #長い髪", visuals.hyperlink_color),
                    ("12件", visuals.weak_text_color()),
                    ("付ける", visuals.widgets.inactive.text_color()),
                ] {
                    let (index, text) = shapes
                        .iter()
                        .enumerate()
                        .find_map(|(index, shape)| match shape {
                            egui::Shape::Text(text) if text.galley.job.text == label => {
                                Some((index, text))
                            }
                            _ => None,
                        })
                        .expect("the completion helper must actually paint the requested text");
                    let color = text
                        .override_text_color
                        .unwrap_or(text.galley.job.sections[0].format.color);
                    let color = if color == egui::Color32::PLACEHOLDER {
                        text.fallback_color
                    } else {
                        color
                    };
                    let center = text.pos + text.galley.rect.center().to_vec2();
                    let background = shapes[..index]
                        .iter()
                        .rev()
                        .find_map(|shape| match shape {
                            egui::Shape::Rect(rect)
                                if rect.rect.contains(center) && rect.fill.a() == 255 =>
                            {
                                Some(rect.fill)
                            }
                            _ => None,
                        })
                        .expect("the Window or button background must actually be painted");
                    assert_eq!(color, expected, "{theme:?}/{contrast:?}: {label}");
                    let expected_background = if label == "付ける" {
                        visuals.widgets.inactive.weak_bg_fill
                    } else {
                        visuals.window_fill()
                    };
                    assert_eq!(background, expected_background, "{label}");
                    assert!(crate::os_theme::contrast_ratio(color, background) >= 4.5);
                }
            }
        }
    }

    #[test]
    fn auto_tag_completion_choice_uses_shown_name_and_ordinary_manual_tag_admission() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                |ui, selected| draw_auto_tag_choices(ui, &choices(), selected),
                None,
            );
        harness.get_by_label("AI #長い髪");
        harness.get_by_label("付ける").click();
        harness.run();
        assert_eq!(harness.state().as_deref(), Some("長い髪"));
        let mut env = crate::app::setup_app_for_test();
        let path = env.tmp.path().join("image.png");
        env.items = vec![crate::grid_item::GridItem::Image(path)];
        env.selected = Some(0);
        let (handle, driver) = crate::tag_write_worker::TagWriteHandle::controlled_for_test();
        env.tag_write_handle = Some(handle);
        env.request_auto_tag_add_for_selection(
            harness.state().as_deref().unwrap(),
            crate::app::ActionSurface::MainWindow,
        );
        let job = driver.recv_job();
        assert!(
            matches!(job.kind, crate::tag_write_worker::TagJobKind::Delta { tags, add: true, .. }
            if tags.iter().any(|name| crate::tags_db::normalize_tag_key(name) == "長い髪"))
        );
        assert!(env.pending_tag_undos.contains_key(&job.tx_id));
    }

    #[test]
    fn auto_tag_completion_invalid_override_name_warns_without_writing_or_undo() {
        for name in ["1950 年代ファッション".to_owned(), "長".repeat(65)] {
            let choice = AutoTagSuggestion {
                english: "fashion".into(),
                name: name.clone(),
                count: 1,
            };
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1200.0, 600.0))
                .build_ui_state(
                    move |ui, selected| {
                        draw_auto_tag_choices(ui, std::slice::from_ref(&choice), selected)
                    },
                    None,
                );
            harness.get_by_label("付ける").click();
            harness.run();
            assert_eq!(harness.state().as_deref(), Some(name.as_str()));
            let mut env = crate::app::setup_app_for_test();
            let path = env.tmp.path().join("invalid-completion.png");
            let key = crate::tags_db::item_key_for_path(&path);
            env.items = vec![crate::grid_item::GridItem::Image(path)];
            env.selected = Some(0);
            env.adjustment_dragging = true;
            let (handle, _driver) = crate::tag_write_worker::TagWriteHandle::controlled_for_test();
            env.tag_write_handle = Some(handle);
            env.request_auto_tag_add_for_selection(
                harness.state().as_deref().unwrap(),
                crate::app::ActionSurface::MainWindow,
            );
            assert!(env.adjustment_dragging);
            assert_eq!(
                env.tag_write_handle
                    .as_ref()
                    .unwrap()
                    .total
                    .load(std::sync::atomic::Ordering::Relaxed),
                0
            );
            assert!(env.pending_tag_undos.is_empty());
            assert_eq!(env.meta_undo.undo_len(), 0);
            assert!(!env.tags_cache.contains_key(&key));
            assert!(
                crate::tags_db::TagsDb::open()
                    .unwrap()
                    .display_tags_for_item(&key)
                    .is_empty()
            );
            assert_eq!(
                env.feedback_toasts_for_test.last().unwrap().1,
                crate::feedback::FeedbackKind::Warning
            );
            let message = &env.fs_feedback_toast.as_ref().unwrap().0;
            assert!(message.contains("手のタグに付けられなかった語 1 件"));
            assert!(message.contains(&name.chars().take(64).collect::<String>()));
        }
    }

    #[test]
    fn auto_tag_completion_invalidation_retires_same_version_pending_requests() {
        let mut env = crate::app::setup_app_for_test();
        for notification in 0..3 {
            let old = env.auto_tag_suggestions.pending_for_test("long", 7);
            match notification {
                0 => env.invalidate_tag_apply_suggestions(),
                1 => env.on_auto_tags_changed("changed-key"),
                _ => {
                    let descriptor = crate::rename_key_migration::STORES
                        .iter()
                        .find(|store| store.table == "auto_tag_hidden")
                        .unwrap();
                    let mut effects = crate::rename_key_migration::StoreMutationEffects::default();
                    effects.record_rows_changed(descriptor, 1);
                    env.apply_auto_tag_store_effects(&effects);
                }
            }
            assert!(old.send(Ok(choices())).is_err());
            assert!(env.auto_tag_suggestions.choices().is_empty());
        }
    }

    mod gpu_tests {
        use super::*;
        #[test]
        fn auto_tag_completion_snapshots_light_and_dark() {
            let mut results = egui_kittest::SnapshotResults::default();
            for (name, theme) in [
                (
                    "auto_tag_completion_light",
                    crate::os_theme::ResolvedTheme::Light,
                ),
                (
                    "auto_tag_completion_dark",
                    crate::os_theme::ResolvedTheme::Dark,
                ),
            ] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(460.0, 180.0))
                    .build_ui(move |ui| {
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        ui.label("手のタグ");
                        ui.label("#長い髪");
                        draw_auto_tag_choices(ui, &choices(), &mut None);
                    });
                harness.run();
                harness.snapshot(name);
                results.extend(harness.take_snapshot_results());
            }
            results.unwrap();
        }
    }
}
