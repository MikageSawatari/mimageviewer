use super::*;
use crate::ui_helpers::{LeftPanelPresentation as Presentation, MetadataPanelOpenState as Open};

fn image_app() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![GridItem::Image(PathBuf::from("left-lock-page.png"))];
    app.fullscreen_idx = Some(0);
    app
}

#[test]
fn still_left_lock_800_panel_receives_slider_and_wheel_in_the_real_renderer() {
    use egui_kittest::kittest::Queryable;
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    let app = crate::app::setup_app_for_test();
    let mut h = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            page_turn::install(ctx);
            install_fs_navigator_input_tracking(ctx);
        })
        .with_size(egui::vec2(800.0, 700.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                if app.items.is_empty() {
                    page_turn_submission_tests::install_ready_pages(
                        app,
                        ui.ctx(),
                        SpreadMode::Single,
                    );
                    #[cfg(windows)]
                    {
                        app.native_video_in_window_active = true;
                    }
                    app.fs_info_panel.left_locked = true;
                    app.fs_info_panel.locked = true;
                    app.adjustment_mode = Open::ByPointer;
                    app.settings.fullscreen_side_panel_mode =
                        crate::settings::FsSidePanelMode::ClickToShow;
                    app.settings.adjustment_settings_tab =
                        crate::settings::AdjustmentSettingsTab::ColorTone;
                    app.settings.fullscreen_navigator_visible = false;
                    app.settings.still_seek_strip_visible = false;
                    app.settings.touch_still_chrome_learned = true;
                    app.set_page_params(
                        0,
                        crate::adjustment::AdjustParams {
                            brightness: 10.0,
                            ..Default::default()
                        },
                    );
                }
                app.render_fullscreen_viewport(ui);
            },
            app,
        );
    h.run_steps(4);
    let slider = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "明るさ")
        .rect();
    let before = h.state().effective_params(0).brightness;
    h.hover_at(slider.center());
    h.run_steps(2);
    h.drag_at(slider.center());
    let end = egui::pos2(slider.right() - 2.0, slider.center().y);
    h.hover_at(end);
    h.run_steps(3);
    h.drop_at(end);
    h.run_steps(3);
    assert_ne!(h.state().effective_params(0).brightness, before);
    let before_y = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "明るさ")
        .rect()
        .top();
    h.hover_at(egui::pos2(150.0, 400.0));
    h.run_steps(2);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -180.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    h.run_steps(12);
    let after_y = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "明るさ")
        .rect()
        .top();
    assert!(
        after_y < before_y,
        "the panel ScrollArea must actually receive wheel input"
    );
    assert_eq!(h.state().fullscreen_idx, Some(0));
}

#[test]
fn still_left_lock_real_wheel_changes_scene_and_releases_the_band_next_frame() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    page_turn::install(&ctx);
    install_fs_navigator_input_tracking(&ctx);
    let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
    #[cfg(windows)]
    {
        // Opening the next page resolves the flag again from this setting. The flag alone
        // would move the second page into egui's framed fallback window.
        app.settings.video_in_window_mode = true;
        app.native_video_in_window_active = true;
    }
    app.fs_info_panel.left_locked = true;
    app.settings.fullscreen_wheel_action = crate::settings::FullscreenWheelAction::PageTurn;
    app.settings.page_turn_animation_enabled = false;
    app.settings.fullscreen_navigator_visible = false;
    app.settings.still_seek_strip_visible = false;
    app.settings.touch_still_chrome_learned = true;
    let (tex, pixels) = match app.fs_cache.remove(&1).as_ref() {
        Some(FsCacheEntry::Static { tex, pixels, .. }) => (tex.clone(), pixels.clone()),
        _ => panic!("ready_app installs a static page"),
    };
    app.fs_cache.insert(
        1,
        FsCacheEntry::Animated {
            frames: vec![(tex, 1.0)],
            frame_pixels: vec![pixels],
            current_frame: 0,
            playback: crate::fs_animation::AnimationPlayback::Paused,
            stream: None,
            source_dims: Some([80, 120]),
            load_seq: 1,
        },
    );
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let draw = |app: &mut App, events| {
        app.frame_counter += 1;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(full),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| crate::test_ui::full_viewport_ui(ui, |ui| app.render_fullscreen_viewport(ui)),
        )
        .drop_without_applying_deltas();
    };
    let left = |app: &App| {
        app.fullscreen_page_layout
            .single_page()
            .unwrap()
            .transform
            .viewport_rect
            .left()
    };
    app.fs_info_panel.left_locked = false;
    draw(&mut app, vec![]);
    let unpinned_left = left(&app);
    app.fs_info_panel.left_locked = true;
    draw(&mut app, vec![]);
    assert_eq!(
        left(&app),
        unpinned_left + 292.0,
        "wheel source=Static, left_locked=true: the pinned frame must reserve the left band"
    );
    draw(
        &mut app,
        vec![
            egui::Event::PointerMoved(egui::pos2(700.0, 400.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, -1.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            },
        ],
    );
    assert_eq!(
        app.fullscreen_idx,
        Some(1),
        "wheel source=Static, target=Animated, left_locked=true: the production handler must change the scene"
    );
    draw(&mut app, vec![]);
    #[cfg(windows)]
    assert!(
        app.native_video_in_window_active,
        "wheel target=Animated: the second page must stay in the same window"
    );
    assert_eq!(
        left(&app),
        unpinned_left,
        "wheel target=Animated, left_locked=true: the actual full viewport must release its left band"
    );
}

