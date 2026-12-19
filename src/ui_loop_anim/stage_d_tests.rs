use super::*;
use crate::loop_anim::presets::PresetKind;
use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};

const EFFECTS: [EffectKind; 5] = [
    EffectKind::Flicker,
    EffectKind::Sparkle,
    EffectKind::LightSweep,
    EffectKind::HueCycle,
    EffectKind::Particles,
];

fn document(kind: EffectKind) -> LoopAnimDoc {
    let mut doc = super::tests::document();
    doc.layers.truncate(1);
    doc.layers[0].effect = kind.effect();
    doc.layers[0].name = kind.label().into();
    doc
}

#[test]
fn stage_d_numeric_controls_accept_each_character_and_keep_focus() {
    use crate::ui_helpers::panel_slider::assert_numeric_entry_survives_conditional_rows;
    for kind in EFFECTS.into_iter().chain([EffectKind::Sway]) {
        let samples: &[(&str, &str, f64)] = match kind {
            EffectKind::Flicker => &[("強さ", ".234", 0.234)],
            EffectKind::Sparkle => &[
                ("量 (格子の大きさ)", ".076", 0.076),
                ("明るさの閾値", ".765", 0.765),
                ("強さ", "1.234", 1.234),
                ("光の長さ", ".045", 0.045),
            ],
            EffectKind::LightSweep => &[
                ("向き (度)", "270.5", 270.5),
                ("帯の幅", ".234", 0.234),
                ("柔らかさ", ".123", 0.123),
                ("強さ", "1.234", 1.234),
            ],
            EffectKind::HueCycle => &[("量 (度)", "90.5", 90.5)],
            EffectKind::Particles => &[
                ("密度", "123", 123.0),
                ("大きさ", ".023", 0.023),
                ("1 回の寿命で進む距離", ".234", 0.234),
                ("向き (度)", "225.5", 225.5),
                ("横揺れ", ".123", 0.123),
                ("不透明度", ".765", 0.765),
            ],
            EffectKind::Sway => &[("角度 (度)", "270.5", 270.5)],
            _ => unreachable!(),
        };
        for &(label, input, expected) in samples
            .iter()
            .chain([("1 ループの回数", "12", 12.0)].iter())
        {
            let mut effect = kind.effect();
            if let LoopAnimEffect::Particles(params) = &mut effect {
                params.kind = ParticleKind::Snow;
            }
            if let LoopAnimEffect::Sway(params) = &mut effect {
                params.direction = SwayDirection::Angle(0.0);
            }
            let (effect, _) = assert_numeric_entry_survives_conditional_rows(
                (effect, AnimMask::default()),
                label,
                input,
                expected,
                |ui, data, _| {
                    effect_controls(ui, &mut data.0, &mut data.1, 3.0);
                },
            );
            let expected_radians = match (kind, label) {
                (EffectKind::LightSweep, "向き (度)") => Some((-89.5_f32).to_radians()),
                (EffectKind::Particles, "向き (度)") => Some((-134.5_f32).to_radians()),
                (EffectKind::HueCycle, "量 (度)") => Some(90.5_f32.to_radians()),
                (EffectKind::Sway, "角度 (度)") => Some((-89.5_f32).to_radians()),
                _ => None,
            };
            if let Some(expected) = expected_radians {
                assert!(
                    (angle_radians(&effect) - expected).abs() < 1e-6,
                    "{kind:?}: degree input must update radian storage"
                );
            }
        }
    }
}

fn angle_radians(effect: &LoopAnimEffect) -> f32 {
    match effect {
        LoopAnimEffect::LightSweep(p) => p.angle,
        LoopAnimEffect::HueCycle(p) => p.amount,
        LoopAnimEffect::Particles(p) => p.angle,
        LoopAnimEffect::Sway(p) => match p.direction {
            SwayDirection::Angle(angle) => angle,
            SwayDirection::Auto => unreachable!(),
        },
        _ => unreachable!(),
    }
}

