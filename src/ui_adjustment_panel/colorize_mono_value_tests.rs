use super::*;
use crate::colorize::ColorizeMode;
use crate::final_composite::{
    AiColorizeStage, ColorizeApplicability, FinalCompositeResult,
    build_final_composite_plan_without_ai, execute_final_composite,
};
use std::sync::{Arc, atomic::AtomicBool};

#[test]
fn colorize_mono_summary_override_retains_the_actual_decision_residual() {
    let source = Arc::new(egui::ColorImage::filled([8, 8], egui::Color32::GRAY));
    let mut params = AdjustParams::default();
    params.colorize.mode = ColorizeMode::MonochromeOnly;
    params.colorize.method = crate::colorize::ColorizeMethod::Ai;
    for residual in [12.4, 9.9] {
        let decision = ColorizeApplicability::monochrome(residual, 12);
        let mut plan = build_final_composite_plan_without_ai(&params, None);
        plan.colorize_applicable_override = Some(decision);
        let FinalCompositeResult::Ready { timing, .. } =
            execute_final_composite(source.clone(), plan, &AtomicBool::new(false))
        else {
            panic!("uncancelled composition");
        };
        assert_eq!(timing.colorize_applicability, decision);
        assert_eq!(timing.colorize_applied, residual <= 12.0);
    }
}

#[test]
fn colorize_mono_worker_records_the_residual_of_its_tone_adjusted_input() {
    let source = Arc::new(egui::ColorImage::new(
        [16, 16],
        (0..256)
            .map(|i| {
                egui::Color32::from_rgb(i as u8, ((i * 67) % 256) as u8, ((i * 113) % 256) as u8)
            })
            .collect(),
    ));
    let mut params = AdjustParams::default();
    params.brightness = 11.0;
    params.saturation = 23.0;
    params.colorize.mode = ColorizeMode::MonochromeOnly;
    params.colorize.method = crate::colorize::ColorizeMethod::Ai;
    let expected = crate::adjustment::apply_adjustments_fast(&source, &params);
    let residual = crate::colorize::near_monochrome_p95_residual(&expected);
    let mut plan = build_final_composite_plan_without_ai(&params, None);
    plan.smart_sharpen = 0;
    plan.ai_colorize = AiColorizeStage::NotApplicable;
    let FinalCompositeResult::Ready { timing, .. } =
        execute_final_composite(source, plan, &AtomicBool::new(false))
    else {
        panic!("uncancelled composition");
    };
    assert_eq!(
        timing.colorize_applicability,
        ColorizeApplicability::monochrome(residual, 12)
    );
    assert_eq!(
        timing.colorize_applied,
        crate::colorize::should_apply(&expected, &params.colorize)
    );
}

#[test]
fn colorize_mono_all_images_and_disabled_do_not_publish_a_residual() {
    let source = Arc::new(egui::ColorImage::filled([8, 8], egui::Color32::GRAY));
    for mode in [ColorizeMode::AllImages, ColorizeMode::Disabled] {
        let mut params = AdjustParams::default();
        params.colorize.mode = mode;
        params.colorize.method = crate::colorize::ColorizeMethod::Ai;
        let mut plan = build_final_composite_plan_without_ai(&params, None);
        plan.colorize_applicable_override = Some(ColorizeApplicability::monochrome(12.4, 12));
        let FinalCompositeResult::Ready { timing, .. } =
            execute_final_composite(source.clone(), plan, &AtomicBool::new(false))
        else {
            panic!("uncancelled composition");
        };
        assert_eq!(timing.colorize_applicability.p95_residual, None);
        assert_eq!(
            colorize_mono_status_text(Some(timing.colorize_applicability)),
            "このページの色味: 未判定"
        );
    }
    assert_eq!(colorize_mono_status_text(None), "このページの色味: 未判定");
}

#[test]
fn colorize_mono_status_rounds_up_the_first_line() {
    assert_eq!(
        colorize_mono_status_text(Some(ColorizeApplicability::monochrome(12.4, 12))),
        "このページの色味: 13"
    );
    assert_eq!(
        colorize_mono_status_text(Some(ColorizeApplicability::monochrome(9.9, 12))),
        "このページの色味: 10"
    );
}

