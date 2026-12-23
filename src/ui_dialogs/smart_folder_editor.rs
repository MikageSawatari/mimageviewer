//! スマートフォルダの作成・ルール追加・管理 UI。
//!
//! 条件の正本は通常一覧の絞り込み UI。管理画面で同じ巨大フォームを再実装せず、
//! 「現在の実フォルダ + 現在の絞り込み」を確認ダイアログから OR ルールとして追加する。

use std::path::PathBuf;

use eframe::egui;

use crate::app::App;
use crate::settings::{
    FacetItemKind, SmartFolderDefinition, SmartFolderFilter, SmartFolderRule,
    SubfolderExpansionOrder,
};

const SAVABLE_KINDS: &[FacetItemKind] = &[
    FacetItemKind::Folder,
    FacetItemKind::Image,
    FacetItemKind::Video,
    FacetItemKind::Audio,
    FacetItemKind::Zip,
    FacetItemKind::Pdf,
    FacetItemKind::Archive,
];

#[derive(Clone, Debug)]
pub(crate) struct SmartFolderRuleDraft {
    pub(crate) target_id: uuid::Uuid,
    pub(crate) sources: Vec<PathBuf>,
    pub(crate) include_descendants: bool,
    pub(crate) filter: SmartFolderFilter,
    pub(crate) ignored_conditions: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct SmartFolderEditorDeferredCommit {
    definition: SmartFolderDefinition,
    rules_changed: bool,
}

fn filter_summary(filter: &SmartFolderFilter) -> Vec<String> {
    let mut parts = Vec::new();
    if !filter.name_contains.is_empty() {
        parts.push(format!("名前に「{}」を含む", filter.name_contains));
    }
    if !filter.kinds.is_empty() {
        parts.push(format!(
            "種類: {}",
            filter
                .kinds
                .iter()
                .map(|kind| kind.label())
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if !filter.extensions.is_empty() {
        parts.push(format!(
            "拡張子: {}",
            filter
                .extensions
                .iter()
                .map(|extension| format!(".{extension}"))
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if let Some(date) = filter.date_preset {
        parts.push(format!("更新日: {}", date.label()));
    }
    if let Some(size) = filter.size_preset {
        parts.push(format!("サイズ: {}", size.label()));
    }
    if filter.ratings != [true; 6] {
        let ratings = (0..=5)
            .filter(|rating| filter.ratings[*rating])
            .map(|rating| {
                if rating == 0 {
                    "未評価".to_string()
                } else {
                    format!("★{rating}")
                }
            })
            .collect::<Vec<_>>()
            .join("、");
        parts.push(format!("レーティング: {ratings}"));
    }
    if !filter.tags.is_empty() || filter.include_untagged {
        let mut tags = filter
            .tags
            .iter()
            .map(|tag| format!("#{tag}"))
            .collect::<Vec<_>>();
        if filter.include_untagged {
            tags.push("タグなし".to_string());
        }
        parts.push(format!(
            "タグ({}): {}",
            filter.tag_mode.label(),
            tags.join("、")
        ));
    }
    if !filter.edits.is_empty() {
        parts.push(format!(
            "状態: {}{}",
            filter
                .edits
                .iter()
                .map(|flag| flag.menu_label())
                .collect::<Vec<_>>()
                .join("、"),
            if filter.edit_include_descendants {
                "（子フォルダも対象）"
            } else {
                ""
            }
        ));
    }
    if parts.is_empty() {
        parts.push("追加の絞り込みなし".to_string());
    }
    parts
}

fn rule_summary(rule: &SmartFolderRule) -> String {
    let mut parts = filter_summary(&rule.filter);
    parts.insert(
        0,
        if rule.include_descendants {
            "サブフォルダを含む".to_string()
        } else {
            "このフォルダ直下のみ".to_string()
        },
    );
    parts.join(" / ")
}

fn capture_smart_folder_filter(
    facet: &crate::settings::FacetFilter,
    ratings: [bool; 6],
) -> SmartFolderFilter {
    let mut filter = SmartFolderFilter::default();
    filter.kinds = facet
        .kinds
        .iter()
        .filter(|kind| SAVABLE_KINDS.contains(kind))
        .copied()
        .collect();
    filter.extensions = facet.exts.clone();
    filter.date_preset = facet.date_preset;
    filter.size_preset = facet.size_preset;
    filter.ratings = ratings;
    filter.tags = facet.tags.clone();
    filter.tag_mode = facet.tag_mode;
    filter.include_untagged = facet.include_untagged;
    filter.edits = facet.edits.clone();
    filter.edit_include_descendants = facet.edit_include_descendants;
    filter
}

fn ignored_auto_tag_conditions(
    facet: &crate::settings::FacetFilter,
    content_categories: [bool; 5],
) -> Vec<String> {
    let mut ignored = Vec::new();
    if content_categories != [true; 5] {
        ignored.push("内容の区分".to_string());
    }
    if !facet.auto_tags.is_empty() {
        ignored.push("AI のタグ".to_string());
    }
    ignored
}

fn smart_folder_name_is_duplicate(
    definitions: &[SmartFolderDefinition],
    editing_id: uuid::Uuid,
    candidate: &str,
) -> bool {
    definitions.iter().any(|definition| {
        definition.id != editing_id && definition.name.eq_ignore_ascii_case(candidate)
    })
}

fn smart_folder_editor_commit_requested(
    text_lost_focus: bool,
    selection_requested: bool,
    open_requested: bool,
    close_requested: bool,
    escape_pressed: bool,
    window_open: bool,
    structural_action: bool,
) -> bool {
    text_lost_focus
        || selection_requested
        || open_requested
        || close_requested
        || escape_pressed
        || !window_open
        || structural_action
}

fn commit_smart_folder_editor_draft(
    definitions: &mut [SmartFolderDefinition],
    draft: &mut SmartFolderDefinition,
) -> Result<bool, &'static str> {
    normalize_smart_folder_definition_text(draft);
    if smart_folder_name_is_duplicate(definitions, draft.id, &draft.name) {
        return Err("同じ名前のスマートフォルダが既にあります");
    }
    let Some(index) = definitions
        .iter()
        .position(|definition| definition.id == draft.id)
    else {
        return Err("編集中のスマートフォルダが見つかりません");
    };
    if definitions[index] == *draft {
        return Ok(false);
    }
    definitions[index] = draft.clone();
    Ok(true)
}

fn smart_folder_editor_change_is_open_target(
    changed_id: uuid::Uuid,
    open_definition: Option<uuid::Uuid>,
) -> bool {
    open_definition == Some(changed_id)
}

impl App {
    /// 終了・トレイ退避の設定保存前に、管理画面のローカル draft を Settings へ確定する。
    ///
    /// この境界では worker / snapshot を変更しない。終了時に再走査を始めず、設定の
    /// 正規化・重複検証・Settings 反映だけを共通永続化処理へ提供する。
    pub(crate) fn commit_smart_folder_editor_draft_for_persistence(&mut self) -> bool {
        let Some(mut draft) = self.smart_folder_editor_draft.clone() else {
            return false;
        };
        let previous = self
            .settings
            .smart_folders
            .iter()
            .find(|definition| definition.id == draft.id)
            .cloned();
        match commit_smart_folder_editor_draft(&mut self.settings.smart_folders, &mut draft) {
            Ok(changed) => {
                if changed && let Some(previous) = previous {
                    // 終了時は worker を始めない。トレイ退避から復帰する場合だけ、
                    // Settings 保存後の最初の可視フレームで必要な副作用を1回適用する。
                    self.smart_folder_editor_deferred_commit =
                        Some(SmartFolderEditorDeferredCommit {
                            rules_changed: previous.rules != draft.rules,
                            definition: draft.clone(),
                        });
                }
                self.smart_folder_editor_draft = Some(draft);
                self.smart_folder_editor_name_error = None;
                changed
            }
            Err(message) => {
                self.smart_folder_editor_draft = Some(draft);
                self.smart_folder_editor_name_error = Some(message.to_string());
                crate::logger::log(format!(
                    "smart-folder editor draft was not persisted: {message}"
                ));
                false
            }
        }
    }

    pub(crate) fn apply_smart_folder_editor_deferred_commit_after_restore(&mut self) {
        let Some(commit) = self.smart_folder_editor_deferred_commit.take() else {
            return;
        };
        if commit.rules_changed {
            self.invalidate_smart_folder_definition(commit.definition.id);
        } else {
            self.update_smart_folder_presentation(commit.definition);
        }
    }

    pub(crate) fn begin_new_smart_folder(&mut self) {
        let mut number = self.settings.smart_folders.len() + 1;
        loop {
            let candidate = format!("スマートフォルダ {number}");
            if !self
                .settings
                .smart_folders
                .iter()
                .any(|definition| definition.name.eq_ignore_ascii_case(&candidate))
            {
                self.smart_folder_create_name = Some(candidate);
                break;
            }
            number += 1;
        }
    }

    pub(crate) fn open_smart_folder_manager(&mut self, selected: Option<uuid::Uuid>) {
        let selected = selected.or_else(|| {
            self.settings
                .smart_folders
                .first()
                .map(|definition| definition.id)
        });
        self.smart_folder_editor_selected = selected;
        self.smart_folder_editor_draft = selected.and_then(|id| {
            self.settings
                .smart_folders
                .iter()
                .find(|definition| definition.id == id)
                .cloned()
        });
        self.smart_folder_editor_name_error = None;
        self.show_smart_folder_editor = true;
    }

    /// 現在表示を再現できる実検索元。I/O は行わず、既存の view state だけで判定する。
    pub(crate) fn smart_folder_current_rule_source(
        &self,
    ) -> Result<(Vec<PathBuf>, bool), &'static str> {
        // Ctrl+F は通常一覧とサブ展開の両方へ適用されるが、スマートフォルダの
        // 保存条件には含めない。サブ展開を先に判定すると検索語だけを黙って
        // 捨てた広いルールになるため、検索中は常にここで拒否する。
        if self.search_filter.is_some() || self.show_search_bar {
            return Err(
                "検索中は追加できません（検索を閉じてから追加してください。名前条件は追加ダイアログで指定できます）",
            );
        }
        if self.items_are_subfolder_expansion_view {
            let roots = if self.subfolder_expansion_roots.is_empty() {
                self.subfolder_expansion_root.iter().cloned().collect()
            } else {
                self.subfolder_expansion_roots.clone()
            };
            return if roots.is_empty() {
                Err("サブ展開の検索元を特定できないため追加できません")
            } else {
                Ok((roots, true))
            };
        }
        if self.subfolder_expansion_available()
            && let Some(folder) = self.current_folder.clone()
        {
            return Ok((vec![folder], false));
        }
        Err(
            "ZIP／PDF内、検索結果、閲覧履歴など、実フォルダを検索元として特定できない表示では追加できません",
        )
    }

    pub(crate) fn begin_add_current_smart_folder_rule(&mut self, target_id: uuid::Uuid) {
        if !self
            .settings
            .smart_folders
            .iter()
            .any(|definition| definition.id == target_id)
        {
            return;
        }
        let Ok((sources, include_descendants)) = self.smart_folder_current_rule_source() else {
            return;
        };
        let facet = &self.settings.facet_filter;
        let filter = capture_smart_folder_filter(facet, self.effective_rating_filter());

        let mut ignored_conditions =
            ignored_auto_tag_conditions(facet, self.settings.content_category_filter);
        if let Some(preset) = facet.duration_preset.filter(|preset| preset.is_effective()) {
            ignored_conditions.push(format!("長さ: {}", preset.label()));
        }
        if let Some(preset) = facet
            .page_count_preset
            .filter(|preset| preset.is_effective())
        {
            ignored_conditions.push(format!("ページ数: {}", preset.label()));
        }
        if !facet.ai_models.is_empty() {
            ignored_conditions.push(format!(
                "AIモデル: {}",
                facet
                    .ai_models
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        if !facet.ai_tools.is_empty() {
            ignored_conditions.push(format!(
                "生成ツール: {}",
                facet
                    .ai_tools
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        if self.color_filter.enabled {
            ignored_conditions.push(format!(
                "画像色: {}",
                crate::color_search::hex_rgb(self.color_filter.query_rgb)
            ));
        }
        if !facet.place_keys.is_empty() {
            ignored_conditions.push("場所".to_string());
        }
        self.smart_folder_rule_draft = Some(SmartFolderRuleDraft {
            target_id,
            sources,
            include_descendants,
            filter,
            ignored_conditions,
        });
    }

    fn show_smart_folder_create_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut name) = self.smart_folder_create_name.clone() else {
            return;
        };
        let enter_pressed = self.dialog_enter_pressed(ctx);
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        let trimmed = name.trim().to_string();
        let duplicate = self
            .settings
            .smart_folders
            .iter()
            .any(|definition| definition.name.eq_ignore_ascii_case(&trimmed));
        egui::Window::new("新しいスマートフォルダ")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(ctx.content_rect().min + egui::vec2(90.0, 70.0))
            .show(ctx, |ui| {
                ui.label("名前:");
                let response = crate::ime_focus::add_singleline(ui, &mut name, None, |edit| {
                    edit.desired_width(360.0).hint_text("スマートフォルダ名")
                });
                if duplicate && !trimmed.is_empty() {
                    ui.colored_label(ui.visuals().error_fg_color, "同じ名前が既にあります");
                }
                ui.label(
                    egui::RichText::new(
                        "作成後、一覧のスマートフォルダメニューから現在の表示条件を追加します",
                    )
                    .weak(),
                );
                ui.horizontal(|ui| {
                    let can_confirm = !trimmed.is_empty() && !duplicate;
                    if ui
                        .add_enabled(can_confirm, egui::Button::new("作成"))
                        .clicked()
                        || (can_confirm && response.lost_focus() && enter_pressed)
                    {
                        confirm = true;
                    }
                    if ui.button("キャンセル").clicked() {
                        cancel = true;
                    }
                });
            });
        if confirm {
            let definition = SmartFolderDefinition::new(trimmed);
            self.smart_folder_editor_selected = Some(definition.id);
            self.settings.smart_folders.push(definition);
            self.settings.save();
            self.smart_folder_create_name = None;
        } else if cancel || escape_pressed || !open {
            self.smart_folder_create_name = None;
        } else {
            self.smart_folder_create_name = Some(name);
        }
    }

    fn show_smart_folder_rule_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.smart_folder_rule_draft.clone() else {
            return;
        };
        let Some(target_name) = self
            .settings
            .smart_folders
            .iter()
            .find(|definition| definition.id == draft.target_id)
            .map(|definition| definition.name.clone())
        else {
            self.smart_folder_rule_draft = None;
            return;
        };
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let mut open = true;
        let mut confirm = false;
        let mut cancel = false;
        egui::Window::new("現在のアイテム表示条件を追加")
            .drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_pos(ctx.content_rect().min + egui::vec2(80.0, 55.0))
            .default_width(620.0)
            .show(ctx, |ui| {
                ui.label(format!("追加先: {target_name}"));
                ui.separator();
                ui.label(egui::RichText::new("検索元").strong());
                for source in &draft.sources {
                    ui.label(source.to_string_lossy())
                        .on_hover_text(source.to_string_lossy());
                }
                ui.checkbox(&mut draft.include_descendants, "サブフォルダを含む")
                    .on_hover_text(
                        "サブ展開中は既定でONです。通常一覧で追加する場合は既定でOFFです。",
                    );
                ui.label(
                    egui::RichText::new(
                        "先に一覧でサブ展開を使うと、サブフォルダを含めた結果を確認できます",
                    )
                    .weak(),
                );
                ui.separator();
                ui.horizontal(|ui| {
                    let field_label = ui.label("名前に含む:");
                    crate::ime_focus::add_singleline(
                        ui,
                        &mut draft.filter.name_contains,
                        None,
                        |edit| edit.desired_width(320.0),
                    )
                    .labelled_by(field_label.id);
                    ui.label(egui::RichText::new("（任意）").weak());
                });
                ui.label(egui::RichText::new("保存する条件").strong());
                for summary in filter_summary(&draft.filter) {
                    ui.label(format!("・{summary}"));
                }
                if !draft.ignored_conditions.is_empty() {
                    ui.separator();
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "次の条件はファイル内容の確認または現在表示固有のため保存されません:",
                    );
                    for ignored in &draft.ignored_conditions {
                        ui.label(format!("・{ignored}"));
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("追加").clicked() {
                        confirm = true;
                    }
                    if ui.button("キャンセル").clicked() {
                        cancel = true;
                    }
                });
            });
        if confirm {
            draft.filter.name_contains = draft.filter.name_contains.trim().to_string();
            let target_id = draft.target_id;
            let rules_to_add: Vec<_> = draft
                .sources
                .into_iter()
                .map(|source| {
                    SmartFolderRule::new(source, draft.include_descendants, draft.filter.clone())
                })
                .collect();
            if let Some(definition) = self
                .settings
                .smart_folders
                .iter_mut()
                .find(|definition| definition.id == target_id)
            {
                definition.rules.extend(rules_to_add.iter().cloned());
                self.settings.save();
                self.invalidate_smart_folder_definition(target_id);
                // 管理ダイアログが同時に開いている場合、そのローカル draft にも同じ
                // 追加を反映する。古い draft を後で確定して新規ルールを消さない。
                if let Some(editor_draft) = self
                    .smart_folder_editor_draft
                    .as_mut()
                    .filter(|editor_draft| editor_draft.id == target_id)
                {
                    editor_draft.rules.extend(rules_to_add);
                }
            }
            self.smart_folder_rule_draft = None;
        } else if cancel || escape_pressed || !open {
            self.smart_folder_rule_draft = None;
        } else {
            self.smart_folder_rule_draft = Some(draft);
        }
    }

    pub(crate) fn show_smart_folder_editor_dialog(&mut self, ctx: &egui::Context) {
        self.show_smart_folder_create_dialog(ctx);
        self.show_smart_folder_rule_dialog(ctx);
        if !self.show_smart_folder_editor {
            return;
        }

        if self.smart_folder_editor_selected.is_none() {
            self.smart_folder_editor_selected = self
                .settings
                .smart_folders
                .first()
                .map(|definition| definition.id);
        }
        let selected_id = self.smart_folder_editor_selected;
        let selected_index = selected_id.and_then(|id| {
            self.settings
                .smart_folders
                .iter()
                .position(|definition| definition.id == id)
        });
        if self
            .smart_folder_editor_draft
            .as_ref()
            .map(|draft| draft.id)
            != selected_id
        {
            self.smart_folder_editor_draft =
                selected_index.map(|index| self.settings.smart_folders[index].clone());
            self.smart_folder_editor_name_error = None;
        }
        let mut draft = self.smart_folder_editor_draft.clone();

        let mut open = true;
        let mut close_requested = false;
        let mut create_requested = false;
        let mut select_requested = None;
        let mut definition_swap = None;
        let mut delete_requested = None;
        let mut rule_remove = None;
        let mut rule_swap = None;
        let mut open_definition = None;
        let mut invalidated_definition = None;
        let mut presentation_updated_definition = None;
        let mut deleted_definition = None;
        let mut normalize_definition_text = false;
        let escape_pressed = self.dialog_escape_pressed(ctx);
        let dialog_pos = ctx.content_rect().min + egui::vec2(48.0, 32.0);

        egui::Window::new("スマートフォルダ").drag_area(egui::WindowDrag::Anywhere)
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_pos(dialog_pos)
            .default_size(egui::vec2(900.0, 650.0))
            .min_size(
                smart_folder_min_size(ctx.content_rect().size()),
            )
            .show(ctx, |ui| {
                // 一覧部分だけが可変高を所有する。ScrollArea に高さ上限を渡さないと、
                // 内容高が Window の最小高になり、縦方向へ縮められなくなる。
                let draw_footer = |ui: &mut egui::Ui| {
                    let mut close_requested = false;
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("閉じる").clicked() {
                            close_requested = true;
                        }
                        ui.label(
                            egui::RichText::new("開く／更新時に実フォルダを再走査します").weak(),
                        );
                    });
                    close_requested
                };
                let footer = super::measured_footer::MeasuredFooter::new(ui, draw_footer);
                let body_height = footer.body_height_at_least(ui, 180.0);
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(
                        egui::vec2(220.0, body_height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            super::measured_footer::MeasuredFooter::column(
                                ui, "smart_left", body_height, |ui| {
                                ui.set_max_size(egui::vec2(220.0, body_height));
                                ui.horizontal(|ui| {
                                    if ui.button("新規").clicked() {
                                        create_requested = true;
                                    }
                                    let can_move = selected_index.is_some();
                                    if ui
                                        .add_enabled(
                                            can_move && selected_index != Some(0),
                                            egui::Button::new("↑"),
                                        )
                                        .clicked()
                                    {
                                        let index = selected_index.unwrap();
                                        definition_swap = Some((index, index - 1));
                                    }
                                    if ui
                                        .add_enabled(
                                            selected_index.is_some_and(|index| {
                                                index + 1 < self.settings.smart_folders.len()
                                            }),
                                            egui::Button::new("↓"),
                                        )
                                        .clicked()
                                    {
                                        let index = selected_index.unwrap();
                                        definition_swap = Some((index, index + 1));
                                    }
                                    if ui
                                        .add_enabled(can_move, egui::Button::new("削除"))
                                        .clicked()
                                    {
                                        delete_requested = selected_id;
                                    }
                                });
                                ui.separator();
                                let list_height = ui.available_height().max(0.0);
                                egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
                                    .id_salt("smart_folder_definition_list")
                                    .auto_shrink([false, false])
                                    .min_scrolled_height(0.0)
                                        .max_height(list_height)
                                    .show(ui, |ui| {
                                        if self.settings.smart_folders.is_empty() {
                                            ui.label(egui::RichText::new("(未登録)").weak());
                                        }
                                        for definition in &self.settings.smart_folders {
                                            if ui
                                                .selectable_label(
                                                    selected_id == Some(definition.id),
                                                    &definition.name,
                                                )
                                                .on_hover_text(format!(
                                                    "{} 件の表示条件",
                                                    definition.rules.len()
                                                ))
                                                .clicked()
                                            {
                                                select_requested = Some(definition.id);
                                            }
                                        }
                                    });
                            });
                        },
                    );

                    ui.separator();
                    let right_size = egui::vec2(ui.available_width(), body_height);
                    ui.allocate_ui_with_layout(
                        right_size,
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            super::measured_footer::MeasuredFooter::column(
                                ui, "smart_right", body_height, |ui| {
                                ui.set_max_size(right_size);
                                if let Some(definition) = draft.as_mut() {
                                    ui.horizontal(|ui| {
                                        let field_label = ui.label("名前:");
                                        if crate::ime_focus::add_singleline(
                                            ui,
                                            &mut definition.name,
                                            None,
                                            |edit| edit,
                                        ).labelled_by(field_label.id)
                                        .lost_focus()
                                        {
                                            normalize_definition_text = true;
                                        }
                                        if ui
                                            .add_enabled(
                                                !definition.rules.is_empty(),
                                                egui::Button::new("開く"),
                                            )
                                            .on_hover_text(if definition.rules.is_empty() {
                                                "現在の一覧から表示条件を追加してください"
                                            } else {
                                                "スマートフォルダを開きます"
                                            })
                                            .clicked()
                                        {
                                            open_definition = Some(definition.id);
                                        }
                                    });
                                    if let Some(error) = self.smart_folder_editor_name_error.as_deref() {
                                        ui.colored_label(ui.visuals().error_fg_color, error);
                                    }
                                    ui.add_space(4.0);
                                    let field_label = ui.label(egui::RichText::new("並び方").strong());
                                    ui.horizontal_wrapped(|ui| {
                                        egui::ComboBox::from_id_salt("smart_folder_grouping")
                                            .selected_text(definition.grouping.label())
                                            .show_ui(ui, |ui| {
                                                for &grouping in SubfolderExpansionOrder::all() {
                                                    ui.selectable_value(
                                                        &mut definition.grouping,
                                                        grouping,
                                                        grouping.label(),
                                                    );
                                                }
                                            }).response.labelled_by(field_label.id);
                                        ui.label(
                                            egui::RichText::new(
                                                "表示形式とソート順は現在の一覧設定を使います",
                                            )
                                            .weak(),
                                        );
                                    });

                                    ui.separator();
                                    ui.label(egui::RichText::new("保存した表示条件").strong());
                                    ui.label(
                                        egui::RichText::new(
                                            "条件はスマートフォルダメニューの「現在のアイテム表示条件を追加」から登録します。複数条件はORで結合されます。",
                                        )
                                        .weak(),
                                    );
                                    let rule_list_height = ui.available_height().max(0.0);
                                    egui::ScrollArea::vertical().scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Always, ..Default::default() })
                                        .id_salt("smart_folder_rule_list")
                                        .auto_shrink([false, false])
                                        .min_scrolled_height(0.0)
                                            .max_height(rule_list_height)
                                        .show(ui, |ui| {
                                            if definition.rules.is_empty() {
                                                ui.add_space(20.0);
                                                ui.centered_and_justified(|ui| {
                                                    ui.label("まだ表示条件がありません");
                                                });
                                            }
                                            let rule_count = definition.rules.len();
                                            for (index, rule) in definition.rules.iter_mut().enumerate() {
                                                egui::Frame::group(ui.style()).show(ui, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.checkbox(&mut rule.enabled, "有効");
                                                        ui.label(
                                                            egui::RichText::new(
                                                                rule.source.to_string_lossy(),
                                                            )
                                                            .strong(),
                                                        )
                                                        .on_hover_text(rule.source.to_string_lossy());
                                                        if ui.small_button("↑").clicked() && index > 0 {
                                                            rule_swap = Some((index, index - 1));
                                                        }
                                                        if ui.small_button("↓").clicked()
                                                            && index + 1 < rule_count
                                                        {
                                                            rule_swap = Some((index, index + 1));
                                                        }
                                                        if ui.small_button("削除").clicked() {
                                                            rule_remove = Some(index);
                                                        }
                                                    });
                                                    ui.checkbox(
                                                        &mut rule.include_descendants,
                                                        "サブフォルダを含む",
                                                    );
                                                    ui.horizontal(|ui| {
                                                        let field_label = ui.label("名前に含む:");
                                                        if crate::ime_focus::add_singleline(
                                                            ui,
                                                            &mut rule.filter.name_contains,
                                                            None,
                                                            |edit| edit.desired_width(240.0),
                                                        ).labelled_by(field_label.id)
                                                            .lost_focus()
                                                        {
                                                            normalize_definition_text = true;
                                                        }
                                                    });
                                                    ui.label(
                                                        egui::RichText::new(rule_summary(rule))
                                                            .small()
                                                            .weak(),
                                                    );
                                                });
                                                ui.add_space(4.0);
                                            }
                                        });
                                } else {
                                    ui.centered_and_justified(|ui| {
                                        ui.label("左の一覧から選ぶか、「新規」を押してください");
                                    });
                                }
                            });
                        },
                    );
                });

