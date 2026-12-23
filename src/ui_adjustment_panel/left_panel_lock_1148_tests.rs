//! Headless coverage for the actual still-panel lock button; no native app or real profile.
use super::*;
use crate::ui_helpers::{LeftPanelPresentation, MetadataPanelOpenState};
use egui_kittest::kittest::Queryable;

#[test]
fn left_panel_lock_1148_tabs_and_buttons_fit_standard_width_at_offset_origin() {
    for presentation in [
        LeftPanelPresentation::Transient,
        LeftPanelPresentation::Locked,
    ] {
        for click_to_show in [false, true] {
            let rect =
                egui::Rect::from_min_size(egui::pos2(37.5, 51.25), egui::vec2(292.0, HEADER_H));
            let text_widths = [52.0, 65.0, 78.0];
            let layout = left_panel_header_layout(rect, click_to_show, presentation, text_widths);
            assert_eq!(
                layout.close.is_some(),
                click_to_show && presentation != LeftPanelPresentation::Locked
            );
            for pair in layout.tabs.windows(2) {
                assert!(pair[0].right() < pair[1].left());
            }
            for (tab, text) in layout.tabs.iter().zip(text_widths) {
                assert!(tab.width() >= text);
            }
            assert!(layout.tabs[2].right() < layout.lock.left());
            let last = if let Some(close) = layout.close {
                assert!(layout.lock.right() < close.left());
                close
            } else {
                layout.lock
            };
            assert!(rect.contains_rect(last));
            assert!((last.right() - (rect.right() - BODY_PAD_RIGHT)).abs() < 0.01);
        }
    }
}

#[test]
fn left_panel_lock_1148_measured_labels_fit_the_header() {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    ctx.run_ui(egui::RawInput::default(), |ui| {
        for font_size in [11.0, 13.0] {
            let widths = left_panel_tab_text_widths(ui.painter(), font_size);
            for presentation in [
                LeftPanelPresentation::Transient,
                LeftPanelPresentation::Locked,
            ] {
                let rect =
                    egui::Rect::from_min_size(egui::pos2(37.5, 51.25), egui::vec2(292.0, HEADER_H));
                let layout = left_panel_header_layout(rect, true, presentation, widths);
                for (tab, text) in layout.tabs.iter().zip(widths) {
                    assert!(
                        tab.width() + 0.01 >= text,
                        "the actual label must fit its tab"
                    );
                }
                assert!(layout.tabs[2].right() < layout.lock.left());
                assert!(rect.contains_rect(layout.close.unwrap_or(layout.lock)));
            }
        }
    })
    .drop_without_applying_deltas();
}

#[test]
fn left_panel_lock_1148_tooltip_distinguishes_f11_and_narrow_window() {
    let suppressed = left_panel_lock_hint(true, true, false);
    assert!(suppressed.contains("全画面中は固定設定を保持して自動表示にします"));
    assert!(!suppressed.contains("幅が足りない"));
    let narrow = left_panel_lock_hint(true, false, false);
    assert!(narrow.contains("幅が足りないため自動表示にしています"));
    assert!(!narrow.contains("全画面中"));
    assert_eq!(
        left_panel_lock_hint(true, false, true),
        "固定を解除 (画像へ重ねる一時表示に戻す)"
    );
    assert!(!left_panel_lock_hint(false, true, false).contains("自動表示"));
}

pub(crate) fn draw_frame(
    ctx: &egui::Context,
    app: &mut App,
    presentation: LeftPanelPresentation,
    events: Vec<egui::Event>,
) {
    let _ = ctx
        .run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 1000.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    crate::test_ui::full_viewport_ui(root_ui, |ui| {
                        let _ = app.draw_adjustment_panel_with_presentation(
                            ui,
                            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(292.0, 900.0)),
                            Some((100, 200)),
                            Default::default(),
                            presentation,
                        );
                    });
                });
            },
        )
        .drop_without_applying_deltas();
}

