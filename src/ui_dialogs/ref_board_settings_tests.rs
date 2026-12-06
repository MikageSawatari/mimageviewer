use super::*;
use crate::ref_board::hotkey::Hotkey;
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn permanent_border_draft_cancel_ok_worker_save_and_live_driver_redraw() {
    let mut harness = settings_harness();
    assert!(harness.state().settings.ref_board_border_enabled);
    assert!(harness.state().settings.save_checked());
    let (service, pump) = crate::ref_board::board_thread::driver::border_fixture_for_test();
    harness.state_mut().ref_board_service = service;
    let jobs = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let queued = jobs.clone();
    harness.state_mut().ref_board_settings_writer =
        std::rc::Rc::new(move |job, _| queued.borrow_mut().push(job));
    for cancel in [true, false] {
        harness.state_mut().open_ref_board_settings();
        harness.run_steps(2);
        harness.get_by_label("付箋に枠を表示する").scroll_to_me();
        harness.run_steps(8);
        harness.get_by_label("付箋に枠を表示する").click();
        harness.run_steps(2);
        assert!(
            !harness
                .state()
                .ref_board_settings
                .as_ref()
                .unwrap()
                .border_enabled
        );
        assert!(harness.state().settings.ref_board_border_enabled);
        assert!(pump().is_empty(), "draft edits do not redraw live items");
        harness
            .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
            .click();
        harness.run_steps(2);
        if cancel {
            assert!(harness.state().settings.ref_board_border_enabled);
            assert!(jobs.borrow().is_empty());
            assert!(pump().is_empty());
        }
    }
    assert!(!harness.state().settings.ref_board_border_enabled);
    let frames = pump();
    assert_eq!(frames.len(), 1);
    assert!(!frames[0].permanent_border);
    assert_eq!(jobs.borrow().len(), 1);
    assert!(jobs.borrow_mut().pop().unwrap().run().unwrap());
    let saved = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert!(!saved.ref_board_border_enabled);
}

fn settings_harness() -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    let mut app = crate::app::setup_app_for_test();
    // The execution adapter is replaced, not the production commit/job path.
    // Tests explicitly run captured jobs before the disposable family is dropped.
    app.ref_board_settings_writer = std::rc::Rc::new(|_, _| {});
    app.open_ref_board_settings();
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(|ui, app| app.show_ref_board_settings(ui.ctx()), app)
}

