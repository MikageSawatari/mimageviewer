use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

fn panel() -> egui_kittest::Harness<'static, (LoopAnimDoc, LoopAnimUiState)> {
    let mut doc = tests::document();
    doc.layers.truncate(1);
    doc.layers[0].mask = initial_freeze(doc.work_size);
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(500., 2000.))
        .build_ui_state(
            |ui, (doc, state)| {
                panel_body(ui, doc, state, None);
            },
            (doc, tests::state()),
        )
}

#[test]
fn empty_edit_target_hint_disappears_after_adding_effect_or_freeze() {
    let hint = "まず効果か、動かさない範囲を追加します。";
    for width in [310., 326.] {
        for add_effect in [false, true] {
            let mut doc = tests::document();
            doc.layers.clear();
            doc.freeze = None;
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(width + 16., 2000.))
                .build_ui_state(
                    move |ui, (doc, state)| {
                        // Menu popups share the real panel's Foreground owner.
                        let layer = modal_layer();
                        egui::Area::new(layer.id)
                            .order(layer.order)
                            .fixed_pos(ui.ctx().content_rect().min)
                            .show(ui.ctx(), |ui| {
                                ui.set_width(width);
                                panel_body(ui, doc, state, None);
                            });
                    },
                    (doc, tests::state()),
                );
            h.run();
            assert!(h.get_by_label(hint).rect().width() <= width + 1.);
            if add_effect {
                h.get_by_label("効果を追加").click();
                h.run();
                h.get_by_label("流れ").click();
            } else {
                h.get_by_label("動かさない範囲を追加").click();
            }
            h.run_steps(3);
            assert!(h.query_by_label(hint).is_none());
            assert!(if add_effect {
                h.state().0.layers.len() == 1
            } else {
                h.state().0.freeze.is_some()
            });
        }
    }
}

#[test]
fn camera_and_selected_settings_are_exclusive_and_share_app_palette() {
    let mut doc = tests::document();
    doc.layers.truncate(1);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(500., 2000.))
        .build_ui_state(
            |ui,
             (doc, state, app): &mut (
                LoopAnimDoc,
                LoopAnimUiState,
                crate::app::AppTestEnvForTest,
            )| {
                panel_body_with_palette(
                    ui,
                    doc,
                    state,
                    None,
                    &mut tests::panel_target,
                    Some(&mut app.local_adjust_mask_color_preset),
                    &mut |_, _, _| {},
                );
            },
            (doc, tests::state(), tests::app()),
        );
    h.run();
    h.get_by_label("「流れ」の設定");
    h.get_by_label("カメラを追加").click();
    h.run();
    h.get_by_label("「カメラ」の設定");
    assert!(h.query_by_label("「流れ」の設定").is_none());
    let target = h.state().1.selected_layer;
    h.get_by_label("流れ").click();
    h.run();
    assert_eq!(h.state().1.selected_layer, target);
    assert!(h.query_by_label("「カメラ」の設定").is_none());
    h.get_by_role_and_label(egui::accesskit::Role::Button, "2")
        .click();
    h.run();
    assert_eq!(
        h.state().2.local_adjust_mask_color_preset,
        crate::app::LocalAdjustMaskColorPreset::ALL[1]
    );
    h.get_by_label("動かさない範囲を追加").click();
    h.run();
    h.get_by_label("「動かさない範囲」の設定");
    assert!(h.query_by_label("「流れ」の設定").is_none());
    h.get_by_label("カメラ").click();
    h.run();
    assert!(h.query_by_label("「動かさない範囲」の設定").is_none());
    h.get_by_label("カメラを削除").click();
    h.run();
    assert!(!h.state().1.camera_settings_open);
    h.get_by_label("「動かさない範囲」の設定");
}

#[test]
fn mask_color_controls_layout_keeps_loop_buttons_near_the_label() {
    use crate::ui_adjustment_panel::{MaskColorControlsLayout, draw_mask_color_preset_controls};
    for adjustment in [false, true] {
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(400., 80.))
            .build_ui_state(
                move |ui, preset| {
                    draw_mask_color_preset_controls(
                        ui,
                        preset,
                        if adjustment {
                            MaskColorControlsLayout::Adjustment
                        } else {
                            MaskColorControlsLayout::LoopAnimation
                        },
                    )
                },
                crate::app::LocalAdjustMaskColorPreset::PinkCyan,
            );
        h.run();
        let label = h
            .get_by_label(if adjustment {
                "表示:"
            } else {
                "マスクの色"
            })
            .rect();
        let first = h.get_by_label("1").rect();
        let second = h.get_by_label("2").rect();
        let third = h.get_by_label("3").rect();
        assert!(first.right() < second.left() && second.right() < third.left());
        if adjustment {
            assert!(first.left() - label.right() > 100.);
        } else {
            assert!(first.left() - label.right() < 20.);
        }
    }
}

