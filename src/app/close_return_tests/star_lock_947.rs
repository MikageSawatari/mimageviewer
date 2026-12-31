//! §1.947: a close destination must satisfy the same fixed-scope admission as an open.
use super::*;
use crate::app::close_return::CloseReturnTarget;
use crate::snapshot::SnapshotSourceLabel;
use crate::ui_main::AddressBarNav;

fn rows(app: &mut App, items: Vec<GridItem>) {
    let len = items.len();
    app.items = items;
    app.page_identity_index = Arc::new(file_type_resume::PreparedPageIdentityIndex::prepare(
        &app.items,
        None,
        app.settings.file_type_visibility.clone(),
    ));
    app.thumbnails = vec![ThumbnailState::Failed; len];
    app.image_metas = vec![None; len];
    app.visible_indices = (0..len).collect();
    app.selected = None;
}

fn pin(app: &mut App, origin: &Path, items: Vec<GridItem>) {
    app.active_quick_folder_slot = None;
    app.current_folder = Some(origin.to_path_buf());
    rows(app, items);
    app.activate_snapshot(SnapshotSourceLabel::Mixed);
    assert!(app.is_snapshot_active());
    // Activation owns an asynchronous IndexOnly preparation. Publish the fixed
    // list's page map before replacing its source rows with a simulated reader.
    app.finish_page_identity_preparation_for_test();
    assert!(!app.sidecar_restore_active());
    app.fs_feedback_toast = None;
}

fn reader(app: &mut App, logical: &Path, physical: &Path, page: GridItem) {
    assert!(
        !app.sidecar_restore_active(),
        "reader fixture must not replace a listing whose page map is still being prepared"
    );
    app.current_folder = Some(physical.to_path_buf());
    app.archive_source_override = (logical != physical).then(|| logical.to_path_buf());
    rows(app, vec![page]);
    app.fullscreen_idx = Some(0);
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.auto_fullscreen_image_folders = true;
    app.fs_feedback_toast = None;
    assert!(app.auto_open_for_current_container());
}

fn pdf_reader(app: &mut App, path: &Path, page_num: u32) {
    reader(
        app,
        path,
        path,
        GridItem::PdfPage {
            pdf_path: path.to_path_buf(),
            page_num,
            content_type: None,
        },
    );
}

fn fixture(app: &mut AppTestEnvForTest) -> (PathBuf, PathBuf, Vec<GridItem>) {
    let root = app.tmp.path().join("fixed-books");
    let book = root.join("book.pdf");
    let fixed = vec![
        GridItem::Image(root.join("cover.png")),
        GridItem::PdfFile(book.clone()),
    ];
    pin(app, &root, fixed.clone());
    pdf_reader(app, &book, 2);
    (root, book, fixed)
}

#[track_caller]
fn no_scope_refusal(app: &App) {
    assert!(
        !app.fs_feedback_toast
            .as_ref()
            .is_some_and(|(message, _, _)| {
                message.contains("範囲外") || message.contains("解除してください")
            }),
        "{:?}",
        app.fs_feedback_toast
    );
    assert!(
        !app.feedback_toasts_for_test
            .iter()
            .any(|(message, _)| message.contains("範囲外")),
        "{:?}",
        app.feedback_toasts_for_test
    );
}

#[track_caller]
fn returned(app: &App, origin: &Path, fixed: &[GridItem], selected: Option<usize>) {
    assert_eq!(app.fullscreen_idx, None);
    assert_eq!(app.items, fixed);
    assert_eq!(app.current_folder.as_deref(), Some(origin));
    assert_eq!(app.effective_folder().as_deref(), Some(origin));
    assert!(app.is_snapshot_active());
    assert_eq!(app.selected, selected);
    assert!(app.select_after_load.is_none());
    if selected.is_some() {
        assert!(app.grid_scroll.reveal_requested());
    }
    no_scope_refusal(app);
}

fn close_live(app: &mut App) {
    assert_eq!(
        app.handle_fullscreen_close_request(),
        FullscreenCloseRequestOutcome::ReturnAccepted
    );
    assert!(app.take_pending_return_to_parent_nav().is_none());
}

#[test]
fn section1947_pdf_live_close_returns_fixed_list_and_book_cursor() {
    let mut app = app();
    let (root, _, fixed) = fixture(&mut app);
    close_live(&mut app);
    returned(&app, &root, &fixed, Some(1));
    let generation = app.items_generation;
    assert!(app.take_pending_return_to_parent_nav().is_none());
    assert_eq!(
        app.items_generation, generation,
        "second poll cannot replace the list again"
    );
}