#[test]
fn history_folder_ui_distinguishes_unresolved_default_from_nonexistent_explicit_folder_without_creating_it()
 {
    let temp = tempfile::tempdir().unwrap();
    let absent = temp.path().join("absent");
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 614.0))
        .build_ui_state(
            |ui, state: &mut (SettingsDraft, FolderUi)| {
                draw_history(ui, &mut state.0, None, &mut state.1)
            },
            (
                SettingsDraft::from_settings(&crate::settings::Settings::default()),
                FolderUi::Idle,
            ),
        );
    harness.run_steps(2);
    assert!(harness.query_by_label("保存先: 確認中").is_some());
    assert!(
        harness
            .get_by_label("フォルダを開く")
            .accesskit_node()
            .is_disabled()
    );
    harness.state_mut().0.history_dir = Some(absent.clone());
    harness.run_steps(2);
    assert!(
        !harness
            .get_by_label("フォルダを開く")
            .accesskit_node()
            .is_disabled()
    );
    let error = open_existing_folder(&absent, |_| {
        panic!("a missing folder must not open Explorer")
    })
    .err()
    .unwrap();
    let (send, receive) = std::sync::mpsc::channel();
    harness.state_mut().1 = FolderUi::Pending(receive);
    send.send(Err(error)).unwrap();
    harness.run_steps(2);
    assert!(
        harness
            .query_by_label(crate::known_folders::CAPTURE_DESTINATION_NOT_FOUND)
            .is_some()
    );
    assert!(!absent.exists());
    let opened = std::cell::Cell::new(false);
    assert!(matches!(
        open_existing_folder(temp.path(), |_| {
            opened.set(true);
            Ok(())
        }),
        Ok(FolderResult::Opened)
    ));
    assert!(opened.get());
    harness.get_by_label("既定に戻す").click();
    harness.run_steps(2);
    assert!(harness.state().0.history_dir.is_none());
    assert!(
        harness
            .get_by_label("フォルダを開く")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn history_preferences_cancel_and_ok_apply_all_fields_without_starting_board_and_queue_partial_save()
 {
    let mut harness = settings_harness();
    assert!(harness.state().settings.save_checked());
    let initial = SettingsDraft::from_settings(&harness.state().settings);
    assert!(initial.history_enabled);
    let directory = harness.state().tmp.path().join("history-not-created");
    let jobs = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let recorded = jobs.clone();
    harness.state_mut().ref_board_settings_writer =
        std::rc::Rc::new(move |job, _| recorded.borrow_mut().push(job));
    for cancel in [true, false] {
        harness.state_mut().open_ref_board_settings();
        let (send, receive) = std::sync::mpsc::channel();
        harness.state_mut().ref_board_history_folder = FolderUi::Pending(receive);
        send.send(Ok(FolderResult::Selected(Some(directory.clone()))))
            .unwrap();
        harness.run_steps(2);
        let label = "元ファイルのない画像 (貼り付け・範囲の取り込み) を履歴フォルダに保存する";
        harness.get_by_label(label).scroll_to_me();
        harness.run_steps(8);
        harness.get_by_label(label).click();
        harness.run_steps(2);
        assert!(
            !harness
                .state()
                .ref_board_settings
                .as_ref()
                .unwrap()
                .history_enabled
        );
        assert_eq!(
            SettingsDraft::from_settings(&harness.state().settings),
            initial
        );
        harness
            .get_by_label(if cancel { "キャンセル" } else { "  OK  " })
            .click();
        harness.run_steps(2);
        if cancel {
            assert_eq!(
                SettingsDraft::from_settings(&harness.state().settings),
                initial
            );
            assert!(jobs.borrow().is_empty());
        }
    }
    assert!(!harness.state().settings.ref_board_history_enabled);
    assert_eq!(
        harness.state().settings.ref_board_history_dir,
        Some(directory.clone())
    );
    assert_eq!(
        harness
            .state()
            .ref_board_service
            .requested_history_for_test(),
        crate::ref_board::image_history::Config::Disabled
    );
    assert!(!harness.state().ref_board_service.started_for_test());
    assert!(
        !harness
            .state()
            .ref_board_service
            .requested_hotkeys_for_test()
            .any_enabled()
    );
    assert_eq!(jobs.borrow().len(), 1);
    assert!(jobs.borrow_mut().pop().unwrap().run().unwrap());
    let saved = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(
        SettingsDraft::from_settings(&saved),
        SettingsDraft::from_settings(&harness.state().settings)
    );
    assert!(!directory.exists());
}

fn assert_save_failure_toast_once(app: &mut crate::app::App, ctx: &egui::Context) {
    app.poll_ref_board_notifications(ctx, true);
    assert_eq!(app.feedback_toasts_for_test.len(), 1);
    assert_eq!(
        app.feedback_toasts_for_test[0].0,
        crate::ref_board::service::RefBoardNotification::SettingsSaveFailed
            .app_message()
            .unwrap()
    );
    app.poll_ref_board_notifications(ctx, true);
    assert_eq!(
        app.feedback_toasts_for_test.len(),
        1,
        "a terminal failure is shown once"
    );
}

#[test]
fn save_job_creation_failure_notifies_app_once_without_starting_worker() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.feedback_toasts_for_test.clear();
    // Inject the metadata error, without poisoning the process-wide family
    // mutex shared by other tests. This is the same submission used by OK.
    submit_save(
        Err(crate::settings_db::SettingsDbError::Poisoned),
        app.ref_board_service.clone(),
        &|_, _| panic!("failed capture must not start a worker"),
    );
    assert_save_failure_toast_once(&mut app, &ctx);
}

