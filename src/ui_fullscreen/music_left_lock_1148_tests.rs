#[test]
fn left_panel_lock_music_waveform_and_panel_click_matrix() {
    let _input = crate::key_input::lock_test_input();
    for video_audio in [false, true] {
        for (left, right) in [(true, false), (false, true), (true, true)] {
            for touch in [false, true] {
                let (mut app, ctx) = music_click_1211_fixture(video_audio, right);
                app.fs_info_panel.left_locked = left;
                let size = egui::vec2(1400.0, 720.0);
                for _ in 0..3 {
                    music_click_1211_frame(&mut app, &ctx, size, vec![]);
                }
                let (_, graph, _, _, _) = music_click_1211_geometry(&ctx);
                let pos = graph.min + egui::vec2(graph.width() * 0.7, 20.0);
                let before = music_click_1211_state(&app);
                music_click_1211_click(&mut app, &ctx, size, pos, touch);
                let after = music_click_1211_state(&app);
                assert_ne!(after.1, before.1);
                assert_eq!(after.0, before.0);
                for x in [
                    if left { 140.0 } else { -1.0 },
                    if right { 1200.0 } else { -1.0 },
                ] {
                    if x < 0.0 {
                        continue;
                    }
                    let before = music_click_1211_state(&app);
                    music_click_1211_click(&mut app, &ctx, size, egui::pos2(x, 200.0), touch);
                    assert_eq!(music_click_1211_state(&app), before);
                }
            }
        }
    }
}

#[test]
fn left_panel_lock_music_threshold_origin_suppression_and_video_audio() {
    for video_audio in [false, true] {
        for right in [false, true] {
            let (mut app, _) = music_click_1211_fixture(video_audio, right);
            app.fs_info_panel.left_locked = true;
            for remainder in [299.0, 300.0, 301.0] {
                let width = 292.0 + if right { 430.0 } else { 0.0 } + remainder;
                let full =
                    egui::Rect::from_min_size(egui::pos2(37.0, 51.0), egui::vec2(width, 720.0));
                let reserve = app.music_side_panel_reserve(full, 0);
                assert_eq!(reserve.left, if remainder >= 300.0 { 292.0 } else { 0.0 });
                assert_eq!(reserve.right, if right { 430.0 } else { 0.0 });
                assert_eq!(reserve.media_rect(full).left(), full.left() + reserve.left);
            }
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.settings.fullscreen_chrome_suppression.info = true;
            assert_eq!(
                app.music_side_panel_reserve(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 720.0)),
                    0
                ),
                crate::ui_helpers::SidePanelReserve::default()
            );
            assert!(app.fs_info_panel.left_locked);
        }
    }
}

#[test]
fn left_panel_lock_music_modal_hides_panels_and_preserves_width() {
    let (app, _) = music_click_1211_fixture(false, true);
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 720.0));
    let before = app.music_side_panel_reserve(full, 0);
    let state = MusicViewFrameUiState::from_panel_inputs(
        crate::settings::FsSidePanelMode::ClickToShow,
        false,
        false,
        crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle,
        crate::ui_helpers::MetadataPanelOpenState::Closed,
        true,
        true,
        true,
    );
    assert!(!state.left_panel_visible && !state.right_panel_visible);
    assert!(state.blocks_cursor_auto_hide());
    assert_eq!(app.music_side_panel_reserve(full, 0), before);
}

#[test]
fn left_panel_lock_music_error_has_no_reservation() {
    let (mut app, _) = music_click_1211_fixture(false, true);
    app.fs_info_panel.left_locked = true;
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
        player.set_error_for_test("decode failed".to_owned());
    }
    assert_eq!(
        app.music_side_panel_reserve(
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 720.0)),
            0
        ),
        crate::ui_helpers::SidePanelReserve::default()
    );
    assert!(app.fs_info_panel.left_locked && app.fs_info_panel.locked);
}