#[test]
fn section1947_book_kinds_restore_origin_identity_for_close_and_backspace() {
    for kind in ["zip", "cbz", "epub", "rar", "image-folder"] {
        for backspace in [false, true] {
            let mut app = app();
            let root = app.tmp.path().join("books");
            let logical = root.join(if kind == "image-folder" {
                "pictures".into()
            } else {
                format!("book.{kind}")
            });
            let physical = if matches!(kind, "epub" | "rar") {
                app.tmp.path().join("cache").join(if kind == "epub" {
                    "converted.pdf"
                } else {
                    "converted.zip"
                })
            } else {
                logical.clone()
            };
            let item = if kind == "image-folder" {
                GridItem::Folder(logical.clone())
            } else if kind == "epub" {
                GridItem::PdfFile(logical.clone())
            } else if kind == "rar" {
                GridItem::ConvertibleArchive {
                    path: logical.clone(),
                    format: crate::archive_converter::ArchiveFormat::Rar,
                }
            } else {
                GridItem::ZipFile(logical.clone())
            };
            let fixed = vec![GridItem::Image(root.join("cover.png")), item];
            pin(&mut app, &root, fixed.clone());
            let page = if kind == "image-folder" {
                GridItem::Image(logical.join("page.png"))
            } else if kind == "epub" {
                GridItem::PdfPage {
                    pdf_path: physical.clone(),
                    page_num: 0,
                    content_type: None,
                }
            } else {
                GridItem::ZipImage {
                    zip_path: physical.clone(),
                    entry_name: "page.png".into(),
                }
            };
            reader(&mut app, &logical, &physical, page);
            if backspace {
                app.close_fullscreen_to_page_list();
                assert!(matches!(
                    app.grid_parent_action(),
                    grid_parent::GridParentAction::SnapshotList
                ));
                assert!(app.snapshot_return_to_list_view());
                returned(&app, &root, &fixed, None);
            } else {
                close_live(&mut app);
                returned(&app, &root, &fixed, Some(1));
            }
            assert_eq!(app.archive_source_override, None, "{kind}, BS={backspace}");
            app.deactivate_snapshot();
            assert_eq!(app.effective_folder().as_deref(), Some(root.as_path()));
            assert!(
                matches!(app.grid_parent_action(), grid_parent::GridParentAction::Navigation {
                nav: AddressBarNav::Direct(ref path, _), ..
            } if Some(path.as_path()) == root.parent()),
                "{kind}, BS={backspace}"
            );
        }
    }
}

#[test]
fn section1947_converted_origin_restores_its_original_override() {
    let mut app = app();
    let origin = app.tmp.path().join("cache").join("original.zip");
    let original = app.tmp.path().join("original.rar");
    app.archive_source_override = Some(original.clone());
    let fixed = vec![GridItem::ZipImage {
        zip_path: origin.clone(),
        entry_name: "one.png".into(),
    }];
    pin(&mut app, &origin, fixed.clone());
    let other = app.tmp.path().join("other.pdf");
    pdf_reader(&mut app, &other, 0);
    assert!(app.snapshot_return_to_list_view());
    assert_eq!(app.items, fixed);
    assert_eq!(app.current_folder.as_deref(), Some(origin.as_path()));
    assert_eq!(
        app.archive_source_override.as_deref(),
        Some(original.as_path())
    );
    assert_eq!(app.effective_folder().as_deref(), Some(original.as_path()));
}

#[test]
fn section1947_page_anchor_precedes_container_and_absent_anchor_clears_cursor() {
    for zip in [false, true] {
        for anchor in ["exact-page", "container", "absent"] {
            let mut app = app();
            let root = app.tmp.path().join("shelf");
            let book = root.join(if zip { "book.zip" } else { "book.pdf" });
            let other = root.join("other.pdf");
            let make_page = |page: u32| {
                if zip {
                    GridItem::ZipImage {
                        zip_path: book.clone(),
                        entry_name: format!("{page}.png"),
                    }
                } else {
                    GridItem::PdfPage {
                        pdf_path: book.clone(),
                        page_num: page,
                        content_type: None,
                    }
                }
            };
            let mut fixed = vec![make_page(2), GridItem::PdfFile(other.clone())];
            if matches!(anchor, "exact-page" | "container") {
                fixed.push(if zip {
                    GridItem::ZipFile(book.clone())
                } else {
                    GridItem::PdfFile(book.clone())
                });
            }
            pin(&mut app, &root, fixed.clone());
            // Opening a fixed leaf in place does not replace the list. A previously opened
            // second container supplies the replaced-list state required by §6.2b.
            pdf_reader(&mut app, &other, 0);
            reader(
                &mut app,
                &book,
                &book,
                make_page(if anchor == "exact-page" { 2 } else { 3 }),
            );
            assert!(matches!(
                app.resolve_close_return_navigation(),
                Some(CloseReturnTarget::PinnedList { .. })
            ));
            close_live(&mut app);
            returned(
                &app,
                &root,
                &fixed,
                match anchor {
                    "exact-page" => Some(0),
                    "container" => Some(2),
                    _ => None,
                },
            );
            if anchor == "absent" {
                assert_eq!(app.grid_scroll.offset(), 0.0);
            }
        }
    }
}

