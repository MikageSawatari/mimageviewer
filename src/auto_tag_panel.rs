//! Pure display widget. Actions retain the English key and the shown label.
use crate::auto_tag_display_cache::AutoTagDisplayValue;
use crate::auto_tags::AutoTagCategory;
use crate::settings::AutoTagNameMode;
use crate::tag_dictionary::TagDictionary;
use eframe::egui;

pub(crate) enum AutoTagPanelAction {
    Copy(Vec<(String, String)>),
    Hide(Vec<String>),
    Restore(Vec<String>),
    Search(String),
}

/// A frame-local projection of the reader's score DESC, tag ASC order.
/// `None` is the hidden list, which has no category rows or scores.
#[derive(Debug)]
struct AutoTagGroup<'a> {
    category: Option<AutoTagCategory>,
    name: String,
    members: Vec<(&'a str, f64)>,
}

fn group_auto_tags<'a>(
    tags: impl IntoIterator<Item = (Option<AutoTagCategory>, &'a str, f64)>,
    dictionary: &TagDictionary,
    mode: AutoTagNameMode,
) -> Vec<AutoTagGroup<'a>> {
    let mut groups: Vec<AutoTagGroup<'a>> = Vec::new();
    let mut indices = std::collections::HashMap::new();
    for (category, tag, score) in tags {
        let name = dictionary.display_name(tag, mode).into_owned();
        let key = (category, crate::tags_db::normalize_tag_key(&name));
        let index = *indices.entry(key).or_insert_with(|| {
            groups.push(AutoTagGroup {
                category,
                name,
                members: Vec::new(),
            });
            groups.len() - 1
        });
        groups[index].members.push((tag, score));
    }
    groups
}

fn copy_all_tags(groups: &[AutoTagGroup<'_>]) -> Vec<(String, String)> {
    // Groups retain the reader's score order, independently of category row order.
    // Freeze one spelling per hand-tag key before execution can exclude any terms.
    let mut names = std::collections::HashMap::new();
    let mut tags = Vec::new();
    for group in groups {
        let name = names
            .entry(crate::tags_db::normalize_tag_key(&group.name))
            .or_insert(group.name.as_str());
        tags.extend(
            group
                .members
                .iter()
                .map(|(tag, _)| ((*tag).to_owned(), (*name).to_owned())),
        );
    }
    tags
}

impl AutoTagGroup<'_> {
    fn terms(&self) -> Vec<String> {
        self.members
            .iter()
            .map(|(tag, _)| (*tag).to_owned())
            .collect()
    }

    fn copy_tags(&self) -> Vec<(String, String)> {
        self.members
            .iter()
            .map(|(tag, _)| ((*tag).to_owned(), self.name.clone()))
            .collect()
    }

    fn search_term(&self) -> String {
        if self.members.len() == 1 {
            self.members[0].0.to_owned()
        } else {
            self.name.clone()
        }
    }

    fn tooltip(&self, mode: AutoTagNameMode) -> String {
        let (tag, score) = self.members[0];
        if self.members.len() == 1 {
            // Preserve the released single-term tooltip, including its line break.
            if mode == AutoTagNameMode::Both {
                format!("{tag}\n確からしさ: {:.1}%", score * 100.0)
            } else {
                format!("確からしさ: {:.1}%", score * 100.0)
            }
        } else if mode == AutoTagNameMode::Both {
            self.members
                .iter()
                .map(|(tag, score)| format!("{tag} 確からしさ: {:.1}%", score * 100.0))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            format!(
                "確からしさ: {:.1}%\n同じ名前の AI のタグ {} 個をまとめています",
                score * 100.0,
                self.members.len()
            )
        }
    }
}

