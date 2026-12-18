use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

fn availability(kind: AiColorizeAvailabilityKind) -> AiColorizeAvailability {
    AiColorizeAvailability { kind, revision: 1 }
}

#[test]
fn ai_colorize_v6_radios_route_setup_to_their_model_and_preserve_saved_values() {
    for (label, model) in [
        ("AI 着色 (Sana)", AiColorizeInputKind::Sana),
        ("AI 着色 (V6・色差)", AiColorizeInputKind::LightV6),
        ("AI 着色 (V6・RGB)", AiColorizeInputKind::LightV6),
    ] {
        for kind in [
            AiColorizeAvailabilityKind::NotInstalled,
            AiColorizeAvailabilityKind::Checking,
            AiColorizeAvailabilityKind::RemovalPending,
        ] {
            let mut params = ColorizeParams::default();
            params.ai_mix = 164;
            params.ai_tags.palette = 3;
            let before = params.clone();
            let panel = AiColorizePanelAvailability {
                light_v6_installed: false,
                sana: availability(kind.clone()),
                light_v6: availability(kind),
            };
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(600.0, 600.0))
                .build_ui_state(
                    move |ui, state: &mut (ColorizeParams, Option<AiColorizeInputKind>, bool)| {
                        let mut changed = false;
                        let requested = draw_method(ui, &mut state.0, &panel, &mut changed);
                        state.1 = requested.or(state.1);
                        state.2 |= changed;
                    },
                    (params, None, false),
                );
            harness.run();
            for name in [
                "階調カラー化 (LUT)",
                "AI 着色 (Sana)",
                "AI 着色 (V6・色差)",
                "AI 着色 (V6・RGB)",
            ] {
                harness.get_by_role_and_label(egui::accesskit::Role::RadioButton, name);
            }
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, label)
                .click();
            harness.run();
            assert_eq!(harness.state().1, Some(model));
            assert!(!harness.state().2);
            assert_eq!(harness.state().0, before);
        }
    }
}

#[test]
fn ai_colorize_v6_radios_use_independent_availability_and_show_unselected_reasons() {
    for restricted in [AiColorizeInputKind::Sana, AiColorizeInputKind::LightV6] {
        let blocked = availability(AiColorizeAvailabilityKind::DirectMlUnavailable(
            "対象 GPU なし".into(),
        ));
        let ready = availability(AiColorizeAvailabilityKind::Ready);
        let panel = if restricted == AiColorizeInputKind::Sana {
            AiColorizePanelAvailability {
                light_v6_installed: false,
                sana: blocked,
                light_v6: ready,
            }
        } else {
            AiColorizePanelAvailability {
                light_v6_installed: false,
                sana: ready,
                light_v6: blocked,
            }
        };
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 600.0))
            .build_ui_state(
                move |ui, params: &mut ColorizeParams| {
                    let mut changed = false;
                    assert!(draw_method(ui, params, &panel, &mut changed).is_none());
                },
                ColorizeParams::default(),
            );
        harness.run();
        harness.get_by_label("AI 着色で DirectML を利用できません: 対象 GPU なし");
        for (label, model) in [
            ("AI 着色 (Sana)", AiColorizeInputKind::Sana),
            ("AI 着色 (V6・色差)", AiColorizeInputKind::LightV6),
            ("AI 着色 (V6・RGB)", AiColorizeInputKind::LightV6),
        ] {
            assert_eq!(
                harness
                    .get_by_role_and_label(egui::accesskit::Role::RadioButton, label)
                    .accesskit_node()
                    .is_disabled(),
                model == restricted
            );
        }
        let label = if restricted == AiColorizeInputKind::Sana {
            "AI 着色 (V6・RGB)"
        } else {
            "AI 着色 (Sana)"
        };
        harness
            .get_by_role_and_label(egui::accesskit::Role::RadioButton, label)
            .click();
        harness.run();
        assert_eq!(
            harness.state().method,
            if restricted == AiColorizeInputKind::Sana {
                ColorizeMethod::LightV6Rgb
            } else {
                ColorizeMethod::Ai
            }
        );
    }
}

#[test]
fn ai_colorize_v6_ready_selection_changes_only_method_and_composition() {
    for method in [
        ColorizeMethod::Ai,
        ColorizeMethod::LightV6Chroma,
        ColorizeMethod::LightV6Rgb,
    ] {
        let mut params = ColorizeParams::default();
        params.ai_mix = 163;
        params.ai_tags.mood = 3;
        let mut expected = params.clone();
        expected.method = method;
        assert_eq!(
            select_ai_method(
                &mut params,
                &availability(AiColorizeAvailabilityKind::Ready),
                method
            ),
            (true, false)
        );
        assert_eq!(params, expected);
    }
}

#[test]
fn light_v6_unselected_mode_restriction_explains_light_and_high_quality() {
    let panel = AiColorizePanelAvailability {
        light_v6_installed: false,
        sana: availability(AiColorizeAvailabilityKind::Ready),
        light_v6: availability(AiColorizeAvailabilityKind::ModeRestricted),
    };
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(600.0, 600.0))
        .build_ui_state(
            |ui, params| {
                assert!(draw_method(ui, params, &panel, &mut false).is_none());
            },
            ColorizeParams::default(),
        );
    harness.run();
    harness.get_by_label("AI 着色 (V6) は AI 機能が「軽量」「高画質」のときに動きます。環境設定 → 全体設定 →「表示時の AI 処理」で切り替えられます。保存済みの設定は保持します。");
    for label in ["AI 着色 (V6・色差)", "AI 着色 (V6・RGB)"] {
        assert!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::RadioButton, label)
                .accesskit_node()
                .is_disabled()
        );
    }
}

