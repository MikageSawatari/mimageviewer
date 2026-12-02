//! Pure display widget. Actions retain the English key and the shown label.
use crate::auto_tag_display_cache::AutoTagDisplayValue;
use crate::auto_tags::AutoTagCategory;
use crate::settings::AutoTagNameMode;
use crate::tag_dictionary::TagDictionary;
use eframe::egui;

pub(crate) enum AutoTagPanelAction {
    Copy(Vec<(String, String)>),
    Hide(String),
    Restore(String),
    Search(String),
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
    ui.push_id((&item.item_key, book), |ui| {
    let mut actions = Vec::new();
    ui.horizontal_wrapped(|ui| {
        ui.strong("AI のタグ");
        if book { ui.weak("この本の表紙"); }
        if value.is_stale() { ui.weak("古い").on_hover_text("画像・表紙・回転が作成時と異なります。作り直すと更新できます。"); }
        if !item.tags.is_empty() && ui.small_button("すべて手のタグとしてコピー").clicked() {
            actions.push(AutoTagPanelAction::Copy(item.tags.iter().map(|tag|
                (tag.tag.clone(), dictionary.display_name(&tag.tag, mode).into_owned())).collect()));
        }
    });
    for (category, label) in [(AutoTagCategory::Character, "キャラクター"),
        (AutoTagCategory::Copyright, "作品名"), (AutoTagCategory::General, "一般")] {
        let tags: Vec<_> = item.tags.iter().filter(|tag| tag.category == category).collect();
        if tags.is_empty() { continue; }
        ui.horizontal_wrapped(|ui| {
            ui.weak(label);
            for tag in tags {
                let name = dictionary.display_name(&tag.tag, mode).into_owned();
                let response = ui.add(crate::ui_metadata_panel::metadata_tag_button(
                    egui::RichText::new(format!("AI {name}")).small(),
                    crate::ui_metadata_panel::TagButtonState::On));
                let hint = if mode == AutoTagNameMode::Both {
                    format!("{}\n確からしさ: {:.1}%", tag.tag, tag.score * 100.0)
                } else { format!("確からしさ: {:.1}%", tag.score * 100.0) };
                response.clone().on_hover_text(hint);
                response.context_menu(|ui| {
                    if ui.button("手のタグとしてコピー").clicked() {
                        actions.push(AutoTagPanelAction::Copy(vec![(tag.tag.clone(), name.clone())]));
                        ui.close();
                    }
                    if ui.button("この AI のタグを外す").clicked() {
                        actions.push(AutoTagPanelAction::Hide(tag.tag.clone()));
                        ui.close();
                    }
                    if ui.button("このタグで探す").clicked() {
                        actions.push(AutoTagPanelAction::Search(tag.tag.clone()));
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
        egui::CollapsingHeader::new(format!("外した AI のタグ ({})", item.hidden_tags.len()))
            .id_salt("hidden-auto-tags").show(ui, |ui| {
            for tag in &item.hidden_tags {
                ui.horizontal_wrapped(|ui| {
                    ui.label(dictionary.display_name(&tag.tag, mode).as_ref());
                    if ui.small_button("戻す").clicked() { actions.push(AutoTagPanelAction::Restore(tag.tag.clone())); }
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
            restored: Vec<(String, String)>,
        }
        let mut image = snapshot_value(false);
        let image_item = image.item.as_mut().unwrap();
        image_item.item_key = "image".into();
        image_item.hidden_tags[0].tag = "image-hidden".into();
        let mut book = snapshot_value(false);
        let book_item = book.item.as_mut().unwrap();
        book_item.item_key = "book".into();
        book_item.hidden_tags[0].tag = "book-hidden".into();
        let dictionary = TagDictionary::bundled(0);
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
                            AutoTagNameMode::English,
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
            vec![("image".to_owned(), "image-hidden".to_owned())]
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
