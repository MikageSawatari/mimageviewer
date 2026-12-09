use super::*;
use crate::app::FinalCompositeEntry;
use crate::colorize::{ColorizeMethod, ColorizeMode};
use crate::final_composite::{ColorizeAiState, ColorizeStatistics};
use egui_kittest::kittest::{NodeT, Queryable};

fn stats() -> ColorizeStatistics {
    ColorizeStatistics {
        valid_samples: 256,
        mean_saturation: Some(0.0),
        colored_fraction: Some(0.0),
        midtone_fraction: Some(0.0),
        method: ColorizeMethod::Lut,
        ai_state: ColorizeAiState::NotApplicable,
        lut_applied: true,
    }
}

fn params() -> AdjustParams {
    let mut params = AdjustParams::default();
    params.colorize.method = ColorizeMethod::Lut;
    params.colorize.mode = ColorizeMode::AllImages;
    params.colorize.tone_method = crate::colorize::ToneDensityMethod::Off;
    params
}

fn install(
    app: &mut App,
    ctx: &egui::Context,
    idx: usize,
    statistics: ColorizeStatistics,
) -> crate::app::FinalCompositeKey {
    let pixels = Arc::new(egui::ColorImage::filled([16, 16], egui::Color32::WHITE));
    let texture = ctx.load_texture(
        format!("colorize-statistics-{idx}"),
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    let key = app.final_composite_key_for_pixels(
        app.current_edit_result_key(idx),
        pixels.size,
        app.effective_params(idx),
    );
    let mut entry = FinalCompositeEntry::raster(
        None,
        pixels.size,
        pixels,
        texture,
        egui::TextureOptions::LINEAR,
        true,
    );
    entry.colorize_stats = Some(statistics);
    app.final_composite_cache.insert(key, entry);
    key
}

#[test]
fn ai_colorize_lut_hint_uses_selected_spread_page_and_rejects_old_results() {
    let ctx = egui::Context::default();
    let mut app = crate::app::tests::phase_c_support::setup_app();
    app.settings.global_preset = params();
    app.settings.adjustment_settings_tab = crate::settings::AdjustmentSettingsTab::Colorize;
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.fullscreen_idx = Some(0);
    app.adjust_spread_target = Some(crate::app::AdjustSpreadTarget::Right);
    for idx in 0..2 {
        app.items
            .push(crate::grid_item::GridItem::Image(std::path::PathBuf::from(
                format!(r"G:\colorize-statistics\{idx}.png"),
            )));
        app.thumbnails
            .push(crate::grid_item::ThumbnailState::Pending);
        let mut statistics = stats();
        if idx == 1 {
            statistics.colored_fraction = Some(1.0);
        }
        install(&mut app, &ctx, idx, statistics);
    }
    app.visible_indices = vec![0, 1];
    app.viewer_navigation_caches.invalidate();
    assert!(crate::final_composite::should_suggest_tone_conversion(
        &params().colorize,
        &stats()
    ));
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1800.0))
        .build_ui_state(
            |root, app| {
                crate::test_ui::full_viewport_ui(root, |ui| {
                    app.draw_adjustment_panel(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1700.0)),
                        Some((16, 16)),
                        Default::default(),
                    );
                });
            },
            app,
        );
    harness.run_steps(3);
    assert!(harness.query_by_label(LUT_COLORIZE_TONE_HINT).is_none());
    harness.get_by_label("左ページ").click();
    harness.run_steps(3);
    harness.get_by_label(LUT_COLORIZE_TONE_HINT);
    harness.state_mut().input_generation.insert(0, 1);
    harness.run_steps(3);
    assert!(
        harness.query_by_label(LUT_COLORIZE_TONE_HINT).is_none(),
        "a new input key invalidates the old measurements"
    );
}

#[test]
fn ai_colorize_statistics_panel_rejects_wrong_keys_unmeasured_and_provisional_entries() {
    for case in 0..5 {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        app.items = vec![crate::grid_item::GridItem::Image(
            "colorize-statistics.png".into(),
        )];
        app.settings.global_preset = params();
        let key = install(&mut app, &ctx, 0, stats());
        assert_eq!(app.current_colorize_stats(0), Some(stats()));
        match case {
            0 => {
                app.final_composite_cache
                    .get_mut(&key)
                    .unwrap()
                    .colorize_stats = None;
            }
            1 => {
                app.final_composite_cache.get_mut(&key).unwrap().complete = false;
            }
            2 => {
                let entry = app.final_composite_cache.remove(&key).unwrap();
                let mut old = key;
                old.params_hash ^= 1;
                app.final_composite_cache.insert(old, entry);
            }
            3 => {
                let entry = app.final_composite_cache.remove(&key).unwrap();
                let mut old = key;
                old.edit_key.idx = 1;
                app.final_composite_cache.insert(old, entry);
            }
            4 => {
                app.items_generation = app.items_generation.wrapping_add(1);
            }
            _ => unreachable!(),
        }
        assert_eq!(app.current_colorize_stats(0), None, "case {case}");
    }
}

#[test]
fn ai_colorize_lut_hint_does_not_show_for_missing_or_transparent_measurements() {
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, statistics: &mut Option<ColorizeStatistics>| {
                draw_colorize_lut_hint(ui, &params().colorize, *statistics);
            },
            None,
        );
    harness.run_steps(2);
    assert!(harness.query_by_label(LUT_COLORIZE_TONE_HINT).is_none());
    let mut transparent = stats();
    transparent.valid_samples = 0;
    transparent.mean_saturation = None;
    transparent.colored_fraction = None;
    transparent.midtone_fraction = None;
    *harness.state_mut() = Some(transparent);
    harness.run_steps(2);
    assert!(harness.query_by_label(LUT_COLORIZE_TONE_HINT).is_none());
    *harness.state_mut() = Some(stats());
    harness.run_steps(2);
    harness.get_by_label(LUT_COLORIZE_TONE_HINT);
}
