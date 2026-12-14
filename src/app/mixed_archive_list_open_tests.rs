//! §1.938: explicit main-list opens, using synthetic archives and headless handlers.
use super::*;

fn library(app: &mut AppTestEnv, ctx: &egui::Context, name: &str, bytes: Vec<u8>) -> PathBuf {
    let parent = app.tmp.path().join("library");
    std::fs::create_dir_all(&parent).unwrap();
    let path = parent.join(name);
    std::fs::write(&path, bytes).unwrap();
    app.indexer_init = IndexerInit::Unavailable;
    app.load_folder_with_scan(parent.clone(), Some(scan_directory(&parent)));
    app.finish_page_identity_preparation_for_test();
    settle(app, ctx);
    app.settings.detached_viewer_open_images_in_window = true;
    app.selected = app
        .items
        .iter()
        .position(|item| item.drag_source_path() == Some(path.as_path()));
    assert!(app.selected.is_some());
    path
}

fn open_selected_list(app: &mut App, ctx: &egui::Context, ring: bool) {
    let nav = if ring {
        app.apply_ring_action(
            ctx,
            crate::ring_shortcut::RingShortcutContext::Grid,
            crate::ring_shortcut::RingActionId::GridOpenSelectedAsList,
            "section1938",
        )
        .navigation
    } else {
        app.open_selected_grid_container_with_mode(
            ctx,
            GridContainerOpenMode::PageList,
            "section1938",
        )
    };
    if let Some(nav) = nav {
        assert!(app.apply_fullscreen_close_nav_immediate(nav));
    }
}

fn assert_no_detached(app: &App) {
    assert!(app.active_detached_session.is_none());
    assert!(app.active_viewer_context_id().is_none());
    assert!(app.detached_window_manager.is_empty());
    assert!(app.detached_image_windows.is_empty());
    assert!(!app.pending_auto_fs_open);
    assert!(app.fullscreen_idx.is_none());
}

fn queue_contents(queue: &NotifyQueue) -> Vec<(usize, PathBuf, u64, u64)> {
    queue
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|request| {
            (
                request.idx,
                request.path.clone(),
                request.input_seq,
                request.items_gen,
            )
        })
        .collect()
}

#[test]
fn section1938_multiwindow_zip_list_adopts_navigation_for_mixed_dirs_and_wrapper() {
    for ring in [false, true] {
        for kind in ["mixed", "dirs", "wrapper"] {
            let mut app = setup_app();
            let ctx = egui::Context::default();
            let names: &[&str] = match kind {
                "mixed" => &["cover.png", "A/001.png", "B/001.png"],
                "dirs" => &["A/001.png", "B/001.png"],
                _ => &["wrapper/001.png", "wrapper/002.png"],
            };
            let entries = names.iter().map(|name| (*name, png())).collect::<Vec<_>>();
            let book = library(&mut app, &ctx, "mixed.zip", zip_bytes(&entries));
            let notices = app.feedback_toasts_for_test.len();
            app.pending_auto_fs_open = true;
            open_selected_list(&mut app, &ctx, ring);
            app.settle_open_path_classification_for_test();
            assert!(matches!(
                app.top_level_grid_view.history_navigation_transition(),
                Some(HistoryNavigationTransition::Physical(request))
                    if matches!(&request.intent, PhysicalHistoryIntent::Navigation { auto_fullscreen: false, .. })
            ));
            settle(&mut app, &ctx);
            assert_eq!(app.current_folder.as_ref(), Some(&book));
            assert_no_detached(&app);
            assert_eq!(app.feedback_toasts_for_test.len(), notices);
            let nav = app.zip_nav.as_ref().unwrap();
            assert_eq!(
                nav.current().join("/"),
                if kind == "wrapper" { "wrapper" } else { "" }
            );
            assert_eq!(
                app.items
                    .iter()
                    .filter(|item| matches!(item, GridItem::ZipDir { .. }))
                    .count(),
                if kind == "wrapper" { 0 } else { 2 }
            );
            assert_eq!(
                app.items
                    .iter()
                    .filter(|item| matches!(item, GridItem::ZipImage { .. }))
                    .count(),
                if kind == "mixed" {
                    1
                } else if kind == "wrapper" {
                    2
                } else {
                    0
                }
            );
        }
    }
}