pub(crate) fn draw_auto_tag_section(
    ui: &mut egui::Ui,
    value: &AutoTagDisplayValue,
    dictionary: &TagDictionary,
    mode: AutoTagNameMode,
    book: bool,
) -> Vec<AutoTagPanelAction> {
    let Some(item) = &value.item else {
        return Vec::new();
    };
    let groups = group_auto_tags(
        item.tags
            .iter()
            .map(|tag| (Some(tag.category), tag.tag.as_str(), tag.score)),
        dictionary,
        mode,
    );
    let hidden_groups = group_auto_tags(
        item.hidden_tags
            .iter()
            .map(|tag| (None, tag.tag.as_str(), 0.0)),
        dictionary,
        mode,
    );
    ui.push_id((&item.item_key, book), |ui| {
    let mut actions = Vec::new();
    ui.horizontal_wrapped(|ui| {
        ui.strong("AI のタグ");
        if book { ui.weak("この本の表紙"); }
        if value.is_stale() { ui.weak("古い").on_hover_text("画像・表紙・回転が作成時と異なります。作り直すと更新できます。"); }
        if !item.tags.is_empty() && ui.small_button("すべて手のタグとしてコピー").clicked() {
            actions.push(AutoTagPanelAction::Copy(copy_all_tags(&groups)));
        }
    });
    for (category, label) in [(AutoTagCategory::Character, "キャラクター"),
        (AutoTagCategory::Copyright, "作品名"), (AutoTagCategory::General, "一般")] {
        let tags: Vec<_> = groups.iter().filter(|group| group.category == Some(category)).collect();
        if tags.is_empty() { continue; }
        ui.horizontal_wrapped(|ui| {
            ui.weak(label);
            for group in tags {
                let name = &group.name;
                let response = ui.add(crate::ui_metadata_panel::metadata_tag_button(
                    egui::RichText::new(format!("AI {name}")).small(),
                    crate::ui_metadata_panel::TagButtonState::On));
                response.clone().on_hover_text(group.tooltip(mode));
                response.context_menu(|ui| {
                    if ui.button("手のタグとしてコピー").clicked() {
                        actions.push(AutoTagPanelAction::Copy(group.copy_tags()));
                        ui.close();
                    }
                    if ui.button("この AI のタグを外す").clicked() {
                        actions.push(AutoTagPanelAction::Hide(group.terms()));
                        ui.close();
                    }
                    if ui.button("このタグで探す").clicked() {
                        actions.push(AutoTagPanelAction::Search(group.search_term()));
                        ui.close();
                    }
                });
            }
        });
    }
    if item.tags.is_empty() { ui.weak("表示する語はありません"); }
    let ratings = [item.ratings.general, item.ratings.sensitive, item.ratings.questionable, item.ratings.explicit];
    let category = crate::content_category_filter::category_bucket(&item.ratings);
    ui.label(format!("内容の区分: {}", crate::content_category_filter::CATEGORY_LABELS[category])).on_hover_text(format!(
        "AI が推定した区分\n全年齢: {:.1}%\nやや注意: {:.1}%\n成人向け寄り: {:.1}%\n成人向け: {:.1}%",
        ratings[0] * 100.0, ratings[1] * 100.0, ratings[2] * 100.0, ratings[3] * 100.0));
    if !item.hidden_tags.is_empty() {
        egui::CollapsingHeader::new(format!("外した AI のタグ ({})", hidden_groups.len()))
            .id_salt("hidden-auto-tags").show(ui, |ui| {
            for group in &hidden_groups {
                ui.horizontal_wrapped(|ui| {
                    ui.label(&group.name);
                    if ui.small_button("戻す").clicked() { actions.push(AutoTagPanelAction::Restore(group.terms())); }
                });
            }
        });
    }
    actions
    }).inner
}

/// Synthetic, deterministic data for headless UI snapshots (no DB/model/file reads).
pub fn draw_auto_tag_snapshot_fixture(ui: &mut egui::Ui, mode: AutoTagNameMode, stale: bool) {
    draw_auto_tag_section(
        ui,
        &snapshot_value(stale),
        &TagDictionary::bundled(0),
        mode,
        false,
    );
}

