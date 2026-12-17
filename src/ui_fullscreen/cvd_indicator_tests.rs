// Capture during the final pass: cumulative_pass_nr advances after end-pass plugins.
#[derive(Default)]
struct CvdIndicatorFrameProbe {
    layout: Option<crate::cvd_sim::IndicatorLayout>,
    indicator: Option<egui::Rect>,
    mode_panels: Vec<(&'static str, egui::Rect)>,
    painted_label_rows: Vec<usize>,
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
        let indicator_layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("miv_cvd_sim_indicator"));
        probe.painted_label_rows = ui.ctx().graphics(|graphics| {
            graphics.get(indicator_layer).map(|list| list.all_entries().filter_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape { Some(text.galley.rows.len()) } else { None }
            }).collect()).unwrap_or_default()
        });
        probe.mode_panels = [
            "view_trim_panel", "export_crop_panel", "sns_split_panel",
            "local_adjust_panel", "local_adjust_tool_panel", "erase_tool_panel",
            "conceal_panel", "text_panel", "text_detail_panel",
        ].into_iter().filter_map(|name| {
            ui.ctx().memory(|memory| memory.area_rect(egui::Id::unique(name)))
                .map(|rect| (name, rect))
        }).collect();
    }
}

#[cfg(windows)]
#[test]
fn cvd_indicator_real_viewer_mode_panels_publish_their_actual_bounds() {
    let _input = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    for width in [640.0, 1093.0] {
        for scale in [1.0, 1.5] {
            for mode in ["normal", "analysis", "trim", "crop", "sns", "local", "erase", "conceal", "text", "overflow"] {
                let ctx = egui::Context::default();
                crate::ui_fonts::configure_fonts(&ctx);
                install_fs_navigator_input_tracking(&ctx);
                let mut app = super::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
                app.thumbnails = (0..app.items.len()).map(|_| ThumbnailState::Pending).collect();
                app.image_metas = vec![Some((80, 120)); app.items.len()];
                app.native_video_in_window_active = true;
                app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
                app.fs_info_panel.locked = false;
                app.settings.fullscreen_top_bar_locked = false;
                app.settings.still_seek_strip_visible = false;
                app.settings.set_still_bottom_lock(crate::settings::BottomBarLock::None);
                app.cvd_sim.enabled = true;
                app.settings.cvd_sim_kind = crate::cvd_sim::CvdSimKind::Deutan;
                app.settings.cvd_sim_severity_percent = 50;
                app.comic_font_registry_loaded = true;
                app.comic_presets_loaded = true;
                app.comic_fonts.seed_for_test(None, Default::default());
                let (left, right): (&[&str], &[&str]) = match mode {
                    "normal" => (&[], &[]),
                    "analysis" => { app.analysis_mode = true; (&[], &[]) }
                    "trim" => { app.view_trim_mode = true; (&["view_trim_panel"], &[]) }
                    "crop" => { app.export_crop_mode = true; (&["export_crop_panel"], &[]) }
                    "sns" => {
                        app.sns_split = Some(crate::sns_split::SnsSplitLayout::centered_max(
                            crate::sns_split::SnsTarget::X, 2, [80, 120],
                        ));
                        (&["sns_split_panel"], &[])
                    }
                    "local" => { app.local_adjust_mode = true; (&["local_adjust_panel"], &["local_adjust_tool_panel"]) }
                    "erase" => { app.erase_mode = true; (&["erase_tool_panel"], &[]) }
                    "conceal" => { app.conceal_mode = true; (&["conceal_panel"], &[]) }
                    "text" => { app.text_mode = true; (&["text_panel"], &["text_detail_panel"]) }
                    "overflow" => { app.fs_overflow_panel_state = FsOverflowPanelState::Root; (&[], &[]) }
                    _ => unreachable!(),
                };
                app.sync_cvd_sim_display(&ctx);
                let sample = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
                ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&sample)));
                let mut viewport = egui::Rect::NOTHING;
                let mut analysis_painted = false;
                for frame in 0..5 {
                    let output = ctx.run_ui(egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO,
                            egui::vec2(width / scale, 614.0 / scale))),
                        time: Some(frame as f64 / 60.0),
                        viewports: [(egui::ViewportId::ROOT, egui::ViewportInfo {
                            native_pixels_per_point: Some(scale), ..Default::default()
                        })].into_iter().collect(),
                        ..Default::default()
                    }, |root_ui| {
                        crate::test_ui::assert_logical_viewport(root_ui.ctx(), egui::vec2(width / scale, 614.0 / scale), scale);
                        // Exercise the production screen entry and its real mode dispatch.
                        // No layout is published and no panel is drawn by this test.
                        app.render_fullscreen_viewport(root_ui);
                        viewport = ctx.content_rect();
                    });
                    analysis_painted = output.shapes.iter().any(|shape| matches!(
                        &shape.shape, egui::Shape::Text(text)
                            if text.galley.text() == "\u{753b}\u{50cf}\u{5206}\u{6790}"
                    ));
                    output.drop_without_applying_deltas();
                }
                let sample = sample.lock().unwrap();
                let layout = sample.layout.as_ref().expect("screen entry published its layout");
                if mode == "normal" {
                    assert!(sample.indicator.is_some(), "a normal fullscreen surface keeps its label");
                }
                if width == 1093.0 && scale == 1.0 {
                    assert!(sample.indicator.is_some(), "{mode}: the ordinary wide mode has room for a label");
                }
                if mode == "analysis" {
                    assert!(analysis_painted, "analysis screen must actually be drawn");
                    assert_eq!(layout.free.right(), analysis_image_rect(viewport).right());
                }
                if mode == "overflow" {
                    let rect = fs_overflow_panel_rect(viewport, FsOverflowPanelState::Root).unwrap();
                    assert!(layout.obstacles.contains(&rect), "the actual overflow surface registers its painted bounds");
                }
                for (names, is_left) in [(left, true), (right, false)] {
                    for name in names {
                        let rect = sample.mode_panels.iter().find(|(id, _)| id == name)
                            .unwrap_or_else(|| panic!("actual {mode} panel {name} was not drawn")).1;
                        if is_left {
                            assert!(layout.free.left() >= rect.right(), "{mode}: {layout:?} {rect:?}");
                        } else {
                            assert!(layout.free.right() <= rect.left(), "{mode}: {layout:?} {rect:?}");
                        }
                        if let Some(indicator) = sample.indicator {
                            assert!(!indicator.intersects(rect), "{mode}: {indicator:?} {rect:?}");
                        }
                    }
                }
                let label = crate::cvd_sim::label(app.settings.cvd_sim_kind, 50);
                let compact = crate::cvd_sim::short_label(&label);
                let fits = [&label, &compact].into_iter().any(|text| {
                    crate::cvd_sim::indicator_rect(layout.free, &layout.obstacles,
                        crate::cvd_sim::indicator_label_size(&ctx, text)).is_some()
                });
                assert_eq!(sample.indicator.is_some(), fits, "mode={mode}, width={width}, scale={scale}");
                if let Some(indicator) = sample.indicator {
                    assert_eq!(sample.painted_label_rows, vec![1], "mode={mode}: the label is painted");
                    assert!(layout.free.contains_rect(indicator));
                    assert!(indicator.height() < 30.0, "single line: {indicator:?}");
                    for obstacle in &layout.obstacles {
                        assert!(!indicator.intersects(*obstacle), "mode={mode}: {indicator:?} {obstacle:?}");
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn cvd_indicator_real_viewer_fallback_window_is_a_surface_across_modes() {
    let _input = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    for mode in ["normal", "analysis", "trim", "crop", "sns", "local", "erase", "conceal", "text", "overflow"] {
        let ctx = egui::Context::default();
        // Exercise egui's actual Window::from_viewport fallback rather than
        // drawing the canvas directly on the Background root UI.
        ctx.set_embed_viewports(true);
        crate::ui_fonts::configure_fonts(&ctx);
        install_fs_navigator_input_tracking(&ctx);
        let mut app = super::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        app.thumbnails = (0..app.items.len()).map(|_| ThumbnailState::Pending).collect();
        app.image_metas = vec![Some((80, 120)); app.items.len()];
        app.native_video_in_window_active = false;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
        app.fs_info_panel.locked = false;
        app.settings.fullscreen_top_bar_locked = false;
        app.settings.still_seek_strip_visible = false;
        app.settings.set_still_bottom_lock(crate::settings::BottomBarLock::None);
        app.comic_font_registry_loaded = true;
        app.comic_presets_loaded = true;
        app.comic_fonts.seed_for_test(None, Default::default());
        match mode {
            "normal" => {}
            "analysis" => app.analysis_mode = true,
            "trim" => app.view_trim_mode = true,
            "crop" => app.export_crop_mode = true,
            "sns" => app.sns_split = Some(crate::sns_split::SnsSplitLayout::centered_max(
                crate::sns_split::SnsTarget::X, 2, [80, 120],
            )),
            "local" => app.local_adjust_mode = true,
            "erase" => app.erase_mode = true,
            "conceal" => app.conceal_mode = true,
            "text" => app.text_mode = true,
            "overflow" => app.fs_overflow_panel_state = FsOverflowPanelState::Root,
            _ => unreachable!(),
        }
        app.cvd_sim.enabled = true;
        app.sync_cvd_sim_display(&ctx);
        let probe = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
        ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&probe)));
        for _ in 0..5 {
            ctx.run_ui(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0))),
                ..Default::default()
            }, |ui| app.render_fullscreen_viewport(ui)).drop_without_applying_deltas();
        }
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(app.fullscreen_viewport_id()));
        let surface = ctx.memory(|memory| memory.area_rect(layer.id)).expect("the actual viewport fallback Window was drawn");
        assert!(ctx.memory(|memory| memory.areas().visible_layer_ids().contains(&layer)));
        let probe = probe.lock().unwrap();
        let layout = probe.layout.as_ref().unwrap();
        assert!(!layout.obstacles.contains(&surface), "{mode}: the fixed canvas must not become a floating obstacle: {layout:?}");
        let indicator = probe.indicator.unwrap_or_else(|| panic!("{mode}: the fallback canvas has room: {layout:?}"));
        assert_eq!(probe.painted_label_rows, vec![1], "{mode}");
        assert!(layout.free.contains_rect(indicator));
        for obstacle in &layout.obstacles {
            assert!(!indicator.intersects(*obstacle), "{mode}: {indicator:?} {obstacle:?}");
        }
    }
}

