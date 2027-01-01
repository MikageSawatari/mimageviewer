//! §1.936: reuse the S3 real-ZIP/disposable-profile fixtures and input handlers.
use super::*;

fn library(app: &mut AppTestEnv, ctx: &egui::Context, name: &str, bytes: Vec<u8>) -> PathBuf {
    let parent = app.tmp.path().join("library");
    std::fs::create_dir_all(&parent).unwrap();
    let path = parent.join(name);
    std::fs::write(&path, bytes).unwrap();
    app.indexer_init = IndexerInit::Unavailable;
    app.load_folder_with_scan(parent, Some(scan_directory(path.parent().unwrap())));
    app.finish_page_identity_preparation_for_test();
    settle(app, ctx);
    app.settings.detached_viewer_open_images_in_window = true;
    app.selected = Some(
        app.items
            .iter()
            .position(|item| item.drag_source_path() == Some(path.as_path()))
            .unwrap(),
    );
    path
}

fn branch_bytes() -> Vec<u8> {
    zip_bytes(&[("A/001.png", png()), ("B/001.png", png())])
}

fn decision(app: &mut App, ctx: &egui::Context) -> DetachedSessionLease {
    app.poll_open_path_classification(ctx);
    let deadline = Instant::now() + WAIT;
    while app.active_detached_session.is_none() {
        assert!(
            app.top_level_grid_view.open_path_classification().is_some(),
            "root open was not admitted: snapshot={} hydration={} input_block={:?}",
            app.is_snapshot_active(),
            app.sidecar_restore_active(),
            app.grid_item_input_block()
        );
        app.poll_open_path_classification(ctx);
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
    let lease = App::detached_session_lease(app.active_detached_window_id().unwrap());
    loop {
        let ready = app
            .with_active_viewer_context(|viewer| {
                tick(viewer, ctx);
                viewer.zip_enumerate_pending.is_none() && viewer.zip_nav.is_some()
            })
            .unwrap();
        if ready {
            return lease;
        }
        assert!(
            Instant::now() < deadline,
            "root grid decision did not arrive"
        );
        std::thread::yield_now();
    }
}

fn frame(app: &mut App, ctx: &egui::Context) {
    let _ = frame_with_cleanup(app, ctx);
}

fn frame_with_cleanup(app: &mut App, ctx: &egui::Context) -> Option<(ShownViewportOutput, bool)> {
    let mut cleanup = None;
    ctx.run_pass(Default::default(), |ctx| {
        ctx.root_ui(|ui| {
            cleanup = app.update_active_viewer_context(ui, None).cleanup_output;
        });
    })
    .drop_without_applying_deltas();
    cleanup
}

fn hold_root_enumeration(
    app: &mut App,
) -> mpsc::Sender<Result<crate::zip_loader::PreparedZipEnumeration, String>> {
    let (tx, rx) = mpsc::channel();
    app.with_active_viewer_context(|viewer| {
        let pending = viewer.zip_enumerate_pending.as_mut().unwrap();
        pending.cancel.store(true, Ordering::Relaxed);
        pending.cancel = Arc::new(AtomicBool::new(false));
        pending.rx = rx;
    })
    .unwrap();
    tx
}

fn finish_return(app: &mut App, ctx: &egui::Context, lease: DetachedSessionLease) {
    frame(app, ctx);
    assert_eq!(
        app.detached_window_state(lease.window_id),
        Some(DetachedWindowState::Closing)
    );
    app.finish_direct_navigation_scan_for_test();
    settle(app, ctx);
    if app.active_viewer_context_id().is_some() {
        frame(app, ctx);
    }
    assert!(app.locate_window_context(lease.window_id).is_none());
}

#[test]
fn section1936_root_grid_list_inputs_and_collapsed_formats() {
    for input in ["enter", "pad", "double_click"] {
        for kind in ["dirs", "wrapper", "nested", "cbz", "empty"] {
            let mut app = setup_app();
            let ctx = egui::Context::default();
            let bytes = match kind {
                "wrapper" => {
                    zip_bytes(&[("wrapper/A/001.png", png()), ("wrapper/B/001.png", png())])
                }
                "nested" => {
                    let inner = zip_bytes(&[("001.png", png())]);
                    zip_bytes(&[("vol1.zip", inner.clone()), ("vol2.zip", inner)])
                }
                "empty" => zip_bytes(&[]),
                _ => branch_bytes(),
            };
            let book = library(
                &mut app,
                &ctx,
                if kind == "cbz" {
                    "book.cbz"
                } else {
                    "book.zip"
                },
                bytes,
            );
            let notice = app.feedback_toasts_for_test.len();
            if input == "double_click" {
                // Reuse S3's real grid input fixture, including font installation
                // and the rendered grid origin. This source is a physical list.
                double_click_with_snapshot(
                    app,
                    |_| (),
                    |app, ctx, ()| {
                        let lease = decision(app, ctx);
                        finish_return(app, ctx, lease);
                        assert_eq!(app.effective_folder(), Some(book));
                        assert_eq!(app.feedback_toasts_for_test.len(), notice);
                        assert!(
                            app.items
                                .iter()
                                .all(|item| matches!(item, GridItem::ZipDir { .. }))
                        );
                        assert_eq!(
                            app.zip_nav.as_ref().unwrap().current().join("/"),
                            if kind == "wrapper" { "wrapper" } else { "" }
                        );
                    },
                );
            } else {
                if input == "enter" {
                    send_enter(&mut app, &ctx);
                } else {
                    assert!(app.handle_gamepad_grid_accept(&ctx).is_none());
                }
                let lease = decision(&mut app, &ctx);
                assert!(app.detached_loading_lease_is_preparing(lease));
                app.with_active_viewer_context(|viewer| {
                    assert!(viewer.fs_nav_after_pdf_enumerate.is_none());
                    assert!(!viewer.book_composition.is_pending());
                    assert!(!viewer.sidecar_restore_active());
                })
                .unwrap();
                finish_return(&mut app, &ctx, lease);
                assert_eq!(app.effective_folder(), Some(book));
                assert_eq!(app.feedback_toasts_for_test.len(), notice);
                assert!(
                    app.items
                        .iter()
                        .all(|item| matches!(item, GridItem::ZipDir { .. }))
                );
                assert_eq!(
                    app.zip_nav.as_ref().unwrap().current().join("/"),
                    if kind == "wrapper" { "wrapper" } else { "" }
                );
            }
        }
    }
}

#[test]
fn section1936_root_pages_keep_detached_destination_and_main_source() {
    for names in [
        vec!["one/001.png", "one/002.png"],
        vec!["001.png", "A/001.png", "B/001.png"],
    ] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        let bytes = zip_bytes(&names.iter().map(|name| (*name, png())).collect::<Vec<_>>());
        library(&mut app, &ctx, "pages.zip", bytes);
        let before = (
            app.items.clone(),
            app.items_generation,
            app.address.clone(),
            app.selected,
            app.current_folder.clone(),
        );
        send_enter(&mut app, &ctx);
        app.settle_open_path_classification_for_test();
        settle_detached(&mut app, &ctx);
        assert_eq!(
            (
                app.items.clone(),
                app.items_generation,
                app.address.clone(),
                app.selected,
                app.current_folder.clone(),
            ),
            before
        );
        app.with_active_viewer_context(|viewer| {
            assert_eq!(entry(viewer), names[0]);
        })
        .unwrap();
    }
}

