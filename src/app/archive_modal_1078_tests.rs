//! §1.1078: entry characterization captured before changing production admission.
use super::*;
use crate::ui_dialogs::archive_convert::{
    ArchiveConvertCompletionPolicy, ArchiveConvertPhase, ArchiveConvertState,
};
use crate::ui_dialogs::archive_convert::{
    ArchiveConvertMsg, ArchiveConvertProgressShared, ArchiveScanOutcome,
};

pub(super) fn hidden_rar_scan(app: &mut App) -> Arc<AtomicBool> {
    let (_tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    app.archive_convert = Some(Box::new(ArchiveConvertState {
        src_path: PathBuf::from("C:/hidden.rar"),
        input_seq: 0,
        format: ArchiveFormat::Rar,
        password: None,
        password_input: String::new(),
        phase: ArchiveConvertPhase::Scanning,
        cancel: Arc::clone(&cancel),
        rx,
        pending_nav: None,
        pending_direct_nav: None,
        allow_direct_read: true,
        completion: ArchiveConvertCompletionPolicy::Navigation(app.archive_convert_context_id()),
        restore_intent: StartupListIntent::ExplicitList,
        pending_sibling_output: None,
        auto_fullscreen: false,
        deferred_fullscreen: None,
        suppress_confirm: false,
        suppress_confirm_next_time: false,
    }));
    cancel
}

#[test]
fn section1078_hidden_rar_scan_keeps_the_open_admission_gate_open() {
    let mut app = setup_app_for_test();
    let cancel = hidden_rar_scan(&mut app);
    assert!(!app.archive_convert_dialog_visible());
    assert!(!app.document_open_modal_admission_blocked());
    assert!(!cancel.load(Ordering::Relaxed));
}

#[test]
fn section1078_hidden_scan_same_folder_refresh_keeps_owner_but_navigation_replaces_it() {
    let mut app = setup_app_for_test();
    let current = app.tmp.path().join("shown");
    app.current_folder = Some(current.clone());
    let cancel = hidden_rar_scan(&mut app);
    assert!(!app.cancel_archive_convert_for_navigation_to(&current, "same_folder_refresh"));
    assert!(!cancel.load(Ordering::Relaxed));
    let other = app.tmp.path().join("other");
    assert!(app.claim_open_request_owner(&other, &OpenRequestOwner::Navigation));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(app.archive_convert.is_none());
}

#[test]
fn section1078_hidden_scan_repeated_dfs_input_accumulates_without_replacing_archive() {
    let mut app = setup_app_for_test();
    let cancel = hidden_rar_scan(&mut app);
    let (tx, rx) = mpsc::channel();
    let dfs_cancel = Arc::new(AtomicBool::new(false));
    app.folder_nav_pending = Some(FolderNavPending {
        owner: app.capture_folder_nav_request_owner_with_cancel(Arc::clone(&dfs_cancel)),
        rx: rx.into(),
        forward: true,
        mode: FolderNavMode::Fullscreen,
    });
    app.start_folder_nav(
        app.tmp.path().join("shown"),
        true,
        FolderNavMode::Fullscreen,
    );
    assert_eq!(app.pending_folder_nav_steps, 1);
    assert!(!dfs_cancel.load(Ordering::Relaxed));
    assert!(!cancel.load(Ordering::Relaxed));
    drop(tx);
}

#[test]
fn section1078_all_visible_archive_phases_block_new_open_and_f12() {
    let mut app = setup_app_for_test();
    hidden_rar_scan(&mut app);
    for phase in [
        ArchiveConvertPhase::Scanning,
        ArchiveConvertPhase::Confirm {
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
        ArchiveConvertPhase::PasswordRequired {
            message: None,
            resume: crate::ui_dialogs::archive_convert::ArchivePasswordResume::Scan,
        },
        ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        },
        ArchiveConvertPhase::Error {
            message: "failure".into(),
        },
    ] {
        let state = app.archive_convert.as_mut().unwrap();
        state.allow_direct_read = false;
        state.phase = phase;
        let enabled = app.settings.detached_viewer_enabled;
        let cancel = Arc::clone(&app.archive_convert.as_ref().unwrap().cancel);
        let rows = app.items.clone();
        assert!(app.document_open_modal_admission_blocked());
        assert!(
            !app.claim_open_request_owner(
                &PathBuf::from("C:/other"),
                &OpenRequestOwner::Navigation
            )
        );
        app.toggle_detached_viewer_mode();
        app.start_folder_nav(PathBuf::from("C:/other"), true, FolderNavMode::Grid);
        assert!(app.folder_nav_pending.is_none());
        let history = app.folder_nav_history_snapshot();
        app.dispatch_folder_history_input_for_test(FolderHistoryDirection::Back);
        assert_eq!(app.folder_nav_history_snapshot(), history);
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert_eq!(app.settings.detached_viewer_enabled, enabled);
        assert_eq!(app.items, rows);
        assert!(!cancel.load(Ordering::Relaxed));
    }
}

#[test]
fn section1078_modal_waits_for_a_prior_candidate_then_promotes_without_a_timer() {
    let mut app = setup_app_for_test();
    let source = app.tmp.path().join("pending.7z");
    let candidate = app.tmp.path().join("candidate.7z");
    std::fs::write(&candidate, b"7z").unwrap();
    let cancel = hidden_rar_scan(&mut app);
    assert_eq!(
        app.load_folder_or_convert_archive_with_auto_fullscreen_owned(
            candidate,
            false,
            OpenRequestOwner::Navigation,
            StartupListIntent::ExplicitList
        ),
        FolderOpenOutcome::Classifying
    );
    let (tx, rx) = mpsc::channel();
    app.archive_convert.as_mut().unwrap().rx = rx;
    tx.send(ArchiveConvertMsg::ScanDone(Ok(
        ArchiveScanOutcome::NeedsConversion {
            source,
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
    )))
    .unwrap();
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::WaitingForModal(_)
    ));
    assert!(!app.document_open_modal_admission_blocked());
    app.top_level_grid_view.set_open_path_classification(None);
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Confirm { .. }
    ));
    assert!(app.document_open_modal_admission_blocked());
    assert!(!cancel.load(Ordering::Relaxed));
}