pub(crate) fn click_lock(ctx: &egui::Context, app: &mut App, presentation: LeftPanelPresentation) {
    let header_rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(292.0, HEADER_H));
    let click_to_show = app.settings.fullscreen_side_panel_mode.normalized()
        == crate::settings::FsSidePanelMode::ClickToShow;
    let pos =
        left_panel_header_layout(header_rect, click_to_show, presentation, [52.0, 65.0, 78.0])
            .lock
            .center();
    draw_frame(ctx, app, presentation, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        draw_frame(
            ctx,
            app,
            presentation,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}

#[test]
fn left_panel_lock_1148_button_keeps_raw_open_and_unlock_seeds_hover_after_navigation() {
    for mode in [
        crate::settings::FsSidePanelMode::Hover,
        crate::settings::FsSidePanelMode::ClickToShow,
    ] {
        let mut app = crate::app::setup_app_for_test();
        let image = app.tmp.path().join("still.png");
        app.items = vec![crate::grid_item::GridItem::Image(image)];
        app.visible_indices = vec![0];
        app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
        app.image_metas = vec![Some((100, 200))];
        app.fullscreen_idx = Some(0);
        app.settings.fullscreen_side_panel_mode = mode;
        app.adjustment_mode = MetadataPanelOpenState::ByTouchHandle;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        draw_frame(&ctx, &mut app, LeftPanelPresentation::Transient, vec![]);
        click_lock(&ctx, &mut app, LeftPanelPresentation::Transient);
        assert!(app.fs_info_panel.left_locked);
        assert_eq!(app.adjustment_mode, MetadataPanelOpenState::ByTouchHandle);
        // File navigation closes the transient state without clearing the raw lock.
        app.adjustment_mode = MetadataPanelOpenState::Closed;
        draw_frame(&ctx, &mut app, LeftPanelPresentation::Locked, vec![]);
        click_lock(&ctx, &mut app, LeftPanelPresentation::Locked);
        assert!(!app.fs_info_panel.left_locked);
        assert_eq!(app.adjustment_mode, MetadataPanelOpenState::ByPointer);
    }
}

#[test]
fn left_panel_lock_1148_held_slider_cannot_edit_next_page_or_shared_standard() {
    for shared_standard in [false, true] {
        for reuse_index in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let a = app.tmp.path().join("held-a.png");
            let b = app.tmp.path().join("held-b.png");
            app.items = vec![
                crate::grid_item::GridItem::Image(a),
                crate::grid_item::GridItem::Image(b.clone()),
            ];
            app.visible_indices = vec![0, 1];
            app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 2];
            app.image_metas = vec![Some((100, 200)); 2];
            app.fullscreen_idx = Some(0);
            app.fs_info_panel.left_locked = true;
            app.settings.fullscreen_left_panel_tab =
                crate::settings::FullscreenLeftPanelTab::Adjustment;
            app.settings.adjustment_settings_tab =
                crate::settings::AdjustmentSettingsTab::ColorTone;
            if !shared_standard {
                app.set_page_params(
                    0,
                    AdjustParams {
                        brightness: 10.0,
                        ..Default::default()
                    },
                );
                app.set_page_params(
                    1,
                    AdjustParams {
                        brightness: 20.0,
                        ..Default::default()
                    },
                );
            }
            let old_owner = app.still_panel_control_owner(0);
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1000.0, 1700.0))
                .build_ui_state(
                    |root_ui, app| {
                        crate::test_ui::full_viewport_ui(root_ui, |ui| {
                            let _ = app.draw_adjustment_panel_with_presentation(
                                ui,
                                egui::Rect::from_min_size(
                                    egui::Pos2::ZERO,
                                    egui::vec2(360.0, 1600.0),
                                ),
                                Some((100, 200)),
                                Default::default(),
                                LeftPanelPresentation::Locked,
                            );
                        });
                    },
                    app,
                );
            h.run_steps(3);
            let slider = h
                .get_by_role_and_label(egui::accesskit::Role::Slider, "明るさ")
                .rect();
            let start = slider.center();
            let end = egui::pos2(slider.left() + 1.0, slider.center().y);
            h.hover_at(start);
            h.run_steps(2);
            h.drag_at(start);
            h.hover_at(end);
            h.run_steps(3);
            assert!(h.state().adjustment_dragging);
            // The same target-change boundary as keyboard navigation / re-anchoring.
            h.state_mut().reset_fs_side_panel_runtime_for_file_change();
            assert!(!h.state().adjustment_dragging);
            let a_final = h.state().effective_params(0).clone();
            let b_idx = if reuse_index {
                h.state_mut().items[0] = crate::grid_item::GridItem::Image(b);
                0
            } else {
                h.state_mut().fullscreen_idx = Some(1);
                1
            };
            assert_ne!(h.state().still_panel_control_owner(b_idx), old_owner);
            let b_before = h.state().effective_params(b_idx).clone();
            let standard_before = h.state().settings.global_preset.clone();
            // The pointer is still held while B's panel renders and moves.
            let end = egui::pos2(slider.right() - 1.0, slider.center().y);
            h.hover_at(end);
            h.run_steps(4);
            assert_eq!(h.state().effective_params(b_idx), &b_before);
            assert_eq!(h.state().settings.global_preset, standard_before);
            assert!(!h.state().adjustment_dragging);
            h.drop_at(end);
            h.run_steps(3);
            assert_eq!(h.state().effective_params(b_idx), &b_before);
            assert_eq!(h.state().settings.global_preset, standard_before);
            if !reuse_index {
                assert_eq!(h.state().effective_params(0), &a_final);
            }
        }
    }
}

