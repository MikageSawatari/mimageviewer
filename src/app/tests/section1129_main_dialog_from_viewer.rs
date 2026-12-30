//! Headless production fullscreen passes; no product process or desktop input.
use super::*;
use crate::ui_dialogs::preferences::{PreferencesOpenRequest, PreferencesPage};

fn preferences() -> MainWindowDialogRequest {
    MainWindowDialogRequest::Preferences(PreferencesOpenRequest::page(PreferencesPage::AiBackend))
}

#[test]
fn section1129_detached_request_opens_without_closing_viewer() {
    let mut app = setup_app();
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    assert_eq!(
        app.request_main_window_dialog_from_viewer(&egui::Context::default(), preferences()),
        MainWindowDialogOpen::Opened
    );
    assert!(app.show_preferences);
    assert_eq!(app.fullscreen_idx, Some(0));
    assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
    assert!(app.fs_feedback_toast.is_none());
}

fn key_frame(
    app: &mut App,
    ctx: &egui::Context,
    key: egui::Key,
    mut body: impl FnMut(&mut App, &mut egui::Ui),
) {
    struct ClearKeyFrame;
    impl Drop for ClearKeyFrame {
        fn drop(&mut self) {
            crate::key_input::clear_test_frame();
        }
    }
    let _clear = ClearKeyFrame;
    let modifiers = egui::Modifiers::CTRL;
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 640.0),
            )),
            events: std::iter::once(egui::Event::ModifiersChanged(modifiers))
                .chain([true, false].into_iter().map(|pressed| egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }))
                .collect(),
            ..Default::default()
        },
        |ui| {
            crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
                operation_id: crate::key_input::KeyOperationId::unassigned(),
                source_hwnd: 1,
                source_viewport: egui::ViewportId::ROOT,
                virtual_key: if key == egui::Key::ArrowDown {
                    0x28
                } else {
                    0x22
                },
                scan_code: 0,
                extended: true,
                pressed: true,
                repeat: false,
                ctrl: true,
                shift: false,
                alt: false,
            }]);
            app.refresh_keyboard_owner_for_flipbook_test(ui.ctx());
            body(app, ui);
        },
    )
    .drop_without_applying_deltas();
}

#[test]
fn section1129_real_navigation_keys_and_panel_keep_parent_return_once() {
    std::thread::spawn(|| {
        let _keys = crate::key_input::lock_test_input();
        for key in [egui::Key::ArrowDown, egui::Key::PageDown] {
            let mut app = setup_app();
            app.active_quick_folder_slot = None;
            let parent = directory(&app, "real-key-dialog");
            let book = parent.join("book.pdf");
            std::fs::write(&book, b"%PDF-1.4\n").unwrap();
            mount_pdf_reader(&mut app, &book);
            let ctx = egui::Context::default();
            let _driver = close_grid_driver(&mut app, &ctx);
            app.native_video_in_window_active = true;
            app.settings.video_in_window_mode = true;
            app.viewer_presentation = ViewerPresentation::MainWindow;
            assert!(app.fullscreen_embedded_still_active());
            // Prove that these physical/logical inputs produce the competing candidate,
            // without executing navigation or using a candidate injection in production.
            key_frame(&mut app, &ctx, key, |app, ui| {
                let action = app.handle_fs_key_input(ui.ctx(), 0, false);
                if key == egui::Key::ArrowDown {
                    assert_eq!(action.ctrl_nav, Some(1));
                } else {
                    assert!(matches!(
                        action.book_nav,
                        Some(crate::ui_fullscreen::FsBookNavigationRequest::Sibling {
                            delta: 1,
                            ..
                        })
                    ));
                }
            });
            inject_panel(&mut app, &ctx, false);
            key_frame(&mut app, &ctx, key, |app, ui| {
                app.render_fullscreen_viewport(ui)
            });
            assert!(app.show_preferences);
            assert!(app.folder_nav_pending.is_none());
            let nav = app
                .take_pending_return_to_parent_nav()
                .expect("handoff close accepted");
            assert!(app.apply_fullscreen_close_nav_immediate(nav));
            let (tx, result, cancel) = hold_scan_reply(&mut app);
            let request_id = pending_close_request_id(&app);
            for _ in 0..3 {
                frame(&mut app, &ctx);
                assert!(app.folder_nav_pending.is_none());
                assert_eq!(pending_close_request_id(&app), request_id);
                assert!(!cancel.load(Ordering::Relaxed));
                assert!(app.show_preferences);
                assert!(
                    app.fs_close_return_navigation_wait_active(),
                    "only the accepted close owns the navigation lock"
                );
            }
            tx.send(result).unwrap();
            app.finish_direct_navigation_scan_for_test();
            assert!(app.fullscreen_idx.is_none());
            assert!(app.folder_nav_pending.is_none());
            assert!(!app.fs_nav_is_locked());
            assert_eq!(app.current_folder.as_ref(), Some(&parent));
            let generation = app.items_generation;
            for _ in 0..3 {
                frame(&mut app, &ctx);
                assert!(app.show_preferences);
                assert!(app.folder_nav_pending.is_none());
                assert!(app.folder_pane_open_pending.is_none());
                assert!(!app.fs_nav_is_locked());
                assert_eq!(app.items_generation, generation);
            }
        }
    })
    .join()
    .unwrap();
}

