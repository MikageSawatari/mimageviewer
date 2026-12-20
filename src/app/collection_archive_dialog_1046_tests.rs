//! Real Collection actor/preflight/conversion; metadata-only native presentation.
use super::*;
use crate::app::{
    HistoryNavigationTransition, PhysicalHistoryIntent, PhysicalHistoryPhase, ViewerPresentation,
};
use crate::grid_item::GridItem;
use crate::ui_dialogs::archive_convert::{ArchiveConvertCompletionPolicy, ArchiveConvertPhase};

fn tick(app: &mut App, ctx: &egui::Context) {
    ctx.run_pass(Default::default(), |ctx| {
        app.render_update_before_frame(ctx);
        app.poll_video_presentation_transition(ctx);
    })
    .drop_without_applying_deltas();
    app.poll_zip_enumerate();
    app.poll_sidecar_restore(ctx);
    app.poll_book_composition_service_for_test(ctx);
    app.poll_fs_nav_lock(ctx);
}

const ENCRYPTED_PASSWORD: &str = "public-mimageviewer-rar-test";

fn preserve_real_password_preflight(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(
            Instant::now() < deadline,
            "encrypted Collection preflight did not complete"
        );
        let pending = app
            .top_level_grid_view
            .take_collection_navigation_pending()
            .expect("accepted Collection request must remain pending");
        if let CollectionNavigationPending::Preflighting {
            request,
            watch,
            prepared,
            target_kind,
            cancel,
            receiver,
        } = pending
        {
            let ready = receiver
                .recv_timeout(Duration::from_secs(30))
                .expect("real encrypted archive preflight reply")
                .expect("encrypted archive preflight succeeds")
                .expect("encrypted first volume is an eligible target");
            assert!(matches!(
                ready.payload,
                CollectionNavigationPreflightPayload::ConvertiblePasswordRequired
            ));
            // Requeue the real worker result unchanged, as the existing EPUB
            // transfer regression does, then run the production commit boundary.
            let (sender, receiver) = std::sync::mpsc::channel();
            sender.send(Ok(Some(ready))).unwrap();
            app.top_level_grid_view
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
            app.poll_collection_navigation(ctx);
            let Some(HistoryNavigationTransition::Physical(request)) =
                app.top_level_grid_view.history_navigation_transition()
            else {
                panic!("password preflight must transfer to the typed physical continuation");
            };
            assert!(matches!(
                request.intent,
                PhysicalHistoryIntent::CollectionNavigation { .. }
            ));
            return;
        }
        app.top_level_grid_view
            .set_collection_navigation_pending(Some(pending));
        app.poll_collection_ui(ctx);
        app.poll_collection_navigation(ctx);
        std::thread::yield_now();
    }
}