#[test]
fn section1936_cache_owner_handoff_and_nested_cache_reentry() {
    for converted in [false, true] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        let source = library(
            &mut app,
            &ctx,
            if converted { "source.7z" } else { "source.zip" },
            if converted {
                b"converted fixture".to_vec()
            } else {
                zip_bytes(&[("nested.rar", b"RAR fixture".to_vec())])
            },
        );
        let backing = app.tmp.path().join("cache.zip");
        std::fs::write(&backing, branch_bytes()).unwrap();
        let stamp = std::fs::metadata(&source).unwrap();
        app.archive_cache_db
            .as_ref()
            .unwrap()
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&stamp),
                stamp.len() as i64,
                if converted {
                    crate::archive_converter::ArchiveFormat::SevenZ
                } else {
                    crate::archive_converter::ArchiveFormat::Zip
                },
                &backing,
                std::fs::metadata(&backing).unwrap().len() as i64,
                2,
                false,
            )
            .unwrap();
        let old_seq = app.detached_grid_archive_open_request_seq;
        send_enter(&mut app, &ctx);
        let lease = decision(&mut app, &ctx);
        if converted {
            assert!(
                app.detached_grid_archive_open_request_seq > old_seq + 1,
                "handoff invalidates the old conversion owner"
            );
        }
        finish_return(&mut app, &ctx, lease);
        assert_eq!(app.effective_folder(), Some(source.clone()));
        assert_eq!(app.archive_source_override.as_ref(), Some(&source));
        assert!(
            app.items
                .iter()
                .all(|item| matches!(item, GridItem::ZipDir { .. }))
        );
    }
}