#[test]
fn section1947_in_scope_parent_keeps_direct_navigation_and_closed_book_selection() {
    let mut app = app();
    let root = app.tmp.path().join("shelf");
    let folder = root.join("series");
    let book = folder.join("Z.zip");
    pin(&mut app, &root, vec![GridItem::Folder(folder.clone())]);
    reader(
        &mut app,
        &book,
        &book,
        GridItem::ZipImage {
            zip_path: book.clone(),
            entry_name: "page.png".into(),
        },
    );
    assert!(
        matches!(app.resolve_close_return_navigation(), Some(CloseReturnTarget::Navigation { nav: AddressBarNav::Direct(ref path, _), .. }) if path == &folder)
    );
    assert_eq!(
        app.handle_fullscreen_close_request(),
        FullscreenCloseRequestOutcome::ReturnAccepted
    );
    assert!(
        matches!(app.take_pending_return_to_parent_nav(), Some(AddressBarNav::Direct(ref path, _)) if path == &folder)
    );
    assert_eq!(
        app.select_after_load
            .as_ref()
            .and_then(AfterLoadSelection::name),
        Some("Z.zip")
    );
    no_scope_refusal(&app);
}

#[test]
fn section1947_at_pdf_or_epub_origin_close_keeps_list_without_toast_or_lease() {
    for epub in [false, true] {
        let mut app = app();
        let book = app
            .tmp
            .path()
            .join(if epub { "missing.epub" } else { "book.pdf" });
        let page = GridItem::PdfPage {
            pdf_path: book.clone(),
            page_num: 2,
            content_type: None,
        };
        pin(&mut app, &book, vec![page]);
        app.fullscreen_idx = Some(0);
        app.settings.auto_fullscreen_zip_pdf = true;
        let before = app.items.clone();
        let generation = app.items_generation;
        close_live(&mut app);
        assert_eq!(app.fullscreen_idx, None);
        assert_eq!(app.items, before);
        assert_eq!(app.items_generation, generation);
        assert!(
            app.fs_feedback_toast.is_none(),
            "origin must not try to acquire a missing EPUB lease"
        );
    }
}

#[test]
fn section1947_terminal_effect_is_frozen_and_consumes_into_fixed_list() {
    let mut app = app();
    let (root, _, fixed) = fixture(&mut app);
    let main = app.viewer_context_main();
    app.transfer_terminal_close_return(main, ViewerCloseCause::User);
    assert!(matches!(
        &app.pending_return_to_parent.state,
        FullscreenCloseState::Terminal(_)
    ));
    app.close_fullscreen();
    assert!(app.take_pending_return_to_parent_nav().is_none());
    returned(&app, &root, &fixed, Some(1));
}

#[test]
fn section1947_native_immediate_close_returns_fixed_list() {
    let mut app = app();
    let (root, _, fixed) = fixture(&mut app);
    app.handle_fullscreen_close_request_immediate();
    returned(&app, &root, &fixed, Some(1));
}

#[test]
fn section1947_native_escape_handler_dispatches_immediate_pinned_return() {
    let _input = crate::key_input::lock_test_input();
    let mut app = app();
    let (root, _, fixed) = fixture(&mut app);
    app.handle_native_video_key_event(
        &egui::Context::default(),
        0,
        crate::video::native_window::NativeVideoKeyEvent {
            receipt: crate::mouse_seek_debug::test_receipt(947),
            virtual_key: 0x1b,
            scan_code: 0,
            extended: false,
            shift: false,
            ctrl: false,
            alt: false,
            repeat: false,
        },
    );
    returned(&app, &root, &fixed, Some(1));
}

#[test]
fn section1947_auto_open_off_and_fullscreen_backspace_keep_page_list() {
    let _input = crate::key_input::lock_test_input();
    for backspace in [false, true] {
        let mut app = app();
        let (_, book, _) = fixture(&mut app);
        let pages = app.items.clone();
        if backspace {
            key(&mut app, egui::Key::Backspace);
        } else {
            app.settings.auto_fullscreen_zip_pdf = false;
            assert_eq!(
                app.handle_fullscreen_close_request(),
                FullscreenCloseRequestOutcome::ClosedNow
            );
        }
        assert!(app.take_pending_return_to_parent_nav().is_none());
        assert_eq!(app.fullscreen_idx, None);
        assert_eq!(app.items, pages);
        assert_eq!(app.current_folder.as_deref(), Some(book.as_path()));
        assert!(app.is_snapshot_active());
        no_scope_refusal(&app);
    }
}

