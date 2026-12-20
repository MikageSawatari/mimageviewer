//! Section 1.940: pinned book reading intent survives classification, preflight and hydration.
use super::*;
use crate::app::*;
use crate::grid_item::{GridItem, ThumbnailState};
use crate::snapshot::SnapshotSourceLabel;
use std::path::{Path, PathBuf};

fn write_zip(path: &std::path::Path, entries: &[&str]) {
    use std::io::Write;
    let page = image::RgbImage::new(2, 3);
    let mut png = std::io::Cursor::new(Vec::new());
    page.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for name in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(png.get_ref()).unwrap();
    }
    zip.finish().unwrap();
}

fn drain_all(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.finish_snapshot_entry_scan_for_test();
        app.poll_book_composition_service_for_test(&ctx);
        app.poll_book_composition_read(&ctx);
        app.poll_book_presentation_permission(&ctx);
        let busy = app.top_level_grid_view.open_path_classification().is_some()
            || app
                .top_level_grid_view
                .history_navigation_transition()
                .is_some()
            || app.zip_enumerate_pending.is_some()
            || app.pdf_enumerate_pending.is_some()
            || app.sidecar_restore_active()
            || app.book_deferred_open_wait_active();
        if !busy {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "drain timed out");
        app.poll_open_path_classification(&ctx);
        app.poll_collection_history_transition(&ctx);
        app.poll_zip_enumerate();
        app.poll_pdf_enumerate();
        app.poll_sidecar_restore(&ctx);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn pin_rows(app: &mut AppTestEnvForTest, rows: Vec<GridItem>) {
    app.current_folder = Some(app.tmp.path().to_path_buf());
    app.thumbnails = vec![ThumbnailState::Pending; rows.len()];
    app.visible_indices = (0..rows.len()).collect();
    app.items = rows;
    app.activate_snapshot(SnapshotSourceLabel::Mixed);
    drain_all(app);
}

fn enter_reader(app: &mut App, entry: usize) {
    assert!(app.snapshot_open_entry(entry, false, HistoryTrigger::UserChosen));
    drain_all(app);
    if app.fullscreen_idx.is_none() {
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
    }
    assert!(app.fullscreen_idx.is_some(), "{}", state(app));
}

fn navigate(app: &mut App, forward: bool) {
    assert!(app.snapshot_navigate(
        &egui::Context::default(),
        forward,
        false,
        false,
        HistoryTrigger::UserChosen,
    ));
}

fn pin_pair(app: &mut AppTestEnvForTest, source: GridItem, destination: GridItem, forward: bool) {
    pin_rows(
        app,
        if forward {
            vec![source, destination]
        } else {
            vec![destination, source]
        },
    );
    enter_reader(app, usize::from(!forward));
}

fn assert_zip_page(app: &App, book: &Path, page: &str) {
    assert_eq!(app.current_folder.as_deref(), Some(book), "{}", state(app));
    assert!(
        matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
        Some(GridItem::ZipImage { zip_path, entry_name }) if zip_path == book && entry_name == page),
        "{}",
        state(app)
    );
    assert!(app.fs_nav_after_pdf_enumerate.is_none(), "{}", state(app));
}

fn assert_preflighting(app: &mut App) {
    app.settle_open_path_classification_for_test();
    assert!(
        matches!(
            app.top_level_grid_view.history_navigation_transition(),
            Some(HistoryNavigationTransition::Physical(
                PhysicalHistoryTransition {
                    phase: PhysicalHistoryPhase::Preflighting { .. },
                    dfs_continuation: Some(_),
                    ..
                }
            ))
        ),
        "{}",
        state(app)
    );
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
}

fn assert_direct_book_preflighting(app: &mut App) {
    assert!(
        app.top_level_grid_view.open_path_classification().is_none(),
        "ZIP/CBZ must enter preflight without a classification interval"
    );
    assert_preflighting(app);
    let Some(HistoryNavigationTransition::Physical(request)) =
        app.top_level_grid_view.history_navigation_transition()
    else {
        unreachable!();
    };
    assert_eq!(request.classified_kind, Some(OpenPathKind::File));
}

enum HeldBookReply {
    Classification {
        sender: mpsc::Sender<std::io::Result<ClassifiedOpenPath>>,
        cancel: Arc<AtomicBool>,
    },
    Preflight {
        sender:
            mpsc::Sender<Result<collection_navigation::PhysicalHistoryPreflightPayload, String>>,
        payload: collection_navigation::PhysicalHistoryPreflightPayload,
    },
}

impl HeldBookReply {
    fn complete(self) {
        match self {
            Self::Classification { sender, cancel } => {
                assert!(!cancel.load(Ordering::Acquire));
                assert!(
                    sender
                        .send(Ok(ClassifiedOpenPath {
                            kind: OpenPathKind::File,
                            folder_scan: None,
                            rar_volume_proof: None,
                        }))
                        .is_ok()
                );
            }
            Self::Preflight { sender, payload } => assert!(sender.send(Ok(payload)).is_ok()),
        }
    }

    fn complete_after_retirement(self) {
        match self {
            Self::Classification { sender, cancel } => {
                assert!(cancel.load(Ordering::Acquire));
                assert!(
                    sender
                        .send(Ok(ClassifiedOpenPath {
                            kind: OpenPathKind::File,
                            folder_scan: None,
                            rar_volume_proof: None,
                        }))
                        .is_err(),
                    "retired classification must not receive a late success"
                );
            }
            Self::Preflight { sender, payload } => {
                assert!(
                    sender.send(Ok(payload)).is_err(),
                    "retired preflight must not receive a late success"
                );
            }
        }
    }
}

fn hold_book_reply(app: &mut App, book: &Path, preflight: bool) -> HeldBookReply {
    if preflight {
        assert_preflighting(app);
        let Some(HistoryNavigationTransition::Physical(request)) =
            app.top_level_grid_view.history_navigation_transition_mut()
        else {
            panic!("reading preflight must exist");
        };
        assert_eq!(request.path, book);
        let PhysicalHistoryPhase::Preflighting { preflight, .. } = &mut request.phase else {
            panic!("reading must await preflight");
        };
        let (controlled, sender) =
            collection_navigation::PhysicalHistoryPreflight::controlled_for_test();
        *preflight = controlled;
        HeldBookReply::Preflight {
            sender,
            payload: collection_navigation::PhysicalHistoryPreflightPayload::Zip(
                crate::zip_loader::PreparedZipEnumeration::prepare(
                    book.to_owned(),
                    crate::zip_loader::enumerate_image_entries_detailed(book).unwrap(),
                    app.settings.file_type_visibility.clone(),
                ),
            ),
        }
    } else {
        let request = app
            .top_level_grid_view
            .open_path_classification_mut()
            .expect("reading classification must exist");
        let (sender, receiver) = mpsc::channel();
        request.rx = receiver;
        HeldBookReply::Classification {
            sender,
            cancel: Arc::clone(&request.cancel),
        }
    }
}