#[test]
fn save_worker_spawn_failure_notifies_app_once_without_running_job() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.feedback_toasts_for_test.clear();
    let job = crate::settings::RefBoardPreferencesSaveJob::capture(
        app.settings.ref_board_hotkeys.clone(),
    )
    .unwrap();
    start_save_worker_with(job, app.ref_board_service.clone(), |body| {
        drop(body);
        Err(std::io::Error::other("injected worker spawn failure"))
    });
    assert_save_failure_toast_once(&mut app, &ctx);
}

#[test]
fn save_worker_database_write_failure_notifies_app_once_and_keeps_live_commit() {
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.feedback_toasts_for_test.clear();
    assert!(app.settings.save_checked());
    let before = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    rusqlite::Connection::open(app.tmp.path().join("settings.db")).unwrap().execute_batch(
        "CREATE TRIGGER refuse_board_hotkeys BEFORE UPDATE ON settings_kv WHEN OLD.key='ref_board_hotkeys' BEGIN SELECT RAISE(ABORT, 'injected hotkey write failure'); END;"
    ).unwrap();
    app.settings.ref_board_hotkeys.menu.enabled = true;
    let job = crate::settings::RefBoardPreferencesSaveJob::capture(
        app.settings.ref_board_hotkeys.clone(),
    )
    .unwrap();
    start_save_worker_with(job, app.ref_board_service.clone(), |body| {
        body();
        Ok(())
    });
    assert_save_failure_toast_once(&mut app, &ctx);
    assert!(
        app.settings.ref_board_hotkeys.menu.enabled,
        "a failed write does not roll back the accepted RAM value"
    );
    let after = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(after.ref_board_hotkeys, before.ref_board_hotkeys);
}

#[test]
fn save_success_supersession_and_restore_invalidation_do_not_notify() {
    use crate::settings::RefBoardPreferencesSaveJob;
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.feedback_toasts_for_test.clear();
    assert!(app.settings.save_checked());
    let keys = app.settings.ref_board_hotkeys.clone();
    let service = app.ref_board_service.clone();
    let run_inline = |job, service| {
        start_save_worker_with(job, service, |body| {
            body();
            Ok(())
        })
    };
    let superseded = RefBoardPreferencesSaveJob::capture(keys.clone()).unwrap();
    let _newer = RefBoardPreferencesSaveJob::capture(keys.clone()).unwrap();
    run_inline(superseded, service.clone());
    let fully_saved = RefBoardPreferencesSaveJob::capture(keys.clone()).unwrap();
    assert!(app.settings.save_checked());
    run_inline(fully_saved, service.clone());
    let invalidated = RefBoardPreferencesSaveJob::capture(keys.clone()).unwrap();
    crate::settings_db::quiesce_settings_family()
        .unwrap()
        .resume_local()
        .unwrap();
    run_inline(invalidated, service.clone());
    let during_restore = RefBoardPreferencesSaveJob::capture(keys.clone()).unwrap();
    let permit = crate::settings_db::quiesce_settings_family().unwrap();
    // Both pre-worker capture and lease admission are invalidation boundaries.
    submit_save(
        RefBoardPreferencesSaveJob::capture(keys.clone()),
        service.clone(),
        &|_, _| panic!("quiescing capture must not start a worker"),
    );
    run_inline(during_restore, service.clone());
    permit.resume_local().unwrap();
    run_inline(RefBoardPreferencesSaveJob::capture(keys).unwrap(), service);
    app.poll_ref_board_notifications(&ctx, true);
    assert!(app.feedback_toasts_for_test.is_empty());
}

