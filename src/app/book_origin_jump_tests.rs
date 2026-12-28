//! Disposable, noninteractive origin navigation coverage.
use super::*;
use crate::book_page_origin::PageOrigin;
use crate::ui_dialogs::context_menu::JumpToFolderSelection;
use crate::ui_dialogs::origin_missing::{OriginMissingKind, OriginMissingPage};

fn navigation(app: &mut App) -> MainListNavigation {
    app.capture_main_list_navigation(
        MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
        app.copied_destination_source_proof(),
    )
}

#[test]
fn origin1345_no_record_and_unreadable_record_have_distinct_notices_without_navigation() {
    let mut app = setup_app_for_test();
    let folder = app.tmp.path().join("source-book");
    app.current_folder = Some(folder.clone());
    app.selected = Some(0);
    let generation = app.items_generation;
    for (reply, expected) in [
        (Ok(None), "このページには、元の場所の記録がありません"),
        (
            Err("broken origin database".to_owned()),
            "元の場所の記録を読み取れませんでした",
        ),
    ] {
        let nav = navigation(&mut app);
        app.adopt_book_page_origin_reply(reply, nav, 1345);
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, expected);
        assert_eq!(app.current_folder, Some(folder.clone()));
        assert_eq!(app.selected, Some(0));
        assert_eq!(app.items_generation, generation);
        assert!(app.origin_missing_prompt.is_none());
        assert!(app.folder_pane_open_pending.is_none());
    }
}

#[test]
fn origin1345_missing_origin_keeps_book_and_displays_exact_path_and_page() {
    let mut app = setup_app_for_test();
    let book = app.tmp.path().join("book");
    app.current_folder = Some(book.clone());
    let container = app.tmp.path().join("original/archive.zip");
    for parent_exists in [false, true] {
        for origin in [
            PageOrigin::File(container.clone()),
            PageOrigin::ArchiveEntry {
                archive: container.clone(),
                entry: "chapter/page.png".into(),
            },
            PageOrigin::DocumentPage {
                document: container.clone(),
                page: 42,
            },
        ] {
            let expected_page = match &origin {
                PageOrigin::File(_) => None,
                PageOrigin::ArchiveEntry { entry, .. } => {
                    Some(OriginMissingPage::ArchiveEntry(entry.clone()))
                }
                PageOrigin::DocumentPage { page, .. } => {
                    Some(OriginMissingPage::DocumentPage(*page))
                }
            };
            let nav = navigation(&mut app);
            app.adopt_book_page_origin_reply(Ok(Some((origin, false, parent_exists))), nav, 1345);
            let prompt = app.origin_missing_prompt.take().unwrap();
            assert_eq!(prompt.kind, OriginMissingKind::BookPage);
            assert_eq!(prompt.path, container);
            assert_eq!(prompt.page, expected_page);
            assert_eq!(prompt.parent_exists, parent_exists);
            assert_eq!(app.current_folder, Some(book.clone()));
            assert!(app.folder_pane_open_pending.is_none());
        }
    }
}

#[test]
fn origin1345_existing_file_continuation_keeps_exact_selection_and_book_source() {
    let mut app = setup_app_for_test();
    let source = app.tmp.path().join("compiled-book");
    let destination = app.tmp.path().join("originals");
    std::fs::create_dir(&destination).unwrap();
    let file = destination.join("selected.png");
    std::fs::write(&file, b"fixture").unwrap();
    app.current_folder = Some(source.clone());
    let nav = navigation(&mut app);
    let source_location = nav.source_location.clone();
    app.adopt_book_page_origin_reply(
        Ok(Some((PageOrigin::File(file.clone()), true, true))),
        nav,
        1345,
    );
    let pending = app.folder_pane_open_pending.as_ref().unwrap();
    assert_eq!(pending.path, destination);
    assert!(matches!(&pending.purpose,
        FolderOpenScanPurpose::JumpToPhysicalFolder { selection: JumpToFolderSelection::ExactPath(path), origin: None } if path == &file));
    let continuation = pending.navigation.as_ref().unwrap();
    assert_eq!(continuation.source_location, source_location);
    assert!(matches!(&continuation.history,
        MainHistoryOperation::Direct(DirectNavigationPurpose::ExitTemporaryView { selection: JumpToFolderSelection::ExactPath(path) }) if path == &file));
    assert_eq!(app.current_folder, Some(source));
}

