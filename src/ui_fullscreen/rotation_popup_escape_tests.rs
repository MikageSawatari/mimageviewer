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
