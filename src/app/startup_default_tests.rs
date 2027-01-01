//! §1.853 default-target handler coverage. All enumerated folders belong to the
//! isolated AppTestEnv; Desktop tests only resolve its path, never enumerate it.

use super::*;
use crate::app::tests::phase_c_support::{AppTestEnv, setup_app};
use crate::settings::{ListCursorHint, StartupFolderMode, StartupListRestore, StartupListTarget};
use std::time::{Duration, Instant};

fn fixture() -> AppTestEnv {
    let mut app = setup_app();
    app.initialized = true;
    app.active_quick_folder_slot = None;
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.restore_last_cursor = true;
    app.settings.sort_order = crate::settings::SortOrder::FileName;
    app
}

fn folder(app: &AppTestEnv, name: &str) -> PathBuf {
    let path = app.tmp.path().join(name);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn specific(app: &mut App, path: &Path) {
    app.settings.startup_folder_mode = StartupFolderMode::Specific;
    app.settings.startup_folder_path = Some(path.to_path_buf());
}

fn physical(path: &Path) -> StartupListTarget {
    StartupListTarget::PhysicalList {
        logical_path: path.to_path_buf(),
        zip_prefix: None,
    }
}

fn settle(app: &mut App) {
    app.finish_startup_open_path_resolve_for_test();
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.sidecar_restore_active() {
        app.poll_sidecar_restore(&ctx);
        app.poll_fs_nav_lock(&ctx);
        assert!(
            Instant::now() < deadline,
            "default sidecar restore did not settle"
        );
        std::thread::yield_now();
    }
    app.finish_page_identity_preparation_for_test();
}

/// Keep the actual worker's complete payload, but let the test choose when the
/// production poll receives it. No synthetic pending owner or duplicate request.
fn hold_result(
    app: &mut App,
) -> (
    mpsc::Sender<StartupOpenPathResolveResult>,
    StartupOpenPathResolveResult,
) {
    let pending = app.startup_open_path_resolve_pending.as_mut().unwrap();
    let result = pending.rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let (tx, rx) = mpsc::channel();
    pending.rx = rx;
    (tx, result)
}

fn assert_scanned(result: &StartupOpenPathResolveResult, path: &Path) {
    assert!(matches!(
        result.default_target,
        Some(DefaultStartupTarget::Folder { .. })
    ));
    assert!(matches!(result.resolved.as_ref(), Some(resolved)
        if resolved.path == path && matches!(resolved.kind, crate::folder_tree::OpenablePathKind::Directory)));
    assert!(matches!(result.folder_scan, Some(Ok(_))));
    assert!(result.scan_policy.is_some());
    assert!(!result.scan_policy_mixed);
}

#[test]
fn startup_default_previous_worker_restores_same_folder_cursor_and_rows() {
    let mut app = fixture();
    let target = folder(&app, "previous");
    for index in 0..18 {
        std::fs::create_dir(target.join(format!("child-{index:02}"))).unwrap();
    }
    let record = StartupListRestore::V1 {
        target: physical(&target),
        cursor: Some(ListCursorHint {
            name: "child-12".into(),
            rows_above: Some(2),
        }),
    };
    app.settings.startup_folder_mode = StartupFolderMode::Previous;
    app.settings.startup_list_restore = Some(record.clone());
    let before = folder_scan::caller_scan_count_for_test();
    app.open_default_startup_target();
    assert!(app.current_folder.is_none());
    assert_eq!(folder_scan::caller_scan_count_for_test(), before);
    let (tx, result) = hold_result(&mut app);
    assert_scanned(&result, &target);
    tx.send(result).unwrap();
    settle(&mut app);
    assert_eq!(folder_scan::caller_scan_count_for_test(), before);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
    assert_eq!(app.items[app.selected.unwrap()].name(), "child-12");
    assert_eq!(app.grid_scroll.row_anchor(), Some(2));
    assert_eq!(app.settings.startup_list_restore, Some(record));
    assert!(app.fullscreen_idx.is_none());
}

#[test]
fn startup_default_previous_missing_folder_uses_nearest_ancestor_without_old_cursor() {
    let mut app = fixture();
    let ancestor = folder(&app, "ancestor");
    std::fs::create_dir(ancestor.join("visible-child")).unwrap();
    let missing = ancestor.join("gone").join("deeper");
    app.settings.startup_folder_mode = StartupFolderMode::Previous;
    app.settings.startup_list_restore = Some(StartupListRestore::V1 {
        target: physical(&missing),
        cursor: Some(ListCursorHint {
            name: "stale-child".into(),
            rows_above: Some(9),
        }),
    });
    let before = folder_scan::caller_scan_count_for_test();
    app.open_default_startup_target();
    let (tx, result) = hold_result(&mut app);
    assert_scanned(&result, &ancestor);
    assert!(matches!(&result.default_target,
        Some(DefaultStartupTarget::Folder { intent: StartupListIntent::RestoreList { origin_page: None, target, cursor: None }, cursor: None })
        if *target == physical(&ancestor)));
    tx.send(result).unwrap();
    settle(&mut app);
    assert_eq!(folder_scan::caller_scan_count_for_test(), before);
    assert_eq!(app.current_folder.as_ref(), Some(&ancestor));
    assert_ne!(app.grid_scroll.row_anchor(), Some(9));
    let Some(StartupListRestore::V1 { target, cursor }) = &app.settings.startup_list_restore else {
        panic!("adopted ancestor must become the restorable list");
    };
    assert_eq!(*target, physical(&ancestor));
    assert!(
        cursor
            .as_ref()
            .is_none_or(|cursor| cursor.name != "stale-child" && cursor.rows_above != Some(9))
    );
}

#[test]
fn startup_default_same_folder_keeps_existing_history_without_an_extra_departure() {
    let mut app = fixture();
    let target = folder(&app, "same-default");
    std::fs::create_dir(target.join("child")).unwrap();
    app.load_folder_and_finish_for_test(target.clone());
    settle(&mut app);
    let before = app.folder_nav_history_snapshot();
    specific(&mut app, &target);
    let scans = folder_scan::caller_scan_count_for_test();
    app.open_default_startup_target();
    let (tx, result) = hold_result(&mut app);
    assert_scanned(&result, &target);
    tx.send(result).unwrap();
    settle(&mut app);
    assert_eq!(folder_scan::caller_scan_count_for_test(), scans);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
    let after = app.folder_nav_history_snapshot();
    assert_eq!(after.back_stack, before.back_stack);
    assert_eq!(after.forward_stack, before.forward_stack);
}

#[test]
fn startup_default_specific_worker_preserves_cursor_only_at_the_same_place() {
    for same_place in [false, true] {
        let mut app = fixture();
        let target = folder(&app, "specific");
        std::fs::create_dir(target.join("a")).unwrap();
        std::fs::create_dir(target.join("b")).unwrap();
        specific(&mut app, &target);
        app.settings.last_folder = Some(if same_place {
            target.clone()
        } else {
            folder(&app, "other")
        });
        app.settings.last_cursor_name = Some("b".into());
        app.settings.last_cursor_rows_above = Some(1);
        // Dispatch captures this competing hint into MainListNavigation. The resolved
        // default cursor must replace it, or clear it when this is a different place.
        app.select_after_load = Some(if same_place { "a" } else { "b" }.into());
        let before = folder_scan::caller_scan_count_for_test();
        app.open_default_startup_target();
        let (tx, result) = hold_result(&mut app);
        assert_scanned(&result, &target);
        assert!(
            matches!(&result.default_target, Some(DefaultStartupTarget::Folder {
            intent: StartupListIntent::ExplicitList, cursor,
        }) if cursor.is_some() == same_place)
        );
        tx.send(result).unwrap();
        settle(&mut app);
        assert_eq!(folder_scan::caller_scan_count_for_test(), before);
        assert_eq!(app.current_folder.as_ref(), Some(&target));
        assert!(app.fullscreen_idx.is_none());
        assert_eq!(
            app.items[app.selected.unwrap()].name(),
            if same_place { "b" } else { "a" }
        );
        assert!(app.select_after_load.is_none());
        if same_place {
            assert_eq!(app.grid_scroll.row_anchor(), Some(1));
        }
    }
}

#[test]
fn startup_default_desktop_and_previous_desktop_fallback_keep_typed_list_continuations() {
    // Resolving the Known Folder path is read-only. Its contents are deliberately
    // excluded: adoption below uses a real worker scan of the disposable fixture.
    for previous_fallback in [false, true] {
        let mut app = fixture();
        let disposable = folder(&app, "desktop-adoption");
        specific(&mut app, &disposable);
        app.open_default_startup_target();
        let (tx, mut scanned) = hold_result(&mut app);
        let mut settings = (*app.settings).clone();
        settings.startup_folder_mode = if previous_fallback {
            StartupFolderMode::Previous
        } else {
            StartupFolderMode::Desktop
        };
        settings.startup_list_restore = Some(StartupListRestore::V1 {
            target: StartupListTarget::Unavailable,
            cursor: Some(ListCursorHint {
                name: "must-not-survive".into(),
                rows_above: Some(7),
            }),
        });
        settings.last_folder = None;
        let desktop = crate::known_folders::desktop_dir();
        let resolved = resolve_default_startup_target(&settings);
        match desktop {
            Some(desktop) => {
                assert!(crate::folder_tree::path_eq(&resolved.requested, &desktop));
                if previous_fallback {
                    assert!(matches!(
                        resolved.default_target,
                        Some(DefaultStartupTarget::Folder {
                            intent: StartupListIntent::RestoreList { cursor: None, .. },
                            cursor: None,
                        })
                    ));
                    scanned.default_target = Some(DefaultStartupTarget::Folder {
                        intent: StartupListIntent::RestoreList {
                            origin_page: None,
                            target: physical(&disposable),
                            cursor: None,
                        },
                        cursor: None,
                    });
                } else {
                    assert!(matches!(
                        resolved.default_target,
                        Some(DefaultStartupTarget::Folder {
                            intent: StartupListIntent::ExplicitList,
                            cursor: None,
                        })
                    ));
                }
                tx.send(scanned).unwrap();
                settle(&mut app);
                assert_eq!(app.current_folder.as_ref(), Some(&disposable));
                assert!(app.fullscreen_idx.is_none());
            }
            None => {
                assert!(matches!(
                    resolved.default_target,
                    Some(DefaultStartupTarget::Unavailable)
                ));
                tx.send(resolved).unwrap();
                settle(&mut app);
                assert!(app.current_folder.is_none());
                assert!(app.startup_open_path_resolve_pending.is_none());
            }
        }
    }
}

#[test]
fn startup_default_drives_reading_history_and_previous_drive_list_do_not_scan() {
    for mode in [
        StartupFolderMode::Drives,
        StartupFolderMode::ReadingHistory,
        StartupFolderMode::Previous,
    ] {
        let mut app = fixture();
        app.settings.startup_folder_mode = mode;
        app.settings.startup_list_restore = Some(StartupListRestore::V1 {
            target: StartupListTarget::DriveList,
            cursor: None,
        });
        let before = folder_scan::caller_scan_count_for_test();
        app.open_default_startup_target();
        assert!(app.startup_open_path_resolve_pending.is_some());
        assert!(!app.items_are_drive_list && !app.items_are_reading_history_view);
        let (tx, result) = hold_result(&mut app);
        assert!(result.resolved.is_none());
        assert!(result.folder_scan.is_none() && result.scan_policy.is_none());
        assert!(matches!(
            (&mode, &result.default_target),
            (
                StartupFolderMode::ReadingHistory,
                Some(DefaultStartupTarget::ReadingHistory)
            ) | (
                StartupFolderMode::Drives | StartupFolderMode::Previous,
                Some(DefaultStartupTarget::Drives)
            )
        ));
        tx.send(result).unwrap();
        settle(&mut app);
        assert_eq!(folder_scan::caller_scan_count_for_test(), before);
        assert_eq!(
            app.items_are_reading_history_view,
            mode == StartupFolderMode::ReadingHistory
        );
        assert_eq!(
            app.items_are_drive_list,
            mode != StartupFolderMode::ReadingHistory
        );
    }
}

#[test]
fn startup_default_explicit_not_openable_falls_back_once_and_default_failures_are_terminal() {
    for failure in ["unavailable", "scan", "disconnected"] {
        let mut app = fixture();
        let target = folder(&app, "default");
        specific(&mut app, &target);
        let request = ViewerOpenRequest::preferences();
        assert_eq!(
            app.start_startup_open_request_with_navigation(
                ExplicitOpenPath::new(target.clone(), request),
                StartupOpenPathSource::InitialStartup,
                &egui::Context::default(),
                None,
            ),
            StartupOpenAdmission::Admitted
        );
        let (explicit_tx, mut explicit) = hold_result(&mut app);
        explicit.resolved = None;
        explicit.folder_scan = None;
        explicit.scan_policy = None;
        explicit.default_target = None;
        explicit_tx.send(explicit).unwrap();
        app.poll_startup_open_path_resolve(&egui::Context::default());
        let fallback = app
            .startup_open_path_resolve_pending
            .as_ref()
            .expect("one default fallback");
        assert_ne!(
            fallback.owner.viewer_open_adoption().request(),
            Some(request)
        );
        let (default_tx, mut default) = hold_result(&mut app);
        assert_scanned(&default, &target);
        if failure == "disconnected" {
            drop(default_tx);
        } else {
            if failure == "unavailable" {
                default.default_target = Some(DefaultStartupTarget::Unavailable);
                default.resolved = None;
                default.folder_scan = None;
                default.scan_policy = None;
            } else {
                default.folder_scan = Some(Err("forced default folder scan failure".into()));
            }
            default_tx.send(default).unwrap();
        }
        for _ in 0..3 {
            app.poll_startup_open_path_resolve(&egui::Context::default());
            assert!(
                app.startup_open_path_resolve_pending.is_none(),
                "default {failure} recursively fell back"
            );
            assert!(app.startup_open_path.is_none());
        }
        assert!(app.current_folder.is_none());
        if failure != "unavailable" {
            assert!(
                app.fs_feedback_toast.is_some(),
                "default {failure} must notify"
            );
        }
    }
}

fn acquire_remote(app: &mut App) -> crate::remote_ipc::session::SessionHandle {
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "startup-default-test".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while handle.snapshot().phase != crate::remote_ipc::session::RemoteControlPhase::RemoteActive {
        app.poll_remote_session(&egui::Context::default());
        assert!(
            Instant::now() < deadline,
            "Remote acquisition did not settle"
        );
        std::thread::yield_now();
    }
    handle
}

fn release_remote(app: &mut App, handle: &crate::remote_ipc::session::SessionHandle) {
    handle.local_disconnect();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        app.poll_remote_session(&egui::Context::default());
        if handle.snapshot().phase == crate::remote_ipc::session::RemoteControlPhase::Local {
            break;
        }
        assert!(Instant::now() < deadline, "Remote release did not settle");
        std::thread::yield_now();
    }
    app.poll_remote_session(&egui::Context::default());
}

