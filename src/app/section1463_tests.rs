//! Request, creation and ownership regressions. No native host or desktop input is used.
use super::detached_window_manager::DetachedWindowPurpose;
use super::external_open::{MainReturn, ViewerOpenOrigin, ViewerOpenSelection};
use super::tests::phase_c_support::{AppTestEnv, setup_app};
use super::*;

const PREVIOUS: u64 = 1_463_001;

fn fixture() -> AppTestEnv {
    let mut app = setup_app();
    app.initialized = true;
    app.window_visible = true;
    app.active_quick_folder_slot = None;
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    let folder = app.tmp.path().join("section1463");
    std::fs::create_dir(&folder).unwrap();
    for name in ["a.png", "b.png"] {
        image::RgbaImage::new(2, 2).save(folder.join(name)).unwrap();
    }
    app.current_folder = Some(folder.clone());
    app.items = vec![
        GridItem::Image(folder.join("a.png")),
        GridItem::Image(folder.join("b.png")),
    ];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.image_metas = vec![None; 2];
    app.visible_indices = vec![0, 1];
    app.selected = Some(0);
    app.page_identity_index = Arc::new(file_type_resume::PreparedPageIdentityIndex::prepare(
        &app.items,
        None,
        app.settings.file_type_visibility.clone(),
    ));
    for idx in 0..2 {
        app.adjustment_page_params
            .insert(idx, crate::adjustment::AdjustParams::default());
        app.fs_cache.insert(idx, FsCacheEntry::Failed);
    }
    app
}

fn received() -> ViewerOpenRequest {
    ViewerOpenRequest::new(ViewerOpenIntent::ExternalViewReceived { placement: None })
}

fn adopted(main_return: MainReturn) -> ViewerOpenRequest {
    received().adopt_external_view(main_return)
}

fn install_previous(app: &mut App, main_return: MainReturn) {
    app.detached_window_manager
        .create_with_purpose(
            PREVIOUS,
            false,
            DetachedWindowPurpose::BrowserView,
            main_return,
            crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
        )
        .unwrap();
    app.build_window_context_for_test(PREVIOUS, |owner| {
        owner.fs_cache.insert(77, FsCacheEntry::Failed);
    });
}

fn pending_request(app: &App) -> ViewerOpenRequest {
    app.startup_open_path_resolve_pending
        .as_ref()
        .expect("admitted resolver")
        .owner
        .viewer_open_adoption()
        .request()
        .unwrap()
}

fn current_window(app: &App) -> u64 {
    app.detached_viewer_window_id()
        .or_else(|| app.active_detached_window_id())
        .expect("current viewer window")
}

fn with_current_reader<R>(app: &mut App, f: impl FnOnce(&mut App) -> R) -> R {
    let context = app
        .active_viewer_context_id()
        .unwrap_or_else(|| app.viewer_context_main());
    app.with_viewer_context(context, f).unwrap()
}

fn start(app: &mut App, request: ViewerOpenRequest, source: StartupOpenPathSource) {
    let path = app.current_folder.as_ref().unwrap().join("b.png");
    app.start_startup_open_request_with_navigation(
        ExplicitOpenPath::new(path, request),
        source,
        &egui::Context::default(),
        None,
    );
}

#[test]
fn section1463_adoption_retains_id_placement_selection_and_main_prepared_return() {
    for main_return in [
        MainReturn::Keep,
        MainReturn::Tray,
        MainReturn::Minimize,
        MainReturn::NotRunning,
    ] {
        let original = received();
        let request = original.adopt_external_view(main_return);
        assert_eq!(request.id(), original.id());
        assert_eq!(
            request.intent,
            ViewerOpenIntent::ExternalView {
                placement: None,
                main_return
            }
        );
        let adoption = ViewerOpenAdoption::requested(request)
            .explicit_file()
            .after_main_preparation();
        assert_eq!(adoption.request(), Some(request));
        assert!(adoption.owns_file_selection());
        assert!(!adoption.needs_main_preparation());
        let seed = DetachedWindowSeed::for_adoption(adoption);
        assert_eq!(seed.purpose, DetachedWindowPurpose::BrowserView);
        assert_eq!(seed.placement, None);
        assert_eq!(seed.main_return, main_return);
        assert_eq!(adoption.context_continuation().request(), Some(request));
    }
}

#[test]
fn section1463_admission_decides_at_acceptance_and_transfers_previous_responsibility() {
    for main_return in [
        MainReturn::Tray,
        MainReturn::Minimize,
        MainReturn::NotRunning,
    ] {
        let mut app = fixture();
        install_previous(&mut app, main_return);
        let previous_context = app.locate_window_context(PREVIOUS).unwrap().0;
        let previous = app
            .with_viewer_context(previous_context, |owner| {
                (owner.items_generation, Arc::clone(&owner.cancel_token))
            })
            .unwrap();
        let request = received();
        start(&mut app, request, StartupOpenPathSource::Activation);
        assert_eq!(
            pending_request(&app),
            request.adopt_external_view(main_return)
        );
        assert_eq!(
            app.detached_window_manager
                .runtime(PREVIOUS)
                .unwrap()
                .main_return(),
            MainReturn::Keep
        );
        assert_eq!(
            app.detached_window_manager
                .runtime(PREVIOUS)
                .unwrap()
                .purpose(),
            DetachedWindowPurpose::BrowserView
        );
        app.with_viewer_context(previous_context, |owner| {
            assert_eq!(owner.items_generation, previous.0);
            assert!(Arc::ptr_eq(&owner.cancel_token, &previous.1));
            assert!(matches!(
                owner.fs_cache.get(&77),
                Some(FsCacheEntry::Failed)
            ));
        })
        .unwrap();
    }
}

#[test]
fn section1463_admission_initial_startup_and_visible_main_choose_distinct_returns() {
    for (source, expected) in [
        (
            StartupOpenPathSource::InitialStartup,
            MainReturn::NotRunning,
        ),
        (StartupOpenPathSource::Activation, MainReturn::Keep),
    ] {
        let mut app = fixture();
        app.window_visible = true;
        let request = received();
        start(&mut app, request, source);
        assert_eq!(pending_request(&app), request.adopt_external_view(expected));
    }
}

#[test]
fn section1463_normal_explicit_admission_relinquishes_external_return_without_relabeling() {
    for source in [
        StartupOpenPathSource::Activation,
        StartupOpenPathSource::Agent,
    ] {
        let mut app = fixture();
        install_previous(&mut app, MainReturn::Tray);
        let request = ViewerOpenRequest::preferences();
        start(&mut app, request, source);
        assert_eq!(pending_request(&app), request);
        let runtime = app.detached_window_manager.runtime(PREVIOUS).unwrap();
        assert_eq!(runtime.main_return(), MainReturn::Keep);
        assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
        assert!(app.locate_window_context(PREVIOUS).is_some());
    }
}

