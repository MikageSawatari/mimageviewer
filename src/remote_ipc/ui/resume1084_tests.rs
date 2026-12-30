//! Remote return owns one consumption, followed by ordinary PC cursor ownership.
use super::*;
use crate::book_resume_db::{PageIdentity, ReadingMeterValue};
use crate::book_resume_key::BookResumeKey;
use mimageviewer_ipc::RemoteAddress;
use std::path::{Path, PathBuf};

fn settle(app: &mut crate::app::App) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.settle_open_path_classification_for_test();
        app.poll_sidecar_restore(&ctx);
        app.poll_history_navigation_transition_for_test(&ctx);
        app.finish_direct_navigation_scan_for_test();
        app.poll_zip_enumerate();
        app.poll_pdf_enumerate();
        app.poll_stack_script(&ctx);
        app.poll_book_composition_service_for_test(&ctx);
        app.poll_fs_nav_lock(&ctx);
        if app
            .top_level_grid_view
            .history_navigation_transition()
            .is_none()
            && !app.sidecar_restore_active()
            && app.zip_enumerate_pending.is_none()
            && app.pdf_enumerate_pending.is_none()
            && app.stack_script_pending.is_none()
            && app.top_level_grid_view.open_path_classification().is_none()
            && !app.direct_navigation_scan_pending()
            && !app.book_composition.is_pending()
            && !app.book_composition_permission.pending()
            && !app.fs_nav_deferred_reopen_wait_active()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "return reload did not settle"
        );
        std::thread::yield_now();
    }
}

fn flush_writer(app: &crate::app::App) {
    app.book_resume_writer
        .as_ref()
        .unwrap()
        .read_all()
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap()
        .unwrap();
}

fn fixture() -> (crate::app::AppTestEnvForTest, SessionHandle) {
    let mut app = crate::app::setup_app_for_test();
    app.settings.book_open_resume = crate::settings::ResumeMode::Resume;
    app.settings.restore_folder_cursor_on_revisit = true;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.grid_view_mode = crate::settings::GridViewMode::Thumbnail;
    app.settings.detached_viewer_open_images_in_window = false;
    app.indexer_init = crate::app::IndexerInit::Unavailable;
    flush_writer(&app);
    let handle = SessionHandle::new();
    app.set_remote_session_handle(handle.clone());
    (app, handle)
}

fn folder(app: &crate::app::AppTestEnvForTest, name: &str) -> PathBuf {
    let path = app.tmp.path().join(name);
    std::fs::create_dir_all(&path).unwrap();
    for name in ["01.png", "02.png", "03.png"] {
        image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 100, 120, 255]))
            .save(path.join(name))
            .unwrap();
    }
    path
}

fn open_folder(app: &mut crate::app::App, path: &Path) {
    app.load_folder_and_finish_for_test(path.to_path_buf());
    assert_eq!(app.current_folder.as_deref(), Some(path));
    assert_eq!(
        app.current_book_resume_key(),
        Some(BookResumeKey::legacy(path))
    );
    assert!(app.fullscreen_idx.is_none());
}

fn select(app: &mut crate::app::App, name: &str) {
    let index = app
        .items
        .iter()
        .position(|item| item.name() == name)
        .unwrap();
    assert!(app.visible_indices.contains(&index));
    app.move_grid_cursor(
        Some(index),
        crate::app::GridCursorIntent::Explicit(crate::app::GridCursorMove::Move),
    );
    assert_eq!(app.items[app.selected.unwrap()].name(), name);
}

fn assert_pdf_list(app: &crate::app::App, path: &Path) {
    assert_eq!(app.current_folder.as_deref(), Some(path));
    assert_eq!(
        app.current_book_resume_key(),
        Some(BookResumeKey::legacy(path))
    );
    assert!(app.zip_nav.is_none());
    assert!(app.fullscreen_idx.is_none());
    assert_eq!(app.items.len(), 4);
    for (index, item) in app.items.iter().enumerate() {
        assert!(matches!(
            item,
            crate::grid_item::GridItem::PdfPage { pdf_path, page_num, .. }
                if pdf_path == path && *page_num as usize == index
        ));
    }
}