#[test]
fn section1936_nested_cache_with_direct_pages_preserves_detached_book() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let source = library(
        &mut app,
        &ctx,
        "nested.zip",
        zip_bytes(&[("part.rar", b"RAR fixture".to_vec())]),
    );
    let backing = app.tmp.path().join("direct-pages-cache.zip");
    write_pages(&backing, &["001.png", "002.png"]);
    let stamp = std::fs::metadata(&source).unwrap();
    app.archive_cache_db
        .as_ref()
        .unwrap()
        .record(
            &source,
            crate::ui_helpers::mtime_secs(&stamp),
            stamp.len() as i64,
            crate::archive_converter::ArchiveFormat::Zip,
            &backing,
            std::fs::metadata(&backing).unwrap().len() as i64,
            2,
            false,
        )
        .unwrap();
    let before = (
        app.items.clone(),
        app.items_generation,
        app.current_folder.clone(),
        app.address.clone(),
        app.selected,
    );
    send_enter(&mut app, &ctx);
    settle_detached(&mut app, &ctx);
    app.with_active_viewer_context(|viewer| {
        assert_eq!(entry(viewer), "001.png");
        assert_eq!(viewer.effective_folder(), Some(source));
        assert_eq!(viewer.current_folder, Some(backing));
    })
    .unwrap();
    assert_eq!(
        (
            app.items.clone(),
            app.items_generation,
            app.current_folder.clone(),
            app.address.clone(),
            app.selected
        ),
        before
    );
}

#[test]
fn section1936_unmatched_source_keeps_root_book_without_authority() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let backing = library(
        &mut app,
        &ctx,
        "backing.zip",
        zip_bytes(&[("001.png", png())]),
    );
    let logical = app.tmp.path().join("original.7z");
    std::fs::write(&logical, b"converted source fixture").unwrap();
    let plan = app.attach_root_grid_list_authority(DetachedGridItemOpenPlan::Descriptor {
        descriptor: ViewerContextDescriptor::Zip {
            path: backing,
            target: DetachedZipTarget::RootBook,
            archive_source_override: Some(logical.clone()),
        },
        collection_restore: None,
    });
    let DetachedGridItemOpenPlan::Descriptor { descriptor, .. } = plan else {
        unreachable!()
    };
    assert!(matches!(
        &descriptor,
        ViewerContextDescriptor::Zip {
            target: DetachedZipTarget::RootBook,
            ..
        }
    ));
    assert!(app.start_active_detached_book_context(descriptor, &ctx, None, None));
    settle_detached(&mut app, &ctx);
    app.with_active_viewer_context(|viewer| {
        assert_eq!(entry(viewer), "001.png");
        assert_eq!(viewer.effective_folder(), Some(logical.clone()));
    })
    .unwrap();
    let plan = app.attach_root_grid_list_authority(
        DetachedGridItemOpenPlan::ConvertibleArchiveCandidate {
            path: logical,
            target: DetachedZipTarget::RootBook,
            collection_restore: None,
        },
    );
    assert!(matches!(
        plan,
        DetachedGridItemOpenPlan::ConvertibleArchiveCandidate {
            target: DetachedZipTarget::RootBook,
            ..
        }
    ));
}

#[test]
fn section1936_nested_rar_decides_before_detached_conversion_proposal() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let source = library(
        &mut app,
        &ctx,
        "nested.zip",
        zip_bytes(&[("part.rar", b"RAR fixture".to_vec())]),
    );
    send_enter(&mut app, &ctx);
    let lease = decision(&mut app, &ctx);
    assert!(app.archive_convert.is_none());
    app.with_active_viewer_context(|viewer| assert!(viewer.sidecar_restore.is_none()))
        .unwrap();
    frame(&mut app, &ctx);
    assert_eq!(
        app.detached_window_state(lease.window_id),
        Some(DetachedWindowState::Closing)
    );
    // Main owns the existing nested-conversion policy after the handoff.
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_some()
            || app.effective_folder() == Some(source)
    );
}