#[test]
fn section1463_document_modal_requeues_received_intent_until_the_latest_acceptance() {
    let mut app = fixture();
    install_previous(&mut app, MainReturn::Tray);
    let epub = app.tmp.path().join("confirm.epub");
    std::fs::write(&epub, b"book").unwrap();
    assert_eq!(
        app.route_pdf_open_failure(
            OpenRequestOwner::Navigation,
            &epub,
            PdfOpenFailure::NotConverted,
            StartupListIntent::ExplicitList
        ),
        PdfOpenFailureRoute::ConversionDialogOpened
    );
    let old = received();
    let latest = received();
    let path = app.current_folder.as_ref().unwrap().join("b.png");
    for request in [old, latest] {
        app.activation_open_path_tx
            .send(
                crate::single_instance::ActivationOpenPath::received_with_request(
                    path.clone(),
                    app.remote_session_handle(),
                    request,
                ),
            )
            .unwrap();
    }
    let ctx = egui::Context::default();
    app.poll_activation_open_paths(&ctx);
    assert!(app.startup_open_path_resolve_pending.is_none());
    // Document-modal admission leaves the channel intact. Latest-wins selection
    // happens only after the dialog releases admission, before actual adoption.
    let queued_old = app.activation_open_path_rx.try_recv().unwrap();
    let queued_latest = app.activation_open_path_rx.try_recv().unwrap();
    assert_eq!(queued_old.request, old);
    assert_eq!(queued_latest.request, latest);
    assert!(app.activation_open_path_rx.try_recv().is_err());
    assert_eq!(
        app.detached_window_manager
            .runtime(PREVIOUS)
            .unwrap()
            .main_return(),
        MainReturn::Tray
    );
    app.activation_open_path_tx.send(queued_old).unwrap();
    app.activation_open_path_tx.send(queued_latest).unwrap();
    app.finish_epub_convert(crate::ui_dialogs::epub_convert::EpubConvertExit::Abort);
    app.poll_activation_open_paths(&ctx);
    assert_eq!(
        pending_request(&app),
        latest.adopt_external_view(MainReturn::Tray)
    );
    assert_eq!(
        app.detached_window_manager
            .runtime(PREVIOUS)
            .unwrap()
            .main_return(),
        MainReturn::Keep
    );
}

#[test]
fn section1463_epub_delete_requeues_received_intent_without_consuming_previous_return() {
    let mut app = fixture();
    install_previous(&mut app, MainReturn::Minimize);
    let epub = app.tmp.path().join("deleting.epub");
    std::fs::write(&epub, b"book").unwrap();
    let lease = crate::pdf_loader::acquire_epub_delete_coverage(&epub).unwrap();
    let request = received();
    app.start_startup_open_request_with_navigation(
        ExplicitOpenPath::new(epub, request),
        StartupOpenPathSource::Activation,
        &egui::Context::default(),
        None,
    );
    assert!(app.startup_open_path_resolve_pending.is_none());
    let requeued = app.activation_open_path_rx.try_recv().unwrap();
    assert_eq!(requeued.request, request);
    assert_eq!(
        app.detached_window_manager
            .runtime(PREVIOUS)
            .unwrap()
            .main_return(),
        MainReturn::Minimize
    );
    drop(lease);
    app.activation_open_path_tx.send(requeued).unwrap();
    app.poll_activation_open_paths(&egui::Context::default());
    assert_eq!(
        pending_request(&app),
        request.adopt_external_view(MainReturn::Minimize)
    );
}

#[test]
fn section1463_external_none_uses_saved_geometry_and_decorated_linked_or_independent_window() {
    for multiple in [false, true] {
        for enabled in [false, true] {
            let mut app = fixture();
            app.settings.detached_viewer_open_images_in_window = multiple;
            app.settings.detached_viewer_enabled = enabled;
            let saved = app.default_detached_viewer_window_placement();
            app.settings.detached_viewer_window_physical_placement = Some(saved);
            let request = adopted(MainReturn::Tray);
            app.open_fullscreen_with_adoption(
                1,
                HistoryTrigger::UserChosen,
                None,
                ViewerOpenAdoption::requested(request).explicit_file(),
            );
            let id = current_window(&app);
            let runtime = app.detached_window_manager.runtime(id).unwrap();
            assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
            assert_eq!(runtime.main_return(), MainReturn::Tray);
            assert_eq!(runtime.linked, !multiple);
            assert_eq!(runtime.placement, Some(saved));
            with_current_reader(&mut app, |reader| {
                assert_eq!(
                    reader.viewer_presentation,
                    ViewerPresentation::DetachedWindow
                );
                assert!(!reader.detached_viewer_borderless_fullscreen);
            });
            assert_eq!(app.settings.detached_viewer_enabled, enabled);
            assert_eq!(
                app.settings.detached_viewer_window_physical_placement,
                Some(saved)
            );
        }
    }
}

#[test]
fn section1463_media_direct_adoption_forces_detached_for_every_window_preference() {
    for audio in [false, true] {
        for multiple in [false, true] {
            for media_window in [false, true] {
                for f12 in [false, true] {
                    let mut app = fixture();
                    let ctx = egui::Context::default();
                    let root = app.tmp.path().to_path_buf();
                    detached_media_exchange_tests::install_items(&mut app, &ctx, &root, audio);
                    app.settings.detached_viewer_open_images_in_window = multiple;
                    app.settings.fullfeature_media_window = media_window;
                    app.settings.detached_viewer_enabled = f12;
                    let request = adopted(MainReturn::Minimize);
                    app.open_fullscreen_with_adoption(
                        0,
                        HistoryTrigger::UserChosen,
                        None,
                        ViewerOpenAdoption::requested(request).explicit_file(),
                    );
                    let id = current_window(&app);
                    let runtime = app.detached_window_manager.runtime(id).unwrap();
                    assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
                    assert_eq!(
                        runtime.placement_origin(),
                        crate::app::detached_window_manager::DetachedPlacementOrigin::Saved
                    );
                    assert_eq!(runtime.main_return(), MainReturn::Minimize);
                    assert_eq!(
                        runtime.linked,
                        !app.settings.effective_media_in_media_window()
                    );
                    with_current_reader(&mut app, |reader| {
                        assert_eq!(
                            reader.viewer_presentation,
                            ViewerPresentation::DetachedWindow
                        );
                        assert_eq!(reader.fullscreen_idx, Some(0));
                        assert!(!reader.detached_viewer_borderless_fullscreen);
                    });
                }
            }
        }
    }
}

#[test]
fn section1463_creation_rejects_conflicting_purpose_or_return_without_mutating_runtime() {
    for conflicting_purpose in [false, true] {
        let mut app = fixture();
        let id = PREVIOUS;
        app.detached_window_manager
            .create_with_purpose(
                id,
                true,
                DetachedWindowPurpose::BrowserView,
                MainReturn::Tray,
                crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
            )
            .unwrap();
        assert!(
            app.detached_window_manager
                .create_with_purpose(
                    id,
                    true,
                    DetachedWindowPurpose::BrowserView,
                    MainReturn::Tray,
                    crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
                )
                .is_ok()
        );
        let result = app.detached_window_manager.create_with_purpose(
            id,
            true,
            if conflicting_purpose {
                DetachedWindowPurpose::Normal
            } else {
                DetachedWindowPurpose::BrowserView
            },
            if conflicting_purpose {
                MainReturn::Tray
            } else {
                MainReturn::Keep
            },
            crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
        );
        assert!(result.is_err());
        let runtime = app.detached_window_manager.runtime(id).unwrap();
        assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
        assert_eq!(runtime.main_return(), MainReturn::Tray);
    }
}