fn acquire(app: &mut crate::app::App, handle: &SessionHandle) {
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "resume1084".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while handle.snapshot().phase != super::super::session::RemoteControlPhase::RemoteActive {
        app.service_remote_session(&egui::Context::default());
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
}

fn release(app: &mut crate::app::App, handle: &SessionHandle) {
    handle.local_disconnect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while handle.snapshot().phase != super::super::session::RemoteControlPhase::Local {
        app.service_remote_session(&egui::Context::default());
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    app.service_remote_session(&egui::Context::default());
}

fn record(app: &mut crate::app::App, book: &Path, page: &Path) {
    let address = RemoteAddress::file(page.to_string_lossy().into_owned());
    let context = RemoteAddress::file(book.to_string_lossy().into_owned());
    record_address(app, address, context);
}

fn record_address(app: &mut crate::app::App, address: RemoteAddress, context: RemoteAddress) {
    let engine = super::super::container::ContainerEngine::new((*app.settings).clone());
    let payload = engine
        .qualified_write_payload(RemoteWriteRequest::RecordReadingProgress {
            address: address.clone(),
            context_address: context.clone(),
            page_index: 999,
            page_number: 999,
            page_count: 999,
            record_resume: false,
            record_history: false,
        })
        .unwrap();
    let super::super::session::RemoteWritePayload::ReadingProgress { validated, .. } = payload
    else {
        panic!("expected validated progress");
    };
    let response = app
        .persist_validated_remote_reading_progress(&address, &context, 999, 999, false, &validated);
    assert!(matches!(response, RemoteWriteResponse::Success(_)));
}

#[test]
fn remote1084_current_zip_inner_book_return_preserves_level_and_uses_remote_cursor() {
    use std::io::Write;
    let (mut app, handle) = fixture();
    let book = app.tmp.path().join("inner.zip");
    let jpeg = super::super::container::tests::resume1084_jpeg_bytes();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&book).unwrap());
    for name in ["root.jpg", "A/01.jpg", "A/02.jpg", "B/01.jpg"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&jpeg).unwrap();
    }
    zip.finish().unwrap();
    assert!(matches!(
        app.load_folder_or_convert_archive_with_auto_fullscreen(book.clone(), false),
        crate::app::FolderOpenOutcome::Loaded | crate::app::FolderOpenOutcome::Classifying
    ));
    settle(&mut app);
    assert!(app.zip_nav.as_ref().unwrap().at_root());
    let child = app
        .items
        .iter()
        .position(|item| {
            matches!(item, crate::grid_item::GridItem::ZipDir { dir_prefix, .. } if dir_prefix == "A/")
        })
        .unwrap();
    select(&mut app, "A");
    assert_eq!(
        app.activate_main_zipdir(child, &egui::Context::default()),
        crate::app::ZipDirActivationOutcome::List
    );
    settle(&mut app);
    let key = BookResumeKey::archive(&book, &["A".into()]).unwrap();
    assert_eq!(app.current_folder.as_ref(), Some(&book));
    assert_eq!(app.current_book_resume_key(), Some(key.clone()));
    assert_eq!(
        app.items
            .iter()
            .map(|item| item.name().into_owned())
            .collect::<Vec<_>>(),
        ["01.jpg", "02.jpg"]
    );
    assert!(app.items.iter().all(|item| matches!(
        item,
        crate::grid_item::GridItem::ZipImage { zip_path, entry_name }
            if zip_path == &book && entry_name.starts_with("A/")
    )));
    select(&mut app, "01.jpg");
    acquire(&mut app, &handle);
    record_address(
        &mut app,
        RemoteAddress {
            path: book.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipEntry {
                entry_name: "A/02.jpg".into(),
            },
        },
        RemoteAddress {
            path: book.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::ZipDirectory {
                prefix: "A/".into(),
            },
        },
    );
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert_eq!(app.current_book_resume_key(), Some(key.clone()));
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.jpg");
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    select(&mut app, "01.jpg");
    app.reload_current_folder_preserving_override();
    settle(&mut app);
    assert_eq!(app.current_book_resume_key(), Some(key));
    assert_eq!(app.items[app.selected.unwrap()].name(), "01.jpg");
}

