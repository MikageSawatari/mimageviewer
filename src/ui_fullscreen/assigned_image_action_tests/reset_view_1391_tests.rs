use super::*;

#[test]
fn reset_view_1391_image_key_mouse_ring_gesture_gamepad_and_surface_gates() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsResetView);
    let action = KeyAction::FsResetView;
    let pan = egui::vec2(30., 40.);
    for route in 0..6 {
        app.fs_zoom = 2.0;
        app.fs_pan = pan;
        app.fs_free_rotation = 0.2;
        crate::test_ui::run_1212_pass(
            &ctx,
            raw(if route == 0 { vec![key(false)] } else { vec![] }),
            |ctx| {
                if route == 0 {
                    app.handle_fs_key_input(ctx, 1, false);
                } else {
                    delivered(&mut app, ctx, action, route - 1, false);
                }
            },
        )
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
        assert_eq!(
            (app.fs_zoom, app.fs_pan, app.fs_free_rotation),
            (1., egui::Vec2::ZERO, 0.),
            "route {route}"
        );
    }
    app.settings.gamepad_enabled = true;
    app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
        RingActionId::Key(action);
    app.note_viewer_input_surface_for_test();
    app.fs_zoom = 2.;
    app.fs_pan = pan;
    for events in [
        vec![
            crate::gamepad::PadEvent::ButtonPressed(crate::gamepad::PadButton::West),
            crate::gamepad::PadEvent::ButtonPressed(crate::gamepad::PadButton::DPadUp),
        ],
        vec![crate::gamepad::PadEvent::ButtonReleased(
            crate::gamepad::PadButton::West,
        )],
    ] {
        for event in events {
            app.gamepad.push_for_test(event);
        }
        crate::test_ui::run_1212_pass(&ctx, raw(vec![]), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            app.dispatch_gamepad_batch(ctx, batch);
        })
        .drop_without_applying_deltas();
    }
    assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));

    app.fs_zoom = 2.;
    app.fs_pan = pan;
    app.erase_mode = true;
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    app.erase_mode = false;
    app.fs_zoom_active = true;
    assert!(app.fs_zoom_mode_effective());
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    app.fs_zoom_active = false;

    use crate::book_resume_db::PageIdentity;
    use crate::page_overview::{
        PageOverviewEntry, PageOverviewMetadata, PageOverviewPage, PageOverviewProjection,
        PageOverviewStamp, PageOverviewState,
    };
    let metadata = PageOverviewMetadata::new([PageOverviewEntry {
        items_idx: 1,
        page: Arc::new(PageOverviewPage {
            identity: PageIdentity::Image {
                path: "g:/test/overview.png".to_owned(),
            },
            label: Arc::from("overview.png"),
            white_companion: None,
        }),
    }])
    .unwrap();
    app.page_overview = PageOverviewState::open(
        Arc::new(PageOverviewProjection::new(Arc::new(metadata), Arc::new(vec![1])).unwrap()),
        PageOverviewStamp {
            context_serial: 1,
            items_generation: app.items_generation,
            reader_order_revision: 1,
            incarnation: 1,
        },
        1,
        4,
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600., 400.)),
        Default::default(),
    )
    .unwrap();
    assert!(!app.reset_fs_view_for_input(&ctx, 1, false));
    app.page_overview = PageOverviewState::Closed;
    assert_eq!((app.fs_zoom, app.fs_pan), (2., pan));
    assert!(app.reset_fs_view_for_input(&ctx, 1, false));
    assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));
}

