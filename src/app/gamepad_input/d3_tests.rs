use super::*;
use crate::assigned_route::{AssignmentInput, canonical};
use crate::keymap::{KeyContext, KeyTrigger, Keymap, OperationScreenId as Screen};

const ROWS: &[(KeyAction, RingActionId)] = &[
    (KeyAction::GridMinimizeWindow, RingActionId::MinimizeWindow),
    (
        KeyAction::GridCloseMainWindow,
        RingActionId::CloseMainWindow,
    ),
    (
        KeyAction::GridQuitApplication,
        RingActionId::QuitApplication,
    ),
    (
        KeyAction::GridToggleSnapshotLock,
        RingActionId::GridToggleSnapshotLock,
    ),
    (KeyAction::GridScrollTop, RingActionId::GridScrollTop),
    (KeyAction::GridScrollBottom, RingActionId::GridScrollBottom),
    (
        KeyAction::GridOpenFavoritePicker,
        RingActionId::CycleFavorite,
    ),
    (KeyAction::FsMinimizeWindow, RingActionId::MinimizeWindow),
    (KeyAction::FsQuitApplication, RingActionId::QuitApplication),
    (KeyAction::FsOpenFavoritePicker, RingActionId::CycleFavorite),
    (KeyAction::FsZoomModeToggle, RingActionId::ImageZoomMode),
];

fn raw(key: egui::Key, repeat: bool) -> egui::RawInput {
    egui::RawInput {
        focused: true,
        events: vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    }
}

#[test]
fn d3_names_context_defaults_and_legacy_round_trip() {
    for (key, legacy) in ROWS {
        assert_eq!(KeyAction::from_ini_name(key.ini_name()), Some(*key));
        assert_eq!(key.trigger(), KeyTrigger::Press);
        assert!(
            !crate::operation_script::ALLOWED_OPERATIONS
                .iter()
                .any(|op| op.action == *key)
        );
        assert!(key.default_chords().is_empty());
        assert_eq!(
            key.description(),
            legacy.label_for_context(RingShortcutContext::Grid)
        );
        let expected_context = if key.ini_name().starts_with("Grid") {
            KeyContext::Grid
        } else if *key == KeyAction::FsZoomModeToggle {
            KeyContext::FsImage
        } else {
            KeyContext::FsCommon
        };
        assert_eq!(key.context(), expected_context);
        for &screen in crate::assigned_route::action_screens(*key) {
            for input in AssignmentInput::all() {
                let saved = canonical(RingActionId::Key(*key), screen, input);
                assert_eq!(saved, *legacy, "{key:?}/{screen:?}/{input:?}");
                let json = serde_json::to_string(&saved).unwrap();
                assert_eq!(json, serde_json::to_string(legacy).unwrap());
                assert_eq!(serde_json::from_str::<RingActionId>(&json).unwrap(), saved);
            }
        }
        for screen in
            Screen::all().filter(|screen| screen.is_edit() || *screen == Screen::PageOverview)
        {
            assert!(!crate::assigned_route::action_screens(*key).contains(&screen));
            assert!(!crate::assigned_route::runtime_action_allowed(
                &RingActionId::Key(*key),
                screen,
                AssignmentInput::Ring
            ));
        }
    }
    let before = crate::ring_shortcut::RingShortcutSettings::default();
    let json = serde_json::to_string(&before).unwrap();
    let after: crate::ring_shortcut::RingShortcutSettings = serde_json::from_str(&json).unwrap();
    assert_eq!(serde_json::to_string(&after).unwrap(), json);
}