#[test]
fn section1938_multiwindow_cached_rar_list_uses_main_conversion_owner() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    app.settings
        .set_archive_file_handling(crate::settings::ArchiveFileHandling::Convert);
    // Mark the existing generated RAR fixture solid, then repair its main-header CRC.
    // The conversion cache supplies the synthetic page tree; no external converter runs.
    let mut bytes = crate::rar_loader::direct_read_test_fixture_bytes();
    assert_eq!(&bytes[..8], b"Rar!\x1a\x07\x01\x00");
    bytes[16] |= 4;
    let end = 13 + bytes[12] as usize;
    let mut crc = u32::MAX;
    for byte in &bytes[12..end] {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    bytes[8..12].copy_from_slice(&(!crc).to_le_bytes());
    let source = library(&mut app, &ctx, "source.rar", bytes);
    let backing = app.tmp.path().join("cache.zip");
    write_pages(&backing, &["cover.png", "A/001.png", "B/001.png"]);
    let stamp = std::fs::metadata(&source).unwrap();
    app.archive_cache_db
        .as_ref()
        .unwrap()
        .record(
            &source,
            crate::ui_helpers::mtime_secs(&stamp),
            stamp.len() as i64,
            crate::archive_converter::ArchiveFormat::Rar,
            &backing,
            std::fs::metadata(&backing).unwrap().len() as i64,
            3,
            false,
        )
        .unwrap();
    assert!(matches!(
        app.items[app.selected.unwrap()],
        GridItem::ConvertibleArchive { .. }
    ));
    open_selected_list(&mut app, &ctx, false);
    settle(&mut app, &ctx);
    assert_eq!(app.current_folder.as_ref(), Some(&backing));
    assert_eq!(app.archive_source_override.as_ref(), Some(&source));
    assert_eq!(app.items.len(), 3);
    assert!(app.archive_convert.is_none());
    assert_no_detached(&app);
}

fn complete_pdf(app: &mut App, path: &Path) {
    let pending = app
        .pdf_enumerate_pending
        .as_deref_mut()
        .expect("PDF enumeration owner");
    assert_eq!(pending.0, path);
    pending.2.cancel();
    pending.2 = crate::pdf_loader::completed_enumerate_handle_for_test(
        path,
        Ok((0..3)
            .map(|page_num| crate::pdf_loader::PdfPageEntry {
                page_num,
                mtime: 1,
                file_size: 1,
            })
            .collect()),
    );
    app.poll_pdf_enumerate();
}

#[test]
fn section1938_multiwindow_pdf_list_then_nonfirst_page_keeps_main_list() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let pdf = library(
        &mut app,
        &ctx,
        "pages.pdf",
        b"%PDF-1.4\nsynthetic enumeration fixture".to_vec(),
    );
    app.pending_auto_fs_open = true;
    open_selected_list(&mut app, &ctx, false);
    app.settle_open_path_classification_for_test();
    assert!(!app.pending_auto_fs_open);
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
    complete_pdf(&mut app, &pdf);
    settle(&mut app, &ctx);
    app.finish_page_identity_preparation_for_test();
    assert_eq!(app.current_folder.as_ref(), Some(&pdf));
    assert!(matches!(
        app.items.as_slice(),
        [
            GridItem::PdfPage { page_num: 0, .. },
            GridItem::PdfPage { page_num: 1, .. },
            GridItem::PdfPage { page_num: 2, .. }
        ]
    ));
    assert_no_detached(&app);
    app.selected = Some(2);
    let before = (
        app.items.clone(),
        app.items_generation,
        app.selected,
        app.current_folder.clone(),
    );
    assert!(matches!(
        app.detached_grid_descriptor(2, false),
        DetachedBuild::Built(ViewerContextDescriptor::Pdf {
            page_num: Some(2),
            ..
        })
    ));
    assert!(app.handle_gamepad_grid_accept(&ctx).is_none());
    app.settle_open_path_classification_for_test();
    app.with_active_viewer_context(|viewer| complete_pdf(viewer, &pdf))
        .expect("selected PDF page opens a detached context");
    let deadline = Instant::now() + WAIT;
    loop {
        let ready = app
            .with_active_viewer_context(|viewer| {
                viewer.poll_sidecar_restore(&ctx);
                viewer.poll_book_composition_service_for_test(&ctx);
                viewer.poll_fs_nav_lock(&ctx);
                viewer.fullscreen_idx.is_some()
            })
            .unwrap();
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "selected PDF page did not open");
        std::thread::yield_now();
    }
    app.with_active_viewer_context(|viewer| {
        assert!(matches!(
            viewer.items[viewer.fullscreen_idx.unwrap()],
            GridItem::PdfPage { page_num: 2, .. }
        ));
    })
    .unwrap();
    assert_eq!(
        (
            app.items.clone(),
            app.items_generation,
            app.selected,
            app.current_folder.clone()
        ),
        before
    );
}