#[test]
fn section1936_same_pass_shell_x_escape_and_no_cancel() {
    for cancel in ["x", "escape", "none"] {
        std::thread::spawn(move || {
            let mut app = setup_app();
            let ctx = egui::Context::default();
            let book = library(&mut app, &ctx, "branches.zip", branch_bytes());
            let before = (
                app.items.clone(),
                app.items_generation,
                app.address.clone(),
                app.selected,
            );
            send_enter(&mut app, &ctx);
            app.settle_open_path_classification_for_test();
            let lease = App::detached_session_lease(app.active_detached_window_id().unwrap());
            let tx = hold_root_enumeration(&mut app);
            tx.send(Ok(prepared(&app, &book))).unwrap();
            let calls = std::rc::Rc::new(std::cell::Cell::new(0));
            let seen = calls.clone();
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                seen.set(seen.get() + 1);
                ctx.run_ui(
                    egui::RawInput {
                        viewport_id: viewport.ids.this,
                        events: if cancel == "escape" {
                            vec![egui::Event::Key {
                                key: egui::Key::Escape,
                                physical_key: Some(egui::Key::Escape),
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }]
                        } else {
                            vec![]
                        },
                        viewports: [
                            (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                            (
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    events: if cancel == "x" {
                                        vec![egui::ViewportEvent::Close]
                                    } else {
                                        vec![]
                                    },
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                    |ui| (viewport.viewport_ui_cb)(ui),
                )
                .drop_without_applying_deltas();
            });
            ctx.set_embed_viewports(false);
            frame(&mut app, &ctx);
            assert!(
                calls.get() > 0,
                "the actual shell callback must adjudicate input"
            );
            assert!(
                app.detached_window_manager
                    .take_initial_open_terminal(lease)
                    .is_none()
            );
            if cancel == "none" {
                assert_eq!(
                    app.detached_window_state(lease.window_id),
                    Some(DetachedWindowState::Closing)
                );
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_some()
                );
            } else {
                assert_eq!(
                    (
                        app.items.clone(),
                        app.items_generation,
                        app.address.clone(),
                        app.selected
                    ),
                    before
                );
                assert!(
                    app.top_level_grid_view
                        .history_navigation_transition()
                        .is_none()
                );
            }
        })
        .join()
        .unwrap();
    }
}

#[test]
fn section1936_main_adopted_move_and_pending_direct_scan_win() {
    for adopted in [false, true] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        library(&mut app, &ctx, "branches.zip", branch_bytes());
        send_enter(&mut app, &ctx);
        let lease = decision(&mut app, &ctx);
        let destination = app.tmp.path().join("new-main");
        std::fs::create_dir_all(&destination).unwrap();
        app.open_direct_navigation_target_at_stage(
            destination.clone(),
            None,
            OpenRequestOwner::Navigation,
            None,
            None,
            StartupListIntent::ExplicitList,
            MainListRequestStage::Admission,
            DirectoryScanRoute::MainWorker,
        );
        assert!(app.direct_navigation_scan_pending());
        if adopted {
            app.finish_direct_navigation_scan_for_test();
        }
        let before = (
            app.current_folder.clone(),
            app.items_generation,
            app.address.clone(),
        );
        let notices = app.feedback_toasts_for_test.len();
        frame(&mut app, &ctx);
        assert_eq!(
            (
                app.current_folder.clone(),
                app.items_generation,
                app.address.clone()
            ),
            before
        );
        assert_eq!(
            app.detached_window_state(lease.window_id),
            Some(DetachedWindowState::Closing)
        );
        assert_eq!(app.feedback_toasts_for_test.len(), notices + 1);
        app.finish_direct_navigation_scan_for_test();
        assert_eq!(app.current_folder, Some(destination));
    }
}

#[test]
fn section1936_settings_dialog_at_take_preserves_main_and_history() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let book = library(&mut app, &ctx, "branches.zip", branch_bytes());
    send_enter(&mut app, &ctx);
    app.settle_open_path_classification_for_test();
    let lease = App::detached_session_lease(app.active_detached_window_id().unwrap());
    let tx = hold_root_enumeration(&mut app);
    let main_state = |app: &App| {
        (
            app.items.clone(),
            app.items_generation,
            app.current_folder.clone(),
            app.address.clone(),
            app.selected,
            app.visible_indices.clone(),
            app.grid_scroll.offset(),
            app.grid_scroll.session(),
            app.select_after_load.clone(),
            app.folder_nav_history_snapshot(),
            format!("{:?}", app.facet_navigation),
        )
    };
    let before = main_state(&app);
    let notices = app.feedback_toasts_for_test.len();

    // Settings opens while enumeration is outstanding. This is a general dialog,
    // outside the document-specific modal and pending-list input predicates.
    app.show_preferences = true;
    assert!(!app.document_open_modal_admission_blocked());
    assert!(app.grid_item_input_allowed());
    assert!(!app.grid_open_from_click_allowed());
    tx.send(Ok(prepared(&app, &book))).unwrap();
    // The real update polls the ZIP, delivers its terminal, then takes it in main.
    let sampled_cleanup = frame_with_cleanup(&mut app, &ctx);
    assert_eq!(
        app.detached_window_state(lease.window_id),
        Some(DetachedWindowState::Closing)
    );
    assert!(
        app.fs_viewport_cleanup_pending(sampled_cleanup),
        "T12: root must observe Closing established after the mount's sample"
    );
    assert!(
        app.detached_window_manager
            .take_initial_open_terminal(lease)
            .is_none()
    );
    assert_eq!(main_state(&app), before);
    assert!(app.show_preferences);
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    assert_eq!(app.feedback_toasts_for_test.len(), notices + 1);
    assert_eq!(
        app.feedback_toasts_for_test[notices].0,
        "書庫の中のフォルダ一覧を開けませんでした。もう一度開いてください"
    );

    app.show_preferences = false;
    frame(&mut app, &ctx);
    assert!(app.locate_window_context(lease.window_id).is_none());
    app.consume_root_grid_list_terminal(lease);
    assert_eq!(main_state(&app), before);
    assert_eq!(app.feedback_toasts_for_test.len(), notices + 1);
}