#[test]
fn section1463_relinquishing_return_is_one_shot_and_preserves_normal_windows() {
    let mut app = fixture();
    install_previous(&mut app, MainReturn::NotRunning);
    app.detached_window_manager
        .create_with_purpose(
            PREVIOUS + 1,
            true,
            DetachedWindowPurpose::Normal,
            MainReturn::Keep,
            crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
        )
        .unwrap();
    assert_eq!(
        app.detached_window_manager.relinquish_main_return(),
        Some(MainReturn::NotRunning)
    );
    assert_eq!(app.detached_window_manager.relinquish_main_return(), None);
    assert_eq!(app.detached_window_manager.ids().len(), 2);
    assert_eq!(
        app.detached_window_manager
            .runtime(PREVIOUS)
            .unwrap()
            .purpose(),
        DetachedWindowPurpose::BrowserView
    );
    assert_eq!(
        app.detached_window_manager
            .runtime(PREVIOUS + 1)
            .unwrap()
            .purpose(),
        DetachedWindowPurpose::Normal
    );
}

#[test]
fn section1463_unsupported_request_conversion_keeps_id_origin_and_exact_selection() {
    for origin in [
        ViewerOpenOrigin::MainNew,
        ViewerOpenOrigin::MainPrepared,
        ViewerOpenOrigin::ContextContinuation,
    ] {
        for unsupported in ["folder", "zip", "pdf"] {
            let mut app = fixture();
            let path = app.tmp.path().join("unsupported");
            app.items[1] = match unsupported {
                "folder" => GridItem::Folder(path),
                "zip" => GridItem::ZipFile(path.with_extension("zip")),
                "pdf" => GridItem::PdfFile(path.with_extension("pdf")),
                _ => unreachable!(),
            };
            assert!(!app.viewer_item_supports_session(1));
            let request = adopted(MainReturn::Tray);
            let adoption = ViewerOpenAdoption::Requested {
                request,
                origin,
                selection: ViewerOpenSelection::ExplicitFile,
            };
            let folder = app.current_folder.clone().unwrap();
            let _rx = app.activate_live_sidecar_restore_for_test(folder);
            let ctx = egui::Context::default();
            app.edit_preview_repaint_ctx = Some(ctx.clone());
            let output = ctx.run_pass(Default::default(), |_| {
                app.open_fullscreen_with_adoption(1, HistoryTrigger::UserChosen, None, adoption);
                let converted = app
                    .sidecar_restore
                    .as_ref()
                    .unwrap()
                    .viewer_open_adoption_for_test()
                    .unwrap();
                assert_eq!(converted, adoption.with_preferences());
                assert_eq!(converted.request().unwrap().id(), request.id());
                assert_eq!(
                    converted.request().unwrap().intent,
                    ViewerOpenIntent::Preferences
                );
                assert!(converted.owns_file_selection());
                // The deferred owner re-enters the same presentation boundary with the converted value.
                app.open_fullscreen_with_adoption(1, HistoryTrigger::UserChosen, None, converted);
            });
            assert_eq!(root_focus_count(&output), 1, "{origin:?}/{unsupported}");
            assert!(app.detached_window_manager.is_empty());
            output.drop_without_applying_deltas();
        }
    }
}

fn root_focus_count(output: &egui::FullOutput) -> usize {
    output
        .viewport_output
        .get(&egui::ViewportId::ROOT)
        .map_or(0, |viewport| {
            viewport
                .commands
                .iter()
                .filter(|command| matches!(command, egui::ViewportCommand::Focus))
                .count()
        })
}

fn close_owner(main_return: MainReturn, cause: ViewerCloseCause) -> DetachedCloseOwner {
    DetachedCloseOwner {
        placement_origin: crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
        lease: App::detached_session_lease(PREVIOUS),
        purpose: DetachedWindowPurpose::BrowserView,
        main_return,
        cause,
    }
}

#[test]
fn section1463_close_return_table_uses_replaced_effects_once_without_root_focus() {
    use super::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    for tray_enabled in [false, true] {
        for main_return in [
            MainReturn::Keep,
            MainReturn::Tray,
            MainReturn::Minimize,
            MainReturn::NotRunning,
        ] {
            let mut app = fixture();
            app.settings.minimize_to_tray_on_close = tray_enabled;
            app.tray_controller =
                tray_enabled.then(crate::tray::TrayController::controller_for_test);
            let effects = MainReturnEffectsGuard::install();
            let owner = close_owner(main_return, ViewerCloseCause::User);
            let ctx = egui::Context::default();
            let output = ctx.run_pass(Default::default(), |ctx| {
                assert_eq!(
                    app.apply_detached_close_batch(ctx, &[owner], "section1463_table"),
                    main_return != MainReturn::Keep
                );
            });
            let expected = match main_return {
                MainReturn::Keep => vec![],
                MainReturn::Tray | MainReturn::NotRunning if tray_enabled => {
                    vec![MainReturnAction::HideToTray]
                }
                _ => vec![MainReturnAction::Minimize],
            };
            assert_eq!(
                effects.actions(),
                expected,
                "{main_return:?}/{tray_enabled}"
            );
            assert!(
                !output
                    .viewport_output
                    .get(&egui::ViewportId::ROOT)
                    .is_some_and(|viewport| viewport.commands.iter().any(|command| matches!(
                        command,
                        egui::ViewportCommand::Focus | egui::ViewportCommand::Minimized(_)
                    )))
            );
            output.drop_without_applying_deltas();
        }
    }
}

#[test]
fn section1463_non_user_close_never_returns_main_and_keep_batch_keeps_existing_focus() {
    use super::detached_close::MainReturnEffectsGuard;
    for cause in [
        ViewerCloseCause::Replaced,
        ViewerCloseCause::BrowserReplacement,
        ViewerCloseCause::DetachedToggle,
        ViewerCloseCause::RemoteAcquire,
        ViewerCloseCause::AppExit,
    ] {
        let mut app = fixture();
        let effects = MainReturnEffectsGuard::install();
        let ctx = egui::Context::default();
        assert!(!app.apply_detached_close_batch(
            &ctx,
            &[close_owner(MainReturn::Tray, cause)],
            "section1463_non_user"
        ));
        assert!(!app.apply_detached_close_batch(
            &ctx,
            &[close_owner(MainReturn::Keep, ViewerCloseCause::User)],
            "section1463_keep"
        ));
        assert!(effects.actions().is_empty());
    }
}