#[test]
fn colorize_mono_panel_uses_the_selected_spread_page_and_rejects_stale_keys() {
    use crate::app::{AdjustSpreadTarget, FinalCompositeEntry};
    use crate::grid_item::ThumbnailState;
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::tests::phase_c_support::setup_app();
    app.settings.global_preset.colorize.mode = ColorizeMode::MonochromeOnly;
    app.settings.global_preset.colorize.method = crate::colorize::ColorizeMethod::Ai;
    app.settings.adjustment_settings_tab = crate::settings::AdjustmentSettingsTab::Colorize;
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.fullscreen_idx = Some(0);
    app.adjust_spread_target = Some(AdjustSpreadTarget::Right);
    let ctx = egui::Context::default();
    for (idx, residual) in [12.4, 9.9].into_iter().enumerate() {
        app.items
            .push(crate::grid_item::GridItem::Image(std::path::PathBuf::from(
                format!(r"G:\colorize-mono-test\{idx}.png"),
            )));
        app.thumbnails.push(ThumbnailState::Pending);
        let pixels = Arc::new(egui::ColorImage::filled([16, 16], egui::Color32::GRAY));
        let texture = ctx.load_texture(
            format!("colorize-mono-{idx}"),
            pixels.as_ref().clone(),
            egui::TextureOptions::LINEAR,
        );
        let key = app.final_composite_key_for_pixels(
            app.current_edit_result_key(idx),
            pixels.resolution(),
            app.effective_params(idx),
        );
        let mut entry = FinalCompositeEntry::raster(
            None,
            pixels.resolution(),
            pixels,
            texture,
            egui::TextureOptions::LINEAR,
            true,
        );
        entry.colorize_applicability = Some(ColorizeApplicability::monochrome(residual, 12));
        app.final_composite_cache.insert(key, entry);
    }
    app.visible_indices = vec![0, 1];
    app.viewer_navigation_caches.invalidate();
    assert_eq!(
        app.current_colorize_applicability(0).unwrap().p95_residual,
        Some(12.4)
    );
    assert_eq!(
        app.current_colorize_applicability(1).unwrap().p95_residual,
        Some(9.9)
    );
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1600.0))
        .build_ui_state(
            |root_ui, app| {
                crate::test_ui::full_viewport_ui(root_ui, |ui| {
                    let _ = app.draw_adjustment_panel(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1500.0)),
                        Some((16, 16)),
                        Default::default(),
                    );
                });
            },
            app,
        );
    harness.run_steps(3);
    harness.get_by_label("このページの色味: 10");
    assert!(harness.query_by_label("このページの色味: 13").is_none());
    harness.get_by_label("左ページ").click();
    harness.run_steps(3);
    assert_eq!(
        harness.state().adjust_spread_target,
        Some(AdjustSpreadTarget::Left)
    );
    harness.get_by_label("このページの色味: 13");
    harness.state_mut().input_generation.insert(0, 1);
    assert_eq!(harness.state().current_colorize_applicability(0), None);
    harness.run_steps(3);
    harness.get_by_label("このページの色味: 13");
    harness.get_by_label("右ページ").click();
    harness.run_steps(3);
    harness.get_by_label("このページの色味: 10");
    assert!(harness.query_by_label("このページの色味: 13").is_none());
    // A page with no current result cannot borrow the opposite page's remembered value.
    harness.state_mut().input_generation.insert(0, 2);
    harness.get_by_label("左ページ").click();
    harness.run_steps(3);
    harness.get_by_label("このページの色味: 未判定");
}