fn drive_pending_grid_open_handler(extension: &str, enter: bool) {
    let mut app = setup_app_for_test();
    let (_, _, folder) = fixture(&app);
    let book = app.tmp.path().join(format!("destination.{extension}"));
    write_zip(&book, &["p1.png", "p2.png"]);
    pin_pair(
        &mut app,
        GridItem::Folder(folder.clone()),
        GridItem::ZipFile(book.clone()),
        false,
    );
    navigate(&mut app, false);
    assert_direct_book_preflighting(&mut app);
    let reply = hold_book_reply(&mut app, &book, true);
    assert_eq!(
        app.handle_fullscreen_close_request(),
        FullscreenCloseRequestOutcome::ClosedNow
    );
    assert!(matches!(
        app.grid_item_input_block(),
        Some(crate::filename_stack_ui::GridItemInputBlock::LocationNavigation)
    ));
    let chosen = folder.join("a2.png");
    let idx = app
        .resolve_snapshot_target_idx(&crate::snapshot::SnapshotTarget::Fs(chosen.clone()))
        .unwrap();
    app.selected = Some(idx);
    app.folder_pane.set_focus_grid();
    app.settings.grid_click_selection_mode = crate::settings::GridClickSelectionMode::Explorer;
    app.settings.grid_open_selected_item_on_click = false;
    app.keymap = crate::keymap::Keymap::from_ini_str("[Grid]\nGridOpenSelected = Enter\n");
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(120.0, 120.0));
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(200.0, 200.0))
        .with_step_dt(0.01)
        .build_ui_state(
            move |root_ui, app: &mut AppTestEnvForTest| {
                let ctx = root_ui.ctx().clone();
                assert!(app.handle_keyboard(&ctx).is_none());
                egui::CentralPanel::default().show(root_ui, |ui| {
                    assert!(
                        app.snapshot_grid_cell_input_for_test(ui, idx, rect)
                            .is_none()
                    );
                });
            },
            app,
        );
    harness.run();
    if enter {
        harness.key_press(egui::Key::Enter);
        harness.run();
    } else {
        for _ in 0..2 {
            harness.hover_at(rect.center());
            for pressed in [true, false] {
                harness.event_modifiers(
                    egui::Event::PointerButton {
                        pos: rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Modifiers::NONE,
                );
            }
            harness.run();
        }
    }
    let app = harness.state_mut();
    assert!(!app.grid_item_input_allowed());
    assert!(
        app.fullscreen_idx.is_none(),
        "preflight must block the actual list handler: {extension}, enter={enter}"
    );
    assert!(!app.book_deferred_open_wait_active());
    assert_direct_book_preflighting(app);
    reply.complete();
    drain_all(app);
    assert_zip_page(app, &book, "p1.png");
}

#[test]
fn section1940_zip_cbz_skip_classification_and_block_grid_enter_and_double_click() {
    for extension in ["zip", "cbz"] {
        for enter in [false, true] {
            drive_pending_grid_open_handler(extension, enter);
        }
    }
}

#[test]
fn section1940_fullscreen_visibility_change_refuses_pinned_books_like_dispatcher() {
    use crate::file_type_visibility::FileTypeCategory;

    for extension in ["zip", "cbz", "epub"] {
        for category in [false, true] {
            for leaf in [false, true] {
                for forward in [false, true] {
                    let mut app = setup_app_for_test();
                    let (_, _, folder) = fixture(&app);
                    let book = app.tmp.path().join(format!("excluded.{extension}"));
                    let _epub_fixture = if extension == "epub" {
                        Some(real_cached_epub_history_fixture(&book, app.tmp.path()))
                    } else {
                        write_zip(&book, &["p1.png", "p2.png"]);
                        None
                    };
                    let destination = match (extension, leaf) {
                        ("epub", true) => GridItem::PdfPage {
                            pdf_path: book.clone(),
                            page_num: 1,
                            content_type: None,
                        },
                        ("epub", false) => GridItem::PdfFile(book.clone()),
                        (_, true) => GridItem::ZipImage {
                            zip_path: book.clone(),
                            entry_name: "p2.png".into(),
                        },
                        (_, false) => GridItem::ZipFile(book.clone()),
                    };
                    pin_pair(
                        &mut app,
                        GridItem::Folder(folder.clone()),
                        destination,
                        forward,
                    );
                    let fixed_generation = app.snapshot.as_ref().unwrap().generation_id;
                    let generation = app.items_generation;
                    let source_idx = app.fullscreen_idx.unwrap();
                    if category {
                        app.settings
                            .file_type_visibility
                            .excluded_categories
                            .insert(if extension == "epub" {
                                FileTypeCategory::Epub
                            } else {
                                FileTypeCategory::Zip
                            });
                    } else {
                        app.settings
                            .file_type_visibility
                            .excluded_extensions
                            .insert(extension.into());
                    }
                    let ctx = egui::Context::default();
                    app.apply_file_type_visibility_change(&ctx);
                    assert!(app.pending_reload, "fullscreen keeps its reload pending");
                    assert_eq!(
                        app.snapshot.as_ref().unwrap().generation_id,
                        fixed_generation
                    );
                    app.capture_fs_nav_holdover(source_idx);
                    app.feedback_toasts_for_test.clear();
                    assert!(
                        !app.snapshot_navigate(
                            &ctx,
                            forward,
                            false,
                            false,
                            HistoryTrigger::UserChosen
                        ),
                        "{extension}, category={category}, leaf={leaf}, forward={forward}"
                    );
                    assert_eq!(app.fullscreen_idx, Some(source_idx));
                    assert_eq!(app.items_generation, generation);
                    assert_eq!(app.current_folder.as_ref(), Some(&folder));
                    assert!(app.top_level_grid_view.open_path_classification().is_none());
                    assert!(
                        app.top_level_grid_view
                            .history_navigation_transition()
                            .is_none()
                    );
                    assert!(app.zip_enumerate_pending.is_none());
                    assert!(app.pdf_enumerate_pending.is_none());
                    assert!(!app.fs_nav_is_locked());
                    assert!(
                        app.feedback_toasts_for_test
                            .iter()
                            .any(|(message, _)| message
                                == OpenAdmissionRefusal::FileTypeExcluded.message())
                    );

                    // Compare with the dispatcher used by the old snapshot loader. Its
                    // temporary scope authorization is independent of format admission.
                    app.feedback_toasts_for_test.clear();
                    app.snapshot_internal_nav = true;
                    let outcome = app.load_folder_or_convert_archive(book.clone());
                    app.snapshot_internal_nav = false;
                    assert_eq!(
                        outcome,
                        if extension == "epub" {
                            FolderOpenOutcome::Classifying
                        } else {
                            FolderOpenOutcome::Refused(FolderOpenRefusal::Admission(
                                OpenAdmissionRefusal::FileTypeExcluded,
                            ))
                        }
                    );
                    drain_all(&mut app);
                    assert_eq!(app.fullscreen_idx, Some(source_idx));
                    assert_eq!(app.current_folder.as_ref(), Some(&folder));
                    assert!(
                        app.feedback_toasts_for_test
                            .iter()
                            .any(|(message, _)| message
                                == OpenAdmissionRefusal::FileTypeExcluded.message())
                    );
                }
            }
        }
    }
}