#[test]
fn section1129_entry_decision_table_and_refusal_preserves_flags() {
    let mut app = setup_app();
    assert_eq!(
        app.request_main_window_dialog_from_viewer(&egui::Context::default(), preferences()),
        MainWindowDialogOpen::Opened
    );
    assert!(app.show_preferences);
    app.show_preferences = false;
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    assert_eq!(
        app.request_main_window_dialog_from_viewer(&egui::Context::default(), preferences()),
        MainWindowDialogOpen::OpenedCloseViewer
    );
    assert_eq!(
        app.fullscreen_idx,
        Some(0),
        "entry only returns close intent"
    );
    app.show_preferences = false;
    app.show_favorites_editor = true;
    assert_eq!(
        app.request_main_window_dialog_from_viewer(&egui::Context::default(), preferences()),
        MainWindowDialogOpen::Refused
    );
    assert!(!app.show_preferences);
    assert_eq!(app.fullscreen_idx, Some(0));
    app.show_favorites_editor = false;
    let _held = app.hold_preferences_transfer_for_test();
    assert!(
        !app.open_preferences_request(PreferencesOpenRequest::page(PreferencesPage::AiBackend))
    );
    assert_eq!(
        app.request_main_window_dialog_from_viewer(&egui::Context::default(), preferences()),
        MainWindowDialogOpen::Refused
    );
    assert!(!app.show_preferences);
    assert!(!app.show_favorites_editor);
}

fn inject_panel(app: &mut App, ctx: &egui::Context, favorites: bool) {
    app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Adjustment;
    if favorites {
        app.adjustment_mode = crate::ui_helpers::MetadataPanelOpenState::Closed;
        app.fs_info_panel.locked = true;
    } else {
        app.adjustment_mode = crate::ui_helpers::MetadataPanelOpenState::ByPointer;
    }
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique(if favorites {
                "section1129_metadata_request"
            } else {
                "section1129_adjustment_request"
            }),
            true,
        )
    });
}

fn frame(app: &mut App, ctx: &egui::Context) -> usize {
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 640.0),
            )),
            ..Default::default()
        },
        |ui| app.render_fullscreen_viewport(ui),
    );
    let focus_count = output
        .viewport_output
        .values()
        .flat_map(|viewport| &viewport.commands)
        .filter(|command| matches!(command, egui::ViewportCommand::Focus))
        .count();
    output.drop_without_applying_deltas();
    focus_count
}