#[test]
fn remote1084_current_pdf_return_uses_remote_cursor() {
    let (mut app, handle) = fixture();
    let book = app.tmp.path().join("book.pdf");
    std::fs::write(
        &book,
        super::super::container::tests::resume1084_pdf_bytes(),
    )
    .unwrap();
    let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&book);
    assert!(matches!(
        app.load_folder_or_convert_archive_with_auto_fullscreen(book.clone(), false),
        crate::app::FolderOpenOutcome::Loaded | crate::app::FolderOpenOutcome::Classifying
    ));
    settle(&mut app);
    assert_pdf_list(&app, &book);
    app.move_grid_cursor(
        Some(0),
        crate::app::GridCursorIntent::Explicit(crate::app::GridCursorMove::Move),
    );
    acquire(&mut app, &handle);
    record_address(
        &mut app,
        RemoteAddress {
            path: book.to_string_lossy().into_owned(),
            subresource: RemoteSubresource::PdfPage { page_number: 2 },
        },
        RemoteAddress::file(book.to_string_lossy().into_owned()),
    );
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert_pdf_list(&app, &book);
    assert!(matches!(
        app.items[app.selected.unwrap()],
        crate::grid_item::GridItem::PdfPage { page_num: 2, .. }
    ));
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
}

#[test]
fn remote1084_aggregated_stack_keeps_current_selection_for_representative_and_folded_page() {
    for recorded in ["b_0.png", "b_1.png"] {
        let (mut app, handle) = fixture();
        let book = app.tmp.path().join("stack");
        std::fs::create_dir(&book).unwrap();
        for name in ["a_0.png", "a_1.png", "b_0.png", "b_1.png"] {
            image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 100, 120, 255]))
                .save(book.join(name))
                .unwrap();
        }
        open_folder(&mut app, &book);
        app.toggle_stack_mode();
        settle(&mut app);
        assert!(app.stack_mode_aggregated());
        assert!(matches!(
            app.items[0],
            crate::grid_item::GridItem::Stack { .. }
        ));
        let selected_name = app.items[0].name().into_owned();
        select(&mut app, &selected_name);
        acquire(&mut app, &handle);
        record(&mut app, &book, &book.join(recorded));
        release(&mut app, &handle);
        app.continue_remote_local_display();
        settle(&mut app);
        assert!(app.stack_mode_aggregated());
        assert_eq!(app.items[app.selected.unwrap()].name(), selected_name);
        assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    }
}

#[test]
fn remote1084_folder_meter_matches_local_without_temporary_filter_or_details_sort() {
    let (mut app, _) = fixture();
    let book = folder(&app, "meter");
    std::fs::write(book.join("excluded.jpg"), b"excluded").unwrap();
    std::fs::write(book.join("bonus.mp4"), b"video").unwrap();
    std::fs::create_dir(book.join("child")).unwrap();
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("jpg".into());
    open_folder(&mut app, &book);
    let index = app
        .items
        .iter()
        .position(|item| item.name() == "02.png")
        .unwrap();
    assert!(app.search_filter.is_none());
    assert_ne!(
        app.settings.grid_view_mode,
        crate::settings::GridViewMode::Details
    );
    app.record_book_resume(index);
    let local = app.last_book_resume.clone().unwrap();
    record(&mut app, &book, &book.join("02.png"));
    assert_eq!(app.last_book_resume, Some(local));
    // The video in the folder counts towards the total (1.1416).
    assert_eq!(
        app.last_book_resume.as_ref().unwrap().2,
        ReadingMeterValue::new(2, 4)
    );
    assert_eq!(app.remote_session_ui.recorded_book_positions.len(), 1);
}

#[test]
fn remote1084_rejected_writer_record_is_not_deduplicated_as_accepted() {
    let (mut app, _) = fixture();
    drop(app.book_resume_writer.take());
    let key = BookResumeKey::legacy(&app.tmp.path().join("rejected"));
    for _ in 0..2 {
        assert!(!app.persist_book_resume_key_with_identity(key.clone(), 0, None, None));
        assert!(app.last_book_resume.is_none());
    }
}

#[test]
fn remote1084_return_then_open_uses_db_once_and_pc_history_on_revisit() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    let other = folder(&app, "other");
    open_folder(&mut app, &book);
    select(&mut app, "01.png");
    open_folder(&mut app, &other);
    assert_eq!(app.folder_history.get(&book).unwrap().1, Some(0));
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("03.png"));
    flush_writer(&app);
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert!(!app.folder_history.contains_key(&book));
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    open_folder(&mut app, &book);
    assert_eq!(app.items[app.selected.unwrap()].name(), "03.png");
    select(&mut app, "02.png");
    open_folder(&mut app, &other);
    assert_eq!(app.folder_history.get(&book).unwrap().1, Some(1));
    open_folder(&mut app, &book);
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.png");
}

