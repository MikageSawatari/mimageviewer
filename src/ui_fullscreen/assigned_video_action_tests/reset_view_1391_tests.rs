use super::*;
use crate::fs_exclusive_view::FsExclusiveView;

#[test]
fn reset_view_1391_egui_video_keys_assignments_repeat_and_music_gate() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    let pan = egui::vec2(20., 30.);
    app.fs_zoom = 2.;
    app.fs_pan = pan;
    app.apply_fs_canvas_click(
        FsCanvasClickAction::ResetTransform,
        &mut FsPageNavRequest::default(),
        &mut None,
        None,
    );
    let after = (app.fs_zoom, app.fs_pan);
    // egui derives repeat from its held-key state, not the raw event flag.
    public_frame(&mut app, &ctx, vec![key_event(false)]);
    let key_pair = || {
        let mut release = key_event(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        vec![key_event(false), release]
    };
    for route in [0, 1] {
        app.fs_zoom = 2.;
        app.fs_pan = pan;
        if route == 0 {
            public_frame(&mut app, &ctx, vec![key_event(true)]);
            assert_eq!((app.fs_zoom, app.fs_pan), (2., pan));
            public_frame(&mut app, &ctx, vec![key_pair()[1].clone()]);
            public_frame(&mut app, &ctx, key_pair());
        } else {
            crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                assert!(matches!(
                    app.run_assigned_action(
                        ctx,
                        press(KeyAction::FsResetView, false),
                        RingScriptPhase::DrawOwned
                    ),
                    AssignedOutcome::Fullscreen { .. }
                ));
            })
            .drop_without_applying_deltas();
        }
        assert_eq!((app.fs_zoom, app.fs_pan), after);
    }
    let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get_mut(&1) else {
        panic!("video fixture");
    };
    player.set_panorama_metadata_for_test(
        2000,
        1000,
        1,
        1,
        crate::video::display_metadata::VideoOrientation::IDENTITY,
        None,
        crate::video::spherical_metadata::VideoStereoLayout::Mono,
    );
    let mut pano = crate::panorama::PanoramaState::new(
        0.2,
        -0.1,
        crate::panorama::PanoProjection::Perspective,
    );
    pano.cycle_projection();
    pano.yaw = 1.2;
    pano.pitch = 0.4;
    pano.fov_y = 0.5;
    app.set_fs_exclusive_view(FsExclusiveView::Panorama(pano.clone()), "reset_test");
    assert!(app.is_panorama_mode_active(1));
    app.handle_panorama_drag_if_active(
        &ctx,
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 400.)),
        false,
        egui::Vec2::ZERO,
        true,
    );
    let after = app.panorama_state().unwrap().clone();
    for route in [0, 1] {
        *app.panorama_state_mut().unwrap() = pano.clone();
        if route == 0 {
            public_frame(&mut app, &ctx, key_pair());
        } else {
            crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
                app.run_assigned_action(
                    ctx,
                    press(KeyAction::FsResetView, false),
                    RingScriptPhase::DrawOwned,
                );
            })
            .drop_without_applying_deltas();
        }
        let actual = app.panorama_state().unwrap();
        assert_eq!(
            (actual.yaw, actual.pitch, actual.fov_y),
            (after.yaw, after.pitch, after.fov_y)
        );
        assert_eq!(actual.projection, pano.projection);
    }
    *app.panorama_state_mut().unwrap() = pano.clone();
    // Exercise the music admission before the visual state could be changed.
    app.video_audio_mode = Some(1);
    assert!(!app.assigned_egui_video_owner_allowed(&ctx, 1, KeyAction::FsResetView, false));
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    assert_eq!(app.panorama_state().unwrap().yaw, pano.yaw);
}

