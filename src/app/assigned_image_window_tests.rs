//! A3 physical ingress and existing detached mount/command ownership.
use super::*;
use crate::ring_shortcut::{
    MouseGestureBinding, MouseGestureDirection, RightDragCommand, RightDragContext, RightDragMode,
    RingActionId, RingDirection, RingShortcutContext,
};
use crate::ui_fullscreen::assigned_image_action_tests::ready;

fn raw(events: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        focused: true,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(600.0, 400.0),
        )),
        events,
        ..Default::default()
    }
}
fn pointer(button: egui::PointerButton, pressed: bool, pos: egui::Pos2) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}
fn render(app: &mut App, ctx: &egui::Context, events: Vec<egui::Event>) {
    ctx.set_embed_viewports(false);
    let child_events = events.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let mut raw = raw(child_events.clone());
        raw.viewport_id = viewport.ids.this;
        raw.viewports.insert(
            raw.viewport_id,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                focused: Some(true),
                ..Default::default()
            },
        );
        crate::test_ui::run_1212_ui(&ctx, raw, |ui| (viewport.viewport_ui_cb)(ui))
            .drop_without_applying_deltas();
    });
    let events = if app.fullscreen_embedded_still_active() {
        events
    } else {
        vec![]
    };
    crate::test_ui::run_1212_ui(&ctx, raw(events), |ui| app.render_fullscreen_viewport(ui))
        .drop_without_applying_deltas();
}

#[test]
fn assigned_image_real_keyboard_mouse_browser_middle_ring_gesture_and_pad_entries() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    for linked in [false, true] {
        for entry in 0..9 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, KeyAction::FsZoomIn);
            if linked {
                app.toggle_detached_viewer_mode();
                app.mark_active_detached_viewport_rendered(&ctx);
            }
            let action = RingActionId::Key(KeyAction::FsZoomIn);
            app.settings.ring_shortcuts.mouse_buttons_image.back = action.clone();
            app.settings.ring_shortcuts.mouse_buttons_image.forward = action.clone();
            app.settings.ring_shortcuts.mouse_buttons_image.middle = action.clone();
            app.settings.ring_shortcuts.image.slots[RingDirection::Right.slot_index()] =
                action.clone();
            app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
                action.clone();
            app.settings.ring_shortcuts.mouse_gestures_image.bindings =
                vec![MouseGestureBinding::new(
                    vec![MouseGestureDirection::Right],
                    action,
                )];
            render(&mut app, &ctx, vec![]);
            let before = app.fs_zoom;
            let pos = egui::pos2(300.0, 200.0);
            dispatch_d2_image_entry(&mut app, &ctx, entry, pos);
            assert!(
                (app.fs_zoom - before * 1.25).abs() < 0.0001,
                "linked={linked} entry={entry}"
            );
            render(&mut app, &ctx, vec![]);
            assert!(
                (app.fs_zoom - before * 1.25).abs() < 0.0001,
                "no replay: linked={linked} entry={entry}"
            );
            crate::key_input::clear_test_frame();
            crate::take_pending_mouse_nav();
        }
    }
}