#[test]
fn section1936_zero_visible_pages_notice_is_initial_detached_only() {
    use crate::book_composition::{
        BookComposition, BookCompositionService, CompositionPageRef, PageDomain, ReadingDirection,
    };
    for detached in [false, true] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        library(
            &mut app,
            &ctx,
            "pages.zip",
            zip_bytes(&[("001.png", png())]),
        );
        let book = app.current_folder.as_ref().unwrap().join("pages.zip");
        let (service, owner) =
            BookCompositionService::spawn_at(app.tmp.path().join("composition"), None).unwrap();
        let page = CompositionPageRef::ArchiveEntry {
            entry_name: "001.png".into(),
        };
        let mut composition = BookComposition::new(ReadingDirection::Ltr, vec![page.clone()]);
        composition.hidden_pages.push(page);
        service
            .save(
                BookScopeKey::archive(&book, &[]).unwrap(),
                PageDomain::ArchiveLevel { prefix: "".into() },
                composition,
            )
            .recv_timeout(WAIT)
            .unwrap()
            .status
            .unwrap();
        app.install_book_composition_runtime(service);
        let before = app.current_folder.clone();
        if detached {
            send_enter(&mut app, &ctx);
            app.settle_open_path_classification_for_test();
            let window = app.active_detached_window_id().unwrap();
            settle_detached(&mut app, &ctx);
            assert_eq!(
                app.detached_window_state(window),
                Some(DetachedWindowState::Closing)
            );
            assert_eq!(app.current_folder, before);
            assert!(
                app.feedback_toasts_for_test
                    .iter()
                    .any(|notice| notice.0 == "この本には表示できるページがありません")
            );
            frame(&mut app, &ctx);
            assert!(app.locate_window_context(window).is_none());
        } else {
            // Feed the real PDF enumeration-success handler a zero-page worker result.
            // No PDFium process is required for this state-transition regression.
            let notices = app.feedback_toasts_for_test.len();
            let pdf = app.tmp.path().join("zero.pdf");
            app.fs_nav_after_pdf_enumerate = Some(DeferredFsReopen {
                viewer_adoption: ViewerOpenAdoption::ContextContinuation,
                history_trigger: HistoryTrigger::UserChosen,
                resume_slideshow: false,
                target: DeferredFsTarget::First(crate::app::ArchiveBookEntry::Activation),
                position: false.into(),
                from_explicit_open: true,
                preserve_after_password_prompt: false,
            });
            let _ = app.finish_pdf_enumerate_success(
                pdf.clone(),
                None,
                Vec::new().into(),
                StartupListIntent::ExplicitList,
            );
            app.finish_page_identity_preparation_for_test();
            assert_eq!(app.feedback_toasts_for_test.len(), notices);
            assert_eq!(app.current_folder, Some(pdf));
            assert!(app.items.is_empty());
        }
        owner.shutdown_and_join();
    }
}

#[test]
fn section1936_main_list_matches_full_feature_effects_once() {
    let mut results = Vec::new();
    for detached in [false, true] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        let book = library(&mut app, &ctx, "branches.zip", branch_bytes());
        let source = app.folder_nav_current_entry().unwrap();
        let history_before = app.active_folder_history_vectors().0.len();
        if detached {
            send_enter(&mut app, &ctx);
            let lease = decision(&mut app, &ctx);
            finish_return(&mut app, &ctx, lease);
        } else {
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.auto_fullscreen_zip_pdf = false;
            let index = app.selected.unwrap();
            let Some(crate::ui_main::AddressBarNav::GridVirtual(intent)) =
                app.accept_grid_container_open(&ctx, index)
            else {
                panic!("full-feature root list intent");
            };
            assert!(app.start_grid_virtual_open(intent));
            settle(&mut app, &ctx);
        }
        assert_eq!(app.effective_folder(), Some(book));
        assert_eq!(
            app.active_folder_history_vectors().0.len(),
            history_before + 1,
            "record only the main adoption"
        );
        assert_eq!(app.folder_history_back_entry(), Some(&source));
        assert!(!app.pending_auto_fs_open);
        assert!(app.fullscreen_idx.is_none());
        results.push((
            app.items
                .iter()
                .map(|item| match item {
                    GridItem::ZipDir { dir_prefix, .. } => dir_prefix.clone(),
                    _ => panic!("root list"),
                })
                .collect::<Vec<_>>(),
            app.visible_indices.clone(),
            app.selected,
            app.address
                .replace(&app.tmp.path().to_string_lossy().to_string(), "<tmp>"),
            app.reading_history_return_from.is_some(),
            app.settings.rating_filter,
            app.rating_filter_suppressed_at.is_some(),
        ));
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn section1936_real_conversion_retains_root_authority() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let source = library(&mut app, &ctx, "source.7z", vec![]);
    let mut writer = sevenz_rust2::ArchiveWriter::create(&source).unwrap();
    for name in ["A/001.png", "B/001.png"] {
        writer
            .push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file(name),
                Some(std::io::Cursor::new(png())),
            )
            .unwrap();
    }
    writer.finish().unwrap();
    app.settings
        .set_archive_file_handling(crate::settings::ArchiveFileHandling::Convert);
    send_enter(&mut app, &ctx);
    app.settle_open_path_classification_for_test();
    let deadline = Instant::now() + WAIT;
    loop {
        poll_conversion(&mut app, &ctx);
        let ready = app
            .with_active_viewer_context(|viewer| {
                tick(viewer, &ctx);
                viewer.zip_nav.is_some() && viewer.zip_enumerate_pending.is_none()
            })
            .unwrap();
        if ready && app.archive_convert.is_none() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "conversion did not deliver root authority"
        );
        std::thread::yield_now();
    }
    let lease = App::detached_session_lease(app.active_detached_window_id().unwrap());
    finish_return(&mut app, &ctx, lease);
    assert_eq!(app.effective_folder(), Some(source));
    assert!(
        app.items
            .iter()
            .all(|item| matches!(item, GridItem::ZipDir { .. }))
    );
}

