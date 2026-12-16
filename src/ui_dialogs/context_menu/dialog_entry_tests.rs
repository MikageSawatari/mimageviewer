use super::*;

fn set_blocker(app: &mut crate::app::App, blocker: &str) {
    match blocker {
        "none" => {}
        "operation" => app.show_operation_customize = true,
        "preferences" => app.show_preferences = true,
        "restore" => app.show_settings_restore = true,
        "about" => app.show_about_dialog = true,
        _ => unreachable!(),
    }
}

fn target(app: &crate::app::App, surface: ContextMenuSurface) -> NativeGridContextMenuTarget {
    app.context_menu_target(0, app.items[0].clone(), false, false, None, surface, None)
}

fn image_app() -> crate::app::AppTestEnvForTest {
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![GridItem::Image(app.tmp.path().join("image.png"))];
    app.visible_indices = vec![0];
    app.selected = Some(0);
    app
}

#[test]
fn section11018_context_settings_handler_obeys_other_dialogs_on_both_surfaces() {
    for surface in [ContextMenuSurface::Grid, ContextMenuSurface::Fullscreen] {
        for native in [false, true] {
            for blocker in ["none", "operation", "preferences", "restore", "about"] {
                let mut app = image_app();
                set_blocker(&mut app, blocker);
                app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
                app.fs_context_menu_idx = Some(0);
                let menu_target = target(&app, surface);
                let ctx = egui::Context::default();
                let command = MenuCommand::OpenExternalToolSettings;
                if native {
                    let result = app.dispatch_native_context_menu_result(
                        &ctx,
                        NativeContextMenuResult::MivCommand(command),
                        &menu_target,
                    );
                    assert!(matches!(result, NativeGridContextMenuOutcome::Consumed {
                        close_fullscreen,
                        nav: None,
                        script_slot: None,
                    } if close_fullscreen == (blocker == "none" && surface == ContextMenuSurface::Fullscreen)));
                } else {
                    app.dispatch_grid_context_command(
                        &ctx,
                        command,
                        &menu_target,
                        DisplayMirrorSource::EguiContextMenu,
                    );
                }
                assert_eq!(
                    app.preferences_requested_page.is_some(),
                    blocker == "none",
                    "{surface:?}, native={native}, blocker={blocker}"
                );
                assert_eq!(
                    app.show_preferences,
                    matches!(blocker, "none" | "preferences")
                );
                // Reading admission must not retire the menu's owning context.
                assert!(app.context_menu_idx.is_some());
                assert_eq!(app.fs_context_menu_idx, Some(0));
            }
        }
    }
}

#[test]
fn section11018_context_name_and_delete_handlers_ignore_only_the_calling_menu() {
    for blocker in ["none", "operation", "preferences", "restore", "about"] {
        for command in [
            MenuCommand::NewFolder,
            MenuCommand::Rename,
            MenuCommand::MoveToRecycleBin,
        ] {
            let mut app = image_app();
            set_blocker(&mut app, blocker);
            app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
            let mut menu_target = target(&app, ContextMenuSurface::Grid);
            if command == MenuCommand::NewFolder {
                menu_target.is_folder_context = true;
                menu_target.folder_command_target = Some(app.tmp.path().to_path_buf());
            }
            menu_target.delete_targets = vec![DeleteTarget::from_grid_item(&app.items[0]).unwrap()];
            app.dispatch_native_grid_context_command(
                &egui::Context::default(),
                command.clone(),
                &menu_target,
            );
            let opened = match command {
                MenuCommand::NewFolder => app.show_new_folder_dialog,
                MenuCommand::Rename => app.show_rename_dialog,
                MenuCommand::MoveToRecycleBin => app.show_delete_confirm,
                _ => unreachable!(),
            };
            assert_eq!(opened, blocker == "none", "{command:?}, {blocker}");
        }
    }
}

#[test]
fn section11018_context_immediate_commands_still_run_during_other_dialogs() {
    for blocker in ["operation", "preferences", "restore", "about"] {
        let mut app = image_app();
        set_blocker(&mut app, blocker);
        app.checked.insert(0);
        app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
        let menu_target = target(&app, ContextMenuSurface::Grid);
        app.dispatch_native_grid_context_command(
            &egui::Context::default(),
            MenuCommand::Deselect,
            &menu_target,
        );
        assert!(app.checked.is_empty(), "{blocker}");
        assert!(app.context_menu_idx.is_some());
    }
}