/// Manual-only data: general dictionary words, no character/copyright or real files.
pub(crate) fn draw_auto_tag_manual_fixture(ui: &mut egui::Ui) {
    use crate::auto_tags::{AutoItem, AutoTag, AutoTagHidden, AutoTagRatings, AutoTagRecord};
    let dictionary = TagDictionary::bundled(0);
    let value = AutoTagDisplayValue {
        item: Some(AutoItem {
            item_key: "manual-general-tags".into(),
            record: AutoTagRecord {
                run_id: 1,
                model_id: "manual".into(),
                vocab_version: dictionary.vocab().into(),
                score_floor: 0.2,
                mtime: Some(10),
                size: Some(20),
                cover_ref: Some(String::new()),
                rotation: Some(0),
                created_at: 1,
            },
            ratings: AutoTagRatings {
                general: 0.98,
                sensitive: 0.01,
                questionable: 0.005,
                explicit: 0.005,
            },
            tags: [
                ("long_hair", "長い髪", 0.98),
                ("smile", "笑顔", 0.96),
                ("blue_sky", "青空", 0.94),
                ("outdoors", "屋外", 0.92),
                ("flower", "花", 0.90),
                ("dress", "ドレス", 0.88),
            ]
            .into_iter()
            .map(|(tag, japanese, score)| {
                // Fail regeneration if a dictionary edit changes the reviewed public words.
                assert_eq!(dictionary.japanese_name(tag), Some(japanese));
                assert_eq!(dictionary.category(tag), Some(AutoTagCategory::General));
                AutoTag {
                    tag: tag.into(),
                    category: AutoTagCategory::General,
                    score,
                }
            })
            .collect(),
            hidden_tags: vec![AutoTagHidden {
                tag: "blue_eyes".into(),
                hidden_at: 1,
            }],
        }),
        current: Some(crate::auto_tag_display_cache::CurrentAutoTagSource {
            signature: crate::ai_caption_db::FileSignature {
                mtime_ms: 10,
                size: 20,
            },
            cover_ref: String::new(),
        }),
        rotation: crate::rotation_db::Rotation::None,
    };
    draw_auto_tag_section(ui, &value, &dictionary, AutoTagNameMode::Japanese, false);
}

