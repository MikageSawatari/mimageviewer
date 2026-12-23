use super::*;

fn fixture() -> NativeEguiOverlayState {
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let mut overlay = NativeEguiOverlayState::new(
        ctx,
        1280,
        720,
        1.0,
        1.0,
        crate::video::native_window_host::NativeWindowObservation::default(),
        None,
        1148,
    );
    overlay.first_frame_presented = true;
    overlay.bottom_lock = BottomBarLock::BarOnly;
    overlay.video_duration_secs = 600.0;
    overlay.left_panel_locked = true;
    overlay.video_metadata = Some(native_hud_multitrack_fixture_metadata());
    overlay.side_panel_mode = FsSidePanelMode::ClickToShow;
    overlay
}

fn draw(overlay: &mut NativeEguiOverlayState) {
    let output = overlay
        .render_logical_once(false, true)
        .expect("CPU overlay draw");
    assert_eq!(
        output.draw_facts.left_rect.is_some(),
        overlay.jump_panel_visible
    );
    if let Some(rect) = output.draw_facts.left_rect {
        assert!(
            overlay
                .compute_hud_regions()
                .iter()
                .any(|region| region.left == rect.left().floor() as i32
                    && region.right == rect.right().ceil() as i32
                    && region.top == rect.top().floor() as i32
                    && region.bottom == rect.bottom().ceil() as i32)
        );
    }
    crate::egui_output::discard_headless_output(output.full_output);
}

#[test]
fn left_panel_lock_native_visibility_and_reservation_share_draw_snapshot() {
    let mut overlay = fixture();
    for _ in 0..3 {
        draw(&mut overlay);
    }
    assert!(overlay.jump_panel_visible);
    assert!(overlay.side_panel_reservations()[0]);
    // A preview starts after this frame adopted the panel. Reservation and HWND input
    // keep the completed draw's answer, then both disappear in the next draw.
    overlay.hover_preview_target_secs = Some(20.0);
    assert!(overlay.side_panel_reservations()[0]);
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible);
    assert!(!overlay.side_panel_reservations()[0]);
    overlay.hover_preview_target_secs = None;
    assert!(!overlay.side_panel_reservations()[0]);
    draw(&mut overlay);
    assert!(overlay.jump_panel_visible);
    assert!(overlay.side_panel_reservations()[0]);
    overlay.shortcut_help_open = true;
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible);
    assert!(!overlay.side_panel_reservations()[0]);
}

#[test]
fn left_panel_lock_native_gate_matrix() {
    let base = NativeJumpPanelVisibilityInputs {
        shortcut_help_open: false,
        vst3_panel_visible: false,
        video_speed_popup_open: false,
        hover_preview_active: false,
        pointer_in_hover_rect: false,
        motion_view_active: false,
        side_panel_mode: FsSidePanelMode::ClickToShow,
        left_panel_open: crate::ui_helpers::MetadataPanelOpenState::Closed,
        left_panel_locked: true,
    };
    assert!(native_jump_panel_visible_from_inputs(base));
    for blocked in [
        NativeJumpPanelVisibilityInputs {
            shortcut_help_open: true,
            ..base
        },
        NativeJumpPanelVisibilityInputs {
            vst3_panel_visible: true,
            ..base
        },
        NativeJumpPanelVisibilityInputs {
            video_speed_popup_open: true,
            ..base
        },
        NativeJumpPanelVisibilityInputs {
            hover_preview_active: true,
            ..base
        },
        NativeJumpPanelVisibilityInputs {
            motion_view_active: true,
            ..base
        },
    ] {
        assert!(!native_jump_panel_visible_from_inputs(blocked));
    }
}