#[cfg(windows)]
#[test]
fn section1078_input_handlers_preserve_visible_archive_and_current_display() {
    for entrance in [
        "keyboard",
        "mouse",
        "gamepad",
        "toolbar",
        "bookmark",
        "history",
        "pane",
        "independent",
    ] {
        let mut app = setup_app_for_test();
        let target = app.tmp.path().join("target");
        std::fs::create_dir(&target).unwrap();
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.auto_fullscreen_zip_pdf = false;
        app.items = vec![
            GridItem::Image(app.tmp.path().join("shown.jpg")),
            GridItem::Folder(target.clone()),
        ];
        app.thumbnails = vec![ThumbnailState::Failed; 2];
        app.image_metas = vec![None; 2];
        app.visible_indices = vec![0, 1];
        app.selected = Some(1);
        app.fullscreen_idx = Some(0);
        app.push_nav_history_entry(app.tmp.path().join("previous"));
        let sibling = app.build_window_context_for_test(1085, |app| {
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            app.items = vec![GridItem::Image(PathBuf::from("C:/sibling.jpg"))];
            app.fullscreen_idx = Some(0);
        });
        let cancel = hidden_rar_scan(&mut app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
        app.fs_nav_locked_gen = Some(app.items_generation);
        let before = (
            app.items.clone(),
            app.items_generation,
            app.selected,
            app.fullscreen_idx,
            app.fs_nav_locked_gen,
            app.folder_nav_history_snapshot(),
        );
        let owner = app.archive_convert.as_ref().unwrap().completion.context();
        let ctx = egui::Context::default();
        let mut frame = update_phases::MainFrameNavigation::default();
        match entrance {
            "keyboard" => {
                let result = app.execute_grid_open_selected(&ctx, false);
                if let std::ops::ControlFlow::Break(nav) = result.flow {
                    frame.keyboard_nav = nav;
                }
            }
            "mouse" => frame.grid_nav = app.accept_grid_container_open(&ctx, 1),
            "gamepad" => frame.gamepad_nav = app.handle_gamepad_grid_accept(&ctx),
            "toolbar" => frame.toolbar_fav_nav = Some(target.clone()),
            "history" => {
                app.dispatch_folder_history_input_for_test(FolderHistoryDirection::Back);
            }
            "pane" => {
                app.start_user_folder_pane_open(target.clone());
            }
            "independent" => {
                app.with_window_context_for_test(sibling, |app| {
                    let rows = app.items.clone();
                    let generation = app.items_generation;
                    app.load_folder_or_convert_archive_with_auto_fullscreen_owned(
                        target.clone(),
                        false,
                        OpenRequestOwner::Navigation,
                        StartupListIntent::ExplicitList,
                    );
                    assert_eq!(app.items, rows);
                    assert_eq!(app.items_generation, generation);
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert!(app.folder_pane_open_pending.is_none());
                    assert!(
                        app.top_level_grid_view
                            .history_navigation_transition()
                            .is_none()
                    );
                });
            }
            "bookmark" => {
                let row = crate::bookmark_browser::BookmarkBrowserRow {
                    source: crate::bookmark_browser::BookmarkRowSource::Book(
                        crate::book_bookmarks::BookBookmark {
                            id: 1078,
                            container_key: crate::adjustment_db::normalize_path(&target),
                            container_path: target.clone(),
                            container_kind: crate::book_bookmarks::BookContainerKind::ImageFolder,
                            page_identity: crate::book_bookmarks::PageIdentity::RelativePath(
                                "page.jpg".into(),
                            ),
                            page_index_hint: 0,
                            created_at_ms: 1,
                            title: None,
                        },
                    ),
                    item: GridItem::Folder(target.clone()),
                    relative_page_provenance: None,
                    image_meta: None,
                    marker_thumbnail: None,
                    created_at_ms: 1,
                    missing: false,
                };
                assert_eq!(
                    app.open_bookmark_browser_row_with_admission(&ctx, &row),
                    ActionAdmission::Rejected
                );
            }
            _ => unreachable!(),
        }
        app.post_render_main_navigation(&ctx, frame);
        assert_eq!(
            (
                app.items.clone(),
                app.items_generation,
                app.selected,
                app.fullscreen_idx,
                app.fs_nav_locked_gen,
                app.folder_nav_history_snapshot()
            ),
            before,
            "{entrance}"
        );
        assert!(
            Arc::ptr_eq(&app.archive_convert.as_ref().unwrap().cancel, &cancel),
            "{entrance}"
        );
        assert_eq!(
            app.archive_convert.as_ref().unwrap().completion.context(),
            owner
        );
        assert!(!cancel.load(Ordering::Relaxed));
        assert!(app.folder_nav_pending.is_none());
        assert!(app.folder_pane_open_pending.is_none());
        assert!(app.startup_open_path_resolve_pending.is_none());
        assert!(app.bookmark_open_pending.is_none());
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
    }
}

#[test]
fn section1078_archive_terminal_is_idempotent_and_remote_keeps_sibling_zip() {
    let mut app = setup_app_for_test();
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Error {
        message: "failure".into(),
    };
    assert!(app.cancel_archive_convert_for_navigation("test_cancel"));
    assert!(!app.cancel_archive_convert_for_navigation("test_cancel_twice"));
    assert!(cancel.load(Ordering::Relaxed));
    assert!(!app.document_open_modal_admission_blocked());
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().completion =
        ArchiveConvertCompletionPolicy::SiblingZip(app.archive_convert_context_id());
    assert!(!app.cancel_archive_view_open_for_remote_session());
    assert!(app.archive_convert.is_some());
}

#[test]
fn section1078_ask_scanning_waits_for_candidate_and_later_C_retires_it() {
    for format in [ArchiveFormat::SevenZ, ArchiveFormat::Lzh] {
        for later_open in [false, true] {
            let mut app = setup_app_for_test();
            app.settings.archive_file_handling = crate::settings::ArchiveFileHandling::Ask;
            let candidate = app.tmp.path().join("candidate.7z");
            std::fs::write(&candidate, b"controlled classification").unwrap();
            assert_eq!(
                app.load_folder_or_convert_archive_with_auto_fullscreen_owned(
                    candidate,
                    false,
                    OpenRequestOwner::Navigation,
                    StartupListIntent::ExplicitList
                ),
                FolderOpenOutcome::Classifying
            );
            let source = app.tmp.path().join(if format == ArchiveFormat::Lzh {
                "source.lzh"
            } else {
                "source.7z"
            });
            assert!(app.request_archive_convert_owned(
                source,
                format,
                false,
                OpenRequestOwner::Navigation,
                StartupListIntent::ExplicitList
            ));
            let (_tx, rx) = mpsc::channel();
            let state = app.archive_convert.as_mut().unwrap();
            state.rx = rx;
            let cancel = Arc::clone(&state.cancel);
            assert!(matches!(
                state.phase,
                ArchiveConvertPhase::WaitingForModal(_)
            ));
            assert!(!app.document_open_modal_admission_blocked());
            // B's refusal retires the classification candidate. C may win before
            // the next service boundary; a stale A must never become visible.
            app.top_level_grid_view.set_open_path_classification(None);
            if later_open {
                assert!(app.claim_open_request_owner(
                    &app.tmp.path().join("C"),
                    &OpenRequestOwner::Navigation
                ));
                app.service_archive_convert(&egui::Context::default());
                assert!(cancel.load(Ordering::Relaxed));
                assert!(app.archive_convert.is_none());
            } else {
                app.service_archive_convert(&egui::Context::default());
                assert!(matches!(
                    app.archive_convert.as_ref().unwrap().phase,
                    ArchiveConvertPhase::Scanning
                ));
                assert!(app.document_open_modal_admission_blocked());
                assert!(!cancel.load(Ordering::Relaxed));
            }
        }
    }
}

#[test]
fn section1078_convert_waits_for_existing_password_modal_then_starts_conversion() {
    let mut app = setup_app_for_test();
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().suppress_confirm = true;
    let (tx, rx) = mpsc::channel();
    app.archive_convert.as_mut().unwrap().rx = rx;
    app.pdf_password_request =
        Some(PdfPasswordRequest::try_legacy(app.tmp.path().join("B.pdf")).unwrap());
    tx.send(ArchiveConvertMsg::ScanDone(Ok(
        ArchiveScanOutcome::NeedsConversion {
            source: app.tmp.path().join("A.7z"),
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
    )))
    .unwrap();
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::WaitingForModal(_)
    ));
    assert!(!app.archive_convert_dialog_visible());
    app.pdf_password_request.take();
    app.service_archive_convert(&egui::Context::default());
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Converting { .. }
    ));
    assert!(app.document_open_modal_admission_blocked());
}