#[test]
fn startup_default_remote_return_redispatches_asynchronously_without_empty_explicit_request() {
    let mut app = fixture();
    let target = folder(&app, "remote-default");
    specific(&mut app, &target);
    app.open_default_startup_target();
    let (old_tx, old_result) = hold_result(&mut app);
    let cancel = app
        .startup_open_path_resolve_pending
        .as_ref()
        .unwrap()
        .cancel
        .clone();
    let handle = acquire_remote(&mut app);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(app.startup_open_path_resolve_pending.is_none());
    assert!(
        app.startup_open_path.is_none(),
        "default placeholder must not become an explicit empty path"
    );
    assert!(old_tx.send(old_result).is_err());
    let before = folder_scan::caller_scan_count_for_test();
    release_remote(&mut app, &handle);
    assert!(app.startup_open_path_resolve_pending.is_some());
    assert!(app.current_folder.is_none());
    assert_eq!(folder_scan::caller_scan_count_for_test(), before);
    settle(&mut app);
    assert_eq!(folder_scan::caller_scan_count_for_test(), before);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
}

#[test]
fn startup_default_remote_return_preserves_an_already_adopted_local_folder() {
    let mut app = fixture();
    let origin = folder(&app, "adopted");
    app.load_folder_and_finish_for_test(origin.clone());
    settle(&mut app);
    let target = folder(&app, "interrupted-default");
    specific(&mut app, &target);
    app.open_default_startup_target();
    let (old_tx, old_result) = hold_result(&mut app);
    let handle = acquire_remote(&mut app);
    assert!(old_tx.send(old_result).is_err());
    assert!(app.startup_open_path.is_none());
    release_remote(&mut app, &handle);
    settle(&mut app);
    assert!(app.startup_open_path_resolve_pending.is_none());
    assert_eq!(app.current_folder.as_ref(), Some(&origin));
}

