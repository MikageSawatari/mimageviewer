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
            let result = mounted
                .request_main_window_dialog_from_viewer(&egui::Context::default(), preferences());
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
        let result = app.request_main_window_dialog_from_viewer(
            &egui::Context::default(),
            MainWindowDialogRequest::FavoritesEditor,
        );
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

#[test]
fn section1129_hidden_or_minimized_root_refuses_detached_request() {
    for minimized in [false, true] {
        let mut app = setup_app();
        app.window_visible = minimized;
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .minimized = Some(minimized);
        ctx.run_ui(input, |ui| {
            assert_eq!(
                app.request_main_window_dialog_from_viewer(ui.ctx(), preferences()),
                MainWindowDialogOpen::Refused
            );
        })
        .drop_without_applying_deltas();
        assert!(!app.show_preferences);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.fs_feedback_toast.is_some());
    }
}

#[test]
fn section1129_embedded_frame_handoff_wins_over_context_navigation() {
    std::thread::spawn(|| {
        for (embedded, ctrl) in [(false, true), (false, false), (true, true), (true, false)] {
            let mut app = setup_app();
            let parent = directory(&app, "embedded-dialog");
            mount_pdf_reader(&mut app, &parent.join("book.pdf"));
            app.settings.auto_fullscreen_zip_pdf = false;
            let ctx = egui::Context::default();
            let _driver = close_grid_driver(&mut app, &ctx);
            if embedded {
                app.viewer_presentation = ViewerPresentation::MainWindow;
                app.native_video_in_window_active = true;
                assert!(app.fullscreen_embedded_still_active());
            }
            inject_panel(&mut app, &ctx, false);
            if ctrl {
                ctx.data_mut(|data| {
                    data.insert_temp(egui::Id::unique("section1129_ctrl_nav"), 1i32)
                });
            } else {
                ctx.data_mut(|data| {
                    data.insert_temp(egui::Id::unique("section1129_mouse_nav"), true)
                });
            }
            frame(&mut app, &ctx);
            assert!(app.fullscreen_idx.is_none());
            assert!(app.show_preferences);
            assert!(app.mouse_ring_nav.is_none());
        }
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
fn section1129_detached_panel_refuses_embedded_main_and_enumeration_reopens() {
    std::thread::spawn(|| {
        for pending in [false, true] {
            let mut app = setup_app();
            let parent = directory(&app, "embedded-sibling");
            let book = parent.join("book.pdf");
            std::fs::write(&book, b"%PDF-1.4\n").unwrap();
            mount_pdf_reader(&mut app, &book);
            app.settings.video_in_window_mode = true;
            let ctx = egui::Context::default();
            let _driver = close_grid_driver(&mut app, &ctx);
            app.viewer_presentation = ViewerPresentation::MainWindow;
            app.native_video_in_window_active = true;
            if pending {
                app.fullscreen_idx = None;
                app.fs_nav_after_pdf_enumerate = Some(DeferredFsReopen {
                    viewer_adoption: ViewerOpenAdoption::ContextContinuation,
                    history_trigger: HistoryTrigger::UserChosen,
                    resume_slideshow: false,
                    target: DeferredFsTarget::First(ArchiveBookEntry::Activation),
                    position: true.into(),
                    from_explicit_open: true,
                    preserve_after_password_prompt: true,
                });
                assert!(app.main_embedded_fullscreen_reopen_pending());
            } else {
                assert!(app.fullscreen_embedded_still_active());
            }
            app.build_active_context_for_test(Some(91), DetachedSource::Book, |bundle| {
                bundle.items = vec![GridItem::Image(PathBuf::from("detached.png"))];
                bundle.thumbnails = vec![ThumbnailState::Pending];
                bundle.image_metas = vec![None];
                bundle.visible_indices = vec![0];
                bundle.fullscreen_idx = Some(0);
                bundle.viewer_presentation = ViewerPresentation::DetachedWindow;
                bundle.detached_viewer_independent_active = true;
            });
            let detached = app.active_viewer_context_id();
            app.with_active_viewer_context(|mounted| {
                inject_panel(mounted, &ctx, false);
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    let rect =
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 720.0));
                    let result = mounted.draw_adjustment_panel(
                        ui,
                        rect,
                        Some((400, 600)),
                        Default::default(),
                    );
                    assert_eq!(result, MainWindowDialogOpen::Refused);
                })
                .drop_without_applying_deltas();
                assert_eq!(mounted.fullscreen_idx, Some(0));
                assert!(mounted.fs_feedback_toast.is_some());
            })
            .unwrap();
            assert!(!app.show_preferences);
            assert_eq!(app.active_viewer_context_id(), detached);
            assert_eq!(app.fullscreen_idx, if pending { None } else { Some(0) });
            if pending {
                let pages = vec![crate::pdf_loader::PdfPageEntry {
                    page_num: 0,
                    mtime: 0,
                    file_size: 9,
                }];
                app.pdf_enumerate_pending = Some(Box::new((
                    book.clone(),
                    None,
                    crate::pdf_loader::completed_enumerate_handle_for_test(&book, Ok(pages)),
                    Box::new(OpenRequestOwner::Navigation),
                    None,
                    PdfOpenPhase::ColdCandidate {
                        auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
                        retained_source: None,
                        restore_intent: StartupListIntent::ExplicitList,
                    },
                    crate::pdf_loader::LeasedEpubPath::try_new(book.clone()).unwrap(),
                )));
                app.poll_pdf_enumerate();
                app.finish_page_identity_preparation_for_test();
                assert_eq!(app.fullscreen_idx, Some(0));
                assert!(app.fullscreen_embedded_still_active());
                assert!(!app.show_preferences);
                assert_eq!(app.active_viewer_context_id(), detached);
            }
        }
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
    let accepted = app.request_main_window_dialog_from_viewer(&ctx, preferences());
    assert_eq!(accepted, MainWindowDialogOpen::OpenedCloseViewer);
    app.execute_page_overview_key_action(&ctx, &crate::keymap::KeyAction::FsPageOverviewToggle);
    assert!(app.page_overview.session().is_none());
    assert!(app.show_preferences);
    assert!(accepted.closes_viewer());
}

#[test]
fn section1129_deferred_secondary_overview_cannot_drop_handoff() {
    std::thread::spawn(|| {
        let mut app = setup_app();
        let parent = directory(&app, "deferred-overview-dialog");
        mount_pdf_reader(&mut app, &parent.join("book.pdf"));
        app.settings.auto_fullscreen_zip_pdf = false;
        let ctx = egui::Context::default();
        let _driver = close_grid_driver(&mut app, &ctx);
        inject_panel(&mut app, &ctx, false);
        // Replace recognition only; the real proposal application, command admission,
        // and frame footer still execute in their production order.
        ctx.data_mut(|data| {
            data.insert_temp(egui::Id::unique("section1129_deferred_overview"), true)
        });
        frame(&mut app, &ctx);
        assert!(app.show_preferences);
        assert!(app.fullscreen_idx.is_none());
        assert!(app.mouse_ring_nav.is_none());
        assert!(app.page_overview.session().is_none());
        assert!(
            ctx.data(
                |data| data.get_temp::<bool>(egui::Id::unique("section1129_deferred_overview"))
            )
            .is_none()
        );
    })
    .join()
    .unwrap();
}
