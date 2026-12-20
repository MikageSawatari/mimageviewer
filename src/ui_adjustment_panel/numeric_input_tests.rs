//! Exercise the real panel and its parameter/key changes, without executing image workers.
use super::*;
use crate::app::FinalCompositeEntry;
use crate::colorize::{ColorizeMethod, ColorizeMode};
use crate::final_composite::ColorizeApplicability;
use egui_kittest::kittest::Queryable;
use std::sync::Arc;

const MIX_LABEL: &str = "AI 着色の混ぜ具合";
const MONO_LABEL: &str = "このページの色味: 10";

fn panel(with_mono_result: bool) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::Image(
        app.tmp.path().join("numeric-colorize.png"),
    )];
    app.visible_indices = vec![0];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    app.image_metas = vec![None];
    app.fullscreen_idx = Some(0);
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Adjustment;
    app.settings.adjustment_settings_tab = crate::settings::AdjustmentSettingsTab::Colorize;
    app.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
    let (service, _) = crate::ai::sana_colorize::service::test_ticket_for_test(
        crate::ai::sana_colorize::service::TicketState::Waiting,
    );
    app.install_ai_colorize_service_for_draw_test(service);
    let mut params = AdjustParams::default();
    params.colorize.method = ColorizeMethod::Ai;
    params.colorize.mode = ColorizeMode::MonochromeOnly;
    params.colorize.ai_mix = 100;
    app.set_page_params(0, params);
    if with_mono_result {
        // This is the exact entry that App's real key lookup reads. Changing mix
        // through the panel invalidates that lookup without a test-only toggle.
        let ctx = egui::Context::default();
        let pixels = Arc::new(egui::ColorImage::filled([32, 32], egui::Color32::GRAY));
        let texture = ctx.load_texture(
            "numeric-colorize",
            pixels.clone(),
            egui::TextureOptions::LINEAR,
        );
        let key = app.final_composite_key_for_pixels(
            app.current_edit_result_key(0),
            pixels.resolution(),
            app.effective_params(0),
        );
        let mut entry = FinalCompositeEntry::raster(
            None,
            pixels.resolution(),
            pixels,
            texture,
            egui::TextureOptions::LINEAR,
            true,
        );
        entry.colorize_applicability = Some(ColorizeApplicability::monochrome(9.9, 12));
        app.final_composite_cache.insert(key, entry);
    }
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1600.0))
        .build_ui_state(
            |root_ui, app| {
                crate::test_ui::full_viewport_ui(root_ui, |ui| {
                    let _ = app.draw_adjustment_panel(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1500.0)),
                        Some((32, 32)),
                        Default::default(),
                    );
                });
            },
            app,
        )
}

fn enter_mix_one_digit_per_frame(with_mono_result: bool) {
    let mut harness = panel(with_mono_result);
    harness.run_steps(3);
    assert_eq!(
        harness.query_by_label(MONO_LABEL).is_some(),
        with_mono_result
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, MIX_LABEL)
        .click();
    harness.run_steps(2);
    assert!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, MIX_LABEL)
            .is_focused()
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    for (digit, expected) in [("1", 1), ("0", 10), ("0", 100)] {
        harness.event(egui::Event::Text(digit.into()));
        harness.run_steps(2);
        assert_eq!(
            harness.state().effective_params(0).colorize.ai_mix,
            expected,
            "each digit must update the real page parameters immediately"
        );
        if expected != 100 {
            assert!(harness.state().current_colorize_applicability(0).is_none());
            assert!(
                harness.query_by_label(MONO_LABEL).is_none(),
                "changing mix must remove the stale classification row"
            );
        }
        assert!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::SpinButton, MIX_LABEL)
                .is_focused(),
            "numeric focus lost after digit {digit:?}, value={expected}, initially_classified={with_mono_result}"
        );
    }
    assert_eq!(harness.state().effective_params(0).colorize.ai_mix, 100);
}

#[test]
fn ai_colorize_panel_numeric_entry_keeps_focus_when_mono_result_disappears() {
    enter_mix_one_digit_per_frame(true);
}

#[test]
fn ai_colorize_panel_numeric_entry_keeps_focus_without_mono_result() {
    enter_mix_one_digit_per_frame(false);
}
