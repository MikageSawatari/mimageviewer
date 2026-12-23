use super::*;

#[test]
fn section1064_detached_epub_landing_uses_dfs_file_proof() {
    for name in ["book.epub", "book.EPUB"] {
        for handling in [
            crate::settings::EpubFileHandling::Ask,
            crate::settings::EpubFileHandling::Convert,
        ] {
            for follow in [false, true] {
                let mut app = phase_c_support::setup_app();
                app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                app.settings.epub_file_handling = handling;
                app.settings.follow_document_reading_direction = follow;
                let path = app.tmp.path().join(name);
                std::fs::write(&path, b"source classification fixture").unwrap();
                let _pin = crate::pdf_loader::pin_epub_with_direction_for_test(
                    &path,
                    1064,
                    64,
                    crate::pdf_loader::PdfReadingDirection::R2L,
                );
                let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(
                    &path.with_extension("generated.pdf"),
                );
                let landing = crate::folder_tree::resolve_folder_nav_landing(
                    &path,
                    crate::folder_tree::FolderTreeOptions::default(),
                    None,
                    None,
                )
                .unwrap();
                assert_eq!(
                    landing.source_kind,
                    crate::folder_tree::FolderNavSourceKind::File
                );
                assert_eq!(
                    app.load_folder_nav_target(
                        FolderNavRoute::Detached(landing),
                        None,
                        StartupListIntent::PageContinuation,
                    ),
                    FolderOpenOutcome::Loaded
                );
                assert_epub_pending(&app, &path);
                assert!(matches!(
                    app.pdf_enumerate_pending.as_deref().unwrap().3.as_ref(),
                    OpenRequestOwner::Navigation
                ));
                assert!(app.epub_convert.is_none());
            }
        }
    }
}

