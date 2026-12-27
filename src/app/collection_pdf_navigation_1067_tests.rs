//! Handler/adoption regressions. Only PDF and EPUB worker replies are controlled;
//! Collection actor, preflight, adoption, hydration and navigation terminals are real.
use super::tests::{prepare_snapshot, recv, start_ready_app};
use super::*;
use crate::app::{DeferredFsReopen, DetachedSource, ViewerNavigationScope, ViewerPresentation};
use crate::grid_item::GridItem;
use crate::ui_dialogs::epub_convert::{EpubConvertExit, EpubConvertPhase};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Common,
    Legacy,
    Typed,
    CollectionRoot,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Document {
    Pdf,
    CachedEpub,
    ConvertEpub,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Exit {
    Open,
    Cancel,
    ConversionError,
    EnumerateError,
    TrueClose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SavedHydrationExit {
    Open,
    TrueClose,
    Replacement,
    QueuedCollection,
}

#[derive(Clone, Copy)]
struct SavedHydration {
    stale: Option<usize>,
    exit: SavedHydrationExit,
}

#[derive(Debug, PartialEq)]
struct ViewerSnapshot {
    folder: Option<std::path::PathBuf>,
    items: Vec<GridItem>,
    generation: u64,
    selected: Option<usize>,
    fullscreen: Option<usize>,
    lock: Option<u64>,
}

fn viewer_snapshot(app: &mut App) -> ViewerSnapshot {
    ViewerSnapshot {
        folder: app.current_folder.clone(),
        items: app.items.clone(),
        generation: app.items_generation,
        selected: app.selected,
        fullscreen: app.fullscreen_idx,
        lock: app.fs_nav_locked_gen,
    }
}

fn assert_saved_hydration(
    app: &mut App,
    ctx: &egui::Context,
    path: &std::path::Path,
    texture: egui::TextureId,
    saved: SavedHydration,
    main_before: &ViewerSnapshot,
) {
    let key = crate::book_resume_key::BookResumeKey::legacy(path);
    assert!(app.sidecar_restore_active());
    assert!(app.fenced_book_resume_key(&key).is_none());
    let state = app.sidecar_restore.as_ref().unwrap();
    assert!(state.folder_navigation_adoption_pending(app.projected_viewer_context_id()));
    let deferred = state
        .deferred_reopen_for_test()
        .expect("the complete reopen must belong to hydration");
    assert!(matches!(
        deferred.position,
        crate::app::BookOpenPosition::Saved(crate::app::BookResumeRead::AwaitingFence)
    ));
    assert_eq!(deferred.history_trigger, HistoryTrigger::UserChosen);
    assert_eq!(
        deferred.viewer_adoption,
        crate::app::ViewerOpenAdoption::ContextContinuation
    );
    assert!(!deferred.from_explicit_open);
    assert!(!deferred.preserve_after_password_prompt);
    assert_eq!(
        deferred.resume_slideshow,
        saved.exit == SavedHydrationExit::QueuedCollection
    );
    if saved.exit == SavedHydrationExit::QueuedCollection {
        assert_eq!(
            deferred.target,
            crate::app::DeferredFsTarget::CollectionNavigation(
                crate::app::CollectionArchiveNavigationContinuation {
                    steps: 1,
                    fullscreen: true,
                    resume_slideshow: true,
                    native_toast: true,
                },
            )
        );
    } else {
        assert_eq!(
            deferred.target,
            crate::app::DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation)
        );
    }
    assert!(app.fullscreen_idx.is_none());
    assert!(app.fullscreen_open_events_for_test.is_empty());
    assert_eq!(app.book_resume_db.as_ref().unwrap().get(path), saved.stale);
    assert_wait(app, ctx, texture, "saved_hydration_fence");
    let main = app.viewer_context_main();
    assert_eq!(
        &app.with_viewer_context(main, viewer_snapshot).unwrap(),
        main_before
    );
}

fn service_navigation(app: &mut App, ctx: &egui::Context) {
    app.poll_collection_ui(ctx);
    app.poll_collection_navigation(ctx);
    app.poll_open_path_classification(ctx);
    app.poll_collection_history_transition(ctx);
}

fn conversion_frame(app: &mut App, ctx: &egui::Context) {
    ctx.run_pass(Default::default(), |ctx| app.show_epub_convert_dialog(ctx))
        .drop_without_applying_deltas();
}

fn assert_wait(app: &mut App, ctx: &egui::Context, texture: egui::TextureId, stage: &str) {
    assert!(
        app.fs_nav_is_locked(),
        "{stage}: navigation lock was released"
    );
    assert_eq!(
        app.fs_holdover_tex.as_deref().unwrap().primary_texture_id(),
        texture
    );
    assert!(
        app.fs_nav_deferred_reopen_wait_active(),
        "{stage}: reopen owner is missing"
    );
    app.poll_fs_nav_lock(ctx);
    assert!(app.fs_nav_is_locked());
    assert_eq!(
        app.fs_holdover_tex.as_deref().unwrap().primary_texture_id(),
        texture
    );
    // Exercise the actual child keep-alive callback whenever adoption closed the old page.
    if app.fullscreen_idx.is_none() {
        app.assert_navigation_hydration_viewport_for_test(ctx);
    }
}

fn drive(
    app: &mut App,
    ctx: &egui::Context,
    path: &std::path::Path,
    pool: &crate::pdf_loader::TestPdfEnumeratePool,
    route: Route,
    document: Document,
    slideshow: bool,
    exit: Exit,
    saved: Option<SavedHydration>,
) {
    let index = 0;
    app.selected = Some(index);
    app.fullscreen_idx = Some(index);
    app.fs_viewport_output = app.shown_viewport_fixture_output(app.viewer_presentation);
    let texture = crate::app::source_texture_test_support::seed(app, ctx, index);
    app.record_page_dims_for_spread(index, (400, 600));
    if saved.is_some() {
        // The seeded source is an already displayed page, not an initial loading
        // shell. Use the existing render notification before testing replacement.
        app.mark_active_detached_viewport_rendered(ctx);
    }
    let main_before = saved.map(|_| {
        let main = app.viewer_context_main();
        app.with_viewer_context(main, viewer_snapshot).unwrap()
    });
    let saved_release = saved.map(|saved| {
        let writer = app.book_resume_writer.as_ref().unwrap();
        if let Some(page) = saved.stale {
            assert!(writer.record(path, page, None));
        }
        let prior = writer
            .read_position_after(
                &crate::path_key::normalize(path),
                writer.watermarks().admitted,
            )
            .recv_timeout(Duration::from_secs(10))
            .unwrap();
        assert!(prior.status.is_ok());
        assert_eq!(prior.position.map(|position| position.page), saved.stale);
        let release = writer.pause_for_test();
        let item = GridItem::PdfPage {
            pdf_path: path.to_owned(),
            page_num: 2,
            content_type: None,
        };
        assert!(writer.record_identity(
            path,
            2,
            None,
            crate::book_resume_db::PageIdentity::for_item(&item, None)
        ));
        assert!(writer.watermarks().completed_through < writer.watermarks().admitted);
        release
    });
    app.fullscreen_open_events_for_test.clear();
    let queued = saved.is_some_and(|saved| saved.exit == SavedHydrationExit::QueuedCollection);
    if slideshow {
        app.slideshow_playing = true;
        app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::NextFolder;
        assert!(app.start_collection_slideshow_navigation(ctx, index));
    } else {
        assert!(app.start_collection_outer_fullscreen_navigation(ctx, index, true, queued, queued));
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    // Preserve the real worker boundary so both native owners can be selected without
    // duplicating the handler's commit logic. CollectionRoot naturally has no main owner.
    let (mut request, watch, prepared, target_kind, cancel, receiver) = loop {
        assert!(
            Instant::now() < deadline,
            "Collection preflight did not start"
        );
        let mut pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .unwrap();
        if queued && matches!(pending, CollectionNavigationPending::Preflighting { .. }) {
            app.top_level_grid_view
                .set_collection_navigation_pending(Some(pending));
            assert!(app.start_collection_outer_fullscreen_navigation(ctx, index, true, true, true));
            pending = app
                .top_level_grid_view
                .take_collection_navigation_pending()
                .unwrap();
        }
        if let CollectionNavigationPending::Preflighting {
            request,
            watch,
            prepared,
            target_kind,
            cancel,
            receiver,
        } = pending
        {
            break (request, watch, prepared, target_kind, cancel, receiver);
        }
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        service_navigation(app, ctx);
        std::thread::yield_now();
    };
    if route == Route::Legacy {
        assert!(request.navigation.take().is_some());
    } else {
        assert_eq!(request.navigation.is_some(), route != Route::CollectionRoot);
    }
    if document != Document::ConvertEpub {
        // While the preflight enumerate reply is held, the source still owns display.
        for _ in 0..2 {
            assert!(app.fs_nav_is_locked());
            assert_eq!(
                app.fs_holdover_tex.as_deref().unwrap().primary_texture_id(),
                texture
            );
            app.poll_fs_nav_lock(ctx);
        }
        pool.take().complete(3);
    }
    let ready = receiver
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ready.target.source_path, path);
    assert!(matches!(
        (&ready.payload, document),
        (
            CollectionNavigationPreflightPayload::PdfPages(..),
            Document::Pdf | Document::CachedEpub
        ) | (
            CollectionNavigationPreflightPayload::PdfOpenFailure(
                crate::app::PdfOpenFailure::NotConverted
            ),
            Document::ConvertEpub
        )
    ));
    let (sender, receiver) = std::sync::mpsc::channel();
    sender.send(Ok(Some(ready))).unwrap();
    app.top_level_grid_view
        .set_collection_navigation_pending(Some(CollectionNavigationPending::Preflighting {
            request,
            watch,
            prepared,
            target_kind,
            cancel,
            receiver,
        }));
    service_navigation(app, ctx);

    let mut published_pin = None;
    if document == Document::ConvertEpub {
        while app.epub_convert.is_none() {
            assert!(
                Instant::now() < deadline,
                "EPUB confirmation owner did not arrive"
            );
            service_navigation(app, ctx);
            std::thread::yield_now();
        }
        let inspect = app
            .epub_convert
            .as_mut()
            .unwrap()
            .fake_inspected_sender_for_test();
        inspect();
        conversion_frame(app, ctx);
        assert!(matches!(
            app.epub_convert.as_ref().unwrap().phase,
            EpubConvertPhase::Confirm(_)
        ));
        assert_eq!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_some(),
            route == Route::Typed
        );
        if route == Route::Typed {
            // Before adoption, the typed physical request owns the lock. Its PDF reopen
            // is installed later; the direct route already owns deferred_fullscreen.
            assert!(
                app.epub_convert
                    .as_ref()
                    .unwrap()
                    .deferred_fullscreen
                    .is_none()
            );
            assert!(app.fs_nav_is_locked());
        } else {
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            assert!(!app.archive_convert_deferred_fullscreen_active());
            assert!(std::ptr::eq(
                app.conversion_deferred_fullscreen_reopen().unwrap(),
                app.epub_convert
                    .as_ref()
                    .unwrap()
                    .deferred_fullscreen
                    .as_ref()
                    .unwrap(),
            ));
            assert!(app.projected_viewer_session_open());
            assert!(
                app.epub_convert
                    .as_ref()
                    .unwrap()
                    .deferred_fullscreen
                    .is_some()
            );
            for _ in 0..2 {
                assert_wait(app, ctx, texture, "conversion_confirmation");
            }
        }
        if matches!(exit, Exit::Cancel | Exit::ConversionError) {
            if exit == Exit::ConversionError {
                let send = app
                    .epub_convert
                    .as_mut()
                    .unwrap()
                    .fake_error_sender_for_test();
                send();
                conversion_frame(app, ctx);
                assert!(matches!(
                    app.epub_convert.as_ref().unwrap().phase,
                    EpubConvertPhase::Error(_)
                ));
                // The error dialog remains modal until its ordinary close terminal.
                assert!(app.fs_nav_is_locked());
                if route != Route::Typed {
                    assert_wait(app, ctx, texture, "conversion_error");
                }
            }
            app.finish_epub_convert(EpubConvertExit::Abort);
            assert!(app.conversion_deferred_fullscreen_reopen().is_none());
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            assert!(!app.fs_navigation_sequence_blocks_new_target());
            // No synthetic reset: a subsequent real handler must accept the next book.
            app.fullscreen_idx = Some(0);
            assert!(app.start_collection_outer_fullscreen_navigation(ctx, 0, true, false, false));
            app.cancel_collection_navigation_intent();
            return;
        }
        published_pin = Some(crate::pdf_loader::pin_epub_with_direction_for_test(
            path,
            1067,
            64,
            crate::pdf_loader::PdfReadingDirection::L2R,
        ));
        let send = app
            .epub_convert
            .as_mut()
            .unwrap()
            .fake_published_sender_for_test();
        send();
        conversion_frame(app, ctx);
        assert!(app.epub_convert.is_none());
        assert!(app.conversion_deferred_fullscreen_reopen().is_none());
        if route != Route::Typed {
            assert!(app.pdf_enumerate_pending.is_some());
            assert!(app.fs_nav_after_pdf_enumerate.is_some());
            assert!(
                app.fs_nav_is_locked(),
                "conversion completion must preserve the lock before polling enumeration"
            );
            for _ in 0..2 {
                app.poll_pdf_enumerate();
                assert!(
                    app.pdf_enumerate_pending.is_some(),
                    "the held PDF worker reply must remain pending after polling"
                );
                assert!(app.fs_nav_after_pdf_enumerate.is_some());
                assert_wait(app, ctx, texture, "post_conversion_enumeration");
            }
        }
        let job = pool.take();
        match exit {
            Exit::EnumerateError => job.fail(crate::pdf_loader::PdfReadError::Other(Arc::new(
                std::io::Error::other("section1067 enumeration failure"),
            ))),
            _ => job.complete(3),
        }
        if exit == Exit::EnumerateError {
            while app.pdf_enumerate_pending.is_some() {
                assert!(Instant::now() < deadline);
                app.poll_pdf_enumerate();
                std::thread::yield_now();
            }
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            assert!(!app.fs_navigation_sequence_blocks_new_target());
            // The failed book has no visible page; its Collection location still
            // admits an ordinary next-book request from the grid.
            assert!(app.start_collection_outer_grid_navigation(ctx, true));
            app.cancel_collection_navigation_intent();
            return;
        }
        // Typed preflight installs completed pages; direct completion adopts via enumerate.
        while !app.sidecar_restore_active() {
            assert!(
                Instant::now() < deadline,
                "converted PDF adoption did not arrive"
            );
            service_navigation(app, ctx);
            app.poll_pdf_enumerate();
            std::thread::yield_now();
        }
    }
    assert!(app.sidecar_restore_active());
    if let Some(saved) = saved {
        let main_before = main_before.as_ref().unwrap();
        for _ in 0..3 {
            app.poll_sidecar_restore(ctx);
            app.poll_book_composition_service_for_test(ctx);
            app.poll_book_presentation_permission(ctx);
            assert_saved_hydration(app, ctx, path, texture, saved, main_before);
        }
        match saved.exit {
            SavedHydrationExit::TrueClose => {
                app.finish_fullscreen_navigation_for_true_close();
                assert!(
                    app.sidecar_restore
                        .as_ref()
                        .unwrap()
                        .deferred_reopen_for_test()
                        .is_none()
                );
            }
            SavedHydrationExit::Replacement => {
                // Model the accepted replacement at the shared listing installer.
                // A fresh UI open is modal-blocked during hydration; this exercises
                // an already accepted producer replacing the generation instead.
                let replacement = path.parent().unwrap().join("03-next/page.png");
                app.install_new_items(vec![GridItem::Image(replacement)], vec![None]);
                app.poll_sidecar_restore(ctx);
                app.poll_fs_nav_lock(ctx);
            }
            SavedHydrationExit::Open | SavedHydrationExit::QueuedCollection => {}
        }
        if matches!(
            saved.exit,
            SavedHydrationExit::TrueClose | SavedHydrationExit::Replacement
        ) {
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            assert!(app.fullscreen_open_events_for_test.is_empty());
        }
        saved_release.unwrap().send(()).unwrap();
        let terminal = matches!(
            saved.exit,
            SavedHydrationExit::TrueClose | SavedHydrationExit::Replacement
        );
        while app.sidecar_restore_active()
            || (!terminal
                && (app.book_composition.is_pending()
                    || app.book_composition_permission.pending()
                    || app.fullscreen_idx.is_none()))
        {
            assert!(
                Instant::now() < deadline,
                "saved Collection hydration did not finish"
            );
            app.poll_sidecar_restore(ctx);
            app.poll_book_composition_service_for_test(ctx);
            app.poll_book_presentation_permission(ctx);
            std::thread::yield_now();
        }
        assert_eq!(
            &app.with_viewer_context(app.viewer_context_main(), viewer_snapshot)
                .unwrap(),
            main_before
        );
        if terminal {
            assert!(app.fullscreen_idx.is_none());
            assert!(app.fullscreen_open_events_for_test.is_empty());
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            return;
        }
        assert_eq!(app.fullscreen_idx, Some(2));
        assert_eq!(app.slideshow_playing, queued);
        let opened = app
            .fullscreen_open_events_for_test
            .iter()
            .filter_map(|event| match event {
                crate::app::FullscreenOpenTestEvent::Accepted { index, .. } => Some(*index),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(opened, vec![2]);
        if queued {
            assert!(matches!(
                app.top_level_grid_view
                    .collection_navigation_pending_for_test(),
                Some(CollectionNavigationPending::AwaitingOuterContinuation {
                    steps: 1,
                    fullscreen: true,
                    resume_slideshow: true,
                    native_toast: true,
                })
            ));
        }
        assert!(app.fs_nav_is_locked());
        app.cancel_fs_page_load(2);
        crate::app::source_texture_test_support::seed(app, ctx, 2);
        app.record_page_dims_for_spread(2, (400, 600));
        app.poll_fs_nav_lock(ctx);
        if app.fs_navigation_sequence_blocks_new_target() {
            assert!(app.fs_nav_holdover_for_draw().is_none());
            app.observe_fs_navigation_pages_for_test(&[2]);
        }
        assert!(!app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_none());
        return;
    }
    assert!(
        app.fs_nav_is_locked(),
        "adoption must not release the PDF owner's lock"
    );
    if app.fullscreen_idx.is_none() {
        for _ in 0..2 {
            assert_wait(app, ctx, texture, "adopted_hydration");
        }
    }
    if exit == Exit::TrueClose {
        app.close_fullscreen_to_completion(ctx).unwrap();
        assert!(!app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_none());
        assert!(!app.fs_nav_deferred_reopen_wait_active());
    }
    while app.sidecar_restore_active() || (exit != Exit::TrueClose && app.fullscreen_idx.is_none())
    {
        assert!(Instant::now() < deadline, "PDF hydration did not complete");
        app.poll_sidecar_restore(ctx);
        app.poll_book_composition_service_for_test(ctx);
        std::thread::yield_now();
    }
    if exit == Exit::TrueClose {
        assert!(app.fullscreen_idx.is_none());
        return;
    }
    assert_eq!(app.fullscreen_idx, Some(0));
    assert!(
        matches!(&app.items[0], GridItem::PdfPage { pdf_path, page_num: 0, .. } if pdf_path == path)
    );
    assert_eq!(app.slideshow_playing, slideshow);
    // Typed finish runs after first-display consumes the slot. It must also preserve
    // the old unit until the next PDF actually has a displayable rendition.
    assert!(app.fs_nav_is_locked());
    assert_eq!(
        app.fs_holdover_tex.as_deref().unwrap().primary_texture_id(),
        texture
    );
    app.cancel_fs_page_load(0);
    crate::app::source_texture_test_support::seed(app, ctx, 0);
    app.record_page_dims_for_spread(0, (400, 600));
    app.poll_fs_nav_lock(ctx);
    if app.fs_navigation_sequence_blocks_new_target() {
        assert!(app.fs_nav_holdover_for_draw().is_none());
        app.observe_fs_navigation_pages_for_test(&[0]);
    }
    assert!(!app.fs_nav_is_locked());
    assert!(app.fs_holdover_tex.is_none());
    assert!(!app.fs_nav_deferred_reopen_wait_active());
    drop(published_pin);
}

fn case(route: Route, document: Document, slideshow: bool, exit: Exit) {
    case_with_saved(route, document, slideshow, exit, None);
}

fn case_with_saved(
    route: Route,
    document: Document,
    slideshow: bool,
    exit: Exit,
    saved: Option<SavedHydration>,
) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let first = temp.path().join("01-first.png");
            image::RgbaImage::new(2, 3).save(&first).unwrap();
            let second = temp.path().join(if document == Document::Pdf {
                "02-book.pdf"
            } else {
                "02-book.epub"
            });
            std::fs::write(&second, b"%PDF-1.4\n").unwrap();
            let third = temp.path().join("03-next");
            std::fs::create_dir(&third).unwrap();
            image::RgbaImage::new(2, 3)
                .save(third.join("page.png"))
                .unwrap();
            let read_path = if document == Document::Pdf {
                second.clone()
            } else {
                second.with_extension("generated.pdf")
            };
            let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&read_path);
            let _pin = (document == Document::CachedEpub).then(|| {
                crate::pdf_loader::pin_epub_with_direction_for_test(
                    &second,
                    10670,
                    64,
                    crate::pdf_loader::PdfReadingDirection::L2R,
                )
            });
            let failure = (document == Document::ConvertEpub).then(|| {
                crate::pdf_loader::fail_epub_once_for_test(
                    &second,
                    crate::pdf_loader::PdfReadError::NotConverted,
                )
            });
            let (mut env, client) = start_ready_app(&temp.path().join("collection.db"));
            let app = &mut env.app;
            app.indexer_init.mark_unavailable_if_not_ready();
            app.active_quick_folder_slot = None;
            app.settings.detached_viewer_enabled = false;
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.auto_fullscreen_zip_pdf = false;
            app.settings.book_nav_resume = if saved.is_some() {
                crate::settings::ResumeMode::Resume
            } else {
                crate::settings::ResumeMode::FromStart
            };
            if saved.is_some() {
                app.settings.default_spread_mode = crate::settings::SpreadMode::Single;
                app.settings.default_reading_flow = crate::settings::ReadingFlow::Paged;
                app.spread_mode = crate::settings::SpreadMode::Single;
            }
            app.settings.follow_document_reading_direction = true;
            app.settings.sidecar_backup_enabled = true;
            app.settings.tag_sidecar_backup_enabled = false;
            app.settings.page_turn_animation_enabled = false;
            app.settings.epub_file_handling = crate::settings::EpubFileHandling::Ask;
            let created = recv(client.create_collection("section1067".into()).unwrap());
            let added = recv(
                client
                    .add_batch(
                        created.collection_id(),
                        created.revision(),
                        vec![
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &first,
                                CollectionResolvedKind::Image,
                            )
                            .unwrap(),
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &second,
                                CollectionResolvedKind::Pdf,
                            )
                            .unwrap(),
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &third,
                                CollectionResolvedKind::Folder,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap(),
            );
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app.collection_catalog_contains(added.snapshot.collection_id()) {
                assert!(Instant::now() < deadline);
                app.poll_collection_ui(&ctx);
                std::thread::yield_now();
            }
            let prepared = prepare_snapshot(&added.snapshot);
            let install = |owner: &mut App| {
                owner.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity {
                        collection_id: prepared.collection_id,
                    }),
                    None,
                );
                owner.apply_collection_grid_prepared(Arc::clone(&prepared), None);
                owner.finish_page_identity_preparation_for_test();
                owner.viewer_presentation = ViewerPresentation::Fullscreen;
            };
            install(app);
            let sibling = app.push_window_context_for_test(&ctx, 106701, |owner| {
                owner.current_folder =
                    Some(std::path::PathBuf::from("C:/fixture/section1067-sibling"));
                owner.items = vec![GridItem::Image(std::path::PathBuf::from(
                    "C:/fixture/sibling.png",
                ))];
                owner.selected = Some(0);
                owner.fullscreen_idx = Some(0);
                owner.fs_nav_locked_gen = Some(owner.items_generation);
            });
            let snapshot = |owner: &mut App| {
                (
                    owner.current_folder.clone(),
                    owner.items.clone(),
                    owner.items_generation,
                    owner.selected,
                    owner.fullscreen_idx,
                    owner.fs_nav_locked_gen,
                )
            };
            let before = app.with_viewer_context(sibling, snapshot).unwrap();
            let binding = app.viewer_context_window_binding_probe(106701);
            if route == Route::CollectionRoot {
                app.settings.detached_viewer_enabled = true;
                let main = snapshot(app);
                let active = app.build_active_context_for_test(
                    Some(106702),
                    DetachedSource::Book,
                    |owner| {
                        install(owner);
                        owner.navigation_scope = ViewerNavigationScope::CollectionRoot;
                        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                        owner.detached_viewer_independent_active = true;
                    },
                );
                app.with_viewer_context(active, |owner| {
                    assert!(!owner.main_folder_history_available());
                    drive(
                        owner, &ctx, &second, &pool, route, document, slideshow, exit, saved,
                    );
                    assert_eq!(owner.projected_viewer_context_id(), active);
                    assert_eq!(owner.active_detached_window_id(), Some(106702));
                    assert!(!owner.active_detached_window_is_closing());
                })
                .unwrap();
                assert_eq!(snapshot(app), main);
            } else {
                drive(
                    app, &ctx, &second, &pool, route, document, slideshow, exit, saved,
                );
            }
            assert_eq!(app.with_viewer_context(sibling, snapshot).unwrap(), before);
            assert_eq!(app.viewer_context_window_binding_probe(106701), binding);
            drop(failure);
            app.shutdown_collection_runtime_for_exit();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn section1067_common_pdf_outer_fullscreen_keeps_holdover() {
    case(Route::Common, Document::Pdf, false, Exit::Open);
}