#[test]
fn reset_view_1391_egui_video_normalize_modal_blocks_until_provisional_gain() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    let player = app.fs_video_player(1).unwrap();
    let path = player.path().clone();
    let stream_index = player.applied_audio_stream_index().unwrap();
    app.playback_preparation = Some(prep::PlaybackPreparation {
        owner_context_id: app.projected_viewer_context_id_for_test(),
        fs_idx: 1,
        file_path: path,
        stream_index,
        resume_owed: false,
        step: prep::PreparationStep::Normalize(prep::NormalizeScan {
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            progress: std::sync::Arc::new(
                crate::video::normalize_scanner::NormalizeScanProgress::default(),
            ),
            rx: std::sync::mpsc::channel().1,
            target_lufs_milli: -14_000,
            provisional_result: None,
            _join: Some(std::thread::spawn(|| {})),
        }),
    });
    let before = (2., egui::vec2(30., 20.));
    let reset = (1., egui::Vec2::ZERO);
    for provisional_applied in [false, true] {
        app.playback_preparation
            .as_mut()
            .unwrap()
            .normalize_mut()
            .unwrap()
            .provisional_result = (provisional_applied).then(prep::test_provisional_result);
        assert_eq!(app.preparation_blocks_input(1), !provisional_applied);

        (app.fs_zoom, app.fs_pan) = before;
        let mut release = key_event(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        crate::test_ui::run_1212_pass(&ctx, public_raw(vec![key_event(false), release]), |ctx| {
            app.handle_fs_key_input(ctx, 1, false);
            let unconsumed = ctx.input(|input| {
                input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::F16,
                            pressed: true,
                            ..
                        }
                    )
                })
            });
            assert_eq!(unconsumed, !provisional_applied);
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
        let expected = if provisional_applied { reset } else { before };
        assert_eq!((app.fs_zoom, app.fs_pan), expected);

        (app.fs_zoom, app.fs_pan) = before;
        crate::test_ui::run_1212_pass(&ctx, public_raw(vec![]), |ctx| {
            let outcome = app.run_assigned_action(
                ctx,
                press(KeyAction::FsResetView, false),
                RingScriptPhase::DrawOwned,
            );
            if provisional_applied {
                assert!(matches!(outcome, AssignedOutcome::Fullscreen { .. }));
            } else {
                assert!(matches!(outcome, AssignedOutcome::Rejected(_)));
            }
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
        assert_eq!((app.fs_zoom, app.fs_pan), expected);
    }
}

