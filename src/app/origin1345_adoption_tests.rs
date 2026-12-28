//! Noninteractive request-to-adoption and Back coverage.
use super::*;
use crate::book_page_origin::{BookPageOrigin, OriginWriter, PageOrigin};
use crate::ui_dialogs::origin_missing::{
    OriginMissingAction, OriginMissingKind, OriginMissingPrompt,
};

fn fixture() -> (AppTestEnvForTest, PathBuf) {
    let mut app = setup_app_for_test();
    app.active_quick_folder_slot = None;
    app.settings.sidecar_backup_enabled = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.restore_last_cursor = false;
    let shelf = app.tmp.path().join("shelf");
    app.settings.book_root = Some(shelf.clone());
    let book = crate::books::book_folder(&shelf, "origin-book");
    std::fs::create_dir_all(&book).unwrap();
    std::fs::write(book.join("00001.png"), b"fixture").unwrap();
    app.load_folder_and_finish_for_test(book.clone());
    app.book_composition_service = None;
    app.settings.auto_fullscreen_zip_pdf = true;
    (app, book)
}

fn settle(app: &mut App, ready: impl Fn(&App) -> bool) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "origin adoption stalled"
        );
        app.poll_sidecar_restore(&ctx);
        app.poll_drive_jump(&ctx);
        app.post_render_main_navigation(&ctx, update_phases::MainFrameNavigation::default());
        app.poll_collection_history_transition(&ctx);
        app.poll_zip_enumerate();
        app.poll_origin_page_landing(&ctx);
        if ready(app)
            && !app.drive_jump_pending()
            && app.folder_pane_open_pending.is_none()
            && app
                .top_level_grid_view
                .history_navigation_transition()
                .is_none()
        {
            break;
        }
        std::thread::yield_now();
    }
    app.finish_page_identity_preparation_for_test();
}

fn back_to_book(app: &mut App, book: &Path) {
    app.dispatch_main_input_nav_immediate(crate::ui_main::AddressBarNav::HistoryBack, false);
    settle(app, |app| app.current_folder.as_deref() == Some(book));
    assert_eq!(app.current_folder.as_deref(), Some(book));
    assert!(app.fullscreen_idx.is_none());
}

#[test]
fn origin1345_file_request_adopts_exact_file_adds_one_history_and_back_restores_book() {
    let (mut app, book) = fixture();
    let parent = app.tmp.path().join("original-parent");
    std::fs::create_dir(&parent).unwrap();
    let file = parent.join("selected.png");
    std::fs::write(&file, b"fixture").unwrap();
    let page = book.join("00001.png");
    let data = app.tmp.path().join("origin-records");
    OriginWriter::new(&data)
        .prepare_destination(
            &page,
            BookPageOrigin::Recorded(PageOrigin::File(file.clone())),
        )
        .unwrap();
    let before = app.folder_nav_history_snapshot().back_stack.len();
    let ctx = egui::Context::default();
    let Some(crate::ui_main::AddressBarNav::DriveJump(mut input)) =
        app.request_book_page_origin_jump(&ctx, page)
    else {
        panic!("origin candidate");
    };
    let drive_jump::DriveJumpRequest::BookPageOrigin { data: target, .. } = &mut input.request
    else {
        unreachable!()
    };
    *target = data;
    app.dispatch_drive_jump_input(input);
    settle(&mut app, |app| app.current_folder.as_ref() == Some(&parent));
    assert!(
        matches!(app.selected.and_then(|index| app.items.get(index)), Some(GridItem::Image(path)) if path == &file)
    );
    assert_eq!(
        app.folder_nav_history_snapshot().back_stack.len(),
        before + 1
    );
    assert_eq!(
        app.folder_history_back_target(),
        Some(&FolderNavHistoryTarget::Path(book.clone()))
    );
    assert!(app.fullscreen_idx.is_none());
    back_to_book(&mut app, &book);
}