crate::test_parts::in_parts!(d3_key_and_assignment_call_one_shared_body => body_part [d3_minimize d3_close d3_quit d3_lock d3_top d3_bottom d3_favorite d3_fs_minimize d3_fs_quit d3_fs_favorite d3_zoom]);
fn body_part(part: usize, _: usize) {
    let _serial = crate::key_input::lock_test_input();
    let (key, legacy) = &ROWS[part];
    let grid = key.context() == KeyContext::Grid;
    for mode in 0..if grid || *key == KeyAction::FsZoomModeToggle {
        1
    } else {
        6
    } {
        let mut traces = Vec::new();
        for entry in 0..3 {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            app.items = vec![GridItem::Image(app.tmp.path().join("page.png"))];
            app.visible_indices = vec![0];
            app.selected = Some(0);
            app.rebuild_page_identities_for_test();
            let context = if grid {
                RingShortcutContext::Grid
            } else {
                app.fullscreen_idx = Some(0);
                if mode == 0 {
                    RingShortcutContext::ImageFullscreen
                } else {
                    let path =
                        app.tmp
                            .path()
                            .join(if mode == 3 { "sound.flac" } else { "video.mp4" });
                    app.items[0] = if mode == 3 {
                        GridItem::Audio(path.clone())
                    } else {
                        GridItem::Video(path.clone())
                    };
                    let mut player =
                        crate::video::VideoPlayer::stream_ready_disconnected_for_test(path);
                    if mode < 4 {
                        drop(player.take_native_output());
                    }
                    app.fs_cache.insert(
                        0,
                        FsCacheEntry::Video {
                            player: Box::new(player),
                            load_seq: 0,
                        },
                    );
                    if mode == 2 || mode == 5 {
                        app.video_audio_mode = Some(0);
                    }
                    if mode == 5 {
                        app.video_audio_vst = Some(crate::app::VideoAudioVstState {
                            fs_idx: 0,
                            phase: crate::app::VideoAudioVstPhase::Active,
                        });
                        app.fs_video_player(0)
                            .unwrap()
                            .set_native_presenter_hwnd_for_test(0x1234);
                    }
                    RingShortcutContext::VideoFullscreen
                }
            };
            app.keymap = Keymap::from_ini_str(&format!(
                "[{}]\n{} = F16\n",
                key.context().ini_name(),
                key.ini_name()
            ));
            app.rebuild_page_identities_for_test();
            let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::F16, false), |ctx| {
                    if entry == 0 {
                        app.apply_ring_action(ctx, context, legacy.clone(), "d3-test");
                    } else if entry == 1 {
                        app.apply_ring_action(ctx, context, RingActionId::Key(*key), "d3-assigned");
                    } else if grid {
                        app.handle_keyboard(ctx);
                    } else if mode >= 4 {
                        app.handle_native_video_window_event(
                            ctx,
                            0,
                            crate::video::native_window::NativeVideoWindowEvent::KeyDown(
                                crate::video::native_window::NativeVideoKeyEvent {
                                    receipt: crate::mouse_seek_debug::test_receipt(1212),
                                    virtual_key: 0x7f,
                                    scan_code: 0,
                                    extended: false,
                                    shift: false,
                                    ctrl: false,
                                    alt: false,
                                    repeat: false,
                                },
                            ),
                        );
                    } else {
                        app.handle_fs_key_input(ctx, 0, false);
                    }
                })
                .drop_without_applying_deltas();
            });
            let trace: Vec<_> = effects
                .into_iter()
                .filter(|s| s.starts_with("d3:"))
                .collect();
            assert_eq!(trace.len(), 1, "{key:?}/mode={mode}/entry={entry}");
            traces.push(trace);
        }
        assert_eq!(traces[0], traces[1]);
        assert_eq!(traces[0], traces[2]);
    }
}

#[test]
fn d3_window_commands_are_requests_without_moving_windows() {
    for (key, minimize, quit) in [
        (KeyAction::GridMinimizeWindow, true, false),
        (KeyAction::FsMinimizeWindow, true, false),
        (KeyAction::GridCloseMainWindow, false, false),
        (KeyAction::GridQuitApplication, false, true),
        (KeyAction::FsQuitApplication, false, true),
    ] {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let output = crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
            app.execute_d3_key_action(ctx, key);
        });
        let commands: Vec<_> = output
            .viewport_output
            .values()
            .flat_map(|v| &v.commands)
            .collect();
        assert_eq!(
            commands
                .iter()
                .filter(|c| if minimize {
                    matches!(c, egui::ViewportCommand::Minimized(true))
                } else {
                    matches!(c, egui::ViewportCommand::Close)
                })
                .count(),
            1
        );
        assert_eq!(
            app.shutdown_requested
                .load(std::sync::atomic::Ordering::SeqCst),
            quit
        );
        output.drop_without_applying_deltas();
    }
}

