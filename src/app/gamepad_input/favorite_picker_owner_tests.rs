use super::*;
use crate::app::ActionSurface::{MainWindow, Viewer};
use crate::keymap::Keymap;

fn raw(key: egui::Key) -> egui::RawInput {
    egui::RawInput {
        focused: true,
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    }
}

crate::test_parts::in_parts!(d3_picker_disabled_pad_survives_sample_dispatch => disabled_part [grid image native_video]);
fn disabled_part(part: usize, _: usize) {
    let _serial = crate::key_input::lock_test_input();
    let mut app = super::d3_tests::native_picker_app();
    let ctx = egui::Context::default();
    app.gamepad_favorite_picker = None;
    if part == 0 {
        app.fullscreen_idx = None;
        app.fs_cache.clear();
    }
    if part == 1 {
        app.items[0] = GridItem::Image(app.tmp.path().join("image.png"));
        app.fs_cache.clear();
    }
    let probe = if part == 2 {
        Some(install_probe(&mut app))
    } else {
        None
    };
    app.settings.gamepad_enabled = false;
    let action = if part == 0 {
        KeyAction::GridOpenFavoritePicker
    } else {
        KeyAction::FsOpenFavoritePicker
    };
    app.keymap = Keymap::from_ini_str(&format!(
        "[{}]\n{} = F16\n",
        action.context().ini_name(),
        action.ini_name()
    ));
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::F16), |ctx| {
        if part == 0 {
            app.handle_keyboard(ctx);
        } else {
            app.handle_fs_key_input(ctx, 0, false);
        }
    })
    .drop_without_applying_deltas();
    assert!(app.gamepad_favorite_picker.is_some());
    for _ in 0..2 {
        crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
            let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
            app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| false);
        })
        .drop_without_applying_deltas();
        assert!(app.gamepad_favorite_picker.is_some());
    }
    if let Some(probe) = &probe {
        assert!(
            probe
                .drain_ring_overlay_commands()
                .iter()
                .any(|cmd| matches!(
                    cmd,
                    crate::video::NativeRingOverlayCommandForTest::Picker(Some(_))
                ))
        );
    }
    for key in [egui::Key::ArrowDown, egui::Key::Escape] {
        crate::test_ui::run_1212_pass(&ctx, raw(key), |ctx| {
            assert!(app.handle_favorite_picker_keys(ctx).is_some());
        })
        .drop_without_applying_deltas();
    }
    assert!(app.gamepad_favorite_picker.is_none());
    if let Some(probe) = probe {
        assert!(
            probe
                .drain_ring_overlay_commands()
                .iter()
                .any(|cmd| matches!(
                    cmd,
                    crate::video::NativeRingOverlayCommandForTest::Picker(None)
                ))
        );
    }
    crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
        app.execute_ring_command_key_action(ctx, action);
    })
    .drop_without_applying_deltas();
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::Enter), |ctx| {
        assert!(app.handle_favorite_picker_keys(ctx).unwrap().is_some());
    })
    .drop_without_applying_deltas();
}

#[test]
fn d3_picker_grid_owner_does_not_take_detached_native_close_keys() {
    let _serial = crate::key_input::lock_test_input();
    for vk in [0x0D, 0x1B] {
        // A native key can arrive before the first batch after the foreground moved.
        for delivered in [false, true] {
            let mut app = super::section1463_input_close_tests::fixture(true);
            let ctx = egui::Context::default();
            let path = app.tmp.path().to_owned();
            app.settings
                .favorites
                .push(crate::settings::FavoriteEntry::new("main".to_owned(), path));
            app.handle_gamepad_start(&ctx, MainWindow);
            let _focus = crate::test_native_focus::scoped(2, 2, true);
            app.main_hwnd = Some(1);
            if delivered {
                deliver(&mut app, &ctx);
            }
            assert_eq!(app.gamepad_favorite_picker.is_none(), delivered);
            let close = app.handle_native_video_key_event(&ctx, 0, native_key(vk));
            assert!(
                close.is_some(),
                "detached close must retain its ordinary owner"
            );
            assert!(app.mouse_ring_nav.is_none());
        }
    }
}

fn native_key(virtual_key: u32) -> crate::video::native_window::NativeVideoKeyEvent {
    crate::video::native_window::NativeVideoKeyEvent {
        receipt: crate::mouse_seek_debug::test_receipt(1212),
        virtual_key,
        scan_code: 0,
        extended: false,
        shift: false,
        ctrl: false,
        alt: false,
        repeat: false,
    }
}