#[test]
fn section1936_main_pending_pane_traversal_and_star_grid_win() {
    for movement in ["pane", "traversal", "star_grid", "activate", "deactivate"] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        let book = library(&mut app, &ctx, "branches.zip", branch_bytes());
        let destination = book.parent().unwrap().join("00-next-folder");
        std::fs::create_dir(&destination).unwrap();
        // Install the extra physical row through the existing directory path.
        app.load_folder_with_scan(
            book.parent().unwrap().to_owned(),
            Some(scan_directory(book.parent().unwrap())),
        );
        app.finish_page_identity_preparation_for_test();
        if matches!(movement, "star_grid" | "deactivate") {
            app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
            assert!(app.sidecar_restore_blocks_projected_context());
            assert!(
                app.any_dialog_open(),
                "snapshot preparation owns the input gate"
            );
            // Activation starts a fresh immutable page-index preparation. The real
            // input gate rejects Enter until that owner has published the snapshot.
            app.finish_page_identity_preparation_for_test();
        }
        assert!(
            !app.sidecar_restore_active(),
            "{movement}: source must admit input"
        );
        assert!(
            app.grid_item_input_allowed(),
            "{movement}: source must admit input"
        );
        app.selected = Some(
            app.items
                .iter()
                .position(|item| matches!(item, GridItem::ZipFile(path) if path == &book))
                .unwrap(),
        );
        send_enter(&mut app, &ctx);
        let lease = decision(&mut app, &ctx);
        match movement {
            "pane" => app.start_folder_pane_open(destination.clone()),
            "traversal" => {
                app.start_folder_nav(book.parent().unwrap().to_owned(), true, FolderNavMode::Grid)
            }
            "star_grid" => {
                assert!(app.snapshot_navigate_grid(true));
                assert!(app.direct_navigation_scan_pending());
                assert!(
                    matches!(&app.folder_pane_open_pending.as_ref().unwrap().purpose,
                    FolderOpenScanPurpose::SnapshotEntryOpen(call) if call.move_kind.is_grid())
                );
                assert!(
                    !app.main_list_request_blocks_grid_list_order(),
                    "ListOrder's direct-scan exclusion stays intact"
                );
            }
            "activate" => app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed),
            "deactivate" => app.deactivate_snapshot(),
            _ => unreachable!(),
        }
        let before = (
            app.items.clone(),
            app.items_generation,
            app.current_folder.clone(),
            app.address.clone(),
        );
        let notices = app.feedback_toasts_for_test.len();
        frame(&mut app, &ctx);
        assert_eq!(
            (
                app.items.clone(),
                app.items_generation,
                app.current_folder.clone(),
                app.address.clone()
            ),
            before,
            "{movement}"
        );
        assert_eq!(
            app.detached_window_state(lease.window_id),
            Some(DetachedWindowState::Closing)
        );
        assert_eq!(
            app.feedback_toasts_for_test.len(),
            notices + 1,
            "{movement}"
        );
        assert!(
            app.detached_window_manager
                .take_initial_open_terminal(lease)
                .is_none()
        );
    }
}