#[test]
fn left_panel_lock_native_f11_suspends_and_restores_without_changing_raw_lock() {
    let mut overlay = fixture();
    overlay.chrome_projection.0 = crate::ui_helpers::ViewerChromeSurface::Fullscreen;
    overlay.chrome_projection.1.info = true;
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible);
    assert!(!overlay.side_panel_reservations()[0]);
    assert!(overlay.left_panel_locked);
    overlay.chrome_projection.1.info = false;
    draw(&mut overlay);
    assert!(overlay.jump_panel_visible && overlay.side_panel_reservations()[0]);
}

#[test]
fn left_panel_lock_native_geometry_threshold_dpi_and_compact() {
    for right in [false, true] {
        for remaining in [299.0, 300.0, 301.0] {
            for ppp in [1.0, 1.25, 1.5] {
                let width = 320.0 + if right { 430.0 } else { 0.0 } + remaining;
                let mut layout = VideoVisualLayout::from(false);
                layout.side_panels_reserved = [true, right];
                layout.pixels_per_point = ppp;
                let target =
                    compute_video_visual_target_rect((width * ppp).ceil() as u32, 900, layout);
                let expected = if remaining >= 300.0 { 320.0 } else { 0.0 };
                assert!((target.x - expected * ppp).abs() < 0.01);
                let reserved = video_side_panel_reserved_points(layout, width);
                assert_eq!(reserved.left, expected);
                assert_eq!(reserved.right, if right { 430.0 } else { 0.0 });
                layout.compact = true;
                let compact =
                    compute_video_visual_target_rect((width * ppp).ceil() as u32, 900, layout);
                assert!((compact.x - target.x - target.width * 0.5).abs() < 0.01);
                assert_eq!(compact.width, target.width * 0.5);
            }
        }
    }
}

#[test]
fn left_panel_lock_native_fixed_touch_open_does_not_consume_escape_or_tap() {
    let mut overlay = fixture();
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle;
    assert_eq!(
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::Closed
    );
    assert!(
        reduce_native_click_side_panel_escape(
            overlay.side_panel_mode,
            false,
            false,
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed
        )
        .is_none()
    );
    assert!(!native_touch_panel_tap_dismisses_visible_panels(
        false,
        crate::video::native_touch::NativeVideoTouchCommand::ToggleChrome,
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::Closed,
    ));
    overlay.reset_side_panel_session();
    assert!(overlay.left_panel_locked);
}

#[test]
fn left_panel_lock_native_opposite_mouse_callout_remains_reachable() {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    overlay.left_panel_locked = false;
    overlay.adopt_side_panel_frame(overlay.width);
    overlay.pointer_pos = Some(egui::pos2(1.0, 300.0));
    assert!(overlay.side_panel_callout_visibility().0);
    overlay.left_panel_locked = true;
    overlay.adopt_side_panel_frame(overlay.width);
    assert!(!overlay.side_panel_callout_visibility().0);
    overlay.info_panel_locked = false;
    overlay.adopt_side_panel_frame(overlay.width);
    overlay.pointer_pos = Some(egui::pos2(1279.0, 300.0));
    assert!(overlay.side_panel_callout_visibility().1);
}

#[test]
fn left_panel_lock_native_tile_and_navigation_hide_input_but_keep_reservation() {
    let mut overlay = fixture();
    for _ in 0..3 {
        draw(&mut overlay);
    }
    overlay.tile_overlay = Some(NativeOverlayTileOverlay::preparing());
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible && overlay.side_panel_reservations()[0]);
    assert!(!overlay.pointer_over_scroll_panel(egui::pos2(100.0, 200.0)));
    overlay.tile_overlay = None;
    overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
        file_name: "next.mp4".to_owned(),
        subtitle: String::new(),
        thumbnail: None,
    });
    draw(&mut overlay);
    assert!(!overlay.jump_panel_visible && overlay.side_panel_reservations()[0]);
    assert!(!overlay.pointer_over_scroll_panel(egui::pos2(100.0, 200.0)));
}

