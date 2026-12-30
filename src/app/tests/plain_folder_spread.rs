use super::*;
use crate::settings::{ReadingDirection as Direction, ReadingFlow as Flow, SpreadMode as Mode};

#[test]
fn plain_folder_spread_resolver_table() {
    for enabled in [false, true] {
        for book in [false, true] {
            for directory in [false, true] {
                for mode in [
                    Mode::Single,
                    Mode::LtrCover,
                    Mode::RtlCover,
                    Mode::SplitRtl,
                    Mode::Vertical,
                ] {
                    let defaults = SpreadRestoreDefaults::for_physical_folder(
                        book,
                        directory,
                        enabled,
                        mode,
                        Flow::Horizontal,
                        Direction::Rtl,
                    );
                    let expected_mode = if book || enabled && directory && mode != Mode::Vertical {
                        mode
                    } else {
                        Mode::Single
                    };
                    assert_eq!(
                        defaults.spread_mode, expected_mode,
                        "enabled={enabled} book={book} directory={directory} mode={mode:?}"
                    );
                    assert_eq!(
                        defaults.reading_flow,
                        if book { Flow::Horizontal } else { Flow::Paged }
                    );
                    assert_eq!(
                        defaults.reading_direction,
                        if book { Direction::Rtl } else { Direction::Ltr }
                    );
                    let resolved = crate::spread_db::StoredSpreadState::default().resolve_reading(
                        defaults.spread_mode,
                        defaults.reading_direction,
                        false,
                        None,
                    );
                    assert_eq!(resolved.mode, expected_mode);
                    assert_eq!(
                        resolved.direction,
                        expected_mode
                            .reading_direction()
                            .unwrap_or(defaults.reading_direction)
                    );
                }
            }
        }
    }
}

pub(crate) fn configure(app: &mut App, enabled: bool, book: bool) {
    app.settings.apply_default_spread_to_plain_folders = enabled;
    app.settings.auto_fullscreen_zip_pdf = book;
    app.settings.auto_fullscreen_image_folders = book;
    app.settings.default_spread_mode = Mode::RtlCover;
    app.settings.default_reading_flow = Flow::Horizontal;
    // Deliberately disagree: the embedded page-layout direction must win for a plain folder.
    app.settings.default_reading_direction = Direction::Ltr;
}

pub(crate) fn make_folder(root: &Path, name: &str) -> PathBuf {
    let folder = root.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("001.jpg"), b"page").unwrap();
    std::fs::write(folder.join("002.jpg"), b"page").unwrap();
    folder
}

fn reading(app: &App) -> (Mode, Flow, Direction) {
    (app.spread_mode, app.reading_flow, app.reading_direction)
}

#[test]
fn extension_named_directory_defaults_match_plain_folder_418() {
    let mut app = phase_c_support::setup_app();
    for enabled in [false, true] {
        for book in [false, true] {
            configure(&mut app, enabled, book);
            app.settings.auto_fullscreen_zip_pdf = true;
            let mut expected = None;
            for name in ["plain", "a.zip", "a.cbz", "a.pdf", "a.epub", "a.rar"] {
                let folder = make_folder(app.tmp.path(), &format!("{enabled}-{book}-{name}"));
                app.load_folder(folder.clone());
                app.finish_physical_navigation_for_test();
                assert_eq!(app.current_folder.as_ref(), Some(&folder));
                assert_eq!(app.page_order_locked_for_current_view(), book);
                assert_eq!(
                    app.projection_recipe,
                    if book {
                        book_materialization::ProjectionRecipe::Book(
                            book_materialization::BookScope::ImageFolder(folder),
                        )
                    } else {
                        book_materialization::ProjectionRecipe::OrdinaryList
                    }
                );
                if let Some(expected) = expected {
                    assert_eq!(reading(&app), expected);
                } else {
                    expected = Some(reading(&app));
                }
            }
        }
    }
}

#[test]
fn plain_folder_spread_install_uses_scan_and_does_not_persist_defaults() {
    let mut app = phase_c_support::setup_app();
    for (enabled, book, expected_mode, expected_flow) in [
        (false, false, Mode::Single, Flow::Paged),
        (true, false, Mode::RtlCover, Flow::Paged),
        (false, true, Mode::RtlCover, Flow::Horizontal),
        (true, true, Mode::RtlCover, Flow::Horizontal),
    ] {
        configure(&mut app, enabled, book);
        let folder = make_folder(app.tmp.path(), &format!("folder-{enabled}-{book}.txt"));
        app.load_folder_and_finish_for_test(folder.clone());
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        assert!(app.folder_observation.is_some());
        assert_eq!(app.spread_mode, expected_mode);
        assert_eq!(app.reading_flow, expected_flow);
        assert_eq!(
            app.reading_direction,
            expected_mode.reading_direction().unwrap_or(Direction::Ltr)
        );
        assert_eq!(
            app.page_order_locked_for_items(
                &folder,
                &app.items,
                PageOrderViewKind::Physical,
                crate::app::PhysicalSourceKind::Directory,
            ),
            book
        );
        assert_eq!(
            app.spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&folder, None),
            crate::spread_db::StoredSpreadState::default()
        );
    }
}