#[test]
fn section1938_full_feature_list_replaces_old_zip_pdf_one_shot() {
    for pdf in [false, true] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        let book = library(
            &mut app,
            &ctx,
            if pdf { "pages.pdf" } else { "mixed.zip" },
            if pdf {
                b"%PDF-1.4\nsynthetic enumeration fixture".to_vec()
            } else {
                zip_bytes(&[
                    ("cover.png", png()),
                    ("A/001.png", png()),
                    ("B/001.png", png()),
                ])
            },
        );
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.auto_fullscreen_zip_pdf = true;
        app.pending_auto_fs_open = true;
        open_selected_list(&mut app, &ctx, false);
        app.settle_open_path_classification_for_test();
        if pdf {
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            complete_pdf(&mut app, &book);
        }
        settle(&mut app, &ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&book));
        assert_eq!(app.items.len(), 3);
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
        assert_no_detached(&app);
    }
}

#[test]
fn section1938_main_list_open_preserves_ready_and_preparing_sibling() {
    for preparing in [false, true] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        let book = library(
            &mut app,
            &ctx,
            "mixed.zip",
            zip_bytes(&[
                ("cover.png", png()),
                ("A/001.png", png()),
                ("B/001.png", png()),
            ]),
        );
        let sibling_book = app.tmp.path().join("sibling.zip");
        write_pages(&sibling_book, &["001.png", "002.png"]);
        assert!(app.start_active_detached_book_context(
            ViewerContextDescriptor::Zip {
                path: sibling_book,
                target: DetachedZipTarget::RootBook,
                archive_source_override: None,
            },
            &ctx,
            None,
            None
        ));
        // Keep Preparing deterministic by retaining its worker result without polling it.
        if !preparing {
            settle_detached(&mut app, &ctx);
            app.with_active_viewer_context(|viewer| {
                viewer.mark_active_detached_viewport_rendered(&ctx)
            })
            .unwrap();
        }
        let sibling = app.active_viewer_context_id().unwrap();
        let window = app.active_detached_window_id().unwrap();
        let mut windows_before = app.detached_window_manager.ids();
        windows_before.sort_unstable();
        let runtime_before = (
            app.detached_window_state(window),
            app.detached_window_manager
                .runtime(window)
                .unwrap()
                .placement,
            app.detached_window_manager.runtime(window).unwrap().linked,
        );
        let queue_marker_root = app.tmp.path().join("queue-markers");
        let before = app
            .with_viewer_context(sibling, |viewer| {
                // Workers retain the old queue Arcs. These replacement queues are
                // never attached to workers, so both marker requests remain inert.
                let items_gen = viewer.items_generation;
                let marker_queue = |lane: &str| -> Arc<NotifyQueue> {
                    Arc::new((
                        std::sync::Mutex::new(
                            (0..2)
                                .map(|idx| LoadRequest {
                                    idx,
                                    path: queue_marker_root.join(format!("{lane}-{idx}.png")),
                                    input_seq: 1938 + idx as u64,
                                    items_gen,
                                    ..Default::default()
                                })
                                .collect(),
                        ),
                        std::sync::Condvar::new(),
                    ))
                };
                viewer.reload_queue = Some(marker_queue("reload"));
                viewer.heavy_io_queue = Some(marker_queue("heavy"));
                (
                    viewer.items.clone(),
                    viewer.items_generation,
                    viewer
                        .active_detached_session
                        .map(|session| (session.window_id, session.source, session.content_phase)),
                    viewer.fullscreen_idx,
                    Arc::clone(&viewer.cancel_token),
                    viewer.reload_queue.clone().unwrap(),
                    viewer.heavy_io_queue.clone().unwrap(),
                    viewer.fs_pending.len(),
                    viewer.fs_upload_backlog.len(),
                    viewer.cancel_token.load(Ordering::Relaxed),
                    queue_contents(viewer.reload_queue.as_ref().unwrap()),
                    queue_contents(viewer.heavy_io_queue.as_ref().unwrap()),
                )
            })
            .unwrap();
        assert_eq!(
            before.2.unwrap().2,
            if preparing {
                DetachedSessionContentPhase::Preparing
            } else {
                DetachedSessionContentPhase::Ready
            }
        );
        open_selected_list(&mut app, &ctx, false);
        settle(&mut app, &ctx);
        assert_eq!(app.current_folder.as_ref(), Some(&book));
        assert_eq!(app.items.len(), 3);
        assert_eq!(app.active_viewer_context_id(), Some(sibling));
        let mut windows_after = app.detached_window_manager.ids();
        windows_after.sort_unstable();
        assert_eq!(windows_after, windows_before);
        assert_eq!(
            (
                app.detached_window_state(window),
                app.detached_window_manager
                    .runtime(window)
                    .unwrap()
                    .placement,
                app.detached_window_manager.runtime(window).unwrap().linked
            ),
            runtime_before
        );
        app.with_viewer_context(sibling, |viewer| {
            assert_eq!(viewer.items, before.0);
            assert_eq!(viewer.items_generation, before.1);
            assert_eq!(
                viewer.active_detached_session.map(|session| (
                    session.window_id,
                    session.source,
                    session.content_phase
                )),
                before.2
            );
            assert_eq!(viewer.fullscreen_idx, before.3);
            assert!(Arc::ptr_eq(&viewer.cancel_token, &before.4));
            assert!(Arc::ptr_eq(
                viewer.reload_queue.as_ref().unwrap(),
                &before.5
            ));
            assert!(Arc::ptr_eq(
                viewer.heavy_io_queue.as_ref().unwrap(),
                &before.6
            ));
            assert_eq!(
                (viewer.fs_pending.len(), viewer.fs_upload_backlog.len()),
                (before.7, before.8)
            );
            assert_eq!(viewer.cancel_token.load(Ordering::Relaxed), before.9);
            assert_eq!(
                queue_contents(viewer.reload_queue.as_ref().unwrap()),
                before.10
            );
            assert_eq!(
                queue_contents(viewer.heavy_io_queue.as_ref().unwrap()),
                before.11
            );
        })
        .unwrap();
    }
}

