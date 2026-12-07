//! Saved depth panel visibility: real bar input, headless handlers and pure UI snapshots.
use super::*;

fn draw_bar(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    keymap: &Keymap,
    full_rect: egui::Rect,
    show_window_toggle: bool,
    controls: &mut FsDepthBarControls,
    page_nav: &mut FsPageNavRequest,
) {
    let mut specified_scale_max_tenths =
        crate::settings::FULLSCREEN_SPECIFIED_SCALE_MAX_DEFAULT_TENTHS;
    App::draw_fs_hover_bar(
        ui,
        ctx,
        keymap,
        full_rect,
        &[],
        true,
        &mut false,
        page_nav,
        crate::settings::FsSidePanelMode::Hover,
        &mut false,
        false,
        false,
        &mut None,
        false,
        &mut false,
        crate::rotation_db::Rotation::None,
        &mut None,
        None,
        false,
        controls.active,
        &mut false,
        crate::panorama::PanoProjection::Perspective,
        &mut false,
        &mut None,
        false,
        crate::spread_shift::PairingEditAvailability::Automatic,
        None,
        &mut SpreadMode::Single,
        &mut ReadingFlow::Paged,
        &mut Default::default(),
        &mut Default::default(),
        &mut Default::default(),
        false,
        &mut Default::default(),
        &mut false,
        false,
        &mut false,
        false,
        FullscreenFitMode::Page,
        false,
        false,
        &mut false,
        &mut crate::settings::FullscreenSpecifiedScale::default(),
        &mut specified_scale_max_tenths,
        false,
        &mut false,
        &mut None,
        &mut None,
        &mut None,
        &mut false,
        false,
        false,
        None,
        false,
        &mut false,
        false,
        false,
        &mut false,
        &mut false,
        &mut false,
        show_window_toggle,
        true,
        &mut false,
        true,
        true,
        &mut false,
        false,
        None,
        false,
        1,
        None,
        None,
        Some(controls),
    );
}

fn pointer(pos: egui::Pos2, pressed: bool, ctrl: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: if ctrl {
            egui::Modifiers::CTRL
        } else {
            egui::Modifiers::NONE
        },
    }
}

fn key(key: egui::Key) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
        .collect()
}

