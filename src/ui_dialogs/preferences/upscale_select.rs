//! Edits the opening-time Preferences draft only. OK publishes it; Cancel drops it.
use crate::ai::ModelKind;
use crate::ai::upscale_slots::{
    SelectionSizeMetric, UpscaleSelectRule, UpscaleSelectSlot, UpscaleSelectSlots,
};
use eframe::egui;

fn new_slot() -> UpscaleSelectSlot {
    UpscaleSelectSlot {
        name: String::new(),
        rule: UpscaleSelectRule::Size {
            metric: SelectionSizeMetric::LongEdge,
            threshold: 2048,
            at_least: None,
            below: None,
        },
    }
}

fn model_label(model: &Option<String>) -> String {
    match model.as_deref() {
        None => "拡大しない".into(),
        Some(id) => ModelKind::upscale_models()
            .iter()
            .find(|kind| kind.as_str() == id)
            .map(|kind| kind.display_label().to_owned())
            .unwrap_or_else(|| format!("未登録のモデル ({id})")),
    }
}

#[cfg(test)]
fn model_picker(
    ui: &mut egui::Ui,
    label: &str,
    model: &mut Option<String>,
    mode: crate::settings::AiFeatureMode,
) -> bool {
    model_picker_with_users(ui, label, model, mode, &[])
}

fn model_picker_with_users(
    ui: &mut egui::Ui,
    label: &str,
    model: &mut Option<String>,
    mode: crate::settings::AiFeatureMode,
    users: &[(String, String, bool)],
) -> bool {
    let mut requested = false;
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(label);
        let combo = egui::ComboBox::from_id_salt(label.id.with("model"))
            .selected_text(
                users
                    .iter()
                    .find(|(id, _, _)| Some(id.as_str()) == model.as_deref())
                    .map_or_else(|| model_label(model), |(_, name, _)| name.clone()),
            )
            .width(200.0_f32.min(ui.available_width()))
            .show_ui(ui, |ui| {
                ui.selectable_value(model, None, "拡大しない");
                for kind in ModelKind::upscale_models() {
                    let guidance =
                        crate::adjustment::upscale_model_mode_guidance(mode, Some(kind.as_str()));
                    let label = egui::RichText::new(kind.display_label());
                    let label = if guidance.is_some() {
                        label.weak()
                    } else {
                        label
                    };
                    if ui
                        .selectable_value(model, Some(kind.as_str().into()), label)
                        .clicked()
                        && crate::ai::upscale_selection::UpscaleRequest::Model((*kind).into())
                            .needs_selection_snapshot()
                    {
                        requested = true;
                    }
                }
                for (id, name, _) in users {
                    let label = egui::RichText::new(name);
                    let label = if mode != crate::settings::AiFeatureMode::HighQuality {
                        label.weak()
                    } else {
                        label
                    };
                    ui.selectable_value(model, Some(id.clone()), label);
                }
            });
        combo.response.labelled_by(label.id);
        if combo.inner.is_some() {
            crate::wheel_input::consume_popup_wheel_input(ui.ctx());
        }
    });
    if let Some(guidance) = crate::adjustment::upscale_model_mode_guidance(mode, model.as_deref()) {
        ui.label(egui::RichText::new(guidance).weak());
    }
    requested
}

#[cfg(test)]
pub(super) fn draw(ui: &mut egui::Ui, slots: &mut UpscaleSelectSlots) {
    draw_with_actions(ui, slots, crate::settings::AiFeatureMode::HighQuality, &[]);
}