#[test]
fn keyboard_combo_open_select_and_close_keep_draft_until_explicit_ok() {
    let mut harness = settings_harness();
    let jobs = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let recorded = jobs.clone();
    harness.state_mut().ref_board_settings_writer =
        std::rc::Rc::new(move |job, _| recorded.borrow_mut().push(job));
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .set("none".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー 有効").click();
    harness.run_steps(2);
    harness.get_by_label("メニュー キー").focus();
    harness.run_steps(2);
    harness.key_press(egui::Key::Enter);
    harness.run_steps(2);
    assert!(egui::Popup::is_any_open(&harness.ctx));
    assert!(harness.state().ref_board_settings.is_some());
    harness
        .get_by_role(egui::accesskit::Role::ListBox)
        .get_by_role_and_label(egui::accesskit::Role::Button, "B")
        .focus();
    harness.run_steps(2);
    harness.key_press(egui::Key::ArrowDown);
    harness.run_steps(2);
    assert!(
        harness
            .get_by_role(egui::accesskit::Role::ListBox)
            .get_by_role_and_label(egui::accesskit::Role::Button, "C")
            .is_focused()
    );
    harness.key_press(egui::Key::Enter);
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .ref_board_settings
            .as_ref()
            .unwrap()
            .hotkeys
            .menu
            .effective(),
        "Ctrl+C".parse().unwrap()
    );
    assert!(jobs.borrow().is_empty());
    assert!(!harness.state().settings.ref_board_hotkeys.menu.enabled);
    assert!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .is_empty()
    );
    if egui::Popup::is_any_open(&harness.ctx) {
        harness.key_press(egui::Key::Escape);
        harness.run_steps(2);
    }
    assert!(!egui::Popup::is_any_open(&harness.ctx));
    assert!(harness.state().ref_board_settings.is_some());
    // A keyboard OK is explicit only after moving focus to OK itself.
    harness.get_by_label("  OK  ").focus();
    harness.run_steps(2);
    harness.key_press(egui::Key::Enter);
    harness.run_steps(2);
    assert!(harness.state().ref_board_settings.is_none());
    assert!(harness.state().settings.ref_board_hotkeys.menu.enabled);
    assert_eq!(
        harness
            .state()
            .ref_board_service
            .requested_hotkeys_for_test()
            .menu
            .to_string(),
        "Ctrl+C"
    );
    assert_eq!(jobs.borrow().len(), 1);
}

#[test]
fn settings_ok_commits_ram_and_registration_then_queues_hotkey_only_worker_save() {
    let mut harness = settings_harness();
    assert!(harness.state().settings.save_checked());
    let initial = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    let jobs = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let recorded = jobs.clone();
    harness.state_mut().ref_board_settings_writer =
        std::rc::Rc::new(move |job, _| recorded.borrow_mut().push(job));
    harness.run_steps(2);
    harness.get_by_label("メニュー 有効").click();
    harness.run_steps(2);
    harness.get_by_label("  OK  ").click();
    harness.run_steps(2);
    assert!(harness.state().settings.ref_board_hotkeys.menu.enabled);
    assert_ne!(
        harness
            .state()
            .ref_board_service
            .requested_hotkeys_for_test()
            .menu,
        Hotkey::None
    );
    let before_worker = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(before_worker.ref_board_hotkeys, initial.ref_board_hotkeys);
    assert_eq!(jobs.borrow().len(), 1);
    assert!(jobs.borrow_mut().pop().unwrap().run().unwrap());
    let after_worker = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(
        after_worker.ref_board_hotkeys,
        harness.state().settings.ref_board_hotkeys
    );
    assert_eq!(after_worker.grid_cols, initial.grid_cols);
}