crate::test_parts::in_parts!(reset_view_1391_real_image_and_panorama_entries_reset_on_release => reset_view_real_entries_part [p0 p1 p2 p3]);
fn reset_view_real_entries_part(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    for (linked, panorama) in crate::test_parts::rows_of(
        vec![(false, false), (true, false), (false, true), (true, true)],
        part,
        parts,
    ) {
        for entry in 0..9 {
            let ctx = egui::Context::default();
            let mut app = ready(&ctx, KeyAction::FsResetView);
            if linked {
                app.toggle_detached_viewer_mode();
                app.mark_active_detached_viewport_rendered(&ctx);
            }
            let action = RingActionId::Key(KeyAction::FsResetView);
            app.settings.ring_shortcuts.mouse_buttons_image.back = action.clone();
            app.settings.ring_shortcuts.mouse_buttons_image.forward = action.clone();
            app.settings.ring_shortcuts.mouse_buttons_image.middle = action.clone();
            for direction in [RingDirection::Right, RingDirection::Up] {
                app.settings.ring_shortcuts.image.slots[direction.slot_index()] = action.clone();
            }
            app.settings.ring_shortcuts.mouse_gestures_image.bindings =
                vec![MouseGestureBinding::new(
                    vec![MouseGestureDirection::Right],
                    action,
                )];
            render(&mut app, &ctx, vec![]);
            let idx = app.fullscreen_idx.unwrap();
            let case = format!("linked={linked} panorama={panorama} entry={entry}");
            let pose = |app: &App| {
                let pano = app.panorama_state().unwrap();
                (pano.yaw, pano.pitch, pano.fov_y)
            };
            let mut reset_pose = None;
            if panorama {
                let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&idx)
                else {
                    panic!("missing image fixture");
                };
                *source_dims = Some([2000, 1000]);
                let mut pano = crate::panorama::PanoramaState::new(
                    0.2,
                    0.1,
                    crate::panorama::PanoProjection::Perspective,
                );
                (pano.yaw, pano.pitch, pano.fov_y) = (0.8, -0.4, 0.6);
                app.set_fs_exclusive_view(
                    crate::fs_exclusive_view::FsExclusiveView::Panorama(pano.clone()),
                    "reset_view_1391_test",
                );
                assert!(app.is_panorama_mode_active(idx), "{case}");
                assert!(app.reset_fs_view_for_input(&ctx, idx, false), "{case}");
                reset_pose = Some(pose(&app));
                *app.panorama_state_mut().unwrap() = pano;
                assert_ne!(Some(pose(&app)), reset_pose, "{case}");
            } else {
                app.fs_zoom = 2.;
                app.fs_pan = egui::vec2(30., 20.);
            }
            dispatch_d2_image_entry(&mut app, &ctx, entry, egui::pos2(300., 200.));
            if panorama {
                assert!(app.is_panorama_mode_active(idx), "{case}");
                assert_eq!(Some(pose(&app)), reset_pose, "{case}");
            } else {
                assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO), "{case}");
            }
            crate::key_input::clear_test_frame();
            crate::take_pending_mouse_nav();
        }
    }
}