#[test]
fn left_panel_lock_music_unlock_preserves_hover_and_touch() {
    let _input = crate::key_input::lock_test_input();
    for mode in [
        crate::settings::FsSidePanelMode::Hover,
        crate::settings::FsSidePanelMode::ClickToShow,
    ] {
        for touch in [false, true] {
            let (mut app, ctx) = music_click_1211_fixture(false, false);
            app.fs_info_panel.left_locked = true;
            app.settings.fullscreen_side_panel_mode = mode;
            // Emulate file-change reset; the pointer has not passed through the edge.
            app.music_left_panel_active = false;
            app.music_left_panel_open = crate::ui_helpers::MetadataPanelOpenState::Closed;
            let size = egui::vec2(1400.0, 720.0);
            for _ in 0..3 {
                music_click_1211_frame(&mut app, &ctx, size, vec![]);
            }
            music_click_1211_click(
                &mut app,
                &ctx,
                size,
                egui::pos2(274.0, MUSIC_TOP_BAR_HEIGHT + 18.0),
                touch,
            );
            assert!(!app.fs_info_panel.left_locked, "touch={touch}, mode={mode:?}: unlock");
            assert_eq!(
                app.music_left_panel_open,
                if touch {
                    crate::ui_helpers::MetadataPanelOpenState::ByTouchHandle
                } else if mode == crate::settings::FsSidePanelMode::ClickToShow {
                    crate::ui_helpers::MetadataPanelOpenState::ByPointer
                } else {
                    crate::ui_helpers::MetadataPanelOpenState::Closed
                },
                "touch={touch}, mode={mode:?}: unlock must preserve its input owner"
            );
            if !touch && mode == crate::settings::FsSidePanelMode::Hover {
                assert!(app.music_left_panel_active, "touch={touch}, mode={mode:?}: hover retention");
            }
        }
    }
}

#[test]
fn left_panel_lock_music_real_modal_retains_geometry_and_hides_panels() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, true);
    app.fs_info_panel.left_locked = true;
    let size = egui::vec2(1400.0, 720.0);
    for _ in 0..3 {
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
    }
    let before = music_click_1211_geometry(&ctx).0;
    app.music_bookmark_title_edit = Some(crate::video::native_presenter::NativeBookmarkTitleEdit {
        id: 1,
        title: "bookmark".to_owned(),
        request_focus: true,
    });
    let probe = music_click_1211_frame(&mut app, &ctx, size, vec![]);
    assert_eq!(music_click_1211_geometry(&ctx).0, before);
    assert!(probe.panel.is_none());
    assert!(app.fs_info_panel.left_locked && app.fs_info_panel.locked);
}

#[test]
fn left_panel_lock_music_normal_wheel_keeps_assigned_action() {
    let _input = crate::key_input::lock_test_input();
    for right in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, right);
        app.fs_info_panel.left_locked = true;
        let size = egui::vec2(1400.0, 720.0);
        music_click_1211_frame(&mut app, &ctx, size, vec![]);
        let before = music_click_1211_state(&app);
        let volume = app.settings.video_volume;
        music_click_1211_frame(
            &mut app,
            &ctx,
            size,
            vec![
                egui::Event::PointerMoved(egui::pos2(700.0, 150.0)),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -120.0),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                },
            ],
        );
        assert!(app.settings.video_volume < volume);
        assert_eq!(music_click_1211_state(&app), before);
    }
}

#[test]
fn left_panel_lock_music_video_audio_vst_roundtrip_keeps_lock() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(true, true);
    app.fs_info_panel.left_locked = true;
    let size = egui::vec2(1400.0, 720.0);
    music_click_1211_frame(&mut app, &ctx, size, vec![]);
    let before = app.music_side_panel_reserve(egui::Rect::from_min_size(egui::Pos2::ZERO, size), 0);
    app.video_audio_vst = Some(crate::app::VideoAudioVstState {
        fs_idx: 0,
        phase: crate::app::VideoAudioVstPhase::Opening,
    });
    assert!(!app.fs_music_view_active(0));
    assert!(app.fs_info_panel.left_locked && app.fs_info_panel.locked);
    app.video_audio_vst = None;
    assert!(app.fs_music_view_active(0));
    music_click_1211_frame(&mut app, &ctx, size, vec![]);
    assert_eq!(
        app.music_side_panel_reserve(egui::Rect::from_min_size(egui::Pos2::ZERO, size), 0),
        before
    );
}