#[test]
fn reset_view_1391_image_text_ime_and_modal_reject() {
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase};
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsResetView);
    app.fs_zoom = 2.;
    app.fs_pan = egui::vec2(30., 20.);
    let before = (app.fs_zoom, app.fs_pan);
    for phase in [
        Some(TextInputPhase::Focused),
        Some(TextInputPhase::ImeComposing),
        None,
    ] {
        let mut release = key(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        crate::test_ui::run_1212_pass(&ctx, raw(vec![key(false), release]), |ctx| {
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
fn reset_view_1391_image_menu_admission_matches_zoom_in() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsResetView);
    for context_menu in [false, true] {
        let mut admissions = Vec::new();
        for action in [KeyAction::FsZoomIn, KeyAction::FsResetView] {
            app.keymap = crate::keymap::Keymap::from_ini_str(&format!(
                "[{}]\n{} = F16\n",
                action.context().ini_name(),
                action.ini_name(),
            ));
            let mut release = key(false);
            if let egui::Event::Key { pressed, .. } = &mut release {
                *pressed = false;
            }
            app.fs_zoom = 2.;
            app.fs_pan = egui::vec2(30., 20.);
            crate::test_ui::run_1212_pass(&ctx, raw(vec![key(false), release]), |ctx| {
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
                    app.run_assigned_action(ctx, press(action, false), RingScriptPhase::DrawOwned),
                    AssignedOutcome::Fullscreen { .. }
                );
                if action == KeyAction::FsResetView {
                    assert_eq!(app.fs_zoom, if assigned_accepted { 1. } else { 2. });
                }
                admissions.push((key_accepted, assigned_accepted));
                app.fs_context_menu_idx = None;
                app.fit_popup_open = false;
            })
            .drop_without_applying_deltas();
            crate::key_input::clear_test_frame();
        }
        assert_eq!(
            admissions,
            vec![(true, true); 2],
            "context_menu={context_menu}"
        );
    }
}

#[test]
fn reset_view_1391_image_repeat_and_shared_key_priority() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsResetView);
    let action = KeyAction::FsResetView;
    let key_pair = || {
        let mut release = key(false);
        if let egui::Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        vec![key(false), release]
    };
    app.fs_zoom = 2.;
    // Prime the held-key state without dispatching the initial press.
    crate::test_ui::run_1212_pass(&ctx, raw(vec![key(false)]), |_| {})
        .drop_without_applying_deltas();
    crate::test_ui::run_1212_pass(&ctx, raw(vec![key(true)]), |ctx| {
        assert!(ctx.input(|input| input.events.iter().any(|event| matches!(
            event,
            egui::Event::Key {
                key: egui::Key::F16,
                pressed: true,
                repeat: true,
                ..
            }
        ))));
        app.handle_fs_key_input(ctx, 1, false);
        assert_eq!(app.fs_zoom, 2.);
        assert!(matches!(
            app.run_assigned_action(ctx, press(action, true), RingScriptPhase::DrawOwned),
            AssignedOutcome::Rejected(_)
        ));
        assert_eq!(app.fs_zoom, 2.);
    })
    .drop_without_applying_deltas();
    crate::key_input::clear_test_frame();
    crate::test_ui::run_1212_pass(&ctx, raw(vec![key_pair()[1].clone()]), |_| {})
        .drop_without_applying_deltas();
    // Existing page navigation wins an overlapping binding.
    app.keymap = crate::keymap::Keymap::from_ini_str(
        "[FsCommon]\nFsResetView = F16\n[FsImage]\nFsPageNext = F16\n",
    );
    crate::test_ui::run_1212_pass(&ctx, raw(key_pair()), |ctx| {
        let result = app.handle_fs_key_input(ctx, 1, false);
        assert!(!result.page_nav.is_none());
        assert_eq!(app.fs_zoom, 2.);
    })
    .drop_without_applying_deltas();
    crate::key_input::clear_test_frame();
}

#[test]
fn reset_view_1391_image_middle_short_click_resets_after_release() {
    let _serial = crate::key_input::lock_test_input();
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let ctx = egui::Context::default();
    let mut app = ready(&ctx, KeyAction::FsResetView);
    app.settings.ring_shortcuts.mouse_buttons_image.middle =
        RingActionId::Key(KeyAction::FsResetView);
    let pos = egui::pos2(300., 200.);
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Middle,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let frame = |app: &mut App, events| {
        crate::test_ui::run_1212_ui(&ctx, raw(events), |ui| {
            let ctx = ui.ctx().clone();
            let mut action = app.handle_fs_key_input(&ctx, 1, false);
            let mut frame = FsScriptFrame::default();
            app.collect_fs_script_slot(&mut frame, action.script_slot.take(), FsScriptEntry::Key);
            let (pointer, _) = wheel_frame_tests::actual_merge(app, ui, false);
            app.collect_fs_script_slot(&mut frame, pointer.script_slot, FsScriptEntry::Pointer);
            finish(app, &ctx, &mut frame, &mut action);
        })
        .drop_without_applying_deltas();
        crate::key_input::clear_test_frame();
    };
    for split in [false, true] {
        app.fs_zoom = 2.;
        app.fs_pan = egui::vec2(30., 20.);
        if split {
            frame(&mut app, vec![egui::Event::PointerMoved(pos), button(true)]);
            assert!(app.fs_middle_zoom_drag.is_some());
            assert_eq!((app.fs_zoom, app.fs_pan), (2., egui::vec2(30., 20.)));
            frame(&mut app, vec![button(false)]);
        } else {
            frame(
                &mut app,
                vec![egui::Event::PointerMoved(pos), button(true), button(false)],
            );
        }
        assert!(app.fs_middle_zoom_drag.is_none());
        assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));
    }
}

#[test]
fn reset_view_1391_yields_to_every_image_key() {
    let _serial = crate::key_input::lock_test_input();
    let accepted = assert_peers_keep_shared_press(
        FS_IMAGE_ACTIVE_SCOPES,
        &[KeyAction::FsResetView],
        &[KeyAction::FsResetView],
        ready,
        |_| {},
    );
    for required in [
        KeyAction::FsZoomIn,
        KeyAction::FsFitModeCycle,
        KeyAction::FsPageJumpBackSmall,
        KeyAction::FsPageJumpForwardLarge,
    ] {
        assert!(accepted.contains(required.ini_name()), "{required:?}");
    }
}