#[test]
fn origin1345_jump_rejects_overlapping_rename_before_worker_and_allows_unrelated_rename() {
    let mut app = setup_app_for_test();
    let page = app.tmp.path().join("shelf/book/00001.png");
    let unrelated = app.tmp.path().join("elsewhere");
    for changed in [
        &page,
        page.parent().unwrap(),
        page.parent().unwrap().parent().unwrap(),
    ] {
        for destination_only in [false, true] {
            app.rename_migration_queue.clear();
            let (old, new) = if destination_only {
                (unrelated.clone(), changed.to_path_buf())
            } else {
                (changed.to_path_buf(), unrelated.clone())
            };
            app.rename_migration_queue.push_back(
                crate::rename_key_migration::PathMigrationJob::shell_rename(old, new, true),
            );
            assert!(app.book_append_rename_reflection_pending(&page));
            assert!(
                app.request_book_page_origin_jump(&egui::Context::default(), page.clone())
                    .is_none()
            );
            assert!(app.drive_jump_pending.is_none());
            assert_eq!(
                app.fs_feedback_toast.as_ref().unwrap().0,
                "名前変更の反映中です。完了後にやり直してください"
            );
        }
    }
    app.rename_migration_queue.clear();
    app.rename_migration_queue.push_back(
        crate::rename_key_migration::PathMigrationJob::shell_rename(
            unrelated.clone(),
            unrelated.join("new"),
            true,
        ),
    );
    assert!(!app.book_append_rename_reflection_pending(&page));
    assert!(
        app.request_book_page_origin_jump(&egui::Context::default(), page)
            .is_some()
    );
    assert!(app.drive_jump_pending.is_none());
}

#[test]
fn origin1345_pending_blocks_item_and_book_structure_and_cancels_without_source_change() {
    let mut app = setup_app_for_test();
    let folder = app.tmp.path().join("book");
    app.current_folder = Some(folder.clone());
    let ctx = egui::Context::default();
    let Some(crate::ui_main::AddressBarNav::DriveJump(mut input)) =
        app.request_book_page_origin_jump(&ctx, folder.join("00001.png"))
    else {
        panic!("origin candidate");
    };
    if let drive_jump::DriveJumpRequest::BookPageOrigin { data, .. } = &mut input.request {
        *data = app.tmp.path().join("isolated-origin-data");
    } else {
        panic!("origin request");
    }
    app.dispatch_drive_jump_input(input);
    assert!(app.drive_jump_pending());
    assert!(!app.grid_item_input_allowed());
    assert!(app.book_structural_open_pending());
    let cancel = app.drive_jump_pending.as_ref().unwrap().cancel.clone();
    app.retire_direct_location_requests_for_admission();
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(!app.drive_jump_pending());
    assert_eq!(app.current_folder, Some(folder));
    assert!(app.origin_missing_prompt.is_none());
}

#[test]
fn origin1345_archive_continuation_carries_page_target_into_classified_open() {
    let mut app = setup_app_for_test();
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.restore_last_cursor = false;
    let archive = app.tmp.path().join("original.zip");
    let file = std::fs::File::create(&archive).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    writer
        .start_file("chapter/0001.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut writer, b"first-page-fixture").unwrap();
    writer
        .start_file("chapter/page.png", zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut writer, b"fixture").unwrap();
    writer.finish().unwrap();
    app.current_folder = Some(app.tmp.path().join("book"));
    let nav = navigation(&mut app);
    let origin = PageOrigin::ArchiveEntry {
        archive,
        entry: "chapter/page.png".into(),
    };
    app.adopt_book_page_origin_reply(Ok(Some((origin.clone(), true, true))), nav, 1345);
    let Some(HistoryNavigationTransition::Physical(request)) =
        app.top_level_grid_view.history_navigation_transition()
    else {
        panic!("ordinary ZIP uses physical history preflight");
    };
    assert!(
        matches!(&request.restore_intent, StartupListIntent::RestoreList { origin_page: Some(target), .. }
        if target.request_id == 1345 && target.origin == origin)
    );
    app.book_composition_service = None;
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while app
        .top_level_grid_view
        .history_navigation_transition()
        .is_some()
        || app.zip_enumerate_pending.is_some()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "ZIP origin preflight stalled"
        );
        app.poll_collection_history_transition(&ctx);
        app.poll_zip_enumerate();
        app.poll_sidecar_restore(&ctx);
        std::thread::yield_now();
    }
    app.finish_page_identity_preparation_for_test();
    app.poll_origin_page_landing(&ctx);
    assert_eq!(app.selected, Some(1));
    assert!(
        matches!(app.selected.and_then(|index| app.items.get(index)),
        Some(GridItem::ZipImage { entry_name, .. }) if entry_name == "chapter/page.png")
    );
    assert!(app.fullscreen_idx.is_none());
}