#[test]
fn startup_default_late_tree_favorite_and_dfs_requests_retire_the_old_default() {
    for route in ["tree", "favorite", "dfs"] {
        let mut app = fixture();
        let origin = folder(&app, "origin");
        app.load_folder_and_finish_for_test(origin.clone());
        settle(&mut app);
        let stale = folder(&app, "old-default");
        let next = folder(&app, "later-navigation");
        specific(&mut app, &stale);
        app.open_default_startup_target();
        let (old_tx, old_result) = hold_result(&mut app);
        let cancel = app
            .startup_open_path_resolve_pending
            .as_ref()
            .unwrap()
            .cancel
            .clone();
        match route {
            "tree" => app.start_user_folder_pane_open(next),
            "favorite" => app.dispatch_main_input_nav_immediate(
                crate::ui_main::AddressBarNav::WorkerFavorite(next),
                false,
            ),
            "dfs" => app.start_folder_nav(origin, true, FolderNavMode::Grid),
            _ => unreachable!(),
        }
        assert!(
            cancel.load(Ordering::Relaxed),
            "{route} did not retire default"
        );
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert!(
            old_tx.send(old_result).is_err(),
            "{route} left old receiver alive"
        );
        let folder_before = app.current_folder.clone();
        let generation = app.items_generation;
        app.poll_startup_open_path_resolve(&egui::Context::default());
        assert_eq!(app.current_folder, folder_before);
        assert_eq!(app.items_generation, generation);
        assert_ne!(app.current_folder.as_ref(), Some(&stale));
    }
}

#[test]
fn startup_default_and_explicit_global_search_entry_retire_pending_main_open() {
    for explicit in [false, true] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let origin = folder(&app, "search-origin");
        app.load_folder_and_finish_for_test(origin.clone());
        settle(&mut app);
        let stale = folder(&app, "stale-startup-target");
        if explicit {
            assert!(matches!(
                app.start_startup_open_path_resolve(
                    stale.clone(),
                    StartupOpenPathSource::InitialStartup,
                    &ctx,
                ),
                StartupOpenAdmission::Admitted
            ));
        } else {
            specific(&mut app, &stale);
            app.open_default_startup_target();
        }
        let (old_tx, old_result) = hold_result(&mut app);
        let cancel = app
            .startup_open_path_resolve_pending
            .as_ref()
            .unwrap()
            .cancel
            .clone();

        // Opening the bar already passes the shared main-request retirement boundary;
        // submitting a query or installing its result rows is not required.
        app.open_global_search();
        assert!(app.global_search.active);
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.startup_open_path.is_none());
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert!(old_tx.send(old_result).is_err());
        let generation = app.items_generation;
        let items = app.items.clone();
        app.poll_startup_open_path_resolve(&ctx);
        assert!(app.global_search.active);
        assert_eq!(app.current_folder.as_ref(), Some(&origin));
        assert_eq!(app.items, items);
        assert_eq!(app.items_generation, generation);
    }
}

#[test]
fn tray_start_1417_initial_visibility_conditions_and_one_decision() {
    for missing in [
        "none",
        "flag",
        "explicit",
        "setting",
        "controller",
        "modal",
        "failed",
    ] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        app.start_in_tray_requested = missing != "flag";
        app.settings.minimize_to_tray_on_close = missing != "setting";
        if missing != "controller" {
            app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        }
        if missing == "failed" {
            app.tray_controller
                .as_ref()
                .unwrap()
                .fail_registration_for_test();
        }
        if missing == "explicit" {
            let target = folder(&app, "explicit");
            app.set_startup_open_path(target);
        }
        app.settings.first_setup_completed = missing != "modal";
        assert_eq!(
            app.modal_dialog_block_reason().is_some(),
            missing == "modal",
            "{missing}"
        );
        app.reconcile_startup_visibility(&ctx, &mut frame);
        assert_eq!(app.window_visible, missing != "none", "{missing}");
        assert_eq!(
            frame.initial_native_visibility_settled(),
            missing == "none",
            "{missing}"
        );
        assert!(!app.start_in_tray_requested);

        // Removing the original refusal before post_rendering cannot reconsider the decision.
        app.settings.first_setup_completed = true;
        app.settings.minimize_to_tray_on_close = true;
        app.startup_open_path = None;
        app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        app.reconcile_startup_visibility(&ctx, &mut frame);
        assert_eq!(app.window_visible, missing != "none", "{missing}");
    }
}

#[test]
fn tray_start_1417_hidden_default_dispatches_once_on_restore() {
    let mut app = fixture();
    let target = folder(&app, "hidden-default");
    specific(&mut app, &target);
    app.initialized = false;
    app.window_visible = false;
    let ctx = egui::Context::default();
    app.render_initial_open(&ctx);
    assert!(app.initialized);
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());
    app.render_initial_open(&ctx);
    assert!(app.startup_open_path_resolve_pending.is_none());
    app.sync_after_restore(&ctx);
    app.render_initial_open(&ctx);
    assert!(!app.default_startup_target_pending);
    let (tx, result) = hold_result(&mut app);
    app.render_initial_open(&ctx);
    tx.send(result).unwrap();
    settle(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
    app.render_initial_open(&ctx);
    assert!(app.startup_open_path_resolve_pending.is_none());
}

#[test]
fn tray_start_1417_normal_start_dispatches_in_initial_frame() {
    let mut app = fixture();
    let target = folder(&app, "normal-default");
    specific(&mut app, &target);
    app.initialized = false;
    assert!(!app.accepted_open_pending());
    app.render_initial_open(&egui::Context::default());
    assert!(app.initialized);
    assert!(!app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_some());
    settle(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
}

#[test]
fn tray_start_1417_empty_grid_message_follows_startup_list_loading() {
    fn contains_label(shape: &egui::Shape, label: &str) -> bool {
        match shape {
            egui::Shape::Text(text) => text.galley.job.text == label,
            egui::Shape::Vec(shapes) => shapes.iter().any(|shape| contains_label(shape, label)),
            _ => false,
        }
    }

    let mut app = fixture();
    let target = folder(&app, "startup-empty-grid");
    specific(&mut app, &target);
    app.initialized = false;
    app.window_visible = false;
    let ctx = egui::Context::default();
    ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
    let draw = |app: &mut App, initial_open: bool, loading: bool, expected: &str| {
        let output = ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 640.0),
                )),
                ..Default::default()
            },
            |ctx| {
                if initial_open {
                    app.render_initial_open(ctx);
                }
                assert_eq!(app.startup_list_loading(), loading);
                ctx.root_ui(|ui| {
                    app.render_grid(ui);
                });
            },
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|clipped| contains_label(&clipped.shape, expected)),
            "expected empty grid label {expected}"
        );
        if loading {
            assert!(!output.shapes.iter().any(|clipped| contains_label(
                &clipped.shape,
                "フォルダを入力して Enter キーを押してください",
            )));
        }
        output.drop_without_applying_deltas();
    };

    // The first hidden frame paints after the existing initial-open checkpoint.
    draw(&mut app, true, true, "読み込み中…");
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());

    app.sync_after_restore(&ctx);
    draw(&mut app, true, true, "読み込み中…");
    assert!(!app.default_startup_target_pending);
    let (_tx, _result) = hold_result(&mut app);
    assert!(app.startup_open_path_resolve_pending.is_some());

    app.cancel_unresolved_open_for_navigation(true);
    assert!(app.startup_open_path_resolve_pending.is_none());
    draw(
        &mut app,
        false,
        false,
        "フォルダを入力して Enter キーを押してください",
    );

    app.load_folder_and_finish_for_test(target.clone());
    settle(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
    assert!(app.items.is_empty());
    app.default_startup_target_pending = true;
    draw(&mut app, false, false, "表示するファイルがありません");
}

#[cfg(windows)]
#[test]
fn tray_start_1417_window_state_diagnostic_logs_transitions_and_saved_values() {
    let mut app = fixture();
    app.main_hwnd = None;
    app.startup_window_geometry = crate::startup_window_geometry::StartupWindowGeometry::Complete;
    app.last_window_maximized = false;
    app.settings.window_size = Some([1000.0, 700.0]);
    app.settings.window_pos = Some([20.0, 40.0]);
    let ctx = egui::Context::default();

    let (_, lines) = crate::logger::capture_for_test(|| {
        for reported in [Some(true), Some(true), None, Some(false), Some(false)] {
            let mut input = egui::RawInput::default();
            let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            viewport.minimized = Some(false);
            viewport.maximized = reported;
            ctx.run_pass(input, |ctx| app.track_window_rect(ctx))
                .drop_without_applying_deltas();
        }
        assert!(matches!(
            app.startup_window_geometry,
            crate::startup_window_geometry::StartupWindowGeometry::Complete
        ));
        assert!(!app.last_window_maximized);
        assert_eq!(app.settings.window_size, Some([1000.0, 700.0]));
        assert_eq!(app.settings.window_pos, Some([20.0, 40.0]));
        assert_eq!(app.native_window_state_for_log(), (None, None, None));
        app.persist_window_state_and_flush(PersistScope::ProcessKeepsRunning);
    });
    let transitions: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with("[viewport] maximized:"))
        .collect();
    assert_eq!(transitions.len(), 2);
    assert!(transitions[0].contains("false -> true reported=Some(true) minimized=false"));
    assert!(transitions[1].contains("true -> false reported=Some(false) minimized=false"));
    assert!(
        transitions
            .iter()
            .all(|line| line.contains("native_zoomed=None"))
    );

    let saves: Vec<_> = lines
        .iter()
        .filter(|line| line.starts_with("[window] save state:"))
        .collect();
    assert_eq!(saves.len(), 1);
    assert!(
        saves[0]
            .contains("scope=ProcessKeepsRunning maximized=false tracked=false geometry=Complete")
    );
    assert!(saves[0].contains("size=Some([1000.0, 700.0]) pos=Some([20.0, 40.0])"));
    assert!(
        transitions
            .iter()
            .all(|line| line.contains("geometry=Complete"))
    );
    assert!(
        saves[0].contains(
            crate::safe_format!(
                "native_visible=None native_zoomed=None native_normal={:?}",
                None::<[i32; 4]>
            )
            .as_str()
        )
    );
    assert!(!app.settings.window_maximized);
    assert_eq!(app.settings.window_size, Some([1000.0, 700.0]));
    assert_eq!(app.settings.window_pos, Some([20.0, 40.0]));
}