#[test]
fn still_left_lock_zero_width_compares_reservation_and_visibility_not_raw_right_lock() {
    let mut app = image_app();
    app.fs_info_panel.locked = true;
    app.fs_info_panel.left_locked = true;
    let full = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(0.0, 600.0));
    let first = app.still_side_panel_layout(full, 0, false, false, StillSeekGeometry::bar_only());
    app.fs_info_panel.locked = false;
    let again = app.still_side_panel_layout(full, 0, false, false, StillSeekGeometry::bar_only());
    assert_eq!(first.reserve, again.reserve);
    assert_eq!(first.left, again.left);
    assert_eq!(first.right_visible, again.right_visible);
    assert_eq!(first.reserve.right, 0.0);
}

#[test]
fn still_left_lock_analysis_uses_the_installed_pair_in_every_left_predicate() {
    let ctx = egui::Context::default();
    page_turn::install(&ctx);
    let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Ltr);
    page_turn_submission_tests::frame(&ctx, |ui, ctx| {
        page_turn_submission_tests::draw_current(&mut app, ui, ctx);
    });
    assert!(matches!(
        app.peek_visible_spread_output_pair(0),
        Some(SpreadPair::Double { .. })
    ));
    app.analysis_mode = true;
    app.fs_info_panel.left_locked = true;
    assert!(app.still_left_panel_eligible(0, false));
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    // Neither a stale Single nor Double argument at a caller changes the answer.
    for supplied_pair in [false, true] {
        assert_eq!(
            app.still_left_panel_presentation_for_rect(full, 0, false, supplied_pair, 0.0),
            Presentation::Locked
        );
    }
}

#[test]
fn still_left_lock_frame_geometry_and_stale_open_states() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    let full = egui::Rect::from_min_size(egui::pos2(37.5, 21.25), egui::vec2(1200.0, 800.0));
    let seek = StillSeekGeometry::bar_only();
    for open in [Open::Closed, Open::ByPointer, Open::ByTouchHandle] {
        app.adjustment_mode = open;
        let layout = app.still_side_panel_layout(full, 0, false, false, seek);
        assert_eq!(layout.left, Presentation::Locked);
        assert_eq!(layout.reserve.left, layout.left_rect.unwrap().width());
        let media = seek.media_rect_with_side_panels(full, layout.reserve);
        assert_eq!(media.left(), full.left() + layout.reserve.left);
        assert_eq!(media.right(), full.right() - layout.reserve.right);
        assert!(!app.still_adjustment_blocks_actions());
        assert_eq!(
            media,
            app.fullscreen_media_rect_with_geometry(full, 0, false, seek)
        );
    }
    app.adjustment_dragging = true;
    assert!(app.still_adjustment_blocks_actions());
}

#[test]
fn still_left_lock_narrow_frame_retains_raw_lock_and_right_reserve() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    let full = egui::Rect::from_min_size(egui::pos2(40.0, 20.0), egui::vec2(800.0, 600.0));
    let seek = StillSeekGeometry::bar_only();
    app.adjustment_mode = Open::Closed;
    let hidden = app.still_side_panel_layout(full, 0, false, false, seek);
    assert_eq!(hidden.left, Presentation::Hidden);
    assert_eq!(hidden.reserve.left, 0.0);
    app.adjustment_mode = Open::ByTouchHandle;
    let transient = app.still_side_panel_layout(full, 0, false, false, seek);
    assert!(transient.left_transient());
    assert_eq!(transient.reserve, hidden.reserve);
    assert!(
        transient
            .left_rect
            .unwrap()
            .contains(full.left_center() + egui::vec2(80.0, 0.0))
    );
    assert!(app.fs_info_panel.left_locked);
}

#[test]
fn still_left_lock_gap_layout_preserves_width_and_scene_eligibility() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    let full = egui::Rect::from_min_size(egui::pos2(17.0, 19.0), egui::vec2(1200.0, 800.0));
    let chrome = FsNavigationStillChromeInputs {
        top_bar_eligible: false,
        seek_eligible: false,
        strip_has_content: false,
        info_panel_eligible: true,
        left_panel_eligible: true,
    };
    let seek = app.still_seek_geometry_for_navigation_chrome(full, chrome);
    let active = app.still_side_panel_layout(full, 0, false, false, seek);
    let gap = app.fs_navigation_gap_layout(full, FsNavigationChromeContinuation::Still(chrome));
    assert_eq!(
        gap.media_rect,
        seek.media_rect_with_side_panels(full, active.reserve)
    );
    assert_eq!(gap.left_panel, active.left_rect);
    let hidden = app.fs_navigation_gap_layout(
        full,
        FsNavigationChromeContinuation::Still(FsNavigationStillChromeInputs {
            left_panel_eligible: false,
            ..chrome
        }),
    );
    assert!(hidden.left_panel.is_none());
    assert_eq!(hidden.media_rect.left(), full.left());
    assert_eq!(hidden.media_rect.right(), gap.media_rect.right());
}