#[test]
fn plain_folder_spread_requires_a_scan_fact_and_normalizes_only_the_new_default() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, true, false);
    let folder = make_folder(app.tmp.path(), "scan-required");
    // Even an existing directory in a Physical view must have adopted scan evidence.
    app.start_loading_items(
        folder.clone(),
        vec![GridItem::Image(folder.join("001.jpg"))],
        vec![None],
        Default::default(),
        Vec::new(),
        None,
    );
    app.finish_page_identity_preparation_for_test();
    assert_eq!(reading(&app), (Mode::Single, Flow::Paged, Direction::Ltr));
    app.settings.default_spread_mode = Mode::Vertical;
    app.load_folder_and_finish_for_test(folder);
    app.finish_page_identity_preparation_for_test();
    assert_eq!(reading(&app), (Mode::Single, Flow::Paged, Direction::Ltr));
}

#[test]
fn plain_folder_spread_saved_values_and_legacy_flow_win() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, true, false);
    let folder = make_folder(app.tmp.path(), "stored");
    for mode in [Mode::LtrCover, Mode::Vertical] {
        app.spread_db
            .as_ref()
            .unwrap()
            .set(&folder, mode, Mode::Single, Flow::Paged, Direction::Ltr)
            .unwrap();
        app.spread_db
            .as_ref()
            .unwrap()
            .set_flow(
                &folder,
                Flow::Horizontal,
                Direction::Ltr,
                Mode::Single,
                Flow::Paged,
                Direction::Ltr,
            )
            .unwrap();
        app.load_folder_and_finish_for_test(folder.clone());
        app.finish_page_identity_preparation_for_test();
        assert_eq!(
            reading(&app),
            if mode == Mode::Vertical {
                (Mode::Single, Flow::Vertical, Direction::Ltr)
            } else {
                (Mode::LtrCover, Flow::Horizontal, Direction::Ltr)
            }
        );
    }
}

#[test]
fn plain_folder_spread_extracted_surfaces_keep_single_and_stored_flow() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, true, false);
    use book_materialization::ExtractedSurface;
    for surface in [
        ExtractedSurface::Search(top_level_grid_view::TopLevelSearchView::Global),
        ExtractedSurface::Search(top_level_grid_view::TopLevelSearchView::Tag),
        ExtractedSurface::Rating,
        ExtractedSurface::Collection,
    ] {
        let path = search_results_synthetic_path();
        app.spread_db
            .as_ref()
            .unwrap()
            .set_flow(
                &path,
                Flow::Vertical,
                Direction::Rtl,
                Mode::Single,
                Flow::Paged,
                Direction::Ltr,
            )
            .unwrap();
        app.start_loading_extracted_items(
            surface,
            path,
            vec![GridItem::Image(PathBuf::from("page.jpg"))],
            vec![None],
            Default::default(),
            Vec::new(),
            None,
            None,
            None,
        );
        app.finish_page_identity_preparation_for_test();
        assert_eq!(app.spread_mode, Mode::Single);
        assert_eq!(app.reading_flow, Flow::Vertical);
    }
}