#[test]
fn tray_start_1417_adopted_list_consumes_pending_default() {
    let mut app = fixture();
    let target = folder(&app, "adopted");
    app.load_folder_and_finish_for_test(target.clone());
    settle(&mut app);
    app.default_startup_target_pending = true;
    let before = startup_ops::INITIAL_DISPATCH_RETIRE_REQUESTS.with(std::cell::Cell::get);
    app.dispatch_pending_default_startup_target();
    assert!(!app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());
    assert_eq!(app.current_folder.as_ref(), Some(&target));
    assert_eq!(
        startup_ops::INITIAL_DISPATCH_RETIRE_REQUESTS.with(std::cell::Cell::get),
        before + 1
    );
    app.dispatch_pending_default_startup_target();
    assert_eq!(
        startup_ops::INITIAL_DISPATCH_RETIRE_REQUESTS.with(std::cell::Cell::get),
        before + 1
    );
}

#[test]
fn tray_start_1417_waits_for_quit_remote_and_accepted_open() {
    let mut app = fixture();
    let target = folder(&app, "default-after-wait");
    specific(&mut app, &target);
    let ctx = egui::Context::default();
    app.default_startup_target_pending = true;
    app.shutdown_requested.store(true, Ordering::SeqCst);
    app.dispatch_pending_default_startup_target();
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());
    app.shutdown_requested.store(false, Ordering::SeqCst);

    let handle = acquire_remote(&mut app);
    app.dispatch_pending_default_startup_target();
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());

    // Return while hidden keeps the same pending request.
    app.window_visible = false;
    release_remote(&mut app, &handle);
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());
    app.window_visible = true;

    let request = folder(&app, "refused-explicit");
    assert_eq!(
        app.start_startup_open_request_with_navigation(
            ExplicitOpenPath::new(request, ViewerOpenRequest::preferences()),
            StartupOpenPathSource::Activation,
            &ctx,
            None,
        ),
        StartupOpenAdmission::Admitted
    );
    let (tx, mut result) = hold_result(&mut app);
    app.render_initial_open(&ctx);
    assert!(app.default_startup_target_pending);
    result.resolved = None;
    result.folder_scan = None;
    result.scan_policy = None;
    tx.send(result).unwrap();
    app.render_initial_open(&ctx);
    assert!(!app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_some());
    settle(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
}

#[test]
fn tray_start_1417_explicit_initial_fallback_is_owned_by_existing_resolver() {
    let mut app = fixture();
    let default = folder(&app, "explicit-fallback");
    specific(&mut app, &default);
    let request = folder(&app, "explicit-request");
    let ctx = egui::Context::default();
    assert_eq!(
        app.start_startup_open_request_with_navigation(
            ExplicitOpenPath::new(request, ViewerOpenRequest::preferences()),
            StartupOpenPathSource::InitialStartup,
            &ctx,
            None,
        ),
        StartupOpenAdmission::Admitted
    );
    assert!(!app.default_startup_target_pending);
    let (tx, mut result) = hold_result(&mut app);
    result.resolved = None;
    result.folder_scan = None;
    result.scan_policy = None;
    tx.send(result).unwrap();
    app.render_initial_open(&ctx);
    assert!(!app.default_startup_target_pending);
    let (tx, result) = hold_result(&mut app);
    assert_scanned(&result, &default);
    tx.send(result).unwrap();
    settle(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&default));
    app.render_initial_open(&ctx);
    assert!(app.startup_open_path_resolve_pending.is_none());
}

#[test]
fn tray_start_1417_cursor_survives_before_list_adoption() {
    let mut app = fixture();
    let target = folder(&app, "cursor-target");
    std::fs::create_dir(target.join("selected")).unwrap();
    specific(&mut app, &target);
    app.settings.last_folder = Some(target.clone());
    app.settings.last_cursor_name = Some("previous".to_owned());
    app.settings.last_cursor_rows_above = Some(3);
    app.initialized = false;
    app.persist_window_state_and_flush(PersistScope::ProcessKeepsRunning);
    assert_eq!(app.settings.last_cursor_name.as_deref(), Some("previous"));
    assert_eq!(app.settings.last_cursor_rows_above, Some(3));
    let saved = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(saved.last_cursor_name.as_deref(), Some("previous"));
    assert_eq!(saved.last_cursor_rows_above, Some(3));

    let ctx = egui::Context::default();
    app.window_visible = false;
    app.render_initial_open(&ctx);
    assert!(app.default_startup_target_pending);
    app.persist_window_state_and_flush(PersistScope::ProcessKeepsRunning);
    assert_eq!(app.settings.last_cursor_name.as_deref(), Some("previous"));
    assert_eq!(app.settings.last_cursor_rows_above, Some(3));
    let saved = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(saved.last_cursor_name.as_deref(), Some("previous"));
    assert_eq!(saved.last_cursor_rows_above, Some(3));

    app.window_visible = true;
    app.render_initial_open(&ctx);
    let (tx, result) = hold_result(&mut app);
    app.persist_window_state_and_flush(PersistScope::ProcessKeepsRunning);
    assert_eq!(app.settings.last_cursor_name.as_deref(), Some("previous"));
    assert_eq!(app.settings.last_cursor_rows_above, Some(3));
    let saved = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(saved.last_cursor_name.as_deref(), Some("previous"));
    assert_eq!(saved.last_cursor_rows_above, Some(3));

    tx.send(result).unwrap();
    settle(&mut app);
    assert!(!app.main_list_not_adopted());
    let selected = app
        .items
        .iter()
        .position(|item| item.name() == "selected")
        .unwrap();
    app.selected = Some(selected);
    let expected = app.cursor_to_persist().expect("adopted physical cursor");
    app.persist_window_state_and_flush(PersistScope::ProcessKeepsRunning);
    assert_eq!(
        app.settings.last_cursor_name.as_deref(),
        Some(expected.0.as_str())
    );
    assert_eq!(app.settings.last_cursor_rows_above, Some(expected.1));
    app.selected = None;
    app.persist_window_state_and_flush(PersistScope::ProcessKeepsRunning);
    assert!(app.settings.last_cursor_name.is_none());
    assert!(app.settings.last_cursor_rows_above.is_none());
    let saved = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert!(saved.last_cursor_name.is_none());
    assert!(saved.last_cursor_rows_above.is_none());
}

#[test]
fn tray_start_1417_residency_matches_hide_to_tray() {
    for paused in [false, true] {
        let mut app = fixture();
        let root = folder(&app, "idle-root");
        let index_data = app.tmp.path().join("tray-index");
        app.indexer_init = IndexerInit::Ready(
            crate::indexer_manager::IndexerManager::new_at(
                &index_data,
                &[],
                crate::settings::IndexerSpeedProfile::default(),
                Arc::clone(&app.activity_gate),
                Vec::new(),
            )
            .unwrap(),
        );
        let settings = (*app.settings).clone();
        app.idle_prepare.seed_settings_for_test(&settings, root);
        app.settings.minimize_to_tray_on_close = true;
        app.settings.pause_indexer_while_minimized = paused;
        app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        app.start_in_tray_requested = true;
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        app.reconcile_startup_visibility(&ctx, &mut frame);
        assert!(!app.window_visible);
        assert_eq!(app.activity_gate.is_paused(), paused);
        let policy = app.idle_prepare.owner.policy();
        assert!(policy.in_tray);
        assert!(app.indexer_init.as_ref().unwrap().io_sem().is_throttled());

        app.sync_after_restore(&ctx);
        app.hide_to_tray(&ctx);
        assert!(!app.window_visible);
        assert_eq!(app.activity_gate.is_paused(), paused);
        assert_eq!(app.idle_prepare.owner.policy(), policy);
        assert!(app.indexer_init.as_ref().unwrap().io_sem().is_throttled());
        app.sync_after_restore(&ctx);
    }
}