#[cfg(windows)]
#[test]
fn cvd_indicator_real_left_panels_keep_the_compact_width_boundary_at_the_bottom() {
    let _input = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    for mode in ["trim", "erase", "conceal"] {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        install_fs_navigator_input_tracking(&ctx);
        let mut app = super::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        app.thumbnails = (0..app.items.len()).map(|_| ThumbnailState::Pending).collect();
        app.image_metas = vec![Some((80, 120)); app.items.len()];
        app.native_video_in_window_active = true;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
        app.fs_info_panel.locked = false;
        app.settings.fullscreen_page_number_overlay = false;
        app.settings.fullscreen_top_bar_locked = false;
        app.settings.still_seek_strip_visible = false;
        app.settings.set_still_bottom_lock(crate::settings::BottomBarLock::None);
        app.cvd_sim.enabled = true;
        app.settings.cvd_sim_kind = crate::cvd_sim::CvdSimKind::Deutan;
        app.settings.cvd_sim_severity_percent = 50;
        match mode {
            "trim" => app.view_trim_mode = true,
            "erase" => app.erase_mode = true,
            "conceal" => app.conceal_mode = true,
            _ => unreachable!(),
        }
        app.sync_cvd_sim_display(&ctx);
        let sample = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
        ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&sample)));
        let draw = |app: &mut App, width| {
            ctx.run_ui(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 614.0))),
                ..Default::default()
            }, |root_ui| app.render_fullscreen_viewport(root_ui)).drop_without_applying_deltas();
        };
        for _ in 0..5 { draw(&mut app, 640.0); }
        let panel_right = sample.lock().unwrap().layout.as_ref().unwrap().free.left();
        let label = crate::cvd_sim::label(app.settings.cvd_sim_kind, 50);
        let compact_size = crate::cvd_sim::indicator_label_size(&ctx, &crate::cvd_sim::short_label(&label));
        // With only half a point to spare, an extra six-point expansion of the already
        // excluded left surface would incorrectly lift the label above that panel.
        let width = panel_right + compact_size.x + 10.5;
        for _ in 0..5 { draw(&mut app, width); }
        let sample = sample.lock().unwrap();
        let free = sample.layout.as_ref().unwrap().free;
        let indicator = sample.indicator.expect("the compact label fits beside the fixed left surface");
        assert!((free.width() - compact_size.x - 10.5).abs() < 1.0, "{mode}: {free:?}");
        assert!(indicator.left() >= free.left() && indicator.left() < free.left() + 6.0);
        assert!((indicator.bottom() - (free.bottom() - 10.0)).abs() < 1.0,
            "the excluded {mode} surface must not push the label upwards: {indicator:?} {free:?}");
        assert_eq!(sample.painted_label_rows, vec![1]);
    }
}