#[test]
fn left_panel_lock_native_strip_reach_geometry_matches_mouse_touch_and_hud() {
    let mut overlay = strip_fixture();
    let height = overlay.side_panel_reach_height();
    assert!(height < 720.0);
    overlay.pointer_pos = Some(egui::pos2(1.0, height * 0.5));
    assert!(overlay.side_panel_callout_visibility().0);
    overlay.pointer_pos = Some(egui::pos2(1.0, height + 5.0));
    assert!(!overlay.side_panel_callout_visibility().0);
    let bars = native_panel_callout_hud_rects(1280.0, height, true, true, false);
    let handles = native_touch_panel_handle_hud_rects(
        1280.0,
        height,
        0.0,
        NativeTouchPanelHandleInputs {
            chrome_latched: true,
            blocked: false,
            left_panel_open: false,
            right_panel_open: false,
            right_panel_available: true,
        },
    );
    for rect in bars.into_iter().chain(handles).flatten() {
        assert!(rect.bottom() <= height);
    }
}

fn snapshot(name: &str, width: f32, right: bool) {
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(width, 720.0))
        .build_ui(move |ui| {
            let reserve = crate::ui_helpers::side_panel_reserve(width, 320.0, 430.0, [true, right]);
            let full = ui.max_rect();
            ui.painter().rect_filled(full, 0.0, egui::Color32::BLACK);
            ui.painter().rect_filled(
                reserve.media_rect(full).shrink(12.0),
                0.0,
                egui::Color32::from_gray(45),
            );
            if reserve.left > 0.0 {
                super::super::overlay_draw::draw_native_video_left_panel(
                    ui.ctx(),
                    720.0,
                    HUD_BOTTOM_HEIGHT,
                    0.0,
                    &[],
                    &HashMap::new(),
                    None,
                    &mut None,
                    &mut None,
                    &mut NativeVideoLeftPanelTab::Jump,
                    &crate::transcript_display::TranscriptSnapshot::default(),
                    &mut crate::transcript_panel::TranscriptPanelState::default(),
                    &mut NativeVideoAdjustmentTab::ColorTone,
                    &mut crate::creative_lut::VideoAdjustments::default(),
                    &mut crate::settings::VideoScaleFilter::OsDefault,
                    &mut 0,
                    None,
                    &mut crate::video::anime4k_policy::VideoAnime4kBudgetPreset::default(),
                    &NativeVideoAnime4kStatus::Waiting,
                    &[],
                    &[],
                    &mut Vec::new(),
                    true,
                    true,
                    true,
                    false,
                    None,
                );
            }
            if right {
                ui.painter().rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(full.right() - reserve.right, 56.0),
                        full.max - egui::vec2(0.0, HUD_BOTTOM_HEIGHT),
                    ),
                    0.0,
                    egui::Color32::from_gray(28),
                );
            }
        });
    harness.run();
    harness.snapshot(name);
}

#[test]
fn left_panel_lock_native_snapshot_left() {
    snapshot("left_panel_lock_native_left", 1280.0, false);
}
#[test]
fn left_panel_lock_native_snapshot_both() {
    snapshot("left_panel_lock_native_both", 1280.0, true);
}
#[test]
fn left_panel_lock_native_snapshot_narrow() {
    snapshot("left_panel_lock_native_narrow", 800.0, true);
}