#[test]
fn section1947_terminal_unlock_or_replacement_generation_does_not_install_old_list() {
    for replacement in ["unlocked", "new-origin", "same-origin"] {
        let mut app = app();
        let (old_root, _, _) = fixture(&mut app);
        let main = app.viewer_context_main();
        app.transfer_terminal_close_return(main, ViewerCloseCause::User);
        // The terminal recipe survives viewer teardown. Changing the lock below is independent
        // of the saved recipe, as it can be between production freeze and dispatch.
        app.close_fullscreen();
        let state = std::mem::take(&mut app.pending_return_to_parent.state);
        app.deactivate_snapshot();
        app.finish_page_identity_preparation_for_test();
        assert!(!app.is_snapshot_active());
        if replacement != "unlocked" {
            let root = if replacement == "same-origin" {
                old_root
            } else {
                app.tmp.path().join("replacement")
            };
            pin(&mut app, &root, vec![GridItem::Image(root.join("new.png"))]);
            // Keep the new lock outside its origin: a stale effect must not install it either.
            app.current_folder = Some(root.join("child"));
            rows(
                &mut app,
                vec![GridItem::Image(root.join("child").join("current.png"))],
            );
        }
        let before = main_snapshot(&app);
        app.fs_feedback_toast = None;
        app.pending_return_to_parent.state = state;
        assert!(app.take_pending_return_to_parent_nav().is_none());
        let after = main_snapshot(&app);
        assert_eq!(after.items, before.items);
        assert_eq!(after.folder, before.folder);
        assert_eq!(after.selected, before.selected);
        assert_eq!(after.generation, before.generation);
        assert!(app.fs_feedback_toast.is_none());
    }
}

fn key(app: &mut App, key: egui::Key) {
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    ctx.begin_pass(egui::RawInput {
        events: vec![egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
        ..Default::default()
    });
    let idx = app.fullscreen_idx.unwrap();
    let action = app.handle_fs_key_input(&ctx, idx, false);
    assert!(
        action.close || action.close_to_page_list,
        "actual key handler must produce a close for {key:?}"
    );
    app.finish_fullscreen_key_action(&ctx, idx, action);
    assert!(
        app.take_pending_return_to_parent_nav_with_focus(&ctx)
            .is_none()
    );
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn section1947_escape_enter_right_click_and_gamepad_handlers_return_fixed_list() {
    let _input = crate::key_input::lock_test_input();
    for entry in ["escape", "enter", "right-click", "gamepad"] {
        let mut app = app();
        let (root, _, fixed) = fixture(&mut app);
        let ctx = egui::Context::default();
        match entry {
            "escape" => key(&mut app, egui::Key::Escape),
            "enter" => key(&mut app, egui::Key::Enter),
            "right-click" => {
                right_click(&mut app, &ctx);
            }
            "gamepad" => {
                let _foreground = crate::test_native_focus::scoped(1, 1, true);
                app.main_hwnd = Some(1);
                app.settings.gamepad_enabled = true;
                app.native_video_in_window_active = true;
                app.viewer_presentation = ViewerPresentation::MainWindow;
                app.gamepad
                    .push_for_test(crate::gamepad::PadEvent::ButtonPressed(
                        crate::gamepad::PadButton::East,
                    ));
                ctx.run_pass(Default::default(), |ctx| {
                    let batch = app.sample_gamepad_input_with_logic_for_test(ctx);
                    let outcome = app.dispatch_gamepad_batch(ctx, batch);
                    assert!(
                        outcome.dispatch_allowed_for_test(),
                        "sampled East must reach the viewer handler"
                    );
                })
                .drop_without_applying_deltas();
                assert!(app.take_pending_return_to_parent_nav().is_none());
            }
            _ => unreachable!(),
        }
        returned(&app, &root, &fixed, Some(1));
    }
}

fn static_page(app: &mut App, ctx: &egui::Context) {
    let pixels = egui::ColorImage::new([2, 1], vec![egui::Color32::WHITE; 2]);
    let tex = ctx.load_texture(
        "section1947-input-page",
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.fs_cache.insert(
        0,
        FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex,
            pixels: Arc::new(pixels),
            source_dims: Some([2, 1]),
            load_seq: 0,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
}

fn right_click(app: &mut App, ctx: &egui::Context) {
    app.settings.ring_shortcuts.short_right_click_image =
        crate::ring_shortcut::ViewerShortRightClickAction::CloseFullscreen;
    // The real fullscreen renderer reads the snapshot recorded at each begin-pass.
    crate::ui_fullscreen::install_fs_navigator_input_tracking(ctx);
    app.native_video_in_window_active = true;
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.settings.fullscreen_top_bar_locked = false;
    static_page(app, ctx);
    let pos = egui::pos2(320.0, 200.0);
    for frame in 0..3 {
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if frame > 0 {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: frame == 1,
                modifiers: egui::Modifiers::NONE,
            });
        }
        app.frame_counter += 1;
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(640.0, 480.0),
                )),
                time: Some(frame as f64 * 0.05),
                events,
                ..Default::default()
            },
            |ui| app.render_fullscreen_viewport(ui),
        )
        .drop_without_applying_deltas();
    }
    assert!(app.take_pending_return_to_parent_nav().is_none());
}

#[test]
fn section1947_viewport_os_close_handler_returns_fixed_list_and_retires_viewport() {
    let mut app = app();
    let (root, _, fixed) = fixture(&mut app);
    let ctx = egui::Context::default();
    let viewport = register_standalone(&mut app, &ctx);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
    assert_eq!(
        close_logic(&mut backend, &mut app, viewport),
        eframe::ViewportCloseResponse::RetirementTransferred
    );
    assert!(app.take_pending_return_to_parent_nav().is_none());
    returned(&app, &root, &fixed, Some(1));
    assert!(ctx.viewport_registration(viewport).is_none());
}

