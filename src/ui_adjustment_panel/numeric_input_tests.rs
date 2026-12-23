//! Exercise the real panel and its parameter/key changes, without executing image workers.
use super::*;
use crate::app::FinalCompositeEntry;
use crate::colorize::{ColorizeMethod, ColorizeMode};
use crate::final_composite::ColorizeApplicability;
use egui_kittest::kittest::{NodeT, Queryable};
use std::sync::Arc;

const MIX_LABEL: &str = "AI 着色の混ぜ具合";
const MONO_LABEL: &str = "このページの色味: 10";

fn panel(with_mono_result: bool) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    panel_with_color_proxy(with_mono_result, false)
}

fn panel_with_color_proxy(
    with_mono_result: bool,
    color_proxy: bool,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    panel_with_color_proxy_scope(with_mono_result, color_proxy, None)
}

fn panel_with_color_proxy_scope(
    with_mono_result: bool,
    color_proxy: bool,
    standard: Option<bool>,
) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    let mut initialized = false;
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
    if let Some(favorite) = standard {
        app.settings.global_preset = params.clone();
        if favorite {
            let root = app.tmp.path().to_path_buf();
            let favorite = crate::settings::FavoriteEntry::new("colorize-standard".into(), root);
            app.adjustment_favorite_params.insert(favorite.id, params);
            app.settings.favorites.push(favorite);
        }
    } else {
        app.set_page_params(0, params);
    }
    if with_mono_result {
        publish_mono_result(&mut app, 9.9, 12);
    }
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1600.0))
        .build_ui_state(
            move |root_ui, app| {
                if color_proxy && !initialized {
                    install_color_proxy_fixture(app, root_ui.ctx());
                    initialized = true;
                }
                crate::test_ui::full_viewport_ui(root_ui, |ui| {
                    let _ = app.draw_adjustment_panel(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1500.0)),
                        Some((32, 32)),
                        Default::default(),
                    );
                });
                if color_proxy {
                    let material = app.ensure_passthrough_material(root_ui.ctx(), 0).unwrap();
                    let pixels = app
                        .current_passthrough_rendition_pixels_for_test(0)
                        .unwrap();
                    assert!(
                        pixels.pixels().iter().any(|p| p.r() != p.g()),
                        "every drag frame must compose AI colour at the current mix"
                    );
                    root_ui.painter().image(
                        material.source_texture_id(),
                        egui::Rect::from_min_size(egui::pos2(400.0, 0.0), egui::vec2(32.0, 32.0)),
                        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );
                }
            },
            app,
        )
}

fn publish_mono_result(app: &mut crate::app::AppTestEnvForTest, p95: f32, tolerance: u8) {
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
    entry.colorize_applicability = Some(ColorizeApplicability::monochrome(p95, tolerance));
    app.final_composite_cache.insert(key, entry);
}

fn enter_mix_one_digit_per_frame(with_mono_result: bool) {
    let mut harness = panel(with_mono_result);
    harness.run_steps(3);
    let mono_label = if with_mono_result {
        MONO_LABEL
    } else {
        "このページの色味: 未判定"
    };
    let before = status_and_mix_vertical_bounds(&harness, mono_label);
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
        }
        assert_eq!(status_and_mix_vertical_bounds(&harness, mono_label), before);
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
fn ai_colorize_panel_numeric_entry_keeps_mono_value_and_positions() {
    enter_mix_one_digit_per_frame(true);
}

#[test]
fn ai_colorize_panel_numeric_entry_keeps_focus_without_mono_result() {
    enter_mix_one_digit_per_frame(false);
}