fn password_dialog_frame(app: &mut App, ctx: &egui::Context, key: Option<egui::Key>) {
    let viewport = app.archive_convert_dialog_viewport().unwrap();
    ctx.run_pass(
        egui::RawInput {
            viewport_id: viewport,
            viewports: [
                (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                (
                    viewport,
                    egui::ViewportInfo {
                        parent: (viewport != egui::ViewportId::ROOT)
                            .then_some(egui::ViewportId::ROOT),
                        focused: Some(true),
                        ..Default::default()
                    },
                ),
            ]
            .into_iter()
            .collect(),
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
        },
        |ctx| {
            if viewport == egui::ViewportId::ROOT {
                app.render_main_conversion_dialogs(ctx);
            } else {
                app.show_archive_convert_dialog(ctx);
            }
        },
    )
    .drop_without_applying_deltas();
}

#[derive(Clone, Copy)]
enum CollectionArchiveExit1046 {
    Confirm,
    DialogCancel,
    SlideshowDialogCancel,
    IntentCancel,
    Stale,
    BackingFailure,
    Replacement,
}

fn collection_archive(exit: CollectionArchiveExit1046, password_required: bool, native: bool) {
    collection_archive_with_hydration(exit, password_required, native, None);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hydration1062 {
    Main,
    LinkedF12,
    Slideshow,
    TrueClose,
}

fn collection_archive_with_hydration(
    exit: CollectionArchiveExit1046,
    password_required: bool,
    native: bool,
    hydration: Option<Hydration1062>,
) {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join(if native {
        "01-metadata-only.mp4"
    } else {
        "01-first.png"
    });
    let ready = temp.path().join("00-ready");
    std::fs::create_dir(&ready).unwrap();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([80, 90, 100, 255]))
        .save(ready.join("page.png"))
        .unwrap();
    let second = temp.path().join(if password_required {
        "header-encrypted.part1.rar"
    } else {
        "02-solid.rar"
    });
    if native {
        std::fs::write(&first, b"metadata only; no player is created").unwrap();
    } else {
        image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 30, 40, 255]))
            .save(&first)
            .unwrap();
    }
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/archives");
    if password_required {
        for name in ["header-encrypted.part1.rar", "header-encrypted.part2.rar"] {
            std::fs::copy(
                fixtures
                    .join("rar-header-encrypted-multipart-legacy-cache")
                    .join(name),
                temp.path().join(name),
            )
            .unwrap();
        }
    } else {
        std::fs::copy(fixtures.join("multiwindow-rar-nav/02-solid.rar"), &second).unwrap();
    }
    let (mut env, client) = super::tests::start_ready_app(&temp.path().join("collection.db"));
    let app = &mut env.app;
    app.indexer_init.mark_unavailable_if_not_ready();
    app.active_quick_folder_slot = None;
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.book_nav_resume = crate::settings::ResumeMode::FromStart;
    app.settings.sidecar_backup_enabled = hydration.is_some();
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.page_turn_animation_enabled = false;
    app.settings
        .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
    let created = super::tests::recv(client.create_collection("section1046".into()).unwrap());
    let added = super::tests::recv(
        client
            .add_batch(
                created.collection_id(),
                created.revision(),
                vec![
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &ready,
                        CollectionResolvedKind::Folder,
                    )
                    .unwrap(),
                    crate::collection_store::CollectionRegistration::from_trusted_path(
                        &first,
                        if native {
                            CollectionResolvedKind::Video
                        } else {
                            CollectionResolvedKind::Image
                        },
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
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app.collection_catalog_contains(added.snapshot.collection_id()) {
        assert!(
            Instant::now() < deadline,
            "Collection catalog did not reach the committed revision"
        );
        app.poll_collection_ui(&ctx);
        std::thread::yield_now();
    }
    let prepared = super::tests::prepare_snapshot(&added.snapshot);
    app.top_level_grid_view.begin(
        TopLevelGridSurface::Collection(CollectionGridIdentity {
            collection_id: prepared.collection_id,
        }),
        None,
    );
    app.apply_collection_grid_prepared(Arc::clone(&prepared), None);
    app.finish_page_identity_preparation_for_test();
    let index = app
        .items
        .iter()
        .position(|item| item.drag_source_path() == Some(first.as_path()))
        .unwrap();
    app.selected = Some(index);
    app.fullscreen_idx = Some(index);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.native_video_in_window_active = false;
    app.video_presentation_transition
        .reset_stable(ViewerPresentation::Fullscreen);
    if hydration.is_some() {
        crate::app::source_texture_test_support::seed(app, &ctx, index);
        app.record_page_dims_for_spread(index, (900, 1300));
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
            owner: app.projected_viewer_context_id(),
            generation: app.fs_viewport_generation,
            recreate_after_hide: false,
        });
    }
    if hydration == Some(Hydration1062::LinkedF12) {
        app.settings.detached_viewer_enabled = true;
        app.viewer_presentation = ViewerPresentation::DetachedWindow;
        app.fs_viewport_output =
            Some(crate::app::ShownViewportOutput::Detached { window_id: 10622 });
        app.set_detached_window_binding_for_test(Some(10622));
        app.begin_active_detached_session(10622, crate::app::DetachedSource::Image);
        app.update_detached_window_runtime_flags(10622, true, "section1062_collection");
        app.mark_active_detached_viewport_rendered(&ctx);
    }
    let source = app.effective_folder();
    assert_eq!(
        app.native_video_fullscreen_active_for_main_backdrop(),
        native
    );
    if matches!(exit, CollectionArchiveExit1046::SlideshowDialogCancel)
        || hydration == Some(Hydration1062::Slideshow)
    {
        app.settings.slideshow_end_action = crate::settings::SlideshowEndAction::NextFolder;
        app.slideshow_playing = true;
        assert!(app.start_collection_slideshow_navigation(&ctx, index));
    } else {
        assert!(app.start_collection_outer_fullscreen_navigation(&ctx, index, true, false, false));
    }
    let sequence = app.top_level_grid_view.collection_navigation_sequence();
    if password_required {
        preserve_real_password_preflight(app, &ctx);
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app.archive_convert.as_ref().is_some_and(|state| {
        if password_required {
            matches!(state.phase, ArchiveConvertPhase::PasswordRequired { .. })
        } else {
            matches!(state.phase, ArchiveConvertPhase::Confirm { .. })
        }
    }) {
        assert!(
            Instant::now() < deadline,
            "Collection next book must reach its requested dialog phase"
        );
        tick(app, &ctx);
        std::thread::yield_now();
    }
    assert_eq!(app.fullscreen_idx, if native { None } else { Some(index) });
    assert_eq!(app.effective_folder(), source);
    assert_eq!(
        app.top_level_grid_view.collection_navigation_sequence(),
        sequence
    );
    let ArchiveConvertCompletionPolicy::StagedHistory(_, request_id) =
        app.archive_convert.as_ref().unwrap().completion
    else {
        panic!("Collection transfer must retain its staged physical owner");
    };
    let cancel = Arc::clone(&app.archive_convert.as_ref().unwrap().cancel);
    for _ in 0..3 {
        tick(app, &ctx);
        let Some(HistoryNavigationTransition::Physical(request)) =
            app.top_level_grid_view.history_navigation_transition()
        else {
            panic!("Collection request lost after native presentation close");
        };
        assert_eq!(request.request_id, request_id);
        assert!(matches!(
            request.phase,
            PhysicalHistoryPhase::ArchiveConverting
        ));
        let PhysicalHistoryIntent::CollectionNavigation { owner } = &request.intent else {
            panic!("typed Collection continuation must survive transfer");
        };
        assert!(owner.is_current(app));
        assert_eq!(
            app.collection_navigation_request_is_current(&owner.request),
            !native,
            "only native presentation close retires the original action"
        );
        assert!(app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_some());
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.archive_convert.is_some());
        if password_required {
            let state = app.archive_convert.as_ref().unwrap();
            assert!(matches!(
                state.phase,
                ArchiveConvertPhase::PasswordRequired { .. }
            ));
            assert_eq!(state.src_path, second);
            assert!(Arc::ptr_eq(&state.cancel, &cancel));
        }
        assert_eq!(
            app.archive_convert_dialog_viewport(),
            Some(if native || hydration == Some(Hydration1062::LinkedF12) {
                egui::ViewportId::ROOT
            } else {
                app.fullscreen_viewport_id()
            })
        );
    }
    if !matches!(exit, CollectionArchiveExit1046::Confirm) {
        match exit {
            CollectionArchiveExit1046::DialogCancel
            | CollectionArchiveExit1046::SlideshowDialogCancel => {
                password_dialog_frame(app, &ctx, Some(egui::Key::Escape))
            }
            CollectionArchiveExit1046::IntentCancel => app.cancel_collection_navigation_intent(),
            CollectionArchiveExit1046::Stale => {
                app.top_level_grid_view
                    .advance_collection_navigation_sequence();
            }
            CollectionArchiveExit1046::BackingFailure => {
                let Some(HistoryNavigationTransition::Physical(mut request)) =
                    app.top_level_grid_view.take_history_navigation_transition()
                else {
                    unreachable!()
                };
                let missing = temp.path().join("missing-converted.zip");
                request.phase = PhysicalHistoryPhase::ArchivePreflighting {
                    backing_path: missing.clone(),
                    preflight: app
                        .start_physical_history_preflight(
                            missing,
                            Some(CollectionResolvedKind::Zip),
                        )
                        .unwrap(),
                };
                app.top_level_grid_view
                    .set_history_navigation_transition(Some(
                        HistoryNavigationTransition::Physical(request),
                    ));
            }
            CollectionArchiveExit1046::Replacement => {
                // §1.1078 で変更（統括の判断 2026-12-15）: Q3/Q5 make visible
                // conversion modal. An automatic move must not discard an unanswered
                // confirmation; that interruption is not behavior to preserve. Stage 2
                // defaults to Convert, so only users choosing Ask see this question.
                // Refusal leaves A and its lock intact before replacement effects.
                app.fullscreen_idx = Some(index);
                let sequence = app.top_level_grid_view.collection_navigation_sequence();
                assert!(
                    !app.start_collection_outer_fullscreen_navigation(
                        &ctx, index, true, false, false
                    )
                );
                assert_eq!(
                    app.top_level_grid_view.collection_navigation_sequence(),
                    sequence
                );
                assert!(app.fs_nav_is_locked());
                assert!(!cancel.load(Ordering::Relaxed));
                assert!(matches!(
                    app.archive_convert.as_ref().unwrap().completion,
                    ArchiveConvertCompletionPolicy::StagedHistory(_, id) if id == request_id
                ));
                // Hidden scanning remains replaceable. Preserve the same accepted
                // owner while returning it to that phase, then acquire B normally.
                let state = app.archive_convert.as_mut().unwrap();
                state.phase = ArchiveConvertPhase::Scanning;
                state.suppress_confirm = true;
                assert!(!app.archive_convert_dialog_visible());
                assert!(
                    app.start_collection_outer_fullscreen_navigation(
                        &ctx, index, true, false, false
                    )
                );
                assert!(app.fs_nav_is_locked(), "A must not release B's new lock");
                let deadline = Instant::now() + Duration::from_secs(30);
                while !app.archive_convert.as_ref().is_some_and(|state| {
                    matches!(state.completion, ArchiveConvertCompletionPolicy::StagedHistory(_, id)
                        if id != request_id)
                        && matches!(state.phase, ArchiveConvertPhase::Confirm { .. })
                }) {
                    assert!(
                        Instant::now() < deadline,
                        "replacement B must reach confirmation"
                    );
                    tick(app, &ctx);
                    assert!(app.fs_nav_is_locked(), "old A must never unlock B");
                    std::thread::yield_now();
                }
            }
            CollectionArchiveExit1046::Confirm => unreachable!(),
        }
        if !matches!(exit, CollectionArchiveExit1046::Replacement) {
            let deadline = Instant::now() + Duration::from_secs(30);
            while app
                .top_level_grid_view
                .history_navigation_transition()
                .is_some()
                || app.archive_convert.is_some()
            {
                assert!(
                    Instant::now() < deadline,
                    "noncommit terminal must retire the request"
                );
                tick(app, &ctx);
                std::thread::yield_now();
            }
            assert!(cancel.load(Ordering::Relaxed));
            assert_eq!(app.effective_folder(), source);
            assert!(
                !app.fs_nav_is_locked(),
                "terminal must release its Collection lock"
            );
            assert!(
                app.fs_holdover_tex.is_none(),
                "terminal must discard its holdover"
            );
            assert!(!app.fs_navigation_sequence_blocks_new_target());
            // Native prompts closed the source presentation. Reopen that source
            // metadata-only, then use the real Ctrl+Up handler to visit a different book.
            app.fullscreen_idx = Some(index);
            app.handle_fullscreen_ctrl_nav_context(&ctx, index, false, false);
            assert!(
                app.top_level_grid_view.collection_navigation_pending(),
                "next Ctrl navigation must be accepted"
            );
        }
        // Late completion/cancel callbacks for A must not retire B or its lock.
        assert!(app.fs_nav_is_locked());
        app.complete_staged_history_archive_conversion(
            request_id,
            temp.path().join("late-old-result.zip"),
        );
        app.abort_staged_history_epub_conversion(app.viewer_context_main(), request_id);
        assert!(app.fs_nav_is_locked());
        if matches!(exit, CollectionArchiveExit1046::Replacement) {
            let Some(HistoryNavigationTransition::Physical(request)) =
                app.top_level_grid_view.history_navigation_transition()
            else {
                unreachable!()
            };
            assert_ne!(request.request_id, request_id);
            app.cancel_collection_navigation_intent();
            assert!(!app.fs_nav_is_locked());
            assert!(app.fs_holdover_tex.is_none());
            app.handle_fullscreen_ctrl_nav_context(&ctx, index, false, false);
            assert!(app.top_level_grid_view.collection_navigation_pending());
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.effective_folder().as_ref() != Some(&ready) || app.fullscreen_idx != Some(0) {
            assert!(
                Instant::now() < deadline,
                "next accepted book must land fullscreen"
            );
            tick(app, &ctx);
            std::thread::yield_now();
        }
        assert!(cancel.load(Ordering::Relaxed));
        assert!(matches!(&app.items[0], GridItem::Image(path) if path == &ready.join("page.png")));
    } else {
        if password_required {
            // Use the real ROOT password widget/Enter handler and real UnRAR
            // retry. No synthesized password phase, scan result, or summary.
            app.archive_convert.as_mut().unwrap().password_input = ENCRYPTED_PASSWORD.into();
            for _ in 0..3 {
                password_dialog_frame(app, &ctx, None);
            }
            password_dialog_frame(app, &ctx, Some(egui::Key::Enter));
            assert_eq!(
                app.archive_convert.as_ref().unwrap().password.as_deref(),
                Some(ENCRYPTED_PASSWORD)
            );
            assert!(Arc::ptr_eq(
                &app.archive_convert.as_ref().unwrap().cancel,
                &cancel
            ));
            let deadline = Instant::now() + Duration::from_secs(30);
            while !app
                .archive_convert
                .as_ref()
                .is_some_and(|state| matches!(state.phase, ArchiveConvertPhase::Confirm { .. }))
            {
                assert!(
                    Instant::now() < deadline,
                    "password retry must reach conversion confirmation"
                );
                tick(app, &ctx);
                std::thread::yield_now();
            }
            assert!(app.staged_archive_conversion_is_current(request_id));
        }
        app.confirm_archive_convert_for_test();
        if let Some(hydration) = hydration {
            // Progress only conversion and its physical adoption. Do not poll the
            // newly installed sidecar owner, even if its worker already replied.
            let deadline = Instant::now() + Duration::from_secs(30);
            while app.effective_folder().as_ref() != Some(&second) {
                assert!(
                    Instant::now() < deadline,
                    "Collection adoption did not complete"
                );
                app.service_archive_convert(&ctx);
                app.poll_open_path_classification(&ctx);
                app.poll_collection_history_transition(&ctx);
                std::thread::yield_now();
            }
            assert!(app.sidecar_restore_active());
            assert!(app.fullscreen_idx.is_none());
            assert!(app.fs_nav_after_pdf_enumerate.is_none());
            // The same typed owner is a grid continuation when its action is
            // OuterGrid. Restore it before any completion/presentation service.
            let action = app.with_sidecar_collection_owner_for_test(|owner| {
                std::mem::replace(
                    &mut owner.request.action,
                    CollectionNavigationAction::OuterGrid {
                        forward: true,
                        queued_steps: 0,
                    },
                )
            });
            assert!(
                !app.fs_nav_deferred_reopen_wait_active(),
                "grid continuation is not a fullscreen wait"
            );
            app.with_sidecar_collection_owner_for_test(|owner| owner.request.action = action);
            for _ in 0..2 {
                app.assert_navigation_hydration_viewport_for_test(&ctx);
                assert!(app.sidecar_restore_active());
                if hydration == Hydration1062::LinkedF12 {
                    assert_eq!(app.detached_viewer_window_id(), Some(10622));
                    assert_eq!(app.active_detached_window_id(), Some(10622));
                    assert!(!app.active_detached_window_is_closing());
                }
            }
            if hydration == Hydration1062::TrueClose {
                app.finish_fullscreen_navigation_for_true_close();
                assert!(!app.fs_nav_deferred_reopen_wait_active());
                assert!(app.sidecar_restore_active());
                while app.sidecar_restore_active() {
                    assert!(
                        Instant::now() < deadline,
                        "closed viewer hydration did not complete"
                    );
                    tick(app, &ctx);
                    std::thread::yield_now();
                }
                assert!(app.fullscreen_idx.is_none());
                app.shutdown_collection_runtime_for_exit();
                return;
            }
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.effective_folder().as_ref() != Some(&second) || app.fullscreen_idx != Some(0) {
            assert!(
                Instant::now() < deadline,
                "confirmed Collection target must land fullscreen"
            );
            tick(app, &ctx);
            std::thread::yield_now();
        }
        let expected_page = if password_required {
            "page.png"
        } else {
            "page01.png"
        };
        assert!(
            matches!(&app.items[0], GridItem::ZipImage { entry_name, .. } if entry_name == expected_page)
        );
        assert!(app.archive_convert.is_none());
        assert_eq!(
            app.viewer_presentation,
            if hydration == Some(Hydration1062::LinkedF12) {
                ViewerPresentation::DetachedWindow
            } else {
                ViewerPresentation::Fullscreen
            }
        );
        if hydration == Some(Hydration1062::Slideshow) {
            assert!(app.slideshow_playing);
        }
    }
    app.shutdown_collection_runtime_for_exit();
}

#[test]
fn section1062_collection_archive_hydration_keeps_fullscreen_and_holdover() {
    std::thread::spawn(|| {
        collection_archive_with_hydration(
            CollectionArchiveExit1046::Confirm,
            false,
            false,
            Some(Hydration1062::Main),
        )
    })
    .join()
    .unwrap();
}

#[test]
fn section1062_collection_archive_hydration_keeps_linked_f12() {
    std::thread::spawn(|| {
        collection_archive_with_hydration(
            CollectionArchiveExit1046::Confirm,
            false,
            false,
            Some(Hydration1062::LinkedF12),
        )
    })
    .join()
    .unwrap();
}

#[test]
fn section1062_collection_archive_hydration_resumes_slideshow() {
    std::thread::spawn(|| {
        collection_archive_with_hydration(
            CollectionArchiveExit1046::Confirm,
            false,
            false,
            Some(Hydration1062::Slideshow),
        )
    })
    .join()
    .unwrap();
}

#[test]
fn section1062_collection_archive_hydration_true_close_consumes_reopen() {
    std::thread::spawn(|| {
        collection_archive_with_hydration(
            CollectionArchiveExit1046::Confirm,
            false,
            false,
            Some(Hydration1062::TrueClose),
        )
    })
    .join()
    .unwrap();
}

#[test]
fn section1046_native_collection_request_survives_next_frame_and_lands() {
    collection_archive(CollectionArchiveExit1046::Confirm, false, true);
}

#[test]
fn section1046_native_collection_explicit_cancel_retires_transferred_request() {
    collection_archive(CollectionArchiveExit1046::IntentCancel, false, true);
}

#[test]
fn section1046_native_collection_password_survives_next_frame_and_lands() {
    // Before r2, the real ConvertiblePasswordRequired payload takes the untyped owner path.
    collection_archive(CollectionArchiveExit1046::Confirm, true, true);
}

#[test]
fn section1046_native_collection_password_cancel_retires_transferred_request() {
    // Before r2, native close invalidates the password owner before explicit cancellation.
    collection_archive(CollectionArchiveExit1046::DialogCancel, true, true);
}

#[test]
fn section1046_native_collection_confirm_cancel_unlocks_and_accepts_next_book() {
    // Before this fix StagedHistory cancellation leaves the Collection lock/holdover behind.
    collection_archive(CollectionArchiveExit1046::DialogCancel, false, true);
}

#[test]
fn section1046_still_collection_dialog_cancel_unlocks_and_accepts_next_book() {
    // Before this fix both Confirm and PasswordRequired strand still-fullscreen Ctrl navigation.
    for password in [false, true] {
        collection_archive(CollectionArchiveExit1046::DialogCancel, password, false);
    }
}

#[test]
fn section1046_collection_failure_and_stale_release_owned_lock() {
    // Before this fix noncommit cleanup only recognizes requests with a DFS continuation.
    for exit in [
        CollectionArchiveExit1046::Stale,
        CollectionArchiveExit1046::BackingFailure,
    ] {
        collection_archive(exit, false, true);
    }
}

#[test]
fn section1046_collection_replacement_keeps_new_lock_and_ignores_old_completion() {
    // After adding Collection cleanup, acquiring B before retiring A would unlock B.
    collection_archive(CollectionArchiveExit1046::Replacement, false, false);
}

fn collection_continuation_accepted_before_confirm(needs_modal: bool) {
    use crate::app::ViewerNavigationScope;
    use crate::ui_dialogs::archive_convert::{ArchiveConvertMsg, ArchiveScanOutcome};
    use std::sync::{atomic::AtomicBool, mpsc};

    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("00-origin.png");
    image::RgbaImage::from_pixel(2, 2, image::Rgba([30, 60, 90, 255]))
        .save(&first)
        .unwrap();
    let target = temp.path().join(if needs_modal {
        "01-password.pdf"
    } else {
        "01-readable.zip"
    });
    if needs_modal {
        std::fs::write(&target, b"%PDF-1.4\n").unwrap();
    } else {
        super::tests::write_single_page_zip(&target, "prepared.jpg");
    }
    let pdf_pool = needs_modal.then(|| crate::pdf_loader::TestPdfEnumeratePool::new(&target));
    let (mut env, client) = super::tests::start_ready_app(&temp.path().join("collection.db"));
    let app = &mut env.app;
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.page_turn_animation_enabled = false;
    app.settings
        .set_archive_file_handling(crate::settings::ArchiveFileHandling::Ask);
    let created = super::tests::recv(
        client
            .create_collection("accepted before confirm".into())
            .unwrap(),
    );
    let added = super::tests::recv(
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
                        &target,
                        if needs_modal {
                            CollectionResolvedKind::Pdf
                        } else {
                            CollectionResolvedKind::Zip
                        },
                    )
                    .unwrap(),
                ],
            )
            .unwrap(),
    );
    let ctx = egui::Context::default();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !app.collection_catalog_contains(added.snapshot.collection_id()) {
        assert!(Instant::now() < deadline, "Collection catalog");
        app.poll_collection_ui(&ctx);
        std::thread::yield_now();
    }
    let prepared = super::tests::prepare_snapshot(&added.snapshot);
    let context = app.build_window_context_for_test(104678, |owner| {
        owner.navigation_scope = ViewerNavigationScope::CollectionRoot;
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        owner.top_level_grid_view.begin(
            TopLevelGridSurface::Collection(CollectionGridIdentity {
                collection_id: prepared.collection_id,
            }),
            None,
        );
        owner.apply_collection_grid_prepared(Arc::clone(&prepared), None);
        owner.finish_page_identity_preparation_for_test();
        let index = owner
            .items
            .iter()
            .position(|item| item.drag_source_path() == Some(first.as_path()))
            .unwrap();
        owner.selected = Some(index);
        owner.fullscreen_idx = Some(index);
        crate::app::source_texture_test_support::seed(owner, &ctx, index);
        assert!(
            owner.start_collection_outer_fullscreen_navigation(&ctx, index, true, false, false)
        );
        assert!(owner.fs_nav_is_locked());
    });
    // B enters through the real new-request handler before A exists. Hold only
    // its actual worker reply, retaining its request/watch/cancel/source proofs.
    let pending = loop {
        assert!(
            Instant::now() < deadline,
            "B must reach its accepted preflight"
        );
        let preflight = app.with_window_context_for_test(context, |owner| {
            let pending = owner
                .top_level_grid_view
                .take_collection_navigation_pending();
            match pending {
                Some(pending @ CollectionNavigationPending::Preflighting { .. }) => Some(pending),
                pending => {
                    owner
                        .top_level_grid_view
                        .set_collection_navigation_pending(pending);
                    owner.poll_collection_navigation(&ctx);
                    None
                }
            }
        });
        if let Some(pending) = preflight {
            break pending;
        }
        std::thread::yield_now();
    };
    let CollectionNavigationPending::Preflighting {
        request,
        watch,
        prepared,
        target_kind,
        cancel,
        receiver,
    } = pending
    else {
        unreachable!()
    };
    if let Some(pool) = &pdf_pool {
        let job = pool.take();
        assert_eq!(job.priority(), crate::pdf_loader::JobPriority::Critical);
        job.fail(crate::pdf_loader::PdfReadError::PasswordRequired);
    }
    let ready = receiver
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(ready.target.source_path, target);
    assert!(matches!(
        (&ready.payload, needs_modal),
        (
            CollectionNavigationPreflightPayload::PdfPasswordRequired,
            true
        ) | (CollectionNavigationPreflightPayload::Zip(_), false)
    ));
    let sequence = request.origin.intent_sequence;
    let revision = prepared.collection_revision;
    app.with_window_context_for_test(context, |owner| {
        assert!(owner.collection_navigation_request_is_current(&request));
        assert!(owner.collection_navigation_exact_target_is_current(
            &request,
            &prepared,
            &ready.target
        ));
        assert!(request.root_thumbnail_sources.is_some());
        assert!(
            request.navigation.is_none(),
            "B owns its independent viewer"
        );
        let (sender, receiver) = mpsc::channel();
        sender.send(Ok(Some(ready))).unwrap();
        owner
            .top_level_grid_view
            .set_collection_navigation_pending(Some(CollectionNavigationPending::Preflighting {
                request,
                watch,
                prepared,
                target_kind,
                cancel,
                receiver,
            }));
    });

    // A now reaches a genuine visible Confirm through its normal archive service.
    let source_a = temp.path().join("A.7z");
    std::fs::write(&source_a, b"controlled archive scan").unwrap();
    assert!(app.request_archive_convert(
        source_a.clone(),
        crate::archive_converter::ArchiveFormat::SevenZ,
        false,
        crate::app::StartupListIntent::ExplicitList,
    ));
    let state = app.archive_convert.as_mut().unwrap();
    state
        .cancel
        .store(true, std::sync::atomic::Ordering::Relaxed);
    let cancel_a = Arc::new(AtomicBool::new(false));
    state.cancel = Arc::clone(&cancel_a);
    let (sender_a, receiver_a) = mpsc::channel();
    state.rx = receiver_a;
    sender_a
        .send(ArchiveConvertMsg::ScanDone(Ok(
            ArchiveScanOutcome::NeedsConversion {
                source: source_a.clone(),
                summary: crate::archive_converter::ArchiveImageSummary {
                    image_count: 1,
                    total_uncompressed_bytes: 1,
                    nested_archive_count: 0,
                },
            },
        )))
        .unwrap();
    app.service_archive_convert(&ctx);
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Confirm { .. }
    ));
    assert!(app.document_open_modal_admission_blocked());
    let main_before = (
        app.current_folder.clone(),
        app.items.clone(),
        app.items_generation,
        app.fullscreen_idx,
    );
    app.with_window_context_for_test(context, |owner| {
        let before = (
            owner.current_folder.clone(),
            owner.items.clone(),
            owner.items_generation,
            owner.fullscreen_idx,
            owner.selected,
            owner.top_level_grid_view.generation(),
        );
        let Some(CollectionNavigationPending::Preflighting {
            request,
            prepared,
            cancel,
            ..
        }) = owner
            .top_level_grid_view
            .collection_navigation_pending_for_test()
        else {
            panic!("B keeps its accepted request");
        };
        assert_eq!(request.origin.intent_sequence, sequence);
        assert_eq!(prepared.collection_revision, revision);
        assert!(owner.collection_navigation_request_is_current(request));
        let cancel_b = Arc::clone(cancel);
        assert!(!cancel_b.load(std::sync::atomic::Ordering::Acquire));
        // A newly pressed C is refused, without replacing the already accepted B.
        assert!(!owner.start_collection_outer_fullscreen_navigation(
            &ctx,
            before.3.unwrap(),
            true,
            false,
            false
        ));
        assert_eq!(
            owner.top_level_grid_view.collection_navigation_sequence(),
            sequence
        );
        assert!(!cancel_b.load(std::sync::atomic::Ordering::Acquire));
        owner.fs_feedback_toast = None;
        owner.poll_collection_navigation(&ctx);
        assert!(!owner.top_level_grid_view.collection_navigation_pending());
        assert!(owner.pdf_password_request.is_none());
        if needs_modal {
            assert_eq!(
                (
                    owner.current_folder.clone(),
                    owner.items.clone(),
                    owner.items_generation,
                    owner.fullscreen_idx,
                    owner.selected,
                    owner.top_level_grid_view.generation()
                ),
                before
            );
            assert!(!owner.fs_nav_is_locked());
            assert!(owner.fs_holdover_tex.is_none());
            assert!(
                owner.fs_feedback_toast.is_some(),
                "B ends with the modal refusal"
            );
        } else {
            assert_eq!(owner.current_folder.as_ref(), Some(&target));
            assert!(owner.items.iter().any(|item| item.name() == "prepared.jpg"));
            assert!(owner.items_generation > before.2);
            assert!(
                owner.zip_enumerate_pending.is_none(),
                "B reuses the accepted prepared payload"
            );
        }
    });
    assert_eq!(
        (
            app.current_folder.clone(),
            app.items.clone(),
            app.items_generation,
            app.fullscreen_idx
        ),
        main_before
    );
    let state = app.archive_convert.as_ref().unwrap();
    assert_eq!(state.src_path, source_a);
    assert!(Arc::ptr_eq(&state.cancel, &cancel_a));
    assert!(!cancel_a.load(std::sync::atomic::Ordering::Relaxed));
    assert!(matches!(state.phase, ArchiveConvertPhase::Confirm { .. }));
    app.cancel_archive_convert_for_navigation("accepted-before-confirm cleanup");
    app.shutdown_collection_runtime_for_exit();
}

#[test]
fn section1078_collection_continuation_accepted_before_confirm_adopts_readable_target() {
    collection_continuation_accepted_before_confirm(false);
}

#[test]
fn section1078_collection_continuation_accepted_before_confirm_refuses_new_modal_without_closing() {
    collection_continuation_accepted_before_confirm(true);
}

#[test]
fn section1046_collection_slideshow_dialog_cancel_unlocks_and_accepts_next_book() {
    // Before this fix a promoted Slideshow outer action also loses its lock's terminal owner.
    collection_archive(
        CollectionArchiveExit1046::SlideshowDialogCancel,
        false,
        false,
    );
}