#[test]
fn section1936_cancel_park_replace_and_remote_discard_terminal() {
    for terminal in ["cancel", "park", "replace", "remote"] {
        let mut app = setup_app();
        let ctx = egui::Context::default();
        library(&mut app, &ctx, "branches.zip", branch_bytes());
        send_enter(&mut app, &ctx);
        let lease = decision(&mut app, &ctx);
        let before = (app.items.clone(), app.items_generation, app.address.clone());
        match terminal {
            "cancel" => assert!(app.cancel_detached_loading_shell_from_main(lease, "1936_cancel")),
            "park" => {
                // The runtime can survive park: terminal discard must be explicit.
                app.transition_detached_window_state(
                    lease.window_id,
                    DetachedWindowState::Parked,
                    "1936_park",
                );
                assert!(
                    app.detached_window_manager
                        .runtime(lease.window_id)
                        .is_some()
                );
            }
            "replace" => {
                assert!(app.park_and_close_current_active_detached_viewer(&ctx));
            }
            "remote" => {
                app.invalidate_local_viewer_open_intents_for_remote();
                app.close_all_viewer_sessions_with_cause(&ctx, ViewerCloseCause::RemoteAcquire)
                    .unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            app.detached_window_manager
                .take_initial_open_terminal(lease)
                .is_none(),
            "{terminal}"
        );
        app.consume_root_grid_list_terminal(lease);
        assert_eq!(
            (app.items.clone(), app.items_generation, app.address.clone()),
            before,
            "{terminal}"
        );
    }
}

#[test]
fn section1936_sibling_items_session_runtime_and_queues_are_unchanged() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    library(&mut app, &ctx, "branches.zip", branch_bytes());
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
    settle_detached(&mut app, &ctx);
    let sibling = app.active_viewer_context_id().unwrap();
    let window = app.active_detached_window_id().unwrap();
    app.with_active_viewer_context(|viewer| {
        let page = viewer.fullscreen_idx.unwrap();
        let pixels = Arc::new(egui::ColorImage::filled([8, 12], egui::Color32::WHITE));
        let tex = ctx.load_texture(
            "1936-sibling",
            (*pixels).clone(),
            egui::TextureOptions::LINEAR,
        );
        viewer.fs_cache.insert(
            page,
            FsCacheEntry::Static {
                pdf_metadata: None,
                preview: None,
                pdf_rerender_failures: vec![],
                tex,
                pixels,
                source_dims: Some([8, 12]),
                load_seq: 0,
                animation: crate::fs_animation::StaticAnimationState::Still,
            },
        );
        viewer.mark_active_detached_viewport_rendered(&ctx);
    })
    .unwrap();
    assert!(app.park_and_close_current_active_detached_viewer(&ctx));
    let before = app
        .with_viewer_context(sibling, |viewer| {
            viewer.reload_queue = Some(Arc::new((
                std::sync::Mutex::new(Vec::new()),
                std::sync::Condvar::new(),
            )));
            viewer.heavy_io_queue = Some(Arc::new((
                std::sync::Mutex::new(Vec::new()),
                std::sync::Condvar::new(),
            )));
            (
                sibling_context_state(viewer),
                viewer.fullscreen_idx,
                Arc::clone(&viewer.cancel_token),
                viewer.reload_queue.clone().unwrap(),
                viewer.heavy_io_queue.clone().unwrap(),
                viewer.cancel_token.load(Ordering::Relaxed),
                viewer.fs_pending.len(),
                viewer.fs_upload_backlog.len(),
                (
                    viewer.viewer_presentation,
                    viewer.detached_viewer_independent_active,
                    viewer.viewer_context_window(viewer.projected_viewer_context_id()),
                ),
            )
        })
        .unwrap();
    let runtime_before = (
        app.detached_window_state(window),
        app.detached_window_manager
            .runtime(window)
            .unwrap()
            .placement,
        app.detached_window_manager.runtime(window).unwrap().linked,
    );
    send_enter(&mut app, &ctx);
    let lease = decision(&mut app, &ctx);
    finish_return(&mut app, &ctx, lease);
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
        assert_eq!(sibling_context_state(viewer), before.0);
        assert_eq!(viewer.fullscreen_idx, before.1);
        assert!(Arc::ptr_eq(&viewer.cancel_token, &before.2));
        assert!(Arc::ptr_eq(
            viewer.reload_queue.as_ref().unwrap(),
            &before.3
        ));
        assert!(Arc::ptr_eq(
            viewer.heavy_io_queue.as_ref().unwrap(),
            &before.4
        ));
        assert_eq!(viewer.cancel_token.load(Ordering::Relaxed), before.5);
        assert_eq!(
            (viewer.fs_pending.len(), viewer.fs_upload_backlog.len()),
            (before.6, before.7)
        );
        assert_eq!(
            (
                viewer.viewer_presentation,
                viewer.detached_viewer_independent_active,
                viewer.viewer_context_window(viewer.projected_viewer_context_id())
            ),
            before.8
        );
    })
    .unwrap();
    assert_eq!(
        app.locate_window_context(window),
        Some((sibling, ContextResidence::AtRest))
    );
}