#[test]
fn left_panel_lock_native_unlock_keeps_transient_owner_across_policy_sync() {
    for mode in [FsSidePanelMode::Hover, FsSidePanelMode::ClickToShow] {
        for touch in [false, true] {
            let mut overlay = fixture();
            overlay.side_panel_mode = mode;
            for _ in 0..3 {
                draw(&mut overlay);
            }
            let pos = egui::pos2(302.0, 74.0);
            for down in [true, false] {
                if touch {
                    overlay.push_native_touch_event(
                        crate::video::native_touch::NativeVideoTouchEvent {
                            source: crate::video::native_window::NativeVideoWindowSource::Hud,
                            pointer_id: 1148,
                            x: pos.x as i32,
                            y: pos.y as i32,
                            phase: if down {
                                crate::video::native_touch::NativeVideoTouchPhase::Start
                            } else {
                                crate::video::native_touch::NativeVideoTouchPhase::End
                            },
                            suppress_widget_primary: false,
                        },
                    );
                    assert!(
                        !overlay
                            .pending_events
                            .iter()
                            .any(|e| matches!(e, egui::Event::Touch { .. }))
                    );
                } else {
                    overlay.pointer_pos = Some(pos);
                    overlay.pending_events.push(egui::Event::PointerMoved(pos));
                    overlay.pending_events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: down,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let output = overlay.render_logical_once(false, true).unwrap();
                if !down {
                    assert_eq!(
                        output
                            .commands
                            .iter()
                            .filter(|c| matches!(c, NativeOverlayCommand::ToggleLeftPanelLock))
                            .count(),
                        1
                    );
                }
                crate::egui_output::discard_headless_output(output.full_output);
            }
            let owner = if touch {
                crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
            } else if mode == FsSidePanelMode::ClickToShow {
                crate::ui_helpers::MetadataPanelOpenState::ByPointer
            } else {
                crate::ui_helpers::MetadataPanelOpenState::Closed
            };
            assert_eq!(overlay.left_panel_open, owner);
            overlay.set_chrome_state(crate::video::NativeChromeState {
                policy: crate::video::NativeChromePolicy {
                    side_panel_mode: mode,
                    ..Default::default()
                },
                placement: crate::video::NativeVideoPlacement::DetachedViewerChild,
                generation: 1,
                detached: None,
            });
            assert_eq!(overlay.left_panel_open, owner);
            assert!(overlay.jump_panel_visible());
        }
    }
}

#[test]
fn left_panel_lock_native_frame_resolves_both_sides_before_resize_dpi_and_preview() {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    assert!(overlay.resize_dimensions(800, 600));
    assert_eq!(overlay.side_panel_reservations(), [false, true]);
    for preview in [true, false, true, false] {
        overlay.hover_preview_target_secs = preview.then_some(20.0);
        let output = overlay.render_logical_once(false, true).unwrap();
        assert_eq!(overlay.side_panel_reservations(), [false, !preview]);
        assert_eq!(output.draw_facts.right_rect.is_some(), !preview);
        assert!(output.draw_facts.left_rect.is_none());
        crate::egui_output::discard_headless_output(output.full_output);
    }
    overlay.resize_dimensions(1280, 720);
    assert_eq!(overlay.side_panel_reservations(), [true, true]);
    overlay.set_os_pixels_per_point(1.25);
    assert_eq!(overlay.side_panel_reservations(), [false, true]);
    overlay.set_os_pixels_per_point(1.0);
    assert_eq!(overlay.side_panel_reservations(), [true, true]);
    overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
        file_name: "next.mp4".into(),
        subtitle: String::new(),
        thumbnail: None,
    });
    let output = overlay.render_logical_once(false, true).unwrap();
    assert_eq!(overlay.side_panel_reservations(), [true, true]);
    assert!(output.draw_facts.left_rect.is_none() && output.draw_facts.right_rect.is_none());
    let media = overlay.video_content_rect_points(1280.0, 720.0);
    assert_eq!(media.left(), 320.0);
    assert_eq!(media.right(), 850.0);
    crate::egui_output::discard_headless_output(output.full_output);
}

#[test]
fn left_panel_lock_native_hidden_explicit_panel_still_consumes_escape() {
    let mut overlay = fixture();
    overlay.left_panel_locked = false;
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
    overlay.hover_preview_target_secs = Some(10.0);
    assert!(
        reduce_native_click_side_panel_escape(
            FsSidePanelMode::ClickToShow,
            false,
            false,
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed
        )
        .is_some()
    );
}