#[test]
fn depth_panel_bar_presence_active_geometry_and_pointer_requests() {
    fn filled(shape: &egui::Shape, rect: egui::Rect, color: egui::Color32) -> bool {
        match shape {
            egui::Shape::Rect(shape) => shape.rect == rect && shape.fill == color,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| filled(shape, rect, color)),
            _ => false,
        }
    }
    for show_window_toggle in [true, false] {
        let button_count = if show_window_toggle { 7 } else { 6 };
        let min_depth_bar_width = BAR_BUTTON_MARGIN
            + button_count as f32 * BAR_BUTTON_SIZE
            + (button_count - 1) as f32 * BAR_BUTTON_GAP;
        assert_eq!(
            min_depth_bar_width,
            if show_window_toggle { 254.0 } else { 218.0 }
        );
        let widths: &[f32] = if show_window_toggle {
            &[640.0, 1093.0]
        } else {
            &[200.0, min_depth_bar_width, 240.0, 320.0, 450.0, 1093.0]
        };
        for &width in widths {
            for active in [false, true] {
                for visible in [false, true] {
                    let ctx = egui::Context::default();
                    crate::ui_fonts::configure_fonts(&ctx);
                    let full_rect =
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 614.0));
                    let mut controls = FsDepthBarControls {
                        active,
                        allowed: true,
                        panel_visible: visible,
                        ..Default::default()
                    };
                    let mut nav = FsPageNavRequest::default();
                    let mut panel_rect = None;
                    let mut buttons = Vec::new();
                    let mut frame = |events| {
                        nav = FsPageNav::Delta(1).into();
                        let output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(full_rect),
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                draw_bar(
                                    ui,
                                    &ctx,
                                    &Keymap::default(),
                                    full_rect,
                                    show_window_toggle,
                                    &mut controls,
                                    &mut nav,
                                );
                                assert_eq!(
                                    ctx.read_response(egui::Id::unique("fs_window_mode_btn"))
                                        .is_some(),
                                    show_window_toggle
                                );
                                // Capture this pass, before Context::run can select an older response.
                                panel_rect = ctx
                                    .read_response(egui::Id::unique("fs_depth_panel_btn"))
                                    .map(|r| r.rect);
                                buttons = [
                                    "fs_close_btn",
                                    "fs_top_bar_lock_btn",
                                    "fs_window_mode_btn",
                                    "fs_play_btn",
                                    "fs_panorama_btn",
                                    "fs_depth_parallax_btn",
                                    "fs_depth_panel_btn",
                                ]
                                .into_iter()
                                .filter_map(|id| {
                                    ctx.read_response(egui::Id::unique(id)).map(|r| r.rect)
                                })
                                .collect();
                            },
                        );
                        let shapes = output.shapes.clone();
                        output.drop_without_applying_deltas();
                        (panel_rect, buttons.clone(), shapes, nav)
                    };
                    let (panel, buttons, shapes, _) = frame(vec![]);
                    assert_eq!(panel.is_some(), active, "width={width}");
                    if let Some(panel) = panel {
                        assert_eq!(buttons.len(), button_count);
                        for (i, rect) in buttons.iter().enumerate() {
                            if width >= min_depth_bar_width || *rect != panel {
                                assert!(full_rect.contains_rect(*rect), "width={width}, {rect:?}");
                            }
                            for other in &buttons[i + 1..] {
                                assert!(!rect.intersects(*other));
                            }
                        }
                        if width < min_depth_bar_width {
                            // Detached windows have no minimum width or overflow folding; only the sixth (panel) button protrudes left.
                            assert!(!show_window_toggle);
                            assert!(panel.left() < full_rect.left());
                            assert!(panel.right() > full_rect.left());
                            assert_eq!(
                                buttons
                                    .iter()
                                    .filter(|rect| full_rect.contains_rect(**rect))
                                    .count(),
                                button_count - 1
                            );
                        }
                        assert!(shapes.iter().any(|shape| filled(
                            &shape.shape,
                            panel,
                            bar_button_bg(false, visible)
                        )));
                        let pos = panel.intersect(full_rect).center();
                        let (_, _, _, nav) = frame(vec![egui::Event::PointerMoved(pos)]);
                        assert!(
                            nav.is_none(),
                            "hovering the panel button must cancel page navigation"
                        );
                        frame(vec![pointer(pos, true, false)]);
                        frame(vec![pointer(pos, false, false)]);
                        drop(frame);
                        assert!(controls.panel_pressed, "width={width}, visible={visible}");
                        assert!(!controls.pressed, "panel click must not stop 3D");
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn depth_panel_bar_and_keys_share_saved_toggle_and_close_preserves_preference() {
    use crate::app::depth_main_window_tests::RootDepthViewer;
    let _input = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let mut viewer = RootDepthViewer::new(&mut app);
    viewer.ready(&mut app);
    app.settings.fullscreen_top_bar_locked = true;
    app.settings.depth_parallax.panel_collapsed = true;
    viewer.frame(&mut app, vec![]);
    viewer.frame(&mut app, vec![]);
    app.fs_focus_regained_at = None;
    let pos = viewer
        .ctx
        .read_response(egui::Id::unique("fs_depth_panel_btn"))
        .unwrap()
        .rect
        .center();
    app.feedback_toasts_for_test.clear();
    let before = crate::settings::save_generation();
    viewer.frame(
        &mut app,
        vec![egui::Event::PointerMoved(pos), pointer(pos, true, false)],
    );
    viewer.frame(&mut app, vec![pointer(pos, false, false)]);
    assert!(app.settings.depth_parallax.panel_hidden);
    assert!(app.settings.depth_parallax.panel_collapsed);
    assert_eq!(crate::settings::save_generation(), before + 1);
    assert_eq!(app.feedback_toasts_for_test.len(), 1);
    assert!(
        viewer
            .ctx
            .data(|d| d.get_temp::<egui::Rect>(app.depth_panel_rect_id()))
            .is_none()
    );
    // No idle pass before keyboard show: neither geometry nor the old Area may own input.
    viewer.frame(&mut app, key(egui::Key::I));
    assert!(!app.settings.depth_parallax.panel_hidden);
    assert_eq!(crate::settings::save_generation(), before + 2);
    assert_eq!(app.feedback_toasts_for_test.len(), 1);
    viewer.frame(&mut app, key(egui::Key::Tab));
    assert!(app.settings.depth_parallax.panel_hidden);
    assert_eq!(crate::settings::save_generation(), before + 3);
    viewer.frame(&mut app, vec![]);
    assert_eq!(
        crate::settings::save_generation(),
        before + 3,
        "redraw must not save"
    );
    // The top-bar close button still ends 3D, without showing the panel or saving.
    let pos = viewer
        .ctx
        .read_response(egui::Id::unique("fs_close_btn"))
        .unwrap()
        .rect
        .center();
    viewer.frame(
        &mut app,
        vec![egui::Event::PointerMoved(pos), pointer(pos, true, false)],
    );
    viewer.frame(&mut app, vec![pointer(pos, false, false)]);
    assert!(!app.fs_exclusive_view.is_depth());
    assert!(app.settings.depth_parallax.panel_hidden);
    assert_eq!(crate::settings::save_generation(), before + 3);
    crate::key_input::clear_test_frame();
}

#[cfg(windows)]
#[test]
fn depth_panel_hidden_next_frame_routes_old_body_to_mouse_follow_and_ctrl_focus() {
    use crate::app::depth_main_window_tests::RootDepthViewer;
    use crate::fs_exclusive_view::FsExclusiveView;
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        for linked in [false, true] {
            for ctrl in [false, true] {
                let mut app = crate::app::setup_app_for_test();
                let mut viewer = if linked {
                    RootDepthViewer::linked(&mut app)
                } else {
                    RootDepthViewer::new(&mut app)
                };
                viewer.ready(&mut app);
                app.settings.depth_parallax.focus = 0.2;
                // Landscape fit puts the former panel body over actual image pixels.
                app.rotation_cache
                    .insert(0, crate::rotation_db::Rotation::Cw90);
                viewer.frame(&mut app, vec![]);
                viewer.frame(&mut app, vec![]);
                let panel = app.visible_depth_panel_rect(&viewer.ctx).unwrap();
                let pos = panel.min + egui::vec2(25.0, 125.0);
                assert!(
                    app.fullscreen_page_layout
                        .single_page()
                        .unwrap()
                        .transform
                        .paint_rect
                        .contains(pos)
                );
                viewer.frame(&mut app, key(egui::Key::I));
                assert!(app.settings.depth_parallax.panel_hidden);
                assert!(app.visible_depth_panel_rect(&viewer.ctx).is_none());
                app.fs_focus_regained_at = None;
                if let FsExclusiveView::Depth(state) = &mut app.fs_exclusive_view {
                    state.mouse.target = egui::Vec2::ZERO;
                    state.mouse.current = egui::Vec2::ZERO;
                }
                // The first input after hide is in the old panel body, without an idle redraw.
                viewer.frame(&mut app, vec![egui::Event::PointerMoved(pos)]);
                let FsExclusiveView::Depth(state) = &app.fs_exclusive_view else {
                    unreachable!()
                };
                assert_ne!(state.mouse.target, egui::Vec2::ZERO, "linked={linked}");
                if ctrl {
                    for pressed in [true, false] {
                        viewer.frame(&mut app, vec![pointer(pos, pressed, true)]);
                    }
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert_eq!(app.settings.depth_parallax.focus, 0.5, "linked={linked}");
                }
            }
        }
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

#[test]
fn depth_panel_bar_snapshot_visible_and_hidden() {
    let mut snapshots = egui_kittest::SnapshotResults::default();
    for visible in [true, false] {
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(340.0, 80.0))
            .build_ui(move |root_ui| {
                crate::test_ui::full_viewport_ui(root_ui, |root_ui| {
                    let ctx = &root_ui.ctx().clone();
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        draw_bar(
                            ui,
                            ctx,
                            &Keymap::default(),
                            ctx.content_rect(),
                            true,
                            &mut FsDepthBarControls {
                                active: true,
                                allowed: true,
                                panel_visible: visible,
                                ..Default::default()
                            },
                            &mut FsPageNavRequest::default(),
                        );
                    });
                });
            });
        harness.run();
        harness.snapshot(if visible {
            "depth_panel_bar_visible"
        } else {
            "depth_panel_bar_hidden"
        });
        snapshots.extend(harness.take_snapshot_results());
    }
    snapshots.unwrap();
}