fn status_and_mix_vertical_bounds(
    harness: &egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>,
    mono_label: &str,
) -> [f64; 6] {
    let row = harness.get_by_label(mono_label);
    let row_bounds = row.accesskit_node().data().bounds().expect("status bounds");
    let mix = harness.get_by_role_and_label(egui::accesskit::Role::SpinButton, MIX_LABEL);
    let mix_bounds = mix
        .accesskit_node()
        .data()
        .bounds()
        .expect("mix input bounds");
    let slider = harness.get_by_role_and_label(egui::accesskit::Role::Slider, MIX_LABEL);
    let slider_bounds = slider
        .accesskit_node()
        .data()
        .bounds()
        .expect("mix rail bounds");
    [
        row_bounds.y0,
        row_bounds.y1,
        mix_bounds.y0,
        mix_bounds.y1,
        slider_bounds.y0,
        slider_bounds.y1,
    ]
}

#[test]
fn ai_colorize_panel_mix_drag_keeps_positions_through_classification_changes() {
    for (initially_known, first_p95) in [(false, 12.4), (false, 9.9), (true, 12.4)] {
        let mut harness = panel(initially_known);
        harness.run_steps(3);
        let mut label = if initially_known {
            MONO_LABEL
        } else {
            "このページの色味: 未判定"
        };
        let before = status_and_mix_vertical_bounds(&harness, label);
        let slider = harness.get_by_role_and_label(egui::accesskit::Role::Slider, MIX_LABEL);
        let bounds = slider
            .accesskit_node()
            .data()
            .bounds()
            .expect("mix rail bounds");
        let y = ((bounds.y0 + bounds.y1) * 0.5) as f32;
        let start = egui::pos2(((bounds.x0 + bounds.x1) * 0.5) as f32, y);
        let end_x = bounds.x0 as f32 + 8.0;
        harness.event(egui::Event::PointerMoved(start));
        harness.event(egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
        assert_eq!(status_and_mix_vertical_bounds(&harness, label), before);
        let mut previous_mix = harness.state().effective_params(0).colorize.ai_mix;
        for (fraction, p95) in [(0.2, first_p95), (0.4, 9.9), (0.6, 12.4), (0.8, 9.9)] {
            let pos = egui::pos2(start.x + (end_x - start.x) * fraction, y);
            harness.event(egui::Event::PointerMoved(pos));
            harness.run_steps(1);
            assert_eq!(status_and_mix_vertical_bounds(&harness, label), before);
            let mix = harness.state().effective_params(0).colorize.ai_mix;
            assert_ne!(mix, previous_mix, "drag must keep following the pointer");
            previous_mix = mix;
            assert!(harness.state().current_colorize_applicability(0).is_none());
            // Deliver while the pointer is still held, then move again on the next frame.
            publish_mono_result(harness.state_mut(), p95, 12);
            harness.run_steps(1);
            label = if p95 > 12.0 {
                "このページの色味: 13"
            } else {
                MONO_LABEL
            };
            assert_eq!(status_and_mix_vertical_bounds(&harness, label), before);
            assert_eq!(
                harness.query_by_label(COLORIZE_MONO_REJECTED).is_some(),
                p95 > 12.0
            );
        }
        harness.event(egui::Event::PointerButton {
            pos: egui::pos2(start.x + (end_x - start.x) * 0.8, y),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
        assert_eq!(status_and_mix_vertical_bounds(&harness, label), before);
    }
}

#[test]
fn ai_colorize_panel_first_mono_result_replaces_unknown_without_moving_controls() {
    for p95 in [9.9, 12.4] {
        let mut harness = panel(false);
        harness.run_steps(3);
        let before = status_and_mix_vertical_bounds(&harness, "このページの色味: 未判定");
        publish_mono_result(harness.state_mut(), p95, 12);
        harness.run_steps(1);
        let label = if p95 > 12.0 {
            "このページの色味: 13"
        } else {
            MONO_LABEL
        };
        assert_eq!(status_and_mix_vertical_bounds(&harness, label), before);
        assert!(harness.query_by_label("このページの色味: 未判定").is_none());
    }
}

#[test]
fn ai_colorize_panel_effective_tolerance_changes_keep_lower_controls_in_place() {
    let mut harness = panel(false);
    harness.run_steps(3);
    publish_mono_result(harness.state_mut(), 12.4, 12);
    harness.run_steps(1);
    let before = status_and_mix_vertical_bounds(&harness, "このページの色味: 13");
    let method_y = harness
        .get_by_label("方式")
        .accesskit_node()
        .data()
        .bounds()
        .unwrap()
        .y0;
    for (tolerance, rejected) in [(13, false), (12, true), (13, false)] {
        let mut params = harness.state().effective_params(0).clone();
        params.colorize.mono_tolerance = tolerance;
        harness.state_mut().set_page_params(0, params);
        assert!(harness.state().current_colorize_applicability(0).is_none());
        harness.run_steps(1);
        assert_eq!(
            harness.query_by_label(COLORIZE_MONO_REJECTED).is_some(),
            rejected
        );
        assert_eq!(
            status_and_mix_vertical_bounds(&harness, "このページの色味: 13"),
            before
        );
        assert_eq!(
            harness
                .get_by_label("方式")
                .accesskit_node()
                .data()
                .bounds()
                .unwrap()
                .y0,
            method_y
        );
    }
}

#[test]
fn ai_colorize_panel_page_override_uses_effective_tolerance_with_standard_selection() {
    let mut harness = panel(false);
    harness.run_steps(3);
    {
        let app = harness.state_mut();
        app.settings.global_preset.colorize.mode = ColorizeMode::MonochromeOnly;
        app.settings.global_preset.colorize.method = ColorizeMethod::Ai;
        app.settings.global_preset.colorize.mono_tolerance = 5;
        let mut params = app.effective_params(0).clone();
        params.colorize.mono_tolerance = 20;
        app.set_page_params(0, params);
        app.adjust_scope_selection = crate::app::AdjustScopeSelection::Standard;
    }
    publish_mono_result(harness.state_mut(), 12.4, 20);
    harness.run_steps(1);
    harness.state_mut().input_generation.insert(0, 1);
    assert!(harness.state().current_colorize_applicability(0).is_none());
    harness.run_steps(1);
    assert_eq!(
        harness.state().adjust_scope_selection,
        crate::app::AdjustScopeSelection::Standard
    );
    // Existing policy forces the displayed scope to Page while an override exists,
    // even when the stored selection is Standard. Do not alter that policy for this test.
    assert_eq!(
        effective_adjust_scope_selection(true, harness.state().adjust_scope_selection),
        crate::app::AdjustScopeSelection::Page
    );
    assert_eq!(
        harness
            .state()
            .settings
            .global_preset
            .colorize
            .mono_tolerance,
        5
    );
    assert_eq!(
        harness.state().effective_params(0).colorize.mono_tolerance,
        20
    );
    harness.get_by_label("このページの色味: 13");
    assert!(harness.query_by_label(COLORIZE_MONO_REJECTED).is_none());
}

fn install_color_proxy_fixture(app: &mut crate::app::AppTestEnvForTest, ctx: &egui::Context) {
    let pixels = Arc::new(egui::ColorImage::filled([32, 32], egui::Color32::GRAY));
    let texture = ctx.load_texture(
        "ai-colorize-drag-source",
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.bind_display_texture_identity(&texture, app.item_id(0));
    app.thumbnails[0] = crate::grid_item::ThumbnailState::loaded_raster(
        texture.clone(),
        crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
            evaluated_display_px: 32,
        },
        false,
        32,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((32, 32)),
        None,
    );
    app.thumb_pixels.insert(0, pixels.clone());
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
    entry.ai_colorize_conditions =
        crate::app::sana_colorize::AiColorizeConditions::from_params(app.effective_params(0));
    entry.ai_colorize = crate::app::sana_colorize::EntryAiColorize::Applied(Arc::new(
        crate::ai::sana_colorize::AiColorizeResult {
            w: 1,
            h: 1,
            rgb: vec![220, 110, 50],
        },
    ));
    app.final_composite_cache.insert(key, entry);
}

#[test]
fn ai_colorize_panel_mix_drag_draws_colored_passthrough_every_frame() {
    colorize_drag_in_scope(None, DragControl::Mix);
}

#[test]
fn ai_colorize_global_standard_drag_release_keeps_colored_proxy() {
    colorize_drag_in_scope(Some(false), DragControl::Mix);
}

#[test]
fn ai_colorize_favorite_standard_drag_release_keeps_colored_proxy() {
    colorize_drag_in_scope(Some(true), DragControl::Mix);
}

#[test]
fn ai_colorize_brightness_drag_release_keeps_colored_proxy_in_every_scope() {
    for standard in [None, Some(false), Some(true)] {
        colorize_drag_in_scope(standard, DragControl::Brightness);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum DragControl {
    Mix,
    Brightness,
}

impl DragControl {
    fn value(self, params: &AdjustParams) -> f32 {
        match self {
            Self::Mix => f32::from(params.colorize.ai_mix),
            Self::Brightness => params.brightness,
        }
    }
}

/// `panel_with_color_proxy_scope` asserts colour on every drawn frame.
fn colorize_drag_in_scope(standard: Option<bool>, control: DragControl) {
    let mut harness = panel_with_color_proxy_scope(false, true, standard);
    let label = match control {
        DragControl::Mix => MIX_LABEL,
        DragControl::Brightness => {
            harness.state_mut().settings.adjustment_settings_tab =
                crate::settings::AdjustmentSettingsTab::ColorTone;
            "明るさ"
        }
    };
    harness.run_steps(3);
    let slider = harness.get_by_role_and_label(egui::accesskit::Role::Slider, label);
    let bounds = slider.accesskit_node().data().bounds().unwrap();
    let start = egui::pos2(
        ((bounds.x0 + bounds.x1) * 0.5) as f32,
        ((bounds.y0 + bounds.y1) * 0.5) as f32,
    );
    let end_x = bounds.x0 as f32 + 20.0;
    harness.event(egui::Event::PointerMoved(start));
    harness.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run_steps(1);
    let mut previous = control.value(harness.state().effective_params(0));
    let mut previous_pixels = harness
        .state()
        .current_passthrough_rendition_pixels_for_test(0)
        .unwrap();
    for fraction in [0.2, 0.4, 0.6, 0.8] {
        harness.event(egui::Event::PointerMoved(egui::pos2(
            start.x + (end_x - start.x) * fraction,
            start.y,
        )));
        harness.run_steps(1);
        let value = control.value(harness.state().effective_params(0));
        assert_ne!(value, previous);
        let pixels = harness
            .state()
            .current_passthrough_rendition_pixels_for_test(0)
            .unwrap();
        assert_ne!(pixels, previous_pixels);
        previous = value;
        previous_pixels = pixels;
    }
    harness.event(egui::Event::PointerButton {
        pos: egui::pos2(start.x + (end_x - start.x) * 0.8, start.y),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run_steps(1);
    if let Some(favorite) = standard {
        assert!(!harness.state().adjustment_page_params.contains_key(&0));
        let saved = if favorite {
            harness
                .state()
                .adjustment_favorite_params
                .values()
                .next()
                .unwrap()
        } else {
            &harness.state().settings.global_preset
        };
        assert_eq!(control.value(saved), previous);
    } else {
        let saved = &harness.state().adjustment_page_params[&0];
        assert_eq!(control.value(saved), previous);
    }
    // The saved value is drawn too, not only the frame of the release.
    harness.run_steps(2);
}

#[test]
fn ai_colorize_global_standard_numeric_input_keeps_colored_proxy() {
    let mut harness = panel_with_color_proxy_scope(false, true, Some(false));
    harness.run_steps(3);
    assert!(!harness.state().adjustment_page_params.contains_key(&0));
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, MIX_LABEL)
        .click();
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.event(egui::Event::Text("60".into()));
    harness.run_steps(2);
    assert_eq!(harness.state().settings.global_preset.colorize.ai_mix, 60);
    assert!(!harness.state().adjustment_page_params.contains_key(&0));
}