#[test]
fn left_panel_lock_1148_control_owner_uses_context_and_page_key_only() {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::Image(
        app.tmp.path().join("same.png"),
    )];
    let owner = app.still_panel_control_owner(0);
    assert_eq!(owner, app.still_panel_control_owner(0));
    app.items_generation = app.items_generation.wrapping_add(1);
    assert_eq!(owner, app.still_panel_control_owner(0));
    let item = app.items[0].clone();
    app.items.push(item);
    assert_eq!(owner, app.still_panel_control_owner(1));
    app.items[1] = crate::grid_item::GridItem::Image(app.tmp.path().join("other.png"));
    assert_ne!(owner, app.still_panel_control_owner(1));
}

#[test]
fn left_panel_lock_1148_held_book_trim_slider_keeps_its_book_owner() {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![
        crate::grid_item::GridItem::Image(app.tmp.path().join("trim-a.png")),
        crate::grid_item::GridItem::Image(app.tmp.path().join("trim-b.png")),
    ];
    app.current_folder = Some(app.tmp.path().to_path_buf());
    app.visible_indices = vec![0, 1];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 2];
    app.image_metas = vec![Some((100, 200)); 2];
    app.fullscreen_idx = Some(0);
    app.fs_info_panel.left_locked = true;
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::ViewTrim;
    app.view_trim_book_preference = crate::view_trim::ViewTrimBookPreference::Manual;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1700.0))
        .build_ui_state(
            |root_ui, app| {
                crate::test_ui::full_viewport_ui(root_ui, |ui| {
                    let _ = app.draw_adjustment_panel_with_presentation(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1600.0)),
                        Some((100, 200)),
                        Default::default(),
                        LeftPanelPresentation::Locked,
                    );
                });
            },
            app,
        );
    h.run_steps(3);
    let slider = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "上")
        .rect();
    let before = h.state().view_trim_book_settings.single;
    h.hover_at(slider.center());
    h.run_steps(2);
    h.drag_at(slider.center());
    h.hover_at(egui::pos2(slider.right() - 1.0, slider.center().y));
    h.run_steps(3);
    h.state_mut().reset_fs_side_panel_runtime_for_file_change();
    let margins = h.state().view_trim_book_settings.single;
    assert_ne!(
        before, margins,
        "the initial trim input must change its value"
    );
    h.state_mut().fullscreen_idx = Some(1);
    let end = egui::pos2(slider.left() + 1.0, slider.center().y);
    h.hover_at(end);
    h.run_steps(4);
    assert_ne!(h.state().view_trim_book_settings.single, margins);
    h.drop_at(end);
    h.run_steps(3);
    assert_ne!(h.state().view_trim_book_settings.single, margins);
}