#[test]
fn section1067_common_pdf_slideshow_keeps_holdover() {
    case(Route::Common, Document::Pdf, true, Exit::Open);
}

#[test]
fn section1067_legacy_pdf_outer_fullscreen_keeps_holdover() {
    case(Route::Legacy, Document::Pdf, false, Exit::Open);
}

#[test]
fn section1067_legacy_pdf_slideshow_keeps_holdover() {
    case(Route::Legacy, Document::Pdf, true, Exit::Open);
}

#[test]
fn section1067_cached_epub_common_and_legacy_keep_holdover() {
    for route in [Route::Common, Route::Legacy] {
        for slideshow in [false, true] {
            case(route, Document::CachedEpub, slideshow, Exit::Open);
        }
    }
}

#[test]
fn section1067_typed_epub_outer_fullscreen_keeps_holdover_after_hydration() {
    case(Route::Typed, Document::ConvertEpub, false, Exit::Open);
}

#[test]
fn section1067_typed_epub_slideshow_keeps_holdover_after_hydration() {
    case(Route::Typed, Document::ConvertEpub, true, Exit::Open);
}

#[test]
fn section1067_legacy_epub_conversion_transfers_reopen_to_enumeration() {
    for slideshow in [false, true] {
        case(Route::Legacy, Document::ConvertEpub, slideshow, Exit::Open);
    }
}