#[test]
fn section1947_independent_close_handler_preserves_main_fixed_list() {
    let mut app = app();
    let (root, book, fixed) = fixture(&mut app);
    app.close_fullscreen();
    app.snapshot_return_to_list_view();
    let target = BookmarkViewReturnTarget::Book(book);
    let (owner, _) = active(&mut app, 947_001, target, None);
    let ctx = egui::Context::default();
    let viewport = register(&mut app, &ctx, 947_001);
    let before = main_snapshot(&app);
    let mut backend = eframe::HeadlessEpiIntegration::new(ctx);
    assert_eq!(
        close_logic(&mut backend, &mut app, viewport),
        eframe::ViewportCloseResponse::RetirementTransferred
    );
    assert_eq!(main_snapshot(&app), before);
    assert!(app.take_pending_return_to_parent_nav().is_none());
    assert_eq!(app.items, fixed);
    assert_eq!(app.current_folder.as_deref(), Some(root.as_path()));
    assert!(app.with_viewer_context_ref(owner, |_| ()).is_none());
}

#[test]
fn section1947_linked_still_close_handler_returns_fixed_list_and_cannot_keep_viewport_alive() {
    // The immediate renderer is thread-local, as in the existing close-shell handler tests.
    std::thread::spawn(|| {
        let mut app = app();
        let (root, _, fixed) = fixture(&mut app);
        let ctx = egui::Context::default();
        let window = 947_002;
        app.settings.detached_viewer_enabled = true;
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.set_detached_window_binding_for_test(Some(window));
        app.begin_mounted_detached_session_for_test(window, DetachedSource::Image);
        app.update_detached_window_runtime_flags(window, true, "section1947-linked");
        let viewport = register_standalone(&mut app, &ctx);
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
            window_id: app
                .detached_viewer_window_id()
                .or_else(|| app.active_detached_window_id())
                .expect("fixture owns detached output"),
        });
        assert_eq!(
            app.locate_window_context(window).map(|(owner, _)| owner),
            Some(app.viewer_context_main())
        );
        let mut backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
        assert_eq!(
            close_logic(&mut backend, &mut app, viewport),
            eframe::ViewportCloseResponse::RetirementTransferred
        );
        assert!(app.take_pending_return_to_parent_nav().is_none());
        returned(&app, &root, &fixed, Some(1));
        assert!(ctx.viewport_registration(viewport).is_none());
        assert!(!app.fs_viewport_output.is_some());
        assert!(app.active_detached_session.is_none());
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = calls.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            seen.set(seen.get() + 1);
            ctx.run_ui(Default::default(), |ui| (viewport.viewport_ui_cb)(ui))
                .drop_without_applying_deltas();
        });
        ctx.run_ui(Default::default(), |ui| {
            app.keep_fullscreen_viewport_alive(ui.ctx())
        })
        .drop_without_applying_deltas();
        assert_eq!(
            calls.get(),
            0,
            "closed linked still must not publish a keep-alive viewport"
        );
        assert!(ctx.viewport_registration(viewport).is_none());
    })
    .join()
    .unwrap();
}

#[test]
fn section1947_main_pinned_close_keeps_independent_sibling_items_cursor_and_generation() {
    let mut app = app();
    let (root, _, fixed) = fixture(&mut app);
    let ctx = egui::Context::default();
    let sibling = app.push_window_context_for_test(&ctx, 947_003, |viewer| {
        viewer.items = vec![
            GridItem::Image(PathBuf::from("C:/sibling/one.png")),
            GridItem::Image(PathBuf::from("C:/sibling/two.png")),
        ];
        viewer.visible_indices = vec![0, 1];
        viewer.selected = Some(1);
        viewer.items_generation = 947;
        viewer.navigation_scope = ViewerNavigationScope::DetachedPhysical;
    });
    let before = app
        .with_viewer_context_ref(sibling, |viewer| {
            (
                viewer.items().to_vec(),
                viewer.visible_indices_for_test().to_vec(),
                viewer.selected(),
                viewer.items_generation(),
            )
        })
        .unwrap();
    close_live(&mut app);
    returned(&app, &root, &fixed, Some(1));
    assert_eq!(
        app.with_viewer_context_ref(sibling, |viewer| (
            viewer.items().to_vec(),
            viewer.visible_indices_for_test().to_vec(),
            viewer.selected(),
            viewer.items_generation()
        ))
        .unwrap(),
        before
    );
}