#[test]
fn section11018_context_edit_paste_blocks_confirmation_but_keeps_immediate_apply() {
    use crate::edit_bundle::{EditBundleClipboard, PageEditBundle};
    for bulk in [false, true] {
        for existing_edit in [false, true] {
            for blocker in ["none", "operation"] {
                let mut app = image_app();
                app.edit_bundle_clipboard = Some(Box::new(EditBundleClipboard {
                    source_label: "fixture".into(),
                    bundle: PageEditBundle {
                        source_size: [1, 1],
                        ..Default::default()
                    },
                }));
                let generation = app.items_generation;
                app.page_dims_cache.record(
                    generation,
                    0,
                    crate::page_dims::PagePixelDimensions::Canonical(
                        crate::page_dims::CanonicalPageDimensions::new(1, 1),
                    ),
                );
                let key = app.page_path_key(0).unwrap();
                if existing_edit {
                    app.adjusted_page_keys.insert(key);
                }
                set_blocker(&mut app, blocker);
                let menu_target = target(&app, ContextMenuSurface::Grid);
                app.dispatch_native_grid_context_command(
                    &egui::Context::default(),
                    if bulk {
                        MenuCommand::BulkPasteEditBundle
                    } else {
                        MenuCommand::PasteEditBundle
                    },
                    &menu_target,
                );
                let pending = app.edit_bundle_paste_pending.is_some()
                    || app.edit_bundle_apply_pending.is_some()
                    || app.edit_bundle_bulk_pending.is_some();
                assert_eq!(
                    pending,
                    !(existing_edit && blocker == "operation"),
                    "bulk={bulk}, existing={existing_edit}, {blocker}"
                );
            }
        }
    }
}

#[test]
fn section11018_fullscreen_fallback_rejects_settings_without_closing_viewer() {
    use egui_kittest::kittest::Queryable;
    for blocked in [false, true] {
        let mut app = image_app();
        app.settings.use_native_shell_context_menu = false;
        app.cached_handlers.insert(".png".into(), Vec::new());
        app.fullscreen_idx = Some(0);
        app.fs_context_menu_idx = Some(0);
        app.fs_context_menu_pos = egui::pos2(10.0, 10.0);
        if blocked {
            app.show_operation_customize = true;
        }
        let mut harness = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(1000.0, 850.0))
            .build_ui_state(
                |ui, state| {
                    let (app, close) = state;
                    *close |= app.show_fs_context_menu(ui.ctx()).close;
                },
                (app, false),
            );
        harness.run();
        harness.get_by_label("アプリケーションで開く…").click();
        harness.run();
        harness.get_by_label("外部ツールの設定…").click();
        harness.run();
        assert_eq!(harness.state().1, !blocked);
        assert_eq!(harness.state().0.show_preferences, !blocked);
    }
}

#[cfg(windows)]
#[test]
fn section11018_detached_context_settings_rejects_without_changing_owner() {
    let ctx = egui::Context::default();
    let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(
        &ctx,
        crate::settings::SpreadMode::Single,
    );
    app.toggle_detached_viewer_mode();
    app.mark_active_detached_viewport_rendered(&ctx);
    assert!(app.current_viewer_session_is_detached_or_switching());
    let owner = app.projected_viewer_context_id_for_test();
    app.show_operation_customize = true;
    app.fs_context_menu_idx = Some(0);
    let menu_target = target(&app, ContextMenuSurface::Fullscreen);
    let result = app.dispatch_native_context_menu_result(
        &ctx,
        NativeContextMenuResult::MivCommand(MenuCommand::OpenExternalToolSettings),
        &menu_target,
    );
    assert!(matches!(
        result,
        NativeGridContextMenuOutcome::Consumed {
            close_fullscreen: false,
            nav: None,
            script_slot: None,
        }
    ));
    assert!(!app.show_preferences);
    assert_eq!(app.projected_viewer_context_id_for_test(), owner);
    assert!(app.current_viewer_session_is_detached_or_switching());
}