fn dispatch_d2_image_entry(app: &mut App, ctx: &egui::Context, entry: usize, pos: egui::Pos2) {
    match entry {
        0 => render(
            app,
            ctx,
            vec![egui::Event::Key {
                key: egui::Key::F16,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        ),
        1 | 2 => render(
            app,
            ctx,
            vec![pointer(
                if entry == 1 {
                    egui::PointerButton::Extra1
                } else {
                    egui::PointerButton::Extra2
                },
                true,
                pos,
            )],
        ),
        3 | 4 => {
            crate::take_pending_mouse_nav();
            crate::inject_browser_keydown_for_test(entry == 4, false);
            render(app, ctx, vec![]);
        }
        5 => render(
            app,
            ctx,
            vec![
                egui::Event::PointerMoved(pos),
                pointer(egui::PointerButton::Middle, true, pos),
                pointer(egui::PointerButton::Middle, false, pos),
            ],
        ),
        6 | 7 => {
            app.settings.ring_shortcuts.set_right_drag_mode(
                RightDragContext::ImageFullscreen,
                if entry == 6 {
                    RightDragMode::RingShortcut
                } else {
                    RightDragMode::MouseGesture
                },
            );
            render(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    pointer(egui::PointerButton::Secondary, true, pos),
                ],
            );
            assert!(app.mouse_ring_flick.is_some() || app.mouse_gesture.is_some());
            if let Some(flick) = &mut app.mouse_ring_flick {
                flick.start_time = std::time::Instant::now() - std::time::Duration::from_secs(1);
            }
            if let Some(gesture) = &mut app.mouse_gesture {
                gesture.start_time = std::time::Instant::now() - std::time::Duration::from_secs(1);
            }
            let end = pos + egui::vec2(100.0, 0.0);
            render(app, ctx, vec![egui::Event::PointerMoved(end)]);
            render(
                app,
                ctx,
                vec![pointer(egui::PointerButton::Secondary, false, end)],
            );
        }
        8 => {
            use crate::gamepad::{PadButton, PadEvent};
            app.settings.gamepad_enabled = true;
            app.detached_window_manager
                .note_input_surface(ActionSurface::Viewer);
            for events in [
                vec![
                    PadEvent::ButtonPressed(PadButton::West),
                    PadEvent::ButtonPressed(PadButton::DPadUp),
                ],
                vec![PadEvent::ButtonReleased(PadButton::West)],
            ] {
                for event in events {
                    app.gamepad.push_for_test(event);
                }
                crate::test_ui::run_1212_pass(ctx, raw(vec![]), |ctx| {
                    let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
                    assert!(
                        app.dispatch_gamepad_batch(ctx, batch)
                            .dispatch_allowed_for_test()
                    );
                })
                .drop_without_applying_deltas();
            }
        }
        _ => unreachable!(),
    }
}
crate::test_parts::in_parts!(d2_saved_image_open_folder_all_physical_entries => d2_image_entries [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15 p16 p17]);
fn d2_image_entries(part: usize, parts: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            crate::key_input::clear_test_frame();
            crate::take_pending_mouse_nav();
        }
    }
    let _cleanup = Cleanup;
    let mut failures = Vec::new();
    for (linked, entry) in crate::test_parts::rows_of(
        [false, true]
            .into_iter()
            .flat_map(|linked| (0..9).map(move |entry| (linked, entry))),
        part,
        parts,
    ) {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::FsOpenFolderInExplorer);
        if linked {
            app.toggle_detached_viewer_mode();
            app.mark_active_detached_viewport_rendered(&ctx);
        }
        let action = RingActionId::from_str("image_open_folder").unwrap();
        app.settings.ring_shortcuts.mouse_buttons_image.back = action.clone();
        app.settings.ring_shortcuts.mouse_buttons_image.forward = action.clone();
        app.settings.ring_shortcuts.mouse_buttons_image.middle = action.clone();
        app.settings.ring_shortcuts.image.slots[RingDirection::Right.slot_index()] = action.clone();
        app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] = action.clone();
        app.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![MouseGestureBinding::new(
            vec![MouseGestureDirection::Right],
            action.clone(),
        )];
        let serialized = serde_json::to_value(&app.settings.ring_shortcuts).unwrap();
        let mut loaded: crate::ring_shortcut::RingShortcutSettings =
            serde_json::from_value(serialized).unwrap();
        loaded.sanitize_with_screens(&[]);
        app.settings.ring_shortcuts = loaded;
        render(&mut app, &ctx, vec![]);
        let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            dispatch_d2_image_entry(&mut app, &ctx, entry, egui::pos2(300., 200.));
            render(&mut app, &ctx, vec![]);
        });
        let launches: Vec<_> = effects
            .iter()
            .filter(|s| s.starts_with("explorer:"))
            .collect();
        if launches.len() != 1 || !launches[0].contains("/select,") {
            failures.push(format!("linked={linked}/entry={entry}: {launches:?}"));
        }
        if action.as_str() != "image_open_folder" {
            failures.push(format!("linked={linked}/entry={entry}: spelling changed"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_image_root_keyboard_and_before_render_assignment_finish_one_navigation() {
    let _serial = crate::key_input::lock_test_input();
    for assigned in [false, true] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx, KeyAction::FsPageNext);
        app.settings.video_in_window_mode = false;
        app.native_video_in_window_active = false;
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        crate::test_ui::run_1212_pass(
            &ctx,
            raw(if assigned {
                vec![]
            } else {
                vec![egui::Event::Key {
                    key: egui::Key::F16,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]
            }),
            |ctx| {
                if assigned {
                    let result = app.execute_right_drag_command_before_fullscreen_render(
                        ctx,
                        RightDragCommand::RingShortcut {
                            origin: crate::assigned_route::AssignmentOrigin::Legacy(
                                crate::assigned_route::screen_for_context(
                                    RingShortcutContext::ImageFullscreen,
                                ),
                            ),
                            context: RingShortcutContext::ImageFullscreen,
                            action: RingActionId::Key(KeyAction::FsPageNext),
                            direction: RingDirection::Up,
                            source: "root-before-render",
                        },
                    );
                    assert!(result.navigation.is_none());
                } else {
                    app.input_root_keyboard(ctx);
                }
            },
        )
        .drop_without_applying_deltas();
        assert_eq!(app.fullscreen_idx, Some(2));
        crate::key_input::clear_test_frame();
    }
}

#[test]
fn arrow_owner_1212_root_real_modal_blocks_rotation_and_fixed_page_turn() {
    let _serial = crate::key_input::lock_test_input();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            crate::key_input::clear_test_frame();
        }
    }
    let _cleanup = Cleanup;
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsRotateCw);
    app.keymap = crate::keymap::Keymap::from_ini_str("[FsImage]\nFsRotateCw = Right\n");
    app.settings.video_in_window_mode = false;
    app.native_video_in_window_active = false;
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.show_context_shortcuts_help = true;
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        app.show_context_shortcuts_dialog(ctx)
    })
    .drop_without_applying_deltas();
    assert!(app.show_context_shortcuts_help && app.any_modal_dialog_open_for_fullscreen_keys());
    let rotation = app.get_rotation(1);
    crate::test_ui::run_1212_pass(
        &ctx,
        raw(vec![egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]),
        |ctx| {
            let (navigation, from_close, frame) = app.input_root_keyboard(ctx);
            assert!(navigation.is_none() && !from_close);
            assert!(frame.is_none_or(|frame| frame.after_viewer.is_none()));
        },
    )
    .drop_without_applying_deltas();
    assert_eq!(app.fullscreen_idx, Some(1));
    assert_eq!(app.get_rotation(1), rotation);
    assert!(app.show_context_shortcuts_help);
}