#[test]
fn section1078_hidden_scan_new_DFS_candidate_finishes_before_promotion() {
    let mut app = setup_app_for_test();
    let current = app.tmp.path().join("current");
    std::fs::create_dir(&current).unwrap();
    hidden_rar_scan(&mut app);
    app.start_folder_nav(current, true, FolderNavMode::Grid);
    let (dfs_tx, dfs_rx) = mpsc::channel();
    app.folder_nav_pending
        .as_mut()
        .unwrap()
        .replace_search_receiver_for_test(dfs_rx);
    let (tx, rx) = mpsc::channel();
    app.archive_convert.as_mut().unwrap().rx = rx;
    tx.send(ArchiveConvertMsg::ScanDone(Ok(
        ArchiveScanOutcome::NeedsConversion {
            source: app.tmp.path().join("A.7z"),
            summary: crate::archive_converter::ArchiveImageSummary {
                image_count: 1,
                total_uncompressed_bytes: 1,
                nested_archive_count: 0,
            },
        },
    )))
    .unwrap();
    let ctx = egui::Context::default();
    app.service_archive_convert(&ctx);
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::WaitingForModal(_)
    ));
    dfs_tx
        .send(FolderNavThreadResult {
            target: None,
            hit_image_folder: false,
        })
        .unwrap();
    let result = app.poll_folder_nav().unwrap();
    app.apply_folder_nav_result(&ctx, result);
    app.service_archive_convert(&ctx);
    assert!(matches!(
        app.archive_convert.as_ref().unwrap().phase,
        ArchiveConvertPhase::Confirm { .. }
    ));
}