#[test]
fn section1940_epub_classification_completion_rechecks_visibility_and_finishes_refusal() {
    for policy in ["unchanged", "extension", "category"] {
        for leaf in [false, true] {
            for forward in [false, true] {
                let mut app = setup_app_for_test();
                let (_, _, folder) = fixture(&app);
                let epub = app.tmp.path().join("classifying.epub");
                let (_pin, _backend, _stamp) =
                    real_cached_epub_history_fixture(&epub, app.tmp.path());
                let destination = if leaf {
                    GridItem::PdfPage {
                        pdf_path: epub.clone(),
                        page_num: 1,
                        content_type: None,
                    }
                } else {
                    GridItem::PdfFile(epub.clone())
                };
                pin_pair(
                    &mut app,
                    GridItem::Folder(folder.clone()),
                    destination,
                    forward,
                );
                let source_idx = app.fullscreen_idx;
                let source_generation = app.items_generation;
                let fixed_generation = app.snapshot.as_ref().unwrap().generation_id;
                navigate(&mut app, forward);
                let reply = hold_book_reply(&mut app, &epub, false);
                assert_handoff_keeps_unbound_sequence(&app, source_generation);
                let ctx = egui::Context::default();
                match policy {
                    "extension" => {
                        app.settings
                            .file_type_visibility
                            .excluded_extensions
                            .insert("epub".into());
                    }
                    "category" => {
                        app.settings
                            .file_type_visibility
                            .excluded_categories
                            .insert(crate::file_type_visibility::FileTypeCategory::Epub);
                    }
                    _ => {}
                }
                if policy != "unchanged" {
                    app.apply_file_type_visibility_change(&ctx);
                    assert!(app.pending_reload);
                }
                assert_eq!(
                    app.snapshot.as_ref().unwrap().generation_id,
                    fixed_generation
                );
                assert!(app.top_level_grid_view.open_path_classification().is_some());
                app.feedback_toasts_for_test.clear();
                reply.complete();
                app.poll_open_path_classification(&ctx);
                assert!(app.top_level_grid_view.open_path_classification().is_none());
                if policy == "unchanged" {
                    assert_preflighting(&mut app);
                    drain_all(&mut app);
                    assert!(
                        matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                            Some(GridItem::PdfPage { pdf_path, page_num, .. })
                                if pdf_path == &epub && *page_num == u32::from(leaf)),
                        "{}",
                        state(&app)
                    );
                } else {
                    // Refusal must finish the classifier's sequence before any preflight
                    // owner is created. Draining later work must not resurrect that intent.
                    assert!(
                        app.top_level_grid_view
                            .history_navigation_transition()
                            .is_none()
                    );
                    assert!(!app.fs_nav_is_locked());
                    assert!(app.fs_holdover_tex.is_none());
                    assert!(app.fs_nav_after_pdf_enumerate.is_none());
                    assert!(
                        app.feedback_toasts_for_test
                            .iter()
                            .any(|(message, _)| message
                                == OpenAdmissionRefusal::FileTypeExcluded.message())
                    );
                    drain_all(&mut app);
                    assert_eq!(app.current_folder.as_ref(), Some(&folder));
                    assert_eq!(app.fullscreen_idx, source_idx);
                    assert_eq!(app.items_generation, source_generation);
                    assert!(!app.fs_nav_is_locked());
                }
            }
        }
    }
}

#[test]
fn section1940_epub_ignore_setting_keeps_existing_classifier_refusal() {
    for leaf in [false, true] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let epub = app.tmp.path().join("ignored.epub");
        let (_pin, _backend, _stamp) = real_cached_epub_history_fixture(&epub, app.tmp.path());
        let destination = if leaf {
            GridItem::PdfPage {
                pdf_path: epub.clone(),
                page_num: 1,
                content_type: None,
            }
        } else {
            GridItem::PdfFile(epub.clone())
        };
        pin_pair(
            &mut app,
            GridItem::Folder(folder.clone()),
            destination,
            true,
        );
        let source_idx = app.fullscreen_idx;
        app.settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
        navigate(&mut app, true);
        assert!(app.top_level_grid_view.open_path_classification().is_some());
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        assert_eq!(app.fullscreen_idx, source_idx);
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        assert!(!app.fs_nav_is_locked());
        assert!(
            app.feedback_toasts_for_test
                .iter()
                .any(|(message, _)| message == "設定により EPUB を無視しています")
        );
    }
}

#[test]
fn section1940_pinned_archive_leaf_materializes_its_level_without_first_page_fallback() {
    for missing in [false, true] {
        for slideshow in [false, true] {
            let mut app = setup_app_for_test();
            let (_, book, folder) = fixture(&app);
            write_zip(&book, &["root.png", "sub/target.png"]);
            let target = if missing {
                "sub/missing.png"
            } else {
                "sub/target.png"
            };
            pin_pair(
                &mut app,
                GridItem::Folder(folder),
                GridItem::ZipImage {
                    zip_path: book.clone(),
                    entry_name: target.into(),
                },
                true,
            );
            app.slideshow_playing = slideshow;
            if slideshow {
                assert!(app.snapshot_advance_for_slideshow(&egui::Context::default(), true));
            } else {
                navigate(&mut app, true);
            }
            assert_direct_book_preflighting(&mut app);
            drain_all(&mut app);
            assert_eq!(app.current_folder.as_ref(), Some(&book));
            if missing {
                assert!(
                    app.fullscreen_idx.is_none(),
                    "missing target must not open root.png"
                );
                assert!(
                    app.feedback_toasts_for_test
                        .iter()
                        .any(|(message, _)| message.contains("見つかりません"))
                );
            } else {
                assert_zip_page(&app, &book, target);
                assert_eq!(app.zip_nav.as_ref().unwrap().current(), &["sub".to_owned()]);
                assert_eq!(app.slideshow_playing, slideshow);
            }
            assert!(!app.snapshot_scope_allows_open(&book, &OpenRequestOwner::Navigation));
        }
    }
}