fn strip_fixture() -> NativeEguiOverlayState {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    overlay.left_panel_locked = false;
    overlay.bottom_hud_visible = true;
    overlay.set_seek_strip(
        Some(NativeOverlaySeekStrip {
            stamp: crate::video::seek_strip::SeekStripRenderStamp {
                session_id: crate::video::seek_strip::SeekStripSessionId(1148),
                layout_revision: crate::video::seek_strip::SeekStripLayoutRevision(1),
            },
            span: crate::video::seek_strip_layout::SeekStripSpan::Window,
            cell_aspect: None,
            center: crate::video::seek_strip::SeekStripCenter::Thumbnails { center_index: 10.0 },
            axis: NativeOverlaySeekStripAxis::Ready(Arc::new(
                crate::video::seek_strip::StripAxis::TimeGrid {
                    interval_secs: 15.0,
                    fallback_interval_secs: 15.0,
                    duration_secs: 600.0,
                },
            )),
            range_value_secs: 15.0,
            cell_count: 41,
            cells: Vec::new(),
            thumbnail_notice: None,
            wave_image: None,
            wave_notice: None,
            waveform_span_secs: 120.0,
            duration_secs: 600.0,
        }),
        crate::video::seek_strip::SeekStripMaterialAvailability::Unknown,
    );
    overlay.adopt_side_panel_frame(overlay.width);
    overlay
}