#[test]
fn still_left_lock_ineligible_scene_ignores_stale_open() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    for open in [Open::ByPointer, Open::ByTouchHandle] {
        app.adjustment_mode = open;
        app.export_crop_mode = true;
        let hidden =
            app.still_side_panel_layout(full, 0, false, false, StillSeekGeometry::bar_only());
        assert_eq!(hidden.left, Presentation::Hidden);
        assert_eq!(hidden.reserve.left, 0.0);
        assert!(!app.still_adjustment_blocks_actions());
        app.export_crop_mode = false;
    }
}

#[test]
fn still_left_lock_frame_click_chrome_does_not_reopen_after_scene_change() {
    let mut app = image_app();
    let ctx = egui::Context::default();
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let seek = StillSeekGeometry::bar_only();
    let frame = app.still_side_panel_layout(full, 0, false, false, seek);
    app.fs_info_panel.left_locked = true;
    app.adjustment_mode = Open::ByPointer;
    let chrome = app.fs_side_panel_click_chrome_with_layout(
        &ctx,
        full,
        seek,
        false,
        true,
        None,
        Some(frame),
    );
    let point = adjustment_panel_rect_with_seek_height(full, seek.total_height).center();
    assert!(!chrome.panels.left.is_some_and(|rect| rect.contains(point)));
    let next = app.still_side_panel_layout(full, 0, false, false, seek);
    let chrome =
        app.fs_side_panel_click_chrome_with_layout(&ctx, full, seek, false, true, None, Some(next));
    assert!(chrome.contains_pointer(point));
}

#[test]
fn still_left_lock_capture_press_in_left_panel_cancels_selection() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    let ctx = egui::Context::default();
    install_fs_navigator_input_tracking(&ctx);
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let point = adjustment_panel_rect_with_seek_height(full, 0.0).center();
    app.capture_region_selection = Some(CaptureRegionSelection::new(0, false));
    let events = vec![
        egui::Event::PointerMoved(point),
        egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(full),
            events,
            ..Default::default()
        },
        |ctx| {
            let (front, _) = app.capture_fs_front_pointer_input(ctx, full);
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    assert!(matches!(
                        app.draw_capture_region_selection_overlay(ui, ctx, full, 0, front),
                        Some(CaptureRegionTerminalEffect::Cancel)
                    ));
                });
            });
        },
    )
    .drop_without_applying_deltas();
    assert!(app.capture_region_selection.is_none());
}

#[test]
fn still_left_lock_narrow_overlay_keeps_navigator_input_out_of_the_panel() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    let (mut app, _, idx) = super::tests::setup_flat_navigator_input_test();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    app.adjustment_mode = Open::ByPointer;
    app.settings.fullscreen_navigator_corner = FullscreenNavigatorCorner::TopLeft;
    let ctx = egui::Context::default();
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let point = adjustment_panel_rect_with_seek_height(full, 0.0).center();
    app.fullscreen_navigator_interaction =
        FullscreenNavigatorInteractionOwner::Flat(FsNavigatorInteraction {
            geometry: FsNavigatorGeometryIntent::Center {
                page_idx: idx,
                source_uv: egui::pos2(0.4, 0.6),
            },
            gesture: FsNavigatorPointerGesture::Select {
                start: point,
                current: point,
            },
        });
    let events = vec![
        egui::Event::PointerMoved(point),
        egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -20.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        },
    ];
    install_fs_navigator_input_tracking(&ctx);
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(full),
            events,
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    assert!(!app.fs_navigator_allowed(ctx, idx));
                    assert!(!app.handle_fs_navigator_input(ui, ctx, full, idx, None));
                    assert!(!app.fullscreen_navigator_interaction.is_active());
                    assert!(matches!(
                        app.fullscreen_navigator_interaction,
                        FullscreenNavigatorInteractionOwner::Idle
                    ));
                    assert!(app.fullscreen_navigator_edge_exclusion(ctx, full).is_none());
                    assert!(adjustment_panel_hover_active_at_with_seek_height(
                        full,
                        Some(point),
                        true,
                        None,
                        0.0
                    ));
                });
            });
        },
    )
    .drop_without_applying_deltas();
}

#[test]
fn still_left_lock_cursor_hides_off_panel_even_with_stale_pointer_open() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    app.adjustment_mode = Open::ByPointer;
    let ctx = egui::Context::default();
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    for (point, clean) in [(full.center(), true), (egui::pos2(100.0, 300.0), false)] {
        ctx.begin_pass(egui::RawInput {
            screen_rect: Some(full),
            events: vec![egui::Event::PointerMoved(point)],
            ..Default::default()
        });
        assert_eq!(
            app.fs_ui_is_clean(&ctx, full, false, MusicViewFrameUiState::default()),
            clean
        );
        ctx.end_pass().drop_without_applying_deltas();
    }
}

#[test]
fn still_left_lock_touch_owned_open_only_consumes_when_frame_is_transient() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    app.adjustment_mode = Open::ByTouchHandle;
    for (width, consumes) in [(1200.0, false), (800.0, true)] {
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 800.0));
        let frame =
            app.still_side_panel_layout(full, 0, false, false, StillSeekGeometry::bar_only());
        let open = if frame.left_transient() {
            app.adjustment_mode
        } else {
            Open::Closed
        };
        assert_eq!(
            touch_panel_tap_command_dismisses_before_dispatch(
                crate::touch_input::TouchCommand::PageSide { left: true },
                open,
                app.fs_info_panel.open
            ),
            consumes
        );
        assert_eq!(
            app.close_touch_owned_side_panels_with_left_transient(frame.left_transient()),
            consumes
        );
        assert!(app.fs_info_panel.left_locked);
    }
    assert_eq!(app.adjustment_mode, Open::Closed);
}