/// Unlike S3's main-list snapshot, this reads only bundle-owned state.
/// facet_navigation and Settings are App-global main owners, not mounted siblings.
#[derive(Debug, PartialEq)]
struct SiblingContextState {
    items: Vec<GridItem>,
    generation: u64,
    prefix: Vec<String>,
    raw: Vec<String>,
    selected: Option<usize>,
    scroll: f32,
    folder: Option<PathBuf>,
    address: String,
    visible: Vec<usize>,
    has_chosen_return: bool,
}

fn sibling_context_state(viewer: &App) -> SiblingContextState {
    let nav = viewer.zip_nav.as_ref().unwrap();
    SiblingContextState {
        items: viewer.items.clone(),
        generation: viewer.items_generation,
        prefix: nav.current().to_vec(),
        raw: nav.current_raw().to_vec(),
        selected: viewer.selected,
        scroll: viewer.grid_scroll.offset(),
        folder: viewer.current_folder.clone(),
        address: viewer.address.clone(),
        visible: viewer.visible_indices.clone(),
        has_chosen_return: nav.chosen_list_return_plan().is_some(),
    }
}

#[test]
fn section1936_authority_capture_does_not_take_main_selection_or_record_history() {
    let mut app = setup_app();
    let ctx = egui::Context::default();
    let book = library(
        &mut app,
        &ctx,
        "pages.zip",
        zip_bytes(&[("001.png", png())]),
    );
    app.select_after_load = Some(AfterLoadSelection::ExactPath(book));
    let before = (
        app.select_after_load.clone(),
        app.items_generation,
        app.selected,
        app.folder_nav_back_stack.clone(),
        app.folder_nav_forward_stack.clone(),
    );
    let plan = match app.detached_grid_item_open_plan(app.selected.unwrap(), true) {
        DetachedBuild::Built(plan) => plan,
        _ => panic!("root grid plan"),
    };
    let plan = app.attach_root_grid_list_authority(plan);
    assert!(matches!(
        plan,
        DetachedGridItemOpenPlan::Descriptor {
            descriptor: ViewerContextDescriptor::Zip {
                target: DetachedZipTarget::RootGridOpen(_),
                ..
            },
            ..
        }
    ));
    assert_eq!(
        (
            app.select_after_load.clone(),
            app.items_generation,
            app.selected,
            app.folder_nav_back_stack.clone(),
            app.folder_nav_forward_stack.clone()
        ),
        before
    );
}

#[test]
fn section1936_enumerating_shell_cancel_rejects_late_result() {
    for os_close in [false, true] {
        std::thread::spawn(move || {
            let mut app = setup_app();
            let ctx = egui::Context::default();
            let book = library(&mut app, &ctx, "branches.zip", branch_bytes());
            let before = (
                app.items.clone(),
                app.items_generation,
                app.current_folder.clone(),
                app.address.clone(),
            );
            send_enter(&mut app, &ctx);
            app.settle_open_path_classification_for_test();
            let lease = App::detached_session_lease(app.active_detached_window_id().unwrap());
            let tx = hold_root_enumeration(&mut app);
            egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
                ctx.run_ui(
                    egui::RawInput {
                        viewport_id: viewport.ids.this,
                        events: if os_close {
                            vec![]
                        } else {
                            vec![egui::Event::Key {
                                key: egui::Key::Escape,
                                physical_key: Some(egui::Key::Escape),
                                pressed: true,
                                repeat: false,
                                modifiers: egui::Modifiers::NONE,
                            }]
                        },
                        viewports: [
                            (egui::ViewportId::ROOT, egui::ViewportInfo::default()),
                            (
                                viewport.ids.this,
                                egui::ViewportInfo {
                                    parent: Some(egui::ViewportId::ROOT),
                                    events: if os_close {
                                        vec![egui::ViewportEvent::Close]
                                    } else {
                                        vec![]
                                    },
                                    ..Default::default()
                                },
                            ),
                        ]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    },
                    |ui| (viewport.viewport_ui_cb)(ui),
                )
                .drop_without_applying_deltas();
            });
            ctx.set_embed_viewports(false);
            frame(&mut app, &ctx);
            assert!(
                tx.send(Ok(prepared(&app, &book))).is_err(),
                "cancel drops exactly this producer's receiver"
            );
            assert!(
                app.detached_window_manager
                    .take_initial_open_terminal(lease)
                    .is_none()
            );
            assert_eq!(
                (
                    app.items.clone(),
                    app.items_generation,
                    app.current_folder.clone(),
                    app.address.clone()
                ),
                before
            );
        })
        .join()
        .unwrap();
    }
}