#[test]
fn tray_start_1417_registration_failure_restores_and_next_close_exits() {
    for moment in ["before", "hidden", "shown"] {
        let mut app = fixture();
        app.settings.minimize_to_tray_on_close = true;
        app.start_in_tray_requested = moment != "shown";
        app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        if moment == "before" {
            app.tray_controller
                .as_ref()
                .unwrap()
                .fail_registration_for_test();
        }
        app.reconcile_startup_visibility(&ctx, &mut frame);
        assert_eq!(app.window_visible, moment != "hidden");
        if moment != "before" {
            app.tray_controller
                .as_ref()
                .unwrap()
                .fail_registration_for_test();
        }
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.poll_tray_events(ctx);
            let visible = app.window_visible;
            app.commit_startup_maximize_after_native_restore(
                ctx, &frame, visible, false, false, true,
            );
        });
        let restored = output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .filter(|command| matches!(command, egui::ViewportCommand::Visible(true)))
            .count();
        assert_eq!(restored, usize::from(moment == "hidden"));
        output.drop_without_applying_deltas();
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.poll_tray_events(ctx);
            let visible = app.window_visible;
            app.commit_startup_maximize_after_native_restore(
                ctx, &frame, visible, false, false, true,
            );
        });
        assert!(
            !output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|command| matches!(command, egui::ViewportCommand::Visible(true)))
        );
        output.drop_without_applying_deltas();
        assert!(app.window_visible);
        assert!(!app.activity_gate.is_paused());
        assert!(!app.tray_residency_available());
        app.sync_tray_with_settings(&ctx);
        assert!(!app.tray_controller.as_ref().unwrap().is_available());

        let mut backend = eframe::HeadlessEpiIntegration::new(ctx);
        let mut input = egui::RawInput::default();
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        let _ = backend.update_logic_only(&mut app.app, input);
        assert!(backend.should_close(), "{moment}");
        assert!(app.window_visible);
    }
}

#[test]
fn tray_start_1417_registration_failure_during_quit_keeps_hidden() {
    let mut app = fixture();
    app.settings.minimize_to_tray_on_close = true;
    app.window_visible = false;
    app.tray_controller = Some(crate::tray::TrayController::quitting_controller_for_test());
    app.tray_controller
        .as_ref()
        .unwrap()
        .fail_registration_for_test();
    app.poll_tray_events(&egui::Context::default());
    assert!(!app.window_visible);
}

#[test]
fn tray_start_1417b_tray_off_restores_before_hiding_icon_unless_quitting() {
    for quitting in [false, true] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        app.settings.minimize_to_tray_on_close = true;
        app.tray_controller = Some(if quitting {
            crate::tray::TrayController::quitting_controller_for_test()
        } else {
            crate::tray::TrayController::controller_for_test()
        });
        app.window_visible = false;
        app.settings.minimize_to_tray_on_close = false;
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.sync_tray_with_settings(ctx)
        });
        assert_eq!(app.window_visible, !quitting);
        assert!(!app.tray_controller.as_ref().unwrap().wants_icon());
        assert!(!app.tray_residency_available());
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::Visible(true)))
                .count(),
            0,
            "ordinary tray residency keeps winit's visible flag"
        );
        output.drop_without_applying_deltas();
    }
}

#[test]
fn tray_start_1417b_resumed_tray_close_without_residency_closes_normally() {
    use crate::app::root_lifecycle::RootCloseIntent;
    for (setting, has_controller) in [(false, false), (false, true), (true, false)] {
        let mut app = fixture();
        app.settings.minimize_to_tray_on_close = setting;
        if has_controller {
            app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        }
        assert!(!app.tray_residency_available());
        let ctx = egui::Context::default();
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.resume_root_lifecycle_close(ctx, RootCloseIntent::TrayHide);
        });
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(commands.contains(&egui::ViewportCommand::Close));
        assert!(!commands.contains(&egui::ViewportCommand::CancelClose));
        assert!(app.window_visible);
        output.drop_without_applying_deltas();
    }
}

#[test]
fn tray_start_1417_waits_for_nonmodal_rar_owner() {
    use crate::ui_dialogs::archive_convert::{
        ArchiveConvertCompletionPolicy, ArchiveConvertMsg, ArchiveConvertPhase, ArchiveConvertState,
    };
    let mut app = fixture();
    let target = folder(&app, "default-after-rar");
    specific(&mut app, &target);
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.archive_convert = Some(Box::new(ArchiveConvertState {
        src_path: target.join("source.rar"),
        input_seq: app.input_seq,
        format: crate::archive_converter::ArchiveFormat::Rar,
        password: None,
        password_input: String::new(),
        phase: ArchiveConvertPhase::Scanning,
        cancel: Arc::clone(&cancel),
        rx,
        pending_nav: None,
        pending_direct_nav: None,
        allow_direct_read: true,
        completion: ArchiveConvertCompletionPolicy::Navigation(app.archive_convert_context_id()),
        restore_intent: StartupListIntent::PreservePresentation,
        pending_sibling_output: None,
        auto_fullscreen: false,
        deferred_fullscreen: None,
        suppress_confirm: false,
        suppress_confirm_next_time: false,
    }));
    assert!(!app.archive_convert_dialog_visible());
    assert!(!app.main_list_request_pending());
    assert!(app.accepted_open_pending());
    app.default_startup_target_pending = true;
    let ctx = startup_test_context(&mut app);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    startup_test_full(&mut backend, &mut app, Vec::new());
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());
    assert!(!cancel.load(Ordering::Relaxed));
    // Show the RAR error in one pass. Escape acknowledges it after the next
    // initial-open checkpoint, so the root UI tail owes another repaint.
    tx.send(ArchiveConvertMsg::ScanDone(Err(
        crate::archive_converter::ConvertError::NoImages,
    )))
    .unwrap();
    startup_test_full(&mut backend, &mut app, Vec::new());
    assert!(app.archive_convert_dialog_visible());
    assert!(app.default_startup_target_pending);
    startup_test_full(
        &mut backend,
        &mut app,
        vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert!(app.archive_convert.is_none());
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());
    startup_test_full(&mut backend, &mut app, Vec::new());
    let previous_ui_wake = || {
        default_repaint_count(
            &ctx,
            include_str!("../app.rs"),
            "src/app.rs",
            "if !self.indexer_init.overlay_active() && self.default_startup_target_ready()",
        )
    };
    assert_eq!(previous_ui_wake(), 1);
    assert!(!app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_some());
    settle(&mut app);
    startup_test_full(&mut backend, &mut app, Vec::new());
    assert_eq!(previous_ui_wake(), 0);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
}

#[test]
fn tray_start_1417_explicit_initial_does_not_arm_default() {
    let mut app = fixture();
    let explicit = folder(&app, "explicit");
    let default = folder(&app, "default");
    specific(&mut app, &default);
    app.initialized = false;
    app.set_startup_open_path(explicit.clone());
    app.render_initial_open(&egui::Context::default());
    assert!(!app.default_startup_target_pending);
    settle(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&explicit));
}

#[test]
fn tray_start_1417_restore_root_visible_precedes_startup_maximize_once() {
    let mut app = fixture();
    app.window_visible = false;
    app.startup_window_geometry =
        crate::startup_window_geometry::StartupWindowGeometry::AwaitingVisibleMaximize;
    app.initial_tray_visibility =
        crate::startup_window_geometry::InitialTrayVisibility::AwaitingNativeShow;
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    frame.settle_initial_native_visibility_hidden();
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.sync_after_restore(ctx);
        // A second notification of the same visible HWND does not emit a command.
        app.sync_after_restore(ctx);
        // Exercise the command commit used after the native visibility sample,
        // without creating an HWND or calling IsWindowVisible.
        app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, false, true);
    });
    let commands: Vec<_> = output.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .filter(|command| {
            matches!(
                command,
                egui::ViewportCommand::Visible(_) | egui::ViewportCommand::Maximized(_)
            )
        })
        .cloned()
        .collect();
    assert_eq!(
        commands,
        vec![
            egui::ViewportCommand::Visible(true),
            egui::ViewportCommand::Maximized(true)
        ]
    );
    output.drop_without_applying_deltas();
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.sync_after_restore(ctx);
        app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, false, true);
    });
    assert!(
        !output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Visible(true)))
    );
    output.drop_without_applying_deltas();
}