#[test]
fn left_panel_lock_music_decode_error_draws_at_full_viewport_center() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, true);
    app.fs_info_panel.left_locked = true;
    if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
        player.set_error_for_test("decode failed".to_owned());
    }
    let size = egui::vec2(800.0, 600.0);
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
    assert_eq!(app.fullscreen_media_rect(full, 0, false), full);
    let output = ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(full),
            ..Default::default()
        },
        |ctx| {
            ctx.root_ui(|root| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(root, |ui| {
                        let _ = app.draw_fs_music_view(
                            ui,
                            ctx,
                            full,
                            0,
                            false,
                            MusicOverflowFrameInput::default(),
                            false,
                        );
                    });
            });
        },
    );
    let text = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text().contains("decode failed") => Some(text),
            _ => None,
        })
        .expect("actual decode error text");
    let center = text.pos + text.galley.size() * 0.5;
    assert!((center - full.center()).length() < 1.0);
    crate::egui_output::discard_headless_output(output);
}

#[test]
fn left_panel_lock_music_right_handle_and_hover_fit_central_gutter() {
    let _input = crate::key_input::lock_test_input();
    for width in [800.0, 1280.0] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        app.fs_info_panel.left_locked = true;
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::Hover;
        let observed_id = music_touch_observed_id(&ctx);
        ctx.data_mut(|d| d.insert_temp(observed_id, true));
        let size = egui::vec2(width, 720.0);
        for _ in 0..3 {
            music_click_1211_frame(&mut app, &ctx, size, vec![]);
        }
        let central = app
            .music_side_panel_reserve(egui::Rect::from_min_size(egui::Pos2::ZERO, size), 0)
            .media_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
        let margin = music_visualization_side_margin(central.width());
        let viewport = ctx.viewport_id();
        let rect = ctx.memory(|m| {
            m.area_rect(egui::Id::unique((
                "music_touch_panel_handle",
                viewport,
                crate::ui_helpers::PanelEdge::Right,
            )))
        });
        if margin < MUSIC_TOUCH_PANEL_HANDLE_MIN_WIDTH_PT {
            assert!(rect.is_none());
        } else {
            let rect = rect.expect("actual right touch handle");
            // The egui Area rounds its origin and size to its own grids (under one point).
            assert!((rect.right() - width).abs() < 1.0);
            assert!(rect.width() < margin + 1.0);
        }
        if width == 800.0 {
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                vec![egui::Event::PointerMoved(egui::pos2(770.0, 200.0))],
            );
            assert!(!app.music_right_panel_active);
            music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                vec![egui::Event::PointerMoved(egui::pos2(799.0, 200.0))],
            );
            assert!(app.music_right_panel_active);
        }
    }
}

#[test]
fn left_panel_lock_music_vst_settings_do_not_drop_the_right_reservation() {
    for video_audio in [false, true] {
        let (mut app, _) = music_click_1211_fixture(video_audio, true);
        let full = egui::Rect::from_min_size(egui::pos2(13.0, 29.0), egui::vec2(1280.0, 720.0));
        for compact in [false, true] {
            app.settings.vst3_enabled = compact;
            app.settings.vst3_gui_visible = compact;
            app.settings.vst3_video_compact = compact;
            // The full-viewport music view never shrinks for the VST video layout.
            assert_eq!(app.music_side_panel_reserve(full, 0).right, 430.0);
            app.analysis_mode = true;
            assert_eq!(app.music_side_panel_reserve(full, 0).right, 0.0);
            app.analysis_mode = false;
        }
        if video_audio {
            app.video_audio_vst = Some(crate::app::VideoAudioVstState {
                fs_idx: 0,
                phase: crate::app::VideoAudioVstPhase::Opening,
            });
            assert!(!app.fs_music_view_active(0));
            assert_eq!(app.music_side_panel_reserve(full, 0).right, 0.0);
        }
    }
}

#[test]
fn left_panel_lock_music_shared_rect_preserves_legacy_vertical_geometry() {
    for video_audio in [false, true] {
        let (mut app, _) = music_click_1211_fixture(video_audio, true);
        let full = egui::Rect::from_min_size(egui::pos2(13.0, 29.0), egui::vec2(1280.0, 720.0));
        let mut seek = StillSeekGeometry::bar_only();
        seek.top_reserved_height = 61.0;
        seek.reserved_height = 43.0;
        seek.bottom_gap = 7.0;
        let expected = if video_audio {
            full
        } else {
            seek.media_rect(full, 0.0)
        };
        let actual = app.fullscreen_media_rect_with_geometry(full, 0, video_audio, seek);
        assert_eq!(actual.top(), expected.top());
        assert_eq!(actual.bottom(), expected.bottom());
        assert_eq!(actual.right(), full.right() - 430.0);
    }
}