fn configure(context: &mut App, path: PathBuf) {
    context.items = vec![GridItem::Image(path)];
    context.rebuild_page_identities_for_test();
    context.thumbnails = vec![ThumbnailState::Pending];
    context.image_metas = vec![None];
    context.visible_indices = vec![0];
    context.selected = Some(0);
    context.fullscreen_idx = Some(0);
    context.fs_zoom = 1.0;
}
fn command() -> RightDragCommand {
    RightDragCommand::RingShortcut {
        origin: crate::assigned_route::AssignmentOrigin::Legacy(
            crate::assigned_route::screen_for_context(RingShortcutContext::ImageFullscreen),
        ),
        context: RingShortcutContext::ImageFullscreen,
        action: RingActionId::Key(KeyAction::FsZoomIn),
        direction: RingDirection::Up,
        source: "parked-a3",
    }
}

#[test]
fn assigned_image_parked_command_executes_once_only_in_its_validated_mounted_window() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    let main_path = app.tmp.path().join("main.png");
    configure(&mut app, main_path);
    let target_path = app.tmp.path().join("target.png");
    let sibling_path = app.tmp.path().join("sibling.png");
    app.push_window_context_for_test(&ctx, 831, |owner| configure(owner, target_path));
    app.push_window_context_for_test(&ctx, 832, |owner| configure(owner, sibling_path));
    app.transition_detached_window_state(831, DetachedWindowState::Parked, "a3-test");
    app.transition_detached_window_state(832, DetachedWindowState::Parked, "a3-test");
    crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
        assert!(app.queue_recognized_detached_right_drag_command(831, command(), "a3-test"));
        assert!(app.commit_pending_deferred_detached_window_activation(ctx));
        assert_eq!(app.fs_zoom, 1.0, "activation does not execute on main");
        assert_eq!(
            app.with_active_viewer_context(
                |owner| owner.execute_pending_right_drag_command_in_mounted_context(ctx)
            ),
            Some(true)
        );
        app.with_active_viewer_context(|owner| {
            assert_eq!(owner.fs_zoom, 1.25);
            assert!(!owner.execute_pending_right_drag_command_in_mounted_context(ctx));
            assert_eq!(owner.fs_zoom, 1.25);
        })
        .unwrap();
        assert_eq!(app.fs_zoom, 1.0);
        app.with_window_viewer_context(832, |owner| assert_eq!(owner.fs_zoom, 1.0))
            .unwrap();
    })
    .drop_without_applying_deltas();
}