fn pending_close_request_id(app: &App) -> u64 {
    let FolderOpenScanPurpose::DirectNavigation(call) =
        &app.folder_pane_open_pending.as_ref().unwrap().purpose
    else {
        panic!("parent return must retain the directory continuation");
    };
    call.navigation
        .as_ref()
        .unwrap()
        .close_return_presentation()
        .unwrap()
        .request_id
}

#[test]
fn section1129_real_fullscreen_panels_close_once_and_keep_dialog() {
    std::thread::spawn(|| {
        for favorites in [false, true] {
            let mut app = setup_app();
            let parent = directory(&app, "panel-immediate");
            mount_pdf_reader(&mut app, &parent.join("book.pdf"));
            app.settings.auto_fullscreen_zip_pdf = false;
            let ctx = egui::Context::default();
            let _driver = close_grid_driver(&mut app, &ctx);
            inject_panel(&mut app, &ctx, favorites);
            frame(&mut app, &ctx);
            assert!(app.fullscreen_idx.is_none());
            assert_eq!(app.show_preferences, !favorites);
            assert_eq!(app.show_favorites_editor, favorites);
            assert!(!app.viewer_session_blocks_main_window());
            // The modal flag stays set, but no fullscreen is left to consume blocked input.
            assert!(app.any_modal_dialog_open_for_fullscreen_keys());
        }
    })
    .join()
    .unwrap();
}

#[test]
fn section1129_parent_scan_survives_frames_and_adopts_once() {
    std::thread::spawn(|| {
        for favorites in [false, true] {
            let mut app = setup_app();
            let parent = directory(&app, "panel-parent");
            let book = parent.join("book.pdf");
            std::fs::write(&book, b"%PDF-1.4\n").unwrap();
            mount_pdf_reader(&mut app, &book);
            let ctx = egui::Context::default();
            let mut driver = close_grid_driver(&mut app, &ctx);
            inject_panel(&mut app, &ctx, favorites);
            frame(&mut app, &ctx);
            let nav = app
                .take_pending_return_to_parent_nav()
                .expect("frame close accepted");
            assert!(app.apply_fullscreen_close_nav_immediate(nav));
            let (tx, result, cancel) = hold_scan_reply(&mut app);
            let request_id = pending_close_request_id(&app);
            let request = Arc::clone(&app.folder_pane_open_pending.as_ref().unwrap().cancel);
            for _ in 0..3 {
                frame(&mut app, &ctx);
                assert!(!cancel.load(Ordering::Relaxed));
                assert_eq!(pending_close_request_id(&app), request_id);
                assert!(Arc::ptr_eq(
                    &request,
                    &app.folder_pane_open_pending.as_ref().unwrap().cancel
                ));
            }
            tx.send(result).unwrap();
            close_grid_frame(
                &mut app,
                &mut driver,
                &parent,
                &[GridItem::PdfFile(book.clone())],
                None,
            )
            .drop_without_applying_deltas();
            assert!(app.fullscreen_idx.is_none());
            assert_eq!(app.current_folder.as_ref(), Some(&parent));
            assert_eq!(app.show_preferences, !favorites);
            assert_eq!(app.show_favorites_editor, favorites);
            let title = egui::Atoms::new(if favorites {
                "お気に入り"
            } else {
                "環境設定"
            });
            let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique(title.text()));
            assert!(
                ctx.memory(|memory| memory.areas().is_visible(&layer)),
                "dialog rendered in ROOT"
            );
            let generation = app.items_generation;
            frame(&mut app, &ctx);
            assert_eq!(app.items_generation, generation);
        }
    })
    .join()
    .unwrap();
}