#[cfg(windows)]
#[test]
fn plain_folder_spread_import_refresh_limits_opt_in_and_preserves_sibling_context() {
    let mut app = phase_c_support::setup_app();
    let sibling_window = app.allocate_detached_viewer_window_id();
    let sibling = app.build_window_context_for_test(sibling_window, |viewer| {
        viewer.spread_mode = Mode::SplitLtr;
        viewer.reading_flow = Flow::Vertical;
        viewer.reading_direction = Direction::Ltr;
        viewer.set_detached_window_binding_for_test(Some(sibling_window));
    });
    let folder = make_folder(app.tmp.path(), "refresh");
    // Sections 1.872/1.430 intentionally replace the legacy import-only calculation:
    // missing rows must resolve exactly like normal open, including embedded direction.
    for (enabled, book, expected) in [
        (false, false, (Mode::Single, Flow::Paged, Direction::Ltr)),
        (
            false,
            true,
            (Mode::RtlCover, Flow::Horizontal, Direction::Rtl),
        ),
        (
            true,
            true,
            (Mode::RtlCover, Flow::Horizontal, Direction::Rtl),
        ),
        (true, false, (Mode::RtlCover, Flow::Paged, Direction::Rtl)),
    ] {
        configure(&mut app, enabled, book);
        app.load_folder_and_finish_for_test(folder.clone());
        app.finish_page_identity_preparation_for_test();
        let initial = reading(&app);
        assert_eq!(initial, expected, "import must match normal open");
        for flow in [None, Some(Flow::Vertical)] {
            let result = metadata_import_refresh::ContextResult {
                container_state: Some(metadata_import_refresh::ContainerStateResult {
                    spread: Some(crate::spread_db::StoredSpreadState {
                        flow,
                        ..Default::default()
                    }),
                    final_cover_spread_preference: Default::default(),
                    singleton_spread_endpoint_preferences: Default::default(),
                    page_alone_preferences: Default::default(),
                    view_trim: crate::view_trim_db::ViewTrimBookLoad::Missing,
                }),
                rating_cache: None,
                ..metadata_context_result(app.viewer_context_main(), app.items_generation, 0)
            };
            assert!(app.apply_current_metadata_import_terminal_result(
                result,
                crate::metadata_transfer::ImportChangedSections {
                    container_state: true,
                    ..Default::default()
                }
            ));
            assert_eq!(
                reading(&app),
                (expected.0, flow.unwrap_or(expected.1), expected.2),
                "enabled={enabled} book={book} stored_flow={flow:?}"
            );
            app.with_viewer_context(sibling, |viewer| {
                assert_eq!(
                    reading(viewer),
                    (Mode::SplitLtr, Flow::Vertical, Direction::Ltr)
                );
            })
            .unwrap();
        }
    }
    assert_eq!(
        app.spread_db
            .as_ref()
            .unwrap()
            .get_state_with_fallback(&folder, None),
        crate::spread_db::StoredSpreadState::default()
    );
}

#[test]
fn extension_named_directory_close_keeps_plain_folder_destination_418() {
    for name in ["plain", "a.zip", "a.pdf", "a.epub", "a.cbz", "a.rar"] {
        let mut app = phase_c_support::setup_app();
        app.settings.auto_fullscreen_zip_pdf = true;
        app.settings.auto_fullscreen_image_folders = false;
        let folder = make_folder(app.tmp.path(), name);
        for name in ["001.jpg", "002.jpg"] {
            image::RgbImage::new(8, 16).save(folder.join(name)).unwrap();
        }
        app.load_folder(folder.clone());
        app.finish_physical_navigation_for_test();
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
        assert!(app.fullscreen_idx.is_some(), "name={name}");
        assert!(!app.auto_open_for_current_container(), "{name}");
        assert_eq!(
            app.handle_fullscreen_close_request(),
            FullscreenCloseRequestOutcome::ClosedNow
        );
        assert!(app.take_pending_return_to_parent_nav().is_none());
        assert!(app.fullscreen_idx.is_none());
        assert_eq!(app.current_folder.as_ref(), Some(&folder));
    }
}

#[test]
fn pdf_named_directory_open_entries_use_source_kind_418() {
    for follow_direction in [false, true] {
        for entry in [
            "folder",
            "navigation",
            "pdf",
            "scanned",
            "compiled",
            "stale_row",
        ] {
            let mut app = phase_c_support::setup_app();
            app.active_quick_folder_slot = None;
            app.settings.auto_fullscreen_image_folders = false;
            app.settings.follow_document_reading_direction = follow_direction;
            let parent = app.tmp.path().join("sources");
            let folder = parent.join("a.pdf");
            std::fs::create_dir_all(&folder).unwrap();
            let page = folder.join("page.png");
            image::RgbImage::new(8, 16).save(&page).unwrap();
            // A prior PDF cache row must not turn an actual directory into pages.
            let stamp = std::fs::metadata(&folder).unwrap();
            app.get_or_open_catalog(&parent)
                .unwrap()
                .set_pdf_meta(
                    "a.pdf",
                    crate::ui_helpers::mtime_secs(&stamp),
                    stamp.len() as i64,
                    2,
                    false,
                )
                .unwrap();
            if entry == "compiled" {
                app.settings.book_root = Some(parent);
            }
            match entry {
                "folder" | "compiled" => app.load_folder(folder.clone()),
                "stale_row" => {
                    app.install_new_items(vec![GridItem::PdfFile(folder.clone())], vec![None]);
                    app.load_folder(folder.clone());
                }
                "navigation" => {
                    app.settings
                        .file_type_visibility
                        .excluded_extensions
                        .insert("pdf".into());
                    let _ = app
                        .load_folder_or_convert_archive_with_auto_fullscreen(folder.clone(), false);
                }
                "pdf" => {
                    let _ = app.load_pdf_as_folder_owned(
                        folder.clone(),
                        OpenRequestOwner::Navigation,
                        StartupListIntent::ExplicitList,
                    );
                }
                "scanned" => {
                    let scan =
                        folder_scan::scan_directory_with_settings(&folder, &app.settings).unwrap();
                    app.load_folder_with_scan(folder.clone(), Some(scan));
                }
                _ => unreachable!(),
            }
            // This test must never complete a native PDF enumeration for a directory.
            assert!(
                app.pdf_enumerate_pending.is_none(),
                "entry={entry}, follow={follow_direction}"
            );
            app.finish_physical_navigation_for_test();
            assert_eq!(app.current_folder.as_ref(), Some(&folder), "entry={entry}");
            assert_eq!(app.items, [GridItem::Image(page)]);
            assert_eq!(
                app.current_physical_source_kind(),
                PhysicalSourceKind::Directory
            );
            assert_eq!(
                app.projection_recipe,
                if entry == "compiled" {
                    book_materialization::ProjectionRecipe::Book(
                        book_materialization::BookScope::CompiledFolder(folder),
                    )
                } else {
                    book_materialization::ProjectionRecipe::OrdinaryList
                }
            );
        }
    }
}