#[test]
fn stage_d_sparkle_grain_typed_and_pasted_inputs_preserve_sibling_length() {
    use crate::ui_helpers::panel_slider::{
        PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
    };
    use egui_kittest::kittest::Queryable;
    let mut results = Vec::new();
    for chunks in [vec!["0", ".", "0", "7", "6"], vec!["0.076"]] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(700.0, 1200.0))
            .build_ui_state(
                |ui, data: &mut (LoopAnimEffect, Vec<PanelSliderRecord>)| {
                    begin_panel_slider_recording();
                    stage_d::effect_controls(ui, &mut data.0, 3.0);
                    data.1 = take_panel_slider_records();
                },
                (EffectKind::Sparkle.effect(), Vec::new()),
            );
        harness.run_steps(3);
        let record = harness
            .state()
            .1
            .iter()
            .find(|r| r.label == "量 (格子の大きさ)")
            .unwrap()
            .clone();
        let editors: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .filter(|node| {
                record.rect.expand(1.0).contains(node.rect().center())
                    && node.rect().left() >= record.rail_rect.right() - 1.0
            })
            .collect();
        assert_eq!(editors.len(), 1);
        editors[0].click();
        drop(editors);
        harness.run_steps(2);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.run_steps(1);
        for text in chunks {
            harness.event(egui::Event::Text(text.into()));
            harness.run_steps(2);
        }
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        results.push(harness.into_state().0);
    }
    assert_eq!(results[0], results[1]);
    let LoopAnimEffect::Sparkle(p) = &results[0] else {
        unreachable!()
    };
    assert!((p.grain - 0.076).abs() < 1e-6);
    assert_eq!(p.length, limits::SPARKLE_LENGTH.default);
}

#[test]
fn stage_d_angle_display_focus_and_blur_preserve_radian_bits() {
    use crate::ui_helpers::panel_slider::{
        PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
    };
    use egui_kittest::kittest::Queryable;

    struct AngleState {
        effect: LoopAnimEffect,
        mask: AnimMask,
        records: Vec<PanelSliderRecord>,
        changed: bool,
    }

    for kind in [
        EffectKind::LightSweep,
        EffectKind::HueCycle,
        EffectKind::Particles,
        EffectKind::Sway,
    ] {
        for enter in [false, true] {
            let mut effect = kind.effect();
            let label = match &mut effect {
                LoopAnimEffect::LightSweep(p) => {
                    p.angle = 1.234_567;
                    "向き (度)"
                }
                LoopAnimEffect::Particles(p) => {
                    p.angle = -2.345_678;
                    "向き (度)"
                }
                LoopAnimEffect::HueCycle(p) => {
                    p.amount = 0.987_654;
                    "量 (度)"
                }
                LoopAnimEffect::Sway(p) => {
                    p.direction = SwayDirection::Angle(-1.234_567);
                    "角度 (度)"
                }
                _ => unreachable!(),
            };
            let before = angle_radians(&effect).to_bits();
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(700.0, 1200.0))
                .build_ui_state(
                    |ui, data: &mut AngleState| {
                        begin_panel_slider_recording();
                        data.changed |= effect_controls(ui, &mut data.effect, &mut data.mask, 3.0);
                        data.records = take_panel_slider_records();
                        let _ = ui.button("フォーカスを外す");
                    },
                    AngleState {
                        effect,
                        mask: AnimMask::default(),
                        records: Vec::new(),
                        changed: false,
                    },
                );
            harness.run_steps(8);
            for _ in 0..3 {
                let record = harness
                    .state()
                    .records
                    .iter()
                    .find(|record| record.label == label)
                    .unwrap()
                    .clone();
                let editors: Vec<_> = harness
                    .get_all_by_role(egui::accesskit::Role::SpinButton)
                    .filter(|node| {
                        record.rect.expand(1.0).contains(node.rect().center())
                            && node.rect().left() >= record.rail_rect.right() - 1.0
                            && node.rect().bottom() > record.rail_rect.top()
                            && node.rect().top() < record.rail_rect.bottom()
                    })
                    .collect();
                assert_eq!(editors.len(), 1);
                editors[0].click();
                drop(editors);
                harness.run_steps(2);
                assert!(
                    harness
                        .get_all_by_role(egui::accesskit::Role::SpinButton)
                        .any(|node| {
                            record.rect.expand(1.0).contains(node.rect().center())
                                && node.rect().left() >= record.rail_rect.right() - 1.0
                                && node.is_focused()
                        })
                );
                if enter {
                    harness.key_press(egui::Key::Enter);
                } else {
                    harness.get_by_label("フォーカスを外す").click();
                }
                harness.run_steps(3);
                assert_eq!(
                    angle_radians(&harness.state().effect).to_bits(),
                    before,
                    "{kind:?}, enter={enter}: displaying rounded degrees must not edit radians"
                );
                assert!(!harness.state().changed);
            }
        }
    }
}