#[test]
fn section1947_tray_parent_resolver_obeys_fixed_scope() {
    for in_scope in [false, true] {
        let mut app = app();
        let root = app.tmp.path().join("books");
        let parent = if in_scope {
            root.join("series")
        } else {
            root.clone()
        };
        let book = parent.join("book.pdf");
        let fixed = if in_scope {
            vec![GridItem::Folder(parent.clone())]
        } else {
            vec![GridItem::PdfFile(book.clone())]
        };
        pin(&mut app, &root, fixed);
        pdf_reader(&mut app, &book, 0);
        let pages = app.items.clone();

        let nav = app.resolve_return_to_parent_nav();
        if in_scope {
            assert!(matches!(nav, Some(AddressBarNav::Direct(ref path, _)) if path == &parent));
            assert_eq!(
                app.select_after_load
                    .as_ref()
                    .and_then(AfterLoadSelection::name),
                Some("book.pdf")
            );
        } else {
            assert!(nav.is_none(), "tray does not dispatch a PinnedList return");
            assert!(app.select_after_load.is_none());
        }
        assert_eq!(app.fullscreen_idx, Some(0));
        assert_eq!(app.current_folder.as_deref(), Some(book.as_path()));
        assert_eq!(app.items, pages);
        assert!(app.is_snapshot_active());
        no_scope_refusal(&app);
    }
}

#[test]
fn section1947_tray_close_keeps_fixed_pages_with_saved_parent_in_or_out_of_scope() {
    for in_scope in [false, true] {
        let mut app = app();
        let root = app.tmp.path().join("books");
        let parent = if in_scope {
            root.join("series")
        } else {
            root.clone()
        };
        std::fs::create_dir_all(&parent).unwrap();
        let book = parent.join("book.pdf");
        let fixed = if in_scope {
            vec![GridItem::Folder(parent.clone())]
        } else {
            vec![GridItem::PdfFile(book.clone())]
        };
        pin(&mut app, &root, fixed);
        pdf_reader(&mut app, &book, 0);
        let pages = app.items.clone();
        let generation = app.items_generation;
        app.settings.startup_list_restore = Some(crate::settings::StartupListRestore::V1 {
            target: crate::settings::StartupListTarget::PhysicalList {
                logical_path: parent.clone(),
                zip_prefix: None,
            },
            cursor: None,
        });
        app.close_main_still_fullscreen_for_tray();
        assert_eq!(app.fullscreen_idx, None);
        // Fixed lists are not startup-restorable, so tray close keeps the page list
        // even when its physical parent is an allowed member and the saved target.
        assert_eq!(app.current_folder.as_deref(), Some(book.as_path()));
        assert_eq!(app.items, pages);
        assert_eq!(app.items_generation, generation);
        assert!(app.select_after_load.is_none());
        assert!(app.is_snapshot_active());
        no_scope_refusal(&app);
    }
}

#[test]
fn section1947_tray_close_without_lock_restores_saved_parent_list() {
    let mut app = app();
    app.active_quick_folder_slot = None;
    let parent = app.tmp.path().join("books");
    std::fs::create_dir_all(&parent).unwrap();
    let image = parent.join("cover.png");
    image::RgbImage::new(2, 3).save(&image).unwrap();
    app.load_folder_and_finish_for_test(parent.clone());
    let book = parent.join("book.pdf");
    pdf_reader(&mut app, &book, 0);
    app.settings.startup_list_restore = Some(crate::settings::StartupListRestore::V1 {
        target: crate::settings::StartupListTarget::PhysicalList {
            logical_path: parent.clone(),
            zip_prefix: None,
        },
        cursor: None,
    });

    app.close_main_still_fullscreen_for_tray();

    assert_eq!(app.fullscreen_idx, None);
    assert_eq!(app.current_folder.as_deref(), Some(parent.as_path()));
    assert_eq!(app.effective_folder().as_deref(), Some(parent.as_path()));
    assert_eq!(app.items, vec![GridItem::Image(image)]);
    assert!(!app.is_snapshot_active());
    no_scope_refusal(&app);
}

#[test]
fn section1947_resolver_without_lock_preserves_parent_and_with_lock_obeys_admission() {
    let mut app = app();
    let (root, book, _) = fixture(&mut app);
    assert!(!app.snapshot_scope_allows_open(&root, &OpenRequestOwner::Navigation));
    assert!(
        matches!(app.resolve_close_return_navigation(), Some(CloseReturnTarget::PinnedList { anchor }) if anchor.snapshot_generation == app.snapshot.as_ref().unwrap().generation_id)
    );
    app.deactivate_snapshot();
    assert!(
        matches!(app.resolve_close_return_navigation(), Some(CloseReturnTarget::Navigation { nav: AddressBarNav::Direct(ref path, _), select_after_load: Some(ref name) }) if path == &root && name == "book.pdf")
    );
    assert_eq!(app.current_folder.as_deref(), Some(book.as_path()));
}

