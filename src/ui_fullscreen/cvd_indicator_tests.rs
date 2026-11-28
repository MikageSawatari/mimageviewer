// Capture during the final pass: cumulative_pass_nr advances after end-pass plugins.
#[derive(Default)]
struct CvdIndicatorFrameProbe {
    layout: Option<crate::cvd_sim::IndicatorLayout>,
    indicator: Option<egui::Rect>,
}

struct CvdIndicatorProbePlugin(std::sync::Arc<std::sync::Mutex<CvdIndicatorFrameProbe>>);

impl egui::plugin::Plugin for CvdIndicatorProbePlugin {
    fn debug_name(&self) -> &'static str {
        "cvd_fullscreen_layout_probe"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let mut probe = self.0.lock().unwrap();
        probe.layout = Some(crate::cvd_sim::current_indicator_layout(ui.ctx()));
        probe.indicator = crate::cvd_sim::painted_indicator_rect(ui.ctx());
    }
}

#[test]
fn cvd_indicator_fullscreen_plugin_avoids_pill_seek_pin_and_visible_info_panel() {
    use crate::settings::BottomBarLock;

    for width in [1093.0, 640.0] {
        for scale in [1.0, 1.5] {
            for presentation in [ViewerPresentation::Fullscreen, ViewerPresentation::DetachedWindow] {
                // The existing pill is hidden with a visible right panel or fixed seek bar.
                // Keep those visibility rules and cover both real compositions separately.
                for right_panel in [false, true] {
                    let mut app = still_seek_edge_test_app();
                    app.viewer_presentation = presentation;
                    app.settings.set_still_bottom_lock(if right_panel {
                        BottomBarLock::BarAndStrip
                    } else {
                        BottomBarLock::None
                    });
                    app.fs_info_panel.locked = right_panel;
                    app.cvd_sim.enabled = true;
                    app.settings.cvd_sim_kind = crate::cvd_sim::CvdSimKind::Deutan;
                    app.settings.cvd_sim_severity_percent = 50;
                    let pixels = std::sync::Arc::new(egui::ColorImage::filled(
                        [8, 6], egui::Color32::GRAY,
                    ));
                    app.pinned_compare_slot = Some(crate::app::PinnedCompareSlot {
                        original_source: crate::app::PinnedOriginalSource::SameAsProcessed,
                        pixels: std::sync::Arc::clone(&pixels),
                        indicator_pixels: pixels,
                        indicator_texture: None,
                        display_name: "pinned.png".into(),
                        source_idx: 3,
                        external_item_key: None,
                        source_size: [8, 6],
                    });

                    let ctx = egui::Context::default();
                    ctx.set_pixels_per_point(scale);
                    crate::ui_fonts::configure_fonts(&ctx);
                    app.sync_cvd_sim_display(&ctx);
                    let probe = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
                    ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&probe)));
                    let mut full = egui::Rect::NOTHING;
                    let mut expected_seek = egui::Rect::NOTHING;
                    let mut expected_panel = None;
                    let mut has_pill = false;
                    let mut label_rows = Vec::new();
                    for _ in 0..3 {
                        let output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(
                                    egui::Pos2::ZERO, egui::vec2(width / scale, 614.0 / scale),
                                )),
                                ..Default::default()
                            },
                            |root_ui| {
                                egui::CentralPanel::default().frame(egui::Frame::NONE).show(root_ui, |ui| {
                                    full = ui.max_rect();
                                    // Simulate an earlier grid publication in the same viewport.
                                    crate::cvd_sim::publish_indicator_layout(&ctx, crate::cvd_sim::IndicatorLayout {
                                        free: egui::Rect::from_min_size(full.min, egui::vec2(100.0, 100.0)),
                                        obstacles: Vec::new(),
                                    });
                                    crate::cvd_sim::publish_indicator_layout(&ctx, crate::cvd_sim::IndicatorLayout {
                                        free: full,
                                        obstacles: Vec::new(),
                                    });
                                    let geometry = app.still_seek_geometry_for_idx(full, 3, false);
                                    expected_seek = geometry.panel_rect(full);
                                    let media = app.fullscreen_media_rect(full, 3, false);
                                    app.draw_compare_pin_indicator(ui, media, &ctx);
                                    let visible_panel = if right_panel {
                                        expected_panel = Some(metadata_panel_rect_with_seek_height(full, geometry.total_height));
                                        app.draw_metadata_panel_navigation_shell(ui, &ctx, full, true, geometry.total_height)
                                    } else { false };
                                    // Touch-latched chrome shows the unlocked seek without changing its policy.
                                    let _ = app.draw_fullscreen_seek_overlay_with_geometry(
                                        ui, &ctx, full, 3, geometry, visible_panel, true,
                                        FsFrontPointerFrameInput::default(),
                                    );
                                    let before = crate::cvd_sim::current_indicator_layout(&ctx).obstacles.len();
                                    app.draw_fullscreen_page_number_overlay_with_geometry(ui, full, 3, visible_panel, geometry);
                                    has_pill = crate::cvd_sim::current_indicator_layout(&ctx).obstacles.len() > before;
                                });
                            },
                        );
                        label_rows.clear();
                        if let Some(indicator) = probe.lock().unwrap().indicator {
                            for shape in &output.shapes {
                                if let egui::Shape::Text(text) = &shape.shape {
                                    let text_rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                                    if indicator.contains_rect(text_rect) {
                                        label_rows.push(text.galley.rows.len());
                                    }
                                }
                            }
                        }
                        output.drop_without_applying_deltas();
                    }
                    let probe = probe.lock().unwrap();
                    let layout = probe.layout.as_ref().unwrap();
                    assert!(layout.obstacles.contains(&expected_seek), "the entire seek panel is registered");
                    assert_eq!(has_pill, !right_panel);
                    assert!(layout.obstacles.len() >= if right_panel { 2 } else { 3 });
                    if let Some(panel) = expected_panel {
                        assert_eq!(layout.free.right(), panel.left());
                    } else {
                        assert_eq!(layout.free, full, "fullscreen replaces the earlier grid layout");
                    }
                    let text = crate::cvd_sim::label(crate::cvd_sim::CvdSimKind::Deutan, 50);
                    let short = crate::cvd_sim::short_label(&text);
                    let expected = [&text, &short].into_iter().find_map(|label| {
                        crate::cvd_sim::indicator_rect(layout.free, &layout.obstacles,
                            crate::cvd_sim::indicator_label_size(&ctx, label))
                    });
                    assert_eq!(probe.indicator.is_some(), expected.is_some(),
                        "draw only when the measured long or compact label fits: {layout:?}");
                    let Some(indicator) = probe.indicator else { continue; };
                    assert!(full.contains_rect(indicator));
                    assert!(layout.free.contains_rect(indicator));
                    assert!(indicator.height() < 30.0, "single line: {indicator:?}");
                    assert_eq!(label_rows, vec![1], "the actual CVD galley has one row");
                    for obstacle in &layout.obstacles {
                        assert!(!indicator.intersects(*obstacle), "{indicator:?} overlaps {obstacle:?}");
                    }
                    if let Some(panel) = expected_panel {
                        assert!(!indicator.intersects(panel));
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn cvd_indicator_music_plugin_avoids_bottom_hud_and_visible_info_panel() {
    for width in [1093.0, 640.0] {
        for scale in [1.0, 1.5] {
            for right_panel in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                // No item/source: no analysis, decoder, or file I/O is started.
                app.fullscreen_idx = Some(0);
                app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
                app.fs_info_panel.locked = right_panel;
                app.cvd_sim.enabled = true;
                let ctx = egui::Context::default();
                ctx.set_pixels_per_point(scale);
                crate::ui_fonts::configure_fonts(&ctx);
                app.sync_cvd_sim_display(&ctx);
                let probe = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
                ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&probe)));
                let mut hud = egui::Rect::NOTHING;
                let mut full = egui::Rect::NOTHING;
                for _ in 0..3 {
                    ctx.run_ui(egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO,
                            egui::vec2(width / scale, 614.0 / scale))),
                        ..Default::default()
                    }, |root_ui| {
                        egui::CentralPanel::default().frame(egui::Frame::NONE).show(root_ui, |ui| {
                            full = ui.max_rect();
                            hud = music_hud_rects(full)[1];
                            let reserved = if right_panel {
                                crate::ui_music_panels::MUSIC_RIGHT_PANEL_WIDTH.min(full.width() * 0.5)
                            } else { 0.0 };
                            let content = egui::Rect::from_min_max(full.min, full.max - egui::vec2(reserved, 0.0));
                            app.draw_fs_music_view(ui, &ctx, full, content, reserved, 0, false,
                                MusicOverflowFrameInput::default());
                        });
                    }).drop_without_applying_deltas();
                }
                let probe = probe.lock().unwrap();
                let layout = probe.layout.as_ref().unwrap();
                assert!(layout.obstacles.contains(&hud));
                if right_panel {
                    assert!(layout.free.right() < full.right());
                } else {
                    assert_eq!(layout.free, full);
                }
                if let Some(indicator) = probe.indicator {
                    assert!(layout.free.contains_rect(indicator));
                    assert!(!indicator.intersects(hud));
                    assert!(indicator.height() < 30.0);
                } else {
                    let text = crate::cvd_sim::label(app.settings.cvd_sim_kind, app.settings.cvd_sim_severity_percent);
                    let compact = crate::cvd_sim::short_label(&text);
                    assert!(crate::cvd_sim::indicator_rect(layout.free, &layout.obstacles,
                        crate::cvd_sim::indicator_label_size(&ctx, &compact)).is_none());
                }
            }
        }
    }
}

#[test]
fn cvd_indicator_loading_label_registers_the_actual_painted_rectangle() {
    let ctx = egui::Context::default();
    ctx.run_ui(Default::default(), |ui| {
        let full = ui.max_rect();
        crate::cvd_sim::publish_indicator_layout(&ctx, crate::cvd_sim::IndicatorLayout {
            free: full,
            obstacles: Vec::new(),
        });
        let rect = crate::ui_raw::paint_processing_status_overlay(ui.painter(), full, "RAW 50%");
        assert_eq!(crate::cvd_sim::current_indicator_layout(&ctx).obstacles, vec![rect]);
    }).drop_without_applying_deltas();
}