#[test]
fn section1064_detached_epub_named_directory_keeps_directory_proof() {
    for name in ["book.epub", "book.EPUB"] {
        let mut app = phase_c_support::setup_app();
        app.settings.auto_fullscreen_image_folders = false;
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        let path = app.tmp.path().join(name);
        std::fs::create_dir(&path).unwrap();
        let image = path.join("page.png");
        image::RgbImage::new(8, 16).save(&image).unwrap();
        let landing = crate::folder_tree::resolve_folder_nav_landing(
            &path,
            crate::folder_tree::FolderTreeOptions::default(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            landing.source_kind,
            crate::folder_tree::FolderNavSourceKind::Directory
        );
        let scan = crate::app::folder_scan::scan_directory(&path);
        assert_eq!(
            app.load_folder_nav_target(
                FolderNavRoute::Detached(landing),
                Some(scan),
                StartupListIntent::ExplicitList,
            ),
            FolderOpenOutcome::Loaded
        );
        app.finish_physical_navigation_for_test();
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert!(app.pdf_enumerate_pending.is_none());
        assert!(app.epub_convert.is_none());
        assert_eq!(
            app.current_physical_source_kind(),
            PhysicalSourceKind::Directory
        );
        assert_eq!(app.items, [GridItem::Image(image)]);
    }
}

#[test]
fn section1062_detached_landing_prescan_directory_overrides_older_file_proof() {
    let mut app = phase_c_support::setup_app();
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.follow_document_reading_direction = true;
    app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
    let path = app.tmp.path().join("changed.pdf");
    std::fs::write(&path, b"%PDF-1.4\n").unwrap();
    let landing = crate::folder_tree::resolve_folder_nav_landing(
        &path,
        crate::folder_tree::FolderTreeOptions::default(),
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        landing.source_kind,
        crate::folder_tree::FolderNavSourceKind::File
    );
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let image = path.join("page.png");
    image::RgbImage::new(8, 16).save(&image).unwrap();
    let scan = crate::app::folder_scan::scan_directory(&path);
    assert_eq!(
        app.load_folder_nav_target(
            FolderNavRoute::Detached(landing),
            Some(scan),
            StartupListIntent::ExplicitList,
        ),
        FolderOpenOutcome::Loaded
    );
    app.finish_physical_navigation_for_test();
    assert!(app.top_level_grid_view.open_path_classification().is_none());
    assert!(app.pdf_enumerate_pending.is_none());
    assert_eq!(
        app.current_physical_source_kind(),
        PhysicalSourceKind::Directory
    );
    assert_eq!(app.items, [GridItem::Image(image)]);
}

// Enter and double-click use the real input handlers, then the same navigation
// dispatcher as update. A discarded egui pass must release its texture deltas.
pub(in crate::app) fn drive_grid_open_418(app: &mut App, enter: bool) {
    app.folder_pane.set_focus_grid();
    app.selected = Some(0);
    app.keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridOpenSelected = Enter\n");
    app.settings.grid_click_selection_mode = crate::settings::GridClickSelectionMode::Explorer;
    app.settings.grid_open_selected_item_on_click = false;
    assert!(
        app.items.get(0).is_some(),
        "the input needs a published row"
    );
    assert!(
        app.visible_indices.contains(&0),
        "the selected row must be visible"
    );
    assert!(
        app.grid_item_input_allowed(),
        "the fixture must admit grid input"
    );
    assert!(
        !app.smart_folder_opening_pending(),
        "no earlier open may own the fixture"
    );
    let _ = app.take_grid_container_open_accept_count_for_test();
    let ctx = egui::Context::default();
    let mut nav = None;
    if enter {
        let mut output = ctx.run_pass(
            egui::RawInput {
                events: vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| nav = app.handle_keyboard(ctx),
        );
        output.textures_delta.clear();
    } else {
        let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 120.0));
        for frame in 0..5 {
            let mut events = vec![egui::Event::PointerMoved(rect.center())];
            if frame > 0 {
                events.push(egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: frame % 2 == 1,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            // begin_pass/end_pass alone never advance cumulative_frame_nr. Grid
            // ownership intentionally ignores repeated passes of the same frame.
            // Match ratingnav649_pointer_clicks_for_test's full frame lifecycle.
            let frame_nr = ctx.cumulative_frame_nr();
            let mut output = ctx.run_pass(
                egui::RawInput {
                    time: Some(frame as f64 * 0.04),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(200.0, 200.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    ctx.root_ui(|root_ui| {
                        egui::CentralPanel::default().show(root_ui, |ui| {
                            let next = app.snapshot_grid_cell_input_for_test(ui, 0, rect);
                            if next.is_some() {
                                assert!(nav.is_none(), "one double-click must admit one open");
                                nav = next;
                            }
                        });
                    })
                },
            );
            output.textures_delta.clear();
            assert_eq!(
                ctx.cumulative_frame_nr(),
                frame_nr + 1,
                "each input batch must be a new frame, not a replayed pass"
            );
        }
    }
    assert_eq!(
        app.take_grid_container_open_accept_count_for_test(),
        1,
        "the real Enter/double-click handler must reach the shared container entry exactly once"
    );
    match nav {
        Some(crate::ui_main::AddressBarNav::GridVirtual(intent)) => {
            assert!(app.start_grid_virtual_open(intent));
        }
        Some(crate::ui_main::AddressBarNav::GridFolder(intent)) => {
            assert!(app.start_grid_folder_open(intent));
        }
        None => assert!(
            app.smart_folder_opening_pending(),
            "None is valid only when Smart owns the open accepted inside the input handler"
        ),
        Some(other) => panic!("unexpected grid route: {other:?}"),
    }
}

fn assert_pdf_grid_open_418(enter: bool) {
    let mut app = phase_c_support::setup_app();
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.follow_document_reading_direction = true;
    let pdf = app.tmp.path().join("grid.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
    let parent = app.tmp.path().to_path_buf();
    app.current_folder = Some(parent);
    app.install_new_items(vec![GridItem::PdfFile(pdf.clone())], vec![None]);
    app.finish_page_identity_preparation_for_test();
    app.rebuild_visible_indices();
    drive_grid_open_418(&mut app, enter);
    assert!(app.top_level_grid_view.open_path_classification().is_none());
    assert_eq!(app.pdf_enumerate_pending.as_deref().unwrap().0, pdf);
    pool.take().complete(2);
}

#[test]
fn pdf_grid_enter_keeps_row_file_proof_418() {
    assert_pdf_grid_open_418(true);
}

#[test]
fn pdf_grid_double_click_keeps_row_file_proof_418() {
    assert_pdf_grid_open_418(false);
}

fn assert_extension_named_folder_grid_open_418(enter: bool) {
    for name in ["grid.pdf", "grid.epub"] {
        let mut app = phase_c_support::setup_app();
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.follow_document_reading_direction = true;
        let folder = app.tmp.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        let image = folder.join("page.png");
        image::RgbImage::new(8, 16).save(&image).unwrap();
        let parent = app.tmp.path().to_path_buf();
        app.current_folder = Some(parent);
        app.install_new_items(vec![GridItem::Folder(folder.clone())], vec![None]);
        app.finish_page_identity_preparation_for_test();
        app.rebuild_visible_indices();
        drive_grid_open_418(&mut app, enter);
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        assert_eq!(
            app.current_physical_source_kind(),
            PhysicalSourceKind::Directory
        );
        assert_eq!(app.items, [GridItem::Image(image)]);
        assert!(app.pdf_enumerate_pending.is_none());
    }
}

#[test]
fn extension_named_folder_grid_enter_remains_directory_418() {
    assert_extension_named_folder_grid_open_418(true);
}

#[test]
fn extension_named_folder_grid_double_click_remains_directory_418() {
    assert_extension_named_folder_grid_open_418(false);
}

#[test]
fn non_main_required_pdf_page_keeps_file_proof_418() {
    let mut app = phase_c_support::setup_app();
    let pdf = app.tmp.path().join("required.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
    app.settings.follow_document_reading_direction = true;
    let incumbent = app.tmp.path().join("shown.png");
    image::RgbImage::new(8, 16).save(&incumbent).unwrap();
    app.build_active_context_for_test(Some(24180), DetachedSource::Book, |context| {
        context.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        context.install_new_items(vec![GridItem::Image(incumbent)], vec![None]);
        context.finish_page_identity_preparation_for_test();
        // Required navigation continues an existing reader, as in
        // required_virtual_leaf_stages_before_filesystem_preflight.
        context.fullscreen_idx = Some(0);
    });
    app.with_active_viewer_context(|reader| {
        reader.open_required_fullscreen_location(
            &egui::Context::default(),
            pdf.clone(),
            crate::snapshot::SnapshotTarget::PdfPage {
                pdf_path: pdf.clone(),
                page_num: 0,
            },
            HistoryTrigger::UserChosen,
        );
        assert!(
            reader
                .top_level_grid_view
                .open_path_classification()
                .is_none()
        );
        assert_eq!(reader.pdf_enumerate_pending.as_deref().unwrap().0, pdf);
    })
    .unwrap();
    pool.take().complete(2);
}

fn assert_epub_pending(app: &App, path: &Path) {
    assert!(app.top_level_grid_view.open_path_classification().is_none());
    let pending = app
        .pdf_enumerate_pending
        .as_deref()
        .expect("native enumeration");
    assert_eq!(pending.0, path);
    assert!(matches!(pending.5, PdfOpenPhase::ColdCandidate { .. }));
}

#[test]
fn detached_epub_descriptor_initial_and_continue_keep_file_proof_418() {
    for follow in [false, true] {
        for page_row in [false, true] {
            let mut app = phase_c_support::setup_app();
            app.settings.follow_document_reading_direction = follow;
            app.settings.detached_viewer_open_images_in_window = true;
            let epub = app.tmp.path().join("descriptor.epub");
            std::fs::write(
                &epub,
                b"EPUB enumeration remains pending in this route test",
            )
            .unwrap();
            let item = if page_row {
                book_materialization::document_page_item(&epub, 0)
            } else {
                GridItem::PdfFile(epub.clone())
            };
            app.install_new_items(vec![item], vec![None]);
            let main_rows = app.items.clone();
            let main_generation = app.items_generation;
            let DetachedBuild::Built(descriptor) = app.detached_grid_descriptor(0, true) else {
                panic!("typed file/page row must produce a descriptor");
            };
            let ctx = egui::Context::default();
            assert!(
                app.start_active_detached_book_context_from_descriptor_with_restore(
                    descriptor.clone(),
                    &ctx,
                    None,
                    None,
                )
            );
            let window_id = app
                .active_detached_window_id()
                .expect("initial build committed");
            let reader_id = app.active_viewer_context_id().unwrap();
            app.with_active_viewer_context(|reader| assert_epub_pending(reader, &epub))
                .unwrap();
            assert!(
                app.with_active_viewer_context(|reader| {
                    reader.continue_active_detached_book_context_from_descriptor(descriptor.clone())
                })
                .unwrap()
            );
            assert_eq!(app.active_viewer_context_id(), Some(reader_id));
            assert_eq!(app.active_detached_window_id(), Some(window_id));
            assert_ne!(
                app.detached_window_state(window_id),
                Some(DetachedWindowState::Closing)
            );
            app.with_active_viewer_context(|reader| assert_epub_pending(reader, &epub))
                .unwrap();
            assert_eq!(app.items, main_rows);
            assert_eq!(app.items_generation, main_generation);
        }
    }
}

#[test]
fn legacy_pdf_password_retry_keeps_enumerated_file_proof_418() {
    let mut app = phase_c_support::setup_app();
    let pdf = app.tmp.path().join("legacy.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
    let stamp = std::fs::metadata(&pdf).unwrap();
    app.get_or_open_catalog(pdf.parent().unwrap())
        .unwrap()
        .set_pdf_meta(
            "legacy.pdf",
            crate::ui_helpers::mtime_secs(&stamp),
            stamp.len() as i64,
            2,
            false,
        )
        .unwrap();
    app.settings.follow_document_reading_direction = false;
    assert_eq!(
        app.load_pdf_as_folder_owned(
            pdf.clone(),
            OpenRequestOwner::Navigation,
            StartupListIntent::ExplicitList,
        ),
        FolderOpenOutcome::Loaded
    );
    assert!(matches!(
        app.pdf_enumerate_pending.as_deref().unwrap().5,
        PdfOpenPhase::CommittedVerification { .. }
    ));
    assert!(app.pdf_enumerate_pending.as_deref().unwrap().4.is_none());
    // Warm rows must finish their normal adoption before the verifier can be
    // consumed. poll_pdf_enumerate deliberately defers while hydration owns them.
    app.finish_page_identity_preparation_for_test();
    assert!(!app.sidecar_restore_active());
    pool.take()
        .fail(crate::pdf_loader::PdfReadError::PasswordRequired);
    let result = app
        .pdf_enumerate_pending
        .as_deref()
        .unwrap()
        .2
        .rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .unwrap();
    app.pdf_enumerate_pending.as_deref_mut().unwrap().2 =
        crate::pdf_loader::completed_enumerate_result_handle(
            &pdf,
            result.map_err(|error| std::io::Error::new(error.kind(), error)),
        );
    app.poll_pdf_enumerate();
    assert!(matches!(
        app.pdf_password_request
            .as_ref()
            .map(|request| &request.owner),
        Some(PdfPasswordRequestOwner::Legacy(_))
    ));
    app.settings.follow_document_reading_direction = true;
    assert!(
        app.spread_db
            .as_ref()
            .unwrap()
            .get_state_with_fallback(&pdf, None)
            .needs_document_direction(true)
    );
    assert!(app.retry_pdf_password_dialog_request("secret".into(), false));
    assert!(app.pdf_password_request.is_none());
    assert!(app.top_level_grid_view.open_path_classification().is_none());
    let pending = app
        .pdf_enumerate_pending
        .as_deref()
        .expect("retry must enumerate immediately");
    assert_eq!(pending.0, pdf);
    assert_eq!(pending.1.as_deref(), Some("secret"));
    pool.take().complete(2);
}

#[test]
fn non_main_first_epub_fallback_keeps_existing_file_stat_proof_418() {
    for follow in [false, true] {
        let mut app = phase_c_support::setup_app();
        let epub = app.tmp.path().join("first.epub");
        std::fs::write(
            &epub,
            b"EPUB enumeration remains pending in this route test",
        )
        .unwrap();
        let parent = app.tmp.path().to_path_buf();
        app.settings.follow_document_reading_direction = follow;
        let main_rows = app.items.clone();
        let main_generation = app.items_generation;
        let reader =
            app.build_active_context_for_test(Some(14180), DetachedSource::Book, |context| {
                context.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                context.current_folder = Some(parent);
                context.install_new_items(vec![GridItem::PdfFile(epub.clone())], vec![None]);
                context.rebuild_visible_indices();
            });
        app.with_active_viewer_context(|context| {
            assert!(!context.main_folder_history_available());
            assert_eq!(
                context.find_fullscreen_nav_target_filtered(false, ArchiveBookEntry::Activation),
                None
            );
            assert_epub_pending(context, &epub);
        })
        .unwrap();
        assert_eq!(app.active_viewer_context_id(), Some(reader));
        assert_eq!(app.items, main_rows);
        assert_eq!(app.items_generation, main_generation);
    }
}

#[test]
fn extension_named_directory_proof_wins_on_document_open_418() {
    for name in ["same.epub", "same.pdf"] {
        let mut app = phase_c_support::setup_app();
        app.settings.auto_fullscreen_image_folders = false;
        app.settings.follow_document_reading_direction = true;
        let folder = app.tmp.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        let image = folder.join("page.png");
        image::RgbImage::new(8, 16).save(&image).unwrap();
        app.install_new_items(vec![GridItem::Folder(folder.clone())], vec![None]);
        app.rebuild_visible_indices();
        assert!(matches!(
            app.detached_grid_descriptor(0, true),
            DetachedBuild::NotApplicable
        ));
        assert_eq!(
            app.find_fullscreen_nav_target_filtered(false, ArchiveBookEntry::Activation),
            None
        );
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert!(app.pdf_enumerate_pending.is_none());
        app.load_folder(folder.clone());
        app.finish_physical_navigation_for_test();
        assert_eq!(
            app.current_physical_source_kind(),
            PhysicalSourceKind::Directory
        );
        for file_proof in [false, true] {
            let outcome = if file_proof {
                // A descriptor/retry may carry an older File observation. The adopted
                // Directory for this same path must still win at the shared admission.
                app.load_pdf_as_folder_owned_with_source_kind(
                    folder.clone(),
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList,
                    Some(OpenPathKind::File),
                    None,
                )
            } else {
                app.load_pdf_as_folder_owned(
                    folder.clone(),
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList,
                )
            };
            // Classifying here is the ordinary directory-scan continuation, not
            // a PDF source-kind probe. Verify the typed owner as well as adoption.
            assert_eq!(outcome, FolderOpenOutcome::Classifying);
            assert!(app.direct_navigation_scan_pending());
            let pending = app.folder_pane_open_pending.as_ref().unwrap();
            let FolderOpenScanPurpose::DirectNavigation(call) = &pending.purpose else {
                panic!("expected the ordinary directory scan");
            };
            assert_eq!(call.path, folder);
            assert_eq!(call.classified_kind, Some(OpenPathKind::Directory));
            assert!(app.top_level_grid_view.open_path_classification().is_none());
            assert!(app.pdf_enumerate_pending.is_none());
            app.finish_physical_navigation_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&folder));
            assert_eq!(app.items, [GridItem::Image(image.clone())]);
            assert_eq!(
                app.current_physical_source_kind(),
                PhysicalSourceKind::Directory
            );
            assert_eq!(
                app.projection_recipe,
                book_materialization::ProjectionRecipe::OrdinaryList
            );
        }
    }
}

#[test]
fn excluded_unknown_pdf_classifies_directory_before_file_refusal_418() {
    let mut app = phase_c_support::setup_app();
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.follow_document_reading_direction = true;
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("pdf".into());
    let folder = app.tmp.path().join("directory.pdf");
    std::fs::create_dir(&folder).unwrap();
    image::RgbImage::new(8, 16)
        .save(folder.join("page.png"))
        .unwrap();
    assert_eq!(
        app.load_folder_or_convert_archive(folder.clone()),
        FolderOpenOutcome::Classifying
    );
    assert!(app.top_level_grid_view.open_path_classification().is_some());
    app.finish_physical_navigation_for_test();
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert_eq!(
        app.current_physical_source_kind(),
        PhysicalSourceKind::Directory
    );
    assert!(
        !app.feedback_toasts_for_test
            .iter()
            .any(|(message, _)| message == OpenAdmissionRefusal::FileTypeExcluded.message())
    );

    let file = app.tmp.path().join("file.pdf");
    std::fs::write(&file, b"%PDF-1.4\n").unwrap();
    let _pool = crate::pdf_loader::TestPdfEnumeratePool::new(&file);
    assert_eq!(
        app.load_folder_or_convert_archive(file),
        FolderOpenOutcome::Classifying
    );
    assert!(app.top_level_grid_view.open_path_classification().is_some());
    app.settle_open_path_classification_for_test();
    assert!(
        app.feedback_toasts_for_test
            .iter()
            .any(|(message, _)| message == OpenAdmissionRefusal::FileTypeExcluded.message())
    );
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert!(app.pdf_enumerate_pending.is_none());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PdfNoneF4Route {
    Classified,
    Generic,
    Owned,
    Restore,
}

// Existing source-kind/history tests cover individual effects. Exercise all four
// visible outcomes together for each None caller, including real async adoption.
fn assert_pdf_none_f4_open_outcomes(route: PdfNoneF4Route) {
    let mut env = phase_c_support::setup_app();
    let parent = env.tmp.path().join("agy-f4-none");
    std::fs::create_dir(&parent).unwrap();
    let pdf = parent.join("book.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
    let app = &mut env.app;
    app.active_quick_folder_slot = None;
    app.settings.auto_fullscreen_zip_pdf = false;
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.follow_document_reading_direction = true;
    app.load_folder_and_finish_for_test(parent.clone());
    app.finish_page_identity_preparation_for_test();
    assert!(app.main_folder_history_available());
    assert!(app.fullscreen_idx.is_none());
    let source_items = app.items.clone();
    let source_generation = app.items_generation;
    let history_before = app.folder_nav_history_snapshot();
    app.feedback_toasts_for_test.clear();
    let outcome = match route {
        PdfNoneF4Route::Classified => app.load_pdf_as_folder_owned_with_source_kind(
            pdf.clone(),
            OpenRequestOwner::Navigation,
            StartupListIntent::ExplicitList,
            None,
            None,
        ),
        PdfNoneF4Route::Generic => app
            .load_folder_with_scan_owned_outcome_and_effects_classified_with_navigation_at_stage(
                pdf.clone(),
                None,
                OpenRequestOwner::Navigation,
                None,
                Some(OpenPathKind::File),
                StartupListIntent::ExplicitList,
                None,
                MainListRequestStage::Admission,
            ),
        PdfNoneF4Route::Owned => app.load_pdf_as_folder_owned_with_source_kind(
            pdf.clone(),
            OpenRequestOwner::Navigation,
            StartupListIntent::ExplicitList,
            Some(OpenPathKind::File),
            None,
        ),
        PdfNoneF4Route::Restore => {
            // The direct password/conversion continuation carries its admitted
            // navigation in EpubOpenRestore instead of capturing a second one.
            let navigation = app.capture_main_list_navigation(
                MainHistoryOperation::Direct(DirectNavigationPurpose::Navigation),
                MainListSourceProof::Row,
            );
            let restore = crate::ui_dialogs::epub_convert::EpubOpenRestore {
                logical: pdf.clone(),
                address_before: Some(app.address.clone()),
                adoption: Some(Box::new(DirectPdfAdoption {
                    navigation,
                    grid_open_effects: None,
                })),
            };
            app.load_pdf_as_folder_owned_with_restore(
                pdf.clone(),
                OpenRequestOwner::Navigation,
                StartupListIntent::ExplicitList,
                Some(restore),
            )
        }
    };
    if route == PdfNoneF4Route::Classified {
        assert_eq!(outcome, FolderOpenOutcome::Classifying);
        assert!(matches!(
            app.top_level_grid_view
                .open_path_classification()
                .unwrap()
                .continuation
                .as_deref(),
            Some(ClassifiedOpenContinuation::DirectScan {
                source: ClassifiedScanSource::Pdf { .. },
                ..
            })
        ));
        app.settle_open_path_classification_for_test();
    } else {
        assert_eq!(outcome, FolderOpenOutcome::Loaded);
        assert!(app.top_level_grid_view.open_path_classification().is_none());
    }
    let pending = app.pdf_enumerate_pending.as_deref().unwrap();
    assert_eq!(pending.0, pdf);
    assert!(matches!(pending.5, PdfOpenPhase::ColdCandidate { .. }));
    assert!(pending.4.as_ref().unwrap().adoption.is_some());
    // Every route must retain A while the same cold enumeration is pending.
    assert_eq!(app.items, source_items);
    assert_eq!(app.items_generation, source_generation);
    assert_eq!(app.folder_nav_history_snapshot(), history_before);
    assert_eq!(
        app.folder_nav_current_target(),
        Some(FolderNavHistoryTarget::Path(parent.clone()))
    );
    assert!(app.feedback_toasts_for_test.is_empty());
    assert!(app.fullscreen_idx.is_none());
    pool.take().complete(2);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while app.pdf_enumerate_pending.is_some() {
        assert!(std::time::Instant::now() < deadline, "PDF completion");
        app.poll_pdf_enumerate();
        std::thread::yield_now();
    }
    app.finish_page_identity_preparation_for_test();
    assert_eq!(
        app.folder_nav_current_target(),
        Some(FolderNavHistoryTarget::Path(pdf.clone()))
    );
    assert_eq!(app.current_folder.as_ref(), Some(&pdf));
    assert_eq!(app.items.len(), 2);
    assert!(app.items.iter().enumerate().all(|(index, item)| {
        matches!(item, GridItem::PdfPage { pdf_path, page_num, .. }
            if pdf_path == &pdf && *page_num == index as u32)
    }));
    assert_eq!(app.selected, Some(0));
    let adopted = app.folder_nav_history_snapshot();
    assert_eq!(
        adopted.back_stack.len(),
        history_before.back_stack.len() + 1
    );
    assert_eq!(
        app.folder_history_back_target(),
        Some(&FolderNavHistoryTarget::Path(parent))
    );
    assert!(adopted.forward_stack.is_empty());
    assert!(app.feedback_toasts_for_test.is_empty());
    assert!(app.fullscreen_idx.is_none());
    app.poll_pdf_enumerate();
    assert_eq!(app.folder_nav_history_snapshot(), adopted);
    assert_eq!(app.selected, Some(0));
    assert!(app.feedback_toasts_for_test.is_empty());
    assert!(app.fullscreen_idx.is_none());
}

#[test]
fn agy_f4_none_classified_pdf_preserves_open_outcomes() {
    assert_pdf_none_f4_open_outcomes(PdfNoneF4Route::Classified);
}

#[test]
fn agy_f4_none_generic_pdf_preserves_open_outcomes() {
    assert_pdf_none_f4_open_outcomes(PdfNoneF4Route::Generic);
}

#[test]
fn agy_f4_none_owned_pdf_preserves_open_outcomes() {
    assert_pdf_none_f4_open_outcomes(PdfNoneF4Route::Owned);
}

#[test]
fn agy_f4_none_restored_pdf_preserves_open_outcomes() {
    assert_pdf_none_f4_open_outcomes(PdfNoneF4Route::Restore);
}