#[test]
fn section1947_rating_physical_parent_checks_fixed_scope_before_dispatch() {
    for in_scope in [false, true] {
        for pin_pages in [false, true] {
            let mut app = app();
            let root = app.tmp.path().join("shelf");
            let parent = root.join("rated-series");
            let book = parent.join("book.pdf");
            std::fs::create_dir_all(&parent).unwrap();
            let origin = if pin_pages {
                book.clone()
            } else {
                root.clone()
            };
            let fixed = if pin_pages {
                vec![GridItem::PdfPage {
                    pdf_path: book.clone(),
                    page_num: 0,
                    content_type: None,
                }]
            } else if in_scope {
                vec![GridItem::Folder(parent.clone())]
            } else {
                vec![GridItem::PdfFile(book.clone())]
            };
            pin(&mut app, &origin, fixed.clone());
            pdf_reader(&mut app, &book, 0);
            // The rating child stack is owned independently of the fixed rows. Preserve its
            // two-level parent path while the reader is represented by the current pages.
            app.rating_view_nav_stack = vec![parent.clone(), book.clone()];
            app.rating_view_stars = 4;
            assert!(matches!(
                app.rating_parent_nav_plan(),
                RatingParentNavPlan::Back(RatingViewBackPlan::PhysicalRestore(_))
            ));
            let allowed = in_scope && !pin_pages;
            assert_eq!(
                matches!(
                    app.resolve_close_return_navigation(),
                    Some(CloseReturnTarget::Navigation {
                        nav: AddressBarNav::RatingViewBack,
                        ..
                    })
                ),
                allowed
            );
            if allowed {
                assert_eq!(
                    app.handle_fullscreen_close_request(),
                    FullscreenCloseRequestOutcome::ReturnAccepted
                );
                let nav = app.take_pending_return_to_parent_nav().unwrap();
                assert!(matches!(nav, AddressBarNav::RatingViewBack));
                assert!(app.apply_fullscreen_close_nav_immediate(nav));
                app.finish_history_restore_preparation_for_test();
                assert_eq!(app.current_folder.as_deref(), Some(parent.as_path()));
                assert_eq!(app.rating_view_nav_stack, vec![parent]);
            } else {
                assert!(matches!(
                    app.resolve_close_return_navigation(),
                    Some(CloseReturnTarget::PinnedList { .. })
                ));
                close_live(&mut app);
                assert_eq!(app.fullscreen_idx, None);
                assert_eq!(app.items, fixed);
                assert_eq!(app.current_folder.as_deref(), Some(origin.as_path()));
                assert!(app.select_after_load.is_none());
            }
            no_scope_refusal(&app);
        }
    }
}

#[test]
fn section1947_empty_rating_stack_restore_origin_checks_physical_scope() {
    for in_scope in [false, true] {
        for kind in ["folder", "physical", "rating-physical"] {
            let mut app = app();
            let (root, book, fixed) = fixture(&mut app);
            let destination = if in_scope { book.clone() } else { root.clone() };
            app.items_are_rating_view = true;
            app.rating_view_nav_stack.clear();
            let restore = match kind {
                "folder" => top_level_grid_view::TopLevelGridRestore::Folder(destination.clone()),
                "physical" => top_level_grid_view::TopLevelGridRestore::Physical(
                    top_level_grid_view::PhysicalGridRestore {
                        visible_path: destination.clone(),
                        parent: top_level_grid_view::PhysicalParentReturn::Bookmark(
                            BookmarkViewState::Detached {
                                target: BookmarkViewReturnTarget::Book(destination.clone()),
                            },
                        ),
                    },
                ),
                "rating-physical" => top_level_grid_view::TopLevelGridRestore::RatingPhysical(
                    top_level_grid_view::RatingPhysicalRestore {
                        visible_path: destination.clone(),
                        stars: 4,
                        nav_chain: vec![destination.clone()],
                        return_to: None,
                    },
                ),
                _ => unreachable!(),
            };
            app.rating_view_return_to = Some(crate::app::tests::grid_origin_for_test(restore));
            assert!(matches!(
                app.rating_parent_nav_plan(),
                RatingParentNavPlan::RestoreOrigin(_)
            ));
            if in_scope {
                assert!(matches!(
                    app.resolve_close_return_navigation(),
                    Some(CloseReturnTarget::Navigation {
                        nav: AddressBarNav::RatingViewBack,
                        ..
                    })
                ));
            } else {
                assert!(matches!(
                    app.resolve_close_return_navigation(),
                    Some(CloseReturnTarget::PinnedList { .. })
                ));
                close_live(&mut app);
                returned(&app, &root, &fixed, Some(1));
            }
            no_scope_refusal(&app);
        }
    }
}