#[test]
fn left_panel_lock_native_strip_opposite_panel_opens_from_actual_mouse_and_touch() {
    for right_fixed in [true, false] {
        for touch in [false, true] {
            let mut overlay = strip_fixture();
            overlay.left_panel_locked = !right_fixed;
            overlay.info_panel_locked = right_fixed;
            if touch {
                overlay.native_touch.show_chrome();
            }
            for _ in 0..3 {
                draw(&mut overlay);
            }
            let band = overlay.side_panel_reach_band().unwrap();
            let pos = if touch {
                let handles = overlay.touch_panel_handle_rects();
                handles[usize::from(!right_fixed)]
                    .expect("opposite handle")
                    .center()
            } else {
                egui::pos2(if right_fixed { 2.0 } else { 1278.0 }, band.center().y)
            };
            overlay.pointer_pos = Some(pos);
            draw(&mut overlay);
            let mut right_requested = false;
            for down in [true, false] {
                if touch {
                    overlay.push_native_touch_event(
                        crate::video::native_touch::NativeVideoTouchEvent {
                            source: crate::video::native_window::NativeVideoWindowSource::Hud,
                            pointer_id: 42,
                            x: pos.x as i32,
                            y: pos.y as i32,
                            phase: if down {
                                crate::video::native_touch::NativeVideoTouchPhase::Start
                            } else {
                                crate::video::native_touch::NativeVideoTouchPhase::End
                            },
                            suppress_widget_primary: false,
                        },
                    );
                } else {
                    overlay.pending_events.extend([
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: down,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                }
                let output = overlay.render_logical_once(false, true).unwrap();
                right_requested |= output.commands.iter().any(|c| {
                    matches!(
                        c,
                        NativeOverlayCommand::ToggleClickInfoOpen
                            | NativeOverlayCommand::OpenTouchInfoPanel
                    )
                });
                crate::egui_output::discard_headless_output(output.full_output);
            }
            if right_fixed {
                assert!(overlay.left_panel_open.is_open());
            } else {
                assert!(right_requested);
                overlay.set_side_panel_state(
                    FsSidePanelMode::ClickToShow,
                    if touch {
                        crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
                    } else {
                        crate::ui_helpers::MetadataPanelOpenState::ByPointer
                    },
                    false,
                );
                draw(&mut overlay);
                assert!(overlay.side_panel_frame.visible[1]);
            }
        }
    }
}

#[test]
fn left_panel_lock_native_reach_band_excludes_top_bar_and_hides_short_bands() {
    for height in [80.0, 95.0, 96.0, 150.0] {
        let band = egui::Rect::from_min_size(
            egui::pos2(0.0, native_panel_top()),
            egui::vec2(800.0, height),
        );
        for rect in [
            native_panel_callout_edge_rect(800.0, band.bottom(), true),
            native_panel_callout_bar_rect(800.0, band.bottom(), true),
            native_touch_panel_handle_rect(800.0, band.bottom(), 0.0, false),
        ] {
            let fitted = native_reach_rect(rect, Some(band));
            if height < 96.0 {
                assert!(fitted.is_none());
            } else {
                assert!(band.contains_rect(fitted.unwrap()));
            }
        }
    }
}

#[test]
fn left_panel_lock_native_navigation_preview_keeps_first_and_second_frame_position() {
    for locks in [[false, true], [true, false], [true, true]] {
        let mut overlay = fixture();
        overlay.left_panel_locked = locks[0];
        overlay.info_panel_locked = locks[1];
        draw(&mut overlay);
        let before = overlay.video_content_rect_points(1280.0, 720.0);
        let texture = overlay.egui_ctx.load_texture(
            "navigation-position",
            egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        );
        let texture_id = texture.id();
        overlay.navigation_preview_texture = Some((0, texture));
        overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
            file_name: "next.mp4".into(),
            subtitle: String::new(),
            thumbnail: Some(NativeOverlayTileThumbnail {
                target_secs: 0.0,
                width: 2,
                height: 2,
                rgba: Arc::new(vec![255; 16]),
            }),
        });
        for _ in 0..2 {
            let output = overlay.render_logical_once(false, true).unwrap();
            assert_eq!(overlay.video_content_rect_points(1280.0, 720.0), before);
            let painted = output
                .full_output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Mesh(mesh) if mesh.texture_id == texture_id => Some(
                        mesh.vertices
                            .iter()
                            .fold(egui::Rect::NOTHING, |bounds, vertex| {
                                bounds.union(egui::Rect::from_min_max(vertex.pos, vertex.pos))
                            }),
                    ),
                    _ => None,
                });
            // A newly created Area may perform an invisible sizing pass. Its actual
            // renderer argument must already be correct in that very first pass.
            assert_eq!(output.draw_facts.navigation_content_rect, Some(before));
            if let Some(painted) = painted {
                let expected = navigation_preview_image_rect(before, 2, 2);
                assert!(
                    (painted.min - expected.min).length() < 1.0
                        && (painted.max - expected.max).length() < 1.0
                );
            }
            assert_eq!(overlay.side_panel_reservations(), locks);
            assert!(!overlay.side_panel_frame.visible[0]);
            assert!(output.draw_facts.left_rect.is_none());
            assert!(!overlay.pointer_over_scroll_panel(egui::pos2(100.0, 200.0)));
            crate::egui_output::discard_headless_output(output.full_output);
        }
        overlay.navigation_preview = None;
        draw(&mut overlay);
        assert_eq!(overlay.video_content_rect_points(1280.0, 720.0), before);
    }
}

#[test]
fn left_panel_lock_native_escape_ignores_scene_when_lock_is_effective() {
    let mut overlay = fixture();
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
    for preview in [false, true] {
        overlay.hover_preview_target_secs = preview.then_some(20.0);
        assert_eq!(
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed
        );
        assert!(
            reduce_native_click_side_panel_escape(
                FsSidePanelMode::ClickToShow,
                false,
                false,
                overlay.transient_left_open(),
                crate::ui_helpers::MetadataPanelOpenState::Closed
            )
            .is_none()
        );
    }
    overlay.left_panel_locked = false;
    assert_eq!(
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::ByPointer
    );
    overlay.left_panel_locked = true;
    overlay.resize_dimensions(600, 600);
    assert_eq!(
        overlay.transient_left_open(),
        crate::ui_helpers::MetadataPanelOpenState::ByPointer
    );
}