#[test]
fn d3_picker_keys_share_pad_selection_and_claim_repeats() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    for n in 0..3 {
        let path = app.tmp.path().join(n.to_string());
        app.settings
            .favorites
            .push(crate::settings::FavoriteEntry::new(n.to_string(), path));
    }
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::Enter, false), |ctx| {
        app.handle_gamepad_start(ctx);
        assert!(
            App::take_d3_picker_keys(ctx).is_empty(),
            "opening Enter was retained"
        );
    })
    .drop_without_applying_deltas();
    for (key, repeat, expected) in [
        (egui::Key::ArrowDown, false, 1),
        (egui::Key::ArrowDown, true, 2),
        (egui::Key::ArrowUp, false, 1),
    ] {
        crate::test_ui::run_1212_pass(&ctx, raw(key, repeat), |ctx| {
            assert!(app.handle_d3_favorite_picker_keys(ctx).is_some());
            assert_eq!(
                app.gamepad_favorite_picker
                    .as_ref()
                    .unwrap()
                    .favorites
                    .selected,
                expected
            );
            assert!(App::take_d3_picker_keys(ctx).is_empty());
            assert!(!ctx.input(|i| i.key_pressed(key)));
        })
        .drop_without_applying_deltas();
    }
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::Enter, true), |ctx| {
        assert!(app.handle_d3_favorite_picker_keys(ctx).unwrap().is_none());
        assert!(app.gamepad_favorite_picker.is_some());
    })
    .drop_without_applying_deltas();
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::Escape, false), |ctx| {
        app.handle_d3_favorite_picker_keys(ctx);
        assert!(app.gamepad_favorite_picker.is_none());
        assert!(App::take_d3_picker_keys(ctx).is_empty());
    })
    .drop_without_applying_deltas();
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::ArrowDown, false), |ctx| {
        assert!(app.handle_d3_favorite_picker_keys(ctx).is_none());
        assert!(ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)));
    })
    .drop_without_applying_deltas();
}

#[test]
fn d3_picker_tabs_confirm_and_arrow_assignment_precedence() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    let target = app.tmp.path().join("favorite");
    app.settings
        .favorites
        .push(crate::settings::FavoriteEntry::new(
            "test".into(),
            target.clone(),
        ));
    app.settings
        .smart_folders
        .push(crate::settings::SmartFolderDefinition::new("smart".into()));
    app.keymap = Keymap::from_ini_str("[Grid]\nGridQuitApplication = Right\n");
    crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
        app.handle_gamepad_start(ctx);
    })
    .drop_without_applying_deltas();
    for (key, expected) in [
        (
            egui::Key::ArrowRight,
            GamepadFavoritePickerTab::SmartFolders,
        ),
        (egui::Key::ArrowLeft, GamepadFavoritePickerTab::Favorites),
    ] {
        crate::test_ui::run_1212_pass(&ctx, raw(key, false), |ctx| {
            app.input_root_keyboard(ctx);
            assert_eq!(app.gamepad_favorite_picker.as_ref().unwrap().tab, expected);
            assert!(
                !app.shutdown_requested
                    .load(std::sync::atomic::Ordering::SeqCst)
            );
            assert!(
                !app.keymap
                    .consume_action_no_repeat(ctx, KeyAction::GridQuitApplication)
            );
        })
        .drop_without_applying_deltas();
    }
    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::Enter, false), |ctx| {
        let (nav, _, _) = app.input_root_keyboard(ctx);
        assert!(matches!(nav, Some(AddressBarNav::WorkerFavorite(path)) if path == target));
        assert!(app.gamepad_favorite_picker.is_none());
        assert!(App::take_d3_picker_keys(ctx).is_empty());
    })
    .drop_without_applying_deltas();
}