#[test]
fn d3_picker_viewer_owner_rejects_grid_and_sibling_context() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = super::d3_tests::native_picker_app();
    let ctx = egui::Context::default();
    let owner = app.gamepad_favorite_picker.as_ref().unwrap().owner;
    let sibling = app.build_window_context_for_test(121203, |app| {
        app.items = vec![GridItem::Video(std::path::PathBuf::from("sibling.mp4"))];
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::MainWindow;
    });
    app.with_window_context_for_test(sibling, |app| {
        assert!(!app.favorite_picker_valid(Viewer, egui::ViewportId::ROOT));
        crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::Enter), |ctx| {
            assert!(app.handle_favorite_picker_keys(ctx).is_none());
            assert!(ctx.input(|i| i.key_pressed(egui::Key::Enter)));
        })
        .drop_without_applying_deltas();
    });
    app.fullscreen_idx = None;
    for key in [egui::Key::Enter, egui::Key::Escape] {
        crate::test_ui::run_1212_pass(&ctx, raw(key), |ctx| {
            assert!(app.handle_favorite_picker_keys(ctx).is_none());
            assert!(ctx.input(|i| i.key_pressed(key)));
        })
        .drop_without_applying_deltas();
    }
    assert_eq!(app.gamepad_favorite_picker.as_ref().unwrap().owner, owner);
    app.with_window_context_for_test(sibling, |app| {
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        assert_eq!(
            app.dispatch_native_video_key_event(&ctx, 0, native_key(0x1B)),
            crate::app::native_video::NativeVideoKeyOutcome::FixedAction(
                crate::app::native_video::NativeVideoFixedKeyAction::CloseDetachedSession
            )
        );
    });
}

#[test]
fn d3_picker_modal_closes_and_text_popup_keep_their_keys() {
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    let _serial = crate::key_input::lock_test_input();
    for block in 0..5 {
        let mut app = super::d3_tests::native_picker_app();
        app.fullscreen_idx = None;
        let ctx = egui::Context::default();
        app.handle_gamepad_start(&ctx, MainWindow);
        if block == 0 {
            app.show_preferences = true;
        }
        if block == 1 {
            app.show_vst3_manager = true;
        }
        if block == 4 {
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
        }
        for key in [egui::Key::Enter, egui::Key::Escape] {
            if block == 2 {
                let mut text = String::new();
                ctx.run_ui(Default::default(), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut text).id(egui::Id::unique("owner-text")),
                    )
                    .request_focus();
                })
                .drop_without_applying_deltas();
            }
            crate::test_ui::run_1212_pass(&ctx, raw(key), |ctx| {
                if block == 3 {
                    egui::Popup::open_id(ctx, egui::Id::unique("owner-popup"));
                }
                let (nav, _, _) = app.input_root_keyboard(ctx);
                assert!(nav.is_none());
                assert!(ctx.input(|i| i.key_pressed(key)), "block={block}/{key:?}");
                assert!(app.gamepad_favorite_picker.is_some());
            })
            .drop_without_applying_deltas();
            deliver(&mut app, &ctx);
            assert_eq!(app.gamepad_favorite_picker.is_some(), block >= 2);
            if block < 2 {
                app.show_preferences = false;
                app.show_vst3_manager = false;
                app.handle_gamepad_start(&ctx, MainWindow);
                if block == 0 {
                    app.show_preferences = true;
                } else {
                    app.show_vst3_manager = true;
                }
            }
        }
    }
}

#[test]
fn d3_picker_pad_new_target_closes_picker_and_runs_button_once() {
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    let _serial = crate::key_input::lock_test_input();
    let mut app = super::d3_tests::native_picker_app();
    let ctx = egui::Context::default();
    app.fullscreen_idx = None; // the pad is delivered to the list
    app.gamepad_favorite_picker = None;
    let (_, probe) = other_window_with_picker(&mut app, &ctx);
    app.settings.folder_tree_pane_visible = false;
    app.settings.gamepad_enabled = true;
    app.gamepad
        .push_for_test(PadEvent::ButtonPressed(PadButton::North));
    app.gamepad
        .push_for_test(PadEvent::ButtonReleased(PadButton::North));
    crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
        let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
        app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| true);
    })
    .drop_without_applying_deltas();
    assert!(app.gamepad_favorite_picker.is_none());
    assert!(matches!(
        app.folder_pane_visibility_request,
        Some(crate::ui_folder_pane::FolderPaneVisibilityRequest::Show)
    ));
    assert!(overlay_cleared(&probe));
}