#[test]
fn left_panel_lock_native_motion_setters_refresh_reservation_before_draw() {
    for locks in [[true, false], [false, true], [true, true]] {
        for panorama in [false, true] {
            let mut overlay = fixture();
            overlay.left_panel_locked = locks[0];
            overlay.info_panel_locked = locks[1];
            draw(&mut overlay);
            let normal = overlay.video_content_rect_points(1280.0, 720.0);
            for active in [true, false] {
                if panorama {
                    overlay.set_panorama_pose(active.then_some(PanoPose::new(
                        0.0,
                        0.0,
                        1.2,
                        crate::panorama::PanoProjection::Perspective,
                    )));
                } else {
                    overlay.set_video_zoom_scale(active.then_some(2.0));
                }
                // Exercise the real overlay setter, without another logical draw.
                let reserved = overlay.side_panel_reservations();
                assert_eq!(reserved, if active { [false; 2] } else { locks });
                let mut layout = VideoVisualLayout::from(false);
                layout.side_panels_reserved = reserved;
                let target = compute_video_visual_target_rect(1280, 720, layout);
                let expected = overlay.video_content_rect_points(1280.0, 720.0);
                assert_eq!(target.x, expected.left());
                assert_eq!(target.width, expected.width());
                if !active {
                    assert_eq!(expected, normal);
                }
            }
        }
    }
}

#[test]
fn left_panel_lock_native_narrow_escape_uses_raw_right_lock_during_preview() {
    let mut overlay = fixture();
    overlay.info_panel_locked = true;
    overlay.resize_dimensions(800, 600);
    overlay.left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
    for preview in [false, true] {
        overlay.hover_preview_target_secs = preview.then_some(20.0);
        assert!(!overlay.left_lock_effective());
        let outcome = reduce_native_click_side_panel_escape(
            FsSidePanelMode::ClickToShow,
            false,
            false,
            overlay.transient_left_open(),
            crate::ui_helpers::MetadataPanelOpenState::Closed,
        )
        .expect("Esc closes transient left panel");
        assert_eq!(
            outcome.left_panel_open,
            crate::ui_helpers::MetadataPanelOpenState::Closed
        );
    }
}

#[test]
fn left_panel_lock_native_strip_reach_fixed_side_matrix() {
    for locks in [[false, false], [false, true], [true, false], [true, true]] {
        let mut overlay = strip_fixture();
        overlay.left_panel_locked = locks[0];
        overlay.info_panel_locked = locks[1];
        overlay.native_touch.show_chrome();
        let expected = if locks.iter().any(|x| *x) {
            [!locks[0], !locks[1]]
        } else {
            [false; 2]
        };
        for side in 0..2 {
            overlay.pointer_pos = Some(egui::pos2(if side == 0 { 1.0 } else { 1279.0 }, 300.0));
            for _ in 0..3 {
                draw(&mut overlay);
            }
            let reach = overlay.drawn_panel_reach;
            assert_eq!(reach.handles.map(|r| r.is_some()), expected);
            assert_eq!(reach.bars[side].is_some(), expected[side]);
            assert!(reach.bars[1 - side].is_none());
        }
    }
}

fn assert_reach_hud_matches_draw(overlay: &NativeEguiOverlayState) {
    let regions = overlay.compute_hud_regions();
    for side in 0..2 {
        let reach = overlay.drawn_panel_reach;
        let possible = native_reach_rect(
            native_panel_callout_bar_rect(
                overlay.width as f32 / overlay.pixels_per_point,
                reach.height,
                side == 0,
            ),
            reach.band,
        );
        if let Some(rect) = possible {
            let ppp = overlay.pixels_per_point;
            let claimed = regions.iter().any(|region| {
                region.left == (rect.left() * ppp).round() as i32
                    && region.top == (rect.top() * ppp).round() as i32
                    && region.right == (rect.right() * ppp).round() as i32
                    && region.bottom == (rect.bottom() * ppp).round() as i32
            });
            assert_eq!(
                claimed,
                reach.bars[side].is_some(),
                "HUD callout ownership must match the draw"
            );
        }
    }
    for rect in overlay
        .drawn_panel_reach
        .bars
        .into_iter()
        .chain(overlay.drawn_panel_reach.handles)
        .flatten()
    {
        let ppp = overlay.pixels_per_point;
        assert!(
            regions
                .iter()
                .any(|region| region.left == (rect.left() * ppp).round() as i32
                    && region.top == (rect.top() * ppp).round() as i32
                    && region.right == (rect.right() * ppp).round() as i32
                    && region.bottom == (rect.bottom() * ppp).round() as i32)
        );
    }
}