#[test]
fn d3_picker_other_viewport_and_ime_do_not_receive_keys() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    let target = app.tmp.path().to_owned();
    app.settings
        .favorites
        .push(crate::settings::FavoriteEntry::new("test".into(), target));
    crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
        app.handle_gamepad_start(ctx);
    })
    .drop_without_applying_deltas();
    let mut other = raw(egui::Key::Escape, false);
    other.viewport_id = egui::ViewportId::from_hash_of("d3-other-window");
    other.viewports.entry(other.viewport_id).or_default();
    crate::test_ui::run_1212_pass(&ctx, other, |ctx| {
        assert!(app.handle_d3_favorite_picker_keys(ctx).is_none());
        assert!(app.gamepad_favorite_picker.is_some());
        assert!(ctx.input(|i| i.key_pressed(egui::Key::Escape)));
    })
    .drop_without_applying_deltas();
    let mut ime = raw(egui::Key::Escape, false);
    ime.events
        .insert(0, egui::Event::Ime(egui::ImeEvent::Enabled));
    ime.events.insert(
        1,
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "あ".into(),
            active_range_chars: None,
        }),
    );
    crate::test_ui::run_1212_pass(&ctx, ime, |ctx| {
        assert!(app.ime_input_active(ctx));
        assert!(app.handle_d3_favorite_picker_keys(ctx).is_none());
        assert!(app.gamepad_favorite_picker.is_some());
    })
    .drop_without_applying_deltas();
}

#[test]
fn d3_grid_physical_press_repeat_and_modal_admission() {
    let _serial = crate::key_input::lock_test_input();
    for &(key, _) in &ROWS[..7] {
        for blocked in [false, true] {
            let mut app = crate::app::setup_app_for_test();
            let ctx = egui::Context::default();
            app.keymap = Keymap::from_ini_str(&format!("[Grid]\n{} = F16\n", key.ini_name()));
            app.show_preferences = blocked;
            for repeat in [false, true] {
                let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
                    crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::F16, repeat), |ctx| {
                        app.handle_keyboard(ctx);
                    })
                    .drop_without_applying_deltas();
                });
                assert_eq!(
                    effects.iter().filter(|s| s.starts_with("d3:")).count(),
                    usize::from(!blocked && !repeat),
                    "{key:?}/{blocked}/{repeat}"
                );
            }
        }
    }
}

#[test]
fn d3_all_eleven_bindings_claim_hold_without_reexecution() {
    let _serial = crate::key_input::lock_test_input();
    for (key, _) in ROWS {
        let map = Keymap::from_ini_str(&format!(
            "[{}]\n{} = F16\n",
            key.context().ini_name(),
            key.ini_name()
        ));
        let ctx = egui::Context::default();
        for repeat in [false, true, true] {
            crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::F16, repeat), |ctx| {
                assert_eq!(
                    map.consume_action_no_repeat(ctx, *key),
                    !repeat,
                    "{key:?}/{repeat}"
                );
                assert!(
                    !map.consume_action_no_repeat(ctx, *key),
                    "same press consumed twice: {key:?}"
                );
            })
            .drop_without_applying_deltas();
        }
    }
}

#[test]
fn d3_fullscreen_edit_screen_rejects_new_press_actions() {
    let _serial = crate::key_input::lock_test_input();
    for (key, _) in ROWS
        .iter()
        .filter(|(key, _)| key.context() != KeyContext::Grid)
    {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.items = vec![GridItem::Image(app.tmp.path().join("page.png"))];
        app.fullscreen_idx = Some(0);
        app.conceal_mode = true;
        app.rebuild_page_identities_for_test();
        app.keymap = Keymap::from_ini_str(&format!(
            "[{}]\n{} = F16\n",
            key.context().ini_name(),
            key.ini_name()
        ));
        let (_, effects) = crate::ui_fullscreen::root_key_effect_probe::capture(|| {
            crate::test_ui::run_1212_pass(&ctx, raw(egui::Key::F16, false), |ctx| {
                app.handle_fs_key_input(ctx, 0, false);
            })
            .drop_without_applying_deltas();
        });
        assert!(!effects.iter().any(|s| s.starts_with("d3:")), "{key:?}");
    }
}