#[test]
fn remote1084_current_folder_return_uses_captured_position_before_db_commit() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    open_folder(&mut app, &book);
    select(&mut app, "01.png");
    acquire(&mut app, &handle);
    let paused = app.book_resume_writer.as_ref().unwrap().pause_for_test();
    record(&mut app, &book, &book.join("03.png"));
    assert_eq!(
        app.book_resume_db.as_ref().unwrap().get_position(&book),
        None
    );
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "03.png");
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    drop(paused);
    select(&mut app, "02.png");
    app.reload_current_folder_preserving_override();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.png");
}

#[test]
fn remote1084_current_folder_return_uses_last_accepted_record_then_pc_reload_cursor() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "current");
    open_folder(&mut app, &book);
    select(&mut app, "01.png");
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("02.png"));
    record(&mut app, &book, &book.join("03.png"));
    flush_writer(&app);
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "03.png");
    select(&mut app, "01.png");
    app.reload_current_folder_preserving_override();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "01.png");
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
}

#[test]
fn remote1084_unresolvable_capture_keeps_current_selection() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    open_folder(&mut app, &book);
    select(&mut app, "02.png");
    // Remote can validate a newly added page absent from the PC's accepted list.
    let remote_page = book.join("04.png");
    image::RgbaImage::new(2, 2).save(&remote_page).unwrap();
    assert!(!app.items.iter().any(|item| item.name() == "04.png"));
    acquire(&mut app, &handle);
    record(&mut app, &book, &remote_page);
    let captured = app
        .remote_session_ui
        .recorded_book_positions
        .get(&BookResumeKey::legacy(&book))
        .unwrap();
    assert_eq!(captured.page, 3);
    assert_eq!(
        captured.identity,
        Some(PageIdentity::Image {
            path: crate::path_key::normalize_keep_drive(&remote_page),
        })
    );
    assert!(!app.items.iter().any(|item| item.name() == "04.png"));
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.png");
    assert!(app.items.iter().any(|item| item.name() == "04.png"));
}

#[test]
fn remote1084_unmarked_book_and_ordinary_folder_keep_history() {
    let (mut app, handle) = fixture();
    let marked = folder(&app, "marked");
    let unmarked = folder(&app, "unmarked");
    let ordinary = app.tmp.path().join("ordinary");
    std::fs::create_dir_all(&ordinary).unwrap();
    std::fs::create_dir(ordinary.join("child-a")).unwrap();
    std::fs::create_dir(ordinary.join("child-b")).unwrap();
    let current = folder(&app, "current");
    open_folder(&mut app, &marked);
    select(&mut app, "01.png");
    open_folder(&mut app, &unmarked);
    select(&mut app, "02.png");
    open_folder(&mut app, &ordinary);
    select(&mut app, "child-b");
    open_folder(&mut app, &current);
    let unmarked_history = *app.folder_history.get(&unmarked).unwrap();
    let ordinary_history = *app.folder_history.get(&ordinary).unwrap();
    assert!(app.folder_history.contains_key(&marked));
    acquire(&mut app, &handle);
    record(&mut app, &marked, &marked.join("03.png"));
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert!(!app.folder_history.contains_key(&marked));
    assert_eq!(app.folder_history.get(&unmarked), Some(&unmarked_history));
    assert_eq!(app.folder_history.get(&ordinary), Some(&ordinary_history));
}

#[test]
fn remote1084_parent_and_explicit_selection_win_over_return_cursor() {
    for exact in [false, true] {
        let (mut app, handle) = fixture();
        let book = folder(&app, "book");
        open_folder(&mut app, &book);
        acquire(&mut app, &handle);
        record(&mut app, &book, &book.join("03.png"));
        release(&mut app, &handle);
        app.select_after_load = Some(if exact {
            crate::app::AfterLoadSelection::ExactPath(book.join("02.png"))
        } else {
            "02.png".into()
        });
        app.continue_remote_local_display();
        settle(&mut app);
        assert_eq!(app.items[app.selected.unwrap()].name(), "02.png");
    }
}