                close_requested = footer.show(ui, draw_footer);
            });

        let mut dirty = false;
        let structural_action = rule_swap.is_some()
            || rule_remove.is_some()
            || definition_swap.is_some()
            || delete_requested.is_some()
            || create_requested;
        let commit_requested = smart_folder_editor_commit_requested(
            normalize_definition_text,
            select_requested.is_some(),
            open_definition.is_some(),
            close_requested,
            escape_pressed,
            open,
            structural_action,
        );
        let mut commit_blocked = false;
        if let (Some(index), Some(mut updated)) = (selected_index, draft) {
            if let Some((a, b)) = rule_swap {
                updated.rules.swap(a, b);
            }
            if let Some(index) = rule_remove
                && index < updated.rules.len()
            {
                updated.rules.remove(index);
            }
            // TextEdit の内容を毎フレーム trim / 既定名へ置換すると、末尾空白を
            // 入力できず、全選択→Delete→打ち直しも壊れる。フォーカス移動や
            // ダイアログ操作で編集を確定するときだけ正規化する。
            if commit_requested {
                let previous = self.settings.smart_folders.get(index).cloned();
                match commit_smart_folder_editor_draft(
                    &mut self.settings.smart_folders,
                    &mut updated,
                ) {
                    Ok(changed) => {
                        self.smart_folder_editor_name_error = None;
                        if changed && let Some(previous) = previous {
                            // 走査結果を決めるのは rules だけ。表示名や並び方の変更で
                            // 実フォルダ snapshot を破棄しない。
                            if previous.rules != updated.rules {
                                invalidated_definition = Some(updated.id);
                            } else {
                                presentation_updated_definition = Some(updated.clone());
                            }
                            dirty = true;
                        }
                    }
                    Err(message) => {
                        self.smart_folder_editor_name_error = Some(message.to_string());
                        commit_blocked = true;
                    }
                }
            }
            self.smart_folder_editor_draft = Some(updated);
        }
        if !commit_blocked && let Some((a, b)) = definition_swap {
            self.settings.smart_folders.swap(a, b);
            dirty = true;
        }
        if !commit_blocked && let Some(id) = select_requested {
            self.smart_folder_editor_selected = Some(id);
            self.smart_folder_editor_draft = self
                .settings
                .smart_folders
                .iter()
                .find(|definition| definition.id == id)
                .cloned();
            self.smart_folder_editor_name_error = None;
        }
        if create_requested && !commit_blocked {
            self.begin_new_smart_folder();
        }
        if !commit_blocked && let Some(id) = delete_requested {
            self.smart_folder_delete_confirm = Some(id);
        }

        if let Some(id) = self.smart_folder_delete_confirm {
            let target = self
                .settings
                .smart_folders
                .iter()
                .find(|definition| definition.id == id)
                .map(|definition| definition.name.clone());
            if let Some(name) = target {
                let mut confirmed = false;
                let mut cancel = false;
                let response = egui::Modal::new(egui::Id::unique("smart_folder_delete_confirm"))
                    .show(ctx, |ui| {
                        ui.heading("スマートフォルダを削除");
                        ui.label(format!(
                            "「{name}」を削除します。実ファイルは削除されません。"
                        ));
                        ui.horizontal(|ui| {
                            if ui.button("削除").clicked() {
                                confirmed = true;
                            }
                            if ui.button("キャンセル").clicked() {
                                cancel = true;
                            }
                        });
                    });
                if confirmed {
                    if let Some(index) = self
                        .settings
                        .smart_folders
                        .iter()
                        .position(|definition| definition.id == id)
                    {
                        self.settings.smart_folders.remove(index);
                        self.smart_folder_editor_selected = self
                            .settings
                            .smart_folders
                            .get(index.min(self.settings.smart_folders.len().saturating_sub(1)))
                            .map(|definition| definition.id);
                        self.smart_folder_editor_draft =
                            self.smart_folder_editor_selected.and_then(|selected| {
                                self.settings
                                    .smart_folders
                                    .iter()
                                    .find(|definition| definition.id == selected)
                                    .cloned()
                            });
                        self.smart_folder_editor_name_error = None;
                        deleted_definition = Some(id);
                        dirty = true;
                    }
                    self.smart_folder_delete_confirm = None;
                } else if cancel || response.should_close() {
                    self.smart_folder_delete_confirm = None;
                }
            } else {
                self.smart_folder_delete_confirm = None;
            }
        }

        if dirty {
            self.settings.save();
        }
        let open_definition = (!commit_blocked).then_some(open_definition).flatten();
        if let Some(id) = invalidated_definition {
            if smart_folder_editor_change_is_open_target(id, open_definition) {
                // 続く open が最終的な再走査を1回だけ開始する。ここでは古い
                // snapshot / worker の無効化だけを行う。
                self.invalidate_smart_folder_definition_without_reopen(id);
            } else {
                self.invalidate_smart_folder_definition(id);
            }
        }
        if let Some(definition) = presentation_updated_definition {
            if smart_folder_editor_change_is_open_target(definition.id, open_definition) {
                // open が新定義で再走査するため、表示情報だけ同期してprepareは始めない。
                self.update_smart_folder_presentation_without_reprepare(definition);
            } else {
                self.update_smart_folder_presentation(definition);
            }
        }
        if let Some(id) = deleted_definition {
            self.forget_smart_folder_definition(id);
        }
        if let Some(id) = open_definition {
            let refresh =
                self.items_are_smart_folder_view && self.current_smart_folder_id == Some(id);
            if refresh {
                let _ = self.refresh_smart_folder_staged(id);
            } else {
                self.open_smart_folder_from_navigation(id, false);
            }
        }
        if !commit_blocked && (escape_pressed || close_requested || !open) {
            self.show_smart_folder_editor = false;
            self.smart_folder_editor_draft = None;
            self.smart_folder_editor_name_error = None;
            self.smart_folder_delete_confirm = None;
        }
    }
}