#[test]
fn cvd_indicator_depth_panel_owner_registers_its_painted_bounds_before_plugin() {
    for width in [640.0, 1093.0] {
        for collapsed in [false, true] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            // This tests the real panel renderer without inventing a GPU-enabled viewer.
            // The full depth viewer admission requires a wgpu render state.
            let mut app = crate::app::setup_app_for_test();
            app.cvd_sim.enabled = true;
            app.sync_cvd_sim_display(&ctx);
            let sample = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
            ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&sample)));
            let mut settings = crate::depth_parallax::DepthParallaxSettings::default();
            settings.panel_collapsed = collapsed;
            let mut panel = egui::Rect::NOTHING;
            for _ in 0..3 {
                ctx.run_ui(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 614.0))),
                    ..Default::default()
                }, |_root_ui| {
                    panel = crate::ui_depth_parallax::draw_depth_parallax_panel_with_export(
                        &ctx, &mut settings, &"depth status ".repeat(20), false, None, None,
                    ).rect;
                }).drop_without_applying_deltas();
            }
            let sample = sample.lock().unwrap();
            let layout = sample.layout.as_ref().unwrap();
            assert_eq!(layout.free.right(), panel.left());
            let indicator = sample.indicator.expect("the compact label fits beside the panel");
            assert!(layout.free.contains_rect(indicator));
            assert!(!indicator.intersects(panel));
        }
    }
}