#[test]
fn fixed_rows_add_toggle_preserve_delete_and_named_group() {
    let mut h = panel();
    h.run();
    h.get_by_label("動かさない範囲を追加").click();
    h.run();
    assert_eq!(h.state().1.selected_layer, None);
    h.get_by_label("「動かさない範囲」の設定");
    let group = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_settings_rect")))
        .unwrap();
    for name in ["「動かさない範囲」の設定", "筆"] {
        assert!(group.contains_rect(h.get_by_label(name).rect()));
    }
    let original = h.state().0.freeze.clone();
    h.get_by_label("動かさない範囲を使用").click();
    h.run();
    assert!(!h.state().0.freeze_enabled);
    assert_eq!(h.state().0.freeze, original);
    let saved = h.state().0.to_draft_json().unwrap();
    let restored = LoopAnimDoc::from_draft_json(&saved, h.state().0.source.clone()).unwrap();
    assert!(!restored.freeze_enabled);
    assert_eq!(restored.freeze, original);
    h.get_by_label("動かさない範囲を使用").click();
    h.run();
    assert!(h.state().0.freeze_enabled);
    h.get_by_label("動かさない範囲を削除").click();
    h.run();
    assert!(h.state().0.freeze.is_none());
    h.get_by_label("カメラを追加").click();
    h.run();
    assert!(h.state().1.camera_settings_open);
    h.get_by_label("「カメラ」の設定");
    let camera = h.state().0.camera;
    h.get_by_label("カメラを使用").click();
    h.run();
    assert!(!h.state().0.camera_enabled);
    assert_eq!(h.state().0.camera, camera);
    let restored = LoopAnimDoc::from_draft_json(
        &h.state().0.to_draft_json().unwrap(),
        h.state().0.source.clone(),
    )
    .unwrap();
    assert!(!restored.camera_enabled);
    assert_eq!(restored.camera, camera);
    let recipe = LoopAnimRecipe {
        v: 1,
        export: LoopAnimExportOptions::for_document(
            &h.state().0,
            ExportFormat::Mp4,
            h.state().1.aspect,
        ),
        doc: h.state().0.clone(),
    };
    let reopened = LoopAnimRecipe::from_json(&recipe.to_json().unwrap()).unwrap();
    assert!(!reopened.doc.camera_enabled);
    assert_eq!(reopened.doc.camera, camera);
    h.get_by_label("カメラを使用").click();
    h.run();
    assert!(h.state().0.camera_enabled);
    h.get_by_label("カメラを削除").click();
    h.run();
    assert!(h.state().0.camera.is_none());
    h.get_by_label("流れ").click();
    h.run();
    let group = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_settings_rect")))
        .unwrap();
    for name in ["「流れ」の設定", "動かす範囲", "筆"] {
        assert!(group.contains_rect(h.get_by_label(name).rect()));
    }
}

pub(super) mod gpu_tests {
    use super::*;
    #[test]
    fn loop_anim_followup_mask_colors_light() {
        let mut doc = tests::document();
        doc.layers.truncate(1);
        doc.layers[0].mask = initial_freeze(doc.work_size);
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(342., 1200.))
            .build_ui_state(
                |ui, (doc, state)| {
                    crate::os_theme::apply_resolved(
                        ui.ctx(),
                        crate::os_theme::ResolvedTheme::Light,
                    );
                    ui.set_style(ui.ctx().global_style());
                    panel_body(ui, doc, state, None);
                },
                (doc, tests::state()),
            );
        h.run();
        h.get_by_label("マスクの色");
        for label in ["1", "2", "3"] {
            h.get_by_label(label);
        }
        h.snapshot("loop_anim_followup_mask_colors_light");
    }

    fn snapshot(which: u8, name: &str) {
        let mut h = panel();
        h.run();
        if which == 0 {
            let size = h.state().0.work_size;
            h.state_mut().0.freeze = Some(initial_freeze(size));
            h.state_mut().0.camera = Some(CameraMotion::new(AspectRatio::Source));
        }
        if which == 1 {
            h.get_by_label("動かさない範囲を追加").click();
            h.run();
        }
        if which == 2 {
            h.get_by_label("カメラを追加").click();
            h.run();
        }
        crate::os_theme::apply_resolved(&h.ctx, crate::os_theme::ResolvedTheme::Dark);
        h.run();
        h.snapshot(name);
    }
    #[test]
    fn loop_anim_followup_camera_with_effect_dark() {
        snapshot(2, "loop_anim_followup_camera_with_effect_dark");
    }
    #[test]
    fn loop_anim_followup_mask_colors_dark() {
        snapshot(1, "loop_anim_followup_mask_colors_dark");
    }
    #[test]
    fn loop_anim_settings_effect_dark() {
        snapshot(0, "loop_anim_settings_effect_dark");
    }
    #[test]
    fn loop_anim_settings_freeze_dark() {
        snapshot(1, "loop_anim_settings_freeze_dark");
    }
    #[test]
    fn loop_anim_settings_camera_dark() {
        snapshot(2, "loop_anim_settings_camera_dark");
    }
    #[test]
    fn loop_anim_settings_add_fixed_dark() {
        snapshot(3, "loop_anim_settings_add_fixed_dark");
    }
}