#[test]
fn left_panel_lock_non_music_shared_geometry_keeps_existing_bar_and_right_band() {
    let (mut app, _) = music_click_1211_fixture(false, true);
    app.items[0] = GridItem::Image(PathBuf::from("still.png"));
    let full = egui::Rect::from_min_size(egui::pos2(13.0, 29.0), egui::vec2(1280.0, 720.0));
    let mut seek = StillSeekGeometry::bar_only();
    seek.top_reserved_height = 61.0;
    seek.reserved_height = 43.0;
    seek.bottom_gap = 7.0;
    let right = metadata_panel_rect_with_seek_height(full, seek.total_height).width();
    assert_eq!(
        app.fullscreen_media_rect_with_geometry(full, 0, false, seek),
        seek.media_rect(full, right)
    );
}

/// Observed on a real machine (sub PC, 2026-12-23): in the audio mode of a video the
/// lock icon closed, but the panel left with the pointer and the waveform kept its width.
#[test]
fn left_panel_lock_music_video_audio_right_lock_survives_pointer_leave_and_mode_roundtrip() {
    let _input = crate::key_input::lock_test_input();
    for video_audio in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(video_audio, false);
        app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::Hover;
        let size = egui::vec2(1400.0, 720.0);
        let center = egui::pos2(500.0, 360.0);
        let move_to = |pos| vec![egui::Event::PointerMoved(pos)];
        for _ in 0..3 {
            music_click_1211_frame(&mut app, &ctx, size, move_to(center));
        }
        let unlocked = music_click_1211_geometry(&ctx).0.width();
        let mut hovered = None;
        for _ in 0..3 {
            hovered = music_click_1211_frame(
                &mut app,
                &ctx,
                size,
                move_to(egui::pos2(size.x - 2.0, 300.0)),
            )
            .panel;
        }
        let panel = hovered.expect("hovering the edge shows the information panel");
        // The lock sits at the right end of the panel title bar.
        let lock = panel.right_top() + egui::vec2(-16.0, 14.0);
        music_click_1211_frame(&mut app, &ctx, size, move_to(lock));
        music_click_1211_click(&mut app, &ctx, size, lock, false);
        assert!(app.fs_info_panel.locked);
        let assert_pinned = |app: &mut App| {
            let mut probe = None;
            for _ in 0..3 {
                probe = Some(music_click_1211_frame(app, &ctx, size, move_to(center)));
            }
            assert!(probe.unwrap().panel.is_some());
            assert!(music_click_1211_geometry(&ctx).0.width() < unlocked - 300.0);
        };
        assert_pinned(&mut app);
        if video_audio {
            app.video_audio_mode = None;
            assert!(!app.fs_music_view_active(0) && app.fs_info_panel.locked);
            app.video_audio_mode = Some(0);
            assert_pinned(&mut app);
        }
    }
}

// Inspect the completed paint output, never last-pass widget responses.
fn notice_shape_matches(shape: &egui::Shape, predicate: &dyn Fn(&egui::Shape) -> bool) -> bool {
    predicate(shape) || matches!(shape, egui::Shape::Vec(shapes) if shapes.iter().any(|s| notice_shape_matches(s, predicate)))
}

