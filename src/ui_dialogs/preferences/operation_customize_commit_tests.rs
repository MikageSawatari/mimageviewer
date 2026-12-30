//! 三者解決を残すための単体回帰。複数の編集 state や外部更新を直接作るケースは、
//! §1.1018 段4の入口排他後は製品の UI では起きない併存を検査している。
//! 現在のグループ単位の解決を維持する検査であり、併存を許す仕様や、別項目同士の
//! 更新を細かい粒度で合成する仕様を要求するものではない。

use super::tests::preferences_state_for_test;
use super::*;
use crate::operation_customize_share::OperationCustomizeBundle;
use crate::settings::FullscreenPrimaryClickMode;

#[cfg(windows)]
#[test]
fn seekbar_wheel_both_dialog_commits_publish_policy_to_open_video() {
    use crate::fs_animation::FsCacheEntry;
    use crate::grid_item::{GridItem, ThumbnailState};
    use crate::video::VideoPlayer;
    for preferences in [false, true] {
        for edited in [(false, 5), (false, 37), (true, 37)] {
            let ctx = egui::Context::default();
            let mut app = crate::app::setup_app_for_test();
            let path = app.tmp.path().join("seekbar-policy.mp4");
            app.items = vec![GridItem::Video(path.clone())];
            app.thumbnails = vec![ThumbnailState::Pending];
            app.fullscreen_idx = Some(0);
            let mut player = VideoPlayer::stream_ready_disconnected_for_test(path);
            let probe = player.install_native_ui_probe_for_test();
            app.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            app.sync_all_native_chrome_policy();
            let initial = probe.drain_chrome_snapshots();
            let initial = initial
                .last()
                .expect("initial policy reaches open player")
                .policy;
            assert_eq!(
                (initial.seekbar_wheel_reverse, initial.seekbar_wheel_pixels),
                (true, 5)
            );

            let mut state = preferences_state_for_test(&app.settings);
            state
                .settings
                .ring_shortcuts
                .set_seekbar_wheel_settings(edited);
            if preferences {
                app.pref_state = Some(Box::new(state));
                app.apply_preferences_dialog(&ctx);
            } else {
                app.apply_operation_customize_state(Box::new(state));
            }

            // Inspect the actual command sent to the already-open output;
            // recomputing App's snapshot here would hide missing publication.
            let published = probe.drain_chrome_snapshots();
            let policy = published
                .last()
                .expect("OK must publish the new policy without reopening video")
                .policy;
            assert_eq!(
                (policy.seekbar_wheel_reverse, policy.seekbar_wheel_pixels),
                edited,
                "preferences={preferences}"
            );
            assert_ne!(policy, initial);
        }
    }
}

#[test]
fn seekbar_wheel_edit_commit_and_cursor_effect_in_preferences() {
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    let state = preferences_state_for_test(&app.settings);
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(640.0, 600.0))
        .build_ui_state(
            move |ui, state: &mut PreferencesState| {
                draw_video_normal_wheel_action_settings(ui, &mut state.settings);
            },
            state,
        );
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "シークバーの上のホイール")
        .click();
    harness.run();
    harness.get_by_label("上へ回すと右").click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "1 回で動く幅:")
        .focus();
    harness.run();
    harness.get_by_label("1 回で動く幅:").type_text("17");
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    let edited = harness.state().settings.clone();
    // The dialog's OK path receives the draft produced by real widgets.
    let mut state = preferences_state_for_test(&app.settings);
    state.settings = edited;
    app.pref_state = Some(Box::new(state));
    app.apply_preferences_dialog(&harness.ctx);
    assert_eq!(
        app.settings.ring_shortcuts.seekbar_wheel_settings(),
        (false, 17)
    );
    assert_eq!(
        Settings::load().ring_shortcuts.seekbar_wheel_settings(),
        (false, 17)
    );
    let ring = &app.settings.ring_shortcuts;
    for (shift, ctrl, expected) in [(false, false, 17), (true, false, 34), (true, true, 1)] {
        let mut remainder = crate::seekbar_wheel::WheelRemainder::default();
        assert_eq!(
            crate::seekbar_wheel::seek_pixels(
                &mut remainder,
                120.0,
                ring.seekbar_wheel_reverse,
                ring.seekbar_wheel_pixels,
                shift,
                ctrl,
            ),
            expected
        );
    }
}