#[test]
fn registration_messages_and_fixed_left_columns_keep_disabled_rows_stable() {
    assert_eq!(registration_text(RegistrationStatus::Disabled), None);
    assert_eq!(
        registration_text(RegistrationStatus::Failed(Some(1409))).as_deref(),
        Some("ほかのソフトが同じキーを使っています")
    );
    assert_eq!(
        registration_text(RegistrationStatus::Failed(Some(1234))).as_deref(),
        Some("登録できません (エラー 1234)")
    );
    assert_eq!(
        registration_text(RegistrationStatus::Failed(None)).as_deref(),
        Some("登録できません")
    );
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(760.0, 480.0))
        .build_ui_state(
            |ui, state: &mut (RefBoardHotkeys, RefBoardSnapshot)| {
                draw_settings(ui, &mut state.0, &state.1);
            },
            (RefBoardHotkeys::default(), RefBoardSnapshot::default()),
        );
    harness.run_steps(2);
    assert!(harness.query_by_label("無効").is_none());
    let before = harness.get_by_label("次のボード キー").rect();
    assert_eq!(
        harness.get_by_label("メニュー").rect().left(),
        harness.get_by_label("次のボード").rect().left()
    );
    harness.get_by_label("メニュー 有効").click();
    harness.run_steps(2);
    assert!(harness.query_by_label("OK で登録します").is_some());
    assert_eq!(harness.get_by_label("次のボード キー").rect(), before);
    let key = harness.state().0.menu.effective();
    harness.state_mut().1.hotkeys = vec![crate::ref_board::service::HotkeyRegistration {
        action: HotkeyAction::Menu,
        key,
        registered: Some(false),
        error_code: Some(1409),
    }];
    harness.run_steps(2);
    assert!(
        harness
            .query_by_label("ほかのソフトが同じキーを使っています")
            .is_some()
    );
    assert_eq!(harness.get_by_label("次のボード キー").rect(), before);
}

#[test]
fn registration_results_follow_draft_key_enabled_and_attempted_operation() {
    use crate::ref_board::service::HotkeyRegistration;
    let mut entry = RefBoardHotkeys::default().menu;
    let mut snapshot = RefBoardSnapshot {
        hotkeys: vec![HotkeyRegistration {
            action: HotkeyAction::Menu,
            key: entry.effective(),
            registered: Some(false),
            error_code: Some(1409),
        }],
        ..Default::default()
    };
    assert_eq!(
        registration_status(&entry, HotkeyAction::Menu, &snapshot),
        RegistrationStatus::Disabled
    );
    entry.enabled = true;
    assert_eq!(
        registration_status(&entry, HotkeyAction::Menu, &snapshot),
        RegistrationStatus::Failed(Some(1409))
    );
    entry.set("F13".parse().unwrap());
    assert_eq!(
        registration_status(&entry, HotkeyAction::Menu, &snapshot),
        RegistrationStatus::Pending
    );
    snapshot.hotkeys[0].key = entry.effective();
    snapshot.hotkeys[0].registered = Some(true);
    assert_eq!(
        registration_status(&entry, HotkeyAction::Menu, &snapshot),
        RegistrationStatus::Registered
    );
    assert_eq!(
        registration_status(&entry, HotkeyAction::NextBoard, &snapshot),
        RegistrationStatus::Pending
    );
}

#[test]
fn settings_open_preserves_draft_and_does_not_start_board_cancel_does_not_apply() {
    let mut harness = settings_harness();
    assert!(harness.state().common_modal_dialog_open());
    assert!(!harness.state().ref_board_service.started_for_test());
    assert!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .is_empty()
    );
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .enabled = true;
    harness.state_mut().open_ref_board_settings();
    assert!(
        harness
            .state()
            .ref_board_settings
            .as_ref()
            .unwrap()
            .hotkeys
            .menu
            .enabled
    );
    harness.run_steps(2);
    assert!(
        !harness
            .get_by_label("範囲を取り込む 有効")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("キャンセル").click();
    harness.run_steps(2);
    assert!(harness.state().ref_board_settings.is_none());
    assert!(
        !harness
            .state()
            .settings
            .ref_board_hotkeys
            .resolved()
            .any_enabled()
    );
    assert!(
        harness
            .state()
            .ref_board_service
            .take_commands_for_test()
            .is_empty()
    );
}