#[test]
fn pdf_named_directory_classification_retains_incumbent_pdf_until_adoption_418() {
    let mut app = phase_c_support::setup_app();
    app.active_quick_folder_slot = None;
    let parent = app.tmp.path().join("sources");
    let folder = parent.join("a.pdf");
    std::fs::create_dir_all(&folder).unwrap();
    let page = folder.join("page.png");
    image::RgbImage::new(8, 16).save(&page).unwrap();
    let pdf = parent.join("warm.pdf");
    std::fs::write(&pdf, b"%PDF-1.4\n").unwrap();
    let pool = crate::pdf_loader::TestPdfEnumeratePool::new(&pdf);
    let stamp = std::fs::metadata(&pdf).unwrap();
    app.get_or_open_catalog(&parent)
        .unwrap()
        .set_pdf_meta(
            "warm.pdf",
            crate::ui_helpers::mtime_secs(&stamp),
            stamp.len() as i64,
            2,
            false,
        )
        .unwrap();
    assert_eq!(
        app.load_pdf_as_folder_owned(
            pdf.clone(),
            OpenRequestOwner::Navigation,
            StartupListIntent::ExplicitList,
        ),
        FolderOpenOutcome::Loaded
    );
    assert_eq!(app.current_folder.as_ref(), Some(&pdf));
    // Observe fake-pool admission while keeping verification pending through adoption.
    let source_job = pool.take();
    app.finish_page_identity_preparation_for_test();
    let rows = app.items.clone();
    let source_cancel = app
        .pdf_enumerate_pending
        .as_deref()
        .unwrap()
        .2
        .cancel
        .clone();
    app.settings.follow_document_reading_direction = true;
    // Observe the production request before AppTestEnv's convenience loader settles it.
    app.app.load_folder(folder.clone());
    assert!(app.top_level_grid_view.open_path_classification().is_some());
    assert_eq!(app.current_folder.as_ref(), Some(&pdf));
    assert_eq!(app.items, rows);
    assert!(!source_cancel.load(std::sync::atomic::Ordering::Relaxed));
    assert!(std::sync::Arc::ptr_eq(
        &source_cancel,
        &app.pdf_enumerate_pending.as_deref().unwrap().2.cancel
    ));
    app.finish_physical_navigation_for_test();
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert_eq!(app.items, [GridItem::Image(page)]);
    assert!(app.pdf_enumerate_pending.is_none());
    source_job.complete(2);
}

#[test]
fn known_pdf_file_cache_miss_preserves_type_and_directory_override_418() {
    for follow_direction in [false, true] {
        let mut app = phase_c_support::setup_app();
        app.settings.follow_document_reading_direction = follow_direction;
        // A completed conversion/file classifier already proved File. Optional warm-cache
        // metadata failure must not turn its continuation back into an unclassified request.
        let pdf = app.tmp.path().join("unavailable.pdf");
        assert_eq!(
            app.prepare_pdf_open_source_kind(&pdf, Some(OpenPathKind::File)),
            Some(OpenPathKind::PdfFile(PdfFileOpenProof {
                warm: None,
                want_direction: follow_direction,
            }))
        );
        assert_eq!(
            app.prepare_pdf_open_source_kind(&pdf, None),
            follow_direction.then_some(OpenPathKind::UnclassifiedPdf(PdfFileOpenProof {
                warm: None,
                want_direction: true,
            }))
        );
        // When the existing probe succeeds, actual Directory remains authoritative even
        // against a formerly classified File. No placeholder may be built from that stamp.
        if !follow_direction {
            std::fs::create_dir(&pdf).unwrap();
            assert_eq!(
                app.prepare_pdf_open_source_kind(&pdf, Some(OpenPathKind::File)),
                Some(OpenPathKind::Directory)
            );
        }
    }
}