#[test]
fn left_panel_lock_music_passive_notices_paint_above_panel() {
    let _input = crate::key_input::lock_test_input();
    for (left, right) in [(true, false), (false, true), (false, false)] {
        let (mut app, ctx) = music_click_1211_fixture(false, right);
        app.fs_info_panel.left_locked = left;
        app.music_left_panel_open = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
        app.settings.fullscreen_boundary_notice_visible = true;
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(807.0, 840.0));
        let mut flick = crate::ring_shortcut::MouseFlickState::new(
            crate::ring_shortcut::RightDragOwner::Root,
            crate::ring_shortcut::RingShortcutContext::VideoFullscreen,
            std::time::Instant::now(), full.center(),
        );
        flick.armed = true;
        app.mouse_ring_flick = Some(flick);
        app.settings.ring_shortcuts.set_right_drag_mode(
            crate::ring_shortcut::RightDragContext::VideoFullscreen,
            crate::ring_shortcut::RightDragMode::RingShortcut,
        );
        app.settings.ring_shortcuts.mouse_ring_help_visible = true;
        for pass in 0..3 {
            app.fs_boundary_hint = Some(FsBoundaryHint::Edge {
                scope: FsBoundaryEdgeScope::Page, at_end: true, at: std::time::Instant::now(),
            });
            let output = ctx.run_pass(egui::RawInput { screen_rect: Some(full), ..Default::default() }, |ctx| {
                ctx.root_ui(|root| {
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
                        let _ = app.draw_fs_music_view(ui, ctx, full, 0, false, MusicOverflowFrameInput::default(), false);
                        app.draw_viewer_shared_overlays(ui, full, ctx, FsProgressStyle::Standard, &mut FsProgressLine::Empty, None);
                        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("music_passive_viewer_overlays"));
                        ctx.graphics(|g| {
                            let shapes = g.get(layer).expect("passive layer");
                            assert!(shapes.all_entries().any(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "末尾です"))));
                            assert!(shapes.all_entries().any(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Path(_) | egui::Shape::Circle(_) | egui::Shape::Mesh(_)))), "ring guide uses the same layer");
                        });
                    });
                });
            });
            let panel = output.shapes.iter().position(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgba_premultiplied(16, 16, 20, 235))));
            let hint = output.shapes.iter().position(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "末尾です")));
            // The first pass may only size an Area.
            if pass == 2 {
                let panel = panel.expect("actual left panel");
                assert!(hint.expect("boundary hint") > panel);
                let ring = output.shapes.iter().position(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Path(p) if p.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 118))))
                    .expect("actual ring guide segment");
                assert!(ring > panel);
            }
            crate::egui_output::discard_headless_output(output);
        }
    }
}

#[test]
fn left_panel_lock_still_shared_notices_keep_original_layer() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, false);
    app.items[0] = GridItem::Image(app.tmp.path().join("still.png"));
    app.fs_cache.remove(&0);
    assert!(!app.fs_music_view_active(0));
    app.settings.fullscreen_boundary_notice_visible = true;
    app.fs_boundary_hint = Some(FsBoundaryHint::Edge {
        scope: FsBoundaryEdgeScope::Page, at_end: true, at: std::time::Instant::now(),
    });
    let output = ctx.run_pass(egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(807.0, 840.0))), ..Default::default() }, |ctx| ctx.root_ui(|root| {
        egui::CentralPanel::default().show(root, |ui| {
            let full = ui.max_rect();
            let _ = app.draw_adjustment_panel_with_presentation(
                ui, egui::Rect::from_min_size(full.min, egui::vec2(292.0, 600.0)),
                Some((320, 240)), FsFrontPointerFrameInput::default(),
                crate::ui_helpers::LeftPanelPresentation::Locked,
            );
            app.draw_viewer_shared_overlays(ui, full, ctx, FsProgressStyle::Standard, &mut FsProgressLine::Empty, None);
            ctx.graphics(|g| assert!(g.get(ui.layer_id()).unwrap().all_entries().any(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "末尾です")))));
        });
    }));
    let background = output.shapes.iter().position(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgba_unmultiplied(20, 20, 20, 230))).unwrap();
    let hint = output.shapes.iter().position(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == "末尾です"))).unwrap();
    assert!(hint > background);
    crate::egui_output::discard_headless_output(output);
}