#[test]
fn section1067_epub_cancel_and_error_close_release_lock() {
    for route in [Route::Typed, Route::Legacy] {
        for slideshow in [false, true] {
            for exit in [Exit::Cancel, Exit::ConversionError] {
                case(route, Document::ConvertEpub, slideshow, exit);
            }
        }
    }
}

#[test]
fn section1067_legacy_epub_enumerate_failure_releases_lock() {
    for slideshow in [false, true] {
        case(
            Route::Legacy,
            Document::ConvertEpub,
            slideshow,
            Exit::EnumerateError,
        );
    }
}

#[test]
fn section1067_pdf_true_close_consumes_reopen() {
    for route in [Route::Common, Route::Legacy] {
        case(route, Document::Pdf, false, Exit::TrueClose);
    }
}

#[test]
fn section1067_collection_root_pdf_uses_legacy_owner_and_preserves_other_contexts() {
    for slideshow in [false, true] {
        case(Route::CollectionRoot, Document::Pdf, slideshow, Exit::Open);
    }
}

#[test]
fn section1067_pdf_reservation_password_prompt_and_cancel_release_lock() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let pdf = temp.path().join("password.pdf");
            std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
            let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
            let (mut env, _) = start_ready_app(&temp.path().join("collection.db"));
            let app = &mut env.app;
            let ctx = egui::Context::default();
            app.install_new_items(
                vec![GridItem::Image(temp.path().join("old.png"))],
                vec![None],
            );
            app.finish_page_identity_preparation_for_test();
            app.rebuild_visible_indices();
            app.fullscreen_idx = Some(0);
            crate::app::source_texture_test_support::seed(app, &ctx, 0);
            app.record_page_dims_for_spread(0, (400, 600));
            app.begin_fs_folder_navigation_sequence(&ctx, 0);
            app.close_fullscreen_for_folder_nav_reopen();
            let action = CollectionNavigationAction::OuterFullscreen {
                fs_idx: 0,
                forward: true,
                resume_slideshow: false,
                native_toast: false,
                queued_steps: 0,
            };
            assert!(matches!(
                app.load_pdf_as_folder_owned_with_restore(
                    pdf.clone(),
                    crate::app::OpenRequestOwner::Navigation,
                    crate::app::StartupListIntent::PageContinuation,
                    None,
                ),
                FolderOpenOutcome::Loaded
            ));
            app.fs_nav_after_pdf_enumerate =
                app.collection_pdf_fullscreen_reopen(&action, CollectionResolvedKind::Pdf, None);
            app.finish_collection_fullscreen_navigation(
                &ctx,
                &action,
                CollectionResolvedKind::Pdf,
                FolderOpenOutcome::Loaded,
                false,
            );
            assert!(app.fs_nav_is_locked());
            assert!(app.fs_nav_deferred_reopen_wait_active());
            pool.take()
                .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
            let deadline = Instant::now() + Duration::from_secs(30);
            while app.pdf_enumerate_pending.is_some() {
                assert!(Instant::now() < deadline);
                app.poll_pdf_enumerate();
                std::thread::yield_now();
            }
            assert!(app.pdf_password_dialog_path().is_some());
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            app.cancel_pdf_password_dialog_request();
            assert!(app.pdf_password_dialog_path().is_none());
            assert!(!app.fs_navigation_sequence_blocks_new_target());
            app.shutdown_collection_runtime_for_exit();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn section1067_unaccepted_or_unattached_reopen_releases_lock() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let temp = tempfile::tempdir().unwrap();
            let (mut env, _) = start_ready_app(&temp.path().join("collection.db"));
            let app = &mut env.app;
            let ctx = egui::Context::default();
            app.install_new_items(
                vec![GridItem::Image(temp.path().join("old.png"))],
                vec![None],
            );
            app.finish_page_identity_preparation_for_test();
            app.rebuild_visible_indices();
            let action = CollectionNavigationAction::OuterFullscreen {
                fs_idx: 0,
                forward: true,
                resume_slideshow: false,
                native_toast: false,
                queued_steps: 0,
            };
            for outcome in [
                FolderOpenOutcome::Ignored,
                FolderOpenOutcome::ConversionDialogOpened,
            ] {
                app.fullscreen_idx = Some(0);
                crate::app::source_texture_test_support::seed(app, &ctx, 0);
                app.capture_fs_nav_holdover(0);
                assert!(app.fs_nav_is_locked());
                app.finish_collection_fullscreen_navigation(
                    &ctx,
                    &action,
                    CollectionResolvedKind::Pdf,
                    outcome,
                    false,
                );
                assert!(!app.fs_nav_is_locked());
                assert!(app.fs_holdover_tex.is_none());
            }
            app.shutdown_collection_runtime_for_exit();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn section1067_epub_reopen_query_tracks_context_owner_and_true_close() {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(|| {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let epub = temp.path().join("owner.epub");
            std::fs::write(&epub, b"EPUB owner identity only").unwrap();
            let (mut env, _) = start_ready_app(&temp.path().join("collection.db"));
            let app = &mut env.app;
            let ctx = egui::Context::default();
            let sibling = app.push_window_context_for_test(&ctx, 106703, |owner| {
                owner.fullscreen_idx = None;
                owner.fs_nav_locked_gen = Some(owner.items_generation);
            });
            let binding = app.viewer_context_window_binding_probe(106703);
            app.fullscreen_idx = None;
            app.epub_convert = Some(
                crate::ui_dialogs::epub_convert::EpubConvertState::completed_for_test(
                    epub,
                    crate::app::OpenRequestOwner::Navigation,
                    crate::epub_cache::PublishOutcome::Published,
                    app.top_level_grid_view.generation(),
                    app.smart_folder_transition_sequence,
                    crate::app::StartupListIntent::PageContinuation,
                ),
            );
            // A conversion dialog alone is not a viewer continuation.
            assert!(app.conversion_deferred_fullscreen_reopen().is_none());
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            assert!(!app.projected_viewer_session_open());
            let action = CollectionNavigationAction::OuterFullscreen {
                fs_idx: 0,
                forward: true,
                resume_slideshow: false,
                native_toast: false,
                queued_steps: 0,
            };
            let reopen = app
                .collection_pdf_fullscreen_reopen(&action, CollectionResolvedKind::Pdf, None)
                .unwrap();
            app.epub_convert.as_mut().unwrap().deferred_fullscreen = Some(reopen);
            app.fs_nav_locked_gen = Some(app.items_generation);
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            assert!(!app.archive_convert_deferred_fullscreen_active());
            assert!(app.conversion_deferred_fullscreen_reopen().is_some());
            assert!(app.fs_nav_deferred_reopen_wait_active());
            assert!(app.projected_viewer_session_open());
            // EPUB follows the mounted bundle. Main's reservation must not make
            // a sibling wait, and a sibling's close must not consume main's request.
            app.with_viewer_context(sibling, |owner| {
                assert!(owner.epub_convert.is_none());
                assert!(owner.conversion_deferred_fullscreen_reopen().is_none());
                assert!(!owner.fs_nav_deferred_reopen_wait_active());
                assert!(!owner.projected_viewer_session_open());
                owner.finish_fullscreen_navigation_for_true_close();
            })
            .unwrap();
            assert!(app.conversion_deferred_fullscreen_reopen().is_some());
            assert!(app.fs_nav_deferred_reopen_wait_active());
            assert!(app.fs_nav_is_locked());
            assert_eq!(app.viewer_context_window_binding_probe(106703), binding);
            app.finish_fullscreen_navigation_for_true_close();
            // The dialog can remain open, but its consumed request is no longer
            // reported by either reader. No second reservation was manufactured.
            assert!(app.epub_convert.is_some());
            assert!(app.conversion_deferred_fullscreen_reopen().is_none());
            assert!(!app.fs_nav_deferred_reopen_wait_active());
            assert!(!app.projected_viewer_session_open());
            assert!(!app.fs_nav_is_locked());
            app.finish_epub_convert(EpubConvertExit::Superseded);
            app.shutdown_collection_runtime_for_exit();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn section1067_collection_root_pdf_saved_landing_waits_for_hydration_resume_fence() {
    for stale in [None, Some(0)] {
        case_with_saved(
            Route::CollectionRoot,
            Document::Pdf,
            false,
            Exit::Open,
            Some(SavedHydration {
                stale,
                exit: SavedHydrationExit::Open,
            }),
        );
    }
}

#[test]
fn section1067_collection_root_cached_epub_saved_landing_waits_for_hydration_resume_fence() {
    for stale in [None, Some(0)] {
        case_with_saved(
            Route::CollectionRoot,
            Document::CachedEpub,
            false,
            Exit::Open,
            Some(SavedHydration {
                stale,
                exit: SavedHydrationExit::Open,
            }),
        );
    }
}

#[test]
fn section1067_collection_root_saved_hydration_true_close_releases_lock() {
    case_with_saved(
        Route::CollectionRoot,
        Document::Pdf,
        false,
        Exit::Open,
        Some(SavedHydration {
            stale: Some(0),
            exit: SavedHydrationExit::TrueClose,
        }),
    );
}

#[test]
fn section1067_collection_root_saved_hydration_replacement_releases_lock() {
    case_with_saved(
        Route::CollectionRoot,
        Document::Pdf,
        false,
        Exit::Open,
        Some(SavedHydration {
            stale: Some(0),
            exit: SavedHydrationExit::Replacement,
        }),
    );
}

#[test]
fn section1067_collection_root_saved_hydration_preserves_queued_collection_navigation() {
    case_with_saved(
        Route::CollectionRoot,
        Document::Pdf,
        false,
        Exit::Open,
        Some(SavedHydration {
            stale: Some(0),
            exit: SavedHydrationExit::QueuedCollection,
        }),
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArchiveConfirmationAction {
    Outer,
    SlideshowOuter,
}

fn archive_confirmation_context_snapshot(
    app: &mut App,
) -> (
    ViewerSnapshot,
    Option<DeferredFsReopen>,
    Option<egui::TextureId>,
    i32,
    bool,
) {
    (
        viewer_snapshot(app),
        app.fs_nav_after_pdf_enumerate.clone(),
        app.fs_holdover_tex
            .as_deref()
            .map(|holdover| holdover.primary_texture_id()),
        app.pending_folder_nav_steps,
        app.top_level_grid_view.collection_navigation_pending(),
    )
}

fn legacy_archive_confirmation_cancel(action: ArchiveConfirmationAction) {
    use crate::ui_dialogs::archive_convert::{ArchiveConvertCompletionPolicy, ArchiveConvertPhase};

    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let first = temp.path().join("01-first.png");
            image::RgbaImage::new(2, 3).save(&first).unwrap();
            let second = temp.path().join("02-confirm.7z");
            let mut archive = sevenz_rust2::ArchiveWriter::create(&second).unwrap();
            archive
                .push_archive_entry(
                    sevenz_rust2::ArchiveEntry::new_file("page.png"),
                    Some(std::io::Cursor::new(std::fs::read(&first).unwrap())),
                )
                .unwrap();
            archive.finish().unwrap();
            let (mut env, client) = start_ready_app(&temp.path().join("collection.db"));
            let app = &mut env.app;
            app.indexer_init.mark_unavailable_if_not_ready();
            app.active_quick_folder_slot = None;
            app.settings.detached_viewer_enabled = true;
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.auto_fullscreen_zip_pdf = false;
            app.settings.sidecar_backup_enabled = false;
            app.settings.tag_sidecar_backup_enabled = false;
            app.settings.page_turn_animation_enabled = false;
            app.settings
                .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
            let created = recv(client.create_collection("agy-f2".into()).unwrap());
            let added = recv(
                client
                    .add_batch(
                        created.collection_id(),
                        created.revision(),
                        vec![
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &first,
                                CollectionResolvedKind::Image,
                            )
                            .unwrap(),
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &second,
                                CollectionResolvedKind::ConvertibleArchive,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap(),
            );
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::ime_focus::install_ime_input_policy(&ctx);
            crate::keyboard_input::install_pass_input_ownership_policy(&ctx);
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app.collection_catalog_contains(added.snapshot.collection_id()) {
                assert!(Instant::now() < deadline, "Collection catalog");
                app.poll_collection_ui(&ctx);
                std::thread::yield_now();
            }
            let prepared = prepare_snapshot(&added.snapshot);
            let seed_foreign = |owner: &mut App| {
                owner.install_new_items(vec![GridItem::Image(first.clone())], vec![None]);
                owner.finish_page_identity_preparation_for_test();
                owner.selected = Some(0);
                owner.fullscreen_idx = Some(0);
                crate::app::source_texture_test_support::seed(owner, &ctx, 0);
                owner.capture_fs_nav_holdover(0);
                owner.pending_folder_nav_steps = 2;
                owner.fs_nav_after_pdf_enumerate = Some(DeferredFsReopen {
                    viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                    history_trigger: HistoryTrigger::UserChosen,
                    resume_slideshow: false,
                    target: crate::app::DeferredFsTarget::First(
                        crate::app::ArchiveBookEntry::Activation,
                    ),
                    position: crate::app::BookOpenPosition::First,
                    from_explicit_open: false,
                    preserve_after_password_prompt: false,
                });
            };
            seed_foreign(app);
            let sibling = app.push_window_context_for_test(&ctx, 106711, seed_foreign);
            let main_before = archive_confirmation_context_snapshot(app);
            let sibling_before = app
                .with_viewer_context(sibling, archive_confirmation_context_snapshot)
                .unwrap();
            let binding = app.viewer_context_window_binding_probe(106711);
            let active =
                app.build_active_context_for_test(Some(106712), DetachedSource::Book, |owner| {
                    owner.top_level_grid_view.begin(
                        TopLevelGridSurface::Collection(CollectionGridIdentity {
                            collection_id: prepared.collection_id,
                        }),
                        None,
                    );
                    owner.apply_collection_grid_prepared(Arc::clone(&prepared), None);
                    owner.finish_page_identity_preparation_for_test();
                    owner.navigation_scope = ViewerNavigationScope::CollectionRoot;
                    owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                    owner.detached_viewer_independent_active = true;
                });
            app.with_viewer_context(active, |owner| {
                assert!(!owner.main_folder_history_available());
                let index = owner
                    .items
                    .iter()
                    .position(|item| item.drag_source_path() == Some(first.as_path()))
                    .unwrap();
                owner.selected = Some(index);
                owner.fullscreen_idx = Some(index);
                owner.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
                    window_id: owner
                        .detached_viewer_window_id()
                        .or_else(|| owner.active_detached_window_id())
                        .expect("fixture owns detached output"),
                });
                let texture = crate::app::source_texture_test_support::seed(owner, &ctx, index);
                let source = viewer_snapshot(owner);
                if action == ArchiveConfirmationAction::SlideshowOuter {
                    owner.slideshow_playing = true;
                    owner.settings.slideshow_end_action =
                        crate::settings::SlideshowEndAction::NextFolder;
                    assert!(owner.start_collection_slideshow_navigation(&ctx, index));
                } else {
                    owner.handle_fullscreen_ctrl_nav_context(&ctx, index, true, false);
                }
                // Keep the real preflight reply and adoption.
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    assert!(Instant::now() < deadline, "legacy archive preflight");
                    let pending = owner
                        .top_level_grid_view
                        .take_collection_navigation_pending()
                        .unwrap();
                    if let CollectionNavigationPending::Preflighting {
                        request,
                        watch,
                        prepared,
                        target_kind,
                        cancel,
                        receiver,
                    } = pending
                    {
                        // Slideshow acquires its lock only when preparation promotes
                        // the request from still-image stepping to an outer move.
                        assert!(owner.fs_nav_is_locked());
                        assert_eq!(
                            owner
                                .fs_holdover_tex
                                .as_deref()
                                .unwrap()
                                .primary_texture_id(),
                            texture
                        );
                        assert!(request.navigation.is_none());
                        assert!(request.action.owns_fs_navigation_lock());
                        let ready = receiver
                            .recv_timeout(Duration::from_secs(30))
                            .unwrap()
                            .unwrap()
                            .unwrap();
                        assert_eq!(ready.target.source_path, second);
                        assert_eq!(
                            ready.target.resolved_kind,
                            CollectionResolvedKind::ConvertibleArchive
                        );
                        let (sender, receiver) = std::sync::mpsc::channel();
                        sender.send(Ok(Some(ready))).unwrap();
                        owner
                            .top_level_grid_view
                            .set_collection_navigation_pending(Some(
                                CollectionNavigationPending::Preflighting {
                                    request,
                                    watch,
                                    prepared,
                                    target_kind,
                                    cancel,
                                    receiver,
                                },
                            ));
                        break;
                    }
                    owner
                        .top_level_grid_view
                        .set_collection_navigation_pending(Some(pending));
                    service_navigation(owner, &ctx);
                    std::thread::yield_now();
                }
                service_navigation(owner, &ctx);
                let assert_terminal = |owner: &mut App| {
                    assert!(!owner.fs_nav_is_locked());
                    assert!(owner.fs_holdover_tex.is_none());
                    assert_eq!(
                        viewer_snapshot(owner),
                        ViewerSnapshot {
                            folder: source.folder.clone(),
                            items: source.items.clone(),
                            generation: source.generation,
                            selected: source.selected,
                            fullscreen: source.fullscreen,
                            lock: None,
                        }
                    );
                    assert!(owner.fs_nav_after_pdf_enumerate.is_none());
                    assert!(!owner.fs_nav_deferred_reopen_wait_active());
                };
                while !owner
                    .archive_convert
                    .as_ref()
                    .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::Confirm { .. }))
                {
                    assert!(Instant::now() < deadline, "legacy archive confirmation");
                    owner.service_archive_convert(&ctx);
                    std::thread::yield_now();
                }
                assert_terminal(owner);
                let state = owner.archive_convert.as_ref().unwrap();
                assert_eq!(state.src_path, second);
                assert!(!state.suppress_confirm && !state.allow_direct_read);
                assert!(state.deferred_fullscreen.is_none());
                assert!(matches!(
                    state.completion,
                    ArchiveConvertCompletionPolicy::CollectionNavigation(_)
                ));
                assert_eq!(state.completion.context(), active);
                let viewport = App::detached_image_window_viewport_id(106712);
                assert_eq!(owner.archive_convert_dialog_viewport(), Some(viewport));
                for key in [None, Some(egui::Key::Escape)] {
                    let mut input = egui::RawInput {
                        viewport_id: viewport,
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1200.0, 800.0),
                        )),
                        events: key
                            .into_iter()
                            .map(|key| egui::Event::Key {
                                key,
                                physical_key: None,
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            })
                            .collect(),
                        ..Default::default()
                    };
                    input.viewports.insert(
                        viewport,
                        egui::ViewportInfo {
                            parent: Some(egui::ViewportId::ROOT),
                            ..Default::default()
                        },
                    );
                    ctx.run_pass(input, |ctx| owner.render_main_conversion_dialogs(ctx))
                        .drop_without_applying_deltas();
                }
                assert!(owner.archive_convert.is_none());
                assert_terminal(owner);
                owner.handle_fullscreen_ctrl_nav_context(&ctx, index, true, false);
                assert!(owner.top_level_grid_view.collection_navigation_pending());
                assert!(owner.fs_nav_is_locked());
                owner.cancel_collection_navigation_intent();
                assert_eq!(owner.projected_viewer_context_id(), active);
                assert_eq!(owner.active_detached_window_id(), Some(106712));
                assert!(!owner.active_detached_window_is_closing());
            })
            .unwrap();
            assert_eq!(archive_confirmation_context_snapshot(app), main_before);
            assert_eq!(
                app.with_viewer_context(sibling, archive_confirmation_context_snapshot)
                    .unwrap(),
                sibling_before
            );
            assert_eq!(app.viewer_context_window_binding_probe(106711), binding);
            app.shutdown_collection_runtime_for_exit();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn agy_f2_legacy_collection_archive_confirmation_cancel_unlocks_next_ctrl_navigation() {
    legacy_archive_confirmation_cancel(ArchiveConfirmationAction::Outer);
}