#[test]
fn capture_hotkey_settings_cancel_preserves_live_and_ok_registers_enabled_candidate() {
    let mut harness = settings_harness();
    harness.run_steps(2);
    harness.get_by_label("範囲を取り込む 有効").click();
    harness.run_steps(2);
    assert!(harness.query_by_label("取り込みはまだ使えません").is_none());
    assert!(
        !harness
            .state()
            .settings
            .ref_board_hotkeys
            .capture_region
            .enabled
    );
    harness.get_by_label("キャンセル").click();
    harness.run_steps(2);
    assert!(
        !harness
            .state()
            .settings
            .ref_board_hotkeys
            .capture_region
            .enabled
    );
    assert_eq!(
        harness
            .state()
            .ref_board_service
            .requested_hotkeys_for_test()
            .capture_region,
        Hotkey::None
    );

    harness.state_mut().open_ref_board_settings();
    harness.run_steps(2);
    harness.get_by_label("範囲を取り込む 有効").click();
    harness.run_steps(2);
    harness.get_by_label("  OK  ").click();
    harness.run_steps(2);
    assert!(
        harness
            .state()
            .settings
            .ref_board_hotkeys
            .capture_region
            .enabled
    );
    assert_eq!(
        harness
            .state()
            .ref_board_service
            .requested_hotkeys_for_test()
            .capture_region
            .to_string(),
        "Ctrl+Shift+Alt+C"
    );
}

#[test]
fn settings_controls_and_footer_fit_small_window_and_ok_applies_enabled_key() {
    let mut harness = settings_harness();
    harness.run_steps(2);
    for label in ["  OK  ", "キャンセル", "メニュー 有効", "次のボード キー"] {
        assert!(
            harness
                .ctx
                .content_rect()
                .contains_rect(harness.get_by_label(label).rect()),
            "{label}"
        );
    }
    harness.get_by_label("メニュー 有効").click();
    harness.run_steps(2);
    assert!(!harness.state().settings.ref_board_hotkeys.menu.enabled);
    harness.get_by_label("  OK  ").click();
    harness.run_steps(2);
    assert!(harness.state().settings.ref_board_hotkeys.menu.enabled);
    assert_eq!(
        harness
            .state()
            .ref_board_service
            .requested_hotkeys_for_test()
            .menu
            .to_string(),
        "Ctrl+Shift+Alt+Z"
    );
}

#[test]
fn same_open_main_settings_request_keeps_draft_and_manager_request_does_not_replace_it() {
    use crate::ref_board::service::{MainWindowTarget, OpenMain};
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.open_ref_board_settings();
    app.ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .set("F13".parse().unwrap());
    let draft = app.ref_board_settings.as_ref().unwrap().hotkeys.clone();
    let service = app.ref_board_service.clone();
    service.register_main_window(MainWindowTarget {
        hwnd: 1,
        placement: crate::tray::new_placement_slot(),
        context: ctx.clone(),
    });
    for kind in [OpenMain::Settings, OpenMain::Manager] {
        service.request_open_main_with(kind, |_| true);
        app.poll_ref_board_main_request_with_visibility(&ctx, true);
        assert_eq!(app.ref_board_settings.as_ref().unwrap().hotkeys, draft);
        assert!(!app.ref_board_manager_visible());
        assert!(!service.open_main_requested());
    }
}