#[test]
fn section1940_pinned_epub_page_keeps_exact_page_and_container_scope() {
    for page_num in [1, 99] {
        for slideshow in [false, true] {
            let mut app = setup_app_for_test();
            let (_, _, folder) = fixture(&app);
            let epub = app.tmp.path().join("pages.epub");
            let (_pin, _backend, _stamp) = real_cached_epub_history_fixture(&epub, app.tmp.path());
            pin_pair(
                &mut app,
                GridItem::Folder(folder),
                GridItem::PdfPage {
                    pdf_path: epub.clone(),
                    page_num,
                    content_type: None,
                },
                true,
            );
            assert!(!app.snapshot_scope_allows_open(&epub, &OpenRequestOwner::Navigation));
            app.slideshow_playing = slideshow;
            if slideshow {
                assert!(app.snapshot_advance_for_slideshow(&egui::Context::default(), true));
            } else {
                navigate(&mut app, true);
            }
            assert!(app.top_level_grid_view.open_path_classification().is_some());
            assert_preflighting(&mut app);
            drain_all(&mut app);
            assert_eq!(app.current_folder.as_ref(), Some(&epub));
            if page_num == 99 {
                assert!(
                    app.fullscreen_idx.is_none(),
                    "missing page must not open page 0"
                );
                assert!(
                    app.feedback_toasts_for_test
                        .iter()
                        .any(|(message, _)| message.contains("見つかりません"))
                );
            } else {
                assert!(
                    matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                    Some(GridItem::PdfPage { pdf_path, page_num: 1, .. }) if pdf_path == &epub),
                    "{}",
                    state(&app)
                );
                assert_eq!(app.slideshow_playing, slideshow);
            }
            assert!(!app.snapshot_scope_allows_open(&epub, &OpenRequestOwner::Navigation));
        }
    }
}

#[test]
fn section1940_pinned_plain_pdf_page_keeps_existing_enumerate_route() {
    for warm in [false, true] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let pdf = app.tmp.path().join("pages.pdf");
        write_two_page_history_pdf(&pdf);
        let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
        pin_pair(
            &mut app,
            GridItem::Folder(folder.clone()),
            GridItem::PdfPage {
                pdf_path: pdf.clone(),
                page_num: 1,
                content_type: None,
            },
            true,
        );
        if warm {
            let metadata = std::fs::metadata(&pdf).unwrap();
            app.get_or_open_catalog(pdf.parent().unwrap())
                .unwrap()
                .set_pdf_meta(
                    "pages.pdf",
                    crate::ui_helpers::mtime_secs(&metadata),
                    metadata.len() as i64,
                    2,
                    false,
                )
                .unwrap();
        }
        navigate(&mut app, true);
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none()
        );
        let pending = app
            .pdf_enumerate_pending
            .as_deref()
            .expect("plain PDF keeps direct enumeration");
        assert_eq!(
            matches!(pending.5, PdfOpenPhase::CommittedVerification { .. }),
            warm
        );
        if warm {
            assert_eq!(app.current_folder.as_ref(), Some(&pdf));
            assert_eq!(app.items.len(), 2, "warm rows must precede verification");
        } else {
            assert_eq!(app.current_folder.as_ref(), Some(&folder));
            assert!(
                matches!(
                    &pending
                        .4
                        .as_ref()
                        .unwrap()
                        .adoption
                        .as_ref()
                        .unwrap()
                        .navigation
                        .source_proof,
                    MainListSourceProof::Snapshot(_)
                ),
                "cold adoption must retain the fixed-page proof"
            );
        }
        pool.take().complete(2);
        drain_all(&mut app);
        assert_eq!(
            app.current_folder.as_ref(),
            Some(&pdf),
            "warm={warm}: fixed-page authorization must reach visible adoption"
        );
        assert!(
            matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
            Some(GridItem::PdfPage { pdf_path, page_num: 1, .. }) if pdf_path == &pdf),
            "warm={warm}: {}",
            state(&app)
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
        assert!(!app.snapshot_scope_allows_open(&pdf, &OpenRequestOwner::Navigation));
    }
}

#[test]
fn section1940_unfix_retires_cold_plain_pdf_page_adoption() {
    let mut app = setup_app_for_test();
    let (_, _, folder) = fixture(&app);
    let pdf = app.tmp.path().join("cold-page.pdf");
    write_two_page_history_pdf(&pdf);
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
    pin_pair(
        &mut app,
        GridItem::Folder(folder.clone()),
        GridItem::PdfPage {
            pdf_path: pdf.clone(),
            page_num: 1,
            content_type: None,
        },
        true,
    );
    navigate(&mut app, true);
    let job = pool.take();
    app.deactivate_snapshot();
    assert!(job.cancelled());
    assert!(app.pdf_enumerate_pending.is_none());
    assert!(app.fs_nav_after_pdf_enumerate.is_none());
    assert!(!app.fs_nav_is_locked());
    job.complete(2);
    drain_all(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert!(app.fullscreen_idx.is_none());
}

fn assert_handoff_keeps_unbound_sequence(app: &App, generation: u64) {
    assert_eq!(app.fs_nav_locked_gen, Some(generation));
    assert!(
        matches!(
            app.fs_holdover_tex.as_deref(),
            Some(FsHoldover::FolderNavigation(_, _))
                | Some(FsHoldover::NavigationSequence(FsNavigationSequence {
                    target: FsNavigationSequenceTarget::FolderItems { .. },
                    ..
                }))
        ),
        "handoff must not bind to the old page or release the sequence"
    );
}

fn cached_rar(app: &AppTestEnvForTest) -> (PathBuf, PathBuf) {
    let source = app.tmp.path().join("cached.rar");
    let backing = app.tmp.path().join("converted.zip");
    std::fs::write(&source, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
    write_zip(&backing, &["page.png"]);
    let metadata = std::fs::metadata(&source).unwrap();
    app.archive_cache_db
        .as_ref()
        .unwrap()
        .record(
            &source,
            crate::ui_helpers::mtime_secs(&metadata),
            metadata.len() as i64,
            crate::archive_converter::ArchiveFormat::Rar,
            &backing,
            std::fs::metadata(&backing).unwrap().len() as i64,
            1,
            false,
        )
        .unwrap();
    (source, backing)
}

#[test]
fn section1940_handed_off_keeps_lock_and_never_binds_source_page() {
    for route in ["zip", "folder", "rar", "pdf"] {
        for wrapper in [false, true] {
            let mut app = setup_app_for_test();
            let (_, zip, folder) = fixture(&app);
            let pdf = app.tmp.path().join("book.pdf");
            let pool = if route == "pdf" {
                write_two_page_history_pdf(&pdf);
                Some(crate::pdf_loader::TestPdfEnumeratePool::new(&pdf))
            } else {
                None
            };
            let destination = match route {
                "zip" => GridItem::ZipFile(zip),
                "folder" => {
                    let next = app.tmp.path().join("next-folder");
                    std::fs::create_dir(&next).unwrap();
                    image::RgbImage::new(2, 3)
                        .save(next.join("next.png"))
                        .unwrap();
                    GridItem::Folder(next)
                }
                "rar" => GridItem::ConvertibleArchive {
                    path: cached_rar(&app).0,
                    format: crate::archive_converter::ArchiveFormat::Rar,
                },
                "pdf" => GridItem::PdfFile(pdf),
                _ => unreachable!(),
            };
            pin_pair(&mut app, GridItem::Folder(folder), destination, true);
            let generation = app.items_generation;
            let source_idx = app.fullscreen_idx.unwrap();
            app.capture_fs_nav_holdover(source_idx);
            let ctx = egui::Context::default();
            if wrapper {
                assert!(app.snapshot_open_entry_release_lock_if_direct(
                    1,
                    false,
                    HistoryTrigger::UserChosen,
                    Some(&ctx),
                ));
            } else {
                assert_eq!(
                    app.snapshot_open_entry_with_navigation(
                        1,
                        false,
                        HistoryTrigger::UserChosen,
                        Some(&ctx),
                    ),
                    SnapshotEntryOpen::HandedOff
                );
            }
            assert_handoff_keeps_unbound_sequence(&app, generation);
            if let Some(pool) = &pool {
                pool.take().complete(2);
            }
            drain_all(&mut app);
            assert!(app.fullscreen_idx.is_some(), "{route}: {}", state(&app));
        }
    }
}

#[test]
fn section1940_opened_here_binds_new_page_and_refused_releases_lock() {
    for sequence in [false, true] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        pin_rows(
            &mut app,
            vec![
                GridItem::Image(folder.join("a1.png")),
                GridItem::Image(folder.join("a2.png")),
            ],
        );
        enter_reader(&mut app, 0);
        let ctx = egui::Context::default();
        assert_eq!(
            app.snapshot_open_entry_with_navigation(
                1,
                false,
                HistoryTrigger::UserChosen,
                Some(&ctx),
            ),
            SnapshotEntryOpen::OpenedHere
        );
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
        let generation = app.items_generation;
        if sequence {
            app.begin_fs_folder_navigation_sequence(&ctx, 0);
        } else {
            app.capture_fs_nav_holdover(0);
        }
        assert!(app.snapshot_open_entry_release_lock_if_direct(
            1,
            false,
            HistoryTrigger::UserChosen,
            Some(&ctx),
        ));
        assert_eq!(app.fullscreen_idx, Some(1));
        assert_eq!(app.items_generation, generation);
        if sequence {
            assert_eq!(app.fs_nav_locked_gen, Some(generation));
            assert!(matches!(app.fs_holdover_tex.as_deref(),
                Some(FsHoldover::NavigationSequence(FsNavigationSequence {
                    target: FsNavigationSequenceTarget::Display(target), ..
                })) if target.anchor_idx == 1 && target.items_generation == generation));
        } else {
            assert!(!app.fs_nav_is_locked());
        }
        app.begin_fs_folder_navigation_sequence(&ctx, 1);
        assert_eq!(
            app.snapshot_open_entry_with_navigation(
                usize::MAX,
                false,
                HistoryTrigger::UserChosen,
                Some(&ctx),
            ),
            SnapshotEntryOpen::Refused
        );
        assert!(!app.snapshot_open_entry_release_lock_if_direct(
            usize::MAX,
            false,
            HistoryTrigger::UserChosen,
            Some(&ctx),
        ));
        assert!(!app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_none());
        assert_eq!(app.fullscreen_idx, Some(1));
    }
}

#[test]
fn section1940_convertible_cache_miss_finishes_handed_off_lock() {
    let mut app = setup_app_for_test();
    let (_, _, folder) = fixture(&app);
    let source = app.tmp.path().join("no-cache.rar");
    std::fs::write(&source, crate::rar_loader::direct_read_test_fixture_bytes()).unwrap();
    pin_pair(
        &mut app,
        GridItem::Folder(folder.clone()),
        GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        },
        true,
    );
    let generation = app.items_generation;
    let idx = app.fullscreen_idx.unwrap();
    app.capture_fs_nav_holdover(idx);
    assert!(app.snapshot_open_entry_release_lock_if_direct(
        1,
        false,
        HistoryTrigger::UserChosen,
        Some(&egui::Context::default()),
    ));
    assert_handoff_keeps_unbound_sequence(&app, generation);
    drain_all(&mut app);
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert!(app.fullscreen_idx.is_some());
    assert!(!app.fs_nav_is_locked());
    assert!(app.fs_holdover_tex.is_none());
    assert!(
        app.fs_feedback_toast
            .as_ref()
            .unwrap()
            .0
            .contains("変換対応アーカイブ")
    );
    assert!(app.archive_convert.is_none());
}