#[test]
fn agy_f2_legacy_collection_archive_slideshow_confirmation_cancel_unlocks_next_ctrl_navigation() {
    legacy_archive_confirmation_cancel(ArchiveConfirmationAction::SlideshowOuter);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PdfAdmissionRefusalAction {
    Outer,
    SlideshowOuter,
    OuterGrid,
}

/// A real append-undo owner refuses visible installs without list hydration.
fn hold_append_undo_busy(
    app: &mut App,
    root: &std::path::Path,
) -> std::sync::mpsc::Sender<Result<crate::books::BookOpResult, String>> {
    let root = root.join("undo-books");
    let folder = root.join("book");
    std::fs::create_dir_all(&folder).unwrap();
    let mut builder =
        crate::book_append_undo::AppendReceiptBuilder::begin(&root, &folder, "book".into())
            .unwrap();
    let copied = folder.join("page.jpg");
    std::fs::write(&copied, b"page").unwrap();
    builder.record(&copied).unwrap();
    let receipt = crate::book_append_undo::BookAppendUndoReceipt {
        files: builder.finish().unwrap(),
        operation_id: 1358,
        source_context: app.projected_viewer_context_id(),
        accepted_revision: app.book_append_undo_revision,
    };
    let (sender, rx) = std::sync::mpsc::channel();
    app.book_op_pending = Some(crate::books::BookOpPending {
        rx,
        shelf_scope: None,
        intent: crate::books::BookOpIntent::UndoAppend { receipt },
    });
    assert!(app.book_append_undo_in_progress());
    sender
}

fn legacy_pdf_admission_refusal(action: PdfAdmissionRefusalAction) {
    legacy_pdf_admission_case(action, None);
}

// Reuse the real independent-window Collection acceptance used by the refusal
// fixture. The password cases differ only in worker replies and the busy seam.
fn legacy_pdf_admission_case(
    action: PdfAdmissionRefusalAction,
    password_retry: Option<(bool, bool)>, // (save, refuse adoption)
) {
    std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
            let temp = tempfile::tempdir().unwrap();
            let first = temp.path().join("01-first.png");
            image::RgbaImage::new(2, 3).save(&first).unwrap();
            let second = temp.path().join("02-refused.pdf");
            std::fs::write(&second, b"%PDF-1.4\n").unwrap();
            let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&second);
            let (mut env, client) = start_ready_app(&temp.path().join("collection.db"));
            let app = &mut env.app;
            app.indexer_init.mark_unavailable_if_not_ready();
            app.active_quick_folder_slot = None;
            app.settings.detached_viewer_enabled = true;
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.auto_fullscreen_zip_pdf = false;
            app.settings.sidecar_backup_enabled = false;
            app.settings.tag_sidecar_backup_enabled = false;
            app.settings.page_turn_animation_enabled = false;
            let created = recv(client.create_collection("agy-f4".into()).unwrap());
            let added = recv(
                client
                    .add_batch(
                        created.collection_id(),
                        created.revision(),
                        vec![
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &first,
                                CollectionResolvedKind::Image,
                            )
                            .unwrap(),
                            crate::collection_store::CollectionRegistration::from_trusted_path(
                                &second,
                                CollectionResolvedKind::Pdf,
                            )
                            .unwrap(),
                        ],
                    )
                    .unwrap(),
            );
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            crate::ime_focus::install_ime_input_policy(&ctx);
            crate::keyboard_input::install_pass_input_ownership_policy(&ctx);
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app.collection_catalog_contains(added.snapshot.collection_id()) {
                assert!(Instant::now() < deadline, "Collection catalog");
                app.poll_collection_ui(&ctx);
                std::thread::yield_now();
            }
            let prepared = prepare_snapshot(&added.snapshot);
            let seed_foreign = |owner: &mut App| {
                owner.install_new_items(vec![GridItem::Image(first.clone())], vec![None]);
                owner.finish_page_identity_preparation_for_test();
                owner.selected = Some(0);
                owner.fullscreen_idx = Some(0);
                crate::app::source_texture_test_support::seed(owner, &ctx, 0);
                owner.capture_fs_nav_holdover(0);
                owner.pending_folder_nav_steps = 2;
                owner.fs_nav_after_pdf_enumerate = Some(DeferredFsReopen {
                    viewer_adoption: crate::app::ViewerOpenAdoption::ContextContinuation,
                    history_trigger: HistoryTrigger::UserChosen,
                    resume_slideshow: false,
                    target: crate::app::DeferredFsTarget::First(
                        crate::app::ArchiveBookEntry::Activation,
                    ),
                    position: crate::app::BookOpenPosition::First,
                    from_explicit_open: false,
                    preserve_after_password_prompt: false,
                });
            };
            seed_foreign(app);
            let sibling = app.push_window_context_for_test(&ctx, 106741, seed_foreign);
            let main_before = archive_confirmation_context_snapshot(app);
            let sibling_before = app
                .with_viewer_context(sibling, archive_confirmation_context_snapshot)
                .unwrap();
            let binding = app.viewer_context_window_binding_probe(106741);
            let active =
                app.build_active_context_for_test(Some(106742), DetachedSource::Book, |owner| {
                    owner.top_level_grid_view.begin(
                        TopLevelGridSurface::Collection(CollectionGridIdentity {
                            collection_id: prepared.collection_id,
                        }),
                        None,
                    );
                    owner.apply_collection_grid_prepared(Arc::clone(&prepared), None);
                    owner.finish_page_identity_preparation_for_test();
                    owner.navigation_scope = ViewerNavigationScope::CollectionRoot;
                    owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                    owner.detached_viewer_independent_active = true;
                });
            app.with_viewer_context(active, |owner| {
                assert!(!owner.main_folder_history_available());
                let index = owner
                    .items
                    .iter()
                    .position(|item| item.drag_source_path() == Some(first.as_path()))
                    .unwrap();
                let grid = action == PdfAdmissionRefusalAction::OuterGrid;
                owner.selected = Some(index);
                owner.fullscreen_idx = (!grid).then_some(index);
                owner.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
                    window_id: owner
                        .detached_viewer_window_id()
                        .or_else(|| owner.active_detached_window_id())
                        .expect("fixture owns detached output"),
                });
                if grid {
                    owner.fs_viewport_output = None;
                }
                let texture = (!grid)
                    .then(|| crate::app::source_texture_test_support::seed(owner, &ctx, index));
                let source = viewer_snapshot(owner);
                let source_entry_id = prepared.entries[index].entry_id;
                let source_entry_key = prepared.entries[index].source_key.clone();
                let restore_before = owner.collection_grid_restore_snapshot();
                let history_before = owner.folder_nav_history_snapshot();
                let scroll_before = owner.grid_scroll.offset();
                if grid {
                    assert!(owner.start_collection_outer_grid_navigation(&ctx, true));
                } else if action == PdfAdmissionRefusalAction::SlideshowOuter {
                    owner.slideshow_playing = true;
                    owner.settings.slideshow_end_action =
                        crate::settings::SlideshowEndAction::NextFolder;
                    assert!(owner.start_collection_slideshow_navigation(&ctx, index));
                } else {
                    owner.handle_fullscreen_ctrl_nav_context(&ctx, index, true, false);
                }
                // Keep the real preflight reply and adoption.
                let deadline = Instant::now() + Duration::from_secs(30);
                loop {
                    assert!(Instant::now() < deadline, "legacy PDF preflight");
                    let pending = owner
                        .top_level_grid_view
                        .take_collection_navigation_pending()
                        .unwrap();
                    if let CollectionNavigationPending::Preflighting {
                        request,
                        watch,
                        prepared,
                        target_kind,
                        cancel,
                        receiver,
                    } = pending
                    {
                        // Slideshow acquires its lock only when preparation promotes
                        // the request from still-image stepping to an outer move.
                        assert_eq!(owner.fs_nav_is_locked(), !grid);
                        assert_eq!(
                            owner
                                .fs_holdover_tex
                                .as_deref()
                                .map(|holdover| holdover.primary_texture_id()),
                            texture
                        );
                        assert!(request.navigation.is_none());
                        assert_eq!(request.action.owns_fs_navigation_lock(), !grid);
                        if password_retry.is_some() {
                            pool.take()
                                .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
                        } else {
                            pool.take().complete(3);
                        }
                        let ready = receiver
                            .recv_timeout(Duration::from_secs(30))
                            .unwrap()
                            .unwrap()
                            .unwrap();
                        assert_eq!(ready.target.source_path, second);
                        assert_eq!(ready.target.resolved_kind, CollectionResolvedKind::Pdf);
                        if password_retry.is_some() {
                            assert!(matches!(
                                ready.payload,
                                CollectionNavigationPreflightPayload::PdfPasswordRequired
                            ));
                        } else {
                            assert!(matches!(
                                ready.payload,
                                CollectionNavigationPreflightPayload::PdfPages(..)
                            ));
                        }
                        let (sender, receiver) = std::sync::mpsc::channel();
                        sender.send(Ok(Some(ready))).unwrap();
                        owner
                            .top_level_grid_view
                            .set_collection_navigation_pending(Some(
                                CollectionNavigationPending::Preflighting {
                                    request,
                                    watch,
                                    prepared,
                                    target_kind,
                                    cancel,
                                    receiver,
                                },
                            ));
                        break;
                    }
                    owner
                        .top_level_grid_view
                        .set_collection_navigation_pending(Some(pending));
                    service_navigation(owner, &ctx);
                    std::thread::yield_now();
                }
                if let Some((save, refuse)) = password_retry {
                    service_navigation(owner, &ctx);
                    assert_eq!(owner.pdf_password_dialog_path(), Some(second.clone()));
                    let pending = owner
                        .top_level_grid_view
                        .take_collection_navigation_pending()
                        .unwrap();
                    let CollectionNavigationPending::AwaitingPdfPassword { request, .. } = &pending
                    else {
                        panic!("real PDF preflight must suspend for input");
                    };
                    assert!(request.navigation.is_none());
                    owner
                        .top_level_grid_view
                        .set_collection_navigation_pending(Some(pending));
                    owner.pdf_current_password = Some("old-mounted-session".into());
                    owner.pdf_passwords.set(&second, "old-saved-password");
                    owner.pdf_passwords.save();
                    assert!(
                        owner
                            .retry_pdf_password_dialog_request("new-entered-password".into(), save)
                    );
                    pool.take().complete(3);
                    // Hold a successful real worker reply immediately before the real
                    // poll adopts it, so refusal cannot be explained by worker failure.
                    let pending = owner
                        .top_level_grid_view
                        .take_collection_navigation_pending()
                        .unwrap();
                    let CollectionNavigationPending::PdfPasswordPreflighting {
                        request,
                        watch,
                        prepared,
                        target,
                        password,
                        save: requested_save,
                        cancel,
                        receiver,
                    } = pending
                    else {
                        panic!("real retry must own PDF password enumeration");
                    };
                    assert!(request.navigation.is_none());
                    assert_eq!(requested_save, save);
                    let pages = receiver
                        .recv_timeout(Duration::from_secs(30))
                        .unwrap()
                        .unwrap();
                    assert_eq!(pages.pages.len(), 3);
                    let stamp = &pages.pages[0];
                    let (mtime, size) = (stamp.mtime, stamp.file_size as i64);
                    let filename = second.file_name().unwrap().to_str().unwrap();
                    let catalog = owner.get_or_open_catalog(second.parent().unwrap()).unwrap();
                    catalog
                        .set_pdf_meta(filename, mtime, size, 17, true)
                        .unwrap();
                    let meta_before = catalog.get_pdf_meta(filename, mtime, size).unwrap();
                    assert_eq!(meta_before, Some((17, true)));
                    let (sender, receiver) = std::sync::mpsc::channel();
                    sender.send(Ok(pages)).unwrap();
                    owner
                        .top_level_grid_view
                        .set_collection_navigation_pending(Some(
                            CollectionNavigationPending::PdfPasswordPreflighting {
                                request,
                                watch,
                                prepared,
                                target,
                                password,
                                save: requested_save,
                                cancel,
                                receiver,
                            },
                        ));
                    owner.feedback_toasts_for_test.clear();
                    let mut busy = None;
                    if refuse {
                        owner.activate_sidecar_restore_modal_for_test(temp.path().to_path_buf());
                        service_navigation(owner, &ctx);
                        assert!(
                            matches!(
                                owner
                                    .top_level_grid_view
                                    .collection_navigation_pending_ref(),
                                Some(CollectionNavigationPending::PdfPasswordPreflighting { .. })
                            ),
                            "hydration must hold the accepted password reply"
                        );
                        assert!(owner.feedback_toasts_for_test.is_empty());
                        owner.sidecar_restore = None;
                        busy = Some(hold_append_undo_busy(owner, temp.path()));
                    }
                    owner.fullscreen_open_events_for_test.clear();
                    service_navigation(owner, &ctx);
                    if refuse {
                        assert_eq!(
                            owner.pdf_current_password.as_deref(),
                            Some("old-mounted-session")
                        );
                        assert_eq!(
                            owner.pdf_passwords.get(&second).as_deref(),
                            Some("old-saved-password")
                        );
                        assert_eq!(
                            crate::pdf_passwords::PdfPasswordStore::load()
                                .get(&second)
                                .as_deref(),
                            Some("old-saved-password")
                        );
                        assert_eq!(
                            catalog.get_pdf_meta(filename, mtime, size).unwrap(),
                            meta_before
                        );
                        assert_eq!(owner.current_folder, source.folder);
                        assert_eq!(owner.items, source.items);
                        assert_eq!(owner.items_generation, source.generation);
                        assert_eq!(owner.selected, source.selected);
                        assert_eq!(owner.feedback_toasts_for_test.len(), 1);
                        assert_eq!(
                            owner.feedback_toasts_for_test[0].0,
                            crate::app::OpenAdmissionRefusal::DocumentOpenBusy.message()
                        );
                        // Append undo also refuses the viewer close, so the source stays open.
                        assert_eq!(owner.fullscreen_idx, (!grid).then_some(index));
                        assert!(owner.fullscreen_open_events_for_test.is_empty());
                        assert!(owner.fs_nav_after_pdf_enumerate.is_none());
                        assert!(owner.pdf_enumerate_pending.is_none());
                        assert!(owner.sidecar_restore.is_none());
                    } else {
                        assert_eq!(owner.current_folder.as_deref(), Some(second.as_path()));
                        assert_eq!(
                            owner.pdf_current_password.as_deref(),
                            Some("new-entered-password")
                        );
                        let saved = save.then_some("new-entered-password");
                        assert_eq!(owner.pdf_passwords.get(&second).as_deref(), saved);
                        assert_eq!(
                            crate::pdf_passwords::PdfPasswordStore::load()
                                .get(&second)
                                .as_deref(),
                            saved
                        );
                        assert_eq!(
                            catalog.get_pdf_meta(filename, mtime, size).unwrap(),
                            Some((3, true))
                        );
                        assert_eq!(owner.items.len(), 3);
                        assert!(
                            owner
                                .items
                                .iter()
                                .all(|row| matches!(row, GridItem::PdfPage { .. }))
                        );
                        assert!(owner.items_generation > source.generation);
                        assert!(owner.feedback_toasts_for_test.is_empty());
                    }
                    assert!(!owner.top_level_grid_view.collection_navigation_pending());
                    assert!(owner.pdf_password_dialog_path().is_none());
                    if refuse {
                        assert!(!owner.fs_nav_is_locked());
                        assert!(owner.fs_holdover_tex.is_none());
                        assert!(!owner.fs_navigation_sequence_blocks_new_target());
                        assert_eq!(owner.pending_folder_nav_steps, 0);
                        service_navigation(owner, &ctx);
                        assert_eq!(
                            owner.feedback_toasts_for_test.len(),
                            1,
                            "a finished request must not notify a second time"
                        );
                        owner.book_op_pending = None;
                    }
                    drop(busy);
                    return;
                }
                // Refuse at the existing visible-install seam after real preflight.
                // This models a busy state arriving between preparation and adoption.
                // List hydration is not such a refusal: it holds the accepted reply (1.1358).
                owner.feedback_toasts_for_test.clear();
                owner.activate_sidecar_restore_modal_for_test(temp.path().to_path_buf());
                service_navigation(owner, &ctx);
                assert!(matches!(
                    owner
                        .top_level_grid_view
                        .collection_navigation_pending_ref(),
                    Some(CollectionNavigationPending::Preflighting { .. })
                ));
                assert!(owner.feedback_toasts_for_test.is_empty());
                owner.sidecar_restore = None;
                let busy = hold_append_undo_busy(owner, temp.path());
                owner.fullscreen_open_events_for_test.clear();
                service_navigation(owner, &ctx);
                assert!(owner.book_append_undo_in_progress());
                assert_eq!(owner.feedback_toasts_for_test.len(), 1);
                assert_eq!(
                    owner.feedback_toasts_for_test[0].0,
                    crate::app::OpenAdmissionRefusal::DocumentOpenBusy.message()
                );
                assert!(!owner.fs_nav_is_locked());
                assert!(owner.fs_holdover_tex.is_none());
                assert_eq!(owner.current_folder, source.folder);
                assert_eq!(owner.items, source.items);
                assert_eq!(owner.items_generation, source.generation);
                assert_eq!(owner.selected, source.selected);
                // Append undo also refuses the viewer close, so the source stays open.
                // Refusal must not reopen a row or install a later reopen owner.
                assert_eq!(owner.fullscreen_idx, (!grid).then_some(index));
                assert!(owner.fullscreen_open_events_for_test.is_empty());
                assert!(matches!(
                    owner
                        .top_level_grid_view
                        .collection_session()
                        .unwrap()
                        .position,
                    CollectionGridPosition::Root
                ));
                assert!(owner.fs_nav_after_pdf_enumerate.is_none());
                assert!(owner.pdf_enumerate_pending.is_none());
                assert!(owner.conversion_deferred_fullscreen_reopen().is_none());
                assert!(owner.sidecar_restore.is_none());
                assert!(!owner.top_level_grid_view.collection_navigation_pending());
                assert!(!owner.fs_nav_deferred_reopen_wait_active());
                assert!(!owner.sidecar_restore_deferred_fullscreen_wait_active());
                assert!(!owner.fs_navigation_sequence_blocks_new_target());
                assert_eq!(owner.pending_folder_nav_steps, 0);
                assert_eq!(owner.projected_viewer_context_id(), active);
                assert_eq!(owner.active_detached_window_id(), Some(106742));
                assert!(!owner.active_detached_window_is_closing());
                if grid {
                    assert_eq!(owner.collection_grid_restore_snapshot(), restore_before);
                    let Some(TopLevelGridRestore::Collection(restore)) =
                        owner.collection_grid_restore_snapshot()
                    else {
                        panic!("refusal must retain the Collection root restore");
                    };
                    assert_eq!(
                        restore.viewport_anchor.as_ref().unwrap().entry_id,
                        source_entry_id
                    );
                    assert_eq!(
                        restore.viewport_anchor.as_ref().unwrap().source_key,
                        source_entry_key
                    );
                    assert_eq!(owner.folder_nav_history_snapshot(), history_before);
                    assert_eq!(owner.grid_scroll.offset(), scroll_before);
                    assert!(owner.collection_grid_parent_navigation().is_none());
                }
                // Remove only the injected busy state. No lock/display reset.
                owner.book_op_pending = None;
                drop(busy);
                let sequence = owner.top_level_grid_view.collection_navigation_sequence();
                if grid {
                    assert!(owner.start_collection_outer_grid_navigation(&ctx, true));
                    // The actual next request must count from A and choose B again.
                    let deadline = Instant::now() + Duration::from_secs(30);
                    loop {
                        assert!(Instant::now() < deadline, "next grid PDF preflight");
                        let pending = owner
                            .top_level_grid_view
                            .take_collection_navigation_pending()
                            .unwrap();
                        if let CollectionNavigationPending::Preflighting {
                            request,
                            watch,
                            prepared,
                            target_kind,
                            cancel,
                            receiver,
                        } = pending
                        {
                            assert_eq!(
                                request.origin.anchor.as_ref().unwrap().primary.entry_id,
                                source_entry_id
                            );
                            assert_eq!(
                                request.origin.anchor.as_ref().unwrap().primary.source_key,
                                source_entry_key
                            );
                            assert!(!request.action.owns_fs_navigation_lock());
                            pool.take().complete(3);
                            let ready = receiver
                                .recv_timeout(Duration::from_secs(30))
                                .unwrap()
                                .unwrap()
                                .unwrap();
                            assert_eq!(ready.target.source_path, second);
                            let (sender, receiver) = std::sync::mpsc::channel();
                            sender.send(Ok(Some(ready))).unwrap();
                            owner
                                .top_level_grid_view
                                .set_collection_navigation_pending(Some(
                                    CollectionNavigationPending::Preflighting {
                                        request,
                                        watch,
                                        prepared,
                                        target_kind,
                                        cancel,
                                        receiver,
                                    },
                                ));
                            break;
                        }
                        owner
                            .top_level_grid_view
                            .set_collection_navigation_pending(Some(pending));
                        service_navigation(owner, &ctx);
                        std::thread::yield_now();
                    }
                } else {
                    // Refusal kept the source open, so the next Ctrl starts from it.
                    assert_eq!(owner.fullscreen_idx, Some(index));
                    assert_eq!(owner.items, source.items);
                    assert_eq!(owner.items_generation, source.generation);
                    assert_eq!(owner.projected_viewer_context_id(), active);
                    assert_eq!(owner.active_detached_window_id(), Some(106742));
                    assert!(!owner.fs_nav_is_locked());
                    assert!(owner.fs_holdover_tex.is_none());
                    assert!(!owner.top_level_grid_view.collection_navigation_pending());
                    owner.handle_fullscreen_ctrl_nav_context(&ctx, index, true, false);
                }
                assert!(owner.top_level_grid_view.collection_navigation_sequence() > sequence);
                assert!(owner.top_level_grid_view.collection_navigation_pending());
                assert_eq!(owner.fs_nav_is_locked(), !grid);
                owner.cancel_collection_navigation_intent();
            })
            .unwrap();
            assert_eq!(archive_confirmation_context_snapshot(app), main_before);
            assert_eq!(
                app.with_viewer_context(sibling, archive_confirmation_context_snapshot)
                    .unwrap(),
                sibling_before
            );
            assert_eq!(app.viewer_context_window_binding_probe(106741), binding);
            app.shutdown_collection_runtime_for_exit();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn agy_f4_legacy_collection_pdf_admission_refusal_unlocks_next_ctrl_navigation() {
    legacy_pdf_admission_refusal(PdfAdmissionRefusalAction::Outer);
}

#[test]
fn agy_f4_legacy_collection_pdf_slideshow_admission_refusal_unlocks_next_ctrl_navigation() {
    legacy_pdf_admission_refusal(PdfAdmissionRefusalAction::SlideshowOuter);
}

#[test]
fn agy_f4_legacy_collection_pdf_outer_grid_refusal_preserves_source_and_next_origin() {
    legacy_pdf_admission_refusal(PdfAdmissionRefusalAction::OuterGrid);
}

#[test]
fn section1258_legacy_collection_pdf_password_success_refusal_preserves_credentials_and_rows() {
    for save in [false, true] {
        legacy_pdf_admission_case(PdfAdmissionRefusalAction::Outer, Some((save, true)));
    }
}

#[test]
fn section1258_legacy_collection_pdf_password_success_adopts_and_commits_credentials() {
    for save in [false, true] {
        legacy_pdf_admission_case(PdfAdmissionRefusalAction::Outer, Some((save, false)));
    }
}