pub(super) fn draw_with_actions(
    ui: &mut egui::Ui,
    slots: &mut UpscaleSelectSlots,
    mode: crate::settings::AiFeatureMode,
    users: &[(String, String, bool)],
) -> bool {
    let mut requested = false;
    ui.label(egui::RichText::new(super::pages::UPSCALE_SELECT_HEADING).strong());
    ui.label("元画像の大きさや画像タイプでモデルを切り替えます。5 枠まで登録でき、補正パネルの「自動」の下に並びます。");
    ui.label("変更は OK で反映します。キャンセルすると破棄します。");
    for (index, entry) in slots.iter_mut().enumerate() {
        ui.push_id(("upscale-select-slot", index), |ui| {
            ui.separator();
            let mut enabled = entry.is_some();
            if ui
                .checkbox(&mut enabled, format!("選択 {} を使う", index + 1))
                .changed()
            {
                *entry = enabled.then(new_slot);
            }
            let Some(slot) = entry else { return };
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("名前:");
                let response = crate::ime_focus::add_singleline(ui, &mut slot.name, None, |edit| {
                    edit.id(egui::Id::unique(("upscale-select-name", index)))
                        .desired_width(240.0)
                });
                response.labelled_by(label.id);
            });
            let is_size = matches!(&slot.rule, UpscaleSelectRule::Size { .. });
            let mut size_selected = is_size;
            ui.horizontal_wrapped(|ui| {
                ui.radio_value(&mut size_selected, true, "大きさで切り替え");
                ui.radio_value(&mut size_selected, false, "画像タイプで切り替え");
            });
            if size_selected != is_size {
                slot.rule = if size_selected {
                    new_slot().rule
                } else {
                    UpscaleSelectRule::ImageType {
                        photo: None,
                        illustration: None,
                        comic: None,
                        three_d: None,
                    }
                };
            }
            match &mut slot.rule {
                UpscaleSelectRule::Size {
                    metric,
                    threshold,
                    at_least,
                    below,
                } => {
                    ui.horizontal_wrapped(|ui| {
                        let metric_label = ui.label("元画像の");
                        let combo = egui::ComboBox::from_id_salt("metric")
                            .selected_text(match metric {
                                SelectionSizeMetric::LongEdge => "長辺",
                                SelectionSizeMetric::ShortEdge => "短辺",
                                SelectionSizeMetric::Pixels => "画素数",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(metric, SelectionSizeMetric::LongEdge, "長辺");
                                ui.selectable_value(metric, SelectionSizeMetric::ShortEdge, "短辺");
                                ui.selectable_value(metric, SelectionSizeMetric::Pixels, "画素数");
                            });
                        combo.response.labelled_by(metric_label.id);
                        if combo.inner.is_some() {
                            crate::wheel_input::consume_popup_wheel_input(ui.ctx());
                        }
                        let threshold_label = ui.label("境目:");
                        ui.add(
                            egui::DragValue::new(threshold)
                                .range(0..=u64::MAX)
                                .speed(1.0),
                        )
                        .labelled_by(threshold_label.id);
                        ui.label(if matches!(metric, SelectionSizeMetric::Pixels) {
                            "画素"
                        } else {
                            "px"
                        });
                    });
                    requested |= model_picker_with_users(ui, "以上なら:", at_least, mode, users);
                    requested |= model_picker_with_users(ui, "未満なら:", below, mode, users);
                }
                UpscaleSelectRule::ImageType {
                    photo,
                    illustration,
                    comic,
                    three_d,
                } => {
                    requested |= model_picker_with_users(ui, "写真:", photo, mode, users);
                    requested |=
                        model_picker_with_users(ui, "イラスト:", illustration, mode, users);
                    requested |= model_picker_with_users(ui, "漫画:", comic, mode, users);
                    requested |= model_picker_with_users(ui, "3D CG:", three_d, mode, users);
                }
            }
        });
    }
    ui.label(egui::RichText::new("使えないモデルを指す設定も残ります。そのモデルが選ばれた画像は拡大せず、理由を表示します。画像タイプによる判別は、表示・書き出しなどで異なる場合があります。").weak());
    requested
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn nomosuni_picker_keeps_the_value_and_requests_the_existing_download_dialog() {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 800.0))
            .build_ui_state(
                |ui, state: &mut (Option<String>, bool)| {
                    state.1 |= model_picker(
                        ui,
                        "モデル:",
                        &mut state.0,
                        crate::settings::AiFeatureMode::Light,
                    );
                },
                (None, false),
            );
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "モデル:")
            .click();
        harness.run();
        harness
            .get_by_label(ModelKind::UpscaleNomosUni2x.display_label())
            .click();
        harness.run();
        assert_eq!(harness.state().0.as_deref(), Some("nomosuni_2x"));
        assert!(harness.state().1);
    }

    #[test]
    fn upscale_select_preferences_edits_only_the_draft_and_cancel_discards_it() {
        let live = crate::settings::Settings::default();
        let draft = super::super::PreferencesState::for_commit(
            &live,
            #[cfg(windows)]
            &[],
        );
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 800.0))
            .build_ui_state(
                |ui, draft| draw(ui, &mut draft.settings.upscale_select_slots),
                draft,
            );
        harness.run();
        harness.get_by_label("選択 1 を使う").click();
        harness.run();
        assert!(harness.state().settings.upscale_select_slots[0].is_some());
        assert!(live.upscale_select_slots.iter().all(Option::is_none));
        let mut candidate = harness.state().settings.clone();
        let mut merged_live = live.clone();
        super::super::prepare_preferences_edited_settings_for_commit(
            &mut candidate,
            live.ring_shortcuts.video_normal_wheel_settings(),
            live.ring_shortcuts.seekbar_wheel_settings(),
            live.fullscreen_primary_click,
            &mut merged_live,
        );
        assert_eq!(
            candidate.upscale_select_slots,
            harness.state().settings.upscale_select_slots
        );
        drop(harness); // Cancel's ownership boundary: no install/publish/save.
        assert!(live.upscale_select_slots.iter().all(Option::is_none));
    }

    #[test]
    fn upscale_select_preferences_preserves_unknown_models_when_drawing() {
        let mut slots: UpscaleSelectSlots = Default::default();
        slots[0] = Some(UpscaleSelectSlot {
            name: "写真の条件".into(),
            rule: UpscaleSelectRule::ImageType {
                photo: Some("unknown-model".into()),
                illustration: None,
                comic: Some("user:00000000000000000000000000000000".into()),
                three_d: None,
            },
        });
        let expected = slots.clone();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 800.0))
            .build_ui_state(|ui, slots| draw(ui, slots), slots);
        harness.run();
        assert_eq!(harness.state(), &expected);
    }

    #[test]
    fn upscale_select_preferences_all_slot_fields_have_accessible_names() {
        use egui::accesskit::Role;
        for index in 0..5 {
            for image_type in [false, true] {
                let mut slots: UpscaleSelectSlots = Default::default();
                let mut slot = new_slot();
                if image_type {
                    slot.rule = UpscaleSelectRule::ImageType {
                        photo: None,
                        illustration: None,
                        comic: None,
                        three_d: None,
                    };
                }
                slots[index] = Some(slot);
                let mut harness = crate::test_ui::builder()
                    .with_context_setup(crate::ui_fonts::configure_fonts)
                    .with_size(egui::vec2(900.0, 1200.0))
                    .build_ui_state(|ui, slots| draw(ui, slots), slots);
                // run() retains egui_kittest's full accessibility audit.
                harness.run();
                let labels: &[&str] = if image_type {
                    &["写真:", "イラスト:", "漫画:", "3D CG:"]
                } else {
                    &["元画像の", "以上なら:", "未満なら:"]
                };
                for label in labels {
                    assert!(
                        harness
                            .query_by_role_and_label(Role::ComboBox, *label)
                            .is_some(),
                        "slot {}: {label}",
                        index + 1
                    );
                }
                if !image_type {
                    assert!(
                        harness
                            .query_by_role_and_label(Role::SpinButton, "境目:")
                            .is_some()
                    );
                }
            }
        }
    }

    #[test]
    fn upscale_select_preferences_scroll_reaches_fifth_slot_and_keeps_actions_visible() {
        use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
        for size in [
            egui::vec2(546.5, 307.0),
            egui::vec2(1093.0, 614.0),
            egui::vec2(900.0, 2200.0),
        ] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let mut slots = std::array::from_fn(|_| Some(new_slot()));
            let mut captured = None;
            let mut actions = Vec::new();
            let mut frame = |frame_index: usize, pointer: Option<egui::Pos2>, wheel: bool| {
                let mut events = Vec::new();
                if let Some(pointer) = pointer {
                    events.push(egui::Event::PointerMoved(pointer));
                }
                if wheel {
                    events.push(egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -100_000.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    });
                }
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        time: Some(frame_index as f64 / 60.0),
                        events,
                        ..Default::default()
                    },
                    |root| {
                        actions.clear();
                        egui::Panel::bottom("actions").show(root, |ui| {
                            ui.horizontal(|ui| {
                                actions.push(ui.button("OK").rect);
                                actions.push(ui.button("キャンセル").rect);
                            });
                        });
                        egui::CentralPanel::default().show(root, |ui| {
                            ui.spacing_mut().scroll = super::super::pref_panel_scroll_style();
                            let output = egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| draw(ui, &mut slots));
                            captured = Some(ScrollLayout::from_output(&output));
                        });
                    },
                )
                .drop_without_applying_deltas();
                (captured.unwrap(), actions.clone())
            };
            for index in 0..4 {
                frame(index, None, false);
            }
            let (before, buttons) = frame(4, None, false);
            let fits = size.y > 2000.0;
            before.assert_height(
                if fits {
                    HeightExpectation::Fits
                } else {
                    HeightExpectation::Scrolls
                },
                screen,
                1.0,
            );
            assert!(buttons.iter().all(|rect| screen.contains_rect(*rect)));
            if !fits {
                let pointer = before.inner.center();
                for index in 5..30 {
                    frame(index, Some(pointer), index == 5);
                }
                let (after, buttons) = frame(30, Some(pointer), false);
                after.assert_scrolled_to_end(before, 1.0);
                assert!(buttons.iter().all(|rect| screen.contains_rect(*rect)));
            }
        }
    }

    mod gpu_tests {
        use super::*;

        fn snapshot_model_picker(theme: crate::os_theme::ResolvedTheme, name: &str) {
            let mut harness = crate::test_ui::builder()
                .with_context_setup(move |ctx| {
                    crate::ui_fonts::configure_fonts(ctx);
                    crate::os_theme::apply_resolved(ctx, theme);
                })
                .with_size(egui::vec2(546.5, 307.0))
                .build_ui_state(
                    move |ui, value| {
                        // Re-apply per frame like the other snapshots: the harness
                        // default visuals would otherwise win over the setup.
                        crate::os_theme::apply_resolved(ui.ctx(), theme);
                        model_picker(ui, "モデル:", value, crate::settings::AiFeatureMode::Light);
                    },
                    None::<String>,
                );
            harness.run();
            harness
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, "モデル:")
                .click();
            harness.run();
            harness.snapshot(name);
        }

        #[test]
        fn nomosuni_model_picker_options_light() {
            snapshot_model_picker(
                crate::os_theme::ResolvedTheme::Light,
                "nomosuni_model_picker_options_light",
            );
        }

        #[test]
        fn nomosuni_model_picker_options_dark() {
            snapshot_model_picker(
                crate::os_theme::ResolvedTheme::Dark,
                "nomosuni_model_picker_options_dark",
            );
        }

        fn snapshot(name: &str, image_type: bool, theme: crate::os_theme::ResolvedTheme) {
            let mut slots: UpscaleSelectSlots = Default::default();
            slots[0] = Some(new_slot());
            if image_type {
                slots[0].as_mut().unwrap().rule = UpscaleSelectRule::ImageType {
                    photo: Some("unknown-model".into()),
                    illustration: None,
                    comic: None,
                    three_d: None,
                };
            }
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                // 1093x614 at 200% UI scale; no real App or GPU model is started.
                .with_size(egui::vec2(546.5, 307.0))
                .build_ui(move |root| {
                    crate::test_ui::full_viewport_ui(root, |root| {
                        crate::os_theme::apply_resolved(root.ctx(), theme);
                        if !fonts_ready {
                            crate::ui_fonts::configure_fonts(root.ctx());
                            fonts_ready = true;
                            root.ctx().request_repaint();
                            return;
                        }
                        egui::Panel::bottom("actions").show(root, |ui| {
                            ui.horizontal(|ui| {
                                let _ = ui.button("OK");
                                let _ = ui.button("キャンセル");
                            });
                        });
                        egui::CentralPanel::default().show(root, |ui| {
                            ui.spacing_mut().scroll =
                                super::super::super::pref_panel_scroll_style();
                            egui::ScrollArea::vertical()
                                .auto_shrink([false, false])
                                .show(ui, |ui| draw(ui, &mut slots));
                        });
                    });
                });
            harness.run();
            harness.snapshot(name);
        }

        #[test]
        fn upscale_select_preferences_size_small_light() {
            snapshot(
                "upscale_select_preferences_size_small_light",
                false,
                crate::os_theme::ResolvedTheme::Light,
            );
        }

        #[test]
        fn upscale_select_preferences_image_type_small_dark() {
            snapshot(
                "upscale_select_preferences_image_type_small_dark",
                true,
                crate::os_theme::ResolvedTheme::Dark,
            );
        }
    }
}