#[test]
fn section1940_esc_during_rar_cache_preflight_keeps_existing_reopen() {
    let mut app = setup_app_for_test();
    let (_, _, folder) = fixture(&app);
    let (source, backing) = cached_rar(&app);
    pin_pair(
        &mut app,
        GridItem::Folder(folder),
        GridItem::ConvertibleArchive {
            path: source,
            format: crate::archive_converter::ArchiveFormat::Rar,
        },
        true,
    );
    let idx = app.fullscreen_idx.unwrap();
    app.capture_fs_nav_holdover(idx);
    navigate(&mut app, true);
    app.settle_open_path_classification_for_test();
    assert!(matches!(
        app.top_level_grid_view.history_navigation_transition(),
        Some(HistoryNavigationTransition::Physical(
            PhysicalHistoryTransition {
                phase: PhysicalHistoryPhase::ArchivePreflighting { .. },
                dfs_continuation: Some(_),
                ..
            }
        ))
    ));
    assert_eq!(
        app.handle_fullscreen_close_request(),
        FullscreenCloseRequestOutcome::ClosedNow
    );
    assert!(!app.fs_nav_is_locked());
    assert!(app.fs_holdover_tex.is_none());
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_some()
    );
    drain_all(&mut app);
    assert_zip_page(&app, &backing, "page.png");
}

fn start_ordinary_inner_book_preflight(app: &mut AppTestEnvForTest) -> (PathBuf, PathBuf) {
    let (_, _, source) = fixture(app);
    let books = app.tmp.path().join("books-only");
    std::fs::create_dir(&books).unwrap();
    let inner = books.join("inner.zip");
    write_zip(&inner, &["page.png"]);
    app.current_folder = Some(source.clone());
    app.install_new_items(vec![GridItem::Image(source.join("a1.png"))], vec![None]);
    app.visible_indices = vec![0];
    app.open_fullscreen(0, HistoryTrigger::UserChosen);
    let ctx = egui::Context::default();
    app.begin_fs_folder_navigation_sequence(&ctx, 0);
    let owner = app.capture_folder_nav_request_owner();
    app.apply_folder_nav_result(
        &ctx,
        FolderNavResult {
            resolution: FolderNavResolution::Resolved(owner),
            target: Some(FolderNavTarget {
                route: FolderNavRoute::FullFeature(books.clone()),
                smart_kind: None,
                scanned: FolderNavScanResult::Ready(crate::app::folder_scan::scan_directory(
                    &books,
                )),
            }),
            hit_image_folder: true,
            forward: true,
            mode: FolderNavMode::Fullscreen {
                landing: crate::app::FolderNavLanding::Configured,
            },
            queued_steps: 0,
        },
    );
    // Let the ordinary Ctrl traversal adopt the container-only folder and hand its inner
    // ZIP to attach_inner_book_reading_continuation, stopping before that ZIP is adopted.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.settle_open_path_classification_for_test();
        if matches!(app.top_level_grid_view.history_navigation_transition(),
            Some(HistoryNavigationTransition::Physical(request))
                if request.path == inner && request.dfs_continuation.is_some())
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "inner book preflight was not reached"
        );
        app.poll_collection_history_transition(&ctx);
        app.poll_sidecar_restore(&ctx);
        std::thread::yield_now();
    }
    assert_eq!(app.current_folder.as_ref(), Some(&books));
    assert!(app.fs_nav_is_locked());
    (books, inner)
}