#[test]
fn tray_start_1417_startup_maximize_waits_for_native_restore_once() {
    use crate::startup_window_geometry::StartupWindowGeometry;

    let mut app = fixture();
    app.window_visible = true;
    app.startup_window_geometry = StartupWindowGeometry::AwaitingVisibleMaximize;
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    frame.settle_initial_native_visibility_hidden();

    // Sample the same three native facts as the root UI tail, without borrowing
    // the process-wide restore counter or creating a window in the App fixture.
    for (visible, minimized, restoring, expected_commands) in [
        (true, false, true, 0),
        (false, false, false, 0),
        (true, true, false, 0),
        (true, false, false, 1),
        (true, false, false, 0),
    ] {
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.startup_window_geometry
                .begin_frame(ctx.cumulative_frame_nr());
            app.commit_startup_maximize_after_native_restore(
                ctx, &frame, visible, minimized, restoring, true,
            );
        });
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::Maximized(true)))
                .count(),
            expected_commands,
        );
        if restoring || !visible || minimized {
            assert_eq!(
                app.startup_window_geometry,
                StartupWindowGeometry::AwaitingVisibleMaximize
            );
        } else if expected_commands == 1 {
            assert!(app.startup_window_geometry.maximize_queued());
        } else {
            assert_eq!(app.startup_window_geometry, StartupWindowGeometry::Complete);
        }
        output.drop_without_applying_deltas();
    }
}

#[test]
fn tray_start_1417b_preserve_foreground_startup_maximize_waits_until_foreground() {
    use crate::startup_window_geometry::StartupWindowGeometry;
    use crate::window_activation::MainRestorePolicy;

    let mut app = fixture();
    app.window_visible = false;
    app.startup_window_geometry = StartupWindowGeometry::AwaitingVisibleMaximize;
    app.initial_tray_visibility =
        crate::startup_window_geometry::InitialTrayVisibility::AwaitingNativeShow;
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    frame.settle_initial_native_visibility_hidden();
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.sync_after_restore_with_policy(ctx, MainRestorePolicy::PreserveForeground);
        app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, false, false);
    });
    assert!(app.window_visible);
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Visible(true))
    );
    assert!(
        !output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Maximized(true))
    );
    output.drop_without_applying_deltas();
    assert_eq!(
        app.startup_window_geometry,
        StartupWindowGeometry::AwaitingForegroundMaximize
    );
    assert!(app.startup_window_geometry.maximized_to_save(false));
    for (visible, minimized, restoring, foreground, count) in [
        (false, false, false, true, 0),
        (true, true, false, true, 0),
        (true, false, true, true, 0),
        (true, false, false, false, 0),
        (true, false, false, true, 1),
        (true, false, false, true, 0),
    ] {
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.startup_window_geometry
                .begin_frame(ctx.cumulative_frame_nr());
            app.commit_startup_maximize_after_native_restore(
                ctx, &frame, visible, minimized, restoring, foreground,
            );
        });
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::Maximized(true)))
                .count(),
            count
        );
        if !visible || minimized || restoring || !foreground {
            assert_eq!(
                app.startup_window_geometry,
                StartupWindowGeometry::AwaitingForegroundMaximize
            );
            assert!(app.startup_window_geometry.maximized_to_save(false));
        }
        output.drop_without_applying_deltas();
    }
    assert_eq!(app.startup_window_geometry, StartupWindowGeometry::Complete);
}

#[test]
fn tray_start_1417b_activate_restore_releases_foreground_maximize_wait() {
    use crate::startup_window_geometry::StartupWindowGeometry;
    use crate::window_activation::MainRestorePolicy;
    let mut app = fixture();
    app.window_visible = false;
    app.startup_window_geometry = StartupWindowGeometry::AwaitingForegroundMaximize;
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    frame.settle_initial_native_visibility_hidden();
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.sync_after_restore_with_policy(ctx, MainRestorePolicy::Activate);
        assert_eq!(
            app.startup_window_geometry,
            StartupWindowGeometry::AwaitingVisibleMaximize
        );
        app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, false, false);
    });
    assert!(
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Maximized(true))
    );
    output.drop_without_applying_deltas();
}

#[test]
fn tray_start_1417b_exit_while_waiting_for_foreground_keeps_maximize_and_normal_size() {
    use crate::startup_window_geometry::StartupWindowGeometry;
    let mut app = fixture();
    app.main_hwnd = None;
    app.settings.ui_scale_factor = 1.0;
    app.startup_window_geometry = StartupWindowGeometry::AwaitingForegroundMaximize;
    app.last_window_maximized = false;
    app.last_inner_size = Some([960.0, 640.0]);
    app.persist_window_state_and_flush(PersistScope::ProcessIsStopping);
    assert!(app.settings.window_maximized);
    assert_eq!(app.settings.window_size, Some([960.0, 640.0]));
}

#[test]
fn tray_start_1417c_slot_arms_only_after_initial_frame_and_before_adoption() {
    use crate::startup_window_geometry::StartupWindowGeometry;
    use crate::tray::TrayPlacement;
    for (maximize, early_open, already_adopted) in [
        (true, false, false),
        (true, true, true),
        (true, true, false),
        (false, false, false),
    ] {
        let mut app = fixture();
        app.startup_window_geometry = StartupWindowGeometry::NormalSizePending {
            size: [960.0, 640.0],
            maximize_after_show: maximize,
        };
        let slot = crate::tray::new_placement_slot();
        app.placement_slot = Some(slot.clone());
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        frame.settle_initial_native_visibility_hidden();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.enter_tray_residency(ctx, false);
            app.apply_deferred_initial_size(ctx, &frame);
            app.prepare_initial_tray_placement(ctx, false);
            assert!(slot.lock().unwrap().is_none());
            if already_adopted {
                app.sync_after_restore(ctx);
            }
        })
        .drop_without_applying_deltas();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.prepare_initial_tray_placement(ctx, early_open);
            assert_eq!(
                matches!(*slot.lock().unwrap(), Some(TrayPlacement::MaximizeOnShow)),
                maximize && !early_open
            );
            // Adoption consumes even a marker that the native thread did not take.
            app.sync_after_restore(ctx);
            assert!(slot.lock().unwrap().is_none());
        })
        .drop_without_applying_deltas();
        ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.prepare_initial_tray_placement(ctx, false);
            assert!(slot.lock().unwrap().is_none());
        })
        .drop_without_applying_deltas();
    }
}

#[test]
fn tray_start_1417c_normal_tracking_stays_live_until_native_maximize() {
    use crate::startup_window_geometry::StartupWindowGeometry;
    let mut app = fixture();
    app.startup_window_geometry = StartupWindowGeometry::AwaitingVisibleMaximize;
    app.last_inner_size = Some([800.0, 600.0]);
    let ctx = egui::Context::default();
    for (width, height, zoomed) in [(960.0, 640.0, false), (1920.0, 1129.0, true)] {
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.inner_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, height),
        ));
        viewport.maximized = Some(false);
        ctx.run_pass(input, |ctx| {
            app.track_window_rect_with_native_zoomed(ctx, |_| zoomed)
        })
        .drop_without_applying_deltas();
        assert_eq!(app.last_inner_size, Some([960.0, 640.0]));
    }
}

#[test]
fn tray_start_1417c_visible_sync_waits_for_native_restore_even_without_maximize() {
    use crate::startup_window_geometry::{InitialTrayVisibility, StartupWindowGeometry};
    use crate::window_activation::MainRestorePolicy;
    for geometry in [
        StartupWindowGeometry::Complete,
        StartupWindowGeometry::AwaitingVisibleMaximize,
    ] {
        let mut app = fixture();
        app.window_visible = false;
        app.initial_tray_visibility = InitialTrayVisibility::AwaitingNativeShow;
        app.startup_window_geometry = geometry;
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        frame.settle_initial_native_visibility_hidden();
        for (restoring, expected) in [(true, 0), (false, 1), (false, 0)] {
            let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.sync_after_restore_with_policy(ctx, MainRestorePolicy::PreserveForeground);
                app.commit_startup_maximize_after_native_restore(
                    ctx, &frame, true, false, restoring, false,
                );
            });
            let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
            assert_eq!(
                commands
                    .iter()
                    .filter(|c| matches!(c, egui::ViewportCommand::Visible(true)))
                    .count(),
                expected
            );
            assert!(!commands.contains(&egui::ViewportCommand::Maximized(true)));
            output.drop_without_applying_deltas();
        }
        assert!(!app.initial_tray_visibility.pending());
        if geometry.awaiting_maximize() {
            assert_eq!(
                app.startup_window_geometry,
                StartupWindowGeometry::AwaitingForegroundMaximize
            );
        }
    }
}