#[test]
fn still_left_lock_blue_outline_only_tracks_panel_hover() {
    let mut app = image_app();
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let seek = StillSeekGeometry::bar_only();
    let hidden = app.still_side_panel_layout(full, 0, false, false, seek);
    assert!(!hidden.shows_adjustment_target_outline(Some(full.left_center())));
    app.adjustment_mode = Open::ByPointer;
    let transient = app.still_side_panel_layout(full, 0, false, false, seek);
    assert!(transient.shows_adjustment_target_outline(None));
    app.fs_info_panel.left_locked = true;
    let locked = app.still_side_panel_layout(full, 0, false, false, seek);
    assert!(!locked.shows_adjustment_target_outline(None));
    assert!(!locked.shows_adjustment_target_outline(Some(full.center())));
    assert!(locked.shows_adjustment_target_outline(locked.left_rect.map(|rect| rect.center())));
}

#[test]
fn still_left_lock_navigation_gap_paints_the_reserved_left_shell() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let chrome = FsNavigationChromeContinuation::Still(FsNavigationStillChromeInputs {
        top_bar_eligible: false,
        seek_eligible: false,
        strip_has_content: false,
        info_panel_eligible: true,
        left_panel_eligible: true,
    });
    let expected = app
        .fs_navigation_gap_layout(full, chrome)
        .left_panel
        .unwrap();
    let ctx = egui::Context::default();
    let output = crate::test_ui::headless_paint_output(ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(full),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root_ui, |ui| {
                        app.draw_fs_navigation_gap_surface(ui, ctx, None, chrome);
                    });
            });
        },
    ));
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Rect(rect) if rect.rect == expected && rect.fill == egui::Color32::from_rgba_unmultiplied(20, 20, 20, 230))));
    output.drop_without_applying_deltas();
}

fn locked_crop_fixture() -> crate::export_crop::CropSettings {
    crate::export_crop::CropSettings::authored(
        crate::export_crop::CropRect {
            min_x: 10.0,
            min_y: 20.0,
            max_x: 70.0,
            max_y: 100.0,
        },
        crate::export_crop::CropAspectMode::Free,
        [80, 120],
    )
}

#[test]
fn still_left_lock_crop_keeps_outside_dimmed_in_fullscreen_paint() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    for zoom in [1.0, 1.7] {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        page_turn::install(&ctx);
        install_fs_navigator_input_tracking(&ctx);
        let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        app.fs_info_panel.left_locked = true;
        #[cfg(windows)]
        {
            app.native_video_in_window_active = true;
        }
        app.settings.fullscreen_navigator_visible = false;
        app.settings.still_seek_strip_visible = false;
        app.settings.touch_still_chrome_learned = true;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
        app.fs_zoom = zoom;
        app.export_crop_page_settings
            .insert(0, locked_crop_fixture());
        for open in [
            crate::ui_helpers::MetadataPanelOpenState::Closed,
            crate::ui_helpers::MetadataPanelOpenState::ByPointer,
            crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle,
        ] {
            app.adjustment_mode = open;
            app.frame_counter += 1;
            let output = crate::test_ui::headless_paint_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(960.0, 720.0),
                    )),
                    focused: true,
                    ..Default::default()
                },
                |ui| app.render_fullscreen_viewport(ui),
            ));
            assert_eq!(
                app.adjustment_mode, open,
                "the transient panel must stay open"
            );
            let dim_vertices = |meshes: Vec<egui::Mesh>| {
                meshes
                    .into_iter()
                    .flat_map(|mesh| mesh.vertices)
                    .filter(|v| v.color == egui::Color32::from_black_alpha(145))
                    .map(|v| v.pos)
                    .collect::<Vec<_>>()
            };
            let actual = dim_vertices(
                output
                    .shapes
                    .into_iter()
                    .filter_map(|shape| match shape.shape {
                        egui::Shape::Mesh(mesh) => Some((*mesh).clone()),
                        _ => None,
                    })
                    .collect(),
            );
            assert!(
                !actual.is_empty(),
                "locked panel must retain the crop dim vertices"
            );
            assert_eq!(
                app.prepared_single_page_crop(0, [80, 120], false),
                Some(locked_crop_fixture())
            );
            assert_eq!(app.export_crop_page_settings[&0], locked_crop_fixture());
        }
    }
}