#[test]
fn section1938_zipdir_explicit_list_refuses_projected_sibling_like_activation() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let book = app.tmp.path().join("projected.zip");
    write_pages(&book, &["cover.png", "A/001.png", "B/001.png"]);
    open_list(&mut app, &ctx, &book);
    let main_before = main_state(&app);
    assert!(app.start_active_detached_book_context(
        ViewerContextDescriptor::Zip {
            path: book.clone(),
            target: DetachedZipTarget::RootBook,
            archive_source_override: None,
        },
        &ctx,
        None,
        None
    ));
    settle_detached(&mut app, &ctx);
    app.with_active_viewer_context(|viewer| {
        // A mounted reader is never authorized to navigate the main ZipDir list.
        let index = viewer.items.len();
        viewer.items.push(GridItem::ZipDir {
            zip_path: book,
            dir_prefix: "A/".into(),
            is_archive: false,
            representative: Some("A/001.png".into()),
        });
        let before = (
            viewer.items.clone(),
            viewer.items_generation,
            viewer.zip_nav.as_ref().unwrap().current().to_vec(),
        );
        assert_eq!(
            viewer.activate_main_zipdir(index, &ctx),
            ZipDirActivationOutcome::NotApplicable
        );
        assert!(
            viewer
                .open_grid_container_with_mode(
                    &ctx,
                    index,
                    GridContainerOpenMode::PageList,
                    "section1938"
                )
                .is_none()
        );
        assert_eq!(
            (
                viewer.items.clone(),
                viewer.items_generation,
                viewer.zip_nav.as_ref().unwrap().current().to_vec()
            ),
            before
        );
    })
    .unwrap();
    assert_eq!(main_state(&app), main_before);
}