#[test]
fn section1463_return_batch_suppresses_normal_focus_and_uses_owner_after_runtime_retirement() {
    use super::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    let mut app = fixture();
    install_previous(&mut app, MainReturn::Tray);
    let responsible = app
        .capture_detached_close_owner(
            App::detached_session_lease(PREVIOUS),
            ViewerCloseCause::User,
        )
        .unwrap();
    app.finish_detached_close_owner(responsible, "section1463_retire");
    assert!(app.detached_window_manager.runtime(PREVIOUS).is_none());
    let normal = DetachedCloseOwner {
        placement_origin: crate::app::detached_window_manager::DetachedPlacementOrigin::Requested,
        lease: App::detached_session_lease(PREVIOUS + 1),
        purpose: DetachedWindowPurpose::Normal,
        cause: ViewerCloseCause::User,
        main_return: MainReturn::Keep,
    };
    let effects = MainReturnEffectsGuard::install();
    app.settings.minimize_to_tray_on_close = true;
    app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
    assert!(app.apply_detached_close_batch(
        &egui::Context::default(),
        &[normal, responsible],
        "section1463_batch"
    ));
    assert_eq!(effects.actions(), vec![MainReturnAction::HideToTray]);
    assert!(!app.apply_detached_close_batch(
        &egui::Context::default(),
        &[normal],
        "section1463_normal"
    ));
    assert_eq!(effects.actions().len(), 1);
}

#[test]
fn section1463_remaining_window_or_main_media_causes_minimize_and_preserves_its_resources() {
    use super::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    for remaining in ["normal", "parked_live", "main_video", "main_audio_mode"] {
        let mut app = fixture();
        app.settings.minimize_to_tray_on_close = true;
        app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        let mut sibling = None;
        if matches!(remaining, "normal" | "parked_live") {
            app.detached_window_manager
                .create_with_purpose(
                    PREVIOUS + 1,
                    false,
                    DetachedWindowPurpose::Normal,
                    MainReturn::Keep,
                    crate::app::detached_window_manager::DetachedPlacementOrigin::Saved,
                )
                .unwrap();
            sibling = Some(app.build_window_context_for_test(PREVIOUS + 1, |owner| {
                owner.fs_cache.insert(77, FsCacheEntry::Failed);
            }));
            if remaining == "parked_live" {
                app.transition_detached_window_state(
                    PREVIOUS + 1,
                    DetachedWindowState::ParkedLive,
                    "section1463_sibling",
                );
            }
        } else {
            let path = app.tmp.path().join("retained.mp4");
            app.items[0] = GridItem::Video(path.clone());
            app.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(crate::video::VideoPlayer::disconnected_for_test(path, 17.0)),
                    load_seq: 0,
                },
            );
            app.fullscreen_idx = Some(0);
            if remaining == "main_audio_mode" {
                app.video_audio_mode = Some(0);
            }
        }
        let generation = app.items_generation;
        let cancel = Arc::clone(&app.cancel_token);
        let effects = MainReturnEffectsGuard::install();
        assert!(app.apply_detached_close_batch(
            &egui::Context::default(),
            &[close_owner(MainReturn::Tray, ViewerCloseCause::User)],
            "section1463_remaining"
        ));
        assert_eq!(
            effects.actions(),
            vec![MainReturnAction::Minimize],
            "{remaining}"
        );
        assert_eq!(app.items_generation, generation);
        assert!(Arc::ptr_eq(&app.cancel_token, &cancel));
        if let Some(sibling) = sibling {
            assert_eq!(app.viewer_context_window(sibling), Some(PREVIOUS + 1));
            app.with_viewer_context(sibling, |owner| {
                assert!(matches!(
                    owner.fs_cache.get(&77),
                    Some(FsCacheEntry::Failed)
                ))
            })
            .unwrap();
        } else {
            let Some(FsCacheEntry::Video { player, .. }) = app.fs_cache.get(&0) else {
                panic!("retained main media")
            };
            assert_eq!(player.position(), 17.0);
        }
    }
}

#[test]
fn section1463_waiting_modal_consumes_return_batch_without_hiding_or_deferred_replay() {
    use super::detached_close::MainReturnEffectsGuard;
    for modal in [
        "epub",
        "preferences",
        "subfolder_dialog",
        "large_subfolder_result",
        "omitted_entries",
    ] {
        let mut app = fixture();
        match modal {
            "epub" => {
                let path = app.tmp.path().join("modal.epub");
                std::fs::write(&path, b"book").unwrap();
                assert_eq!(
                    app.route_pdf_open_failure(
                        OpenRequestOwner::Navigation,
                        &path,
                        PdfOpenFailure::NotConverted,
                        StartupListIntent::ExplicitList
                    ),
                    PdfOpenFailureRoute::ConversionDialogOpened
                );
            }
            "preferences" => app.show_preferences = true,
            "subfolder_dialog" => app.show_subfolder_expansion_dialog = true,
            "large_subfolder_result" => {
                let root = app.current_folder.clone().unwrap();
                app.subfolder_expansion_confirm_pending = Some(Box::new(
                    subfolder_expansion::SubfolderExpansionConfirmPending {
                        navigation: None,
                        snapshot: subfolder_expansion::SubfolderExpansionSnapshot {
                            file_type_visibility: Default::default(),
                            root: root.clone(),
                            roots: vec![root],
                            scan_filter: Default::default(),
                            entries: Arc::new(Vec::new()),
                            video_thumb_overrides: HashMap::new(),
                            diag: Default::default(),
                            stack_rating_source: Default::default(),
                            stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                                crate::settings::SortOrder::FileName,
                            ),
                        },
                        show_toast: false,
                    },
                ));
            }
            "omitted_entries" => {
                let folder = app.current_folder.clone().unwrap();
                app.normal_folder_omitted_entries = Some(NormalFolderOmittedEntries {
                    folder: folder.clone(),
                    omitted: Default::default(),
                });
                app.omitted_entries_dialog_folder = Some(folder);
                assert!(app.omitted_entries_dialog_visible());
            }
            _ => unreachable!(),
        }
        assert!(app.main_waits_for_user_response());
        let effects = MainReturnEffectsGuard::install();
        assert!(app.apply_detached_close_batch(
            &egui::Context::default(),
            &[close_owner(MainReturn::Tray, ViewerCloseCause::User)],
            "section1463_modal"
        ));
        assert!(effects.actions().is_empty());
        app.show_preferences = false;
        app.show_subfolder_expansion_dialog = false;
        app.subfolder_expansion_confirm_pending = None;
        app.omitted_entries_dialog_folder = None;
        if modal == "epub" {
            app.finish_epub_convert(crate::ui_dialogs::epub_convert::EpubConvertExit::Abort);
        }
        assert!(!app.main_waits_for_user_response());
        assert!(!app.apply_detached_close_batch(
            &egui::Context::default(),
            &[],
            "section1463_no_replay"
        ));
        assert!(effects.actions().is_empty());
    }
}