#[test]
fn still_left_lock_scene_matrix_keeps_draw_and_reservation_together() {
    let cases: &[(&str, fn(&mut App))] = &[
        ("erase", |app| app.erase_mode = true),
        ("local adjustment", |app| app.local_adjust_mode = true),
        ("conceal", |app| app.conceal_mode = true),
        ("text", |app| app.text_mode = true),
        ("analysis", |app| app.analysis_mode = true),
        ("crop", |app| app.export_crop_mode = true),
        ("trim", |app| app.view_trim_mode = true),
        ("zoom aiming", |app| app.fs_zoom_aiming = true),
        ("zoom active", |app| app.fs_zoom_active = true),
        ("wipe", |app| {
            app.compare_view_mode = crate::app::CompareViewMode::wipe(0.5)
        }),
        ("sns", |app| {
            app.sns_split = Some(crate::sns_split::SnsSplitLayout::centered_max(
                crate::sns_split::SnsTarget::X,
                2,
                [80, 120],
            ))
        }),
        ("video", |app| {
            app.items[0] = GridItem::Video(PathBuf::from("scene.mp4"))
        }),
        ("audio", |app| {
            app.items[0] = GridItem::Audio(PathBuf::from("scene.mp3"))
        }),
        ("video audio", |app| {
            app.items[0] = GridItem::Video(PathBuf::from("scene.mp4"));
            app.video_audio_mode = Some(0);
        }),
        ("animated", |app| {
            app.fs_cache.insert(
                0,
                FsCacheEntry::Animated {
                    stream: None,
                    source_dims: None,
                    frames: Vec::new(),
                    current_frame: 0,
                    frame_pixels: Vec::new(),
                    playback: crate::fs_animation::AnimationPlayback::Paused,
                    load_seq: 0,
                },
            );
        }),
    ];
    let full = egui::Rect::from_min_size(egui::pos2(37.5, 21.25), egui::vec2(1200.0, 800.0));
    let seek = StillSeekGeometry::bar_only();
    for (name, configure) in cases {
        for open in [Open::Closed, Open::ByPointer, Open::ByTouchHandle] {
            let mut app = image_app();
            app.fs_info_panel.left_locked = true;
            app.adjustment_mode = open;
            configure(&mut app);
            let video = matches!(app.items.get(0), Some(GridItem::Video(_)));
            assert!(!app.still_left_panel_eligible(0, video), "{name}");
            let layout = app.still_side_panel_layout(full, 0, video, false, seek);
            assert_eq!(layout.left, Presentation::Hidden, "{name}");
            assert_eq!(layout.reserve.left, 0.0, "{name}");
            assert!(!app.still_adjustment_blocks_actions(), "{name}");
        }
    }
    for (spread, continuous, zoom) in [
        (false, false, 1.0),
        (true, false, 1.0),
        (false, true, 1.0),
        (false, false, 2.0),
    ] {
        let mut app = image_app();
        app.fs_info_panel.left_locked = true;
        app.reading_flow = if continuous {
            ReadingFlow::Vertical
        } else {
            ReadingFlow::Paged
        };
        app.fs_zoom = zoom;
        let layout = app.still_side_panel_layout(full, 0, false, spread, seek);
        assert_eq!(layout.left, Presentation::Locked);
        assert!(layout.reserve.left > 0.0);
    }
}

#[test]
fn still_left_lock_resize_or_f11_suppression_finishes_pending_edits_at_render_boundary() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    for suppressed in [false, true] {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        page_turn::install(&ctx);
        install_fs_navigator_input_tracking(&ctx);
        let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        #[cfg(windows)]
        {
            app.native_video_in_window_active = true;
        }
        app.settings.fullscreen_navigator_visible = false;
        app.settings.still_seek_strip_visible = false;
        app.settings.touch_still_chrome_learned = true;
        app.fs_info_panel.left_locked = true;
        app.fs_info_panel.locked = true;
        app.adjustment_mode = Open::Closed;
        let before = app.effective_params(0).clone();
        let mut latest = before.clone();
        latest.brightness = 19.0;
        app.apply_adjustment_panel_edit_frame(
            0,
            crate::app::AdjustScopeSelection::Page,
            before,
            latest.clone(),
            true,
            true,
            false,
        );
        app.view_trim_save_pending = crate::app::view_trim_books::PendingViewTrimSave::CurrentBook;
        assert!(app.adjustment_drag_session.is_some());
        assert!(app.adjustment_dragging);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.settings.fullscreen_chrome_suppression.info = suppressed;
        let size = if suppressed {
            egui::vec2(1200.0, 800.0)
        } else {
            egui::vec2(800.0, 600.0)
        };
        app.frame_counter += 1;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                focused: true,
                ..Default::default()
            },
            |ui| app.render_fullscreen_viewport(ui),
        )
        .drop_without_applying_deltas();
        assert!(
            app.adjustment_drag_session.is_none(),
            "suppressed={suppressed}"
        );
        assert!(!app.adjustment_dragging);
        assert!(!app.view_trim_save_pending.is_pending());
        assert_eq!(*app.effective_params(0), latest);
        assert!(app.fs_info_panel.left_locked);
    }
}