#[cfg(windows)]
#[test]
fn section1078_archive_modal_preserves_only_latest_activation_after_terminal() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    let latest = app.tmp.path().join("latest");
    for path in [app.tmp.path().join("older"), latest.clone()] {
        std::fs::create_dir(&path).unwrap();
        app.activation_open_path_tx
            .send(crate::single_instance::ActivationOpenPath::received(
                path, None,
            ))
            .unwrap();
    }
    app.poll_activation_open_paths(&ctx);
    assert!(app.startup_open_path_resolve_pending.is_none());
    app.cancel_archive_convert_for_navigation("terminal");
    app.poll_activation_open_paths(&ctx);
    assert_eq!(
        app.startup_open_path_resolve_pending
            .as_ref()
            .unwrap()
            .requested
            .as_path(),
        latest.as_path()
    );
    assert!(app.activation_open_path_rx.try_recv().is_err());
}

#[cfg(windows)]
fn competing_dfs(
    app: &mut App,
    context: ViewerContextId,
    path: &Path,
) -> (
    u64,
    mpsc::Sender<Result<collection_navigation::PhysicalHistoryPreflightPayload, String>>,
) {
    app.with_window_context_for_test(context, |app| {
        let owner = app.capture_folder_nav_request_owner();
        let id = owner.request_id;
        let result = FolderNavResult {
            resolution: FolderNavResolution::Resolved(owner),
            target: Some(FolderNavTarget {
                route: FolderNavRoute::Detached(crate::folder_tree::FolderNavLanding {
                    logical_source: path.to_path_buf(),
                    backing_path: path.to_path_buf(),
                    kind: crate::folder_tree::FolderNavLandingKind::NativeZipPdf,
                    source_kind: crate::folder_tree::FolderNavSourceKind::File,
                }),
                smart_kind: None,
                scanned: FolderNavScanResult::NotNeeded,
            }),
            hit_image_folder: true,
            forward: true,
            mode: FolderNavMode::SiblingGrid,
            queued_steps: 0,
        };
        assert!(app.prepare_competing_folder_navigation(result).is_none());
        let pending = app.folder_nav_pending.as_mut().unwrap();
        assert_eq!(pending.owner.request_id, id);
        let FolderNavWork::PreflightingTarget { preflight, .. } = &mut pending.rx else {
            panic!("accepted target phase")
        };
        let (controlled, tx) =
            collection_navigation::PhysicalHistoryPreflight::controlled_for_test();
        *preflight = controlled;
        (id, tx)
    })
}