#[test]
fn left_panel_lock_music_gamepad_and_gesture_guides_use_passive_layer() {
    let _input = crate::key_input::lock_test_input();
    for gesture in [false, true] {
        let (mut app, ctx) = music_click_1211_fixture(false, false);
        app.fs_info_panel.left_locked = true;
        let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(807.0, 840.0));
        if gesture {
            let mut state = crate::ring_shortcut::MouseGestureState::new(
                crate::ring_shortcut::RightDragOwner::Root,
                crate::ring_shortcut::RightDragContext::VideoFullscreen,
                std::time::Instant::now(), full.center(),
            );
            state.armed = true;
            app.mouse_gesture = Some(state);
            app.settings.ring_shortcuts.set_right_drag_mode(
                crate::ring_shortcut::RightDragContext::VideoFullscreen,
                crate::ring_shortcut::RightDragMode::MouseGesture,
            );
            app.settings.ring_shortcuts.mouse_gesture_help_visible = true;
        } else {
            app.settings.gamepad_enabled = true;
            app.gamepad.state.set_button_down(crate::gamepad::PadButton::West, true, std::time::Instant::now());
        }
        for pass in 0..3 {
            let output = ctx.run_pass(egui::RawInput { screen_rect: Some(full), ..Default::default() }, |ctx| {
                if !gesture { let _ = app.dispatch_neutral_gamepad_poll_for_test(ctx); }
                ctx.root_ui(|root| {
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
                        let _ = app.draw_fs_music_view(ui, ctx, full, 0, false, MusicOverflowFrameInput::default(), false);
                        app.draw_viewer_shared_overlays(ui, full, ctx, FsProgressStyle::Standard, &mut FsProgressLine::Empty, None);
                        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("music_passive_viewer_overlays"));
                        ctx.graphics(|g| assert!(g.get(layer).unwrap().all_entries().any(|s| notice_shape_matches(&s.shape, &|s| {
                            if gesture { matches!(s, egui::Shape::Text(t) if t.galley.text().starts_with("マウスジェスチャ")) }
                            else { matches!(s, egui::Shape::Path(p) if p.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 118)) }
                        }))));
                    });
                });
            });
            if pass == 2 {
                let panel = output.shapes.iter().position(|s| notice_shape_matches(&s.shape, &|s| matches!(s, egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgba_premultiplied(16, 16, 20, 235)))).unwrap();
                let guide = output.shapes.iter().position(|s| notice_shape_matches(&s.shape, &|s| {
                    if gesture { matches!(s, egui::Shape::Text(t) if t.galley.text().starts_with("マウスジェスチャ")) }
                    else { matches!(s, egui::Shape::Path(p) if p.fill == egui::Color32::from_rgba_unmultiplied(0, 0, 0, 118)) }
                })).unwrap();
                assert!(guide > panel);
            }
            crate::egui_output::discard_headless_output(output);
        }
    }
}

#[test]
fn left_panel_lock_music_normalize_actual_view_uses_content_center() {
    let _input = crate::key_input::lock_test_input();
    let (mut app, ctx) = music_click_1211_fixture(false, false);
    app.fs_info_panel.left_locked = true;
    let path = if let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&0) {
        player.set_opened_audio_stream_for_test(1, 0);
        player.path().to_path_buf()
    } else { panic!("fixture player"); };
    app.playback_preparation = Some(prep::PlaybackPreparation {
owner_context_id: crate::app::ViewerContextId::for_test(0),
fs_idx: 0,
file_path: path,
stream_index: 1,
resume_owed: false,
step: prep::PreparationStep::Normalize(prep::NormalizeScan {
cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
progress: std::sync::Arc::new(crate::video::normalize_scanner::NormalizeScanProgress::default()),
rx: std::sync::mpsc::channel().1,
target_lufs_milli: -14_000,
provisional_result: None,
_join: Some(std::thread::spawn(|| {})),
}),
});
    assert!(app.music_normalize_modal_active(0));
    let full = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(807.0, 840.0));
    for pass in 0..3 {
        let output = ctx.run_pass(egui::RawInput { screen_rect: Some(full), ..Default::default() }, |ctx| ctx.root_ui(|root| {
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(root, |ui| {
                let _ = app.draw_fs_music_view(ui, ctx, full, 0, false, MusicOverflowFrameInput::default(), false);
            });
        }));
        if pass == 2 {
            let content = app.music_side_panel_reserve(full, 0).media_rect(full);
            let rect = output.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.fill == egui::Color32::from_rgba_unmultiplied(34, 34, 40, 236) => Some(r.rect), _ => None,
            }).expect("actual normalize modal");
            assert!(content.contains_rect(rect));
            assert_eq!(rect.center(), egui::pos2(content.center().x, full.center().y));
        }
        crate::egui_output::discard_headless_output(output);
    }
}

#[cfg(all(test, windows))]
use crate::app::playback_preparation as prep;