#[test]
fn seekbar_wheel_pair_merges_independently_from_ring_and_normal_wheel() {
    for preferences in [false, true] {
        for edited in [(false, 5), (true, 5), (false, 17)] {
            let mut app = crate::app::setup_app_for_test();
            let mut state = preferences_state_for_test(&app.settings);
            state
                .settings
                .ring_shortcuts
                .set_seekbar_wheel_settings(edited);
            app.settings
                .ring_shortcuts
                .set_seekbar_wheel_settings((true, 23));
            app.settings.ring_shortcuts.mouse_ring_help_visible = false;
            app.settings.ring_shortcuts.video_normal_wheel_seek_secs = 41;
            let expected = if edited == (true, 5) {
                (true, 23)
            } else {
                edited
            };
            if preferences {
                prepare_preferences_state_settings_for_commit(&mut state, &mut app.settings);
                assert_eq!(
                    state.settings.ring_shortcuts.seekbar_wheel_settings(),
                    expected
                );
                assert!(!state.settings.ring_shortcuts.mouse_ring_help_visible);
                assert_eq!(
                    state.settings.ring_shortcuts.video_normal_wheel_seek_secs,
                    41
                );
            } else {
                app.apply_operation_customize_state(Box::new(state));
                assert_eq!(
                    app.settings.ring_shortcuts.seekbar_wheel_settings(),
                    expected
                );
                assert!(!app.settings.ring_shortcuts.mouse_ring_help_visible);
                assert_eq!(app.settings.ring_shortcuts.video_normal_wheel_seek_secs, 41);
            }
        }
    }
}

mod gpu_tests {
    use super::*;

    fn seekbar_settings_snapshot(name: &str) {
        let settings = Settings::default();
        let state = preferences_state_for_test(&settings);
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::os_theme::apply_resolved(ctx, crate::os_theme::ResolvedTheme::Dark);
                crate::ui_fonts::configure_fonts(ctx);
            })
            .with_size(egui::vec2(680.0, 1800.0))
            .build_ui_state(
                move |ui, state: &mut PreferencesState| {
                    pages::page_video(ui, state);
                },
                state,
            );
        harness.run();
        harness.snapshot(name);
    }

    #[test]
    fn seekbar_wheel_preferences_video_snapshot_dark() {
        seekbar_settings_snapshot("seekbar_wheel_preferences_video_dark");
    }
}

#[test]
fn preferences_operation_customize_commit_covers_every_bundle_setting() {
    let defaults = OperationCustomizeBundle::defaults();
    let changed = changed_operation_bundle();

    // An added bundle setting must also have a non-default regression fixture.
    let default_values = serde_json::to_value(&defaults).unwrap();
    let changed_values = serde_json::to_value(&changed).unwrap();
    for (field, value) in changed_values.as_object().unwrap() {
        if matches!(
            field.as_str(),
            "format" | "format_version" | "app_version" | "exported_at" | "label"
        ) {
            continue;
        }
        assert_ne!(value, &default_values[field], "add a fixture for {field}");
    }

    let mut live = Settings::default();
    let mut draft = preferences_state_for_test(&live);
    changed.apply_to(&mut live);
    let mut expected = changed;
    expected.menu_layout = draft.settings.menu_layout.clone();
    expected.context_menu_layout = draft.settings.context_menu_layout.clone();
    prepare_preferences_state_settings_for_commit(&mut draft, &mut live);
    assert!(OperationCustomizeBundle::from_settings(&draft.settings).settings_eq(&expected));
}