#[test]
fn still_left_lock_hover_leave_keeps_the_frame_navigator_hidden_until_next_frame() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    let (mut app, _, idx) = super::tests::setup_flat_navigator_input_test();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::Hover;
    app.settings.fullscreen_navigator_corner = FullscreenNavigatorCorner::TopLeft;
    app.adjustment_mode = Open::ByPointer;
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let seek = StillSeekGeometry::bar_only();
    let frame = app.still_side_panel_layout(full, idx, false, false, seek);
    assert!(frame.left_transient());
    // This is the existing hover writer's result after the frame was selected.
    app.adjustment_mode = Open::Closed;
    let next = app.still_side_panel_layout(full, idx, false, false, seek);
    assert!(!next.left_visible());
    let ctx = egui::Context::default();
    install_fs_navigator_input_tracking(&ctx);
    for (selected, shown) in [(frame, false), (next, true)] {
        let output = crate::test_ui::headless_paint_output(ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(full),
                focused: true,
                events: vec![egui::Event::PointerMoved(full.center())],
                ..Default::default()
            },
            |ctx| {
                ctx.root_ui(|root_ui| {
                    egui::CentralPanel::default().show(root_ui, |ui| {
                        assert_eq!(
                            app.fs_navigator_allowed_for_display_unit_with_layout(
                                ctx,
                                idx,
                                false,
                                Some(selected)
                            ),
                            shown
                        );
                        assert_eq!(
                            app.fullscreen_navigator_edge_exclusion_with_layout(
                                ctx,
                                full,
                                Some(selected)
                            )
                            .is_some(),
                            shown
                        );
                        if selected.left_transient() {
                            assert!(matches!(
                                app.apply_fs_bounded_drag_pan_with_layout(
                                    ctx,
                                    egui::vec2(10.0, 20.0),
                                    Some(selected)
                                ),
                                in_page_scroll::FsBoundedDragPanOutcome::OutsideSurface
                            ));
                        }
                        app.draw_fs_navigator_and_apply_reserved_input_with_layout(
                            ui,
                            ctx,
                            selected.media_rect,
                            idx,
                            &FsNavigatorTextureSources::default(),
                            &mut None,
                            Some(selected),
                        );
                        assert_eq!(
                            app.fs_ui_is_clean_with_layout(
                                ctx,
                                full,
                                false,
                                MusicViewFrameUiState::default(),
                                Some(selected)
                            ),
                            shown
                        );
                    });
                });
            },
        ));
        let navigator_fill = egui::Color32::from_rgba_unmultiplied(16, 18, 22, 232);
        assert_eq!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Rect(rect) if rect.fill == navigator_fill)),
            shown
        );
        output.drop_without_applying_deltas();
    }
}

#[test]
fn still_left_lock_capture_uses_the_frame_panel_after_hover_latch_changes() {
    let mut app = image_app();
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    app.adjustment_mode = Open::ByPointer;
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let frame = app.still_side_panel_layout(full, 0, false, false, StillSeekGeometry::bar_only());
    app.adjustment_mode = Open::Closed;
    app.capture_region_selection = Some(CaptureRegionSelection::new(0, false));
    let ctx = egui::Context::default();
    install_fs_navigator_input_tracking(&ctx);
    let point = frame.left_rect.unwrap().center();
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(full),
            events: vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ctx| {
            let (front, _) = app.capture_fs_front_pointer_input(ctx, full);
            ctx.root_ui(|root_ui| {
                egui::CentralPanel::default().show(root_ui, |ui| {
                    assert!(matches!(
                        app.draw_capture_region_selection_overlay_with_layout(
                            ui,
                            ctx,
                            full,
                            0,
                            front,
                            Some(frame)
                        ),
                        Some(CaptureRegionTerminalEffect::Cancel)
                    ));
                });
            });
        },
    )
    .drop_without_applying_deltas();
}

#[test]
fn still_left_lock_analysis_counts_the_final_cover_as_a_displayed_page() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    page_turn::install(&ctx);
    install_fs_navigator_input_tracking(&ctx);
    let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::LtrCover);
    app.current_folder = Some(PathBuf::from("c:/page-turn"));
    app.top_level_grid_view
        .replace_surface(crate::app::top_level_grid_view::TopLevelGridSurface::Folder);
    app.settings.final_cover_spread_enabled = true;
    app.final_cover_spread_preference = crate::settings::FinalCoverSpreadPreference::FollowGlobal;
    app.fullscreen_idx = Some(3);
    app.fs_info_panel.left_locked = true;
    app.analysis_mode = true;
    app.settings.still_seek_strip_visible = false;
    app.settings.touch_still_chrome_learned = true;
    #[cfg(windows)]
    {
        app.native_video_in_window_active = true;
    }
    let composition = app.spread_display_composition_for_anchor(3);
    assert!(
        composition
            .pages_in_reading_order()
            .iter()
            .any(|page| page.role == SpreadPageRole::FrontCoverSupplement)
    );
    assert!(matches!(
        app.peek_display_spread_pair(3),
        Some(SpreadPair::Double { .. })
    ));
    assert!(app.still_left_panel_eligible(3, false));
    assert!(!app.still_adjustment_is_transient());
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0));
    let expected = app.still_side_panel_layout(full, 3, false, true, StillSeekGeometry::bar_only());
    assert_eq!(expected.left, Presentation::Locked);
    let output = crate::test_ui::headless_paint_output(ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(full),
            ..Default::default()
        },
        |ui| app.render_fullscreen_viewport(ui),
    ));
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_rgba_unmultiplied(20, 20, 20, 230)
            && rect.rect.width() == 292.0)));
    assert!(app.fullscreen_page_layout.spread_occurrences().is_some());
    output.drop_without_applying_deltas();
}