#[test]
fn section1463_sidecar_hydration_and_grid_menu_do_not_block_return() {
    use super::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    let mut app = fixture();
    app.settings.minimize_to_tray_on_close = true;
    app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
    let folder = app.current_folder.clone().unwrap();
    let _rx = app.activate_live_sidecar_restore_for_test(folder);
    app.context_menu_idx = Some(app.capture_grid_context_menu_owner(0));
    assert!(app.sidecar_restore_active());
    assert!(!app.main_waits_for_user_response());
    let effects = MainReturnEffectsGuard::install();
    assert!(app.apply_detached_close_batch(
        &egui::Context::default(),
        &[close_owner(MainReturn::Tray, ViewerCloseCause::User)],
        "section1463_loading"
    ));
    assert_eq!(effects.actions(), vec![MainReturnAction::HideToTray]);
}

#[test]
fn section1463_received_uses_current_minimized_or_hidden_state_at_real_admission() {
    for (visible, minimized, expected) in [
        (true, false, MainReturn::Keep),
        (true, true, MainReturn::Minimize),
        (false, false, MainReturn::Tray),
        (false, true, MainReturn::Tray),
    ] {
        let mut app = fixture();
        app.window_visible = visible;
        let request = received();
        let mut raw = egui::RawInput::default();
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .minimized = Some(minimized);
        let ctx = egui::Context::default();
        let output = ctx.run_pass(raw, |ctx| {
            assert_eq!(app.external_view_main_return_now(ctx), expected);
            let path = app.current_folder.as_ref().unwrap().join("b.png");
            app.start_startup_open_request_with_navigation(
                ExplicitOpenPath::new(path, request),
                StartupOpenPathSource::Activation,
                ctx,
                None,
            );
        });
        assert_eq!(pending_request(&app), request.adopt_external_view(expected));
        output.drop_without_applying_deltas();
    }
}

#[test]
#[should_panic(expected = "before adoption")]
fn section1463_unadopted_received_request_cannot_create_a_window_seed() {
    let _ = DetachedWindowSeed::for_adoption(ViewerOpenAdoption::requested(received()));
}

fn bookmark_row(
    path: &Path,
    kind: crate::book_bookmarks::BookContainerKind,
) -> crate::bookmark_browser::BookmarkBrowserRow {
    crate::bookmark_browser::BookmarkBrowserRow {
        source: crate::bookmark_browser::BookmarkRowSource::Book(
            crate::book_bookmarks::BookBookmark {
                id: 1463,
                container_key: crate::adjustment_db::normalize_path(path),
                container_path: path.to_path_buf(),
                container_kind: kind,
                page_identity: crate::book_bookmarks::PageIdentity::RelativePath("page.png".into()),
                page_index_hint: 0,
                created_at_ms: 1,
                title: None,
            },
        ),
        item: GridItem::Folder(path.to_path_buf()),
        relative_page_provenance: None,
        image_meta: None,
        marker_thumbnail: None,
        created_at_ms: 1,
        missing: false,
    }
}

#[test]
fn section1463_bookmark_entry_relinquishes_before_classification_or_permission_wait() {
    for classification in [false, true] {
        let mut app = fixture();
        let mut composition_process = None;
        let mut composition_release = None;
        let mut composition_write = None;
        app.settings.detached_viewer_open_images_in_window = true;
        install_previous(&mut app, MainReturn::Tray);
        let path = app.tmp.path().join(if classification {
            "folder.epub"
        } else {
            "book.zip"
        });
        let kind = if classification {
            std::fs::create_dir(&path).unwrap();
            crate::book_bookmarks::BookContainerKind::ImageFolder
        } else {
            std::fs::write(&path, b"book").unwrap();
            crate::book_bookmarks::BookContainerKind::Zip
        };
        let mut row = bookmark_row(&path, kind);
        if !classification {
            let crate::bookmark_browser::BookmarkRowSource::Book(bookmark) = &mut row.source else {
                unreachable!()
            };
            bookmark.page_identity =
                crate::book_bookmarks::PageIdentity::ArchiveEntry("page.png".into());
            let (service, process) = crate::book_composition::BookCompositionService::spawn_at(
                app.tmp.path().join("bookmark-composition"),
                None,
            )
            .unwrap();
            let (entered, release) = service.hold_worker_for_test();
            entered
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap();
            // An accepted write invalidates the immutable absence fast path while the actor
            // is held, so the bookmark's real identity query must remain in Qualifying.
            composition_write = Some(service.save(
                crate::book_scope::BookScopeKey::archive(&path, &[]).unwrap(),
                crate::book_composition::PageDomain::ArchiveLevel {
                    prefix: String::new(),
                },
                crate::book_composition::BookComposition::new(
                    crate::book_composition::ReadingDirection::Ltr,
                    vec![crate::book_composition::CompositionPageRef::ArchiveEntry {
                        entry_name: "page.png".into(),
                    }],
                ),
            ));
            app.install_book_composition_runtime(service);
            composition_process = Some(process);
            composition_release = Some(release);
        }
        assert!(matches!(
            app.open_bookmark_browser_row_with_admission(&egui::Context::default(), &row),
            ActionAdmission::Accepted
        ));
        assert_eq!(
            app.detached_window_manager
                .runtime(PREVIOUS)
                .unwrap()
                .main_return(),
            MainReturn::Keep
        );
        if classification {
            assert!(app.top_level_grid_view.open_path_classification().is_some());
        } else {
            assert!(
                matches!(app.bookmark_open_pending.as_deref(), Some(crate::bookmark_browser::PendingBookmarkOpen::Book(pending))
                if matches!(pending.stage, crate::bookmark_browser::PendingBookOpenStage::Qualifying(_)))
            );
        }
        // Even a User close during the asynchronous wait cannot hide that bookmark's result.
        let owner = app
            .capture_detached_close_owner(
                App::detached_session_lease(PREVIOUS),
                ViewerCloseCause::User,
            )
            .unwrap();
        assert_eq!(owner.main_return, MainReturn::Keep);
        let effects = super::detached_close::MainReturnEffectsGuard::install();
        assert!(!app.apply_detached_close_batch(
            &egui::Context::default(),
            &[owner],
            "section1463_bookmark_wait"
        ));
        assert!(effects.actions().is_empty());
        if let Some(release) = composition_release {
            release.send(()).unwrap();
        }
        if let Some(write) = composition_write {
            write
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
                .status
                .unwrap();
        }
        if let Some(process) = composition_process {
            process.shutdown_and_join();
        }
    }
}

