use super::*;

fn key(key: egui::Key, pressed: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

fn frame(ctx: &egui::Context, events: Vec<egui::Event>, run: impl FnMut(&egui::Context)) {
    ctx.run_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 600.0),
            )),
            events,
            ..Default::default()
        },
        run,
    )
    .drop_without_applying_deltas();
}

fn dispatch(app: &mut App, ctx: &egui::Context) -> bool {
    let idx = app.fullscreen_idx.unwrap();
    let action = app.handle_fs_key_input(ctx, idx, false);
    let closed = action.close;
    app.finish_fullscreen_key_action(ctx, idx, action);
    closed
}

#[test]
fn rotation_popup_escape_closes_menu_then_fullscreen() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    // Simulate both key-before-Popup and Popup-before-key ordering. The latter
    // must use the retained owner even though live Memory is already closed.
    for (popup_closed_first, early_close_pass) in [(false, false), (true, false), (false, true)] {
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        egui::Popup::open_id(&ctx, fs_rotation_popup_id());
        frame(&ctx, vec![key(egui::Key::Escape, true)], |ctx| {
            assert!(crate::keyboard_input::popup_owned_escape_at_pass_start(
                ctx,
                fs_rotation_popup_id()
            ));
            if popup_closed_first {
                egui::Popup::close_id(ctx, fs_rotation_popup_id());
            }
            if early_close_pass {
                assert!(
                    app.resolve_page_turn_exit_key(ctx, 0, FsExitBindingShare::default())
                        .is_none()
                );
                assert!(!fs_rotation_popup_open(ctx));
                assert_eq!(app.fullscreen_idx, Some(0));
            }
            assert!(!dispatch(&mut app, ctx));
            assert!(!fs_rotation_popup_open(ctx));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(!dispatch(&mut app, ctx), "same pass cannot reuse Escape");
        });
        frame(&ctx, vec![key(egui::Key::Escape, false)], |_| {});
        frame(&ctx, vec![key(egui::Key::Escape, true)], |ctx| {
            assert!(dispatch(&mut app, ctx));
            assert_eq!(app.fullscreen_idx, None);
        });
    }
}

#[test]
fn rotation_popup_preserves_rotation_and_zoom_shortcuts() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    for (pressed, rotation) in [
        (egui::Key::R, crate::rotation_db::Rotation::Cw90),
        (egui::Key::L, crate::rotation_db::Rotation::Cw270),
        (egui::Key::Period, crate::rotation_db::Rotation::None),
    ] {
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        app.rotation_cache
            .insert(0, crate::rotation_db::Rotation::None);
        let zoom = app.fs_zoom;
        egui::Popup::open_id(&ctx, fs_rotation_popup_id());
        frame(&ctx, vec![key(pressed, true)], |ctx| {
            assert!(!dispatch(&mut app, ctx));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(fs_rotation_popup_open(ctx));
            assert_eq!(app.get_rotation(0), rotation);
            if pressed == egui::Key::Period {
                assert!(app.fs_zoom > zoom);
            }
        });
    }
}

#[cfg(windows)]
#[test]
fn rotation_popup_escape_claims_native_twin_and_native_only() {
    let _input = crate::key_input::lock_test_input();
    for egui_twin in [false, true] {
        let ctx = egui::Context::default();
        crate::ime_focus::install_ime_input_policy(&ctx);
        let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
        let root = egui::ViewportId::ROOT;
        let sibling = egui::ViewportId::from_hash_of("rotation-popup-sibling");
        let edge = crate::key_input::KeyEdge {
            operation_id: crate::key_input::KeyOperationId::unassigned(),
            source_hwnd: 0,
            source_viewport: root,
            virtual_key: 0x1B,
            scan_code: 0,
            extended: false,
            pressed: true,
            repeat: false,
            ctrl: false,
            shift: false,
            alt: false,
        };
        egui::Popup::open_id(&ctx, fs_rotation_popup_id());
        frame(
            &ctx,
            if egui_twin {
                vec![key(egui::Key::Escape, true)]
            } else {
                vec![]
            },
            |ctx| {
                crate::key_input::set_test_routed_frame(vec![
                    edge.clone(),
                    crate::key_input::KeyEdge {
                        repeat: true,
                        ..edge.clone()
                    },
                    crate::key_input::KeyEdge {
                        source_viewport: sibling,
                        ..edge.clone()
                    },
                ]);
                assert!(!dispatch(&mut app, ctx));
                assert!(!fs_rotation_popup_open(ctx));
                assert_eq!(app.fullscreen_idx, Some(0));
                assert!(!crate::key_input::pressed_key_down(root, |e| e.virtual_key == 0x1B));
                assert!(crate::key_input::pressed_key_down(sibling, |e| e
                    .virtual_key
                    == 0x1B));
                assert!(!dispatch(&mut app, ctx));
                crate::key_input::clear_test_frame();
            },
        );
    }
}