#[test]
fn section1940_esc_during_ordinary_inner_book_preflight_keeps_existing_reopen() {
    let mut app = setup_app_for_test();
    let (_, inner) = start_ordinary_inner_book_preflight(&mut app);
    app.handle_fullscreen_close_request();
    assert!(!app.fs_nav_is_locked());
    assert!(app.fs_holdover_tex.is_none());
    assert_preflighting(&mut app);
    drain_all(&mut app);
    assert_zip_page(&app, &inner, "page.png");
}

#[test]
fn section1940_fullscreen_folder_to_zip_and_cbz_both_directions() {
    for extension in ["zip", "cbz"] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, _, folder) = fixture(&app);
            let book = app.tmp.path().join(format!("destination.{extension}"));
            write_zip(&book, &["p1.png", "p2.png"]);
            pin_pair(
                &mut app,
                GridItem::Folder(folder.clone()),
                GridItem::ZipFile(book.clone()),
                forward,
            );
            navigate(&mut app, forward);
            assert_direct_book_preflighting(&mut app);
            assert_eq!(app.current_folder.as_ref(), Some(&folder));
            assert!(
                app.fullscreen_idx.is_some(),
                "preflight retains the source reader"
            );
            drain_all(&mut app);
            assert_zip_page(&app, &book, "p1.png");
            assert!(!app.slideshow_playing);
        }
    }
}

#[test]
fn section1940_fullscreen_zip_to_zip_both_directions() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, source, _) = fixture(&app);
        let book = app.tmp.path().join("destination.zip");
        write_zip(&book, &["p1.png", "p2.png"]);
        pin_pair(
            &mut app,
            GridItem::ZipFile(source),
            GridItem::ZipFile(book.clone()),
            forward,
        );
        navigate(&mut app, forward);
        drain_all(&mut app);
        assert_zip_page(&app, &book, "p1.png");
    }
}

#[test]
fn section1940_fullscreen_pinned_zip_leaf_keeps_selected_page() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, book, folder) = fixture(&app);
        // The ZIP container itself is deliberately absent from the fixed rows.
        pin_pair(
            &mut app,
            GridItem::Folder(folder),
            GridItem::ZipImage {
                zip_path: book.clone(),
                entry_name: "p2.png".into(),
            },
            forward,
        );
        navigate(&mut app, forward);
        assert_direct_book_preflighting(&mut app);
        drain_all(&mut app);
        assert_zip_page(&app, &book, "p2.png");
        assert_eq!(app.fullscreen_idx, Some(1));
        // The internal container read does not widen the fixed membership.
        assert!(!app.snapshot_scope_allows_open(&book, &OpenRequestOwner::Navigation));
    }
}

#[test]
fn section1940_slideshow_next_zip_and_pinned_leaf_keep_playing() {
    for leaf in [false, true] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, book, folder) = fixture(&app);
            let destination = if leaf {
                GridItem::ZipImage {
                    zip_path: book.clone(),
                    entry_name: "p2.png".into(),
                }
            } else {
                GridItem::ZipFile(book.clone())
            };
            pin_pair(&mut app, GridItem::Folder(folder), destination, forward);
            app.slideshow_playing = true;
            assert!(app.snapshot_advance_for_slideshow(&egui::Context::default(), forward));
            assert_direct_book_preflighting(&mut app);
            drain_all(&mut app);
            assert_zip_page(&app, &book, if leaf { "p2.png" } else { "p1.png" });
            assert!(app.slideshow_playing, "{}", state(&app));
        }
    }
}

#[test]
fn section1940_grid_zip_and_cbz_containers_do_not_open_fullscreen() {
    for zip_source in [false, true] {
        for extension in ["zip", "cbz"] {
            for forward in [false, true] {
                let mut app = setup_app_for_test();
                let (_, source_zip, folder) = fixture(&app);
                let book = app.tmp.path().join(format!("destination.{extension}"));
                write_zip(&book, &["p1.png", "p2.png"]);
                let source = if zip_source {
                    GridItem::ZipFile(source_zip)
                } else {
                    GridItem::Folder(folder)
                };
                pin_pair(&mut app, source, GridItem::ZipFile(book.clone()), forward);
                app.close_fullscreen();
                assert!(app.snapshot_navigate_grid(forward));
                drain_all(&mut app);
                assert_eq!(app.current_folder.as_ref(), Some(&book), "{}", state(&app));
                assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
                assert!(app.fs_nav_after_pdf_enumerate.is_none());
            }
        }
    }
}

#[test]
fn section1940_zip_to_folder_and_image_preserves_fullscreen() {
    for image_target in [false, true] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, source, folder) = fixture(&app);
            let image = folder.join("a2.png");
            let destination = if image_target {
                GridItem::Image(image.clone())
            } else {
                GridItem::Folder(folder.clone())
            };
            pin_pair(&mut app, GridItem::ZipFile(source), destination, forward);
            navigate(&mut app, forward);
            drain_all(&mut app);
            assert_eq!(
                app.current_folder.as_ref(),
                Some(&folder),
                "{}",
                state(&app)
            );
            let expected = if image_target {
                image
            } else {
                folder.join("a1.png")
            };
            assert!(
                matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                Some(GridItem::Image(path)) if path == &expected),
                "{}",
                state(&app)
            );
        }
    }
}

#[test]
fn section1940_unfix_during_classification_or_preflight_retires_reopen() {
    // EPUB retains its existing classifier. ZIP/CBZ must retire directly from preflight.
    for (extension, preflight) in [("epub", false), ("zip", true), ("cbz", true)] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let book = app.tmp.path().join(format!("destination.{extension}"));
        let _epub_fixture = if extension == "epub" {
            Some(real_cached_epub_history_fixture(&book, app.tmp.path()))
        } else {
            write_zip(&book, &["p1.png", "p2.png"]);
            None
        };
        let destination = if extension == "epub" {
            GridItem::PdfFile(book.clone())
        } else {
            GridItem::ZipFile(book.clone())
        };
        pin_pair(
            &mut app,
            GridItem::Folder(folder.clone()),
            destination,
            false,
        );
        navigate(&mut app, false);
        if preflight {
            assert_direct_book_preflighting(&mut app);
        }
        let reply = hold_book_reply(&mut app, &book, preflight);
        app.deactivate_snapshot();
        assert!(
            app.top_level_grid_view.open_path_classification().is_none(),
            "{extension}: preflight={preflight}"
        );
        assert!(
            app.top_level_grid_view
                .history_navigation_transition()
                .is_none(),
            "{extension}: preflight={preflight}"
        );
        assert!(
            !app.fs_nav_is_locked(),
            "unfix must retire the request immediately: {extension}, preflight={preflight}"
        );
        assert!(app.fs_holdover_tex.is_none(), "preflight={preflight}");
        reply.complete_after_retirement();
        drain_all(&mut app);
        assert_eq!(
            app.current_folder.as_ref(),
            Some(&folder),
            "{}",
            state(&app)
        );
        assert!(
            matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
            Some(GridItem::Image(path)) if path == &folder.join("a1.png")),
            "{}",
            state(&app)
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
        assert!(
            !app.fs_nav_is_locked(),
            "unfix must finish the invalidated request"
        );
        // An unrelated subsequent load must not inherit the discarded reopen.
        app.close_fullscreen();
        let other = app.tmp.path().join("later.zip");
        write_zip(&other, &["later.png"]);
        app.load_folder(other.clone());
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&other));
        assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
    }
}