// Shared with the adjustment-panel regression: use the real viewport/input owner.
pub(crate) fn real_still_unlock_after_navigation(opposite_edit: bool) {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    for mode in [
        crate::settings::FsSidePanelMode::Hover,
        crate::settings::FsSidePanelMode::ClickToShow,
    ] {
        for (touch, mouse_latched, mouse_opened) in [
            (true, false, false),
            (true, false, true),
            (false, false, false),
            (false, true, false),
        ] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            page_turn::install(&ctx);
            install_fs_navigator_input_tracking(&ctx);
            let mut app = page_turn_submission_tests::ready_app(
                &ctx,
                if opposite_edit {
                    SpreadMode::Ltr
                } else {
                    SpreadMode::Single
                },
            );
            app.settings.touch_still_chrome_learned = true;
            app.settings.still_seek_strip_visible = false;
            app.settings.fullscreen_navigator_visible = false;
            app.settings.page_turn_animation_enabled = false;
            app.settings.fullscreen_wheel_action = crate::settings::FullscreenWheelAction::PageTurn;
            app.settings.fullscreen_side_panel_mode = mode;
            app.settings.fullscreen_left_panel_tab =
                crate::settings::FullscreenLeftPanelTab::Adjustment;
            app.fs_info_panel.left_locked = true;
            app.adjustment_mode = Open::ByTouchHandle;
            #[cfg(windows)]
            {
                app.native_video_in_window_active = true;
            }
            let frame = |app: &mut App, events| {
                app.frame_counter += 1;
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1200.0, 800.0),
                        )),
                        focused: true,
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        crate::test_ui::full_viewport_ui(ui, |ui| {
                            app.render_fullscreen_viewport(ui)
                        })
                    },
                )
                .drop_without_applying_deltas();
            };
            let button = |pos, down, touch, id| {
                let mut events = Vec::new();
                if touch {
                    events.push(egui::Event::Touch {
                        device_id: egui::TouchDeviceId(1148),
                        id: egui::TouchId(id),
                        phase: if down {
                            egui::TouchPhase::Start
                        } else {
                            egui::TouchPhase::End
                        },
                        pos,
                        force: None,
                    });
                }
                if down || !touch {
                    events.push(egui::Event::PointerMoved(pos));
                }
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: down,
                    modifiers: egui::Modifiers::NONE,
                });
                if touch && !down {
                    events.push(egui::Event::PointerGone);
                }
                events
            };
            toggle_still_touch_chrome_latch(&ctx, 0, app.fullscreen_opened_at());
            for _ in 0..3 {
                frame(&mut app, vec![]);
            }
            frame(
                &mut app,
                vec![
                    egui::Event::PointerMoved(egui::pos2(800.0, 400.0)),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Line,
                        delta: egui::vec2(0.0, -1.0),
                        modifiers: egui::Modifiers::NONE,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    },
                ],
            );
            let idx = app.fullscreen_idx.unwrap();
            let case = format!(
                "mode={mode:?}, touch={touch}, mouse_latched={mouse_latched}, mouse_opened={mouse_opened}, opposite_edit={opposite_edit}, idx={idx}"
            );
            assert_ne!(idx, 0, "{case}: real wheel must navigate");
            assert!(
                app.fs_info_panel.left_locked,
                "{case}: raw lock survives navigation"
            );
            assert_eq!(
                app.adjustment_mode,
                Open::Closed,
                "{case}: new file clears open"
            );
            assert!(
                !app.still_touch_chrome_is_latched(&ctx),
                "{case}: new file clears latch scope"
            );
            if opposite_edit {
                app.adjust_spread_target = Some(crate::app::AdjustSpreadTarget::Right);
            }
            if mouse_opened {
                // Pinned after a mouse opened the panel on this very page.
                app.adjustment_mode = Open::ByPointer;
            }
            if mouse_latched {
                toggle_still_touch_chrome_latch(&ctx, idx, app.fullscreen_opened_at());
            }
            for _ in 0..3 {
                frame(&mut app, vec![]);
            }
            if opposite_edit {
                let pages = app.resolve_visible_spread_edit_pages(idx).unwrap();
                assert_ne!(
                    pages.target_idx(crate::app::AdjustSpreadTarget::Right),
                    idx,
                    "{case}: edit opposite page"
                );
            }
            let lock = ctx
                .read_response(egui::Id::unique("left_panel_lock"))
                .expect("actual lock Response")
                .rect
                .center();
            for down in [true, false] {
                frame(&mut app, button(lock, down, touch, 1));
            }
            let expected = if touch {
                Open::ByTouchHandle
            } else {
                Open::ByPointer
            };
            assert!(!app.fs_info_panel.left_locked, "{case}: unlock");
            assert_eq!(
                app.adjustment_mode, expected,
                "{case}: release provenance owns panel"
            );
            for _ in 0..4 {
                frame(&mut app, vec![]);
                assert_eq!(
                    app.adjustment_mode, expected,
                    "{case}: retained after release"
                );
            }
            assert_eq!(
                app.fullscreen_idx,
                Some(idx),
                "{case}: unlock must not navigate"
            );
            let outside = egui::pos2(1100.0, 400.0);
            if touch {
                assert!(
                    app.still_touch_chrome_is_latched(&ctx),
                    "{case}: same latch as touch handle"
                );
                for down in [true, false] {
                    frame(&mut app, button(outside, down, true, 2));
                }
                assert_eq!(
                    app.adjustment_mode,
                    Open::Closed,
                    "{case}: outside touch dismisses"
                );
                assert_eq!(
                    app.fullscreen_idx,
                    Some(idx),
                    "{case}: outside tap must not turn page"
                );
                assert!(
                    app.fs_nav_holdover_for_draw().is_none(),
                    "{case}: no pending page turn"
                );
            } else {
                frame(&mut app, vec![egui::Event::PointerMoved(outside)]);
                assert_eq!(
                    app.adjustment_mode,
                    // The shared touch chrome keeps an open panel, pinned or not, as before.
                    if mode == crate::settings::FsSidePanelMode::Hover && !mouse_latched {
                        Open::Closed
                    } else {
                        Open::ByPointer
                    },
                    "{case}: mouse follows the ordinary unpinned policy"
                );
            }
        }
    }
}