#[test]
fn section1947_empty_rating_stack_cancel_and_clear_keep_existing_cleanup_contract() {
    for cancel in [false, true] {
        let mut app = app();
        let root = app.tmp.path().to_path_buf();
        app.load_folder_and_finish_for_test(root.clone());
        if cancel {
            app.enter_rating_view(3);
            assert!(
                app.rating_view_pending
                    .as_ref()
                    .is_some_and(|pending| pending.navigation.is_some())
            );
            let cancelled = app.rating_view_pending.as_ref().unwrap().cancel.clone();
            let before = main_snapshot(&app);
            let sequence = app.rating_view_request_sequence;
            assert!(matches!(
                app.rating_parent_nav_plan(),
                RatingParentNavPlan::CancelPending
            ));
            app.rating_view_parent_nav();
            assert!(app.rating_view_pending.is_none());
            assert!(cancelled.load(Ordering::Relaxed));
            assert_eq!(app.rating_view_request_sequence, sequence.wrapping_add(1));
            let after = main_snapshot(&app);
            assert_eq!(after.items, before.items);
            assert_eq!(after.folder, before.folder);
            assert_eq!(after.selected, before.selected);
        } else {
            app.items_are_rating_view = true;
            app.rating_view_return_to = None;
            app.rating_view_rows_stars = Some(4);
            app.rating_view_skipped = 7;
            let before = app.items.clone();
            let sequence = app.rating_view_request_sequence;
            assert!(matches!(
                app.rating_parent_nav_plan(),
                RatingParentNavPlan::ClearInPlace
            ));
            app.rating_view_parent_nav();
            assert!(!app.items_are_rating_view);
            assert_eq!(app.rating_view_rows_stars, None);
            assert_eq!(app.rating_view_skipped, 0);
            assert_eq!(app.rating_view_request_sequence, sequence.wrapping_add(1));
            assert_eq!(app.items, before);
            assert_eq!(app.current_folder.as_deref(), Some(root.as_path()));
        }
    }
}

#[test]
fn section1947_collection_source_return_checks_same_fixed_scope_as_admission() {
    for in_scope in [false, true] {
        let mut app = app();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        let source = write_image_book(&root, "series");
        let book = source.join("book.pdf");
        enter_source(&mut app, &ctx, "collection", &source);
        let owner = app
            .collection_grid_physical_load_owner(app.selected.unwrap(), &source)
            .unwrap();
        let scan = folder_scan::scan_directory_with_settings(&source, &app.settings).unwrap();
        assert!(app.load_folder_with_scan_owned(
            source.clone(),
            Some(scan),
            OpenRequestOwner::CollectionGridPhysical(owner),
            StartupListIntent::ExplicitList
        ));
        app.finish_page_identity_preparation_for_test();
        let fixed = if in_scope {
            vec![GridItem::Folder(source.clone())]
        } else {
            vec![GridItem::PdfFile(book.clone())]
        };
        // Snapshot activation normally retires the top-level Collection session. Retain its
        // actual accepted source owner explicitly to exercise the resolver's CollectionSource
        // contract too; constructing this coexistence does not claim an ordinary UI route.
        let collection_view = app.top_level_grid_view.clone();
        rows(&mut app, fixed.clone());
        app.activate_snapshot(SnapshotSourceLabel::Mixed);
        app.finish_page_identity_preparation_for_test();
        assert!(!app.sidecar_restore_active());
        app.top_level_grid_view = collection_view;
        pdf_reader(&mut app, &book, 0);
        let candidate = app.collection_grid_parent_navigation();
        assert!(matches!(
            candidate,
            Some((AddressBarNav::CollectionSource { .. }, _))
        ));
        if in_scope {
            assert!(
                matches!(app.resolve_close_return_navigation(), Some(CloseReturnTarget::Navigation { nav: AddressBarNav::CollectionSource { ref path, ref owner, .. }, .. }) if path == &source && app.snapshot_scope_allows_open(path, &OpenRequestOwner::CollectionGridPhysical(owner.clone())))
            );
        } else {
            assert!(matches!(
                app.resolve_close_return_navigation(),
                Some(CloseReturnTarget::PinnedList { .. })
            ));
            close_live(&mut app);
            assert_eq!(app.items, fixed);
        }
        no_scope_refusal(&app);
    }
}

#[test]
fn extension_named_mixed_directory_tray_close_keeps_plain_folder_destination_418() {
    for name in ["plain", "a.zip", "a.pdf", "a.epub", "a.cbz", "a.rar"] {
        let mut app = app();
        app.active_quick_folder_slot = None;
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings.auto_fullscreen_image_folders = false;
        let parent = app.tmp.path().join("parent");
        let folder = parent.join(name);
        std::fs::create_dir_all(folder.join("child")).unwrap();
        let page = folder.join("page.png");
        image::RgbImage::new(2, 3).save(&page).unwrap();
        app.load_folder(folder.clone());
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        let index = app
            .items
            .iter()
            .position(|item| matches!(item, GridItem::Image(path) if path == &page))
            .expect("accepted directory must contain its image row");
        app.open_fullscreen(index, HistoryTrigger::UserChosen);
        assert!(app.fullscreen_idx.is_some());
        let items = app.items.clone();
        app.settings.startup_list_restore = Some(crate::settings::StartupListRestore::V1 {
            target: crate::settings::StartupListTarget::PhysicalList {
                logical_path: parent,
                zip_prefix: None,
            },
            cursor: None,
        });
        app.close_main_still_fullscreen_for_tray();
        assert!(app.fullscreen_idx.is_none());
        assert_eq!(app.current_folder.as_ref(), Some(&folder), "{name}");
        assert_eq!(app.items, items);
    }
}