#[test]
fn ref_board_hotkeys_ui_cannot_remove_last_modifier_for_letters_or_digits() {
    let mut harness = settings_harness();
    for key in ["A", "D0"] {
        for modifier in ["Ctrl", "Shift", "Alt"] {
            let hotkey: Hotkey = format!("{modifier}+{key}").parse().unwrap();
            harness
                .state_mut()
                .ref_board_settings
                .as_mut()
                .unwrap()
                .hotkeys
                .menu
                .set(hotkey);
            harness.run_steps(2);
            let label = format!("メニュー {modifier}");
            assert!(harness.get_by_label(&label).accesskit_node().is_disabled());
            harness.get_by_label(&label).click();
            harness.run_steps(2);
            assert_eq!(
                harness
                    .state()
                    .ref_board_settings
                    .as_ref()
                    .unwrap()
                    .hotkeys
                    .menu
                    .effective(),
                hotkey
            );
        }
    }
    // Removing one of several modifiers is still allowed.
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .set("Ctrl+Alt+A".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Ctrl").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .ref_board_settings
            .as_ref()
            .unwrap()
            .hotkeys
            .menu
            .effective(),
        "Alt+A".parse().unwrap()
    );
    assert!(
        harness
            .get_by_label("メニュー Alt")
            .accesskit_node()
            .is_disabled()
    );
    // Function keys may have no modifiers.
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys
        .menu
        .set("Alt+F1".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Alt").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .ref_board_settings
            .as_ref()
            .unwrap()
            .hotkeys
            .menu
            .effective(),
        "F1".parse().unwrap()
    );
}

#[test]
fn ref_board_hotkeys_ui_adds_ctrl_when_selecting_alphanumeric_without_modifiers() {
    let mut harness = settings_harness();
    for initial in ["none", "F1"] {
        // Both choices are visible without scrolling the popup. Digits use the same
        // validate-then-add-Ctrl path; hotkey.rs covers that digits need a modifier.
        for (choice, expected) in [("A", "Ctrl+A"), ("B", "Ctrl+B")] {
            harness
                .state_mut()
                .ref_board_settings
                .as_mut()
                .unwrap()
                .hotkeys
                .menu
                .set(initial.parse().unwrap());
            harness.run_steps(2);
            harness.get_by_label("メニュー キー").click();
            harness.run_steps(2);
            harness
                .get_by_role(egui::accesskit::Role::ListBox)
                .get_by_role_and_label(egui::accesskit::Role::Button, choice)
                .click();
            harness.run_steps(2);
            assert_eq!(
                harness
                    .state()
                    .ref_board_settings
                    .as_ref()
                    .unwrap()
                    .hotkeys
                    .menu
                    .effective(),
                expected.parse().unwrap()
            );
            assert!(
                harness
                    .get_by_label("メニュー Ctrl")
                    .accesskit_node()
                    .is_disabled()
            );
            // Editing stays in the draft until OK.
            assert_eq!(
                harness.state().settings.ref_board_hotkeys,
                Default::default()
            );
        }
    }
    harness.get_by_label("  OK  ").click();
    harness.run_steps(2);
    assert_eq!(
        harness.state().settings.ref_board_hotkeys.menu.effective(),
        "Ctrl+B".parse().unwrap()
    );
}

#[test]
fn ref_board_hotkeys_ui_render_and_cancel_retain_invalid_saved_value() {
    let mut harness = settings_harness();
    let mut raw = serde_json::to_value(&harness.state().settings.ref_board_hotkeys).unwrap();
    raw["menu"]["key"] = serde_json::json!("F12");
    let hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.state_mut().settings.ref_board_hotkeys = hotkeys;
    harness
        .state_mut()
        .ref_board_settings
        .as_mut()
        .unwrap()
        .hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.run_steps(2);
    assert_eq!(
        serde_json::to_value(&harness.state().ref_board_settings.as_ref().unwrap().hotkeys)
            .unwrap(),
        raw
    );
    harness.get_by_label("メニュー キー").click();
    harness.run_steps(2);
    harness.get_by_label("A").click();
    harness.run_steps(2);
    harness.get_by_label("キャンセル").click();
    harness.run_steps(2);
    assert_eq!(
        serde_json::to_value(&harness.state().settings.ref_board_hotkeys).unwrap(),
        raw
    );
}