#[test]
fn spread1872_off_plain_folder_choice_equal_to_global_default_survives_reopen() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, false, false);
    app.settings.default_spread_mode = Mode::LtrCover;
    app.settings.default_reading_flow = Flow::Paged;
    app.settings.default_reading_direction = Direction::Ltr;
    let folder = make_folder(app.tmp.path(), "spread1872");
    app.load_folder_and_finish_for_test(folder.clone());
    app.finish_page_identity_preparation_for_test();
    assert_eq!(reading(&app), (Mode::Single, Flow::Paged, Direction::Ltr));
    let ctx = egui::Context::default();
    assert!(app.apply_fullscreen_spread_mode(&ctx, 0, Mode::LtrCover));
    assert_eq!(app.spread_mode, Mode::LtrCover);
    let row = app
        .spread_db
        .as_ref()
        .unwrap()
        .get_state_with_fallback(&folder, None);
    app.load_folder_and_finish_for_test(folder.clone());
    app.finish_page_identity_preparation_for_test();
    assert_eq!(
        app.spread_mode,
        Mode::LtrCover,
        "reopen lost the explicit choice; stored row after choosing = {row:?}"
    );
}

#[test]
fn spread1872_on_plain_folder_flow_and_direction_survive_reopen() {
    let mut app = phase_c_support::setup_app();
    for (mode, flow, direction) in [
        (Mode::LtrCover, Flow::Horizontal, Direction::Ltr),
        (Mode::Single, Flow::Paged, Direction::Rtl),
        (Mode::Single, Flow::Vertical, Direction::Ltr),
    ] {
        configure(&mut app, true, false);
        app.settings.default_spread_mode = mode;
        app.settings.default_reading_flow = flow;
        app.settings.default_reading_direction = direction;
        let folder = make_folder(app.tmp.path(), &format!("spread1872-{mode:?}-{flow:?}"));
        app.load_folder_and_finish_for_test(folder.clone());
        app.finish_page_identity_preparation_for_test();
        app.persist_spread_presentation(mode, flow, direction)
            .unwrap();
        app.load_folder_and_finish_for_test(folder);
        app.finish_page_identity_preparation_for_test();
        assert_eq!(reading(&app), (mode, flow, direction));
    }
}

#[cfg(windows)]
#[test]
fn spread1430_off_plain_folder_import_restores_missing_and_saved_rows_like_open() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, false, false);
    let folder = make_folder(app.tmp.path(), "spread1430");
    for saved in [None, Some((Mode::SplitRtl, Flow::Vertical, Direction::Rtl))] {
        if let Some((mode, flow, direction)) = saved {
            app.spread_db
                .as_ref()
                .unwrap()
                .set_presentation_state(
                    &folder,
                    mode,
                    flow,
                    direction,
                    (Mode::Single, Flow::Paged, Direction::Ltr),
                )
                .unwrap();
        }
        app.load_folder_and_finish_for_test(folder.clone());
        app.finish_page_identity_preparation_for_test();
        let opened = reading(&app);
        let stored = app
            .spread_db
            .as_ref()
            .unwrap()
            .get_state_with_fallback(&folder, None);
        // Exercise the changed-row hydration boundary with missing and explicit rows.
        // Unchanged/out-of-scope rows skip hydration (covered separately below).
        let result = metadata_import_refresh::ContextResult {
            container_state: Some(metadata_import_refresh::ContainerStateResult {
                spread: Some(stored),
                final_cover_spread_preference: Default::default(),
                singleton_spread_endpoint_preferences: Default::default(),
                page_alone_preferences: Default::default(),
                view_trim: crate::view_trim_db::ViewTrimBookLoad::Missing,
            }),
            ..metadata_context_result(app.viewer_context_main(), app.items_generation, 0)
        };
        assert!(app.apply_current_metadata_import_terminal_result(
            result,
            crate::metadata_transfer::ImportChangedSections {
                container_state: true,
                ..Default::default()
            },
        ));
        assert_eq!(reading(&app), opened, "saved={saved:?}");
        assert_eq!(
            opened,
            saved.unwrap_or((Mode::Single, Flow::Paged, Direction::Ltr))
        );
    }
}

#[cfg(windows)]
#[test]
fn spread1430_plain_folder_without_passive_observation_uses_adopted_source() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, true, false);
    let folder = make_folder(app.tmp.path(), "spread1430-reader");
    app.load_folder_and_finish_for_test(folder.clone());
    app.finish_page_identity_preparation_for_test();
    let expected = reading(&app);
    // Independent readers retain the listing provenance but do not own passive watches.
    app.folder_observation = None;
    let result = metadata_import_refresh::ContextResult {
        container_state: Some(metadata_import_refresh::ContainerStateResult {
            spread: Some(Default::default()),
            final_cover_spread_preference: Default::default(),
            singleton_spread_endpoint_preferences: Default::default(),
            page_alone_preferences: Default::default(),
            view_trim: crate::view_trim_db::ViewTrimBookLoad::Missing,
        }),
        ..metadata_context_result(app.viewer_context_main(), app.items_generation, 0)
    };
    assert!(app.apply_current_metadata_import_terminal_result(
        result,
        crate::metadata_transfer::ImportChangedSections {
            container_state: true,
            ..Default::default()
        },
    ));
    assert_eq!(reading(&app), expected);
}