#[test]
fn assigned_image_closed_parked_window_discards_its_recognized_command() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    let path = app.tmp.path().join("closed.png");
    app.push_window_context_for_test(&ctx, 841, |owner| configure(owner, path));
    app.transition_detached_window_state(841, DetachedWindowState::Parked, "a3-test");
    assert!(app.queue_recognized_detached_right_drag_command(841, command(), "a3-test"));
    app.close_detached_image_windows_by_ids(&ctx, &[841], "a3-test-close", None);
    assert!(!app.commit_pending_deferred_detached_window_activation(&ctx));
    assert!(app.detached_window_manager.activation_intent(841).is_none());
    assert_eq!(app.fs_zoom, 1.0);
}

// The command is recognized while parked, then drained by the root pass after mount.
crate::test_parts::in_parts!(assigned_parked_pointer_target_owner_parts => assigned_parked_pointer_commands_use_target_owner [p0 p1 p2 p3 p4 p5 p6 p7]);
fn assigned_parked_pointer_commands_use_target_owner(part: usize, parts: usize) {
    use crate::assigned_route::AssignmentOrigin;
    use crate::keymap::OperationScreenId as Screen;
    // Pausing a window ends its editor (see the next test), so only these four can wait.
    let cases = (0..4)
        .flat_map(|kind| {
            (0..2).flat_map(move |ring| {
                (0..3).flat_map(move |block| {
                    let variants = if kind == 0 || kind == 2 { 3 } else { 1 };
                    (0..variants).map(move |variant| (kind, ring, block, variant))
                })
            })
        })
        .collect::<Vec<_>>();
    for (kind, ring, block, variant) in crate::test_parts::rows_of(cases, part, parts) {
        let ctx = egui::Context::default();
        let mut app = crate::app::setup_app_for_test();
        let root = app.tmp.path().to_path_buf();
        configure(&mut app, root.join("main.png"));
        app.push_window_context_for_test(&ctx, 851, |owner| {
            configure(owner, root.join("target.png"));
            owner.settings.video_in_window_mode = true;
            if kind == 1 || kind == 2 {
                owner.items[0] = if kind == 1 {
                    GridItem::Video(root.join("target.mp4"))
                } else {
                    GridItem::Audio(root.join("target.flac"))
                };
                owner.rebuild_page_identities_for_test();
            }
        });
        app.push_window_context_for_test(&ctx, 852, |owner| {
            configure(owner, root.join("sibling.png"))
        });
        for id in [851, 852] {
            app.transition_detached_window_state(id, DetachedWindowState::Parked, "p2-owner");
        }
        let screen = match kind {
            1 | 2 => Screen::Video,
            3 => Screen::PageOverview,
            _ => Screen::Image,
        };
        let origin = if screen.is_added() {
            AssignmentOrigin::Own(screen)
        } else {
            AssignmentOrigin::Legacy(screen)
        };
        let context = if kind == 1 || kind == 2 {
            RightDragContext::VideoFullscreen
        } else {
            RightDragContext::ImageFullscreen
        };
        let key = match variant {
            1 => KeyAction::ViewCvdSimToggle,
            2 => KeyAction::UndoLastAction,
            _ => KeyAction::HelpShowContextShortcuts,
        };
        let command = if ring == 1 {
            RightDragCommand::RingShortcut {
                origin,
                context: context.gesture_action_context(),
                action: RingActionId::Key(key),
                direction: RingDirection::Up,
                source: "parked-mouse-ring",
            }
        } else {
            RightDragCommand::MouseGesture {
                origin,
                context,
                action: RingActionId::Key(key),
                pattern_label: "Up".into(),
                show_result_toast: false,
            }
        };
        if kind == 3 {
            // Prepare the owning session while its parked snapshot is still present.
            app.begin_active_detached_session(851, crate::app::DetachedSource::Image);
            app.with_window_viewer_context(851, |owner| {
                owner.viewer_presentation = crate::app::ViewerPresentation::DetachedWindow;
                assert!(owner.open_page_overview(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0)),
                    Default::default()
                ));
            })
            .unwrap();
            // It is waiting again; a session left behind would hand the window to itself.
            app.active_detached_session = None;
            app.transition_detached_window_state(851, DetachedWindowState::Parked, "p2-owner");
        }
        assert!(app.queue_recognized_detached_right_drag_command(851, command, "p2-owner"));
        assert!(app.commit_pending_deferred_detached_window_activation(&ctx));
        let target = app
            .with_active_viewer_context(|owner| owner.fullscreen_viewport_id())
            .unwrap();
        assert_ne!(target, egui::ViewportId::ROOT);
        let mut target_input = raw(vec![]);
        target_input.viewport_id = target;
        target_input.viewports.insert(
            target,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                focused: Some(true),
                ..Default::default()
            },
        );
        crate::test_ui::run_1212_pass(&ctx, target_input.clone(), |ctx| {
            if block == 1 {
                ctx.root_ui(|ui| {
                    let mut text = String::from("target");
                    ui.text_edit_singleline(&mut text).request_focus();
                });
            } else if block == 2 {
                egui::Popup::open_id(ctx, egui::Id::unique("parked-target-popup"));
            }
        })
        .drop_without_applying_deltas();
        let mut root_input = target_input;
        root_input.viewport_id = egui::ViewportId::ROOT;
        let repaints = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = repaints.clone();
        ctx.set_repaint_observer(move |info| {
            observed.lock().unwrap().push(info.viewport_id);
        });
        crate::test_ui::run_1212_pass(&ctx, root_input, |ctx| {
            ctx.root_ui(|ui| {
                let mut text = String::from("main search");
                ui.text_edit_singleline(&mut text).request_focus();
            });
            assert!(ctx.text_edit_focused());
            repaints.lock().unwrap().clear();
            app.with_active_viewer_context(|owner| {
                assert!(
                    owner.execute_pending_right_drag_command_in_mounted_context(ctx),
                    "kind={kind} ring={ring} block={block} variant={variant}"
                );
                let allowed = block == 0;
                assert_eq!(
                    owner.show_context_shortcuts_help,
                    allowed && variant == 0,
                    "kind={kind} ring={ring} block={block}"
                );
                if variant == 1 {
                    assert_eq!(owner.cvd_sim.enabled, allowed);
                }
                if allowed {
                    assert!(repaints.lock().unwrap().contains(&target));
                }
                assert!(!owner.execute_pending_right_drag_command_in_mounted_context(ctx));
            })
            .unwrap();
            assert_eq!(app.fs_zoom, 1.0);
            assert_eq!(app.fullscreen_idx, Some(0));
            app.with_window_viewer_context(852, |owner| {
                assert_eq!(owner.fullscreen_idx, Some(0));
                assert_eq!(owner.fs_zoom, 1.0);
            })
            .unwrap();
        })
        .drop_without_applying_deltas();
    }
}

#[test]
fn assigned_pausing_a_detached_window_ends_every_editor() {
    use crate::keymap::OperationScreenId as Screen;
    for screen in Screen::all().filter(|screen| screen.is_edit()) {
        let mut app = crate::app::setup_app_for_test();
        let path = app.tmp.path().join("page.png");
        configure(&mut app, path);
        match screen {
            Screen::Erase => app.erase_mode = true,
            Screen::Conceal => app.conceal_mode = true,
            Screen::Crop => app.export_crop_mode = true,
            Screen::SnsSplit => {
                app.sns_split = Some(crate::sns_split::SnsSplitLayout::centered_max(
                    crate::sns_split::SnsTarget::X,
                    2,
                    [8, 8],
                ))
            }
            Screen::Text => app.text_mode = true,
            _ => app.local_adjust_mode = true,
        }
        assert_eq!(app.assigned_edit_screen(), Some(screen));
        app.reset_detached_pause_foreground_modes(0);
        assert_eq!(app.assigned_edit_screen(), None, "{screen:?}");
        assert!(!app.local_adjust_mode);
    }
}