#[test]
fn section1940_grid_zip_to_folder_stays_grid() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, source, folder) = fixture(&app);
        pin_pair(
            &mut app,
            GridItem::ZipFile(source),
            GridItem::Folder(folder.clone()),
            forward,
        );
        app.close_fullscreen();
        assert!(app.snapshot_navigate_grid(forward));
        drain_all(&mut app);
        assert_eq!(
            app.current_folder.as_ref(),
            Some(&folder),
            "{}",
            state(&app)
        );
        assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
    }
}

#[test]
fn section1940_opposite_navigation_replaces_old_leaf_continuation() {
    for extension in ["zip", "cbz"] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let old_book = app.tmp.path().join(format!("old.{extension}"));
        write_zip(&old_book, &["p1.png", "p2.png"]);
        let new_book = app.tmp.path().join(format!("new.{extension}"));
        write_zip(&new_book, &["new.png"]);
        pin_rows(
            &mut app,
            vec![
                GridItem::ZipImage {
                    zip_path: old_book.clone(),
                    entry_name: "p2.png".into(),
                },
                GridItem::Folder(folder.clone()),
                GridItem::ZipFile(new_book.clone()),
            ],
        );
        enter_reader(&mut app, 1);
        navigate(&mut app, false);
        assert_direct_book_preflighting(&mut app);
        let reply = hold_book_reply(&mut app, &old_book, true);
        navigate(&mut app, true);
        assert_direct_book_preflighting(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        reply.complete_after_retirement();
        drain_all(&mut app);
        assert_zip_page(&app, &new_book, "new.png");
        app.close_fullscreen();
        drain_all(&mut app);
        assert!(
            app.fullscreen_idx.is_none(),
            "retired leaf must never reopen"
        );
    }
}

#[test]
fn section1940_failed_preflight_does_not_leave_reopen_for_grid_load() {
    for extension in ["zip", "cbz"] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let book = app.tmp.path().join(format!("invalid.{extension}"));
        std::fs::write(&book, b"invalid ZIP fixture").unwrap();
        pin_pair(
            &mut app,
            GridItem::Folder(folder.clone()),
            GridItem::ZipFile(book),
            false,
        );
        navigate(&mut app, false);
        assert_direct_book_preflighting(&mut app);
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        assert!(
            app.fullscreen_idx.is_some(),
            "failed preflight retains source reader"
        );
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
        app.close_fullscreen();
        let other = app.tmp.path().join("later.zip");
        write_zip(&other, &["later.png"]);
        app.deactivate_snapshot();
        app.load_folder(other.clone());
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&other));
        assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
    }
}

#[test]
fn section1940_fullscreen_folder_to_epub_both_directions() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let epub = app.tmp.path().join("book.epub");
        let (_pin, _backend, _stamp) = real_cached_epub_history_fixture(&epub, app.tmp.path());
        pin_pair(
            &mut app,
            GridItem::Folder(folder),
            GridItem::PdfFile(epub.clone()),
            forward,
        );
        navigate(&mut app, forward);
        assert!(app.top_level_grid_view.open_path_classification().is_some());
        assert_preflighting(&mut app);
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&epub), "{}", state(&app));
        assert!(
            matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
            Some(GridItem::PdfPage { pdf_path, page_num: 0, .. }) if pdf_path == &epub),
            "{}",
            state(&app)
        );
        assert_eq!(app.items.len(), 2);
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
    }
}

#[test]
fn section1940_grid_epub_container_does_not_open_fullscreen() {
    for forward in [false, true] {
        let mut app = setup_app_for_test();
        let (_, _, folder) = fixture(&app);
        let epub = app.tmp.path().join("book.epub");
        let (_pin, _backend, _stamp) = real_cached_epub_history_fixture(&epub, app.tmp.path());
        pin_pair(
            &mut app,
            GridItem::Folder(folder),
            GridItem::PdfFile(epub.clone()),
            forward,
        );
        app.close_fullscreen();
        assert!(app.snapshot_navigate_grid(forward));
        drain_all(&mut app);
        assert_eq!(app.current_folder.as_ref(), Some(&epub), "{}", state(&app));
        assert_eq!(app.items.len(), 2);
        assert!(app.fullscreen_idx.is_none(), "{}", state(&app));
        assert!(app.fs_nav_after_pdf_enumerate.is_none());
    }
}

#[test]
fn section1940_zip_to_pdf_preserves_fullscreen_and_grid_stays_grid() {
    for grid in [false, true] {
        for forward in [false, true] {
            let mut app = setup_app_for_test();
            let (_, source, _) = fixture(&app);
            let pdf = app.tmp.path().join("book.pdf");
            write_two_page_history_pdf(&pdf);
            let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&pdf);
            pin_pair(
                &mut app,
                GridItem::ZipFile(source),
                GridItem::PdfFile(pdf.clone()),
                forward,
            );
            if grid {
                app.close_fullscreen();
                assert!(app.snapshot_navigate_grid(forward));
            } else {
                navigate(&mut app, forward);
            }
            drain_all(&mut app);
            assert_eq!(app.current_folder.as_ref(), Some(&pdf), "{}", state(&app));
            assert_eq!(app.fullscreen_idx.is_some(), !grid, "{}", state(&app));
            if !grid {
                assert!(
                    matches!(app.fullscreen_idx.and_then(|idx| app.items.get(idx)),
                    Some(GridItem::PdfPage { pdf_path, page_num: 0, .. }) if pdf_path == &pdf),
                    "{}",
                    state(&app)
                );
            }
        }
    }
}

#[test]
fn section1940_esc_during_snapshot_preflight_matches_existing_reopen() {
    for leaf in [false, true] {
        let mut app = setup_app_for_test();
        let (_, book, folder) = fixture(&app);
        let destination = if leaf {
            GridItem::ZipImage {
                zip_path: book.clone(),
                entry_name: "p2.png".into(),
            }
        } else {
            GridItem::ZipFile(book.clone())
        };
        pin_pair(&mut app, GridItem::Folder(folder), destination, false);
        navigate(&mut app, false);
        assert_preflighting(&mut app);
        assert!(app.fs_nav_is_locked());
        assert_eq!(
            app.handle_fullscreen_close_request(),
            FullscreenCloseRequestOutcome::ClosedNow
        );
        assert!(!app.fs_nav_is_locked());
        assert!(app.fs_holdover_tex.is_none());
        // Esc ends the display sequence, but does not consume the staged request's DFS intent.
        assert_preflighting(&mut app);
        drain_all(&mut app);
        assert_zip_page(&app, &book, if leaf { "p2.png" } else { "p1.png" });
    }
}