#[cfg(windows)]
#[test]
fn spread1430_document_import_and_spread1872_save_use_open_direction() {
    for extension in ["pdf", "epub"] {
        // Nonempty start_loading_items begins page-identity hydration even with
        // sidecars disabled (sidecar_restore::begin_sidecar_restore_with_search_index).
        // prepare_visible_install rejects a second open while that owner is active.
        // Isolate the document fixtures instead of saving the previous PDF's key
        // after a rejected EPUB open; no added polling, sleep, or timeout is needed.
        let mut app = phase_c_support::setup_app();
        configure(&mut app, false, true);
        app.settings.default_spread_mode = Mode::LtrCover;
        app.settings.default_reading_flow = Flow::Paged;
        app.settings.follow_document_reading_direction = true;
        let key = app.tmp.path().join(format!("spread1430.{extension}"));
        app.start_loading_items(
            key.clone(),
            vec![GridItem::PdfPage {
                pdf_path: key.clone(),
                page_num: 0,
                content_type: None,
            }],
            vec![None],
            Default::default(),
            Vec::new(),
            None,
        );
        assert_eq!(
            app.current_folder.as_ref(),
            Some(&key),
            "{extension} was not adopted"
        );
        assert_eq!(app.spread_container_key().as_ref(), Some(&key));
        let defaults = SpreadRestoreDefaults::for_book(&app.settings);
        app.apply_spread_for_key_with_document_direction(
            &key,
            None,
            defaults,
            Some(crate::pdf_loader::PdfReadingDirection::R2L),
        )
        .unwrap();
        let expected = reading(&app);
        assert_eq!(expected, (Mode::RtlCover, Flow::Paged, Direction::Rtl));
        let result = metadata_import_refresh::ContextResult {
            container_state: Some(metadata_import_refresh::ContainerStateResult {
                spread: Some(Default::default()),
                final_cover_spread_preference: Default::default(),
                singleton_spread_endpoint_preferences: Default::default(),
                page_alone_preferences: Default::default(),
                view_trim: crate::view_trim_db::ViewTrimBookLoad::Missing,
            }),
            ..metadata_context_result(app.viewer_context_main(), app.items_generation, 0)
        };
        assert!(app.apply_current_metadata_import_terminal_result(
            result,
            crate::metadata_transfer::ImportChangedSections {
                container_state: true,
                ..Default::default()
            },
        ));
        assert_eq!(reading(&app), expected);
        assert_eq!(
            app.current_spread_row_free_defaults(),
            Some((Mode::RtlCover, Flow::Paged, Direction::Rtl)),
            "the row-free default must follow the {extension} document direction"
        );
        assert_eq!(
            app.persist_spread_presentation(Mode::LtrCover, Flow::Paged, Direction::Ltr)
                .unwrap(),
            crate::ui_fullscreen::SpreadPresentationPersistence::Saved
        );
        let stored = app
            .spread_db
            .as_ref()
            .unwrap()
            .get_state_with_fallback(&key, None);
        assert_eq!(
            stored.mode,
            Some(Mode::LtrCover),
            "explicit {extension} binding must be stored"
        );
        assert_eq!(stored.flow, Some(Flow::Paged));
        assert_eq!(stored.direction, Some(Direction::Ltr));
        app.apply_spread_for_key_with_document_direction(
            &key,
            None,
            defaults,
            Some(crate::pdf_loader::PdfReadingDirection::R2L),
        )
        .unwrap();
        assert_eq!(
            reading(&app),
            (Mode::LtrCover, Flow::Paged, Direction::Ltr),
            "stored {extension} binding must override document direction"
        );
    }
}

#[test]
fn spread1872_policy_change_invalidates_classification_before_save() {
    let mut app = phase_c_support::setup_app();
    for book in [false, true] {
        configure(&mut app, false, book);
        let folder = make_folder(app.tmp.path(), &format!("spread1872-policy-{book}"));
        app.load_folder_and_finish_for_test(folder.clone());
        app.finish_page_identity_preparation_for_test();
        app.settings.auto_fullscreen_image_folders = !book;
        app.settings.auto_fullscreen_zip_pdf = true;
        assert_eq!(app.current_spread_row_free_defaults(), None);
        let choice = if book {
            (Mode::RtlCover, Flow::Horizontal, Direction::Rtl)
        } else {
            (Mode::Single, Flow::Paged, Direction::Ltr)
        };
        app.persist_spread_presentation(choice.0, choice.1, choice.2)
            .unwrap();
        assert!(
            app.spread_db
                .as_ref()
                .unwrap()
                .get_state_with_fallback(&folder, None)
                .mode
                .is_some()
        );
        app.load_folder_and_finish_for_test(folder);
        app.finish_page_identity_preparation_for_test();
        assert_eq!(reading(&app), choice);
    }
}