#[cfg(windows)]
#[test]
fn rotation_popup_root_forwarded_escape_closes_display_menu_then_fullscreen() {
    let _input = crate::key_input::lock_test_input();
    for early_close in [false, true] {
        for child_twin in [false, true] {
            crate::key_input::clear_test_frame();
            let ctx = egui::Context::default();
            crate::ime_focus::install_ime_input_policy(&ctx);
            ctx.set_embed_viewports(false);
            let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
            app.native_video_in_window_active = false;
            app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
            let managed_output = app.proposed_shown_viewport_output();
            app.claim_shown_viewport_output(managed_output);
            let display = managed_output.viewport_id();
            let root = egui::ViewportId::ROOT;
            let child_events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
            let queued = child_events.clone();
            // Use the production nesting order: ROOT input, child input/draw,
            // then return to ROOT. No ROOT event is copied by this renderer.
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                let mut raw = egui::RawInput {
                    viewport_id: viewport.ids.this,
                    events: std::mem::take(&mut *queued.borrow_mut()),
                    ..Default::default()
                };
                raw.viewports.insert(root, Default::default());
                raw.viewports.insert(
                    viewport.ids.this,
                    egui::ViewportInfo {
                        parent: Some(root),
                        focused: Some(true),
                        ..Default::default()
                    },
                );
                ctx.run_ui(raw, |ui| (viewport.viewport_ui_cb)(ui))
                    .drop_without_applying_deltas();
            });
            for step in 0..4 {
                let events = match step {
                    1 | 3 => vec![key(egui::Key::Escape, true)],
                    2 => vec![key(egui::Key::Escape, false)],
                    _ => vec![],
                };
                let mut raw = egui::RawInput {
                    events,
                    ..Default::default()
                };
                raw.viewports.insert(
                    display,
                    egui::ViewportInfo {
                        parent: Some(root),
                        ..Default::default()
                    },
                );
                if step == 1 && child_twin {
                    *child_events.borrow_mut() = vec![key(egui::Key::Escape, true)];
                    crate::key_input::set_test_routed_frame(vec![crate::key_input::KeyEdge {
                        operation_id: crate::key_input::KeyOperationId::unassigned(),
                        source_hwnd: 0,
                        source_viewport: display,
                        virtual_key: 0x1B,
                        scan_code: 0,
                        extended: false,
                        pressed: true,
                        repeat: false,
                        ctrl: false,
                        shift: false,
                        alt: false,
                    }]);
                }
                ctx.run_pass(raw, |ctx| {
                    if step == 1 || step == 3 {
                        assert_eq!(app.fullscreen_popup_display_viewport(ctx), display);
                        assert_eq!(
                            crate::keyboard_input::popup_owned_escape_at_pass_start_for(
                                ctx,
                                display,
                                fs_rotation_popup_id(),
                            ),
                            step == 1,
                        );
                        if early_close {
                            let result = app.handle_fullscreen_root_keys_before_viewer(ctx);
                            assert_eq!(matches!(result, RootKeysBeforeViewer::Closed), step == 3);
                        } else {
                            assert!(app.handle_fullscreen_root_key_input(ctx));
                        }
                        assert_eq!(app.fullscreen_idx, (step == 1).then_some(0));
                        assert!(!crate::keyboard_input::popup_escape_pressed(ctx));
                    }
                    if app.fullscreen_idx.is_some() {
                        ctx.show_viewport_immediate(
                            display,
                            egui::ViewportBuilder::default(),
                            |ui, _| {
                                let ctx = ui.ctx();
                                app.capture_current_detached_viewport_registration(ctx);
                                if step == 0 {
                                    egui::Popup::open_id(ctx, fs_rotation_popup_id());
                                } else {
                                    assert!(matches!(
                                        app.begin_page_turn_viewer_frame(ctx, false),
                                        PageTurnFrameEntry::Continue { .. }
                                    ));
                                    assert!(!dispatch(&mut app, ctx));
                                    assert!(!fs_rotation_popup_open(ctx));
                                    assert!(!crate::keyboard_input::popup_escape_pressed(ctx));
                                    assert_eq!(app.fullscreen_idx, Some(0));
                                }
                            },
                        );
                    }
                })
                .drop_without_applying_deltas();
                crate::key_input::clear_test_frame();
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn rotation_popup_close_request_does_not_reach_reopened_viewport() {
    let _input = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    let mut app = page_turn_submission_tests::ready_app(&ctx, SpreadMode::Single);
    app.native_video_in_window_active = false;
    app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
    let managed_output = app.proposed_shown_viewport_output();
    app.claim_shown_viewport_output(managed_output);
    let display = managed_output.viewport_id();
    let raw = |viewport, events| {
        let mut raw = egui::RawInput {
            viewport_id: viewport,
            events,
            ..Default::default()
        };
        raw.viewports.insert(
            display,
            egui::ViewportInfo {
                parent: Some(egui::ViewportId::ROOT),
                ..Default::default()
            },
        );
        raw
    };
    ctx.run_pass(raw(display, vec![]), |ctx| {
        app.capture_current_detached_viewport_registration(ctx);
        egui::Popup::open_id(ctx, fs_rotation_popup_id());
    })
    .drop_without_applying_deltas();
    let previous = ctx.viewport_registration(display).unwrap();
    ctx.run_pass(
        raw(egui::ViewportId::ROOT, vec![key(egui::Key::Escape, true)]),
        |ctx| {
            assert_eq!(app.fullscreen_popup_display_viewport(ctx), display);
            assert!(app.handle_fullscreen_root_key_input(ctx));
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(
                egui::Popup::current_open_id_for(ctx, display),
                Some(fs_rotation_popup_id())
            );
            // Leave the accepted request unconsumed, as when the child is retired
            // before it can render again. It must not close a successor's menu.
        },
    )
    .drop_without_applying_deltas();
    let _ = ctx.retire_viewport(display);
    assert!(ctx.viewport_registration(display).is_none());
    ctx.run_pass(raw(display, vec![]), |ctx| {
        assert_ne!(ctx.viewport_registration(display), Some(previous));
        app.capture_current_detached_viewport_registration(ctx);
        egui::Popup::open_id(ctx, fs_rotation_popup_id());
        assert!(matches!(
            app.begin_page_turn_viewer_frame(ctx, false),
            PageTurnFrameEntry::Continue { .. }
        ));
        assert!(fs_rotation_popup_open(ctx));
        assert_eq!(app.fullscreen_idx, Some(0));
    })
    .drop_without_applying_deltas();
}