#[test]
fn still_left_lock_touch_unlock_on_opposite_edit_page_consumes_outside_page_tap() {
    real_still_unlock_after_navigation(true);
}

#[test]
fn left_panel_lock_page_wait_box_uses_content_rect_in_real_renderer() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    for (left, right) in [(true, false), (false, true), (false, false)] {
        let ctx = egui::Context::default();
        ctx.global_style_mut(|style| style.animation_time = 0.0);
        crate::ui_fonts::configure_fonts(&ctx);
        page_turn::install(&ctx);
        install_fs_navigator_input_tracking(&ctx);
        let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        #[cfg(windows)]
        {
            app.native_video_in_window_active = true;
        }
        app.fs_info_panel.left_locked = left;
        app.fs_info_panel.locked = right;
        app.adjustment_mode = Open::Closed;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
        app.settings.fullscreen_navigator_visible = false;
        app.settings.still_seek_strip_visible = false;
        app.settings.touch_still_chrome_learned = true;
        app.settings.fullscreen_processing_status_visible = true;
        app.settings.fullscreen_progress_style = crate::settings::FullscreenProgressStyle::Standard;
        app.settings.page_turn_animation_enabled = false;
        // Keep the accepted target genuinely pending: no target texture or worker
        // completion can retire the navigation sequence during the renderer pass.
        app.fs_cache.remove(&0);
        let (_load_tx, load_rx) = std::sync::mpsc::channel();
        app.fs_pending.insert(
            0,
            crate::app::FsPendingValue::new(
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
                load_rx,
                1,
                crate::app::FsLoadPurpose::for_page(true),
            ),
        );
        app.fs_nav_locked_gen = Some(app.items_generation);
        app.fs_holdover_tex = Some(Box::new(FsHoldover::NavigationSequence(
            FsNavigationSequence {
                previous: None,
                chrome: FsNavigationChromeContinuation::None,
                purpose: FsNavigationPurpose::Ordinary,
                opened_at: std::time::Instant::now() - std::time::Duration::from_secs(1),
                target: FsNavigationSequenceTarget::Display(FsNavigationDisplayTarget {
                    items_generation: app.items_generation,
                    anchor_idx: 0,
                    accept_rendition: false,
                    phase: FsNavigationTargetPhase::Awaiting {
                        demand: crate::app::FsNavigationDisplayDemand::navigation_only(0, vec![0]),
                    },
                }),
            },
        )));
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 840.0));
        for _ in 0..3 {
            app.frame_counter += 1;
            let output = crate::test_ui::headless_paint_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(full),
                    focused: true,
                    ..Default::default()
                },
                |ui| crate::test_ui::full_viewport_ui(ui, |ui| app.render_fullscreen_viewport(ui)),
            ));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(
                app.fs_holdover_tex
                    .as_deref()
                    .and_then(FsHoldover::navigation_sequence)
                    .is_some()
            );
            let content = app.fullscreen_media_rect(full, 0, false);
            let mut shapes = Vec::new();
            fn flatten<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Shape>) {
                if let egui::Shape::Vec(shapes) = shape {
                    for shape in shapes {
                        flatten(shape, out);
                    }
                } else {
                    out.push(shape);
                }
            }
            for shape in &output.shapes {
                flatten(&shape.shape, &mut shapes);
            }
            let box_rect = shapes
                .windows(2)
                .find_map(|pair| match (pair[0], pair[1]) {
                    (egui::Shape::Rect(background), egui::Shape::Text(text))
                        if text.galley.text() == "読み込み中" =>
                    {
                        Some(background.rect)
                    }
                    _ => None,
                })
                .expect("page-wait box painted by render_fullscreen_viewport");
            assert_eq!(
                box_rect.center(),
                content.center(),
                "left={left}, right={right}"
            );
            if left || right {
                assert_ne!(
                    content.center().x,
                    full.center().x,
                    "the fixture must reserve the locked side"
                );
            }
            assert!(content.contains_rect(box_rect));
            for (visible, color) in [
                (left, egui::Color32::from_rgba_unmultiplied(20, 20, 20, 230)),
                (
                    right,
                    egui::Color32::from_rgba_unmultiplied(18, 18, 22, 230),
                ),
            ] {
                if visible {
                    let panel = shapes
                        .iter()
                        .find_map(|shape| match shape {
                            egui::Shape::Rect(r) if r.fill == color && r.rect.height() > 200.0 => {
                                Some(r.rect)
                            }
                            _ => None,
                        })
                        .expect("the locked panel must actually be painted");
                    assert!(!panel.intersects(box_rect), "{panel:?} hides {box_rect:?}");
                }
            }
            if !left && !right {
                assert_eq!(content, full);
                assert_eq!(box_rect.center(), full.center(), "legacy unpinned position");
            }
            output.drop_without_applying_deltas();
        }
    }
}