#[test]
fn colorize_mono_display_resolver_preserves_current_and_scopes_memory_to_page() {
    let mut app = crate::app::tests::phase_c_support::setup_app();
    app.items = vec![
        crate::grid_item::GridItem::Image("first.png".into()),
        crate::grid_item::GridItem::Image("second.png".into()),
    ];
    let key = app.current_edit_result_key(0);
    let page = ColorizeMonoPage::from(key);
    let remembered = Some(RememberedColorizeMonoValue { page, p95: 12.4 });
    let current = ColorizeApplicability::monochrome(9.9, 12);
    assert_eq!(
        resolve_colorize_mono_status(page, Some(current), remembered, 12),
        Some(current)
    );
    let remembered_decision = Some(ColorizeApplicability::monochrome(12.4, 12));
    assert_eq!(
        resolve_colorize_mono_status(page, None, remembered, 12),
        remembered_decision
    );
    assert_eq!(resolve_colorize_mono_status(page, None, None, 12), None);
    for other in [
        ColorizeMonoPage::from(app.current_edit_result_key(1)),
        ColorizeMonoPage {
            items_generation: page.items_generation + 1,
            ..page
        },
        ColorizeMonoPage {
            item_id: app.current_edit_result_key(1).item_id,
            ..page
        },
        ColorizeMonoPage { idx: 1, ..page },
    ] {
        assert_eq!(
            resolve_colorize_mono_status(other, None, remembered, 12),
            None
        );
    }
    let mut regenerated = key;
    regenerated.source_gen += 1;
    regenerated.local_gen += 1;
    assert_eq!(
        resolve_colorize_mono_status(regenerated.into(), None, remembered, 12),
        remembered_decision
    );
    assert_eq!(
        resolve_colorize_mono_status(page, Some(ColorizeApplicability::default()), remembered, 12),
        remembered_decision
    );
    for (tolerance, applies) in [(12, false), (13, true), (12, false)] {
        let decision = resolve_colorize_mono_status(page, None, remembered, tolerance).unwrap();
        assert_eq!(decision.applies, applies);
        assert_eq!(
            colorize_mono_status_text(Some(decision)),
            "このページの色味: 13"
        );
    }
}

#[test]
fn colorize_mono_disabled_panel_keeps_the_status_row() {
    use egui_kittest::kittest::Queryable;
    for (status, label) in [
        (
            Some(ColorizeApplicability::monochrome(9.9, 12)),
            "このページの色味: 10",
        ),
        (None, "このページの色味: 未判定"),
    ] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(360.0, 1200.0))
            .build_ui(move |ui| {
                let mut params = AdjustParams::default();
                params.colorize.mode = ColorizeMode::Disabled;
                let mut slots = crate::colorize::ColorizePresetSlots::default();
                let mut setup = None;
                let availability = crate::ui_sana_colorize::AiColorizePanelAvailability {
                    sana: crate::final_composite::AiColorizeAvailability {
                        kind: crate::final_composite::AiColorizeAvailabilityKind::NotInstalled,
                        revision: 1,
                    },
                    light_v6: crate::final_composite::AiColorizeAvailability {
                        kind: crate::final_composite::AiColorizeAvailabilityKind::NotInstalled,
                        revision: 1,
                    },
                    light_v6_installed: false,
                };
                draw_colorize_settings(
                    ui,
                    &mut params,
                    &mut slots,
                    false,
                    &availability,
                    &mut setup,
                    status,
                    None,
                );
            });
        harness.run_steps(3);
        harness.get_by_label(label);
    }
}

#[test]
fn colorize_mono_status_reserves_explanation_at_each_width() {
    for width in [200.0, 258.0, 320.0] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(width + 32.0, 500.0))
            .build_ui_state(
                move |ui, state: &mut (ColorizeMonoStatus, f32)| {
                    ui.set_width(width);
                    let top = ui.cursor().min.y;
                    draw_colorize_mono_status(ui, state.0);
                    state.1 = ui.cursor().min.y - top;
                },
                (None, 0.0),
            );
        harness.run_steps(1);
        let unknown_height = harness.state().1;
        for p95 in [9.9, 12.4, 9.9] {
            harness.state_mut().0 = Some(ColorizeApplicability::monochrome(p95, 12));
            harness.run_steps(1);
            assert_eq!(
                harness.state().1,
                unknown_height,
                "width={width}, p95={p95}"
            );
        }
    }
}
