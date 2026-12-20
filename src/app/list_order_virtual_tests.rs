use super::tests::phase_c_support::{AppTestEnv, setup_app};
use super::*;
use collection_navigation::{PhysicalHistoryPreflight, PhysicalHistoryPreflightPayload};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug)]
pub(crate) enum TargetKind {
    Zip,
    BranchZip,
    ColdPdf,
    WarmPdf,
    Folder,
    AudioAndInnerZip,
    CachedArchive,
}

fn write_page(path: &Path) {
    image::RgbaImage::from_pixel(2, 2, image::Rgba([30, 60, 90, 255]))
        .save(path)
        .unwrap();
}

fn write_zip(path: &Path) {
    write_zip_pages(path, &["001.png", "002.png", "003.png"]);
}

fn write_zip_pages(path: &Path, names: &[&str]) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for &name in names {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        // Enumeration and item adoption are the tested boundary; pixels are not rendered.
        std::io::Write::write_all(&mut zip, b"page").unwrap();
    }
    zip.finish().unwrap();
}

fn pages() -> crate::pdf_loader::PdfEnumerateResult {
    (0..3)
        .map(|page_num| crate::pdf_loader::PdfPageEntry {
            page_num,
            mtime: 1,
            file_size: 1,
        })
        .collect()
}

fn configure_fixture(
    app: &mut AppTestEnv,
    kind: TargetKind,
) -> (PathBuf, PathBuf, Arc<ListOrderSnapshot>) {
    app.active_quick_folder_slot = None;
    app.settings.sort_order = crate::settings::SortOrder::FileName;
    let root = app.tmp.path().join("virtual-navigation");
    let source = root.join("a-source");
    std::fs::create_dir_all(&source).unwrap();
    write_page(&source.join("001.png"));
    let target = match kind {
        TargetKind::Zip | TargetKind::BranchZip => root.join("b-target.zip"),
        TargetKind::ColdPdf | TargetKind::WarmPdf => root.join("b-target.pdf"),
        TargetKind::Folder | TargetKind::AudioAndInnerZip => root.join("b-target"),
        TargetKind::CachedArchive => root.join("b-target.7z"),
    };
    let target_item = match kind {
        TargetKind::Zip => {
            write_zip(&target);
            GridItem::ZipFile(target.clone())
        }
        TargetKind::BranchZip => {
            write_zip_pages(
                &target,
                &[
                    "wrapper/volume2.zip/001.png",
                    "wrapper/volume2.zip/002.png",
                    "wrapper/volume10.zip/only/001.png",
                    "wrapper/volume10.zip/only/002.png",
                    "wrapper/volume10.zip/only/003.png",
                ],
            );
            GridItem::ZipFile(target.clone())
        }
        TargetKind::ColdPdf | TargetKind::WarmPdf => {
            std::fs::write(&target, b"%PDF-1.4\n").unwrap();
            if matches!(kind, TargetKind::WarmPdf) {
                let metadata = std::fs::metadata(&target).unwrap();
                app.get_or_open_catalog(&root)
                    .unwrap()
                    .set_pdf_meta(
                        "b-target.pdf",
                        crate::ui_helpers::mtime_secs(&metadata),
                        metadata.len() as i64,
                        3,
                        false,
                    )
                    .unwrap();
            }
            GridItem::PdfFile(target.clone())
        }
        TargetKind::Folder => {
            std::fs::create_dir(&target).unwrap();
            for name in ["001.png", "002.png", "003.png"] {
                write_page(&target.join(name));
            }
            GridItem::Folder(target.clone())
        }
        TargetKind::AudioAndInnerZip => {
            std::fs::create_dir(&target).unwrap();
            std::fs::write(target.join("audio.mp3"), b"audio").unwrap();
            write_zip(&target.join("inner.zip"));
            GridItem::Folder(target.clone())
        }
        TargetKind::CachedArchive => {
            std::fs::write(&target, b"cached source archive").unwrap();
            let cached = app.tmp.path().join("prepared-cache.zip");
            write_zip(&cached);
            let metadata = std::fs::metadata(&target).unwrap();
            app.archive_cache_db
                .as_ref()
                .unwrap()
                .record(
                    &target,
                    crate::ui_helpers::mtime_secs(&metadata),
                    metadata.len() as i64,
                    crate::archive_converter::ArchiveFormat::SevenZ,
                    &cached,
                    std::fs::metadata(&cached).unwrap().len() as i64,
                    3,
                    false,
                )
                .unwrap();
            app.settings
                .set_archive_file_handling(crate::settings::ArchiveFileHandling::Convert);
            GridItem::ConvertibleArchive {
                path: target.clone(),
                format: crate::archive_converter::ArchiveFormat::SevenZ,
            }
        }
    };
    app.current_folder = Some(root);
    app.items = vec![GridItem::Folder(source.clone()), target_item];
    app.image_metas = vec![None; 2];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.visible_indices = vec![0, 1];
    app.capture_main_folder_list_order(0);
    let snapshot = app.list_order.as_ref().unwrap().clone();
    // Hydration reads the writer's fenced publication. A direct BookResumeDb::set
    // bypasses that publication and can leave its already-loaded snapshot empty.
    // Seed the same FIFO used by a real viewed page, and prove the saved position
    // is visible before any destination restore is admitted.
    let writer = app.book_resume_writer.as_ref().unwrap();
    assert!(writer.record(&target, 2, None));
    let saved = writer
        .read_position_after(
            &crate::path_key::normalize(&target),
            writer.watermarks().admitted,
        )
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    assert!(saved.status.is_ok());
    assert_eq!(
        saved.position.as_ref().map(|position| position.page),
        Some(2)
    );
    assert_eq!(app.book_resume_db.as_ref().unwrap().get(&target), Some(2));
    app.load_folder_and_finish_for_test(source.clone());
    app.finish_page_identity_preparation_for_test();
    app.fullscreen_idx = Some(0);
    (source, target, snapshot)
}