#[test]
fn reset_view_1391_egui_video_text_ime_and_modal_reject() {
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase};
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    app.fs_zoom = 2.;
    app.fs_pan = egui::vec2(30., 20.);
    let before = (app.fs_zoom, app.fs_pan);
    for phase in [
        Some(TextInputPhase::Focused),
        Some(TextInputPhase::ImeComposing),
        None,
    ] {
        let mut release = key_event(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        crate::test_ui::run_1212_pass(&ctx, public_raw(vec![key_event(false), release]), |ctx| {
            app.show_preferences = phase.is_none();
            crate::keyboard_input::cache_keyboard_owner(
                ctx,
                match phase {
                    Some(phase) => KeyboardOwner::TextInput {
                        viewport: ctx.viewport_id(),
                        widget_id: egui::Id::unique("reset-view-text"),
                        phase,
                    },
                    None => KeyboardOwner::Modal,
                },
            );
            app.handle_fs_key_input(ctx, 1, false);
            assert!(ctx.input(|input| input.events.iter().any(|event| matches!(
                event,
                egui::Event::Key {
                    key: egui::Key::F16,
                    pressed: true,
                    ..
                }
            ))));
            assert_eq!((app.fs_zoom, app.fs_pan), before);
            assert!(matches!(
                app.run_assigned_action(
                    ctx,
                    press(KeyAction::FsResetView, false),
                    RingScriptPhase::DrawOwned
                ),
                AssignedOutcome::Rejected(_)
            ));
            assert_eq!((app.fs_zoom, app.fs_pan), before);
            app.show_preferences = false;
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn reset_view_1391_egui_video_menu_admission_matches_panorama() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    for context_menu in [false, true] {
        let mut admissions = Vec::new();
        for action in [KeyAction::FsPanorama, KeyAction::FsResetView] {
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[FsCommon]\n{} = F16\n",
                action.ini_name(),
            ));
            let mut release = key_event(false);
            if let egui::Event::Key { pressed, .. } = &mut release {
                *pressed = false;
            }
            app.fs_zoom = 2.;
            app.fs_pan = egui::vec2(30., 20.);
            crate::test_ui::run_1212_pass(
                &ctx,
                public_raw(vec![key_event(false), release]),
                |ctx| {
                    app.fs_context_menu_idx = context_menu.then_some(1);
                    app.fit_popup_open = !context_menu;
                    app.handle_fs_key_input(ctx, 1, false);
                    let key_accepted = !ctx.input(|input| {
                        input.events.iter().any(|event| {
                            matches!(
                                event,
                                egui::Event::Key {
                                    key: egui::Key::F16,
                                    pressed: true,
                                    ..
                                }
                            )
                        })
                    });
                    if action == KeyAction::FsResetView {
                        assert_eq!(app.fs_zoom, if key_accepted { 1. } else { 2. });
                    }
                    app.fs_zoom = 2.;
                    app.fs_pan = egui::vec2(30., 20.);
                    assert_eq!(app.fs_context_menu_idx, context_menu.then_some(1));
                    assert_eq!(app.fit_popup_open, !context_menu);
                    let assigned_accepted = matches!(
                        app.run_assigned_action(
                            ctx,
                            press(action, false),
                            RingScriptPhase::DrawOwned
                        ),
                        AssignedOutcome::Fullscreen { .. }
                    );
                    if action == KeyAction::FsResetView {
                        assert_eq!(app.fs_zoom, if assigned_accepted { 1. } else { 2. });
                    }
                    admissions.push((key_accepted, assigned_accepted));
                    app.fs_context_menu_idx = None;
                    app.fit_popup_open = false;
                    app.set_fs_exclusive_view(FsExclusiveView::None, "reset_test");
                    app.video_zoom_state = None;
                },
            )
            .drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
        assert_eq!(admissions[0], admissions[1], "context_menu={context_menu}");
        assert_eq!(admissions[1], (true, !context_menu));
    }
}

#[test]
fn reset_view_1391_egui_video_drag_rejects_key_and_assignment_until_release() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let action = KeyAction::FsResetView;
    let mut app = public_fixture(&ctx, action, 0);
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    app.native_video_in_window_active = false;
    app.fs_focus_regained_at = None;
    app.settings.fullscreen_bound_drag_pan = false;
    assert!(!app.native_video_assigned_surface(1));
    assert!(!app.is_panorama_mode_active(1));
    let target = app.fullscreen_viewport_id();
    assert_eq!(app.fs_page_scroll_destination_viewport(), target);

    let key_pair = || {
        let mut release = key_event(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        vec![key_event(false), release]
    };
    let start = egui::pos2(300., 180.);
    let end = start + egui::vec2(60., 25.);
    let later = end + egui::vec2(35., 20.);
    let button = |pressed, pos| public_pointer(egui::PointerButton::Primary, pressed, pos);
    let frame = |app: &mut App,
                 events: Vec<egui::Event>,
                 key_accepted: Option<bool>,
                 assigned_accepted: Option<bool>| {
        let mut raw = public_raw(events);
        raw.viewport_id = target;
        raw.viewports.insert(
            target,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                focused: Some(true),
                inner_rect: raw.screen_rect,
                ..Default::default()
            },
        );
        crate::test_ui::run_1212_ui(&ctx, raw, |ui| {
            let ctx = ui.ctx().clone();
            let key_action = app.handle_fs_key_input(&ctx, 1, false);
            assert!(!key_action.navigation_already_accepted());
            if let Some(accepted) = key_accepted {
                let unconsumed = ctx.input(|input| {
                    input.events.iter().any(|event| {
                        matches!(
                            event,
                            egui::Event::Key {
                                key: egui::Key::F16,
                                pressed: true,
                                ..
                            }
                        )
                    })
                });
                assert_eq!(unconsumed, !accepted);
            }
            if let Some(accepted) = assigned_accepted {
                let result =
                    app.run_assigned_action(&ctx, press(action, false), RingScriptPhase::DrawOwned);
                assert_eq!(
                    matches!(result, AssignedOutcome::Fullscreen { .. }),
                    accepted
                );
                if !accepted {
                    assert!(matches!(result, AssignedOutcome::Rejected(_)));
                }
            }
            let (result, _) = wheel_frame_tests::actual_merge(app, ui, false);
            assert!(!result.close && result.page_nav.is_none());
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    };

    for assigned_after_release in [false, true] {
        app.fs_zoom = 2.;
        app.fs_pan = egui::Vec2::ZERO;
        frame(&mut app, vec![egui::Event::PointerMoved(start)], None, None);
        frame(&mut app, vec![button(true, start)], None, None);
        frame(&mut app, vec![egui::Event::PointerMoved(end)], None, None);
        let before = (app.fs_zoom, app.fs_pan);
        assert!(app.fs_canvas_drag.pan_start().is_some());
        assert_ne!(before.1, egui::Vec2::ZERO);

        frame(&mut app, key_pair(), Some(false), Some(false));
        assert_eq!((app.fs_zoom, app.fs_pan), before);
        frame(&mut app, vec![egui::Event::PointerMoved(later)], None, None);
        let dragged = (app.fs_zoom, app.fs_pan);
        assert_ne!(dragged.1, before.1);
        assert_eq!(dragged.0, before.0);
        assert!(app.fs_canvas_drag.pan_start().is_some());

        let mut release = vec![button(false, later)];
        release.extend(key_pair());
        frame(&mut app, release, Some(false), Some(false));
        assert_eq!((app.fs_zoom, app.fs_pan), dragged);
        assert!(app.fs_canvas_drag.pan_start().is_none());

        if assigned_after_release {
            frame(&mut app, vec![], None, Some(true));
        } else {
            frame(&mut app, key_pair(), Some(true), None);
        }
        assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));
    }
}

#[test]
fn reset_view_1391_egui_existing_frame_step_wins_shared_key() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    app.keymap = crate::keymap::Keymap::from_ini_str(
        "[FsCommon]\nFsResetView = F16\n[FsVideo]\nVideoFrameStepBack = F16\n",
    );
    app.fs_zoom = 2.;
    app.fs_pan = egui::vec2(20., 30.);
    let before = (app.fs_zoom, app.fs_pan);
    let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
        public_frame(&mut app, &ctx, vec![key_event(false)]);
    });
    assert_eq!(moves, vec![(-1, 1)]);
    assert_eq!((app.fs_zoom, app.fs_pan), before);
}