#[test]
fn stage_d_preset_menu_dispatches_all_eight_entries() {
    use egui_kittest::kittest::Queryable;
    for preset in PresetKind::ALL {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 500.0))
            .build_ui_state(
                |ui, selected: &mut Option<PresetKind>| {
                    on_modal_layer(ui.ctx(), |ui| {
                        if let Some(preset) = stage_d::preset_menu(ui) {
                            *selected = Some(preset);
                        }
                    });
                },
                None,
            );
        harness.run();
        harness.get_by_label("プリセット").click();
        harness.run();
        harness.get_by_label(preset.label()).click();
        harness.run();
        assert_eq!(*harness.state(), Some(preset));
    }
}

fn on_modal_layer<R>(ctx: &egui::Context, paint: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let layer = modal_layer();
    egui::Area::new(layer.id)
        .order(layer.order)
        .fixed_pos(ctx.content_rect().min)
        .movable(false)
        .show(ctx, |ui| {
            assert_eq!(ui.layer_id(), layer);
            assert_eq!(layer.order, egui::Order::Foreground);
            let screen = ctx.content_rect();
            ui.set_min_size(screen.size());
            ui.set_max_size(screen.size());
            ui.painter()
                .rect_filled(screen, 0.0, ui.visuals().window_fill());
            paint(ui)
        })
        .inner
}

#[test]
fn stage_d_numeric_editors_own_space_and_escape_for_every_effect() {
    use crate::ui_helpers::panel_slider::{
        PanelSliderRecord, begin_panel_slider_recording, take_panel_slider_records,
    };
    use egui_kittest::kittest::Queryable;
    #[cfg(windows)]
    let _guard = crate::key_input::lock_test_input();
    struct NumericState {
        doc: LoopAnimDoc,
        ui: LoopAnimUiState,
        records: Vec<PanelSliderRecord>,
        closed: bool,
    }
    for kind in EFFECTS {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .with_size(egui::vec2(700.0, 900.0))
            .build_ui_state(
                |ui, data: &mut NumericState| {
                    let keys = modal_key_input(ui.ctx());
                    begin_panel_slider_recording();
                    let layer = &mut data.doc.layers[0];
                    effect_controls(ui, &mut layer.effect, &mut layer.mask, data.doc.period_s);
                    data.records = take_panel_slider_records();
                    data.closed |= handle_modal_keys(
                        ui.ctx(),
                        &mut data.ui,
                        Some(data.doc.period_s),
                        Instant::now(),
                        keys,
                    );
                },
                NumericState {
                    doc: document(kind),
                    ui: super::tests::state(),
                    records: Vec::new(),
                    closed: false,
                },
            );
        harness.run_steps(3);
        let record = harness
            .state()
            .records
            .iter()
            .find(|record| record.label == "1 ループの回数")
            .unwrap()
            .clone();
        let editors: Vec<_> = harness
            .get_all_by_role(egui::accesskit::Role::SpinButton)
            .filter(|node| {
                record.rect.expand(1.0).contains(node.rect().center())
                    && node.rect().left() >= record.rail_rect.right() - 1.0
                    && node.rect().bottom() > record.rail_rect.top()
                    && node.rect().top() < record.rail_rect.bottom()
            })
            .collect();
        assert_eq!(editors.len(), 1);
        editors[0].click();
        drop(editors);
        harness.run_steps(2);
        assert!(crate::ime_focus::focused_text_input(&harness.ctx).is_some());
        harness.key_press(egui::Key::Space);
        harness.run_steps(2);
        assert!(matches!(harness.state().ui.playback, Playback::Paused(_)));
        assert!(!harness.state().closed);
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
        assert!(!harness.state().closed, "numeric editor owns Escape");
        assert!(harness.ctx.memory(|memory| memory.focused()).is_none());
    }
}