fn snapshot_value(stale: bool) -> AutoTagDisplayValue {
    use crate::auto_tags::{AutoItem, AutoTag, AutoTagHidden, AutoTagRatings, AutoTagRecord};
    let dictionary = TagDictionary::bundled(0);
    AutoTagDisplayValue {
        item: Some(AutoItem {
            item_key: "fixture".into(),
            record: AutoTagRecord {
                run_id: 1,
                model_id: "fixture".into(),
                vocab_version: dictionary.vocab().into(),
                score_floor: 0.2,
                mtime: Some(10),
                size: Some(20),
                cover_ref: Some(String::new()),
                rotation: Some(0),
                created_at: 1,
            },
            ratings: AutoTagRatings {
                general: 0.15,
                sensitive: 0.8,
                questionable: 0.25,
                explicit: 0.03,
            },
            tags: vec![
                AutoTag {
                    tag: "hatsune_miku".into(),
                    category: AutoTagCategory::Character,
                    score: 0.93,
                },
                AutoTag {
                    tag: "vocaloid".into(),
                    category: AutoTagCategory::Copyright,
                    score: 0.86,
                },
                AutoTag {
                    tag: "long_hair".into(),
                    category: AutoTagCategory::General,
                    score: 0.91,
                },
                AutoTag {
                    tag: "unknown_word".into(),
                    category: AutoTagCategory::General,
                    score: 0.61,
                },
            ],
            hidden_tags: vec![AutoTagHidden {
                tag: "blue_eyes".into(),
                hidden_at: 1,
            }],
        }),
        current: Some(crate::auto_tag_display_cache::CurrentAutoTagSource {
            signature: crate::ai_caption_db::FileSignature {
                mtime_ms: if stale { 11 } else { 10 },
                size: 20,
            },
            cover_ref: String::new(),
        }),
        rotation: crate::rotation_db::Rotation::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    fn grouping_dictionary() -> TagDictionary {
        TagDictionary::from_json(
            r#"{"format":1,"vocab":"test","entries":{
            "first":{"ja":"ABC"}, "second":{"ja":"abc"}, "third":{"ja":"ＡＢＣ"},
            "middle":{"ja":"別名"}, "character":{"ja":"ABC"}, "copyright":{"ja":"ABC"},
            "image-hidden":{"ja":"image-hidden"}, "image-hidden-2":{"ja":"image-hidden"},
            "book-hidden":{"ja":"book-hidden"}, "book-hidden-2":{"ja":"book-hidden"}
        }}"#
            .as_bytes(),
            None,
            0,
        )
        .unwrap()
    }

    fn grouped_value() -> AutoTagDisplayValue {
        let mut value = snapshot_value(false);
        let item = value.item.as_mut().unwrap();
        item.tags = [("first", 0.95), ("second", 0.85)]
            .into_iter()
            .map(|(tag, score)| crate::auto_tags::AutoTag {
                tag: tag.into(),
                category: AutoTagCategory::General,
                score,
            })
            .collect();
        item.hidden_tags = ["character", "copyright"]
            .into_iter()
            .map(|tag| crate::auto_tags::AutoTagHidden {
                tag: tag.into(),
                hidden_at: 1,
            })
            .collect();
        value
    }

    #[test]
    fn auto_tag_grouping_preserves_categories_normalized_names_and_score_order() {
        use AutoTagCategory::{Character, Copyright, General};
        let dictionary = grouping_dictionary();
        let input = [
            (Some(General), "first", 0.95),
            (Some(General), "middle", 0.9),
            (Some(General), "second", 0.85),
            (Some(Character), "character", 0.8),
            (Some(Copyright), "copyright", 0.7),
            (Some(General), "third", 0.6),
        ];
        for mode in [AutoTagNameMode::Japanese, AutoTagNameMode::Both] {
            let groups = group_auto_tags(input, &dictionary, mode);
            assert_eq!(groups.len(), 4);
            assert_eq!(groups[0].name, "ABC");
            assert_eq!(groups[0].terms(), ["first", "second", "third"]);
            assert_eq!(groups[0].members[0].1, 0.95);
            assert_eq!(groups[1].terms(), ["middle"]);
            assert_eq!(groups[2].category, Some(Character));
            assert_eq!(groups[3].category, Some(Copyright));
            assert_eq!(
                groups[0].copy_tags(),
                vec![
                    ("first".into(), "ABC".into()),
                    ("second".into(), "ABC".into()),
                    ("third".into(), "ABC".into())
                ]
            );
        }
        let english = group_auto_tags(input, &dictionary, AutoTagNameMode::English);
        assert_eq!(english.len(), input.len());
        assert!(english.iter().all(|group| group.members.len() == 1));
        assert_eq!(
            english
                .iter()
                .map(|group| group.name.as_str())
                .collect::<Vec<_>>(),
            [
                "first",
                "middle",
                "second",
                "character",
                "copyright",
                "third"
            ]
        );
        let hidden = group_auto_tags(
            [(None, "character", 0.0), (None, "copyright", 0.0)],
            &dictionary,
            AutoTagNameMode::Japanese,
        );
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].terms(), ["character", "copyright"]);
        assert!(group_auto_tags([], &dictionary, AutoTagNameMode::Both).is_empty());
    }

    #[test]
    fn auto_tag_copy_all_unifies_cross_category_names_without_changing_chip_copies() {
        let groups = group_auto_tags(
            [
                (Some(AutoTagCategory::General), "second", 0.95),
                (Some(AutoTagCategory::Character), "character", 0.9),
                (Some(AutoTagCategory::General), "middle", 0.85),
                (Some(AutoTagCategory::General), "first", 0.8),
            ],
            &grouping_dictionary(),
            AutoTagNameMode::Both,
        );
        assert_eq!(
            copy_all_tags(&groups),
            vec![
                ("second".into(), "abc".into()),
                ("first".into(), "abc".into()),
                ("character".into(), "abc".into()),
                ("middle".into(), "別名".into()),
            ]
        );
        assert_eq!(
            groups[1].copy_tags(),
            vec![("character".into(), "ABC".into())]
        );
        assert!(copy_all_tags(&[]).is_empty());
    }

    #[test]
    fn auto_tag_group_tooltips_list_members_or_highest_score_and_keep_single_term_text() {
        let dictionary = grouping_dictionary();
        let groups = group_auto_tags(
            [
                (Some(AutoTagCategory::General), "first", 0.95),
                (Some(AutoTagCategory::General), "second", 0.85),
            ],
            &dictionary,
            AutoTagNameMode::Both,
        );
        assert_eq!(
            groups[0].tooltip(AutoTagNameMode::Both),
            "first 確からしさ: 95.0%\nsecond 確からしさ: 85.0%"
        );
        assert_eq!(
            groups[0].tooltip(AutoTagNameMode::Japanese),
            "確からしさ: 95.0%\n同じ名前の AI のタグ 2 個をまとめています"
        );
        let single = group_auto_tags([(None, "first", 0.95)], &dictionary, AutoTagNameMode::Both);
        assert_eq!(
            single[0].tooltip(AutoTagNameMode::Both),
            "first\n確からしさ: 95.0%"
        );
        for mode in [AutoTagNameMode::Japanese, AutoTagNameMode::English] {
            assert_eq!(single[0].tooltip(mode), "確からしさ: 95.0%");
        }
    }

    #[test]
    fn auto_tag_group_hide_allows_same_name_term_beyond_category_cap_to_surface() {
        let temp = tempfile::tempdir().unwrap();
        let mut db = crate::tags_db::TagsDb::open_at(&temp.path().join("tags.db")).unwrap();
        db.connection()
            .execute_batch(
                "INSERT INTO auto_tag_items
            (item_key, run_id, model_id, vocab_version, score_floor, rating_general,
             rating_sensitive, rating_questionable, rating_explicit, created_at)
            VALUES ('item', 1, 'test', 'test', 0.2, 1.0, 0.0, 0.0, 0.0, 1);",
            )
            .unwrap();
        crate::auto_tag_store::test_set_tags(
            db.connection(),
            "item",
            &[
                ("first", "general", 0.95),
                ("second", "general", 0.85),
                ("third", "general", 0.75),
            ],
        )
        .unwrap();
        let dictionary = grouping_dictionary();
        let mut context = crate::auto_tags::AutoTagReadContext::new(
            crate::auto_tags::AutoTagReadPolicy::default(),
            std::sync::Arc::new(dictionary.clone()),
        );
        context.policy.caps.general = 2;
        let before = crate::auto_tags::read_item(db.connection(), "item", &context)
            .unwrap()
            .unwrap();
        let groups = group_auto_tags(
            before
                .tags
                .iter()
                .map(|tag| (Some(tag.category), tag.tag.as_str(), tag.score)),
            &dictionary,
            AutoTagNameMode::Japanese,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].terms(), ["first", "second"]);
        assert!(
            db.set_auto_tags_hidden("item", &groups[0].terms(), true)
                .unwrap()
        );
        let after = crate::auto_tags::read_item(db.connection(), "item", &context)
            .unwrap()
            .unwrap();
        assert_eq!(
            after
                .tags
                .iter()
                .map(|tag| tag.tag.as_str())
                .collect::<Vec<_>>(),
            ["third"]
        );
        assert_eq!(after.hidden_tags.len(), 2);
        let groups = group_auto_tags(
            after
                .tags
                .iter()
                .map(|tag| (Some(tag.category), tag.tag.as_str(), tag.score)),
            &dictionary,
            AutoTagNameMode::Japanese,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(crate::tags_db::normalize_tag_key(&groups[0].name), "abc");
        assert_eq!(groups[0].terms(), ["third"]);
    }

    #[test]
    fn auto_tag_panel_group_chip_actions_capture_all_terms_and_representative_name() {
        for mode in [AutoTagNameMode::Japanese, AutoTagNameMode::Both] {
            for operation in [
                "手のタグとしてコピー",
                "この AI のタグを外す",
                "このタグで探す",
                "すべて手のタグとしてコピー",
                "戻す",
            ] {
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(700.0, 550.0))
                    .build_ui_state(
                        move |ui, actions: &mut Vec<AutoTagPanelAction>| {
                            actions.extend(draw_auto_tag_section(
                                ui,
                                &grouped_value(),
                                &grouping_dictionary(),
                                mode,
                                false,
                            ));
                        },
                        Vec::new(),
                    );
                assert_eq!(harness.get_all_by_label("AI ABC").count(), 1);
                assert!(harness.query_by_label("AI abc").is_none());
                harness.get_by_label("外した AI のタグ (1)");
                assert!(harness.query_by_label("外した AI のタグ (2)").is_none());
                if operation == "戻す" {
                    harness.get_by_label("外した AI のタグ (1)").click();
                    harness.run();
                    assert_eq!(harness.get_all_by_label("戻す").count(), 1);
                } else if operation != "すべて手のタグとしてコピー" {
                    harness.get_by_label("AI ABC").click_secondary();
                    harness.run();
                }
                harness.get_by_label(operation).click();
                harness.run();
                assert_eq!(harness.state().len(), 1);
                match (&harness.state()[0], operation) {
                    (
                        AutoTagPanelAction::Copy(tags),
                        "手のタグとしてコピー" | "すべて手のタグとしてコピー",
                    ) => assert_eq!(
                        tags,
                        &vec![
                            ("first".into(), "ABC".into()),
                            ("second".into(), "ABC".into())
                        ]
                    ),
                    (AutoTagPanelAction::Hide(tags), "この AI のタグを外す") => {
                        assert_eq!(tags, &["first", "second"])
                    }
                    (AutoTagPanelAction::Search(term), "このタグで探す") => {
                        assert_eq!(term, "ABC")
                    }
                    (AutoTagPanelAction::Restore(tags), "戻す") => {
                        assert_eq!(tags, &["character", "copyright"])
                    }
                    _ => panic!("unexpected group action"),
                }
            }
        }
    }

    #[test]
    fn auto_tag_panel_search_action_keeps_the_english_model_term() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 550.0))
            .build_ui_state(
                |ui, actions: &mut Vec<AutoTagPanelAction>| {
                    actions.extend(draw_auto_tag_section(
                        ui,
                        &snapshot_value(false),
                        &TagDictionary::bundled(0),
                        AutoTagNameMode::Both,
                        false,
                    ));
                },
                Vec::new(),
            );
        harness.get_by_label("AI 長い髪").click_secondary();
        harness.run();
        harness.get_by_label("このタグで探す").click();
        harness.run();
        assert!(
            harness.state().iter().any(
                |action| matches!(action, AutoTagPanelAction::Search(tag) if tag == "long_hair")
            )
        );
    }

    #[test]
    fn auto_tag_panel_image_and_book_hidden_controls_keep_separate_owners() {
        struct State {
            values: Vec<AutoTagDisplayValue>,
            restored: Vec<(String, Vec<String>)>,
        }
        let mut image = snapshot_value(false);
        let image_item = image.item.as_mut().unwrap();
        image_item.item_key = "image".into();
        image_item.hidden_tags[0].tag = "image-hidden".into();
        image_item
            .hidden_tags
            .push(crate::auto_tags::AutoTagHidden {
                tag: "image-hidden-2".into(),
                hidden_at: 1,
            });
        let mut book = snapshot_value(false);
        let book_item = book.item.as_mut().unwrap();
        book_item.item_key = "book".into();
        book_item.hidden_tags[0].tag = "book-hidden".into();
        book_item.hidden_tags.push(crate::auto_tags::AutoTagHidden {
            tag: "book-hidden-2".into(),
            hidden_at: 1,
        });
        let dictionary = grouping_dictionary();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(640.0, 700.0))
            .build_ui_state(
                move |ui, state: &mut State| {
                    for (index, value) in state.values.iter().enumerate() {
                        for action in draw_auto_tag_section(
                            ui,
                            value,
                            &dictionary,
                            AutoTagNameMode::Japanese,
                            index == 1,
                        ) {
                            if let AutoTagPanelAction::Restore(tag) = action {
                                state
                                    .restored
                                    .push((value.item.as_ref().unwrap().item_key.clone(), tag));
                            }
                        }
                    }
                },
                State {
                    values: vec![image, book],
                    restored: Vec::new(),
                },
            );
        harness
            .get_all_by_label("外した AI のタグ (1)")
            .next()
            .unwrap()
            .click();
        harness.run();
        harness.get_by_label("image-hidden");
        assert!(harness.query_by_label("book-hidden").is_none());
        assert_eq!(harness.get_all_by_label("戻す").count(), 1);
        harness.get_by_label("戻す").click();
        harness.run();
        assert_eq!(
            harness.state().restored,
            vec![(
                "image".to_owned(),
                vec!["image-hidden".to_owned(), "image-hidden-2".to_owned()]
            )]
        );
        // Updating the hidden count must retain this owner's expanded state.
        harness.state_mut().values[0]
            .item
            .as_mut()
            .unwrap()
            .hidden_tags
            .push(crate::auto_tags::AutoTagHidden {
                tag: "another-image-hidden".into(),
                hidden_at: 2,
            });
        harness.run();
        harness.get_by_label("another-image-hidden");
        assert!(harness.query_by_label("book-hidden").is_none());
    }

    #[test]
    fn auto_tag_panel_category_ties_favor_the_higher_category() {
        for (scores, label) in [
            ([0.9, 0.9, 0.2, 0.3], "やや注意"),
            ([0.9, 0.2, 0.9, 0.3], "成人向け寄り"),
            ([0.9, 0.2, 0.3, 0.9], "成人向け"),
            ([0.0; 4], "成人向け"),
        ] {
            let mut value = snapshot_value(false);
            value.item.as_mut().unwrap().ratings = crate::auto_tags::AutoTagRatings {
                general: scores[0],
                sensitive: scores[1],
                questionable: scores[2],
                explicit: scores[3],
            };
            let dictionary = TagDictionary::bundled(0);
            let harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700.0, 550.0))
                .build_ui(move |ui| {
                    draw_auto_tag_section(ui, &value, &dictionary, AutoTagNameMode::Both, false);
                });
            harness.get_by_label(&format!("内容の区分: {label}"));
        }
    }

    #[test]
    fn auto_tag_panel_supports_three_name_modes_fallback_ratings_and_stale_label() {
        for mode in [
            AutoTagNameMode::Japanese,
            AutoTagNameMode::English,
            AutoTagNameMode::Both,
        ] {
            let harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui(move |ui| draw_auto_tag_snapshot_fixture(ui, mode, true));
            harness.get_by_label("AI のタグ");
            harness.get_by_label(if mode == AutoTagNameMode::English {
                "AI long_hair"
            } else {
                "AI 長い髪"
            });
            harness.get_by_label("AI unknown_word");
            harness.get_by_label("内容の区分: やや注意");
            harness.get_by_label("古い");
            harness.get_by_label("外した AI のタグ (1)");
        }
    }
}