#[test]
fn tray_start_1417c_exit_restore_table_preserves_normal_size_and_maximize_intent() {
    use crate::startup_window_geometry::{InitialTrayVisibility, StartupWindowGeometry};
    use crate::window_activation::MainRestorePolicy;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        NeverOpen,
        OpenThenQuit,
        OpenThenQuitBeforeAdoption,
        QuitThenOpen,
        QuitThenConcurrentOpenWins,
        AdoptThenQuitBeforeMaximize,
        PreserveThenQuit,
    }

    for case in [
        Case::NeverOpen,
        Case::OpenThenQuit,
        Case::OpenThenQuitBeforeAdoption,
        Case::QuitThenOpen,
        Case::QuitThenConcurrentOpenWins,
        Case::AdoptThenQuitBeforeMaximize,
        Case::PreserveThenQuit,
    ] {
        for maximize in [false, true] {
            for tray_quit in [false, true] {
                let mut app = fixture();
                app.window_visible = false;
                app.settings.minimize_to_tray_on_close = true;
                app.initial_tray_visibility = InitialTrayVisibility::AwaitingNativeShow;
                app.startup_window_geometry = if maximize {
                    StartupWindowGeometry::AwaitingVisibleMaximize
                } else {
                    StartupWindowGeometry::Complete
                };
                app.settings.ui_scale_factor = 1.0;
                app.last_window_maximized = false;
                app.last_inner_size = Some([960.0, 640.0]);
                let ctx = egui::Context::default();
                let mut frame = eframe::Frame::_new_kittest();
                frame.settle_initial_native_visibility_hidden();
                // Opening before quit can be natively maximized through the slot.
                // The serial quit-first path is a cloaked normal window instead.
                let native_max = maximize
                    && matches!(
                        case,
                        Case::OpenThenQuit
                            | Case::OpenThenQuitBeforeAdoption
                            | Case::QuitThenConcurrentOpenWins
                            | Case::AdoptThenQuitBeforeMaximize
                    );
                if native_max {
                    app.placement_slot = Some(crate::tray::new_placement_slot());
                    *app.placement_slot.as_ref().unwrap().lock().unwrap() =
                        Some(crate::tray::TrayPlacement::MaximizedOnShow);
                }
                let adopted_before_quit = matches!(
                    case,
                    Case::OpenThenQuit | Case::AdoptThenQuitBeforeMaximize | Case::PreserveThenQuit
                );
                let maximize_before_quit = case == Case::OpenThenQuit;
                let mut visible_commands = 0;
                let mut maximize_commands = 0;
                if adopted_before_quit {
                    let mut input = egui::RawInput::default();
                    let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
                    viewport.maximized = Some(native_max);
                    let output = ctx.run_pass(input, |ctx| {
                        if case == Case::PreserveThenQuit {
                            app.sync_after_restore_with_policy(
                                ctx,
                                MainRestorePolicy::PreserveForeground,
                            );
                        } else {
                            app.reconcile_main_window_visibility(ctx, true);
                        }
                        if maximize_before_quit || case == Case::PreserveThenQuit {
                            app.commit_startup_maximize_after_native_restore(
                                ctx,
                                &frame,
                                true,
                                false,
                                false,
                                case != Case::PreserveThenQuit,
                            );
                        }
                    });
                    let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
                    visible_commands += commands
                        .iter()
                        .filter(|c| matches!(c, egui::ViewportCommand::Visible(true)))
                        .count();
                    maximize_commands += commands
                        .iter()
                        .filter(|c| matches!(c, egui::ViewportCommand::Maximized(true)))
                        .count();
                    output.drop_without_applying_deltas();
                    assert!(app.window_visible);
                }
                if tray_quit {
                    app.tray_controller =
                        Some(crate::tray::TrayController::quitting_controller_for_test());
                } else {
                    app.shutdown_requested
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                }
                if matches!(
                    case,
                    Case::OpenThenQuitBeforeAdoption | Case::QuitThenConcurrentOpenWins
                ) {
                    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                        app.reconcile_main_window_visibility(ctx, true);
                        app.commit_startup_maximize_after_native_restore(
                            ctx, &frame, true, false, true, true,
                        );
                    });
                    assert!(
                        !output.viewport_output[&egui::ViewportId::ROOT]
                            .commands
                            .iter()
                            .any(|c| matches!(
                                c,
                                egui::ViewportCommand::Visible(true)
                                    | egui::ViewportCommand::Maximized(true)
                            ))
                    );
                    output.drop_without_applying_deltas();
                }
                let mut input = egui::RawInput::default();
                let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
                viewport.inner_rect = Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    if native_max {
                        egui::vec2(1920.0, 1129.0)
                    } else {
                        egui::vec2(960.0, 640.0)
                    },
                ));
                // The headless fixture supplies the actual native maximize report
                // at receipt consumption; stale-report tracking has its own test.
                viewport.maximized = Some(native_max);
                let output = ctx.run_pass(input, |ctx| {
                    app.startup_window_geometry
                        .begin_frame(ctx.cumulative_frame_nr());
                    app.reconcile_main_window_visibility(ctx, true);
                    app.track_window_rect_with_native_zoomed(ctx, |_| native_max);
                    app.commit_startup_maximize_after_native_restore(
                        ctx, &frame, true, false, false, true,
                    );
                });
                let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
                visible_commands += commands
                    .iter()
                    .filter(|c| matches!(c, egui::ViewportCommand::Visible(true)))
                    .count();
                maximize_commands += commands
                    .iter()
                    .filter(|c| matches!(c, egui::ViewportCommand::Maximized(true)))
                    .count();
                output.drop_without_applying_deltas();
                assert!(app.window_visible, "{case:?} {maximize} {tray_quit}");
                assert_eq!(visible_commands, 1, "{case:?} {maximize} {tray_quit}");
                assert_eq!(maximize_commands, 0, "{case:?} {maximize} {tray_quit}");
                if maximize && !native_max {
                    assert!(app.startup_window_geometry.awaiting_maximize());
                } else {
                    assert_eq!(app.startup_window_geometry, StartupWindowGeometry::Complete);
                }
                app.persist_window_state_and_flush(PersistScope::ProcessIsStopping);
                assert_eq!(
                    app.settings.window_maximized, maximize,
                    "{case:?} {maximize} {tray_quit}"
                );
                assert_eq!(
                    app.settings.window_size,
                    Some([960.0, 640.0]),
                    "{case:?} {maximize} {tray_quit}"
                );
            }
        }
    }
}

#[test]
fn tray_start_1417c_exit_before_root_ui_keeps_maximize_intent() {
    use crate::startup_window_geometry::{InitialTrayVisibility, StartupWindowGeometry};
    let mut app = fixture();
    app.window_visible = false;
    app.initial_tray_visibility = InitialTrayVisibility::AwaitingNativeShow;
    app.startup_window_geometry = StartupWindowGeometry::AwaitingVisibleMaximize;
    app.last_inner_size = Some([960.0, 640.0]);
    app.settings.ui_scale_factor = 1.0;
    app.shutdown_requested
        .store(true, std::sync::atomic::Ordering::SeqCst);
    app.persist_window_state_and_flush(PersistScope::ProcessIsStopping);
    assert!(app.settings.window_maximized);
    assert_eq!(app.settings.window_size, Some([960.0, 640.0]));
    assert!(app.initial_tray_visibility.pending());
}

#[test]
fn tray_start_1417c_native_maximize_receipt_preserves_current_geometry() {
    use crate::startup_window_geometry::{InitialTrayVisibility, StartupWindowGeometry};
    use crate::tray::TrayPlacement;
    for (native_maximized, quitting) in [(false, false), (true, false), (false, true), (true, true)]
    {
        let mut app = fixture();
        app.window_visible = false;
        app.initial_tray_visibility = InitialTrayVisibility::AwaitingNativeShow;
        app.startup_window_geometry = StartupWindowGeometry::AwaitingVisibleMaximize;
        app.settings.ui_scale_factor = 1.0;
        app.last_inner_size = Some([960.0, 640.0]);
        app.last_window_maximized = true;
        let slot = crate::tray::new_placement_slot();
        *slot.lock().unwrap() = Some(TrayPlacement::MaximizedOnShow);
        app.placement_slot = Some(slot.clone());
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        frame.settle_initial_native_visibility_hidden();

        // App can adopt the visible window before the native restore guard drops.
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.sync_after_restore(ctx);
            app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, true, true);
        });
        assert!(
            !output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Maximized(true))
        );
        output.drop_without_applying_deltas();
        assert!(matches!(
            *slot.lock().unwrap(),
            Some(TrayPlacement::MaximizedOnShow)
        ));
        assert!(app.startup_window_geometry.awaiting_maximize());

        if quitting {
            app.shutdown_requested
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        let mut input = egui::RawInput::default();
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.maximized = Some(native_maximized);
        viewport.inner_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            if native_maximized {
                egui::vec2(1920.0, 1129.0)
            } else {
                egui::vec2(1200.0, 800.0)
            },
        ));
        let output = ctx.run_pass(input, |ctx| {
            // The grid's normal tracking is intentionally omitted here. The
            // receipt must record the rect even on a frame that only reaches the tail.
            app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, false, true);
        });
        let commands = &output.viewport_output[&egui::ViewportId::ROOT].commands;
        assert!(commands.contains(&egui::ViewportCommand::Visible(true)));
        assert!(!commands.contains(&egui::ViewportCommand::Maximized(true)));
        output.drop_without_applying_deltas();
        assert!(slot.lock().unwrap().is_none());
        assert_eq!(app.startup_window_geometry, StartupWindowGeometry::Complete);
        let normal_size = if native_maximized {
            [960.0, 640.0]
        } else {
            [1200.0, 800.0]
        };
        app.persist_window_state_and_flush(if quitting {
            PersistScope::ProcessIsStopping
        } else {
            PersistScope::ProcessKeepsRunning
        });
        assert_eq!(app.settings.window_maximized, native_maximized);
        assert_eq!(app.settings.window_size, Some(normal_size));

        if !quitting && !native_maximized {
            ctx.run_pass(egui::RawInput::default(), |ctx| app.hide_to_tray(ctx))
                .drop_without_applying_deltas();
            assert!(!app.settings.window_maximized);
            let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
                app.sync_after_restore(ctx);
                app.commit_startup_maximize_after_native_restore(
                    ctx, &frame, true, false, false, true,
                );
            });
            assert!(
                !output.viewport_output[&egui::ViewportId::ROOT]
                    .commands
                    .contains(&egui::ViewportCommand::Maximized(true))
            );
            output.drop_without_applying_deltas();
            assert_eq!(app.startup_window_geometry, StartupWindowGeometry::Complete);
        }
    }
}