fn changed_operation_bundle() -> OperationCustomizeBundle {
    let mut changed = OperationCustomizeBundle::defaults();
    // Model current settings after startup migration. Settings::load() marks
    // legacy keymap migration complete and rewrites mouse button profiles when
    // mouse_nav_prompt_done is false; that is separate from commit persistence.
    changed.keymap.legacy_ini_migration_done = true;
    changed.ring_shortcuts.mouse_nav_prompt_done = true;
    changed.keymap.overrides = vec![crate::keymap::KeyBindingOverride {
        action: "GridPin".into(),
        chords: vec!["Q".into()],
    }];
    changed.ring_shortcuts.mouse_ring_help_visible = false;
    changed.ring_shortcuts.video_normal_wheel_action =
        crate::ring_shortcut::VideoNormalWheelActionId::Seek;
    changed.ring_shortcuts.video_normal_wheel_seek_secs = 17;
    changed.ring_shortcuts.video_normal_wheel_alt_seek_secs = 23;
    changed
        .ring_shortcuts
        .set_seekbar_wheel_settings((false, 37));
    changed
        .menu_layout
        .hidden_commands
        .push("SettingsOperationCustomize".into());
    changed.context_menu_layout.set_visible(
        crate::context_menu_model::ContextMenuItemId::CopyPath,
        false,
    );
    changed.gamepad_enabled = false;
    changed.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
    changed
}

#[test]
fn preferences_operation_customize_external_bundle_survives_untouched_ok() {
    let mut app = crate::app::setup_app_for_test();
    app.operation_customize_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    app.show_operation_customize = true;
    let imported = changed_operation_bundle();
    // The same live apply boundary as Settings Restore import/reset completion.
    app.apply_operation_customize_bundle(imported.clone());

    let state = app.operation_customize_state.take().unwrap();
    app.apply_operation_customize_state(state);
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&imported));
    // Verify the actual saved values through a separate connection before
    // Settings::load() runs startup migrations and their optional writeback.
    assert_eq!(crate::data_dir::get().as_path(), app.tmp.path());
    let persisted = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert!(OperationCustomizeBundle::from_settings(&persisted).settings_eq(&imported));
    assert!(OperationCustomizeBundle::from_settings(&Settings::load()).settings_eq(&imported));
}

#[test]
fn preferences_operation_customize_external_bundle_closes_without_discard_prompt() {
    let mut app = crate::app::setup_app_for_test();
    app.operation_customize_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    app.show_operation_customize = true;
    let imported = changed_operation_bundle();
    app.apply_operation_customize_bundle(imported.clone());

    let mut h = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(
            |ui, app: &mut &mut crate::app::App| app.show_operation_customize_dialog(ui.ctx()),
            &mut *app,
        );
    h.run_steps(4);
    {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("変更を捨てて閉じる").click();
    }
    h.run_steps(4);
    drop(h);
    assert!(
        !app.operation_customize_state
            .as_ref()
            .is_some_and(|s| matches!(
                s.operation_screen.small,
                crate::ui_dialogs::preferences::operation_customize::screen::SmallWindow::Confirm(
                    crate::ui_dialogs::preferences::operation_customize::screen::Confirm::Discard
                )
            ))
    );
    assert!(!app.show_operation_customize);
    assert!(app.operation_customize_state.is_none());
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&imported));
}

#[test]
fn preferences_operation_customize_local_wheel_edit_keeps_external_ring_changes() {
    let mut app = crate::app::setup_app_for_test();
    let mut operation = preferences_state_for_test(&app.settings);
    operation.settings.ring_shortcuts.video_normal_wheel_action =
        crate::ring_shortcut::VideoNormalWheelActionId::AdjustVolume;
    let wheel = operation
        .settings
        .ring_shortcuts
        .video_normal_wheel_settings();
    let mut expected = changed_operation_bundle();
    app.apply_operation_customize_bundle(expected.clone());
    expected
        .ring_shortcuts
        .set_video_normal_wheel_settings(wheel);

    app.apply_operation_customize_state(Box::new(operation));
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&expected));
}