#[test]
fn section1463_hidden_image_main_prepared_handoff_keeps_request_and_return_in_new_runtime() {
    let mut app = fixture();
    let request = adopted(MainReturn::Tray);
    app.open_fullscreen_with_adoption(
        0,
        HistoryTrigger::UserChosen,
        None,
        ViewerOpenAdoption::requested(request),
    );
    let old = app.detached_viewer_window_id().unwrap();
    let incoming = adopted(MainReturn::Minimize);
    let path = app.current_folder.as_ref().unwrap().join("hidden.bmp");
    image::RgbaImage::new(2, 2).save(&path).unwrap();
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("bmp".into());
    let adoption = ViewerOpenAdoption::requested(incoming).explicit_file();
    app.finish_main_list_after_hydration(MainListAfterHydration::DirectMedia {
        prepared: startup_ops::DirectMediaPrepared::image_fixture_for_test(path.clone()),
        viewer_adoption: adoption,
    });
    app.finish_page_identity_preparation_for_test();
    let new = app.detached_viewer_window_id().unwrap();
    assert_ne!(new, old);
    assert!(app.detached_window_manager.runtime(old).is_none());
    let runtime = app.detached_window_manager.runtime(new).unwrap();
    assert_eq!(runtime.main_return(), MainReturn::Minimize);
    assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
    assert!(app.direct_media_reader_active());
    assert!(
        matches!(&app.items[app.fullscreen_idx.unwrap()], GridItem::Image(opened) if opened == &path)
    );
    assert_eq!(adoption.after_main_preparation().request(), Some(incoming));
}

#[test]
fn section1463_media_exchange_transfers_current_purpose_and_return_before_new_runtime_creation() {
    use super::detached_close::MainReturnEffectsGuard;
    for browser in [false, true] {
        for relinquished in [false, true] {
            for audio in [false, true] {
                let mut app = fixture();
                let ctx = egui::Context::default();
                let root = app.tmp.path().to_path_buf();
                detached_media_exchange_tests::install_items(&mut app, &ctx, &root, audio);
                let placement = browser.then(|| app.default_detached_viewer_window_placement());
                let request = ViewerOpenRequest::new(ViewerOpenIntent::ExternalView {
                    placement,
                    main_return: MainReturn::Tray,
                });
                app.open_fullscreen_with_adoption(
                    0,
                    HistoryTrigger::UserChosen,
                    None,
                    ViewerOpenAdoption::requested(request),
                );
                let old = app.detached_viewer_window_id().unwrap();
                detached_media_exchange_tests::open_grid(&mut app, &ctx, 3);
                assert_eq!(
                    app.detached_window_state(old),
                    Some(DetachedWindowState::ParkedLive)
                );
                assert!(app.activate_detached_image_window_snapshot(&ctx, old));
                let context = app.active_viewer_context_id().unwrap();
                if relinquished {
                    assert_eq!(
                        app.detached_window_manager.relinquish_main_return(),
                        Some(MainReturn::Tray)
                    );
                }
                let effects = MainReturnEffectsGuard::install();
                app.with_viewer_context(context, |owner| {
                    detached_media_exchange_tests::resolve_navigation(owner, &ctx, Some(2), !audio);
                    let new = owner.detached_viewer_window_id().unwrap();
                    assert_ne!(new, old);
                    assert!(owner.detached_window_manager.runtime(old).is_none());
                    let runtime = owner.detached_window_manager.runtime(new).unwrap();
                    assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
                    assert_eq!(
                        runtime.placement_origin(),
                        if browser {
                            crate::app::detached_window_manager::DetachedPlacementOrigin::Requested
                        } else {
                            crate::app::detached_window_manager::DetachedPlacementOrigin::Saved
                        }
                    );
                    assert_eq!(
                        runtime.main_return(),
                        if relinquished {
                            MainReturn::Keep
                        } else {
                            MainReturn::Tray
                        }
                    );
                    assert_eq!(owner.viewer_context_window(context), Some(new));
                })
                .unwrap();
                assert!(
                    effects.actions().is_empty(),
                    "exchange itself must not return main"
                );
            }
        }
    }
}

#[test]
fn section1463_multiple_window_media_to_still_keeps_same_runtime_and_external_contract() {
    for audio in [false, true] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        detached_media_exchange_tests::install_items(&mut app, &ctx, &root, audio);
        app.settings.detached_viewer_open_images_in_window = true;
        let request = adopted(MainReturn::Minimize);
        app.open_fullscreen_with_adoption(
            0,
            HistoryTrigger::UserChosen,
            None,
            ViewerOpenAdoption::requested(request),
        );
        let id = app.detached_viewer_window_id().unwrap();
        detached_media_exchange_tests::resolve_navigation(&mut app, &ctx, Some(2), !audio);
        assert_eq!(app.detached_viewer_window_id(), Some(id));
        let runtime = app.detached_window_manager.runtime(id).unwrap();
        assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
        assert_eq!(runtime.main_return(), MainReturn::Minimize);
        assert!(app.should_block_detached_independent_still_navigation_to_video(0));
    }
}

#[test]
fn section1463_linked_still_to_media_keeps_return_and_independent_still_refuses_media() {
    for multiple in [false, true] {
        for audio in [false, true] {
            let mut app = fixture();
            let ctx = egui::Context::default();
            let root = app.tmp.path().to_path_buf();
            detached_media_exchange_tests::install_items(&mut app, &ctx, &root, audio);
            app.settings.detached_viewer_open_images_in_window = multiple;
            let request = adopted(MainReturn::Tray);
            app.open_fullscreen_with_adoption(
                2,
                HistoryTrigger::UserChosen,
                None,
                ViewerOpenAdoption::requested(request),
            );
            let id = current_window(&app);
            with_current_reader(&mut app, |reader| {
                reader.open_fullscreen_from_fs_navigation(&ctx, 0, HistoryTrigger::UserChosen);
                assert_eq!(reader.detached_viewer_window_id(), Some(id));
                assert_eq!(reader.fullscreen_idx, Some(if multiple { 2 } else { 0 }));
                let runtime = reader.detached_window_manager.runtime(id).unwrap();
                assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
                assert_eq!(runtime.main_return(), MainReturn::Tray);
                if multiple {
                    assert!(matches!(
                        reader.fs_boundary_hint,
                        Some(crate::ui_fullscreen::FsBoundaryHint::NavNoOp {
                            reason: crate::ui_fullscreen::FsNavNoOpReason::DetachedVideoUnsupported,
                            ..
                        })
                    ));
                }
            });
        }
    }
}

#[test]
fn section1463_multiple_window_external_media_replacement_moves_return_without_returning_main() {
    use super::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    for audio in [false, true] {
        let mut app = fixture();
        let ctx = egui::Context::default();
        let root = app.tmp.path().to_path_buf();
        detached_media_exchange_tests::install_items(&mut app, &ctx, &root, audio);
        detached_media_exchange_tests::install_media(&mut app, 1);
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.minimize_to_tray_on_close = true;
        app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        app.open_fullscreen_with_adoption(
            0,
            HistoryTrigger::UserChosen,
            None,
            ViewerOpenAdoption::requested(adopted(MainReturn::Tray)),
        );
        let old = app.detached_viewer_window_id().unwrap();
        let incoming = received();
        let adopted =
            app.adopt_external_view_request(incoming, StartupOpenPathSource::Activation, &ctx);
        assert_eq!(adopted, incoming.adopt_external_view(MainReturn::Tray));
        assert_eq!(
            app.detached_window_manager
                .runtime(old)
                .unwrap()
                .main_return(),
            MainReturn::Keep
        );
        let effects = MainReturnEffectsGuard::install();
        app.open_fullscreen_with_adoption(
            1,
            HistoryTrigger::UserChosen,
            None,
            ViewerOpenAdoption::requested(adopted),
        );
        let new = app.detached_viewer_window_id().unwrap();
        assert_ne!(new, old);
        assert!(app.detached_window_manager.runtime(old).is_none());
        assert_eq!(
            app.detached_window_manager
                .runtime(new)
                .unwrap()
                .main_return(),
            MainReturn::Tray
        );
        assert!(effects.actions().is_empty());
        let owner = app
            .projected_detached_close_owner(ViewerCloseCause::User)
            .unwrap();
        app.handle_fullscreen_close_request();
        assert!(app.detached_window_manager.runtime(new).is_none());
        assert!(app.apply_detached_close_batch(&ctx, &[owner], "section1463_media_replaced"));
        assert_eq!(effects.actions(), vec![MainReturnAction::HideToTray]);
    }
}

