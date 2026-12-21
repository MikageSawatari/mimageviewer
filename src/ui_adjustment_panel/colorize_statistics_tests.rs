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
                    let _ = app.draw_adjustment_panel(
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

struct HintPanelState {
    params: AdjustParams,
    slots: crate::colorize::ColorizePresetSlots,
    read_only: bool,
    opacity: f32,
    changed: bool,
}

fn hint_panel(
    params: AdjustParams,
    read_only: bool,
    opacity: f32,
) -> egui_kittest::Harness<'static, HintPanelState> {
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(420.0, 1800.0))
        .build_ui_state(
            |ui, state: &mut HintPanelState| {
                ui.set_width(360.0);
                ui.set_opacity(state.opacity);
                let availability = crate::final_composite::AiColorizeAvailability {
                    kind: crate::final_composite::AiColorizeAvailabilityKind::NotInstalled,
                    revision: 1,
                };
                state.changed = draw_colorize_settings(
                    ui,
                    &mut state.params,
                    &mut state.slots,
                    state.read_only,
                    &crate::ui_sana_colorize::AiColorizePanelAvailability {
                        light_v6_installed: false,
                        sana: availability.clone(),
                        light_v6: availability,
                    },
                    &mut None,
                    ColorizeMonoStatus::Unknown,
                    Some(stats()),
                )
                .0;
            },
            HintPanelState {
                params,
                slots: Default::default(),
                read_only,
                opacity,
                changed: false,
            },
        )
}

#[test]
fn ai_colorize_lut_hint_is_below_tone_description_and_above_saved_slots() {
    let mut harness = hint_panel(params(), false, 1.0);
    harness.run_steps(2);
    let description = harness
        .get_by_label(crate::colorize::ToneDensityMethod::Off.description())
        .rect();
    let hint = harness.get_by_label(LUT_COLORIZE_TONE_HINT).rect();
    let slots = harness.get_by_label("カラー化設定保存スロット").rect();
    assert!(description.bottom() <= hint.top());
    assert!(hint.bottom() <= slots.top());
    assert_eq!(harness.get_all_by_label(LUT_COLORIZE_TONE_HINT).count(), 1);
}

#[test]
fn ai_colorize_lut_hint_suppresses_same_frame_changes_before_tone_hint() {
    use crate::colorize::ToneDensityMethod;
    for control in [
        ToneDensityMethod::Off.label(),
        "カラー化を有効にする",
        "モノクロ系画像だけに適用",
    ] {
        let mut initial = params();
        if control == ToneDensityMethod::Off.label() {
            initial.colorize.tone_method = ToneDensityMethod::Fast;
        } else if control == "カラー化を有効にする" {
            initial.colorize.mode = ColorizeMode::Disabled;
        }
        let mut harness = hint_panel(initial, false, 1.0);
        harness.run_steps(2);
        harness.get_by_label(control).click();
        // step processes the click's input frames and ends on release, without
        // an extra idle frame that could hide a same-frame regression.
        harness.step();
        assert!(harness.state().changed, "{control}");
        assert!(
            crate::final_composite::should_suggest_tone_conversion(
                &harness.state().params.colorize,
                &stats()
            ),
            "the new values remain eligible: {control}"
        );
        assert!(
            harness.query_by_label(LUT_COLORIZE_TONE_HINT).is_none(),
            "{control}"
        );
        harness.step();
        harness.get_by_label(LUT_COLORIZE_TONE_HINT);
    }
}

fn painted_text_colors(output: &egui::FullOutput, label: &str) -> Vec<egui::Color32> {
    fn collect(shape: &egui::Shape, label: &str, colors: &mut Vec<egui::Color32>) {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                for row in &text.galley.rows {
                    colors.extend(row.visuals.mesh.vertices.iter().map(|vertex| vertex.color));
                }
            }
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, label, colors);
                }
            }
            _ => {}
        }
    }
    let mut colors = Vec::new();
    for shape in &output.shapes {
        collect(&shape.shape, label, &mut colors);
    }
    assert!(
        !colors.is_empty(),
        "the real label must be painted: {label}"
    );
    colors
}

#[test]
fn ai_colorize_lut_hint_preserves_normal_weak_color_in_read_only_controls() {
    // Preserve the caller's opacity too, rather than unconditionally making
    // text opaque in a parent that intentionally fades its entire contents.
    for opacity in [1.0, 0.4] {
        let mut enabled = hint_panel(params(), false, opacity);
        enabled.run_steps(2);
        let mut read_only = hint_panel(params(), true, opacity);
        read_only.run_steps(2);
        assert!(
            read_only
                .get_by_label("カラー化を有効にする")
                .accesskit_node()
                .is_disabled()
        );
        assert_eq!(
            painted_text_colors(enabled.output(), LUT_COLORIZE_TONE_HINT),
            painted_text_colors(read_only.output(), LUT_COLORIZE_TONE_HINT)
        );
        let description = crate::colorize::ToneDensityMethod::Off.description();
        assert_ne!(
            painted_text_colors(enabled.output(), description),
            painted_text_colors(read_only.output(), description)
        );
    }
    let mut disabled = params();
    disabled.colorize.mode = ColorizeMode::Disabled;
    let mut harness = hint_panel(disabled, true, 1.0);
    harness.run_steps(2);
    assert!(harness.query_by_label(LUT_COLORIZE_TONE_HINT).is_none());
}

#[test]
fn ai_colorize_lut_hint_slot_load_invalidates_statistics_and_requests_next_frame() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::Image(
        app.tmp.path().join("lut-hint-slot.png"),
    )];
    app.visible_indices = vec![0];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    app.image_metas = vec![None];
    app.fullscreen_idx = Some(0);
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Adjustment;
    app.settings.adjustment_settings_tab = crate::settings::AdjustmentSettingsTab::Colorize;
    app.set_page_params(0, params());
    let key = install(&mut app, &ctx, 0, stats());
    let mut saved = params().colorize;
    saved.palette = crate::colorize::ColorizePalette::LegacySkin;
    app.settings.colorize_preset_slots.slots[0] = Some(saved.clone());
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1800.0))
        .build_ui_state(
            |root, app| {
                crate::test_ui::full_viewport_ui(root, |ui| {
                    let _ = app.draw_adjustment_panel(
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
    harness.get_by_label(LUT_COLORIZE_TONE_HINT);
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "1")
        .click();
    harness.step();
    assert_eq!(harness.state().effective_params(0).colorize, saved);
    assert!(!harness.state().final_composite_cache.contains_key(&key));
    assert_eq!(harness.state().current_colorize_stats(0), None);
    // The hint is drawn before the clicked slot. The click's existing input
    // repaint guarantees that the next frame observes the adopted parameters.
    harness.get_by_label(LUT_COLORIZE_TONE_HINT);
    assert_eq!(
        harness.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay,
        std::time::Duration::ZERO
    );
    harness.step();
    assert!(harness.query_by_label(LUT_COLORIZE_TONE_HINT).is_none());
}