// This fixture calls the same menu, body, footer and layout as the modal. It
// intentionally has no App, disk image, worker or native application window.
fn paint_panel(
    ui: &mut egui::Ui,
    doc: &mut LoopAnimDoc,
    state: &mut LoopAnimUiState,
) -> (egui::Rect, egui::Rect, egui::Rect, ScrollLayout, egui::Rect) {
    let screen = ui.ctx().content_rect();
    let row = ui
        .spacing()
        .interact_size
        .y
        .max(ui.text_style_height(&egui::TextStyle::Heading));
    let layout = ModalLayout::new(screen, row, ui.spacing().item_spacing.y);
    let header = ui
        .scope_builder(egui::UiBuilder::new().max_rect(layout.header), |ui| {
            modal_header(ui, true)
        })
        .response
        .rect;
    let status = ui
        .scope_builder(egui::UiBuilder::new().max_rect(layout.status), |ui| {
            editing_status(ui, false, "");
        })
        .response
        .rect;
    assert!(layout.status.expand(1.0).contains_rect(status));
    let footer = ui
        .scope_builder(egui::UiBuilder::new().max_rect(layout.footer), |ui| {
            footer(
                ui,
                doc,
                state,
                Instant::now(),
                true,
                &mut false,
                true,
                &mut false,
            )
        })
        .response
        .rect;
    let scroll = ui
        .scope_builder(egui::UiBuilder::new().max_rect(layout.body), |ui| {
            ui.allocate_ui_with_layout(
                layout.body.size(),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    reserve_panel_scrollbar(ui);
                    egui::ScrollArea::vertical()
                        .id_salt("loop_anim_effects")
                        .max_height(layout.body.height())
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            stage_d::preset_menu(ui);
                            panel_body(ui, doc, state, None);
                        })
                },
            )
            .inner
        })
        .inner;
    (
        header,
        layout.status,
        footer,
        ScrollLayout::from_output(&scroll),
        layout.body,
    )
}

#[test]
fn stage_d_all_effect_panels_keep_fixed_controls_and_scroll_to_end_at_200_percent() {
    use std::sync::Mutex;
    for kind in EFFECTS {
        for scale in [1.0, 2.0] {
            let observed = Arc::new(Mutex::new(None));
            let result = observed.clone();
            let mut doc = document(kind);
            // Exercise real maximum-capacity content, so even the shortest
            // (Flicker) controls must scroll at both tested UI scales.
            for id in 2..=limits::MAX_LAYERS as u32 {
                let mut layer = doc.layers[0].clone();
                layer.id = id;
                layer.name = format!("{} {id}", kind.label());
                doc.layers.push(layer);
            }
            let mut state = super::tests::state();
            let mut harness = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1093.0 / scale, 614.0 / scale))
                .build_ui(move |ui| {
                    *result.lock().unwrap() = Some(paint_panel(ui, &mut doc, &mut state));
                });
            harness.run();
            let (header, status, footer, scroll, body) = observed.lock().unwrap().unwrap();
            let bounds = harness.ctx.content_rect().expand(1.0);
            assert!(bounds.contains_rect(header));
            assert!(bounds.contains_rect(footer));
            assert!(bounds.contains_rect(status));
            assert!(header.bottom() <= status.top());
            assert!(status.bottom() <= body.top());
            assert!(body.bottom() <= footer.top() + 1.0);
            scroll.assert_height(
                HeightExpectation::Scrolls,
                bounds,
                harness.ctx.pixels_per_point(),
            );
            harness.event(egui::Event::PointerMoved(scroll.inner.center()));
            harness.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -4000.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            });
            harness.run_steps(40);
            let (after_header, after_status, after_footer, after, _) =
                observed.lock().unwrap().unwrap();
            after.assert_scrolled_to_end(scroll, harness.ctx.pixels_per_point());
            assert_eq!(header, after_header);
            assert_eq!(status, after_status);
            assert_eq!(footer, after_footer);
        }
    }
}

pub(super) mod gpu_tests {
    use super::*;
    use crate::egui037_stage4_gpu_tests::OffscreenGpu;