#[test]
fn tray_start_1417c_hide_before_tail_consumes_native_maximize_receipt() {
    use crate::startup_window_geometry::StartupWindowGeometry;
    use crate::tray::TrayPlacement;
    let mut app = fixture();
    app.window_visible = true;
    app.startup_window_geometry = StartupWindowGeometry::AwaitingVisibleMaximize;
    app.last_window_maximized = true;
    app.settings.ui_scale_factor = 1.0;
    let slot = crate::tray::new_placement_slot();
    *slot.lock().unwrap() = Some(TrayPlacement::MaximizedOnShow);
    app.placement_slot = Some(slot.clone());
    let ctx = egui::Context::default();
    let mut input = egui::RawInput::default();
    let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
    viewport.maximized = Some(false);
    viewport.inner_rect = Some(egui::Rect::from_min_size(
        egui::Pos2::ZERO,
        egui::vec2(1200.0, 800.0),
    ));
    ctx.run_pass(input, |ctx| app.hide_to_tray(ctx))
        .drop_without_applying_deltas();
    assert_eq!(app.startup_window_geometry, StartupWindowGeometry::Complete);
    assert!(slot.lock().unwrap().is_none());
    assert!(!app.settings.window_maximized);
    assert_eq!(app.settings.window_size, Some([1200.0, 800.0]));
    let mut frame = eframe::Frame::_new_kittest();
    frame.settle_initial_native_visibility_hidden();
    let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
        app.sync_after_restore(ctx);
        app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, false, true);
    });
    assert!(
        !output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Maximized(true))
    );
    output.drop_without_applying_deltas();
}

#[test]
fn tray_start_1417c_restore_without_native_maximize_receipt_keeps_deferred_maximize() {
    use crate::startup_window_geometry::StartupWindowGeometry;
    use crate::window_activation::MainRestorePolicy;
    for policy in [
        MainRestorePolicy::Activate,
        MainRestorePolicy::PreserveForeground,
    ] {
        let mut app = fixture();
        app.window_visible = false;
        app.startup_window_geometry = StartupWindowGeometry::AwaitingVisibleMaximize;
        app.placement_slot = Some(crate::tray::new_placement_slot());
        let ctx = egui::Context::default();
        let mut frame = eframe::Frame::_new_kittest();
        frame.settle_initial_native_visibility_hidden();
        let output = ctx.run_pass(egui::RawInput::default(), |ctx| {
            app.sync_after_restore_with_policy(ctx, policy);
            app.commit_startup_maximize_after_native_restore(ctx, &frame, true, false, false, true);
        });
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .filter(|c| matches!(c, egui::ViewportCommand::Maximized(true)))
                .count(),
            1
        );
        assert!(app.startup_window_geometry.maximize_queued());
        output.drop_without_applying_deltas();
    }
}

#[test]
fn tray_start_1417_process_exit_before_open_keeps_list_restore_and_cursor() {
    let mut app = fixture();
    let target = folder(&app, "exit-before-open");
    let restore = StartupListRestore::V1 {
        target: physical(&target),
        cursor: Some(ListCursorHint {
            name: "previous.png".into(),
            rows_above: Some(4),
        }),
    };
    app.settings.startup_folder_mode = StartupFolderMode::Previous;
    app.settings.startup_list_restore = Some(restore.clone());
    app.settings.last_folder = Some(target);
    app.settings.last_cursor_name = Some("previous.png".to_owned());
    app.settings.last_cursor_rows_above = Some(4);
    app.window_visible = false;
    app.initialized = false;
    app.render_initial_open(&egui::Context::default());
    assert!(app.default_startup_target_pending);
    assert!(app.main_list_not_adopted());
    app.persist_window_state_and_flush(PersistScope::ProcessIsStopping);
    let saved = crate::settings_db::with_db_result(|db| db.load_into_settings()).unwrap();
    assert_eq!(saved.startup_list_restore, Some(restore));
    assert_eq!(saved.last_cursor_name.as_deref(), Some("previous.png"));
    assert_eq!(saved.last_cursor_rows_above, Some(4));
}

// egui records the caller even when another repaint already has a shorter
// deadline. Match the exact production site so unrelated worker/dialog wakeups
// cannot make these regressions pass.
fn default_repaint_count(ctx: &egui::Context, source: &str, file: &str, condition: &str) -> usize {
    let line = source
        .lines()
        .position(|line| line.contains(condition))
        .unwrap() as u32
        + 2;
    ctx.repaint_causes()
        .iter()
        .filter(|cause| cause.file.replace('\\', "/").ends_with(file) && cause.line == line)
        .count()
}

fn startup_test_full(
    backend: &mut eframe::HeadlessEpiIntegration,
    app: &mut App,
    events: Vec<egui::Event>,
) {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(960.0, 640.0),
        )),
        events,
        ..Default::default()
    };
    backend.update(app, input).drop_without_applying_deltas();
}

fn startup_test_context(app: &mut App) -> egui::Context {
    app.indexer_init = IndexerInit::Unavailable;
    app.settings.update_check_enabled = false;
    app.settings.minimize_to_tray_on_close = false;
    app.last_main_focused = true;
    app.settings.creative_luts.clear();
    app.creative_lut_library = crate::creative_lut::CreativeLutLibrary::default();
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
    ctx
}

#[test]
fn tray_start_1417_remote_return_logic_only_wakes_default_dispatch_once() {
    use crate::remote_ipc::session::RemoteControlPhase;
    let mut app = fixture();
    drop(app.book_resume_writer.take());
    let target = folder(&app, "remote-logic-return");
    specific(&mut app, &target);
    let ctx = startup_test_context(&mut app);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    let handle = crate::remote_ipc::session::SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "tray-start-return".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: mimageviewer_ipc::SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    let deadline = Instant::now() + Duration::from_secs(30);
    while handle.snapshot().phase != RemoteControlPhase::RemoteActive {
        let _ = backend.update_logic_only(&mut app.app, egui::RawInput::default());
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    app.default_startup_target_pending = true;
    // A discarded hydration terminal is serviced by logic, independently of
    // the mounted grid. Remote's drain and the terminal both finish this pass.
    app.activate_sidecar_restore_modal_for_test(target.clone());
    assert!(app.accepted_open_pending());
    handle.local_disconnect();
    let _ = backend.update_logic_only(&mut app.app, egui::RawInput::default());
    assert_eq!(handle.snapshot().phase, RemoteControlPhase::Local);
    assert!(!app.accepted_open_pending());
    assert!(app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_none());

    startup_test_full(&mut backend, &mut app, Vec::new());
    let previous_logic_wake = || {
        default_repaint_count(
            &ctx,
            include_str!("logic_service.rs"),
            "src/app/logic_service.rs",
            "if default_waited_for_open && self.default_startup_target_ready()",
        )
    };
    assert_eq!(previous_logic_wake(), 1);
    assert!(!app.default_startup_target_pending);
    assert!(app.startup_open_path_resolve_pending.is_some());
    settle(&mut app);
    startup_test_full(&mut backend, &mut app, Vec::new());
    assert_eq!(previous_logic_wake(), 0);
    assert_eq!(app.current_folder.as_ref(), Some(&target));
}