#[test]
fn reset_view_1391_egui_video_middle_short_click_resets_after_release() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = public_fixture(&ctx, KeyAction::FsResetView, 0);
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    app.native_video_in_window_active = false;
    let target = app.fullscreen_viewport_id();
    assert_eq!(app.fs_page_scroll_destination_viewport(), target);
    let frame = |app: &mut App, events| {
        let mut raw = public_raw(events);
        raw.viewport_id = target;
        raw.viewports.insert(
            target,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                focused: Some(true),
                inner_rect: raw.screen_rect,
                ..Default::default()
            },
        );
        crate::test_ui::run_1212_ui(&ctx, raw, |ui| {
            let ctx = ui.ctx().clone();
            let mut action = app.handle_fs_key_input(&ctx, 1, false);
            let mut frame = FsScriptFrame::default();
            app.collect_fs_script_slot(&mut frame, action.script_slot.take(), FsScriptEntry::Key);
            let (pointer, _) = wheel_frame_tests::actual_merge(app, ui, false);
            app.collect_fs_script_slot(&mut frame, pointer.script_slot, FsScriptEntry::Pointer);
            let destination = app.page_turn_destination();
            app.finish_fs_script_frame(
                &ctx,
                destination,
                &mut frame,
                &mut action,
                &mut None,
                false,
                false,
            );
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    };
    let pos = egui::pos2(300., 200.);
    for split in [false, true] {
        app.fs_zoom = 2.;
        app.fs_pan = egui::vec2(30., 20.);
        let down = public_pointer(egui::PointerButton::Middle, true, pos);
        let up = public_pointer(egui::PointerButton::Middle, false, pos);
        if split {
            frame(&mut app, vec![egui::Event::PointerMoved(pos), down]);
            assert!(app.fs_middle_zoom_drag.is_some());
            assert_eq!((app.fs_zoom, app.fs_pan), (2., egui::vec2(30., 20.)));
            frame(&mut app, vec![up]);
        } else {
            frame(&mut app, vec![egui::Event::PointerMoved(pos), down, up]);
        }
        assert!(app.fs_middle_zoom_drag.is_none());
        assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));
    }
}

#[test]
fn reset_view_1391_egui_video_right_drag_belongs_to_the_native_owner() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    // The egui video surface takes no ring or gesture for any action. The native
    // surface runs them; its own test covers the reset by ring and by gesture.
    for action in [KeyAction::FsZoomIn, KeyAction::FsResetView] {
        let ctx = egui::Context::default();
        let mut app = public_fixture(&ctx, action, 0);
        for route in [6, 7] {
            app.fs_zoom = 2.;
            app.fs_pan = egui::vec2(30., 20.);
            public_entry(&mut app, &ctx, route);
            assert!(app.mouse_ring_flick.is_none() && app.mouse_gesture.is_none());
            assert_eq!(
                (app.fs_zoom, app.fs_pan),
                (2., egui::vec2(30., 20.)),
                "{action:?} route {route}"
            );
        }
    }
}

#[test]
fn reset_view_1391_yields_to_every_egui_video_key() {
    let _serial = crate::key_input::lock_test_input();
    let accepted = assigned_image_action_tests::assert_peers_keep_shared_press(
        FS_VIDEO_ACTIVE_SCOPES,
        &[KeyAction::FsResetView],
        &[KeyAction::FsResetView],
        |ctx, old| {
            let mut app = public_fixture(ctx, old, 0);
            seed_range_owner_regression(&mut app);
            app
        },
        |_| {},
    );
    for required in [
        KeyAction::FsPanorama,
        KeyAction::VideoPlayPause,
        KeyAction::VideoTimelineRangeNarrower,
        KeyAction::VideoTimelineRangeWider,
    ] {
        assert!(accepted.contains(required.ini_name()), "{required:?}");
    }
}

#[cfg(all(test, windows))]
use crate::app::playback_preparation as prep;