#[test]
fn left_panel_lock_native_seek_hover_keeps_drawn_reach_until_next_frame() {
    let mut overlay = fixture();
    overlay.left_panel_locked = false;
    overlay.info_panel_locked = true;
    overlay.native_touch.show_chrome();
    for _ in 0..3 {
        draw(&mut overlay);
    }
    let hit = overlay
        .egui_ctx
        .read_response(egui::Id::unique("native_video_seek_hit"))
        .expect("actual seek widget")
        .rect;
    let pos = egui::pos2(hit.left() + 1.0, hit.center().y);
    assert!(pos.x < crate::ui_helpers::PANEL_CALLOUT_HIT_PX);
    overlay.pointer_pos = Some(pos);
    overlay.pending_events.push(egui::Event::PointerMoved(pos));
    let output = overlay.render_logical_once(false, true).unwrap();
    assert!(
        overlay.hover_preview_target_secs.is_some(),
        "seek widget began preview in this draw"
    );
    assert!(overlay.drawn_panel_reach.bars[0].is_some());
    assert!(overlay.drawn_panel_reach.handles[0].is_some());
    assert_reach_hud_matches_draw(&overlay);
    crate::egui_output::discard_headless_output(output.full_output);
    let pos = egui::pos2(1.0, 300.0);
    overlay.pointer_pos = Some(pos);
    overlay.pending_events.push(egui::Event::PointerMoved(pos));
    let output = overlay.render_logical_once(false, true).unwrap();
    assert!(
        overlay.hover_preview_target_secs.is_none(),
        "seek widget ended preview in this draw"
    );
    assert_eq!(overlay.drawn_panel_reach.bars, [None; 2]);
    assert_eq!(overlay.drawn_panel_reach.handles, [None; 2]);
    assert_reach_hud_matches_draw(&overlay);
    crate::egui_output::discard_headless_output(output.full_output);
    draw(&mut overlay);
    assert!(overlay.drawn_panel_reach.bars[0].is_some());
    assert!(overlay.drawn_panel_reach.handles[0].is_some());
    assert_reach_hud_matches_draw(&overlay);
}

#[test]
fn left_panel_lock_native_early_branches_clear_drawn_reach() {
    for branch in 0..3 {
        let mut overlay = fixture();
        overlay.left_panel_locked = false;
        overlay.info_panel_locked = true;
        overlay.native_touch.show_chrome();
        overlay.pointer_pos = Some(egui::pos2(1.0, 300.0));
        for _ in 0..3 {
            draw(&mut overlay);
        }
        assert!(overlay.drawn_panel_reach.bars[0].is_some());
        match branch {
            0 => overlay.tile_overlay = Some(NativeOverlayTileOverlay::preparing()),
            1 => {
                overlay.navigation_preview = Some(NativeOverlayNavigationPreview {
                    file_name: "next.mp4".into(),
                    subtitle: String::new(),
                    thumbnail: None,
                })
            }
            _ => overlay.audio_only = true,
        }
        let output = overlay.render_logical_once(false, true).unwrap();
        assert_eq!(overlay.drawn_panel_reach.bars, [None; 2]);
        assert_eq!(overlay.drawn_panel_reach.handles, [None; 2]);
        crate::egui_output::discard_headless_output(output.full_output);
    }
}