#[test]
fn preferences_operation_customize_edited_groups_win_over_external_bundle() {
    let mut app = crate::app::setup_app_for_test();
    let mut operation = preferences_state_for_test(&app.settings);
    changed_operation_bundle().apply_to(&mut operation.settings);
    let mut imported = OperationCustomizeBundle::from_settings(&app.settings);
    imported.keymap.overrides = vec![crate::keymap::KeyBindingOverride {
        action: "GridPin".into(),
        chords: vec!["F13".into()],
    }];
    imported.ring_shortcuts.mouse_gesture_help_visible = false;
    app.apply_operation_customize_bundle(imported.clone());
    let mut expected = OperationCustomizeBundle::from_settings(&operation.settings);
    expected.menu_layout = imported.menu_layout;
    expected.context_menu_layout = imported.context_menu_layout;
    app.operation_customize_state = Some(Box::new(operation));
    assert!(app.operation_customize_dialog_has_unsaved_changes());

    let operation = app.operation_customize_state.take().unwrap();
    app.apply_operation_customize_state(operation);
    assert!(OperationCustomizeBundle::from_settings(&app.settings).settings_eq(&expected));
}

#[test]
fn preferences_operation_customize_gamepad_disabled_survives_ok() {
    let mut app = crate::app::setup_app_for_test();
    app.settings.gamepad_enabled = true;
    app.pref_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    let mut operation = preferences_state_for_test(&app.settings);
    operation.settings.gamepad_enabled = false;
    app.apply_operation_customize_state(Box::new(operation));
    assert!(!app.preferences_dialog_has_unsaved_changes());

    app.commit_preferences_dialog(&egui::Context::default());
    assert!(!app.settings.gamepad_enabled);
    assert!(!Settings::load().gamepad_enabled);
}

#[test]
fn preferences_operation_customize_primary_click_live_change_survives_ok() {
    let mut app = crate::app::setup_app_for_test();
    app.settings.fullscreen_primary_click = FullscreenPrimaryClickMode::PageTurn;
    app.pref_state = Some(Box::new(preferences_state_for_test(&app.settings)));
    let mut operation = preferences_state_for_test(&app.settings);
    operation.settings.fullscreen_primary_click = FullscreenPrimaryClickMode::DoubleClickClose;
    app.apply_operation_customize_state(Box::new(operation));
    assert!(!app.preferences_dialog_has_unsaved_changes());

    app.commit_preferences_dialog(&egui::Context::default());
    assert_eq!(
        app.settings.fullscreen_primary_click,
        FullscreenPrimaryClickMode::DoubleClickClose
    );
    assert_eq!(
        Settings::load().fullscreen_primary_click,
        FullscreenPrimaryClickMode::DoubleClickClose
    );
}

#[test]
fn preferences_operation_customize_primary_click_resolves_all_session_values() {
    let modes = [
        FullscreenPrimaryClickMode::PageTurn,
        FullscreenPrimaryClickMode::DoubleClickClose,
    ];
    for initial in modes {
        for edited in modes {
            for current in modes {
                let mut live = Settings::default();
                live.fullscreen_primary_click = initial;
                let mut draft = preferences_state_for_test(&live);
                assert_eq!(draft.initial_fullscreen_primary_click, initial);
                draft.settings.fullscreen_primary_click = edited;
                live.fullscreen_primary_click = current;
                prepare_preferences_state_settings_for_commit(&mut draft, &mut live);
                assert_eq!(
                    draft.settings.fullscreen_primary_click,
                    if edited == initial { current } else { edited },
                    "initial={initial:?}, edited={edited:?}, live={current:?}"
                );
            }
        }
    }
}