fn fixture(app: &AppTestEnvForTest) -> (PathBuf, PathBuf, PathBuf) {
    let root = app.tmp.path().to_path_buf();
    let book = root.join("0-book.zip");
    write_zip(&book, &["p1.png", "p2.png"]);
    let folder = root.join("A-small");
    std::fs::create_dir(&folder).unwrap();
    for name in ["a1.png", "a2.png"] {
        image::RgbImage::new(2, 3).save(folder.join(name)).unwrap();
    }
    (root, book, folder)
}

fn state(app: &App) -> String {
    format!(
        "current={:?} fs={:?} items={:?} deferred={} zip_pending={} classify={} transition={}",
        app.current_folder,
        app.fullscreen_idx,
        app.items,
        app.fs_nav_after_pdf_enumerate.is_some(),
        app.zip_enumerate_pending.is_some(),
        app.top_level_grid_view.open_path_classification().is_some(),
        app.top_level_grid_view
            .history_navigation_transition()
            .is_some(),
    )
}

/// Folder (fullscreen) -> Ctrl+Up -> pinned ZIP keeps fullscreen on the ZIP's first page.
#[test]
fn repro_fullscreen_folder_to_pinned_zip_keeps_fullscreen() {
    let mut app = setup_app_for_test();
    let (root, book, folder) = fixture(&app);
    app.current_folder = Some(root);
    app.items = vec![
        GridItem::ZipFile(book.clone()),
        GridItem::Folder(folder.clone()),
    ];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.visible_indices = vec![0, 1];
    app.activate_snapshot(SnapshotSourceLabel::Mixed);
    drain_all(&mut app);
    // Enter the folder entry in fullscreen as the user did (item 7 lands here).
    assert!(app.snapshot_open_entry(1, false, crate::app::HistoryTrigger::UserChosen));
    drain_all(&mut app);
    if app.fullscreen_idx.is_none() {
        app.open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
    }
    eprintln!("after-folder: {}", state(&app));
    assert_eq!(
        app.current_folder.as_ref(),
        Some(&folder),
        "{}",
        state(&app)
    );
    let ctx = egui::Context::default();
    assert!(app.snapshot_navigate(
        &ctx,
        false,
        false,
        false,
        crate::app::HistoryTrigger::UserChosen,
    ));
    eprintln!("after-navigate: {}", state(&app));
    drain_all(&mut app);
    eprintln!("after-drain: {}", state(&app));
    assert_eq!(app.current_folder.as_ref(), Some(&book), "{}", state(&app));
    assert_eq!(app.fullscreen_idx, Some(0), "{}", state(&app));
}

fn write_two_page_history_pdf(path: &Path) {
    // A valid two-page PDF lets the normal PDFium worker enumerate the file.
    let objects: [&[u8]; 6] = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>",
        b"<< /Length 0 >>\nstream\nendstream",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 3 0 R >>",
        b"<< /Length 0 >>\nstream\nendstream",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 5 0 R >>",
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![0usize];
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        bytes.extend_from_slice(object);
        bytes.extend_from_slice(b"\nendobj\n");
    }
    let xref = bytes.len();
    bytes.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len()).as_bytes());
    for offset in offsets.into_iter().skip(1) {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    std::fs::write(path, bytes).unwrap();
}

fn write_small_history_epub(path: &Path) {
    let file = std::fs::File::create(path).unwrap();
    let mut epub = zip::ZipWriter::new(file);
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    epub.start_file("mimetype", stored).unwrap();
    std::io::Write::write_all(&mut epub, b"application/epub+zip").unwrap();
    let options = zip::write::SimpleFileOptions::default();
    for (name, bytes) in [
        ("META-INF/container.xml", b"<?xml version=\"1.0\"?><container version=\"1.0\" xmlns=\"urn:oasis:names:tc:opendocument:xmlns:container\"><rootfiles><rootfile full-path=\"OEBPS/content.opf\" media-type=\"application/oebps-package+xml\"/></rootfiles></container>".as_slice()),
        ("OEBPS/content.opf", b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\" unique-identifier=\"id\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:identifier id=\"id\">history-fixture</dc:identifier><dc:title>History fixture</dc:title><dc:language>en</dc:language></metadata><manifest><item id=\"chapter\" href=\"chapter.xhtml\" media-type=\"application/xhtml+xml\"/></manifest><spine><itemref idref=\"chapter\"/></spine></package>".as_slice()),
        ("OEBPS/chapter.xhtml", b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title>Page</title></head><body><p>History fixture</p></body></html>".as_slice()),
    ] {
        epub.start_file(name, options).unwrap();
        std::io::Write::write_all(&mut epub, bytes).unwrap();
    }
    epub.finish().unwrap();
    let mut parsed = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    assert_eq!(parsed.by_name("mimetype").unwrap().size(), 20);
    assert!(parsed.by_name("OEBPS/content.opf").is_ok());
}

fn real_cached_epub_history_fixture(
    source: &Path,
    data_dir: &Path,
) -> (
    crate::pdf_loader::TestEpubPin,
    crate::pdf_loader::RemotePdfTestBackend,
    crate::pdf_loader::DocumentStamp,
) {
    use crate::epub_cache::{EpubCache, GenerationRow, WriteDenyingSource};

    write_small_history_epub(source);
    let mut cache = EpubCache::open_at(data_dir).unwrap();
    let reserved = cache.reserve_output(source).unwrap();
    let generated = reserved.final_path().to_path_buf();
    std::fs::create_dir_all(generated.parent().unwrap()).unwrap();
    write_two_page_history_pdf(&generated);
    let size = std::fs::metadata(&generated).unwrap().len();
    let row = GenerationRow {
        generation_id: reserved.generation_id(),
        src_path_key: crate::epub_cache::src_key(source),
        src_path: source.to_path_buf(),
        src_state: crate::epub_cache::source_state(&std::fs::metadata(source).unwrap()),
        src_sha256: "history-fixture-full".into(),
        src_head_hash: "history-fixture-head".into(),
        pdf_file: generated,
        pdf_size: size,
        page_count: 2,
        direction: "rtl".into(),
        profile: "reflow-v1".into(),
        created_at: 1,
        output_version: crate::epub_cache::CONVERTER_OUTPUT_VERSION,
    };
    let source_guard = WriteDenyingSource::open(source).unwrap();
    assert!(matches!(
        cache.publish(&row, &source_guard),
        Ok(crate::epub_cache::PublishOutcome::Published)
    ));
    let (pin, target) = crate::pdf_loader::pin_cached_epub_for_test(source, data_dir).unwrap();
    assert_eq!(target.read_path.as_path(), row.pdf_file);
    assert_eq!(
        target.epub_direction,
        Some(crate::pdf_loader::PdfReadingDirection::R2L)
    );
    let backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&row.pdf_file);
    (pin, backend, target.stamp.clone())
}