#[test]
fn spread1872_unknown_document_direction_keeps_explicit_choice_without_probe() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, false, true);
    app.settings.default_spread_mode = Mode::LtrCover;
    app.settings.default_reading_flow = Flow::Paged;
    app.settings.follow_document_reading_direction = true;
    let key = app.tmp.path().join("spread1872-unknown.pdf");
    app.start_loading_items(
        key.clone(),
        vec![book_materialization::document_page_item(&key, 0)],
        vec![None],
        Default::default(),
        Vec::new(),
        None,
    );
    let probe = crate::pdf_loader::RemoteResolveTestCounter::for_path(&key);
    assert_eq!(app.current_spread_row_free_defaults(), None);
    app.persist_spread_presentation(Mode::LtrCover, Flow::Paged, Direction::Ltr)
        .unwrap();
    assert_eq!(probe.take(), 0, "saving must not resolve or open the PDF");
    assert_eq!(
        app.spread_db
            .as_ref()
            .unwrap()
            .get_state_with_fallback(&key, None)
            .mode,
        Some(Mode::LtrCover)
    );
    let defaults = SpreadRestoreDefaults::for_book(&app.settings);
    app.apply_spread_for_key_with_document_direction(
        &key,
        None,
        defaults,
        Some(crate::pdf_loader::PdfReadingDirection::R2L),
    )
    .unwrap();
    assert_eq!(reading(&app), (Mode::LtrCover, Flow::Paged, Direction::Ltr));
}

#[test]
fn spread1872_nested_archive_save_compares_with_inherited_row() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, false, true);
    app.settings.default_reading_direction = Direction::Rtl;
    let root = app.tmp.path().join("spread1872.zip");
    let tree = std::sync::Arc::new(crate::zip_tree::ZipTree::build(
        root.clone(),
        vec![crate::zip_loader::ZipImageEntry {
            entry_name: "chapter/001.jpg".into(),
            uncompressed_size: 0,
            mtime: 0,
            container_ancestry: Vec::new(),
        }],
    ));
    let mut nav = crate::zip_tree::ZipNavState::new(tree);
    nav.enter("chapter/");
    app.current_folder = Some(root.clone());
    app.zip_nav = Some(nav);
    app.spread_db
        .as_ref()
        .unwrap()
        .set_presentation_state(
            &root,
            Mode::Single,
            Flow::Paged,
            Direction::Ltr,
            (Mode::RtlCover, Flow::Horizontal, Direction::Rtl),
        )
        .unwrap();
    let choice = (Mode::RtlCover, Flow::Horizontal, Direction::Rtl);
    app.persist_spread_presentation(choice.0, choice.1, choice.2)
        .unwrap();
    let key = app.spread_container_key_with_fallback().unwrap();
    let defaults = SpreadRestoreDefaults::for_book(&app.settings);
    app.apply_spread_for_key_with_fallback(&key.exact, key.fallback.as_deref(), defaults)
        .unwrap();
    assert_eq!(reading(&app), choice);
}

#[test]
fn spread1872_known_document_fact_survives_same_book_reprojection() {
    let mut app = phase_c_support::setup_app();
    let key = app.tmp.path().join("spread1872-projection.pdf");
    app.settings.follow_document_reading_direction = true;
    app.start_loading_items(
        key.clone(),
        vec![book_materialization::document_page_item(&key, 0)],
        vec![None],
        Default::default(),
        Vec::new(),
        None,
    );
    let defaults = SpreadRestoreDefaults::for_book(&app.settings);
    app.apply_spread_for_key_with_document_direction(
        &key,
        None,
        defaults,
        Some(crate::pdf_loader::PdfReadingDirection::R2L),
    )
    .unwrap();
    let source = app.spread_presentation_source.clone();
    let items = app.items.clone();
    let metas = app.image_metas.clone();
    let identities = app.page_identity_index.clone();
    app.install_prepared_aggregate_items(
        book_materialization::ProjectionRecipe::Book(book_materialization::BookScope::Document(
            key,
        )),
        items,
        metas,
        identities,
    );
    assert_eq!(app.spread_presentation_source, source);
    assert!(app.current_spread_row_free_defaults().is_some());
}