#[cfg(windows)]
#[test]
fn section1078_accepted_sibling_modal_refusal_keeps_both_displays_and_archive_owner() {
    let mut app = setup_app_for_test();
    let ctx = egui::Context::default();
    let sibling = app.build_window_context_for_test(1078, |app| {
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        app.items = vec![GridItem::Image(PathBuf::from("C:/shown.jpg"))];
        app.fullscreen_idx = Some(0);
    });
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    let root_rows = app.items.clone();
    let root_generation = app.items_generation;
    let (_, tx) = competing_dfs(&mut app, sibling, Path::new("C:/next.pdf"));
    tx.send(Ok(
        collection_navigation::PhysicalHistoryPreflightPayload::PdfPasswordRequired,
    ))
    .unwrap();
    app.with_window_context_for_test(sibling, |app| {
        let result = app.poll_folder_nav().unwrap();
        app.apply_folder_nav_result(&ctx, result);
        assert_eq!(app.fullscreen_idx, Some(0));
        assert!(app.pdf_password_request.is_none());
    });
    assert!(!cancel.load(Ordering::Relaxed));
    assert_eq!(app.items, root_rows);
    assert_eq!(app.items_generation, root_generation);
}

#[cfg(windows)]
#[test]
fn section1078_ready_rechecks_freed_modal_slot_and_reuses_readable_payload() {
    use collection_navigation::PhysicalHistoryPreflightPayload as Payload;
    for password in [true, false] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let sibling = app.build_window_context_for_test(1079, |app| {
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
            app.items = vec![GridItem::Image(PathBuf::from("C:/shown.jpg"))];
            app.current_folder = Some(PathBuf::from("C:/shown"));
        });
        hidden_rar_scan(&mut app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
        let path = if password {
            PathBuf::from("C:/prepared.pdf")
        } else {
            PathBuf::from("C:/missing-prepared.zip")
        };
        let (id, tx) = competing_dfs(&mut app, sibling, &path);
        app.cancel_archive_convert_for_navigation("A_finished_during_B_preflight");
        let payload = if password {
            Payload::PdfPasswordRequired
        } else {
            Payload::Zip(crate::zip_loader::PreparedZipEnumeration::prepare(
                path.clone(),
                crate::zip_loader::ZipEnumeration {
                    entries: vec![crate::zip_loader::ZipImageEntry {
                        entry_name: "prepared.jpg".into(),
                        uncompressed_size: 1,
                        mtime: 0,
                        container_ancestry: Vec::new(),
                    }],
                    has_foreign_archives: false,
                    legacy_renames: Vec::new(),
                },
                app.settings.file_type_visibility.clone(),
            ))
        };
        tx.send(Ok(payload)).unwrap();
        let main_generation = app.items_generation;
        app.with_window_context_for_test(sibling, |app| {
            let result = app.poll_folder_nav().unwrap();
            assert_eq!(result.resolution.owner().request_id, id);
            app.apply_folder_nav_result(&ctx, result);
            if password {
                assert!(matches!(
                    app.pdf_password_request
                        .as_ref()
                        .map(|request| &request.owner),
                    Some(PdfPasswordRequestOwner::Direct(_))
                ));
                assert_eq!(app.current_folder.as_deref(), Some(Path::new("C:/shown")));
            } else {
                assert_eq!(app.current_folder.as_ref(), Some(&path));
                assert!(
                    app.zip_enumerate_pending.is_none(),
                    "prepared rows must not enumerate the missing backing"
                );
                assert!(app.items.iter().any(|item| item.name() == "prepared.jpg"));
            }
        });
        assert_eq!(app.items_generation, main_generation);
    }
}