#[test]
fn ai_colorize_v6_controls_hide_tags_and_preserve_over_range_rgb_until_edit() {
    use crate::ui_helpers::panel_slider::{
        begin_panel_slider_recording, take_panel_slider_records,
    };
    for method in [
        ColorizeMethod::Ai,
        ColorizeMethod::LightV6Chroma,
        ColorizeMethod::LightV6Rgb,
    ] {
        let mut params = ColorizeParams::default();
        params.method = method;
        params.ai_mix = 165;
        params.ai_tags.mood = 3;
        let before = params.clone();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 600.0))
            .build_ui_state(
                move |ui, state: &mut (ColorizeParams, bool)| {
                    begin_panel_slider_recording();
                    let mut changed = false;
                    draw_controls(
                        ui,
                        &mut state.0,
                        &availability(AiColorizeAvailabilityKind::Ready),
                        &mut changed,
                        &mut false,
                    );
                    state.1 |= changed;
                    let records = take_panel_slider_records();
                    assert_eq!(records.len(), 1);
                    assert_eq!(
                        *records[0].range.end(),
                        if method == ColorizeMethod::LightV6Rgb {
                            100.0
                        } else {
                            200.0
                        }
                    );
                    assert_eq!(records[0].reset_to, Some(100.0));
                    if method == ColorizeMethod::LightV6Rgb {
                        assert!(
                            records[0].handle_rect.unwrap().center().x
                                <= records[0].rail_rect.right()
                        );
                    }
                },
                (params, false),
            );
        harness.run();
        for label in ["雰囲気", "時間帯", "光", "彩度", "配色"] {
            assert_eq!(
                harness.query_by_label(label).is_some(),
                method == ColorizeMethod::Ai,
            );
        }
        assert_eq!(
            harness
                .query_all_by_role(egui::accesskit::Role::ComboBox)
                .count(),
            if method == ColorizeMethod::Ai { 5 } else { 0 }
        );
        assert_eq!(harness.state().0, before);
        assert!(!harness.state().1);
        harness.get_by_label("↩").click();
        harness.run();
        assert_eq!(harness.state().0.ai_mix, 100);
        assert_eq!(harness.state().0.ai_tags, before.ai_tags);
        assert!(harness.state().1);
    }
}

#[test]
fn light_v6_mix_numeric_edit_keeps_focus_across_conditional_rows() {
    for method in [ColorizeMethod::LightV6Chroma, ColorizeMethod::LightV6Rgb] {
        let mut params = ColorizeParams::default();
        params.method = method;
        params.ai_mix = 175;
        let result =
            crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows(
                params,
                "AI 着色の混ぜ具合",
                "073",
                73.0,
                |ui, params, _| {
                    draw_controls(
                        ui,
                        params,
                        &availability(AiColorizeAvailabilityKind::Ready),
                        &mut false,
                        &mut false,
                    )
                },
            );
        assert_eq!(result.ai_mix, 73);
    }
}

#[test]
fn light_v6_rgb_mix_rail_clamps_handle_and_commits_drag_and_double_click_reset() {
    use crate::ui_helpers::panel_slider::{
        PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
    };
    fn frame(
        ctx: &egui::Context,
        params: &mut ColorizeParams,
        tick: u32,
        events: Vec<egui::Event>,
    ) -> (PanelSliderRecord, bool) {
        let mut record = None;
        let mut changed = false;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 600.0),
                )),
                time: Some(f64::from(tick) / 60.0),
                events,
                ..Default::default()
            },
            |ui| {
                begin_panel_slider_recording();
                draw_controls(
                    ui,
                    params,
                    &availability(AiColorizeAvailabilityKind::Ready),
                    &mut changed,
                    &mut false,
                );
                record = take_panel_slider_records().pop();
            },
        )
        .drop_without_applying_deltas();
        (record.expect("real mix slider"), changed)
    }
    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }
    let ctx = egui::Context::default();
    let mut params = ColorizeParams::default();
    params.method = ColorizeMethod::LightV6Rgb;
    params.ai_mix = 150;
    frame(&ctx, &mut params, 1, vec![]);
    let (record, changed) = frame(&ctx, &mut params, 2, vec![]);
    assert_eq!(params.ai_mix, 150);
    assert!(!changed);
    let handle = record.handle_rect.expect("painted handle");
    assert!((handle.right() - record.rail_rect.right()).abs() < 2.0);
    let pos = record.rail_rect.center();
    frame(
        &ctx,
        &mut params,
        3,
        vec![egui::Event::PointerMoved(pos), button(pos, true)],
    );
    frame(&ctx, &mut params, 4, vec![button(pos, false)]);
    assert!(params.ai_mix < 100, "drag commits an in-range value");
    // Let the previous click expire before the reset's two presses.
    frame(&ctx, &mut params, 80, vec![]);
    frame(&ctx, &mut params, 81, vec![button(pos, true)]);
    frame(&ctx, &mut params, 82, vec![button(pos, false)]);
    frame(&ctx, &mut params, 83, vec![button(pos, true)]);
    let (_, changed) = frame(&ctx, &mut params, 84, vec![button(pos, false)]);
    assert_eq!(params.ai_mix, 100);
    assert!(changed, "reset reaches adjustment change tracking");
}