#[test]
fn operation_screen_reset_all_and_save_preserve_preferences_owned_menus() {
    use egui_kittest::kittest::{NodeT, Queryable};
    let mut app = crate::app::setup_app_for_test();
    changed_operation_bundle().apply_to(&mut app.settings);
    let menu = app.settings.menu_layout.clone();
    let context_menu = app.settings.context_menu_layout.clone();
    app.show_operation_customize = true;
    let mut h = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(1400.0, 900.0))
        .build_ui_state(|ui, app| app.show_operation_customize_dialog(ui.ctx()), app);
    h.run_steps(6);
    h.get_by_label("動きの設定").click();
    h.run_steps(4);
    h.get_by_label("操作の設定をすべて戻す…").scroll_to_me();
    h.run_steps(40);
    h.get_by_label("操作の設定をすべて戻す…").click();
    h.run_steps(4);
    assert!(!h.query_all_by_role(egui::accesskit::Role::Label).any(|n| {
        n.accesskit_node()
            .value()
            .is_some_and(|text| text.contains("メニューの設定"))
    }));
    h.get_by_label("戻す").click();
    h.run_steps(4);
    let state = h.state().operation_customize_state.as_ref().unwrap();
    assert_eq!(state.settings.menu_layout, menu);
    assert_eq!(state.settings.context_menu_layout, context_menu);
    h.get_by_label("保存して閉じる").click();
    h.run_steps(4);
    assert!(!h.state().show_operation_customize);
    let persisted = crate::settings_db::SettingsDb::open(h.state().tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(persisted.menu_layout, menu);
    assert_eq!(persisted.context_menu_layout, context_menu);
}

#[cfg(windows)]
#[test]
fn frame_jump_1354_edit_ok_and_execute() {
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    let state = preferences_state_for_test(&app.settings);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(800.0, 400.0))
        .build_ui_state(
            |ui, state: &mut PreferencesState| {
                pages::draw_video_frame_jump_settings(ui, &mut state.settings);
            },
            state,
        );
    h.run();
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "小")
        .focus();
    h.run();
    h.get_by_label("小").type_text("17");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    let mut state = preferences_state_for_test(&app.settings);
    state.settings = h.state().settings.clone();
    app.pref_state = Some(Box::new(state));
    app.apply_preferences_dialog(&h.ctx);
    assert_eq!(app.settings.video_frame_jump_small_frames, 17);
    assert_eq!(Settings::load().video_frame_jump_small_frames, 17);
    let player = crate::video::VideoPlayer::stream_ready_disconnected_for_test(
        app.tmp.path().join("jump.mp4"),
    );
    app.items = vec![crate::grid_item::GridItem::Video(player.path().clone())];
    app.rebuild_page_identities_for_test();
    app.fullscreen_idx = Some(0);
    app.fs_cache.insert(
        0,
        crate::fs_animation::FsCacheEntry::Video {
            player: Box::new(player),
            load_seq: 0,
        },
    );
    let execution_ctx = egui::Context::default();
    let moves = crate::video::frame_jump_player_tests::capture_frame_moves(|| {
        use crate::app::assigned_action::{AssignedPress, AssignedSurface, RingScriptPhase};
        let result = app.run_assigned_native_video_action(
            &execution_ctx,
            AssignedPress {
                screen: crate::keymap::OperationScreenId::Video,
                surface: AssignedSurface::NativeVideo,
                action: crate::keymap::KeyAction::VideoFrameJumpForwardSmall,
                operation_id: None,
                repeat: false,
                source: "frame_jump_1354_preferences",
            },
            RingScriptPhase::BeforeRender,
        );
        assert!(!matches!(
            result,
            crate::app::assigned_action::AssignedOutcome::Rejected(_)
        ));
    });
    assert_eq!(moves, vec![(1, 17)]);
}

#[test]
fn frame_jump_1354_out_of_range_draft_shows_the_count_in_use_and_edits_clamp() {
    use egui_kittest::kittest::Queryable;
    let app = crate::app::setup_app_for_test();
    let mut state = preferences_state_for_test(&app.settings);
    state.settings.video_frame_jump_small_frames = 0;
    state.settings.video_frame_jump_large_frames = 301;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(800.0, 400.0))
        .build_ui_state(
            |ui, state: &mut PreferencesState| {
                pages::draw_video_frame_jump_settings(ui, &mut state.settings);
            },
            state,
        );
    // Same as the relative seek fields: the draft becomes the count already in use.
    h.run();
    assert_eq!(h.state().settings.video_frame_jump_small_frames, 1);
    assert_eq!(h.state().settings.video_frame_jump_large_frames, 300);
    for (label, text) in [("小", "0"), ("大", "301")] {
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
            .focus();
        h.run();
        h.get_by_label(label).type_text(text);
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.state().settings.video_frame_jump_small_frames, 1);
        assert_eq!(h.state().settings.video_frame_jump_large_frames, 300);
    }
}