#[test]
fn section1129_failed_parent_scan_does_not_retry_close() {
    std::thread::spawn(|| {
        let mut app = setup_app();
        let parent = directory(&app, "panel-error");
        let book = parent.join("book.pdf");
        std::fs::write(&book, b"%PDF-1.4\n").unwrap();
        mount_pdf_reader(&mut app, &book);
        let ctx = egui::Context::default();
        let _driver = close_grid_driver(&mut app, &ctx);
        inject_panel(&mut app, &ctx, false);
        frame(&mut app, &ctx);
        let nav = app.take_pending_return_to_parent_nav().unwrap();
        assert!(app.apply_fullscreen_close_nav_immediate(nav));
        let (tx, _, _) = hold_scan_reply(&mut app);
        tx.send(FolderOpenScanResult {
            scan: Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            policy: app.folder_scan_policy(),
            policy_mixed: false,
        })
        .unwrap();
        app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
        for _ in 0..3 {
            frame(&mut app, &ctx);
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(app.folder_pane_open_pending.is_none());
            assert!(app.take_pending_return_to_parent_nav().is_none());
            assert!(app.show_preferences);
        }
    })
    .join()
    .unwrap();
}

#[test]
fn section1129_preferences_already_open_does_not_close_new_fullscreen() {
    std::thread::spawn(|| {
        let mut app = setup_app();
        let parent = directory(&app, "panel-new-viewer");
        mount_pdf_reader(&mut app, &parent.join("book.pdf"));
        let ctx = egui::Context::default();
        let _driver = close_grid_driver(&mut app, &ctx);
        app.show_preferences = true;
        for _ in 0..3 {
            frame(&mut app, &ctx);
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(app.take_pending_return_to_parent_nav().is_none());
        }
    })
    .join()
    .unwrap();
}

#[test]
fn section1129_menu_close_and_panel_request_share_one_close() {
    std::thread::spawn(|| {
        let mut app = setup_app();
        let parent = directory(&app, "panel-and-menu");
        mount_pdf_reader(&mut app, &parent.join("book.pdf"));
        app.settings.auto_fullscreen_zip_pdf = false;
        let ctx = egui::Context::default();
        let _driver = close_grid_driver(&mut app, &ctx);
        inject_panel(&mut app, &ctx, false);
        // Existing OS-menu seam supplies the accepted close result of the external-tools
        // settings command. The real frame merges it with the panel's close intent.
        let menu = crate::app::native_video_context_menu_tests::MenuCapture::with_result(
            crate::ui_dialogs::context_menu::FsContextMenuResult {
                close: true,
                script_slot: None,
                folder_jump: None,
            },
        );
        app.fs_context_menu_idx = Some(0);
        assert_eq!(frame(&mut app, &ctx), 1, "one close focus command");
        assert_eq!(menu.calls().len(), 1);
        assert!(app.fullscreen_idx.is_none());
        assert!(app.show_preferences);
    })
    .join()
    .unwrap();
}

#[test]
fn section1129_native_menu_production_admission_keeps_first_preferences_page() {
    std::thread::spawn(|| {
        let mut app = setup_app();
        let parent = directory(&app, "native-menu-dialog");
        mount_pdf_reader(&mut app, &parent.join("book.pdf"));
        app.settings.auto_fullscreen_zip_pdf = false;
        let ctx = egui::Context::default();
        let _driver = close_grid_driver(&mut app, &ctx);
        let menu = crate::app::native_video_context_menu_tests::ExternalToolsMenuSelection::new();
        app.main_hwnd = Some(1); // The lower-level OS pump is replaced before this handle is read.
        app.fs_context_menu_idx = Some(0);
        inject_panel(&mut app, &ctx, false);
        assert_eq!(frame(&mut app, &ctx), 1);
        assert_eq!(menu.calls(), 1);
        assert!(app.fullscreen_idx.is_none());
        assert!(app.show_preferences);
        assert_eq!(
            app.preferences_requested_page.as_ref().unwrap().page,
            PreferencesPage::AiBackend
        );
        assert!(!app.dialog_entry_allowed());
    })
    .join()
    .unwrap();
}