#[test]
fn remote1084_explicit_file_open_during_return_hydration_wins_over_remote_cursor() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "explicit-open");
    open_folder(&mut app, &book);
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("03.png"));
    release(&mut app, &handle);
    app.continue_remote_local_display();
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.sidecar_restore_active() {
        app.settle_open_path_classification_for_test();
        app.poll_history_navigation_transition_for_test(&ctx);
        app.finish_direct_navigation_scan_before_hydration_for_test();
        assert!(
            std::time::Instant::now() < deadline,
            "return hydration did not start"
        );
        std::thread::yield_now();
    }
    assert_eq!(
        app.open_loaded_file_fullscreen(&book.join("02.png"), "remote1084_explicit"),
        Ok(1)
    );
    settle(&mut app);
    assert_eq!(app.selected, Some(1));
    assert_eq!(app.fullscreen_idx, Some(1));
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
}

#[test]
fn remote1084_revisit_restore_disabled_ordinary_list_starts_at_first_item() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    let other = folder(&app, "other");
    open_folder(&mut app, &book);
    select(&mut app, "02.png");
    open_folder(&mut app, &other);
    assert_eq!(app.folder_history.get(&book).unwrap().1, Some(1));
    app.settings.restore_folder_cursor_on_revisit = false;
    app.settings.auto_fullscreen_image_folders = false;
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("03.png"));
    flush_writer(&app);
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    open_folder(&mut app, &book);
    assert_eq!(app.items[app.selected.unwrap()].name(), "01.png");
}

#[test]
fn remote1084_coalesced_reacquire_keeps_positions_until_real_return() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    let other = folder(&app, "other");
    open_folder(&mut app, &book);
    select(&mut app, "01.png");
    open_folder(&mut app, &other);
    assert_eq!(app.folder_history.get(&book).unwrap().1, Some(0));
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("03.png"));
    flush_writer(&app);
    release(&mut app, &handle);
    // Reacquire without letting the UI consume the old return slot.
    handle.acquire(mimageviewer_ipc::SessionAcquireRequest {
        client_id: "resume1084".into(),
        peer: mimageviewer_ipc::SessionPeerInfo {
            connection_kind: SessionConnectionKind::Direct,
            device_name: None,
        },
    });
    app.continue_remote_local_display();
    assert_eq!(app.remote_session_ui.recorded_book_positions.len(), 1);
    assert!(app.folder_history.contains_key(&book));
    app.service_remote_session(&egui::Context::default());
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    assert!(!app.folder_history.contains_key(&book));
    open_folder(&mut app, &book);
    assert_eq!(app.items[app.selected.unwrap()].name(), "03.png");
}

#[test]
fn remote1084_handler_tracks_only_accepted_resume_and_exact_writer_value() {
    let (mut app, _) = fixture();
    let book = folder(&app, "book");
    let address = RemoteAddress::file(book.join("01.png").to_string_lossy().into_owned());
    let context = RemoteAddress::file(book.to_string_lossy().into_owned());
    let history_only = super::super::session::ValidatedRemoteReadingProgress {
        resume: None,
        history_has_position: true,
    };
    app.persist_validated_remote_reading_progress(&address, &context, 1, 3, true, &history_only);
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    record(&mut app, &book, &book.join("02.png"));
    let key = BookResumeKey::legacy(&book);
    let value = app
        .remote_session_ui
        .recorded_book_positions
        .get(&key)
        .unwrap()
        .clone();
    let last = app.last_book_resume.as_ref().unwrap();
    assert_eq!(
        (&last.0, last.1, &last.3),
        (&key, value.page, &value.identity)
    );
    assert_eq!(last.2, ReadingMeterValue::new(2, 3));
    flush_writer(&app);
    assert_eq!(
        app.book_resume_db.as_ref().unwrap().get_position(&book),
        Some(value.clone())
    );
    app.persist_validated_remote_reading_progress(&address, &context, 1, 3, true, &history_only);
    assert_eq!(
        app.remote_session_ui.recorded_book_positions.get(&key),
        Some(&value)
    );
    drop(app.book_resume_writer.take());
    let rejected = super::super::session::ValidatedRemoteReadingProgress {
        resume: Some(super::super::session::ValidatedRemoteResume {
            key: key.clone(),
            raw_index: 0,
            identity: PageIdentity::Image {
                path: crate::path_key::normalize_keep_drive(&book.join("01.png")),
            },
            meter: ReadingMeterValue::new(1, 3),
        }),
        history_has_position: true,
    };
    assert!(matches!(
        app.persist_validated_remote_reading_progress(&address, &context, 1, 3, true, &rejected),
        RemoteWriteResponse::Error(_)
    ));
    assert_eq!(
        app.remote_session_ui.recorded_book_positions.get(&key),
        Some(&value)
    );
}