#[test]
fn page_jump_1312_out_of_range_draft_shows_the_count_in_use_and_edits_clamp() {
    use egui_kittest::kittest::Queryable;
    let app = crate::app::setup_app_for_test();
    let mut state = preferences_state_for_test(&app.settings);
    state.settings.fullscreen_page_jump_small_pages = 0;
    state.settings.fullscreen_page_jump_large_pages = 10000;
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(800.0, 400.0))
        .build_ui_state(
            |ui, state: &mut PreferencesState| {
                pages::draw_fullscreen_page_jump_settings(ui, &mut state.settings);
            },
            state,
        );
    // Same as the relative seek fields: the draft becomes the count already in use.
    h.run();
    assert_eq!(h.state().settings.fullscreen_page_jump_small_pages, 1);
    assert_eq!(h.state().settings.fullscreen_page_jump_large_pages, 9999);
    for (label, text) in [("小", "0"), ("大", "10000")] {
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
            .focus();
        h.run();
        h.get_by_label(label).type_text(text);
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(h.state().settings.fullscreen_page_jump_small_pages, 1);
        assert_eq!(h.state().settings.fullscreen_page_jump_large_pages, 9999);
    }
}

#[cfg(windows)]
#[test]
fn page_jump_1312_edit_ok_save_and_assigned_execute() {
    use egui_kittest::kittest::Queryable;
    let mut app = crate::app::setup_app_for_test();
    let state = preferences_state_for_test(&app.settings);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(800.0, 400.0))
        .build_ui_state(
            |ui, state: &mut PreferencesState| {
                pages::draw_fullscreen_page_jump_settings(ui, &mut state.settings);
            },
            state,
        );
    h.run();
    let before = h
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "中")
        .rect();
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "小")
        .focus();
    h.run();
    h.get_by_label("小").type_text("17");
    h.run();
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "中")
            .rect(),
        before
    );
    h.key_press(egui::Key::Enter);
    h.run();
    let mut state = preferences_state_for_test(&app.settings);
    state.settings = h.state().settings.clone();
    app.pref_state = Some(Box::new(state));
    app.apply_preferences_dialog(&h.ctx);
    assert_eq!(Settings::load().fullscreen_page_jump_small_pages, 17);
    app.items = (0..30)
        .map(|i| crate::grid_item::GridItem::Image(app.tmp.path().join(format!("{i}.png"))))
        .collect();
    app.visible_indices = (0..30).collect();
    app.details_order = (0..30).collect();
    app.rebuild_page_identities_for_test();
    app.fullscreen_idx = Some(1);
    let ctx = egui::Context::default();
    crate::test_ui::run_1212_pass(
        &ctx,
        egui::RawInput {
            focused: true,
            ..Default::default()
        },
        |ctx| {
            use crate::app::assigned_action::{
                AssignedOutcome, AssignedPress, AssignedSurface, RingScriptPhase,
            };
            let result = app.run_assigned_action(
                ctx,
                AssignedPress {
                    screen: crate::keymap::OperationScreenId::Image,
                    surface: AssignedSurface::Image,
                    action: crate::keymap::KeyAction::FsPageJumpForwardSmall,
                    operation_id: None,
                    repeat: false,
                    source: "page1312-preferences",
                },
                RingScriptPhase::DrawOwned,
            );
            let AssignedOutcome::Fullscreen { action, .. } = result else {
                panic!("page jump rejected");
            };
            assert_eq!(action.jump_to, Some(18));
        },
    )
    .drop_without_applying_deltas();
}