fn deliver(app: &mut crate::app::App, ctx: &egui::Context) {
    crate::test_ui::run_1212_pass(ctx, Default::default(), |ctx| {
        let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
        app.dispatch_gamepad_batch_with_admission(ctx, batch, |_, _| false);
    })
    .drop_without_applying_deltas();
}

fn install_video(app: &mut crate::app::App, name: &str) {
    app.items = vec![GridItem::Video(std::path::PathBuf::from(name))];
    crate::app::detached_media_exchange_tests::install_media(app, 0);
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    app.detached_viewer_independent_active = true;
}

fn install_probe(app: &mut crate::app::App) -> crate::video::NativeUiProbeForTest {
    match app.fs_cache.get_mut(&0) {
        Some(crate::fs_animation::FsCacheEntry::Video { player, .. }) => {
            player.install_native_ui_probe_for_test()
        }
        _ => panic!("the picker fixture must own a player"),
    }
}

fn overlay_cleared(probe: &crate::video::NativeUiProbeForTest) -> bool {
    probe.drain_ring_overlay_commands().iter().any(|cmd| {
        matches!(
            cmd,
            crate::video::NativeRingOverlayCommandForTest::Picker(None)
        )
    })
}

fn open_with_probe(
    app: &mut crate::app::App,
    ctx: &egui::Context,
) -> crate::video::NativeUiProbeForTest {
    let probe = install_probe(app);
    app.handle_gamepad_start(ctx, Viewer);
    assert!(app.gamepad_favorite_picker.is_some());
    probe.drain_ring_overlay_commands();
    probe
}

fn other_window_with_picker(
    app: &mut crate::app::App,
    ctx: &egui::Context,
) -> (
    crate::app::ViewerContextId,
    crate::video::NativeUiProbeForTest,
) {
    let other = app.build_window_context_for_test(121290, |app| install_video(app, "other.mp4"));
    let probe = app.with_window_context_for_test(other, |app| open_with_probe(app, ctx));
    (other, probe)
}

#[test]
fn d3_picker_opening_in_another_window_clears_the_old_overlay() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = super::d3_tests::native_picker_app();
    let ctx = egui::Context::default();
    app.fullscreen_idx = None;
    app.gamepad_favorite_picker = None;
    let (_, probe) = other_window_with_picker(&mut app, &ctx);
    app.handle_gamepad_start(&ctx, MainWindow);
    assert_eq!(
        app.gamepad_favorite_picker.as_ref().unwrap().owner,
        crate::ring_shortcut::FavoritePickerOwner::MainWindow
    );
    assert!(overlay_cleared(&probe));
}

crate::test_parts::in_parts!(d3_picker_lifecycle_then_batch => lifecycle_part [still_park live_park fork]);
fn lifecycle_part(part: usize, _: usize) {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    for selector in [false, true] {
        let mut app = super::d3_tests::native_picker_app();
        let ctx = egui::Context::default();
        app.main_hwnd = Some(1);
        app.fullscreen_idx = None;
        app.gamepad_favorite_picker = None;
        app.settings.gamepad_enabled = false;
        app.settings.detached_viewer_enabled = true;
        if part < 2 {
            app.build_active_context_for_test(
                Some(121292),
                if part == 0 {
                    crate::app::DetachedSource::Image
                } else {
                    crate::app::DetachedSource::Video
                },
                |app| {
                    if part == 0 {
                        app.items = vec![GridItem::Image(std::path::PathBuf::from("park.png"))];
                        app.fs_cache.clear();
                        crate::app::detached_media_exchange_tests::install_still(app, &ctx, 0);
                        app.fullscreen_idx = Some(0);
                        app.viewer_presentation = ViewerPresentation::DetachedWindow;
                        app.detached_viewer_independent_active = true;
                    } else {
                        install_video(app, "park.mp4");
                    }
                },
            );
            let id = app.active_viewer_context_id().unwrap();
            let probe = app
                .with_viewer_context(id, |app| {
                    let probe = if part == 1 {
                        Some(install_probe(app))
                    } else {
                        None
                    };
                    if selector {
                        app.handle_gamepad_start(&ctx, Viewer);
                    }
                    probe
                })
                .unwrap();
            if part == 0 {
                assert!(app.pause_current_active_viewer_context(&ctx));
            } else {
                assert!(app.park_active_detached_context_as_live_media(&ctx, "picker-owner-test"));
            }
            deliver(&mut app, &ctx);
            assert!(app.gamepad_favorite_picker.is_none());
            if selector && let Some(probe) = probe {
                assert!(overlay_cleared(&probe));
            }
        } else {
            let root = app.tmp.path().to_owned();
            app.items = vec![GridItem::Image(root.join("fork.png"))];
            app.fs_cache.clear();
            crate::app::detached_media_exchange_tests::install_still(&mut app, &ctx, 0);
            app.fullscreen_idx = Some(0);
            if selector {
                app.handle_gamepad_start(&ctx, Viewer);
            }
            let fork = app.fork_materialized_still_context(&root, 0);
            assert_ne!(fork, app.projected_viewer_context_id());
            deliver(&mut app, &ctx);
            assert!(app.gamepad_favorite_picker.is_none());
        }
    }
}

