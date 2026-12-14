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
        app.poll_stack_script(&ctx);
        app.poll_book_composition_service_for_test(&ctx);
        app.finish_page_identity_preparation_for_test();
        if app
            .top_level_grid_view
            .history_navigation_transition()
            .is_none()
            && !app.sidecar_restore_active()
            && app.zip_enumerate_pending.is_none()
            && app.stack_script_pending.is_none()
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
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&book).unwrap());
    for name in ["root.jpg", "A/01.jpg", "A/02.jpg", "B/01.jpg"] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"page").unwrap();
    }
    zip.finish().unwrap();
    app.load_folder_or_convert_archive_with_auto_fullscreen(book.clone(), false);
    settle(&mut app);
    let nav = crate::zip_tree::ZipNavState::restore_prefix(
        std::sync::Arc::clone(&app.zip_nav.as_ref().unwrap().tree),
        "A/",
    )
    .unwrap();
    let (items, metas) = nav.materialize_current(crate::settings::SortOrder::FileName);
    app.zip_nav = Some(nav);
    app.start_loading_items(book.clone(), items, metas, Default::default(), vec![], None);
    app.finish_page_identity_preparation_for_test();
    app.selected = Some(0);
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
    assert_eq!(
        app.current_book_resume_key(),
        Some(BookResumeKey::archive(&book, &["A".into()]).unwrap())
    );
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.jpg");
    app.selected = Some(0);
    app.reload_current_folder_preserving_override();
    settle(&mut app);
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
    app.load_folder_or_convert_archive_with_auto_fullscreen(book.clone(), false);
    crate::app::tests::startup_restore_tests::supply_prepared_pdf(&mut app, 4);
    settle(&mut app);
    app.selected = Some(0);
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
    crate::app::tests::startup_restore_tests::supply_prepared_pdf(&mut app, 4);
    settle(&mut app);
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
        app.load_folder_and_finish_for_test(book.clone());
        app.toggle_stack_mode();
        settle(&mut app);
        assert!(app.stack_mode_aggregated());
        assert!(matches!(
            app.items[0],
            crate::grid_item::GridItem::Stack { .. }
        ));
        app.selected = Some(0);
        let selected_name = app.items[0].name().into_owned();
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
    app.load_folder_and_finish_for_test(book.clone());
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
    assert_eq!(
        app.last_book_resume.as_ref().unwrap().2,
        ReadingMeterValue::new(2, 3)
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
    app.load_folder_and_finish_for_test(book.clone());
    app.selected = Some(0);
    app.load_folder_and_finish_for_test(other.clone());
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("03.png"));
    flush_writer(&app);
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert!(!app.folder_history.contains_key(&book));
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    app.load_folder_and_finish_for_test(book.clone());
    assert_eq!(app.items[app.selected.unwrap()].name(), "03.png");
    app.selected = Some(1);
    app.load_folder_and_finish_for_test(other);
    app.load_folder_and_finish_for_test(book);
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.png");
}

#[test]
fn remote1084_current_folder_return_uses_captured_position_before_db_commit() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    app.load_folder_and_finish_for_test(book.clone());
    app.selected = Some(0);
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
    app.selected = Some(1);
    app.reload_current_folder_preserving_override();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.png");
}

#[test]
fn remote1084_current_folder_return_uses_last_accepted_record_then_pc_reload_cursor() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "current");
    app.load_folder_and_finish_for_test(book.clone());
    app.selected = Some(0);
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("02.png"));
    record(&mut app, &book, &book.join("03.png"));
    flush_writer(&app);
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "03.png");
    app.selected = Some(0);
    app.reload_current_folder_preserving_override();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "01.png");
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
}

#[test]
fn remote1084_unresolvable_capture_keeps_current_selection() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    app.load_folder_and_finish_for_test(book.clone());
    app.selected = Some(1);
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("03.png"));
    // Simulate a captured identity that no longer exists in the current list.
    app.remote_session_ui
        .recorded_book_positions
        .get_mut(&BookResumeKey::legacy(&book))
        .unwrap()
        .identity = Some(PageIdentity::Image {
        path: "missing.png".into(),
    });
    release(&mut app, &handle);
    app.continue_remote_local_display();
    settle(&mut app);
    assert_eq!(app.items[app.selected.unwrap()].name(), "02.png");
}

#[test]
fn remote1084_unmarked_book_and_ordinary_folder_keep_history() {
    let (mut app, handle) = fixture();
    let marked = folder(&app, "marked");
    let unmarked = folder(&app, "unmarked");
    let ordinary = app.tmp.path().join("ordinary");
    std::fs::create_dir_all(&ordinary).unwrap();
    app.folder_history.insert(marked.clone(), (20.0, Some(0)));
    app.folder_history.insert(unmarked.clone(), (40.0, Some(1)));
    app.folder_history.insert(ordinary.clone(), (60.0, None));
    acquire(&mut app, &handle);
    record(&mut app, &marked, &marked.join("03.png"));
    release(&mut app, &handle);
    app.continue_remote_local_display();
    assert!(!app.folder_history.contains_key(&marked));
    assert_eq!(app.folder_history.get(&unmarked), Some(&(40.0, Some(1))));
    assert_eq!(app.folder_history.get(&ordinary), Some(&(60.0, None)));
}

#[test]
fn remote1084_parent_and_explicit_selection_win_over_return_cursor() {
    for exact in [false, true] {
        let (mut app, handle) = fixture();
        let book = folder(&app, "book");
        app.load_folder_and_finish_for_test(book.clone());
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
    app.load_folder_and_finish_for_test(book.clone());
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
    app.settings.restore_folder_cursor_on_revisit = false;
    app.settings.auto_fullscreen_image_folders = false;
    app.folder_history.insert(book.clone(), (40.0, Some(1)));
    acquire(&mut app, &handle);
    record(&mut app, &book, &book.join("03.png"));
    flush_writer(&app);
    release(&mut app, &handle);
    app.continue_remote_local_display();
    app.load_folder_and_finish_for_test(book);
    assert_eq!(app.items[app.selected.unwrap()].name(), "01.png");
}

#[test]
fn remote1084_coalesced_reacquire_keeps_positions_until_real_return() {
    let (mut app, handle) = fixture();
    let book = folder(&app, "book");
    app.folder_history.insert(book.clone(), (40.0, Some(0)));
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
    assert!(app.remote_session_ui.recorded_book_positions.is_empty());
    assert!(!app.folder_history.contains_key(&book));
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