#[cfg(windows)]
#[test]
fn spread1430_unchanged_row_preserves_live_presentation() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, false, false);
    let folder = make_folder(app.tmp.path(), "spread1430-unchanged");
    app.load_folder_and_finish_for_test(folder);
    app.spread_mode = Mode::SplitRtl;
    app.reading_flow = Flow::Vertical;
    app.reading_direction = Direction::Rtl;
    let result = metadata_import_refresh::ContextResult {
        container_state: Some(metadata_import_refresh::ContainerStateResult {
            spread: None, // The writer found no actual change to this container's row.
            final_cover_spread_preference: Default::default(),
            singleton_spread_endpoint_preferences: Default::default(),
            page_alone_preferences: Default::default(),
            view_trim: crate::view_trim_db::ViewTrimBookLoad::Missing,
        }),
        ..metadata_context_result(app.viewer_context_main(), app.items_generation, 0)
    };
    assert!(app.apply_current_metadata_import_terminal_result(
        result,
        crate::metadata_transfer::ImportChangedSections {
            container_state: true,
            ..Default::default()
        }
    ));
    assert_eq!(
        reading(&app),
        (Mode::SplitRtl, Flow::Vertical, Direction::Rtl)
    );
}

#[cfg(windows)]
#[test]
fn spread1430_unknown_document_direction_reopens_only_after_binding_removal() {
    let mut app = phase_c_support::setup_app();
    let key = app.tmp.path().join("spread1430-reopen.pdf");
    std::fs::write(&key, b"fake PDF for test backend").unwrap();
    let _backend = crate::pdf_loader::RemotePdfTestBackend::for_path(&key);
    app.settings.follow_document_reading_direction = true;
    app.settings.default_spread_mode = Mode::LtrCover;
    app.start_loading_items(
        key.clone(),
        vec![book_materialization::document_page_item(&key, 0)],
        vec![None],
        Default::default(),
        Vec::new(),
        None,
    );
    for spread in [
        Some(crate::spread_db::StoredSpreadState {
            mode: Some(Mode::SplitRtl),
            flow: Some(Flow::Paged),
            direction: Some(Direction::Rtl),
            ..Default::default()
        }),
        None,
        Some(Default::default()),
    ] {
        let removed = spread == Some(Default::default());
        let result = metadata_import_refresh::ContextResult {
            container_state: Some(metadata_import_refresh::ContainerStateResult {
                spread,
                final_cover_spread_preference: Default::default(),
                singleton_spread_endpoint_preferences: Default::default(),
                page_alone_preferences: Default::default(),
                view_trim: crate::view_trim_db::ViewTrimBookLoad::Missing,
            }),
            ..metadata_context_result(app.viewer_context_main(), app.items_generation, 0)
        };
        assert!(app.apply_current_metadata_import_terminal_result(
            result,
            crate::metadata_transfer::ImportChangedSections {
                container_state: true,
                ..Default::default()
            }
        ));
        assert_eq!(app.pdf_enumerate_pending.is_some(), removed);
        // An already adopted Document is File evidence. Removing the binding must
        // reach normal PDF enumeration immediately, without a classification roundtrip.
        assert!(app.top_level_grid_view.open_path_classification().is_none());
        if removed {
            assert!(matches!(
                app.pdf_enumerate_pending
                    .as_deref()
                    .map(|pending| &pending.5),
                Some(PdfOpenPhase::ColdCandidate {
                    auto_aspect_reset_cause: crate::auto_aspect::AutoAspectResetCause::Reload,
                    ..
                })
            ));
        }
    }
    // Observe the existing worker completion, so the scoped backend outlives the request.
    let pending = app.pdf_enumerate_pending.take().unwrap();
    let _result = pending
        .2
        .rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("normal reopen must finish through its existing enumeration worker");
    assert_eq!(_backend.direction_requests(), vec![true]);
}

#[test]
fn spread1872_item_removal_invalidates_classification_before_save() {
    let mut app = phase_c_support::setup_app();
    configure(&mut app, false, true);
    let folder = make_folder(app.tmp.path(), "spread1872-removal");
    let clip = folder.join("clip.mp4");
    std::fs::write(&clip, b"video").unwrap();
    app.start_loading_items(
        folder.clone(),
        vec![
            GridItem::Image(folder.join("001.jpg")),
            GridItem::Video(clip.clone()),
        ],
        vec![None, None],
        Default::default(),
        Vec::new(),
        None,
    );
    assert_eq!(
        app.current_spread_row_free_defaults(),
        Some((Mode::Single, Flow::Paged, Direction::Ltr))
    );
    std::fs::remove_file(clip).unwrap();
    app.remove_items_batch(&[1]);
    assert_eq!(app.current_spread_row_free_defaults(), None);
    app.persist_spread_presentation(Mode::Single, Flow::Paged, Direction::Ltr)
        .unwrap();
    app.load_folder_and_finish_for_test(folder);
    app.finish_page_identity_preparation_for_test();
    assert_eq!(reading(&app), (Mode::Single, Flow::Paged, Direction::Ltr));
}