#[test]
fn left_panel_lock_1148_touch_unlock_closes_and_consumes_the_outside_tap() {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::Image(
        app.tmp.path().join("touch.png"),
    )];
    app.visible_indices = vec![0];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    app.fullscreen_idx = Some(0);
    app.fs_info_panel.left_locked = true;
    app.adjustment_mode = MetadataPanelOpenState::ByTouchHandle;
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    draw_frame(&ctx, &mut app, LeftPanelPresentation::Locked, vec![]);
    click_lock(&ctx, &mut app, LeftPanelPresentation::Locked);
    assert!(!app.fs_info_panel.left_locked);
    assert_eq!(app.adjustment_mode, MetadataPanelOpenState::ByTouchHandle);
    assert!(
        app.close_touch_owned_side_panels_with_left_transient(true),
        "the tap is consumed"
    );
    assert_eq!(app.adjustment_mode, MetadataPanelOpenState::Closed);
    assert_eq!(app.fullscreen_idx, Some(0), "closing must not navigate");
}

#[test]
fn left_panel_lock_1148_tab_click_withdraws_the_bookmark_consumer() {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![crate::grid_item::GridItem::ZipImage {
        zip_path: app.tmp.path().join("tab-book.zip"),
        entry_name: "page.png".into(),
    }];
    app.visible_indices = vec![0];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending];
    app.fullscreen_idx = Some(0);
    app.fs_info_panel.left_locked = true;
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Bookmarks;
    app.ensure_bookmark_panel_thumbnails(&[0]);
    assert!(app.keep_set.contains(&0));
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    draw_frame(&ctx, &mut app, LeftPanelPresentation::Locked, vec![]);
    let pos = left_panel_header_layout(
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(292.0, HEADER_H)),
        false,
        LeftPanelPresentation::Locked,
        [52.0, 65.0, 78.0],
    )
    .tabs[0]
        .center();
    draw_frame(
        &ctx,
        &mut app,
        LeftPanelPresentation::Locked,
        vec![egui::Event::PointerMoved(pos)],
    );
    for pressed in [true, false] {
        draw_frame(
            &ctx,
            &mut app,
            LeftPanelPresentation::Locked,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(
        app.settings.fullscreen_left_panel_tab,
        crate::settings::FullscreenLeftPanelTab::Adjustment
    );
    #[cfg(windows)]
    assert!(!crate::app::left_panel_lock_tests::render_boundary(
        &mut app, &ctx
    ));
}

#[test]
fn left_panel_lock_1148_common_smoothing_drag_survives_page_and_generation_change() {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![
        crate::grid_item::GridItem::Image(app.tmp.path().join("common-a.png")),
        crate::grid_item::GridItem::Image(app.tmp.path().join("common-b.png")),
    ];
    app.visible_indices = vec![0, 1];
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; 2];
    app.image_metas = vec![Some((100, 200)); 2];
    app.fullscreen_idx = Some(0);
    app.settings.adjustment_settings_tab = crate::settings::AdjustmentSettingsTab::PostFilter;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 1700.0))
        .build_ui_state(
            |root_ui, app| {
                crate::test_ui::full_viewport_ui(root_ui, |ui| {
                    app.draw_adjustment_panel_with_presentation(
                        ui,
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360.0, 1600.0)),
                        Some((100, 200)),
                        Default::default(),
                        LeftPanelPresentation::Locked,
                    );
                });
            },
            app,
        );
    h.run_steps(3);
    let slider = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "縮小時のなめらかさ")
        .rect();
    h.hover_at(slider.center());
    h.run_steps(2);
    h.drag_at(slider.center());
    h.hover_at(egui::pos2(
        slider.left() + slider.width() * 0.3,
        slider.center().y,
    ));
    h.run_steps(3);
    let before = h.state().settings.downscale_smoothing_percent;
    h.state_mut().reset_fs_side_panel_runtime_for_file_change();
    h.state_mut().fullscreen_idx = Some(1);
    h.state_mut().items_generation += 1;
    let end = egui::pos2(slider.left() + slider.width() * 0.7, slider.center().y);
    h.hover_at(end);
    h.run_steps(3);
    assert_ne!(h.state().settings.downscale_smoothing_percent, before);
    h.drop_at(end);
    h.run_steps(3);
    assert!(!h.state().adjustment_dragging);
}