#[test]
fn d3_picker_owner_modal_closes_without_consuming_escape_or_native_close() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    let expected = {
        let mut app = super::d3_tests::native_picker_app();
        app.gamepad_favorite_picker = None;
        app.show_preferences = true;
        app.dispatch_native_video_key_event(&egui::Context::default(), 0, native_key(0x1B))
    };
    let mut app = super::d3_tests::native_picker_app();
    let ctx = egui::Context::default();
    app.show_preferences = true;
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::Escape), |ctx| {
        assert!(app.handle_favorite_picker_keys(ctx).is_none());
        assert!(app.gamepad_favorite_picker.is_some());
        assert!(ctx.input(|input| input.key_pressed(egui::Key::Escape)));
    })
    .drop_without_applying_deltas();
    let actual = app.dispatch_native_video_key_event(&ctx, 0, native_key(0x1B));
    assert_eq!(actual, expected);
    // Ordinary native close may itself reset the content. Batch owns stale-selector cleanup.
    deliver(&mut app, &ctx);
    assert!(app.gamepad_favorite_picker.is_none());
}

#[test]
fn d3_picker_foreground_none_keeps_selector_until_miv_delivery() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = super::d3_tests::native_picker_app();
    let ctx = egui::Context::default();
    app.fullscreen_idx = None;
    app.settings.gamepad_enabled = false;
    {
        let _focus = crate::test_native_focus::scoped(0, 0, false);
        deliver(&mut app, &ctx);
        assert!(app.gamepad_favorite_picker.is_some());
    }
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    deliver(&mut app, &ctx);
    assert!(app.gamepad_favorite_picker.is_none());
}

#[test]
fn d3_picker_retire_then_delivery_ends_selector_and_does_not_reuse_context_id() {
    let _serial = crate::key_input::lock_test_input();
    let _focus = crate::test_native_focus::scoped(1, 1, true);
    for selector in [false, true] {
        let mut app = super::d3_tests::native_picker_app();
        app.gamepad_favorite_picker = None;
        app.fullscreen_idx = None;
        app.settings.gamepad_enabled = false;
        let ctx = egui::Context::default();
        let old = app.build_window_context_for_test(121299, |app| install_video(app, "retire.mp4"));
        app.with_window_context_for_test(old, |app| {
            if selector {
                app.handle_gamepad_start(&ctx, Viewer);
            }
        });
        app.retire_context(old, "picker-owner-test", |_| ())
            .unwrap();
        deliver(&mut app, &ctx);
        assert!(app.gamepad_favorite_picker.is_none());
        let new = app.build_window_context_for_test(121299, |_| {});
        assert_ne!(old, new);
    }
}

#[test]
fn d3_picker_presentation_change_uses_current_viewport_without_changing_owner() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = super::d3_tests::native_picker_app();
    let owner = app.gamepad_favorite_picker.as_ref().unwrap().owner;
    assert!(app.favorite_picker_valid(Viewer, egui::ViewportId::ROOT));
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    assert_eq!(app.gamepad_favorite_picker.as_ref().unwrap().owner, owner);
    assert!(app.favorite_picker_valid(Viewer, app.fullscreen_viewport_id()));
    assert!(!app.favorite_picker_valid(Viewer, egui::ViewportId::ROOT));
}