#[test]
fn section1463_hidden_direct_media_video_and_audio_keep_adoption_through_reader_hydration() {
    for audio in [false, true] {
        for multiple in [false, true] {
            for media_window in [false, true] {
                let mut app = fixture();
                app.settings.detached_viewer_open_images_in_window = multiple;
                app.settings.fullfeature_media_window = media_window;
                let path = app.current_folder.as_ref().unwrap().join(if audio {
                    "hidden.mp3"
                } else {
                    "hidden.mp4"
                });
                std::fs::write(&path, b"prepared media fixture").unwrap();
                app.settings
                    .file_type_visibility
                    .excluded_extensions
                    .insert(if audio { "mp3" } else { "mp4" }.into());
                assert!(
                    !app.settings
                        .file_type_visibility
                        .allows_physical_file(&path)
                );
                let request = adopted(MainReturn::Minimize);
                let adoption = ViewerOpenAdoption::requested(request).explicit_file();
                let item = if audio {
                    GridItem::Audio(path.clone())
                } else {
                    GridItem::Video(path.clone())
                };
                let folder = app.current_folder.clone().unwrap();
                let _rx = app.activate_live_main_sidecar_restore_for_test(folder);
                assert!(
                    app.sidecar_restore
                        .as_mut()
                        .unwrap()
                        .defer_main_list_action(MainListAfterHydration::DirectMedia {
                            prepared: startup_ops::DirectMediaPrepared::image_fixture_for_test(
                                path.clone()
                            )
                            .with_item_for_test(item),
                            viewer_adoption: adoption,
                        })
                        .is_ok()
                );
                // The real DirectMedia continuation installs the exceptional row,
                // then hydrates its new identity map before the exact open resumes.
                let ctx = egui::Context::default();
                app.poll_sidecar_restore(&ctx);
                let prepared_adoption = app
                    .sidecar_restore
                    .as_ref()
                    .unwrap()
                    .required_fullscreen_adoption_for_test()
                    .expect("DirectMedia must retain its exact open during hydration");
                assert_eq!(prepared_adoption, adoption.after_main_preparation());
                assert_eq!(prepared_adoption.request(), Some(request));
                let idx = app
                    .items
                    .iter()
                    .position(|item| grid_item_media_path(item) == Some(path.as_path()))
                    .unwrap();
                let target = crate::snapshot::SnapshotTarget::Fs(path.clone());
                assert_eq!(app.resolve_snapshot_target_idx(&target), Some(idx));
                assert_eq!(app.resolve_required_snapshot_target_idx(&target), Some(idx));
                detached_media_exchange_tests::install_media(&mut app, idx);
                app.finish_page_identity_preparation_for_test();
                let id = current_window(&app);
                let runtime = app.detached_window_manager.runtime(id).unwrap();
                assert_eq!(runtime.purpose(), DetachedWindowPurpose::BrowserView);
                assert_eq!(runtime.main_return(), MainReturn::Minimize);
                assert_eq!(
                    runtime.linked,
                    !app.settings.effective_media_in_media_window()
                );
                with_current_reader(&mut app, |reader| {
                    assert_eq!(
                        reader.viewer_presentation,
                        ViewerPresentation::DetachedWindow
                    );
                    let current = reader.fullscreen_idx.unwrap();
                    assert_eq!(reader.selected, Some(current));
                    assert_eq!(
                        grid_item_media_path(&reader.items[current]),
                        Some(path.as_path())
                    );
                    assert!(matches!(&reader.snapshot.as_ref().unwrap().source_label,
                        crate::snapshot::SnapshotSourceLabel::DirectMedia { target, .. } if target == &path));
                });
            }
        }
    }
}

#[test]
fn section1463_main_prepared_wait_keeps_new_return_when_previous_window_is_closed() {
    use super::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    let mut app = fixture();
    app.settings.detached_viewer_open_images_in_window = true;
    app.settings.minimize_to_tray_on_close = true;
    app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
    install_previous(&mut app, MainReturn::Tray);
    let ctx = egui::Context::default();
    let original = received();
    let request =
        app.adopt_external_view_request(original, StartupOpenPathSource::Activation, &ctx);
    assert_eq!(request, original.adopt_external_view(MainReturn::Tray));
    let path = app.current_folder.as_ref().unwrap().join("waiting.bmp");
    image::RgbaImage::new(2, 2).save(&path).unwrap();
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("bmp".into());
    let folder = app.current_folder.clone().unwrap();
    let _rx = app.activate_live_main_sidecar_restore_for_test(folder);
    let adoption = ViewerOpenAdoption::requested(request).explicit_file();
    assert!(
        app.sidecar_restore
            .as_mut()
            .unwrap()
            .defer_main_list_action(MainListAfterHydration::DirectMedia {
                prepared: startup_ops::DirectMediaPrepared::image_fixture_for_test(path.clone()),
                viewer_adoption: adoption,
            })
            .is_ok()
    );
    app.poll_sidecar_restore(&ctx);
    let viewer_adoption = app
        .sidecar_restore
        .as_ref()
        .unwrap()
        .required_fullscreen_adoption_for_test()
        .expect("required fullscreen wait");
    assert_eq!(viewer_adoption, adoption.after_main_preparation());
    assert_eq!(viewer_adoption.request(), Some(request));
    assert_eq!(
        app.detached_window_manager
            .runtime(PREVIOUS)
            .unwrap()
            .main_return(),
        MainReturn::Keep
    );
    let effects = MainReturnEffectsGuard::install();
    let owners = app.close_detached_image_windows_by_ids_with_cause(
        &ctx,
        &[PREVIOUS],
        "section1463_wait_close",
        None,
        ViewerCloseCause::User,
    );
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].main_return, MainReturn::Keep);
    assert!(!app.apply_detached_close_batch(&ctx, &owners, "section1463_wait_close"));
    assert!(app.detached_window_manager.runtime(PREVIOUS).is_none());
    assert!(effects.actions().is_empty());
    app.finish_page_identity_preparation_for_test();
    let id = current_window(&app);
    assert_eq!(
        app.detached_window_manager
            .runtime(id)
            .unwrap()
            .main_return(),
        MainReturn::Tray
    );
    let close = with_current_reader(&mut app, |reader| {
        let owner = reader
            .projected_detached_close_owner(ViewerCloseCause::User)
            .unwrap();
        reader.handle_fullscreen_close_request();
        owner
    });
    assert!(app.apply_detached_close_batch(&ctx, &[close], "section1463_new_reader_close"));
    assert_eq!(effects.actions(), vec![MainReturnAction::HideToTray]);
}