pub(crate) fn wait_for_folder_result(app: &mut App, ctx: &egui::Context) -> FolderNavResult {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        app.poll_sidecar_restore(ctx);
        if let Some(result) = app.poll_folder_nav() {
            return result;
        }
        assert!(Instant::now() < deadline, "folder worker did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(crate) fn replace_pdf_preflight(app: &mut App) {
    let Some(HistoryNavigationTransition::Physical(request)) =
        app.top_level_grid_view.history_navigation_transition_mut()
    else {
        panic!("PDF traversal must keep its physical history owner");
    };
    let PhysicalHistoryPhase::Preflighting { preflight, .. } = &mut request.phase else {
        panic!("PDF traversal must reach preflight before adoption");
    };
    *preflight = PhysicalHistoryPreflight::ready_for_test(
        PhysicalHistoryPreflightPayload::PdfPages(pages()),
    );
}

pub(crate) fn finish_reopen(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.top_level_grid_view.open_path_classification().is_some()
        || app.direct_navigation_scan_pending()
        || app
            .top_level_grid_view
            .history_navigation_transition()
            .is_some()
        || app.zip_enumerate_pending.is_some()
        || app.pdf_enumerate_pending.is_some()
        || app.fs_nav_after_pdf_enumerate.is_some()
        || app.sidecar_restore_active()
        || app.fullscreen_idx.is_none()
    {
        app.settle_open_path_classification_for_test();
        app.poll_direct_navigation_scan_for_test(ctx);
        app.poll_history_navigation_transition_for_test(ctx);
        app.poll_zip_enumerate();
        app.poll_pdf_enumerate();
        app.poll_sidecar_restore(ctx);
        app.poll_book_composition_service_for_test(ctx);
        app.poll_book_presentation_permission(ctx);
        assert!(Instant::now() < deadline, "staged traversal did not reopen");
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub(crate) fn book_1053_seed_resume(app: &App, target: &Path, page: Option<usize>) {
    let writer = app.book_resume_writer.as_ref().unwrap();
    if let Some(page) = page {
        assert!(writer.record(target, page, None));
    } else {
        writer
            .clear()
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .unwrap();
    }
    let saved = writer
        .read_position_after(
            &crate::path_key::normalize(target),
            writer.watermarks().admitted,
        )
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    assert!(saved.status.is_ok());
    assert_eq!(saved.position.map(|position| position.page), page);
}

#[test]
fn book_1053_ready_and_pending_zip_pdf_share_first_saved_and_last_landing() {
    for kind in [TargetKind::Zip, TargetKind::ColdPdf, TargetKind::WarmPdf] {
        for pending in [false, true] {
            for (resume, saved, last, expected) in [
                (true, Some(1), false, 1),
                (false, Some(1), false, 0),
                (true, None, false, 0),
                (true, Some(1), true, 2),
                (false, Some(1), true, 2),
            ] {
                let mut app = setup_app();
                let (_, target, _) = configure_fixture(&mut app, kind);
                app.settings.auto_fullscreen_zip_pdf = false;
                app.settings.book_nav_resume = if resume {
                    crate::settings::ResumeMode::Resume
                } else {
                    crate::settings::ResumeMode::FromStart
                };
                // Explicit grid open uses a different policy; it must not decide navigation.
                app.settings.book_open_resume = if resume {
                    crate::settings::ResumeMode::FromStart
                } else {
                    crate::settings::ResumeMode::Resume
                };
                app.settings.reading_history_enabled = true;
                book_1053_seed_resume(&app, &target, saved);
                let ctx = egui::Context::default();
                app.close_fullscreen_for_folder_nav_reopen();
                if matches!(kind, TargetKind::Zip) {
                    app.load_zip_as_folder(target.clone(), StartupListIntent::PageContinuation);
                    assert!(app.zip_enumerate_pending.is_some());
                } else {
                    let _ = app.load_pdf_as_folder_owned(
                        target.clone(),
                        OpenRequestOwner::Navigation,
                        StartupListIntent::PageContinuation,
                    );
                    app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
                        crate::pdf_loader::completed_enumerate_result_handle(&target, Ok(pages()));
                }
                if !pending {
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while app.zip_enumerate_pending.is_some()
                        || app.pdf_enumerate_pending.is_some()
                        || app.sidecar_restore_active()
                    {
                        app.poll_zip_enumerate();
                        app.poll_pdf_enumerate();
                        app.poll_sidecar_restore(&ctx);
                        assert!(
                            Instant::now() < deadline,
                            "ready destination did not settle"
                        );
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    assert_eq!(app.normal_fullscreen_entry_candidate(true), Some(0));
                }
                assert!(app.fullscreen_idx.is_none());
                app.fullscreen_open_events_for_test.clear();
                let reason = if last {
                    app.reopen_fullscreen_after_folder_nav_load_at(
                        &ctx,
                        false,
                        false,
                        HistoryTrigger::UserChosen,
                        ViewerOpenAdoption::ContextContinuation,
                        BookOpenPosition::Last,
                    )
                } else {
                    app.reopen_fullscreen_after_folder_nav_load(
                        &ctx,
                        false,
                        false,
                        HistoryTrigger::UserChosen,
                    )
                };
                assert_eq!(reason, if pending { "enumerate_defer" } else { "done" });
                finish_reopen(&mut app, &ctx);
                assert_eq!(
                    app.fullscreen_idx,
                    Some(expected),
                    "{kind:?}, pending={pending}, resume={resume}, saved={saved:?}, last={last}"
                );
                // No provisional first-page open, and history records the resolved landing.
                assert_single_last_open(&app, &target, expected);
            }
        }
    }
}

#[test]
fn book_1053_ctrl_sibling_list_order_and_script_restore_saved_page() {
    for input in ["ctrl", "sibling", "list-order", "script"] {
        let mut app = setup_app();
        let (_, target, _) = configure_fixture(&mut app, TargetKind::Zip);
        app.settings.auto_fullscreen_zip_pdf = false;
        app.settings.book_nav_resume = crate::settings::ResumeMode::Resume;
        app.settings.book_open_resume = crate::settings::ResumeMode::FromStart;
        let ctx = egui::Context::default();
        match input {
            "ctrl" => app.handle_fullscreen_ctrl_nav_context(&ctx, 0, true, false),
            "sibling" => app.handle_fullscreen_sibling_nav_context(&ctx, 0, true, false),
            "list-order" => app.handle_fullscreen_list_order_nav_context(&ctx, 0, true, false),
            "script" => {
                let (action, rejected, delegated) =
                    app.execute_fullscreen_script_action(&ctx, KeyAction::FsListOrderNext);
                assert!(!rejected && !delegated);
                assert!(action.book_nav.is_some());
                app.handle_fs_navigation_with_book_operation(
                    &ctx,
                    action.close,
                    action.close_to_page_list,
                    action.ctrl_nav,
                    action.book_nav,
                    action.mouse_nav,
                    action.page_nav,
                    action.jump_to,
                    0,
                    None,
                );
            }
            _ => unreachable!(),
        }
        let result = wait_for_folder_result(&mut app, &ctx);
        assert_eq!(result.target.as_ref().unwrap().logical_source(), target);
        app.apply_folder_nav_result(&ctx, result);
        finish_reopen(&mut app, &ctx);
        assert_eq!(app.fullscreen_idx, Some(2), "{input}");
    }
}

pub(crate) fn configure_previous_fixture(
    app: &mut AppTestEnv,
    kind: TargetKind,
) -> (PathBuf, PathBuf, Arc<ListOrderSnapshot>) {
    let (source, target, snapshot) = configure_fixture(app, kind);
    // A frozen list can differ from filename order. Put the destination before
    // the current book so the tested input is the released backward operation.
    let snapshot = Arc::new(ListOrderSnapshot {
        owner: snapshot.owner,
        scope: snapshot.scope,
        entries: snapshot
            .entries
            .iter()
            .rev()
            .cloned()
            .collect::<Vec<_>>()
            .into(),
    });
    app.list_order = Some(snapshot.clone());
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.reading_history_enabled = true;
    assert!(app.reading_history_writer.is_some());
    app.fullscreen_open_events_for_test.clear();
    assert_eq!(app.list_order_position().unwrap().1, 1);
    (source, target, snapshot)
}

pub(crate) fn assert_single_last_open(app: &App, destination: &Path, index: usize) {
    // Inspect the actual open and history boundaries, not just the final index:
    // a provisional first-page open followed by End must fail this assertion.
    assert_eq!(
        app.fullscreen_open_events_for_test.as_slice(),
        &[
            FullscreenOpenTestEvent::Accepted {
                source: Some(destination.to_path_buf()),
                index,
                history_trigger: HistoryTrigger::UserChosen,
            },
            FullscreenOpenTestEvent::ReadingHistory {
                source: Some(destination.to_path_buf()),
                index,
                history_trigger: HistoryTrigger::UserChosen,
            },
        ]
    );
}

fn begin_previous_last(app: &mut App, ctx: &egui::Context) {
    app.handle_fullscreen_list_order_nav_context_with_position(
        ctx,
        0,
        false,
        false,
        None,
        BookOpenPosition::Last,
    );
    let pending = app
        .folder_nav_pending
        .as_ref()
        .expect("backward Last worker");
    assert!(matches!(
        pending.mode,
        FolderNavMode::ListOrder {
            fullscreen: true,
            position: BookOpenPosition::Last,
            ..
        }
    ));
}

fn adopt_previous_last(app: &mut App, ctx: &egui::Context, kind: TargetKind, target: &Path) {
    let result = wait_for_folder_result(app, ctx);
    assert_eq!(result.target.as_ref().unwrap().logical_source(), target);
    assert!(matches!(
        result.mode,
        FolderNavMode::ListOrder {
            position: BookOpenPosition::Last,
            ..
        }
    ));
    app.apply_folder_nav_result(ctx, result);
    app.settle_open_path_classification_for_test();
    if matches!(kind, TargetKind::ColdPdf | TargetKind::WarmPdf) {
        replace_pdf_preflight(app);
    }
    finish_reopen(app, ctx);
}

#[test]
fn book_1040_last_folder_zip_pdf_and_conversion_use_end_endpoint() {
    for kind in [
        TargetKind::Folder,
        TargetKind::Zip,
        TargetKind::ColdPdf,
        TargetKind::WarmPdf,
        TargetKind::CachedArchive,
        TargetKind::AudioAndInnerZip,
    ] {
        for resume in [false, true] {
            for auto_open in [false, true] {
                let mut app = setup_app();
                let (_, target, snapshot) = configure_previous_fixture(&mut app, kind);
                app.settings.auto_fullscreen_zip_pdf = auto_open;
                app.settings.auto_fullscreen_image_folders = auto_open;
                app.settings.book_nav_resume = if resume {
                    crate::settings::ResumeMode::Resume
                } else {
                    crate::settings::ResumeMode::FromStart
                };
                let ctx = egui::Context::default();
                begin_previous_last(&mut app, &ctx);
                adopt_previous_last(&mut app, &ctx, kind, &target);
                let first = app.get_nav_indices()[0];
                let end = app.fullscreen_boundary_jump_target(first, true).unwrap();
                assert_eq!(
                    app.fullscreen_idx,
                    Some(end),
                    "{kind:?}, resume={resume}, auto_open={auto_open}"
                );
                assert_eq!(end, 2, "{kind:?}");
                let destination = if matches!(kind, TargetKind::AudioAndInnerZip) {
                    target.join("inner.zip")
                } else {
                    target
                };
                assert_eq!(app.effective_folder().as_ref(), Some(&destination));
                assert_single_last_open(&app, &destination, end);
                assert!(Arc::ptr_eq(app.list_order.as_ref().unwrap(), &snapshot));
                assert_eq!(app.list_order_position().unwrap().1, 0);
                assert!(app.fs_nav_after_pdf_enumerate.is_none());
            }
        }
    }
}

#[test]
fn book_1040_branch_zip_selects_last_image_volume() {
    let mut app = setup_app();
    let (_, target, snapshot) = configure_previous_fixture(&mut app, TargetKind::BranchZip);
    let ctx = egui::Context::default();
    begin_previous_last(&mut app, &ctx);
    adopt_previous_last(&mut app, &ctx, TargetKind::BranchZip, &target);
    let nav = app.zip_nav.as_ref().unwrap();
    assert_eq!(nav.current(), &["wrapper", "volume10.zip", "only"]);
    let mut return_nav = nav.clone();
    assert!(return_nav.back());
    assert_eq!(return_nav.current(), &["wrapper"]);
    assert!(!return_nav.back());
    let idx = app.fullscreen_idx.unwrap();
    assert!(matches!(
        &app.items[idx],
        GridItem::ZipImage { entry_name, .. }
            if entry_name == "wrapper/volume10.zip/only/003.png"
    ));
    assert_single_last_open(&app, &target, idx);
    assert!(Arc::ptr_eq(app.list_order.as_ref().unwrap(), &snapshot));
    assert_eq!(app.list_order_position().unwrap().1, 0);
}

#[test]
fn book_1040_last_list_order_does_not_coalesce_or_replace_inflight_request() {
    let mut app = setup_app();
    configure_previous_fixture(&mut app, TargetKind::Zip);
    let ctx = egui::Context::default();
    begin_previous_last(&mut app, &ctx);
    let cancel = app.folder_nav_pending.as_ref().unwrap().cancel.clone();
    begin_previous_last(&mut app, &ctx);
    app.handle_fullscreen_list_order_nav_context(&ctx, 0, true, false);
    assert!(Arc::ptr_eq(
        &app.folder_nav_pending.as_ref().unwrap().cancel,
        &cancel
    ));
    assert!(!cancel.load(Ordering::Relaxed));
    assert_eq!(app.pending_folder_nav_steps_for_test(), 0);
    app.cancel_pending_folder_nav();
    assert!(cancel.load(Ordering::Relaxed));
    assert!(app.folder_nav_pending.is_none());
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
    assert_eq!(app.pending_folder_nav_steps_for_test(), 0);
}

#[test]
fn book_1040_last_without_previous_book_keeps_viewer_and_releases_admission() {
    for sibling in [false, true] {
        let mut app = setup_app();
        let (source, _, snapshot) = configure_fixture(&mut app, TargetKind::Folder);
        let ctx = egui::Context::default();
        if sibling {
            app.handle_fullscreen_sibling_nav_context_with_position(
                &ctx,
                0,
                false,
                false,
                BookOpenPosition::Last,
            );
        } else {
            begin_previous_last(&mut app, &ctx);
        }
        let result = wait_for_folder_result(&mut app, &ctx);
        assert!(result.target.is_none());
        assert!(result.mode.book_position().unwrap().is_last());
        app.apply_folder_nav_result(&ctx, result);
        assert_eq!(app.effective_folder(), Some(source));
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(!app.fs_nav_is_locked());
        assert!(!app.fs_navigation_sequence_blocks_new_target());
        assert!(app.folder_nav_pending.is_none());
        assert_eq!(app.pending_folder_nav_steps_for_test(), 0);
        assert!(Arc::ptr_eq(app.list_order.as_ref().unwrap(), &snapshot));
        assert!(app.fs_boundary_hint.is_some());
    }
}

#[test]
fn book_1040_last_conversion_owner_preserves_position_and_retires_it() {
    use crate::ui_dialogs::archive_convert::{
        ArchiveConvertCompletionPolicy, ArchiveConvertPhase, ArchiveConvertState,
    };

    for direct_read in [false, true] {
        let mut app = setup_app();
        let (_, target, _) = configure_previous_fixture(&mut app, TargetKind::CachedArchive);
        let (sender, rx) = std::sync::mpsc::channel();
        app.archive_convert = Some(Box::new(ArchiveConvertState {
            src_path: target,
            input_seq: app.input_seq,
            format: if direct_read {
                crate::archive_converter::ArchiveFormat::Rar
            } else {
                crate::archive_converter::ArchiveFormat::SevenZ
            },
            password: None,
            password_input: String::new(),
            phase: ArchiveConvertPhase::Scanning,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            rx,
            pending_nav: None,
            pending_direct_nav: None,
            allow_direct_read: direct_read,
            completion: ArchiveConvertCompletionPolicy::Navigation(
                crate::app::ViewerContextId::for_test(0),
            ),
            restore_intent: StartupListIntent::PageContinuation,
            pending_sibling_output: None,
            auto_fullscreen: false,
            deferred_fullscreen: None,
            suppress_confirm: !direct_read,
            suppress_confirm_next_time: false,
        }));
        assert!(app.attach_archive_convert_deferred_fullscreen_at(
            false,
            false,
            HistoryTrigger::UserChosen,
            BookOpenPosition::Last,
        ));
        assert_eq!(
            app.archive_convert
                .as_ref()
                .unwrap()
                .deferred_fullscreen
                .as_ref()
                .unwrap()
                .reopen
                .position,
            BookOpenPosition::Last,
        );
        // The accepted close retires the payload in the existing conversion owner;
        // an eventual conversion completion can no longer reopen this request.
        app.finish_fullscreen_navigation_for_true_close();
        assert!(
            app.archive_convert
                .as_ref()
                .unwrap()
                .deferred_fullscreen
                .is_none()
        );
        assert!(!app.archive_convert_deferred_fullscreen_active());
        assert!(!app.fs_nav_is_locked());
        app.settings.book_nav_resume = crate::settings::ResumeMode::Resume;
        assert!(app.attach_archive_convert_deferred_fullscreen(
            false,
            false,
            HistoryTrigger::UserChosen,
        ));
        assert!(matches!(
            app.archive_convert
                .as_ref()
                .unwrap()
                .deferred_fullscreen
                .as_ref()
                .unwrap()
                .reopen
                .position,
            BookOpenPosition::Saved(_),
        ));
        app.clear_archive_convert_deferred_fullscreen();
        assert!(
            app.archive_convert
                .as_ref()
                .unwrap()
                .deferred_fullscreen
                .is_none()
        );
        drop(sender);
    }
}

#[test]
fn book_1040_last_overrides_saved_position_and_preserves_shift() {
    use crate::book_scope::BookScopeKey;
    use crate::spread_shift::{ShiftOperation, SpreadShiftPageRef, SpreadShiftService};

    let mut app = setup_app();
    let (_, target, _) = configure_previous_fixture(&mut app, TargetKind::Folder);
    write_page(&target.join("004.png"));
    app.settings.book_nav_resume = crate::settings::ResumeMode::Resume;
    app.settings.remember_spread_shift_per_book = true;
    // A plain folder's default spread only changes its layout. Per-book shift
    // restore requires the image-folder book classification at adoption time.
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.auto_fullscreen_image_folders = true;
    app.settings.apply_default_spread_to_plain_folders = true;
    app.settings.default_spread_mode = crate::settings::SpreadMode::Ltr;
    let writer = app.book_resume_writer.as_ref().unwrap();
    assert!(writer.record(&target, 0, None));
    let saved = writer
        .read_position_after(
            &crate::path_key::normalize(&target),
            writer.watermarks().admitted,
        )
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    assert!(saved.status.is_ok());
    assert_eq!(
        saved.position.as_ref().map(|position| position.page),
        Some(0)
    );

    let (service, owner) =
        SpreadShiftService::spawn_at(app.tmp.path().join("last-shift"), None).unwrap();
    let scope = BookScopeKey::folder(&target).unwrap();
    let anchor = SpreadShiftPageRef::RelativePath("002.png".into());
    service
        .set_shift(
            scope.clone(),
            anchor.clone(),
            ShiftOperation {
                context_id: app.viewer_context_main(),
                items_generation: app.items_generation,
                operation_sequence: 1,
            },
        )
        .unwrap();
    let saved = service
        .read_after(scope.clone(), service.watermarks().admitted)
        .recv_timeout(Duration::from_secs(10))
        .unwrap();
    assert!(saved.status.is_ok());
    assert_eq!(saved.row, Some(anchor));
    app.spread_shift_service = Some(service);

    let ctx = egui::Context::default();
    begin_previous_last(&mut app, &ctx);
    adopt_previous_last(&mut app, &ctx, TargetKind::Folder, &target);
    // D10 permits hydration's saved-position read. The landing ignores that
    // page while keeping the independently restored per-book shift.
    assert!(app.page_order_locked_for_current_view());
    assert_eq!(app.current_spread_shift_scope().as_ref(), Some(&scope));
    assert_eq!(app.spread_mode, crate::settings::SpreadMode::Ltr);
    assert_eq!(app.fullscreen_idx, Some(3));
    assert_eq!(app.spread_shift.scope.as_ref(), Some(&scope));
    assert_eq!(app.spread_shift_anchor_idx(), Some(1));
    assert_single_last_open(&app, &target, 3);
    owner.shutdown_and_join();
}

fn traverse(
    kind: TargetKind,
    list_order: bool,
    auto_open: bool,
    resume: bool,
) -> (usize, Vec<String>) {
    let mut app = setup_app();
    let (source, target, snapshot) = configure_fixture(&mut app, kind);
    app.settings.auto_fullscreen_zip_pdf = auto_open;
    app.settings.auto_fullscreen_image_folders = auto_open;
    app.settings.book_nav_resume = if resume {
        crate::settings::ResumeMode::Resume
    } else {
        crate::settings::ResumeMode::FromStart
    };
    app.settings.book_open_resume = if resume {
        crate::settings::ResumeMode::FromStart
    } else {
        crate::settings::ResumeMode::Resume
    };
    let ctx = egui::Context::default();
    if list_order {
        app.handle_fullscreen_list_order_nav_context(&ctx, 0, true, false);
    } else {
        app.handle_fullscreen_ctrl_nav_context(&ctx, 0, true, false);
    }
    assert!(app.folder_nav_pending.is_some(), "{kind:?}");
    let result = wait_for_folder_result(&mut app, &ctx);
    assert_eq!(result.target.as_ref().unwrap().logical_source(), target);
    assert_eq!(
        matches!(result.mode, FolderNavMode::ListOrder { .. }),
        list_order
    );
    app.apply_folder_nav_result(&ctx, result);
    app.settle_open_path_classification_for_test();
    if matches!(
        kind,
        TargetKind::Zip | TargetKind::ColdPdf | TargetKind::WarmPdf | TargetKind::CachedArchive
    ) {
        let Some(HistoryNavigationTransition::Physical(request)) =
            app.top_level_grid_view.history_navigation_transition()
        else {
            panic!("virtual traversal bypassed the physical history owner: {kind:?}");
        };
        let continuation = request.dfs_continuation.as_ref().unwrap();
        assert!(continuation.fullscreen);
        assert_eq!(
            matches!(continuation.mode, FolderNavMode::ListOrder { .. }),
            list_order
        );
        assert_eq!(
            app.effective_folder().as_ref(),
            Some(&source),
            "source remains visible until preflight adopts"
        );
        if matches!(kind, TargetKind::ColdPdf | TargetKind::WarmPdf) {
            replace_pdf_preflight(&mut app);
        }
    }
    finish_reopen(&mut app, &ctx);
    let destination = if matches!(kind, TargetKind::AudioAndInnerZip) {
        target.join("inner.zip")
    } else {
        target.clone()
    };
    assert_eq!(app.effective_folder().as_ref(), Some(&destination));
    assert!(Arc::ptr_eq(app.list_order.as_ref().unwrap(), &snapshot));
    assert_eq!(app.list_order_position().unwrap().1, 1);
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
    let index = app.fullscreen_idx.unwrap();
    let names = app
        .items
        .iter()
        .map(|item| item.name().into_owned())
        .collect();
    (index, names)
}

#[test]
fn list_order_virtual_staged_zip_pdf_and_folder_reopen_match_existing_fullscreen_navigation() {
    for kind in [
        TargetKind::Zip,
        TargetKind::ColdPdf,
        TargetKind::WarmPdf,
        TargetKind::Folder,
    ] {
        for auto_open in [false, true] {
            for resume in [false, true] {
                let expected = traverse(kind, false, auto_open, resume);
                let actual = traverse(kind, true, auto_open, resume);
                assert_eq!(
                    actual, expected,
                    "{kind:?}, auto_open={auto_open}, resume={resume}"
                );
            }
        }
    }
}

#[test]
fn list_order_virtual_folder_audio_and_inner_zip_keeps_parent_row_position() {
    let expected = traverse(TargetKind::AudioAndInnerZip, false, false, false);
    let actual = traverse(TargetKind::AudioAndInnerZip, true, false, false);
    assert_eq!(actual, expected);
}

#[test]
fn list_order_virtual_converted_archive_cache_reopen_matches_existing_fullscreen_navigation() {
    let expected = traverse(TargetKind::CachedArchive, false, false, false);
    let actual = traverse(TargetKind::CachedArchive, true, false, false);
    assert_eq!(actual, expected);
}

#[test]
fn list_order_virtual_pending_pdf_reopen_captures_navigation_resume_and_not_open_resume() {
    for warm in [false, true] {
        for resume in [false, true] {
            let mut app = setup_app();
            let kind = if warm {
                TargetKind::WarmPdf
            } else {
                TargetKind::ColdPdf
            };
            let (_, target, snapshot) = configure_fixture(&mut app, kind);
            app.settings.book_nav_resume = if resume {
                crate::settings::ResumeMode::Resume
            } else {
                crate::settings::ResumeMode::FromStart
            };
            app.settings.book_open_resume = if resume {
                crate::settings::ResumeMode::FromStart
            } else {
                crate::settings::ResumeMode::Resume
            };
            let ctx = egui::Context::default();
            let _ = app.load_pdf_as_folder_owned(
                target.clone(),
                OpenRequestOwner::Navigation,
                StartupListIntent::PageContinuation,
            );
            assert!(
                matches!(
                    app.pdf_enumerate_pending
                        .as_deref()
                        .map(|pending| &pending.5),
                    Some(PdfOpenPhase::CommittedVerification { .. })
                ) == warm
            );
            assert_eq!(
                app.reopen_fullscreen_after_folder_nav_load(
                    &ctx,
                    false,
                    false,
                    HistoryTrigger::UserChosen
                ),
                "enumerate_defer"
            );
            let deferred = app.fs_nav_after_pdf_enumerate.as_ref().unwrap();
            assert_eq!(deferred.position.resumes(), resume);
            assert!(!deferred.from_explicit_open);
            assert!(!deferred.preserve_after_password_prompt);
            app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
                crate::pdf_loader::completed_enumerate_result_handle(&target, Ok(pages()));
            app.poll_pdf_enumerate();
            finish_reopen(&mut app, &ctx);
            assert_eq!(app.fullscreen_idx, Some(if resume { 2 } else { 0 }));
            assert!(Arc::ptr_eq(app.list_order.as_ref().unwrap(), &snapshot));
            assert_eq!(app.list_order_position().unwrap().1, 1);
        }
    }
}

#[test]
fn list_order_virtual_pending_zip_reopen_captures_navigation_resume_and_restores_page() {
    for resume in [false, true] {
        let mut app = setup_app();
        let (_, target, snapshot) = configure_fixture(&mut app, TargetKind::Zip);
        app.settings.book_nav_resume = if resume {
            crate::settings::ResumeMode::Resume
        } else {
            crate::settings::ResumeMode::FromStart
        };
        app.settings.book_open_resume = if resume {
            crate::settings::ResumeMode::FromStart
        } else {
            crate::settings::ResumeMode::Resume
        };
        let ctx = egui::Context::default();
        app.load_zip_as_folder(target, StartupListIntent::PageContinuation);
        assert!(app.zip_enumerate_pending.is_some());
        assert_eq!(
            app.reopen_fullscreen_after_folder_nav_load(
                &ctx,
                false,
                false,
                HistoryTrigger::UserChosen
            ),
            "enumerate_defer"
        );
        let deferred = app.fs_nav_after_pdf_enumerate.as_ref().unwrap();
        assert_eq!(deferred.position.resumes(), resume);
        assert!(!deferred.from_explicit_open);
        assert!(!deferred.preserve_after_password_prompt);
        finish_reopen(&mut app, &ctx);
        assert_eq!(app.fullscreen_idx, Some(if resume { 2 } else { 0 }));
        assert!(Arc::ptr_eq(app.list_order.as_ref().unwrap(), &snapshot));
        assert_eq!(app.list_order_position().unwrap().1, 1);
    }
}