#[cfg(windows)]
#[test]
fn section1078_new_open_retires_only_the_owned_preflighting_dfs() {
    let mut app = setup_app_for_test();
    let sibling = app.build_window_context_for_test(1080, |app| {
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
    });
    hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    let (_, tx) = competing_dfs(&mut app, sibling, Path::new("C:/late.pdf"));
    app.cancel_archive_convert_for_navigation("archive_finished");
    app.with_window_context_for_test(sibling, |app| {
        let cancel = Arc::clone(&app.folder_nav_pending.as_ref().unwrap().owner.cancel);
        app.retire_book_deferred_open();
        assert!(app.folder_nav_pending.is_none());
        assert!(cancel.load(Ordering::Relaxed));
    });
    assert!(
        tx.send(Ok(
            collection_navigation::PhysicalHistoryPreflightPayload::PdfPasswordRequired
        ))
        .is_err()
    );
}

#[cfg(windows)]
#[test]
fn section1078_native_convert_progress_retires_only_its_own_presentation() {
    let mut app = setup_app_for_test();
    app.items = vec![GridItem::Video(PathBuf::from("C:/metadata-only.mp4"))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    let cancel = hidden_rar_scan(&mut app);
    app.archive_convert.as_mut().unwrap().suppress_confirm = true;
    app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
        progress: Arc::new(ArchiveConvertProgressShared::new()),
    };
    app.fs_nav_locked_gen = Some(app.items_generation);
    assert!(app.attach_archive_convert_deferred_fullscreen(
        false,
        false,
        HistoryTrigger::UserChosen
    ));
    assert!(app.native_video_fullscreen_active_for_main_backdrop());
    app.prepare_archive_convert_dialog_presentation();
    assert!(app.fullscreen_idx.is_none());
    assert!(
        app.archive_convert
            .as_ref()
            .unwrap()
            .deferred_fullscreen
            .is_some()
    );
    assert_eq!(
        app.archive_convert_dialog_viewport(),
        Some(egui::ViewportId::ROOT)
    );
    assert!(!cancel.load(Ordering::Relaxed));
    app.cancel_archive_convert_for_navigation("first_case_finished");

    app.items = vec![GridItem::Video(PathBuf::from(
        "C:/sibling-metadata-only.mp4",
    ))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    let sibling = app.build_window_context_for_test(1081, |app| {
        app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
    });
    app.with_window_context_for_test(sibling, |app| {
        hidden_rar_scan(app);
        app.archive_convert.as_mut().unwrap().phase = ArchiveConvertPhase::Converting {
            progress: Arc::new(ArchiveConvertProgressShared::new()),
        };
    });
    app.prepare_archive_convert_dialog_presentation();
    assert_eq!(app.fullscreen_idx, Some(0));
    assert!(app.native_video_fullscreen_active_for_main_backdrop());
    assert_eq!(
        app.archive_convert_dialog_viewport(),
        Some(App::detached_image_window_viewport_id(1081))
    );
}

#[cfg(windows)]
#[test]
fn section1078_main_owner_viewport_query_from_sibling_is_read_only() {
    let mut app = setup_app_for_test();
    app.items = vec![GridItem::Image(PathBuf::from("C:/main.jpg"))];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    hidden_rar_scan(&mut app);
    let expected = app.archive_convert_dialog_viewport();
    assert_ne!(expected, Some(egui::ViewportId::ROOT));
    let sibling = app.build_window_context_for_test(1082, |app| {
        app.items = vec![GridItem::Image(PathBuf::from("C:/sibling.jpg"))];
        app.fs_nav_locked_gen = Some(app.items_generation);
    });
    app.with_window_context_for_test(sibling, |app| {
        let before = (
            app.items.clone(),
            app.items_generation,
            app.fs_nav_locked_gen,
        );
        assert_eq!(app.archive_convert_dialog_viewport(), expected);
        assert_eq!(
            (
                app.items.clone(),
                app.items_generation,
                app.fs_nav_locked_gen
            ),
            before
        );
    });
}

#[cfg(windows)]
#[test]
fn section1078_detached_response_wait_never_foregrounds_main() {
    use crate::app::external_open::MainReturn;
    use crate::app::external_view_dialog::test_effects::Scope;
    for state in [MainReturn::Tray, MainReturn::Minimize, MainReturn::Keep] {
        for password in [true, false] {
            let mut app = setup_app_for_test();
            app.window_visible = state != MainReturn::Tray;
            let owner = app.build_window_context_for_test(1084, |app| {
                app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
                app.viewer_presentation = ViewerPresentation::DetachedWindow;
            });
            let (tx, rx) = mpsc::channel();
            app.with_window_context_for_test(owner, |app| {
                hidden_rar_scan(app);
                app.archive_convert.as_mut().unwrap().rx = rx;
            });
            let outcome = if password {
                Err(crate::archive_converter::ConvertError::PasswordRequired)
            } else {
                Ok(ArchiveScanOutcome::NeedsConversion {
                    source: app.tmp.path().join("A.7z"),
                    summary: crate::archive_converter::ArchiveImageSummary {
                        image_count: 1,
                        total_uncompressed_bytes: 1,
                        nested_archive_count: 0,
                    },
                })
            };
            tx.send(ArchiveConvertMsg::ScanDone(outcome)).unwrap();
            let effects = Scope::new();
            let ctx = egui::Context::default();
            let mut raw = egui::RawInput::default();
            raw.viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .minimized = Some(state == MainReturn::Minimize);
            ctx.run_pass(raw, |ctx| app.render_update_before_frame(ctx))
                .drop_without_applying_deltas();
            assert!(effects.take().is_empty());
            assert_eq!(app.window_visible, state != MainReturn::Tray);
            assert_eq!(
                app.archive_convert.as_ref().unwrap().completion.context(),
                owner
            );
            assert!(app.archive_convert_dialog_visible());
        }
    }
}

#[cfg(windows)]
#[test]
fn section1078_smart_and_subfolder_open_modals_hold_detached_archive_promotion() {
    for smart in [true, false] {
        let mut app = setup_app_for_test();
        let root = app.tmp.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let owner = app.build_window_context_for_test(1083, |app| {
            app.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        });
        let (tx, rx) = mpsc::channel();
        app.with_window_context_for_test(owner, |app| {
            hidden_rar_scan(app);
            app.archive_convert.as_mut().unwrap().rx = rx;
        });
        let request_id = if smart {
            let mut definition = crate::settings::SmartFolderDefinition::new("pending root");
            definition.rules.push(crate::settings::SmartFolderRule::new(
                root.clone(),
                true,
                Default::default(),
            ));
            let id = definition.id;
            app.settings.smart_folders.push(definition);
            app.open_smart_folder_staged(id, false);
            assert!(app.staged_smart_root_modal_visible());
            Some(app.smart_folder_transition.as_ref().unwrap().request_id)
        } else {
            app.start_subfolder_expansion_scan_roots(root.clone(), vec![root]);
            assert!(app.subfolder_expansion_pending.is_some());
            None
        };
        tx.send(ArchiveConvertMsg::ScanDone(Ok(
            ArchiveScanOutcome::NeedsConversion {
                source: app.tmp.path().join("A.7z"),
                summary: crate::archive_converter::ArchiveImageSummary {
                    image_count: 1,
                    total_uncompressed_bytes: 1,
                    nested_archive_count: 0,
                },
            },
        )))
        .unwrap();
        let ctx = egui::Context::default();
        app.service_archive_convert(&ctx);
        assert!(matches!(
            app.archive_convert.as_ref().unwrap().phase,
            ArchiveConvertPhase::WaitingForModal(_)
        ));
        if let Some(id) = request_id {
            assert_eq!(app.smart_folder_transition.as_ref().unwrap().request_id, id);
            app.retire_smart_folder_transition(
                crate::ui_dialogs::epub_convert::EpubConvertExit::Abort,
            );
        } else {
            assert!(app.subfolder_expansion_pending.is_some());
            app.cancel_subfolder_expansion_pending();
        }
        app.service_archive_convert(&ctx);
        assert!(matches!(
            app.archive_convert.as_ref().unwrap().phase,
            ArchiveConvertPhase::Confirm { .. }
        ));
    }
}
