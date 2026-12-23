use super::*;
use crate::ui_helpers::{LeftPanelPresentation as Presentation, MetadataPanelOpenState as Open};

fn image_app() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![GridItem::Image(PathBuf::from("left-lock-page.png"))];
    app.fullscreen_idx = Some(0);
    app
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
            assert!(!app.still_left_panel_eligible(0, video, false), "{name}");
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
        app.view_trim_save_pending = true;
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
        assert!(!app.view_trim_save_pending);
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