#[test]
fn origin1345_dialog_parent_adopts_without_selection_adds_one_history_and_back_restores_book() {
    let (mut app, book) = fixture();
    let parent = app.tmp.path().join("original-parent");
    std::fs::create_dir(&parent).unwrap();
    std::fs::write(parent.join("other.png"), b"fixture").unwrap();
    app.origin_missing_prompt = Some(Box::new(OriginMissingPrompt {
        kind: OriginMissingKind::BookPage,
        path: parent.join("missing.png"),
        page: None,
        parent_exists: true,
    }));
    assert!(app.common_modal_dialog_open());
    assert!(!app.grid_open_from_click_allowed());
    let before = app.folder_nav_history_snapshot().back_stack.len();
    app.apply_origin_missing_action(&egui::Context::default(), OriginMissingAction::OpenParent);
    assert!(app.origin_missing_prompt.is_none());
    let pending = app.folder_pane_open_pending.as_ref().unwrap();
    assert!(matches!(
        pending.purpose,
        FolderOpenScanPurpose::JumpToPhysicalFolder {
            selection: crate::ui_dialogs::context_menu::JumpToFolderSelection::None,
            origin: None
        }
    ));
    settle(&mut app, |app| app.current_folder.as_ref() == Some(&parent));
    assert_eq!(
        app.folder_nav_history_snapshot().back_stack.len(),
        before + 1
    );
    assert_eq!(
        app.folder_history_back_target(),
        Some(&FolderNavHistoryTarget::Path(book.clone()))
    );
    assert!(app.fullscreen_idx.is_none());
    back_to_book(&mut app, &book);
}

#[test]
fn origin1345_sibling_pdf_success_and_failure_preserve_main_landing() {
    use super::startup_list_restore::OriginPageTarget;
    for failure in [false, true] {
        let (mut app, _) = fixture();
        app.settings.auto_fullscreen_zip_pdf = false;
        let folder = app.tmp.path().join("sibling-pdf");
        std::fs::create_dir(&folder).unwrap();
        let pdf = folder.join("book.pdf");
        std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
        let stamp = std::fs::metadata(&pdf).unwrap();
        app.get_or_open_catalog(&folder)
            .unwrap()
            .set_pdf_meta(
                "book.pdf",
                crate::ui_helpers::mtime_secs(&stamp),
                stamp.len() as i64,
                2,
                false,
            )
            .unwrap();
        app.queue_origin_page_landing(OriginPageTarget {
            request_id: 1345,
            origin: PageOrigin::DocumentPage {
                document: pdf.clone(),
                page: 3,
            },
        });
        app.mark_origin_page_unverified();
        let before = format!("{:?}", app.origin_page_landing);
        let sibling = app.build_window_context_for_test(77134, |_| {});
        assert_eq!(format!("{:?}", app.origin_page_landing), before);
        app.with_viewer_context(sibling, |mounted| {
            assert!(!mounted.main_folder_history_available());
            let _ = mounted.load_folder_or_convert_archive_with_auto_fullscreen(pdf.clone(), false);
            assert!(matches!(
                mounted
                    .pdf_enumerate_pending
                    .as_deref()
                    .map(|pending| &pending.5),
                Some(PdfOpenPhase::CommittedVerification {
                    placeholder_count: 2
                })
            ));
            // The page rows are prepared on a worker, which holds back the PDF result.
            mounted.finish_page_identity_preparation_for_test();
            mounted.selected = Some(1);
            let result = if failure {
                Err(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    "injected PDF read failure",
                ))
            } else {
                Ok(crate::pdf_loader::PdfEnumerateResult {
                    pages: (0..4)
                        .map(|page_num| crate::pdf_loader::PdfPageEntry {
                            page_num,
                            mtime: crate::ui_helpers::mtime_secs(&stamp),
                            file_size: stamp.len(),
                        })
                        .collect(),
                    direction: None,
                    stamp: None,
                })
            };
            mounted.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
                crate::pdf_loader::completed_enumerate_result_handle(&pdf, result);
            mounted.poll_pdf_enumerate();
            assert!(mounted.pdf_enumerate_pending.is_none());
            assert_eq!(format!("{:?}", mounted.origin_page_landing), before);
        })
        .unwrap();
        assert_eq!(format!("{:?}", app.origin_page_landing), before);
    }
}