#[test]
fn section1463_new_external_request_after_confirmation_uses_visible_main_instead_of_prior_request_value()
 {
    let mut app = fixture();
    app.window_visible = false;
    let ctx = egui::Context::default();
    let before_confirmation =
        app.adopt_external_view_request(received(), StartupOpenPathSource::Activation, &ctx);
    assert!(matches!(
        before_confirmation.intent,
        ViewerOpenIntent::ExternalView {
            main_return: MainReturn::Tray,
            ..
        }
    ));
    let path = app.tmp.path().join("confirmation.epub");
    std::fs::write(&path, b"book").unwrap();
    assert_eq!(
        app.route_pdf_open_failure(
            OpenRequestOwner::Navigation,
            &path,
            PdfOpenFailure::NotConverted,
            StartupListIntent::ExplicitList
        ),
        PdfOpenFailureRoute::ConversionDialogOpened
    );
    app.sync_after_restore_with_policy(&ctx, crate::window_activation::MainRestorePolicy::Activate);
    assert!(app.window_visible);
    app.finish_epub_convert(crate::ui_dialogs::epub_convert::EpubConvertExit::Abort);
    let incoming = received();
    start(&mut app, incoming, StartupOpenPathSource::Activation);
    assert_eq!(
        pending_request(&app),
        incoming.adopt_external_view(MainReturn::Keep)
    );
    assert!(app.detached_window_manager.is_empty());
}

#[test]
fn section1463_normal_preferences_keep_default_presentation_with_an_external_window_present() {
    for enabled in [false, true] {
        for multiple in [false, true] {
            let mut app = fixture();
            install_previous(&mut app, MainReturn::Tray);
            app.settings.detached_viewer_enabled = enabled;
            app.settings.detached_viewer_open_images_in_window = multiple;
            let saved = app.default_detached_viewer_window_placement();
            app.settings.detached_viewer_window_physical_placement = Some(saved);
            let normal = ViewerOpenRequest::preferences();
            assert_eq!(
                app.adopt_external_view_request(
                    normal,
                    StartupOpenPathSource::Activation,
                    &egui::Context::default()
                ),
                normal
            );
            assert_eq!(
                app.detached_window_manager
                    .runtime(PREVIOUS)
                    .unwrap()
                    .main_return(),
                MainReturn::Keep
            );
            app.open_fullscreen_with_adoption(
                1,
                HistoryTrigger::UserChosen,
                None,
                ViewerOpenAdoption::requested(normal).explicit_file(),
            );
            if enabled || multiple {
                let id = current_window(&app);
                assert_ne!(id, PREVIOUS);
                let runtime = app.detached_window_manager.runtime(id).unwrap();
                assert_eq!(runtime.purpose(), DetachedWindowPurpose::Normal);
                assert_eq!(runtime.main_return(), MainReturn::Keep);
                assert_eq!(runtime.placement, Some(saved));
                with_current_reader(&mut app, |reader| {
                    assert_eq!(
                        reader.viewer_presentation,
                        ViewerPresentation::DetachedWindow
                    );
                    assert_eq!(reader.fullscreen_idx, Some(1));
                });
            } else {
                assert_eq!(
                    app.viewer_presentation,
                    app.non_detached_viewer_presentation()
                );
                assert_eq!(app.fullscreen_idx, Some(1));
            }
            assert_eq!(app.settings.detached_viewer_enabled, enabled);
            assert_eq!(
                app.settings.detached_viewer_window_physical_placement,
                Some(saved)
            );
        }
    }
}

#[test]
fn section1463_received_request_panics_at_presentation_and_direct_media_boundaries() {
    for direct_media in [false, true] {
        let mut app = fixture();
        let request = received();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let adoption = ViewerOpenAdoption::requested(request).explicit_file();
            if direct_media {
                let path = app.current_folder.as_ref().unwrap().join("unadopted.png");
                app.install_direct_media_reader_for_open(
                    startup_ops::DirectMediaPrepared::image_fixture_for_test(path),
                    adoption,
                );
            } else {
                app.open_fullscreen_with_adoption(0, HistoryTrigger::UserChosen, None, adoption);
            }
        }));
        assert!(
            result.is_err(),
            "unadopted request reached downstream: direct_media={direct_media}"
        );
        assert!(app.detached_window_manager.is_empty());
        assert_eq!(
            request.intent,
            ViewerOpenIntent::ExternalViewReceived { placement: None }
        );
    }
}

#[test]
fn section1119_placement_priority_requested_saved_default() {
    use crate::detached_window_geometry::{PhysicalRect, PhysicalWindowPlacement};
    let mut app = fixture();
    app.settings.detached_viewer_window_placement = None;
    let default = app.default_detached_viewer_window_placement();
    let saved = PhysicalWindowPlacement {
        outer: PhysicalRect {
            left: default.outer.left + 20,
            top: default.outer.top + 20,
            ..default.outer
        },
        maximized: false,
    };
    let requested = PhysicalWindowPlacement {
        outer: PhysicalRect {
            left: default.outer.left + 40,
            top: default.outer.top + 40,
            ..default.outer
        },
        maximized: false,
    };
    let invalid = PhysicalWindowPlacement {
        outer: PhysicalRect::default(),
        maximized: false,
    };
    for (id, explicit, stored, expected) in [
        (111901, Some(requested), Some(saved), requested),
        (111902, None, Some(saved), saved),
        (111903, None, None, default),
        (111904, Some(invalid), Some(invalid), default),
    ] {
        app.settings.detached_viewer_window_physical_placement = stored;
        let effective = explicit.unwrap_or_else(|| app.detached_viewer_window_placement());
        app.install_detached_window_seed(id, false, DetachedWindowSeed::normal(Some(effective)))
            .unwrap();
        assert_eq!(
            app.detached_window_manager.runtime(id).unwrap().placement,
            Some(expected)
        );
    }
}

#[test]
fn tray_start_1417_failed_controller_cannot_hide_main_on_detached_return() {
    use super::detached_close::{MainReturnAction, MainReturnEffectsGuard};
    let mut app = fixture();
    app.settings.minimize_to_tray_on_close = true;
    app.tray_controller = Some(crate::tray::TrayController::controller_for_test());
    app.tray_controller
        .as_ref()
        .unwrap()
        .fail_registration_for_test();
    let effects = MainReturnEffectsGuard::install();
    let owner = close_owner(MainReturn::Tray, ViewerCloseCause::User);
    assert!(app.apply_detached_close_batch(
        &egui::Context::default(),
        &[owner],
        "tray_start_1417_failed_registration",
    ));
    assert_eq!(effects.actions(), vec![MainReturnAction::Minimize]);
}