#[cfg(windows)]
#[test]
fn cvd_indicator_panorama_owners_register_status_button_and_confirmation_banner() {
    for height in [250.0, 614.0] {
        for confirmation in [false, true] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let mut app = super::page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
            let source_key = app.metadata_cache_key(0).unwrap();
            app.pano_quality_state.insert(source_key.clone(), if confirmation {
                crate::panorama::PanoramaQualityState::NeedsUserConfirmation {
                    source_pixels: 240_000_000,
                    est_ram_gb: 2.0,
                }
            } else {
                // This state paints the real quality-switch button beside the status.
                crate::panorama::PanoramaQualityState::BaseOnly
            });
            let resolution = crate::panorama::PanoSourceResolution {
                source_key,
                cache_key: 0,
                pixels: std::sync::Arc::new(egui::ColorImage::filled([4, 2], egui::Color32::GRAY)),
                source_kind: 0,
                settle_policy: crate::panorama::PanoramaSettlePolicy::EnabledFromRaw,
            };
            app.cvd_sim.enabled = true;
            app.sync_cvd_sim_display(&ctx);
            let sample = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
            ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&sample)));
            for _ in 0..3 {
                ctx.run_ui(egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, height))),
                    ..Default::default()
                }, |ui| {
                    let full = ui.max_rect();
                    // Real paint owners only: no panorama GPU callback or test layout publisher.
                    app.draw_pano_status_indicator(ui, &ctx, full, 0, &resolution, false, 0.0);
                    app.draw_pano_confirmation_banner(ui, &ctx, full, 0);
                }).drop_without_applying_deltas();
            }
            let sample = sample.lock().unwrap();
            let layout = sample.layout.as_ref().unwrap();
            assert_eq!(layout.obstacles.len(), if confirmation { 2 } else { 1 });
            let status = layout.obstacles[0];
            assert!(status.bottom() > height - 12.0 && status.bottom() < height);
            if confirmation {
                let banner = layout.obstacles[1];
                assert_eq!(banner.top(), 50.0);
                assert_eq!(banner.bottom(), 182.0);
            }
            let indicator = sample.indicator.expect("the label fits above the actual panorama chrome");
            for obstacle in &layout.obstacles {
                assert!(!indicator.intersects(*obstacle), "{indicator:?} {obstacle:?}");
            }
        }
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
                                viewports: [(egui::ViewportId::ROOT, egui::ViewportInfo {
                                    native_pixels_per_point: Some(scale), ..Default::default()
                                })].into_iter().collect(),
                                ..Default::default()
                            },
                            |root_ui| {
                                crate::test_ui::assert_logical_viewport(root_ui.ctx(), egui::vec2(width / scale, 614.0 / scale), scale);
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
                    if width == 1093.0 && scale == 1.0 {
                        assert!(probe.indicator.is_some(), "the ordinary fullscreen/detached composition has room");
                    }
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
                        viewports: [(egui::ViewportId::ROOT, egui::ViewportInfo {
                            native_pixels_per_point: Some(scale), ..Default::default()
                        })].into_iter().collect(),
                        ..Default::default()
                    }, |root_ui| {
                        crate::test_ui::assert_logical_viewport(root_ui.ctx(), egui::vec2(width / scale, 614.0 / scale), scale);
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
                if width == 1093.0 && scale == 1.0 {
                    assert!(probe.indicator.is_some(), "the ordinary music surface has room for a label");
                }
                assert!(layout.obstacles.contains(&hud));
                if right_panel {
                    assert!(layout.free.right() < full.right());
                } else {
                    assert_eq!(layout.free, full);
                }
                if let Some(indicator) = probe.indicator {
                    assert_eq!(probe.painted_label_rows, vec![1], "the music surface paints its label");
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

#[cfg(windows)]
struct CvdMusicPopupFrame {
    button: egui::Rect,
    popup: Option<egui::Rect>,
    viewport_surface: egui::Rect,
    owner_layout: crate::cvd_sim::IndicatorLayout,
    effective_layout: crate::cvd_sim::IndicatorLayout,
}

#[cfg(windows)]
fn cvd_music_popup_frame(
    app: &mut App,
    ctx: &egui::Context,
    path: &std::path::Path,
    width: f32,
    speed: bool,
    events: Vec<egui::Event>,
) -> CvdMusicPopupFrame {
    let mut sample = None;
    ctx.run_ui(egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 614.0))),
        events,
        ..Default::default()
    }, |root_ui| {
        app.render_fullscreen_viewport(root_ui);
        let viewport_layer = egui::LayerId::new(egui::Order::Middle,
            egui::Id::unique(app.fullscreen_viewport_id()));
        let viewport_surface = ctx.memory(|memory| memory.area_rect(viewport_layer.id))
            .expect("the actual music viewport fallback Window was drawn");
        assert!(ctx.memory(|memory| memory.areas().visible_layer_ids().contains(&viewport_layer)));
        let backing: egui::Id = ctx.data(|data| {
            data.get_temp(egui::Id::unique("music_backing_drawn_ui_id"))
        }).expect("the actual music screen was drawn");
        let selector = crate::ui_music_panels::music_audio_track_selector_id(backing, 0, path);
        let (button_id, popup_id, open) = if speed {
            (backing.with(("music_hud_speed", 0usize)),
                backing.with(("music_hud_speed_popup", 0usize)), app.music_playback_popup.speed_open())
        } else {
            (selector.with("button"), selector.with("popup"),
                crate::ui_music_panels::music_audio_track_popup_open(ctx, backing, 0, path))
        };
        let button = ctx.read_response(button_id).expect("the real HUD button is visible").rect;
        let popup = open.then(|| ctx.memory(|memory| memory.area_rect(popup_id))
            .expect("the opened music popup was actually drawn"));
        let owner_layout = crate::cvd_sim::current_indicator_layout(ctx);
        let mut effective_layout = owner_layout.clone();
        crate::cvd_sim::collect_floating_indicator_obstacles(ctx, &mut effective_layout);
        sample = Some(CvdMusicPopupFrame {
            button,
            popup,
            viewport_surface,
            // Capture before the end-pass plugin: the popup owner must register its own rect,
            // independently of the fallback collection of other floating Areas.
            owner_layout,
            effective_layout,
        });
    }).drop_without_applying_deltas();
    sample.unwrap()
}