#[test]
fn section1129_dialog_handoff_blocks_late_page_overview() {
    let mut app = setup_app();
    let parent = directory(&app, "late-overview");
    mount_pdf_reader(&mut app, &parent.join("book.pdf"));
    let ctx = egui::Context::default();
    let accepted =
        app.request_main_window_dialog_from_viewer(&egui::Context::default(), preferences());
    assert_eq!(accepted, MainWindowDialogOpen::OpenedCloseViewer);
    app.execute_page_overview_key_action(&ctx, &crate::keymap::KeyAction::FsPageOverviewToggle);
    assert!(app.page_overview.session().is_none());
    assert!(app.show_preferences);
    assert!(accepted.closes_viewer());
}

#[cfg(windows)]
#[test]
fn section1119_root_dialog_activation_linked_and_projected_context() {
    use crate::app::external_open::MainReturn;
    for independent in [false, true] {
        for (visible, minimized, refused, expected) in [
            (true, true, false, 1),
            (true, false, false, 0),
            (false, true, false, 0),
            (true, true, true, 0),
        ] {
            let mut app = setup_app();
            app.main_hwnd = None;
            app.window_visible = visible;
            let scope = crate::app::root_dialog_test_effects::Scope::new();
            let ctx = egui::Context::default();
            let check = |owner: &mut App| {
                owner.fullscreen_idx = Some(0);
                owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                owner.show_favorites_editor = refused;
                let mut raw = egui::RawInput::default();
                raw.viewports
                    .entry(egui::ViewportId::ROOT)
                    .or_default()
                    .minimized = Some(minimized);
                let mut output = ctx.run_pass(raw, |ctx| {
                    let result = owner.request_main_window_dialog_from_viewer(ctx, preferences());
                    assert_eq!(
                        result,
                        if refused {
                            MainWindowDialogOpen::Refused
                        } else {
                            MainWindowDialogOpen::Opened
                        }
                    );
                });
                output.textures_delta.clear();
                assert_eq!(
                    scope.take(),
                    vec![(MainReturn::Minimize, egui::ViewportId::ROOT); expected]
                );
                assert!(output.viewport_output.values().all(|vp| {
                    !vp.commands
                        .iter()
                        .any(|cmd| matches!(cmd, egui::ViewportCommand::Focus))
                }));
                assert_eq!(owner.fullscreen_idx, Some(0));
                output.drop_without_applying_deltas();
            };
            if independent {
                let id =
                    app.build_active_context_for_test(Some(1119001), DetachedSource::Book, |_| {});
                app.with_viewer_context(id, |owner| check(owner)).unwrap();
            } else {
                check(&mut app);
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn section1119_dialog_close_order_preserves_captured_minimize_return() {
    use crate::app::detached_close::{
        DetachedCloseOwner, MainReturnAction, MainReturnEffectsGuard,
    };
    use crate::app::detached_window_manager::DetachedWindowPurpose;
    use crate::app::external_open::MainReturn;
    for dialog_first in [false, true] {
        let mut app = setup_app();
        app.window_visible = true;
        app.main_hwnd = None;
        let ctx = egui::Context::default();
        let activation = crate::app::root_dialog_test_effects::Scope::new();
        let mut raw = egui::RawInput::default();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .minimized = Some(true);
        ctx.run_pass(raw, |ctx| {
            app.fullscreen_idx = Some(0);
            app.viewer_presentation = ViewerPresentation::DetachedWindow;
            assert_eq!(
                app.request_main_window_dialog_from_viewer(ctx, preferences()),
                MainWindowDialogOpen::Opened
            );
        })
        .drop_without_applying_deltas();
        assert_eq!(activation.take().len(), 1);
        if dialog_first {
            app.show_preferences = false;
        }
        let effects = MainReturnEffectsGuard::install();
        let owner = DetachedCloseOwner {
            placement_origin:
                crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
            lease: App::detached_session_lease(1119001),
            purpose: DetachedWindowPurpose::BrowserView,
            cause: ViewerCloseCause::User,
            main_return: MainReturn::Minimize,
        };
        assert!(app.apply_detached_close_batch(&ctx, &[owner], "section1119_close_order"));
        assert_eq!(
            effects.actions(),
            if dialog_first {
                vec![MainReturnAction::Minimize]
            } else {
                vec![]
            }
        );
    }
}

#[cfg(windows)]
#[test]
fn section1119_opened_close_viewer_keeps_focus_handoff() {
    std::thread::spawn(|| {
        for parent_scan in [false, true] {
            let mut app = setup_app();
            let parent = directory(&app, "section1119-handoff");
            let book = parent.join("book.pdf");
            std::fs::write(&book, b"%PDF-1.4\n").unwrap();
            mount_pdf_reader(&mut app, &book);
            app.main_hwnd = None;
            app.window_visible = true;
            app.settings.auto_fullscreen_zip_pdf = parent_scan;
            let ctx = egui::Context::default();
            let _driver = close_grid_driver(&mut app, &ctx);
            let effects = crate::app::root_dialog_test_effects::Scope::new();
            inject_panel(&mut app, &ctx, false);
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(960.0, 640.0),
            ));
            raw.viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .minimized = Some(true);
            let mut output = ctx.run_ui(raw, |ui| app.render_fullscreen_viewport(ui));
            output.textures_delta.clear();
            assert_eq!(effects.take().len(), 1);
            let focus = output
                .viewport_output
                .values()
                .flat_map(|vp| &vp.commands)
                .filter(|cmd| matches!(cmd, egui::ViewportCommand::Focus))
                .count();
            assert_eq!(focus, usize::from(!parent_scan));
            assert!(app.show_preferences);
            if parent_scan {
                assert!(app.take_pending_return_to_parent_nav().is_some());
            } else {
                assert!(app.fullscreen_idx.is_none());
            }
            output.drop_without_applying_deltas();
        }
    })
    .join()
    .unwrap();
}

#[cfg(windows)]
#[test]
fn section1119_failed_close_handoff_does_not_refocus_or_reactivate() {
    fn minimized_frame(app: &mut App, ctx: &egui::Context) -> usize {
        let mut raw = egui::RawInput::default();
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(960.0, 640.0),
        ));
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .minimized = Some(true);
        let mut output = ctx.run_ui(raw, |ui| app.render_fullscreen_viewport(ui));
        output.textures_delta.clear();
        let focus = output
            .viewport_output
            .values()
            .flat_map(|vp| &vp.commands)
            .filter(|cmd| matches!(cmd, egui::ViewportCommand::Focus))
            .count();
        output.drop_without_applying_deltas();
        focus
    }
    std::thread::spawn(|| {
        let mut app = setup_app();
        let parent = directory(&app, "panel-error");
        let book = parent.join("book.pdf");
        std::fs::write(&book, b"%PDF-1.4\n").unwrap();
        mount_pdf_reader(&mut app, &book);
        app.main_hwnd = None;
        app.window_visible = true;
        let effects = crate::app::root_dialog_test_effects::Scope::new();
        let ctx = egui::Context::default();
        let _driver = close_grid_driver(&mut app, &ctx);
        inject_panel(&mut app, &ctx, false);
        assert_eq!(minimized_frame(&mut app, &ctx), 0);
        assert_eq!(effects.take().len(), 1);
        let nav = app.take_pending_return_to_parent_nav().unwrap();
        assert!(app.apply_fullscreen_close_nav_immediate(nav));
        let (tx, _, _) = hold_scan_reply(&mut app);
        tx.send(FolderOpenScanResult {
            scan: Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied)),
            policy: app.folder_scan_policy(),
            policy_mixed: false,
        })
        .unwrap();
        app.poll_main_embedded_required_fullscreen_folder_open(&ctx);
        for _ in 0..3 {
            assert_eq!(minimized_frame(&mut app, &ctx), 0);
            assert!(effects.take().is_empty());
            assert_eq!(app.fullscreen_idx, Some(0));
            assert!(app.folder_pane_open_pending.is_none());
            assert!(app.take_pending_return_to_parent_nav().is_none());
            assert!(app.show_preferences);
        }
    })
    .join()
    .unwrap();
}