    fn canvas_mode_snapshot(kind: EffectKind, mode: CanvasMode, name: &str) {
        crate::test_gpu_group::assert_gpu_test_group();
        let mut doc = document(kind);
        let mut state = super::tests::state();
        state.canvas_mode = mode;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093., 1600.))
            .build_ui(move |ui| {
                crate::os_theme::apply_resolved(ui.ctx(), crate::os_theme::ResolvedTheme::Dark);
                paint_panel(ui, &mut doc, &mut state);
            });
        h.run();
        use egui_kittest::kittest::Queryable;
        let bounds = h.ctx.content_rect();
        for label in [
            if kind == EffectKind::Ripple {
                "画面で中心を置く"
            } else {
                "画面で線を置く"
            },
            "画面で範囲を描く",
        ] {
            assert!(bounds.contains_rect(h.get_by_label(label).rect()));
        }
        h.snapshot(name);
    }

    #[test]
    fn loop_anim_canvas_mode_flow_effect_dark() {
        canvas_mode_snapshot(
            EffectKind::Flow,
            CanvasMode::Effect,
            "loop_anim_canvas_mode_flow_effect_dark",
        );
    }
    #[test]
    fn loop_anim_canvas_mode_flow_range_dark() {
        canvas_mode_snapshot(
            EffectKind::Flow,
            CanvasMode::Range,
            "loop_anim_canvas_mode_flow_range_dark",
        );
    }
    #[test]
    fn loop_anim_canvas_mode_ripple_effect_dark() {
        canvas_mode_snapshot(
            EffectKind::Ripple,
            CanvasMode::Effect,
            "loop_anim_canvas_mode_ripple_effect_dark",
        );
    }

    fn snapshot_panel(kind: EffectKind, scale: f32, name: &str) {
        let mut doc = document(kind);
        let mut state = super::tests::state();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0 / scale, 614.0 / scale))
            .build_ui(move |ui| {
                let theme = if scale == 1.0 {
                    crate::os_theme::ResolvedTheme::Dark
                } else {
                    crate::os_theme::ResolvedTheme::Light
                };
                crate::os_theme::apply_resolved(ui.ctx(), theme);
                paint_panel(ui, &mut doc, &mut state);
            });
        harness.run();
        harness.snapshot(name);
    }

    macro_rules! panel_snapshot {
        ($test:ident, $kind:ident, $scale:expr, $baseline:literal) => {
            #[test]
            fn $test() {
                snapshot_panel(EffectKind::$kind, $scale, $baseline);
            }
        };
    }
    panel_snapshot!(
        stage_d_snapshot_flicker_dark,
        Flicker,
        1.0,
        "loop_anim_stage_d_flicker_dark"
    );
    panel_snapshot!(
        stage_d_snapshot_flicker_light_200_percent,
        Flicker,
        2.0,
        "loop_anim_stage_d_flicker_light_200_percent"
    );
    panel_snapshot!(
        stage_d_snapshot_sparkle_dark,
        Sparkle,
        1.0,
        "loop_anim_stage_d_sparkle_dark"
    );
    panel_snapshot!(
        stage_d_snapshot_sparkle_light_200_percent,
        Sparkle,
        2.0,
        "loop_anim_stage_d_sparkle_light_200_percent"
    );
    panel_snapshot!(
        stage_d_snapshot_light_sweep_dark,
        LightSweep,
        1.0,
        "loop_anim_stage_d_light_sweep_dark"
    );
    panel_snapshot!(
        stage_d_snapshot_light_sweep_light_200_percent,
        LightSweep,
        2.0,
        "loop_anim_stage_d_light_sweep_light_200_percent"
    );
    panel_snapshot!(
        stage_d_snapshot_hue_cycle_dark,
        HueCycle,
        1.0,
        "loop_anim_stage_d_hue_cycle_dark"
    );
    panel_snapshot!(
        stage_d_snapshot_hue_cycle_light_200_percent,
        HueCycle,
        2.0,
        "loop_anim_stage_d_hue_cycle_light_200_percent"
    );
    panel_snapshot!(
        stage_d_snapshot_particles_dark,
        Particles,
        1.0,
        "loop_anim_stage_d_particles_dark"
    );
    panel_snapshot!(
        stage_d_snapshot_particles_light_200_percent,
        Particles,
        2.0,
        "loop_anim_stage_d_particles_light_200_percent"
    );

    #[test]
    fn stage_d_snapshot_preset_menu_dark() {
        use egui_kittest::kittest::Queryable;
        let mut doc = document(EffectKind::Flicker);
        let mut state = super::tests::state();
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1093.0, 614.0))
            .build_ui(move |ui| {
                crate::os_theme::apply_resolved(ui.ctx(), crate::os_theme::ResolvedTheme::Dark);
                on_modal_layer(ui.ctx(), |ui| {
                    paint_panel(ui, &mut doc, &mut state);
                });
            });
        harness.run();
        harness.get_by_label("プリセット").click();
        harness.run();
        harness.snapshot("loop_anim_stage_d_preset_menu_dark");
    }

    #[test]
    fn stage_d_all_presets_adopt_once_preserve_existing_layers_and_undo_once() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        for preset in PresetKind::ALL {
            for playing in [false, true] {
                let mut edit = super::super::lifecycle_tests::gpu_tests::edit(&gpu, &ctx);
                let before = edit.doc.clone();
                let mut state = super::super::tests::state();
                let started = Instant::now();
                state.playback = Playback::Playing {
                    started,
                    position: 0.375,
                };
                let position = if playing {
                    0.375
                } else {
                    state.playback.toggle(Instant::now(), edit.doc.period_s);
                    let Playback::Paused(position) = state.playback else {
                        unreachable!()
                    };
                    position
                };
                edit.apply_builtin_preset(&mut state, preset, false)
                    .unwrap();
                let expected_notice = match preset {
                    PresetKind::HandDrawn => {
                        "プリセット「手描き風の線」を入れました: ラインボイル。今の効果に足しました"
                    }
                    PresetKind::CentralTurbulence => {
                        "プリセット「真ん中がゆらめく」を入れました: 揺らぎ。今の効果に足しました"
                    }
                    PresetKind::BrightGlow => {
                        "プリセット「明るい所が光る」を入れました: きらめき・明滅。今の効果に足しました"
                    }
                    PresetKind::Breath => "被写体を選ぶには編集用の追加ファイルが必要です",
                    PresetKind::SlowZoom => "プリセット「ゆっくり寄る」: カメラを置き換えました",
                    PresetKind::WaterSurface => {
                        "動かす所を塗ってください。揺らぎと光の走りは別々に塗ります。プリセット「水面のきらめき」を入れました: 揺らぎ・光の走り。今の効果に足しました"
                    }
                    PresetKind::Snow => {
                        "プリセット「雪が降る」を入れました: 粒子。今の効果に足しました"
                    }
                    PresetKind::Rain => {
                        "プリセット「雨が降る」を入れました: 粒子。今の効果に足しました"
                    }
                };
                assert_eq!(edit.notice, expected_notice);
                if playing {
                    assert!(
                        matches!(state.playback, Playback::Playing { started: s, position: p } if s == started && p == position)
                    );
                } else {
                    assert!(matches!(state.playback, Playback::Paused(p) if p == position));
                }
                assert!(
                    edit.doc
                        .layers
                        .iter()
                        .any(|layer| layer == &before.layers[0])
                );
                assert!(edit.history.undo(&mut edit.doc));
                assert_eq!(edit.doc, before);
                assert!(!edit.history.undo(&mut edit.doc), "one preset is one undo");
            }
        }
    }

    #[test]
    fn stage_d_preset_rejection_preserves_document_selection_and_history() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        let mut edit = super::super::lifecycle_tests::gpu_tests::edit(&gpu, &ctx);
        let mut doc = (*edit.doc).clone();
        doc.layers = super::super::tests::document().layers;
        edit.doc = Arc::new(doc);
        let before = edit.doc.clone();
        let mut state = super::super::tests::state();
        state.mask.tool = crate::app::LocalAdjustMaskTool::Polygon;
        assert_eq!(
            edit.apply_builtin_preset(&mut state, PresetKind::WaterSurface, false)
                .unwrap(),
            stage_d::PresetAdoption::Rejected
        );
        assert_eq!(edit.doc, before);
        assert_eq!(state.selected_layer, Some(1));
        assert_eq!(state.mask.tool, crate::app::LocalAdjustMaskTool::Polygon);
        assert_eq!(
            edit.notice,
            "効果は8層までです。プリセットを追加する空きがありません"
        );
        assert!(!edit.history.undo(&mut edit.doc));
    }

    #[test]
    fn stage_d_camera_preset_replaces_camera_at_layer_limit_as_one_separate_undo() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        let mut edit = super::super::lifecycle_tests::gpu_tests::edit(&gpu, &ctx);
        let mut doc = super::super::tests::document();
        doc.work_size = [64, 64];
        doc.basis.composed_size = doc.work_size;
        doc.camera = Some(CameraMotion::new(AspectRatio::Source));
        edit.doc = Arc::new(doc);
        let original = edit.doc.clone();
        let mut parameter = (*edit.doc).clone();
        parameter.period_s = 4.0;
        edit.adopt(parameter, true).unwrap();
        let before_preset = edit.doc.clone();
        let mut state = super::super::tests::state();
        edit.apply_builtin_preset(&mut state, PresetKind::SlowZoom, false)
            .unwrap();
        assert_eq!(
            edit.notice,
            "プリセット「ゆっくり寄る」: カメラを置き換えました"
        );
        assert_eq!(edit.doc.layers, before_preset.layers);
        assert_ne!(edit.doc.camera, before_preset.camera);
        assert_eq!(state.selected_layer, Some(1));
        assert!(edit.history.undo(&mut edit.doc));
        assert_eq!(edit.doc, before_preset);
        assert!(edit.history.undo(&mut edit.doc));
        assert_eq!(edit.doc, original);
        assert!(!edit.history.undo(&mut edit.doc));
    }

    #[test]
    fn stage_d_breath_and_water_presets_route_follow_up_without_extra_undo() {
        let gpu = OffscreenGpu::new();
        let ctx = egui::Context::default();
        for available in [false, true] {
            let mut edit = super::super::lifecycle_tests::gpu_tests::edit(&gpu, &ctx);
            let mut state = super::super::tests::state();
            let stage_d::PresetAdoption::Adopted(request) = edit
                .apply_builtin_preset(&mut state, PresetKind::Breath, available)
                .unwrap()
            else {
                panic!("preset must be adopted")
            };
            if available {
                let request = request.expect("subject add-on starts the existing subject job");
                assert_eq!(request.kind, MaskJobKind::Subject);
                assert!(matches!(request.history, MaskJobHistory::ExtendPreset));
                assert_eq!(
                    edit.notice,
                    "プリセット「呼吸する」を入れました: ぷるぷる。今の効果に足しました"
                );
            } else {
                assert!(request.is_none());
                assert_eq!(
                    edit.notice,
                    "被写体を選ぶには編集用の追加ファイルが必要です"
                );
                let layer = edit
                    .doc
                    .layers
                    .iter()
                    .find(|layer| Some(layer.id) == state.selected_layer)
                    .unwrap();
                assert!(matches!(
                    layer.mask.source,
                    local_adjust_core::LocalMask::Full
                ));
            }
        }
        let mut edit = super::super::lifecycle_tests::gpu_tests::edit(&gpu, &ctx);
        let mut state = super::super::tests::state();
        edit.apply_builtin_preset(&mut state, PresetKind::WaterSurface, false)
            .unwrap();
        assert!(state.mask.paint);
        assert_eq!(state.mask.tool, crate::app::LocalAdjustMaskTool::Brush);
        assert_eq!(
            state.mask.target,
            crate::app::LocalAdjustMaskEditTarget::Base
        );
        assert_eq!(
            edit.notice,
            "動かす所を塗ってください。揺らぎと光の走りは別々に塗ります。プリセット「水面のきらめき」を入れました: 揺らぎ・光の走り。今の効果に足しました"
        );
        crate::ui_fonts::configure_fonts(&ctx);
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(326., 25.),
                )),
                ..Default::default()
            },
            |ui| editing_status(ui, false, &edit.notice),
        );
        let visible: String = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    (text.galley.job.text == edit.notice).then(|| {
                        assert_eq!(text.galley.rows.len(), 1);
                        text.galley
                            .rows
                            .iter()
                            .flat_map(|row| row.row.glyphs.iter())
                            .map(|glyph| glyph.chr)
                            .collect::<String>()
                    })
                } else {
                    None
                }
            })
            .collect();
        assert!(
            visible.starts_with("動かす所を塗ってください。"),
            "visible status: {visible}"
        );
        output.drop_without_applying_deltas();
    }
}