#[cfg(windows)]
#[test]
fn cvd_indicator_music_real_buttons_open_speed_and_audio_popups_without_overlap() {
    let _input = crate::key_input::lock_test_input();
    crate::key_input::clear_test_frame();
    for (width, speed) in [(1093.0, true), (1093.0, false), (640.0, false)] {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("cvd-music-popups.flac");
        app.items = vec![GridItem::Audio(path.clone())];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.visible_indices = vec![0];
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::MainWindow;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
        app.fs_info_panel.locked = false;
        let mut player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(path.clone());
        player.set_position_for_test(30.0);
        player.set_duration_for_test(120.0);
        if !speed {
            player.set_opened_audio_stream_for_test(2, 1);
            player.set_opened_audio_stream_for_test(1, 1);
        }
        app.fs_cache.insert(0, FsCacheEntry::Video { player: Box::new(player), load_seq: 0 });
        let source = match app.fs_cache.get(&0).unwrap() {
            FsCacheEntry::Video { player, load_seq } => crate::app::MusicAnalysisSource {
                owner_context_id: crate::app::ViewerContextId::for_test(0),
                fs_idx: 0,
                player_addr: player.as_ref() as *const crate::video::VideoPlayer as usize,
                load_seq: *load_seq,
                path: path.clone(),
                stream_index: player.applied_audio_stream_index().unwrap(),
            },
            _ => unreachable!(),
        };
        app.music_analysis_source = Some(source);
        let mut analysis = music_core::TimelineAnalysis::default();
        analysis.stream.duration_secs = 120.0;
        app.music_analysis = Some(std::sync::Arc::new(analysis));
        app.cvd_sim.enabled = true;
        app.settings.cvd_sim_kind = crate::cvd_sim::CvdSimKind::Deutan;
        app.settings.cvd_sim_severity_percent = 50;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        install_fs_navigator_input_tracking(&ctx);
        app.sync_cvd_sim_display(&ctx);
        let probe = std::sync::Arc::new(std::sync::Mutex::new(CvdIndicatorFrameProbe::default()));
        ctx.add_plugin(CvdIndicatorProbePlugin(std::sync::Arc::clone(&probe)));
        let draw = |app: &mut App, events| cvd_music_popup_frame(app, &ctx, &path, width, speed, events);
        let mut frame = draw(&mut app, vec![]);
        for _ in 0..3 {
            frame = draw(&mut app, vec![]);
        }
        assert!(frame.popup.is_none());
        assert!(!frame.effective_layout.obstacles.contains(&frame.viewport_surface),
            "the closed-popup music canvas is a fixed surface");
        assert!(probe.lock().unwrap().indicator.is_some(), "the ordinary music screen paints the label");
        let pos = frame.button.center();
        draw(&mut app, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame = draw(&mut app, vec![egui::Event::PointerButton {
                pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        for _ in 0..3 {
            frame = draw(&mut app, vec![]);
        }
        let popup = frame.popup.expect("a real button click opened the popup");
        assert!(frame.owner_layout.obstacles.contains(&popup), "the music popup owner registers its actual rect");
        assert!(!frame.effective_layout.obstacles.contains(&frame.viewport_surface),
            "the opened-popup music canvas is a fixed surface");
        let indicator = {
            let probe = probe.lock().unwrap();
            let plugin_layout = probe.layout.as_ref().unwrap();
            assert_eq!(plugin_layout.free, frame.effective_layout.free);
            // Owner registration plus bulk collection matches the plugin's result.
            // Compare membership rather than length: the same popup may be registered twice.
            assert!(frame.effective_layout.obstacles.iter().all(|rect| plugin_layout.obstacles.contains(rect)));
            assert!(plugin_layout.obstacles.iter().all(|rect| frame.effective_layout.obstacles.contains(rect)));
            probe.indicator.unwrap_or_else(|| {
                panic!(
                    "the label fits above the popup: speed={speed} width={width} popup={popup:?} owner={:?} plugin={:?}",
                    frame.owner_layout, probe.layout
                )
            })
        };
        assert!(!indicator.intersects(popup), "speed={speed}, width={width}: {indicator:?} {popup:?}");
        assert!(indicator.height() < 30.0);
        assert!(frame.owner_layout.free.contains_rect(indicator));
        let hud = music_hud_rects(ctx.content_rect())[1];
        assert!(!indicator.intersects(hud));
        if speed {
            // The reported composition: avoiding only the bottom HUD lands on the speed choices.
            let label = crate::cvd_sim::label(app.settings.cvd_sim_kind, 50);
            let old = crate::cvd_sim::indicator_rect(frame.owner_layout.free, &[hud],
                crate::cvd_sim::indicator_label_size(&ctx, &label)).unwrap();
            assert!(old.intersects(popup), "the old HUD-only layout reproduces the overlap");
        }
        // Close through real outside input; the next normal pass must not reuse the popup rect.
        let outside = egui::pos2(10.0, 100.0);
        draw(&mut app, vec![egui::Event::PointerMoved(outside)]);
        for pressed in [true, false] {
            draw(&mut app, vec![egui::Event::PointerButton {
                pos: outside, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE,
            }]);
        }
        frame = draw(&mut app, vec![]);
        assert!(frame.popup.is_none());
        assert!(!frame.owner_layout.obstacles.contains(&popup));
        assert!(!frame.effective_layout.obstacles.contains(&popup), "the closed popup is not bulk-collected");
        assert!(!frame.effective_layout.obstacles.contains(&frame.viewport_surface));
        assert!(probe.lock().unwrap().indicator.is_some(), "the music label remains after closing the popup");
        if speed {
            app.music_bookmark_title_edit = Some(crate::video::native_presenter::NativeBookmarkTitleEdit {
                id: 1,
                title: "Music bookmark title ".repeat(8),
                request_focus: false,
            });
            for _ in 0..3 { frame = draw(&mut app, vec![]); }
            let editor = ctx.memory(|memory| memory.area_rect(
                egui::Id::unique("native_video_bookmark_title_editor"),
            )).expect("the actual bookmark editor is drawn above the music backdrop");
            assert!(frame.effective_layout.obstacles.contains(&editor), "the operating editor is collected");
            let sample = probe.lock().unwrap();
            let indicator = sample.indicator.expect("the music modal backdrop must not hide the label");
            assert!(!indicator.intersects(editor));
            assert_eq!(sample.painted_label_rows, vec![1]);
        }
    }
}
