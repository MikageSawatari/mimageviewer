//! Headless production fullscreen passes; no product process or desktop input.
use super::*;
use crate::ui_dialogs::preferences::{PreferencesOpenRequest, PreferencesPage};

fn preferences() -> MainWindowDialogRequest {
    MainWindowDialogRequest::Preferences(PreferencesOpenRequest::page(PreferencesPage::AiBackend))
}

#[test]
fn section1129_entry_decision_table_and_refusal_preserves_flags() {
    let mut app = setup_app();
    assert_eq!(
        app.request_main_window_dialog_from_viewer(preferences()),
        MainWindowDialogOpen::Opened
    );
    assert!(app.show_preferences);
    app.show_preferences = false;
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    assert_eq!(
        app.request_main_window_dialog_from_viewer(preferences()),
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
        app.request_main_window_dialog_from_viewer(preferences()),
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
        app.request_main_window_dialog_from_viewer(preferences()),
        MainWindowDialogOpen::Refused
    );
    assert!(!app.show_preferences);
    assert!(!app.show_favorites_editor);
}

#[test]
fn section1129_detached_reads_parked_main_root_without_closing_either_context() {
    for main_presentation in [
        None,
        Some(ViewerPresentation::MainWindow),
        Some(ViewerPresentation::Fullscreen),
    ] {
        let mut app = setup_app();
        app.fullscreen_idx = main_presentation.map(|_| 0);
        app.viewer_presentation = main_presentation.unwrap_or(ViewerPresentation::MainWindow);
        app.build_active_context_for_test(Some(91), DetachedSource::Book, |bundle| {
            bundle.fullscreen_idx = Some(0);
            bundle.viewer_presentation = ViewerPresentation::DetachedWindow;
            bundle.detached_viewer_independent_active = true;
        });
        app.with_active_viewer_context(|mounted| {
            assert!(!mounted.viewer_session_blocks_main_window());
            let result = mounted.request_main_window_dialog_from_viewer(preferences());
            assert_eq!(
                result,
                if main_presentation.is_some() {
                    MainWindowDialogOpen::Refused
                } else {
                    MainWindowDialogOpen::Opened
                }
            );
            assert_eq!(mounted.fullscreen_idx, Some(0));
            assert_eq!(mounted.show_preferences, main_presentation.is_none());
            assert_eq!(
                mounted.fs_feedback_toast.is_some(),
                main_presentation.is_some()
            );
        })
        .unwrap();
        assert_eq!(app.fullscreen_idx, main_presentation.map(|_| 0));
        assert!(app.active_viewer_context_id().is_some());
    }
}

#[test]
fn section1129_embedded_requester_closes_but_detached_requester_stays_open() {
    for presentation in [
        ViewerPresentation::MainWindow,
        ViewerPresentation::DetachedWindow,
    ] {
        let mut app = setup_app();
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = presentation;
        let result =
            app.request_main_window_dialog_from_viewer(MainWindowDialogRequest::FavoritesEditor);
        assert_eq!(
            result,
            if presentation == ViewerPresentation::MainWindow {
                MainWindowDialogOpen::OpenedCloseViewer
            } else {
                MainWindowDialogOpen::Opened
            }
        );
        assert!(app.show_favorites_editor);
        assert_eq!(app.fullscreen_idx, Some(0));
    }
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