#[test]
fn disabled_camera_retains_aspect_and_data_until_reenabled() {
    let mut doc = tests::document();
    doc.layers.clear();
    doc.camera = Some(CameraMotion::new(AspectRatio::Wide));
    doc.camera_enabled = false;
    let camera = doc.camera;
    let reopened =
        LoopAnimDoc::from_draft_json(&doc.to_draft_json().unwrap(), doc.source.clone()).unwrap();
    let mut state = tests::state();
    state.aspect = AspectRatio::Square;
    sync_camera_ui(&reopened, &mut state);
    assert_eq!(state.aspect, AspectRatio::Square);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000., 300.))
        .build_ui_state(
            |ui, (doc, state)| {
                // Popup ownership is the production Foreground Area, not the
                // Background CentralPanel supplied by build_ui_state.
                let layer = modal_layer();
                egui::Area::new(layer.id)
                    .order(layer.order)
                    .fixed_pos(ui.ctx().content_rect().min)
                    .show(ui.ctx(), |ui| {
                        let size = ui.ctx().content_rect().size();
                        ui.set_min_size(size);
                        ui.set_max_size(size);

                        footer(
                            ui,
                            doc,
                            state,
                            Instant::now(),
                            true,
                            &mut false,
                            true,
                            &mut false,
                        );
                    });
            },
            (reopened, state),
        );
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "縦横比")
        .click();
    h.run();
    h.get_by_label(AspectRatio::Portrait.label()).click();
    h.run();
    assert_eq!(h.state().1.aspect, AspectRatio::Portrait);
    assert_eq!(h.state().0.camera, camera);
    h.state_mut().0.camera_enabled = true;
    h.run();
    assert_eq!(h.state().1.aspect, AspectRatio::Wide);
    let (doc, state) = h.state_mut();
    state.camera_settings_open = true;
    doc.camera = None;
    sync_camera_ui(doc, state);
    assert!(!state.camera_settings_open);
}

#[test]
fn effect_mode_mask_controls_are_unselected_and_switch_to_range() {
    let mut h = panel();
    h.run();
    assert_eq!(
        h.get_by_label("筆").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    assert_eq!(
        h.get_by_label("塗る").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    h.get_by_label("塗る").click();
    h.run();
    assert_eq!(h.state().1.canvas_mode, CanvasMode::Range);
    assert_eq!(
        h.get_by_label("筆").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.state_mut().0.layers[0].mask.source = local_adjust_core::LocalMask::Full;
    h.state_mut().1.canvas_mode = CanvasMode::Effect;
    h.state_mut().1.mask.target = crate::app::LocalAdjustMaskEditTarget::None;
    h.run();
    assert_eq!(
        h.get_by_label("元の範囲").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
    h.get_by_label("元の範囲").click();
    h.run();
    assert_eq!(h.state().1.canvas_mode, CanvasMode::Range);
}

#[test]
fn settings_rows_and_both_groups_fit_the_same_column() {
    let mut h = panel();
    h.set_size(egui::vec2(326., 2000.));
    let size = h.state().0.work_size;
    h.state_mut().0.freeze = Some(initial_freeze(size));
    h.state_mut().0.camera = Some(CameraMotion::new(AspectRatio::Source));
    h.state_mut().1.camera_settings_open = false;
    h.run_steps(4);
    let bounds = h.ctx.content_rect();
    for label in ["流れ", "動かさない範囲", "↑", "↓", "効果の名前"] {
        assert!(
            bounds
                .expand(1.)
                .contains_rect(h.get_by_label(label).rect()),
            "{label} exceeds the column"
        );
    }
    let effect = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_settings_rect")))
        .unwrap();
    h.get_by_label("カメラ").click();
    h.run_steps(4);
    assert!(h.query_by_label("効果の名前").is_none());
    let camera = h
        .ctx
        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique("loop_camera_rect")))
        .unwrap();
    assert!((effect.width() - camera.width()).abs() < 0.5);
    assert!(effect.right() <= bounds.right());
    assert!(camera.right() <= bounds.right());
}

#[test]
fn camera_display_decimals_do_not_mutate_an_untouched_pose() {
    let expected = CameraPose {
        zoom: 1.0 / 0.9,
        center: [0.5, 0.5],
    };
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(400., 200.))
        .build_ui_state(
            |ui, (pose, changed)| {
                *changed |= camera_frame_controls(ui, pose, [1200, 800], AspectRatio::Source);
            },
            (expected, false),
        );
    h.run_steps(8);
    assert_eq!(h.state().0, expected);
    assert!(!h.state().1);
}