fn normalize_smart_folder_definition_text(definition: &mut crate::settings::SmartFolderDefinition) {
    definition.name = definition.name.trim().to_string();
    if definition.name.is_empty() {
        definition.name = "スマートフォルダ".to_string();
    }
    for rule in &mut definition.rules {
        rule.filter.name_contains = rule.filter.name_contains.trim().to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_facet_1036_smart_folder_reports_only_effective_ignored_page_counts() {
        use crate::settings::FacetPageCountPreset;

        let mut app = crate::app::setup_app_for_test();
        let definition = SmartFolderDefinition::new("ページ数の確認");
        let id = definition.id;
        app.settings.smart_folders.push(definition);
        app.items_are_subfolder_expansion_view = true;
        app.subfolder_expansion_roots = vec![PathBuf::from(r"C:\page_facet_1036")];
        for (preset, expected) in [
            (
                FacetPageCountPreset::Pages21To50,
                Some("ページ数: 21〜50ページ"),
            ),
            (
                FacetPageCountPreset::Range {
                    min: Some(21),
                    max: Some(100),
                },
                Some("ページ数: 21〜100ページ"),
            ),
            (
                FacetPageCountPreset::Range {
                    min: None,
                    max: None,
                },
                None,
            ),
        ] {
            app.settings.facet_filter.page_count_preset = Some(preset);
            app.begin_add_current_smart_folder_rule(id);
            let draft = app.smart_folder_rule_draft.as_ref().expect("rule draft");
            let page_conditions: Vec<_> = draft
                .ignored_conditions
                .iter()
                .filter(|condition| condition.starts_with("ページ数:"))
                .map(String::as_str)
                .collect();
            assert_eq!(page_conditions, expected.into_iter().collect::<Vec<_>>());
        }
    }

    #[test]
    fn rule_summary_distinguishes_recursive_video_rule() {
        let mut filter = SmartFolderFilter::default();
        filter.kinds.insert(FacetItemKind::Video);
        filter.extensions.insert("mp4".into());
        let rule = SmartFolderRule::new(PathBuf::from(r"C:\Videos"), true, filter);
        let summary = rule_summary(&rule);
        assert!(summary.contains("サブフォルダを含む"));
        assert!(summary.contains("動画"));
        assert!(summary.contains(".mp4"));
    }

    #[test]
    fn captured_filter_keeps_only_explicit_kind_conditions() {
        let unrestricted = capture_smart_folder_filter(&Default::default(), [true; 6]);
        assert!(unrestricted.kinds.is_empty());

        let mut facet = crate::settings::FacetFilter::default();
        facet.kinds.insert(FacetItemKind::Video);
        facet.exts.insert("mp4".into());
        let videos = capture_smart_folder_filter(&facet, [true; 6]);
        assert_eq!(videos.kinds, [FacetItemKind::Video].into_iter().collect());
        assert_eq!(videos.extensions, ["mp4".to_string()].into_iter().collect());
    }

    #[test]
    fn captured_filter_excludes_ai_tags_and_reports_unsaved_auto_conditions() {
        let mut facet = crate::settings::FacetFilter::default();
        facet.tags.insert("hand tag".to_string());
        facet.auto_tags.insert("long_hair".to_string());
        facet.tag_mode = crate::settings::FacetTagMode::All;
        facet.include_untagged = true;

        let captured = capture_smart_folder_filter(&facet, [true; 6]);
        assert_eq!(
            captured.tags,
            ["hand tag".to_string()].into_iter().collect()
        );
        assert_eq!(captured.tag_mode, crate::settings::FacetTagMode::All);
        assert!(captured.include_untagged);
        assert_eq!(
            ignored_auto_tag_conditions(&facet, [true, true, true, false, false]),
            ["内容の区分", "AI のタグ"]
        );
        facet.auto_tags.clear();
        assert!(ignored_auto_tag_conditions(&facet, [true; 5]).is_empty());
    }

    #[test]
    fn smart_folder_text_is_normalized_only_when_edit_is_committed() {
        let mut definition = crate::settings::SmartFolderDefinition::new("旅行 写真 ");
        let mut rule = SmartFolderRule::new(
            PathBuf::from(r"C:\Photos"),
            false,
            SmartFolderFilter::default(),
        );
        rule.filter.name_contains = "東方 紅魔郷 ".into();
        definition.rules.push(rule);

        // TextEdit 中に保持すべき raw 値。内部空白も末尾空白もここでは消さない。
        assert_eq!(definition.name, "旅行 写真 ");
        assert_eq!(definition.rules[0].filter.name_contains, "東方 紅魔郷 ");

        normalize_smart_folder_definition_text(&mut definition);
        assert_eq!(definition.name, "旅行 写真");
        assert_eq!(definition.rules[0].filter.name_contains, "東方 紅魔郷");

        definition.name.clear();
        normalize_smart_folder_definition_text(&mut definition);
        assert_eq!(definition.name, "スマートフォルダ");
    }

    #[test]
    fn editor_keeps_text_changes_as_draft_until_a_commit_boundary() {
        assert!(
            !smart_folder_editor_commit_requested(false, false, false, false, false, true, false),
            "a TextEdit changed frame alone must not synchronously save or invalidate a scan"
        );
        assert!(smart_folder_editor_commit_requested(
            true, false, false, false, false, true, false
        ));
        assert!(smart_folder_editor_commit_requested(
            false, true, false, false, false, true, false
        ));
        assert!(smart_folder_editor_commit_requested(
            false, false, false, true, false, true, false
        ));
    }

    #[test]
    fn rename_rejects_case_insensitive_duplicate_but_allows_current_name() {
        let current = SmartFolderDefinition::new("動画");
        let other = SmartFolderDefinition::new("Recent");
        let definitions = vec![current.clone(), other];

        assert!(smart_folder_name_is_duplicate(
            &definitions,
            current.id,
            "RECENT"
        ));
        assert!(!smart_folder_name_is_duplicate(
            &definitions,
            current.id,
            "動画"
        ));
    }

    #[test]
    fn persistence_commit_normalizes_valid_draft_without_starting_side_effects() {
        let mut saved = SmartFolderDefinition::new("旧名");
        saved.rules.push(SmartFolderRule::new(
            PathBuf::from(r"C:\Photos"),
            false,
            SmartFolderFilter::default(),
        ));
        let mut draft = saved.clone();
        draft.name = " 新しい名前 ".into();
        draft.grouping = SubfolderExpansionOrder::FolderGrouped;
        draft.rules[0].include_descendants = true;
        draft.rules[0].filter.name_contains = " 旅行 ".into();
        let mut definitions = vec![saved];

        assert_eq!(
            commit_smart_folder_editor_draft(&mut definitions, &mut draft),
            Ok(true)
        );
        assert_eq!(definitions[0], draft);
        assert_eq!(draft.name, "新しい名前");
        assert_eq!(draft.rules[0].filter.name_contains, "旅行");
    }

    #[test]
    fn persistence_commit_rejects_duplicate_name_without_overwriting_saved_definition() {
        let saved = SmartFolderDefinition::new("写真");
        let other = SmartFolderDefinition::new("動画");
        let mut draft = saved.clone();
        draft.name = " 動画 ".into();
        let mut definitions = vec![saved.clone(), other];

        assert!(commit_smart_folder_editor_draft(&mut definitions, &mut draft).is_err());
        assert_eq!(definitions[0], saved);
    }

    #[test]
    fn open_target_defers_change_side_effect_to_single_final_worker() {
        let id = uuid::Uuid::new_v4();
        assert!(smart_folder_editor_change_is_open_target(id, Some(id)));
        assert!(!smart_folder_editor_change_is_open_target(id, None));
        assert!(!smart_folder_editor_change_is_open_target(
            id,
            Some(uuid::Uuid::new_v4())
        ));
    }
}

fn smart_folder_min_size(screen: egui::Vec2) -> egui::Vec2 {
    egui::vec2(
        if screen.x >= 720.0 {
            720.0
        } else {
            (screen.x - 32.0).max(0.0)
        },
        if screen.y >= 460.0 {
            460.0
        } else {
            (screen.y - 64.0).max(0.0)
        },
    )
}

#[cfg(test)]
mod minimum_size_review_tests {
    use super::*;

    #[test]
    fn minimum_stays_720_by_460_when_the_screen_fits() {
        assert_eq!(
            smart_folder_min_size(egui::vec2(740.0, 500.0)),
            egui::vec2(720.0, 460.0)
        );
        assert_eq!(
            smart_folder_min_size(egui::vec2(546.5, 307.0)),
            egui::vec2(514.5, 243.0)
        );
    }

    #[test]
    fn registered_and_duplicate_name_windows_keep_footer_inside() {
        for duplicate in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let definition = crate::settings::SmartFolderDefinition::new("Registered");
            let id = definition.id;
            app.settings.smart_folders.push(definition);
            app.open_smart_folder_manager(Some(id));
            if duplicate {
                app.settings
                    .smart_folders
                    .push(crate::settings::SmartFolderDefinition::new("Other"));
                app.smart_folder_editor_draft.as_mut().unwrap().name = "Other".into();
                app.smart_folder_editor_name_error = Some("同じ名前が既にあります".into());
            }
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(546.5, 307.0))
                .build_ui_state(
                    |ui, app: &mut crate::app::AppTestEnvForTest| {
                        app.show_smart_folder_editor_dialog(ui.ctx());
                    },
                    app,
                );
            h.run_steps(8);
            let title = egui::Atoms::new("スマートフォルダ");
            let window = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique(title.text())))
                .unwrap();
            assert!(window.width() <= 546.5 + 1.0);
            let (_, footer, _, _) = h
                .ctx
                .data(|data| {
                    data.get_temp::<(egui::Rect, egui::Rect, egui::Rect, f32)>(egui::Id::new(
                        "measured_footer_geometry",
                    ))
                })
                .unwrap();
            assert!(window.expand(1.0).contains_rect(footer));
            assert!(h.ctx.content_rect().expand(1.0).contains_rect(footer));
        }
    }
}
