use super::*;
use crate::app::file_type_resume::{PositionResolution, PreparedPageIdentityIndex};
use crate::search_index_db::{IndexEntry, IndexKind};
use crate::tag_view::{
    PreparedTagViewResult, TagViewEntry, TagViewItemKind, TagViewKindFilter, TagViewResult,
};

fn indexed(path: PathBuf, kind: IndexKind) -> IndexEntry {
    IndexEntry {
        display_name: path.file_name().unwrap().to_string_lossy().into_owned(),
        path,
        kind,
        mtime: 17,
    }
}

fn tag_result(entries: Vec<TagViewEntry>) -> TagViewResult {
    TagViewResult {
        auto_summaries: Vec::new(),
        query: "alpha".into(),
        kind_filter: TagViewKindFilter::All,
        summaries: Vec::new(),
        entries,
        truncated: false,
        video_thumb_overrides: Default::default(),
    }
}

fn tagged(path: PathBuf, kind: TagViewItemKind, time: i64) -> TagViewEntry {
    TagViewEntry {
        path,
        kind,
        mtime: 17,
        file_size: 23,
        applied_at_ms: Some(time),
    }
}

fn assert_exact_index(app: &App) {
    let expected = PreparedPageIdentityIndex::prepare_for_source(
        &app.items,
        None,
        app.settings.file_type_visibility.clone(),
        file_type_resume::LegacyResumeSource::General,
    );
    assert_eq!(*app.page_identity_index, expected);
    for (idx, item) in app.items.iter().enumerate() {
        if let Some(identity) = crate::book_resume_db::PageIdentity::for_item(item, None) {
            assert_eq!(
                app.page_identity_index
                    .resolve(&crate::book_resume_db::ReadingPosition {
                        page: 999,
                        identity: Some(identity)
                    }),
                PositionResolution::Restored(idx)
            );
        }
    }
}

#[test]
fn favorite_prepared_rows_keep_paths_video_slots_and_index_together() {
    let mut app = setup_app_for_test();
    app.open_favsearch();
    app.settings
        .file_type_visibility
        .excluded_extensions
        .insert("zip".into());
    app.settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
    let paths = [
        "folder",
        "hidden.zip",
        "movie.mp4",
        "ignored.epub",
        "kept.pdf",
    ]
    .map(|name| app.tmp.path().join(name));
    let entries = vec![
        indexed(paths[0].clone(), IndexKind::Folder),
        indexed(paths[1].clone(), IndexKind::ZipFile),
        indexed(paths[2].clone(), IndexKind::VideoFile),
        indexed(paths[3].clone(), IndexKind::PdfFile),
        indexed(paths[4].clone(), IndexKind::PdfFile),
    ];
    let prepared =
        prepare_favsearch_results(entries, &app.settings, &AtomicBool::new(false)).unwrap();
    assert_eq!(
        prepared.results_paths,
        [paths[0].clone(), paths[2].clone(), paths[4].clone()]
    );
    assert_eq!(prepared.rows.video_items, [(1, paths[2].clone(), 0)]);
    assert_eq!(prepared.rows.image_metas, vec![Some((17, 0)); 3]);
    let index = Arc::clone(&prepared.rows.page_identity_index);
    app.apply_prepared_favsearch_results(prepared);
    assert!(!app.sidecar_restore_active());
    assert!(Arc::ptr_eq(&index, &app.page_identity_index));
    assert_eq!(
        app.items
            .iter()
            .filter_map(GridItem::drag_source_path)
            .collect::<Vec<_>>(),
        app.favsearch
            .results_paths
            .iter()
            .map(PathBuf::as_path)
            .collect::<Vec<_>>()
    );
    assert_exact_index(&app);
    assert_eq!(
        app.spread_shift.availability,
        crate::spread_shift::PairingEditAvailability::ExtractedResult
    );
    assert!(app.current_spread_shift_scope().is_none());
}

#[test]
fn tag_prepared_rows_keep_applied_times_video_slots_and_index_on_both_adoptions() {
    let mut app = setup_app_for_test();
    app.tag_view.active = true;
    app.tag_view.last_executed = "alpha".into();
    app.settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
    let image = app.tmp.path().join("a.jpg");
    let epub = app.tmp.path().join("b.epub");
    let video = app.tmp.path().join("c.mp4");
    for repeat in [false, true] {
        assert_eq!(app.items_are_tag_view, repeat);
        let result = PreparedTagViewResult::prepare(
            tag_result(vec![
                tagged(image.clone(), TagViewItemKind::Image, 11),
                tagged(epub.clone(), TagViewItemKind::PdfFile, 12),
                tagged(video.clone(), TagViewItemKind::Video, 13),
            ]),
            &app.settings,
        );
        assert_eq!(result.rows.video_items, [(1, video.clone(), 23)]);
        assert!(
            !result
                .applied_times
                .contains_key(&crate::tags_db::item_key_for_path(&epub))
        );
        let index = Arc::clone(&result.rows.page_identity_index);
        app.apply_prepared_tag_view_result(result);
        assert!(!app.sidecar_restore_active());
        assert!(Arc::ptr_eq(&index, &app.page_identity_index));
        assert_exact_index(&app);
        assert_eq!(app.tag_view.result_count, 2);
        assert_eq!(app.tag_view_applied_at_ms(0), Some(11));
        assert_eq!(app.tag_view_applied_at_ms(1), Some(13));
    }
}

#[test]
fn prepared_search_condition_mismatch_discards_the_whole_completion() {
    for tag in [false, true] {
        for change_epub in [false, true] {
            let mut app = setup_app_for_test();
            let old = GridItem::Image(app.tmp.path().join("old.jpg"));
            app.items = vec![old.clone()];
            let previous_index = Arc::clone(&app.page_identity_index);
            let generation = app.items_generation;
            app.video_thumb_overrides
                .insert("old".into(), PathBuf::from("old-cover.jpg"));
            app.favsearch.results_paths = vec![PathBuf::from("old-result")];
            app.tag_view.result_count = 7;
            let settings = app.settings.thumbnail_source_discovery_snapshot();
            if change_epub {
                app.settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
            } else {
                app.settings
                    .file_type_visibility
                    .excluded_extensions
                    .insert("png".into());
            }
            if tag {
                let prepared = PreparedTagViewResult::prepare(
                    tag_result(vec![tagged(
                        app.tmp.path().join("new.jpg"),
                        TagViewItemKind::Image,
                        10,
                    )]),
                    &settings,
                );
                app.apply_prepared_tag_view_result(prepared);
            } else {
                let prepared = prepare_favsearch_results(
                    vec![indexed(
                        app.tmp.path().join("new-folder"),
                        IndexKind::Folder,
                    )],
                    &settings,
                    &AtomicBool::new(false),
                )
                .unwrap();
                app.apply_prepared_favsearch_results(prepared);
            }
            assert_eq!(app.items, [old]);
            assert_eq!(app.items_generation, generation);
            assert!(Arc::ptr_eq(&app.page_identity_index, &previous_index));
            assert_eq!(app.favsearch.results_paths, [PathBuf::from("old-result")]);
            assert_eq!(app.tag_view.result_count, 7);
            assert_eq!(app.video_thumb_overrides.len(), 1);
            assert!(app.favsearch_pending.is_none());
            assert!(app.tag_view_pending.is_none());
            assert!(!app.sidecar_restore_active());
        }
    }
}

#[test]
fn prepared_search_replacement_and_dismissal_disconnect_old_completions() {
    for tag in [false, true] {
        for dismiss in [false, true] {
            let mut app = setup_app_for_test();
            let cancel = Arc::new(AtomicBool::new(false));
            let old_items = app.items.clone();
            let old_index = Arc::clone(&app.page_identity_index);
            if tag {
                app.tag_view.active = true;
                let (tx, rx) = mpsc::channel();
                app.tag_view_pending = Some(crate::tag_view::TagViewPending::for_test(
                    cancel.clone(),
                    rx,
                ));
                let queued = PreparedTagViewResult::prepare(tag_result(Vec::new()), &app.settings);
                assert!(tx.send(Ok(queued)).is_ok());
                if dismiss {
                    app.dismiss_tag_view_without_restore();
                } else {
                    app.tag_view.query = "replacement".into();
                    app.execute_tag_view();
                }
                assert!(cancel.load(Ordering::Relaxed));
                let late = PreparedTagViewResult::prepare(tag_result(Vec::new()), &app.settings);
                assert!(tx.send(Ok(late)).is_err());
                // Do not poll the live replacement: only prove the retired receiver is gone.
                if dismiss {
                    app.poll_tag_view();
                }
            } else {
                app.favsearch.active = true;
                let (tx, rx) = mpsc::channel();
                app.favsearch_pending = Some(FavSearchPending {
                    cancel: cancel.clone(),
                    rx,
                });
                let queued =
                    prepare_favsearch_results(Vec::new(), &app.settings, &AtomicBool::new(false))
                        .unwrap();
                assert!(tx.send(Ok(queued)).is_ok());
                if dismiss {
                    app.dismiss_favsearch_without_restore();
                } else {
                    app.favsearch.query = "replacement".into();
                    app.execute_favsearch();
                }
                assert!(cancel.load(Ordering::Relaxed));
                let late =
                    prepare_favsearch_results(Vec::new(), &app.settings, &AtomicBool::new(false))
                        .unwrap();
                assert!(tx.send(Ok(late)).is_err());
                if dismiss {
                    app.poll_favsearch();
                }
            }
            assert_eq!(app.items, old_items);
            assert!(Arc::ptr_eq(&app.page_identity_index, &old_index));
        }
    }
}

#[test]
fn search_result_children_replace_parent_index_and_restore_their_own_position() {
    for pdf in [false, true] {
        let mut app = setup_app_for_test();
        app.open_favsearch();
        let source = app
            .tmp
            .path()
            .join(if pdf { "book.pdf" } else { "book.zip" });
        let prepared = prepare_favsearch_results(
            vec![indexed(
                source.clone(),
                if pdf {
                    IndexKind::PdfFile
                } else {
                    IndexKind::ZipFile
                },
            )],
            &app.settings,
            &AtomicBool::new(false),
        )
        .unwrap();
        app.apply_prepared_favsearch_results(prepared);
        let parent_index = Arc::clone(&app.page_identity_index);
        let child_items = (0..3)
            .map(|n| {
                if pdf {
                    GridItem::PdfPage {
                        pdf_path: source.clone(),
                        page_num: n,
                        content_type: None,
                    }
                } else {
                    GridItem::ZipImage {
                        zip_path: source.clone(),
                        entry_name: format!("{n}.jpg"),
                    }
                }
            })
            .collect::<Vec<_>>();
        app.book_resume_db
            .as_ref()
            .unwrap()
            .set(&source, 2)
            .unwrap();
        // A materialized child is an ordinary install, never a prepared search install.
        // Enumeration is represented by its completed rows, so no PDFium process is needed.
        app.favsearch.nav_stack.push(source.clone());
        app.start_loading_items(
            source.clone(),
            child_items.clone(),
            vec![None; 3],
            Default::default(),
            Vec::new(),
            None,
        );
        assert!(app.sidecar_restore_active());
        app.finish_page_identity_preparation_for_test();
        assert!(!Arc::ptr_eq(&parent_index, &app.page_identity_index));
        assert_eq!(app.items, child_items);
        assert_eq!(app.resume_page_for_container(), Some(2));
        for (idx, item) in app.items.iter().enumerate() {
            let position = crate::book_resume_db::ReadingPosition {
                page: 999,
                identity: crate::book_resume_db::PageIdentity::for_item(item, None),
            };
            assert_eq!(
                app.page_identity_index.resolve(&position),
                PositionResolution::Restored(idx)
            );
            assert_eq!(
                parent_index.resolve(&position),
                PositionResolution::HiddenIdentity
            );
        }
    }
}

#[test]
fn physical_nonempty_list_retains_hydration_owner_and_input_gate() {
    let mut app = setup_app_for_test();
    let source = app.tmp.path().join("physical");
    std::fs::create_dir(&source).unwrap();
    let item = GridItem::Image(source.join("page.jpg"));
    for sidecars in [false, true] {
        app.settings.sidecar_backup_enabled = sidecars;
        app.start_loading_items(
            source.clone(),
            vec![item.clone()],
            vec![None],
            Default::default(),
            Vec::new(),
            None,
        );
        assert!(app.sidecar_restore_active());
        assert_eq!(app.modal_dialog_block_reason(), Some("sidecar_restore"));
        app.finish_page_identity_preparation_for_test();
        assert!(!app.sidecar_restore_active());
    }
}

fn finish_favorite(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.favsearch_pending.is_some() {
        app.poll_favsearch();
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(!app.sidecar_restore_active());
    assert_exact_index(app);
}

#[test]
fn favorite_combo_or_and_back_keep_the_existing_execution_triggers() {
    use egui_kittest::kittest::Queryable;
    let _input = crate::key_input::lock_test_input();
    let mut app = setup_app_for_test();
    let root = app.tmp.path().join("favorite");
    let other = app.tmp.path().join("other-favorite");
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(&other).unwrap();
    let entries = ["alpha", "beta"].map(|name| {
        let path = root.join(name);
        std::fs::create_dir(&path).unwrap();
        indexed(path, IndexKind::Folder)
    });
    let db =
        crate::search_index_db::SearchIndexDb::open_at(&app.tmp.path().join("search.db")).unwrap();
    db.upsert_children(&root, &root, &entries).unwrap();
    app.search_index_db = Some(Arc::new(db));
    app.settings.favorites.clear();
    for (name, path) in [("primary", root.clone()), ("other", other)] {
        let mut favorite = crate::settings::FavoriteEntry::new(name.into(), path);
        favorite.auto_index_structure = true;
        app.settings.favorites.push(favorite);
    }
    app.settings.show_toolbar_search_container = false;
    app.open_favsearch();
    app.favsearch.query = "alpha beta".into();
    app.execute_favsearch();
    finish_favorite(&mut app);
    assert!(app.items.is_empty());
    let mut fonts_ready = false;
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(1600.0, 700.0))
        .build_ui_state(
            move |root, app: &mut AppTestEnvForTest| {
                let ctx = root.ctx().clone();
                if !fonts_ready {
                    crate::ime_focus::install_ime_input_policy(&ctx);
                    crate::ui_fonts::configure_fonts(&ctx);
                    fonts_ready = true;
                    ctx.request_repaint();
                    return;
                }
                app.update_ime_state(&ctx);
                app.render_favsearch_bar(root);
            },
            app,
        );
    harness.run();
    harness.get_by_label("OR").click();
    harness.run();
    assert!(harness.state().favsearch_pending.is_some());
    finish_favorite(harness.state_mut());
    assert_eq!(harness.state().items.len(), 2);
    harness
        .get_by_label("\u{304a}\u{6c17}\u{306b}\u{5165}\u{308a}")
        .click();
    harness.run();
    harness.get_by_label("other").click();
    harness.run();
    assert!(harness.state().favsearch_pending.is_some());
    finish_favorite(harness.state_mut());
    assert!(harness.state().items.is_empty());
    harness
        .get_by_label("\u{304a}\u{6c17}\u{306b}\u{5165}\u{308a}")
        .click();
    harness.run();
    harness.get_by_label("primary").click();
    harness.run();
    finish_favorite(harness.state_mut());
    assert_eq!(harness.state().items.len(), 2);
    harness.get_by_label("\u{7a2e}\u{5225}").click();
    harness.run();
    harness.get_by_label("ZIP").click();
    harness.run();
    assert_eq!(
        harness.state().favsearch.kind_filter,
        Some(IndexKind::ZipFile)
    );
    assert!(harness.state().favsearch_pending.is_some());
    finish_favorite(harness.state_mut());
    assert!(harness.state().items.is_empty());
    harness.get_by_label("\u{7a2e}\u{5225}").click();
    harness.run();
    harness
        .get_by_label("\u{30d5}\u{30a9}\u{30eb}\u{30c0}")
        .click();
    harness.run();
    finish_favorite(harness.state_mut());
    let app = harness.state_mut();
    let child = root.join("alpha");
    app.favsearch.nav_stack.push(child);
    app.favsearch_back();
    assert!(app.favsearch.nav_stack.is_empty());
    assert!(app.favsearch_pending.is_some());
    finish_favorite(app);
    assert_eq!(app.items.len(), 2);
    assert_eq!(app.favsearch.last_executed, "alpha beta");
    assert!(app.favsearch.or_mode);
}

#[test]
fn prepared_index_argument_does_not_bypass_nonsearch_hydration() {
    for search_surface in [false, true] {
        let mut app = setup_app_for_test();
        let source = if search_surface {
            search_results_synthetic_path()
        } else {
            app.tmp.path().join("ordinary")
        };
        let item = GridItem::Image(app.tmp.path().join("a.jpg"));
        let index = Arc::new(PreparedPageIdentityIndex::prepare(
            &[item.clone()],
            None,
            app.settings.file_type_visibility.clone(),
        ));
        // Even supplying an index cannot opt a physical or a different extracted
        // result into the Favorite/Tag-only contract.
        if search_surface {
            app.start_loading_extracted_items(
                book_materialization::ExtractedSurface::Rating,
                source,
                vec![item],
                vec![None],
                Default::default(),
                Vec::new(),
                None,
                Some(index),
                None,
            );
        } else {
            app.start_loading_items_inner(
                source,
                vec![item],
                vec![None],
                Default::default(),
                Vec::new(),
                None,
                None,
                None,
                None,
                None,
                None,
                Some(index),
                VisibleInstallAuthority::Ordinary,
            );
        }
        assert!(app.sidecar_restore_active());
        app.finish_page_identity_preparation_for_test();
    }
}

#[test]
fn tag_nonempty_query_zero_results_uses_prepared_index_on_initial_and_repeat() {
    let mut app = setup_app_for_test();
    app.tag_view.active = true;
    app.tag_view.last_executed = "absent".into();
    for repeat in [false, true] {
        assert_eq!(app.items_are_tag_view, repeat);
        let mut result = tag_result(Vec::new());
        result.query = "absent".into();
        let prepared = PreparedTagViewResult::prepare(result, &app.settings);
        let index = Arc::clone(&prepared.rows.page_identity_index);
        app.apply_prepared_tag_view_result(prepared);
        assert!(app.items.is_empty());
        assert_eq!(app.tag_view.result_count, 0);
        assert!(!app.sidecar_restore_active());
        assert!(Arc::ptr_eq(&index, &app.page_identity_index));
        assert_exact_index(&app);
    }
}

#[cfg(windows)]
struct SearchSiblingSnapshot {
    index: Arc<PreparedPageIdentityIndex>,
    items: Vec<GridItem>,
    generation: u64,
    selected: Option<usize>,
}

#[cfg(windows)]
fn park_search_sibling(app: &mut App, folder: PathBuf) -> (ViewerContextId, SearchSiblingSnapshot) {
    // Use the same independent, at-rest window bundle as the sidecar hydration
    // sibling tests. No native window or viewport is created by this fixture.
    let window = app.allocate_detached_viewer_window_id();
    let sibling = app.build_window_context_for_test(window, |owner| {
        owner.current_folder = Some(folder.clone());
        owner.install_new_items(
            ["one.jpg", "two.jpg", "three.jpg"]
                .map(|name| GridItem::Image(folder.join(name)))
                .into(),
            vec![None; 3],
        );
        owner.page_identity_index = Arc::new(PreparedPageIdentityIndex::prepare(
            &owner.items,
            None,
            owner.settings.file_type_visibility.clone(),
        ));
        owner.selected = Some(1);
        owner.set_detached_window_binding_for_test(Some(window));
    });
    assert_ne!(sibling, app.viewer_context_main());
    assert_eq!(app.viewer_context_window(sibling), Some(window));
    assert_eq!(
        app.viewer_context_residence(sibling),
        viewer_context_registry::ContextResidence::AtRest
    );
    let before = app
        .with_viewer_context(sibling, |owner| SearchSiblingSnapshot {
            index: Arc::clone(&owner.page_identity_index),
            items: owner.items.clone(),
            generation: owner.items_generation,
            selected: owner.selected,
        })
        .expect("the independent sibling bundle must be retained");
    assert!(!Arc::ptr_eq(&before.index, &app.page_identity_index));
    (sibling, before)
}

#[cfg(windows)]
fn assert_search_sibling_unchanged(
    app: &mut App,
    sibling: ViewerContextId,
    before: &SearchSiblingSnapshot,
) {
    assert_eq!(
        app.viewer_context_residence(sibling),
        viewer_context_registry::ContextResidence::AtRest
    );
    app.with_viewer_context(sibling, |owner| {
        assert!(Arc::ptr_eq(&owner.page_identity_index, &before.index));
        assert_eq!(owner.items, before.items);
        assert_eq!(owner.items_generation, before.generation);
        assert_eq!(owner.selected, before.selected);
    })
    .expect("search adoption must preserve the sibling bundle");
    assert_eq!(
        app.viewer_context_residence(sibling),
        viewer_context_registry::ContextResidence::AtRest
    );
}

#[cfg(windows)]
#[test]
fn favorite_prepared_adoption_preserves_parked_sibling_context() {
    let mut app = setup_app_for_test();
    app.open_favsearch();
    let sibling_folder = app.tmp.path().join("favorite-sibling");
    let (sibling, before) = park_search_sibling(&mut app, sibling_folder);
    let prepared = prepare_favsearch_results(
        vec![
            indexed(app.tmp.path().join("alpha"), IndexKind::Folder),
            indexed(app.tmp.path().join("alpha.pdf"), IndexKind::PdfFile),
        ],
        &app.settings,
        &AtomicBool::new(false),
    )
    .unwrap();
    let expected_items = prepared.rows.items.clone();
    let index = Arc::clone(&prepared.rows.page_identity_index);
    let generation = app.items_generation;
    app.apply_prepared_favsearch_results(prepared);
    assert_eq!(app.items, expected_items);
    assert_ne!(app.items_generation, generation);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
    assert!(!app.sidecar_restore_active());
    assert_search_sibling_unchanged(&mut app, sibling, &before);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
}

#[cfg(windows)]
#[test]
fn tag_initial_prepared_adoption_preserves_parked_sibling_context() {
    let mut app = setup_app_for_test();
    app.tag_view.active = true;
    app.tag_view.last_executed = "alpha".into();
    let sibling_folder = app.tmp.path().join("tag-initial-sibling");
    let (sibling, before) = park_search_sibling(&mut app, sibling_folder);
    assert!(
        !app.items_are_tag_view,
        "exercise the initial install branch"
    );
    let prepared = PreparedTagViewResult::prepare(
        tag_result(vec![tagged(
            app.tmp.path().join("alpha.jpg"),
            TagViewItemKind::Image,
            11,
        )]),
        &app.settings,
    );
    let expected_items = prepared.rows.items.clone();
    let index = Arc::clone(&prepared.rows.page_identity_index);
    let generation = app.items_generation;
    app.apply_prepared_tag_view_result(prepared);
    assert!(app.items_are_tag_view);
    assert_eq!(app.items, expected_items);
    assert_ne!(app.items_generation, generation);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
    assert!(!app.sidecar_restore_active());
    assert_search_sibling_unchanged(&mut app, sibling, &before);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
}

#[cfg(windows)]
#[test]
fn tag_repeat_prepared_adoption_preserves_parked_sibling_context() {
    let mut app = setup_app_for_test();
    app.tag_view.active = true;
    app.tag_view.last_executed = "alpha".into();
    let initial = PreparedTagViewResult::prepare(
        tag_result(vec![tagged(
            app.tmp.path().join("old.jpg"),
            TagViewItemKind::Image,
            10,
        )]),
        &app.settings,
    );
    app.apply_prepared_tag_view_result(initial);
    assert!(app.items_are_tag_view, "exercise the repeat install branch");
    let sibling_folder = app.tmp.path().join("tag-repeat-sibling");
    let (sibling, before) = park_search_sibling(&mut app, sibling_folder);
    let prepared = PreparedTagViewResult::prepare(
        tag_result(vec![
            tagged(app.tmp.path().join("new.jpg"), TagViewItemKind::Image, 11),
            tagged(app.tmp.path().join("old.jpg"), TagViewItemKind::Image, 10),
        ]),
        &app.settings,
    );
    let expected_items = prepared.rows.items.clone();
    let index = Arc::clone(&prepared.rows.page_identity_index);
    let generation = app.items_generation;
    app.apply_prepared_tag_view_result(prepared);
    assert!(app.items_are_tag_view);
    assert_eq!(app.items, expected_items);
    assert_ne!(app.items_generation, generation);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
    assert!(!app.sidecar_restore_active());
    assert_search_sibling_unchanged(&mut app, sibling, &before);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
}

fn empty_tag_result(settings: &crate::settings::Settings) -> PreparedTagViewResult {
    let mut result = tag_result(Vec::new());
    result.query.clear();
    PreparedTagViewResult::prepare(result, settings)
}

fn finish_tag_search(app: &mut App) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app.tag_view_pending.is_some() {
        app.poll_tag_view();
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(app.tag_view.reject_message.is_none());
    assert!(!app.sidecar_restore_active());
}

#[test]
fn tag_initial_empty_search_preserves_current_listing_and_origin() {
    let mut app = setup_app_for_test();
    let folder = app.tmp.path().join("initial-empty");
    std::fs::create_dir(&folder).unwrap();
    let items = vec![
        GridItem::Image(folder.join("one.jpg")),
        GridItem::Image(folder.join("two.jpg")),
    ];
    app.current_folder = Some(folder.clone());
    app.install_new_items(items.clone(), vec![None; 2]);
    app.selected = Some(1);
    let generation = app.items_generation;
    let index = Arc::clone(&app.page_identity_index);
    app.open_tag_view();
    finish_tag_search(&mut app);
    assert!(!app.items_are_tag_view);
    assert_eq!(app.items, items);
    assert_eq!(app.items_generation, generation);
    assert_eq!(app.selected, Some(1));
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
    assert_eq!(app.tag_view.saved_folder.as_ref(), Some(&folder));
}

#[test]
fn tag_empty_completion_preserves_opened_child_listing() {
    let mut app = setup_app_for_test();
    let child = app.tmp.path().join("child");
    app.tag_view.active = true;
    app.tag_view.nav_stack.push(child.clone());
    app.current_folder = Some(child.clone());
    let items = vec![GridItem::Image(child.join("page.jpg"))];
    app.install_new_items(items.clone(), vec![None]);
    app.selected = Some(0);
    let generation = app.items_generation;
    let index = Arc::clone(&app.page_identity_index);
    let prepared = empty_tag_result(&app.settings);
    app.apply_prepared_tag_view_result(prepared);
    assert!(!app.items_are_tag_view);
    assert_eq!(app.items, items);
    assert_eq!(app.current_folder.as_ref(), Some(&child));
    assert_eq!(app.tag_view.nav_stack, [child]);
    assert_eq!(app.items_generation, generation);
    assert_eq!(app.selected, Some(0));
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
    assert!(!app.sidecar_restore_active());
}

#[cfg(windows)]
#[test]
fn tag_empty_prepared_adoption_preserves_parked_sibling_context_and_origin() {
    let mut app = setup_app_for_test();
    let origin = app.tmp.path().join("origin");
    app.tag_view.active = true;
    app.tag_view.saved_folder = Some(origin.clone());
    app.tag_view.last_executed = "alpha".into();
    let initial = PreparedTagViewResult::prepare(
        tag_result(vec![tagged(
            app.tmp.path().join("old.jpg"),
            TagViewItemKind::Image,
            10,
        )]),
        &app.settings,
    );
    app.apply_prepared_tag_view_result(initial);
    assert!(app.items_are_tag_view);
    assert!(!app.tag_view_applied_times.is_empty());
    let sibling_folder = app.tmp.path().join("tag-empty-sibling");
    let (sibling, before) = park_search_sibling(&mut app, sibling_folder);
    let prepared = empty_tag_result(&app.settings);
    let index = Arc::clone(&prepared.rows.page_identity_index);
    let generation = app.items_generation;
    app.tag_view.last_executed.clear();
    app.apply_prepared_tag_view_result(prepared);
    assert!(app.tag_view.active);
    assert!(app.items_are_tag_view);
    assert!(app.items.is_empty());
    assert_ne!(app.items_generation, generation);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
    assert_eq!(app.tag_view.result_count, 0);
    assert!(app.tag_view_applied_times.is_empty());
    assert_eq!(app.address, "タグビュー");
    assert_eq!(app.tag_view.saved_folder.as_ref(), Some(&origin));
    assert!(!app.sidecar_restore_active());
    assert_search_sibling_unchanged(&mut app, sibling, &before);
    assert!(Arc::ptr_eq(&app.page_identity_index, &index));
}

#[test]
fn tag_empty_prepared_condition_mismatch_preserves_current_results() {
    for change_epub in [false, true] {
        let mut app = setup_app_for_test();
        app.tag_view.active = true;
        let initial = PreparedTagViewResult::prepare(
            tag_result(vec![tagged(
                app.tmp.path().join("old.jpg"),
                TagViewItemKind::Image,
                10,
            )]),
            &app.settings,
        );
        app.apply_prepared_tag_view_result(initial);
        let items = app.items.clone();
        let generation = app.items_generation;
        let index = Arc::clone(&app.page_identity_index);
        let applied_times = app.tag_view_applied_times.clone();
        let prepared = empty_tag_result(&app.settings);
        if change_epub {
            app.settings.epub_file_handling = crate::settings::EpubFileHandling::Ignore;
        } else {
            app.settings
                .file_type_visibility
                .excluded_extensions
                .insert("png".into());
        }
        app.apply_prepared_tag_view_result(prepared);
        assert_eq!(app.items, items);
        assert_eq!(app.items_generation, generation);
        assert!(Arc::ptr_eq(&app.page_identity_index, &index));
        assert_eq!(app.tag_view_applied_times, applied_times);
        assert_eq!(app.tag_view.result_count, 1);
        assert!(app.tag_view_pending.is_none());
    }
}

#[cfg(windows)]
#[test]
fn tag_empty_results_escape_and_close_button_restore_saved_folder_and_expansion() {
    use crate::app::subfolder_expansion::{
        SubfolderExpansionDiag, SubfolderExpansionEntry, SubfolderExpansionEntryKind,
        SubfolderExpansionSnapshot,
    };
    use egui_kittest::kittest::Queryable;
    let _input = crate::key_input::lock_test_input();
    for expanded in [false, true] {
        for escape in [false, true] {
            let mut app = setup_app_for_test();
            let root = app.tmp.path().join("origin");
            let folder = if expanded {
                root.join("child")
            } else {
                root.clone()
            };
            std::fs::create_dir_all(&folder).unwrap();
            let original = ["one.png", "two.png"].map(|name| folder.join(name));
            for path in &original {
                image::RgbImage::new(2, 2).save(path).unwrap();
            }
            let saved = if expanded {
                subfolder_expansion_synthetic_path()
            } else {
                folder.clone()
            };
            app.current_folder = Some(saved.clone());
            app.install_new_items(
                original.iter().cloned().map(GridItem::Image).collect(),
                vec![None; 2],
            );
            if expanded {
                app.items_are_subfolder_expansion_view = true;
                app.subfolder_expansion_root = Some(root.clone());
                app.subfolder_expansion_roots = vec![folder.clone()];
                app.subfolder_expansion_saved_folder = Some(root.clone());
                app.subfolder_expansion_snapshot = Some(Box::new(SubfolderExpansionSnapshot {
                    file_type_visibility: Default::default(),
                    root: root.clone(),
                    roots: vec![folder.clone()],
                    scan_filter: Default::default(),
                    entries: original
                        .iter()
                        .map(|path| SubfolderExpansionEntry {
                            path: path.clone(),
                            kind: SubfolderExpansionEntryKind::Image,
                            mtime: 1,
                            file_size: 10,
                        })
                        .collect::<Vec<_>>()
                        .into(),
                    video_thumb_overrides: Default::default(),
                    diag: SubfolderExpansionDiag::default(),
                    stack_rating_source: Default::default(),
                    stack_order_request: crate::rating_sort::ListingOrderRequest::Standard(
                        crate::settings::SortOrder::FileName,
                    ),
                }));
            }
            app.tag_view.active = true;
            app.tag_view.saved_folder = Some(saved.clone());
            app.tag_view.last_executed = "alpha".into();
            let initial = PreparedTagViewResult::prepare(
                tag_result(vec![tagged(
                    folder.join("hit.jpg"),
                    TagViewItemKind::Image,
                    10,
                )]),
                &app.settings,
            );
            app.apply_prepared_tag_view_result(initial);
            let restore = app.tag_view_subfolder_restore.as_deref().cloned();
            assert_eq!(restore.is_some(), expanded);
            let empty = empty_tag_result(&app.settings);
            app.tag_view.last_executed.clear();
            app.apply_prepared_tag_view_result(empty);
            assert!(app.items_are_tag_view);
            assert!(app.items.is_empty());
            assert_eq!(app.tag_view.saved_folder.as_ref(), Some(&saved));
            if let Some(before) = restore.as_ref() {
                let after = app
                    .tag_view_subfolder_restore
                    .as_ref()
                    .expect("clearing the field keeps the expansion origin");
                assert_eq!(after.root, before.root);
                assert_eq!(after.roots, before.roots);
                assert_eq!(after.saved_folder, before.saved_folder);
                assert_eq!(after.removed_paths, before.removed_paths);
                assert!(Arc::ptr_eq(
                    &after.snapshot.as_ref().unwrap().entries,
                    &before.snapshot.as_ref().unwrap().entries
                ));
            }
            assert!(!app.suppress_nav_record_for_search_restore);
            assert!(!app.sidecar_restore_active());
            let mut fonts_ready = false;
            let mut harness = crate::test_ui::builder()
                .with_size(egui::vec2(1600.0, 700.0))
                .build_ui_state(
                    move |root, app: &mut AppTestEnvForTest| {
                        let ctx = root.ctx().clone();
                        if !fonts_ready {
                            crate::ime_focus::install_ime_input_policy(&ctx);
                            crate::ui_fonts::configure_fonts(&ctx);
                            fonts_ready = true;
                            ctx.request_repaint();
                            return;
                        }
                        app.update_ime_state(&ctx);
                        app.render_tag_view_bar(root);
                    },
                    app,
                );
            harness.run();
            if escape {
                harness.key_press(egui::Key::Escape);
            } else {
                harness.get_by_label("閉じる").click();
            }
            harness.run();
            let app = harness.state_mut();
            app.finish_history_restore_preparation_for_test();
            assert!(!app.tag_view.active);
            assert!(!app.items_are_tag_view);
            assert_eq!(app.items_are_subfolder_expansion_view, expanded);
            assert_eq!(app.current_folder.as_ref(), Some(&saved));
            assert_eq!(app.items.len(), original.len());
            assert!(original.iter().all(|path| {
                app.items
                    .iter()
                    .any(|item| matches!(item, GridItem::Image(found) if found == path))
            }));
            assert!(!app.suppress_nav_record_for_search_restore);
        }
    }
}

#[test]
fn stale_context_edit_1321_tag_view_first_read_survives_an_accepted_edit() {
    let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
    // The edit is accepted while the row keys or the database are being read.
    for polls in [0, 1] {
        let mut app = setup_app_for_test();
        app.tag_view.active = true;
        app.tag_view.last_executed = "alpha".into();
        let paths = ["edited.jpg", "other.jpg"].map(|name| app.tmp.path().join(name));
        let result = |app: &App| {
            PreparedTagViewResult::prepare(
                tag_result(
                    paths
                        .iter()
                        .map(|path| tagged(path.clone(), TagViewItemKind::Image, 11))
                        .collect(),
                ),
                &app.settings,
            )
        };
        let initial = result(&app);
        app.apply_prepared_tag_view_result(initial);
        let crop = |width| {
            crate::export_crop::CropSettings::authored(
                crate::export_crop::CropRect::full(width, 100),
                crate::export_crop::CropAspectMode::Free,
                [100, 100],
            )
        };
        let [edited, other] = [0, 1].map(|idx| app.page_path_key(idx).unwrap());
        let db = app.export_crop_db.as_ref().unwrap();
        db.set(&edited, crop(40)).unwrap();

        let repeated = result(&app);
        app.apply_prepared_tag_view_result(repeated);
        assert!(app.page_edit_snapshot.is_none());
        let ctx = egui::Context::default();
        for _ in 0..polls {
            app.poll_page_edit_reconciliation(&ctx);
        }
        let db = app.export_crop_db.as_ref().unwrap();
        db.set(&other, crop(60)).unwrap();
        app.publish_accepted_crop_page_edits(&other, Some(crop(60)));

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.page_edit_snapshot.is_none() {
            app.poll_page_edit_reconciliation(&ctx);
            assert!(std::time::Instant::now() < deadline, "polls={polls}");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(app.export_crop_page_settings.get(&0), Some(&crop(40)));
        assert_eq!(app.export_crop_page_settings.get(&1), Some(&crop(60)));
    }
}

/// §1.1367: the first tag list read the synthetic search folder instead of its rows' pages.
#[test]
fn tag_view_1367_every_saved_edit_reaches_the_first_list_and_a_repeated_search() {
    let _test_epoch_scope = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    app.tag_view.active = true;
    app.tag_view.last_executed = "alpha".into();
    let paths = ["plain.jpg", "edited.jpg"].map(|name| app.tmp.path().join(name));
    let key = crate::adjustment_db::normalize_path(&paths[1]);
    let params = crate::adjustment::AdjustParams {
        brightness: 15.0,
        ..Default::default()
    };
    let crop = crate::export_crop::CropSettings::authored(
        crate::export_crop::CropRect::full(40, 100),
        crate::export_crop::CropAspectMode::Free,
        [100, 100],
    );
    app.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(&key, &params)
        .unwrap();
    app.export_crop_db
        .as_ref()
        .unwrap()
        .set(&key, crop)
        .unwrap();
    app.mask_db
        .as_ref()
        .unwrap()
        .set(&key, &[true], &[], 1, 1)
        .unwrap();
    app.conceal_db
        .as_ref()
        .unwrap()
        .set(&key, &[true], &[], 1, 1)
        .unwrap();
    app.comic_db
        .as_ref()
        .unwrap()
        .set(
            &key,
            &[comic_core::AnnotationObject::new_text(
                1,
                (10.0, 10.0),
                comic_core::TextBlock {
                    text: "saved".into(),
                    ..Default::default()
                },
            )],
        )
        .unwrap();

    let ctx = egui::Context::default();
    let mut missing = Vec::new();
    for repeat in [false, true] {
        assert_eq!(app.items_are_tag_view, repeat);
        let result = PreparedTagViewResult::prepare(
            tag_result(
                paths
                    .iter()
                    .map(|path| tagged(path.clone(), TagViewItemKind::Image, 11))
                    .collect(),
            ),
            &app.settings,
        );
        app.apply_prepared_tag_view_result(result);
        assert!(!app.sidecar_restore_active());
        assert_eq!(app.page_path_key(1).as_deref(), Some(key.as_str()));
        // Either contract is fine here: edits installed with the rows, or a scheduled read.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while app.page_edit_reconcile_pending.is_some() {
            app.poll_page_edit_reconciliation(&ctx);
            assert!(std::time::Instant::now() < deadline, "repeat={repeat}");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for (kind, present) in [
            (
                "adjustment",
                app.adjustment_page_params.get(&1) == Some(&params),
            ),
            (
                "crop",
                app.export_crop_page_settings.get(&1) == Some(&crop)
                    && app.export_crop_pages.contains(&1),
            ),
            ("erase", app.mask_pages.contains(&1)),
            ("conceal", app.conceal_pages.contains(&1)),
            ("text", app.comic_pages.contains(&1)),
        ] {
            if !present {
                missing.push((repeat, kind));
            }
        }
        assert!(!app.export_crop_page_settings.contains_key(&0));
        assert!(!app.adjustment_page_params.contains_key(&0));
    }
    assert!(
        missing.is_empty(),
        "saved edits missing as (repeated search, kind): {missing:?}"
    );
}

fn seed_tag_1367(
    app: &mut crate::app::tests::phase_c_support::AppTestEnv,
) -> (
    Vec<PathBuf>,
    crate::adjustment::AdjustParams,
    crate::export_crop::CropSettings,
) {
    app.tag_view.active = true;
    app.tag_view.last_executed = "alpha".into();
    let paths = ["plain.jpg", "edited.jpg"].map(|name| app.tmp.path().join(name));
    let key = crate::adjustment_db::normalize_path(&paths[1]);
    let params = crate::adjustment::AdjustParams {
        brightness: 15.0,
        ..Default::default()
    };
    let crop = crate::export_crop::CropSettings::authored(
        crate::export_crop::CropRect::full(40, 100),
        crate::export_crop::CropAspectMode::Free,
        [100, 100],
    );
    app.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(&key, &params)
        .unwrap();
    app.export_crop_db
        .as_ref()
        .unwrap()
        .set(&key, crop)
        .unwrap();
    app.mask_db
        .as_ref()
        .unwrap()
        .set(&key, &[true], &[], 1, 1)
        .unwrap();
    app.conceal_db
        .as_ref()
        .unwrap()
        .set(&key, &[true], &[], 1, 1)
        .unwrap();
    app.comic_db
        .as_ref()
        .unwrap()
        .set(
            &key,
            &[comic_core::AnnotationObject::new_text(
                1,
                (10.0, 10.0),
                comic_core::TextBlock {
                    text: "saved".into(),
                    ..Default::default()
                },
            )],
        )
        .unwrap();

    for path in &paths {
        image::RgbImage::new(100, 100).save(path).unwrap();
    }
    let mut tags =
        crate::tags_db::TagsDb::open_at(&crate::data_dir::get().join("tags.db")).unwrap();
    for path in &paths {
        tags.set_item_tags(&crate::tags_db::item_key_for_path(path), ["alpha"], "test")
            .unwrap();
    }
    (paths.into(), params, crop)
}

fn service_tag_1367(app: &mut App) -> PreparedTagViewResult {
    let availability = page_edit_snapshot::PageEditAvailability::for_app(app);
    let pending = app
        .tag_view_search_service
        .submit(
            crate::data_dir::get(),
            "alpha".into(),
            TagViewKindFilter::All,
            app.settings.thumbnail_source_discovery_snapshot(),
            None,
            availability,
        )
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match pending.try_recv() {
            Ok(result) => return result.unwrap(),
            Err(std::sync::mpsc::TryRecvError::Empty) => {
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            Err(error) => panic!("tag service disconnected: {error}"),
        }
    }
}

fn finish_tag_edits_1367(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while app.page_edit_reconcile_pending.is_some() {
        app.poll_page_edit_reconciliation(&ctx);
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    assert!(app.page_edit_snapshot.is_some());
}

fn assert_tag_edits_1367(
    app: &App,
    path: &Path,
    params: &crate::adjustment::AdjustParams,
    crop: crate::export_crop::CropSettings,
) -> usize {
    let key = crate::adjustment_db::normalize_path(path);
    let idx = (0..app.items.len())
        .find(|&idx| app.page_path_key(idx).as_deref() == Some(key.as_str()))
        .unwrap();
    assert_eq!(app.adjustment_page_params.get(&idx), Some(params));
    assert_eq!(app.export_crop_page_settings.get(&idx), Some(&crop));
    assert!(app.export_crop_pages.contains(&idx));
    assert!(app.mask_pages.contains(&idx));
    assert!(app.conceal_pages.contains(&idx));
    assert!(app.comic_pages.contains(&idx));
    idx
}

#[test]
fn tag_view_1367_service_installs_all_five_edits_before_any_poll() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    for repeated in [false, true] {
        assert_eq!(app.items_are_tag_view, repeated);
        let result = service_tag_1367(&mut app);
        let prepared = result
            .page_edits
            .as_ref()
            .expect("actual worker carries edits");
        assert_eq!(prepared.snapshot.adjustment.len(), 1);
        assert_eq!(prepared.snapshot.export_crop.len(), 1);
        assert_eq!(prepared.snapshot.mask.len(), 1);
        assert_eq!(prepared.snapshot.conceal.len(), 1);
        assert_eq!(prepared.snapshot.comic.len(), 1);
        app.apply_prepared_tag_view_result(result);
        assert!(app.page_edit_snapshot.is_some());
        assert!(app.page_edit_reconcile_pending.is_none());
        assert_tag_edits_1367(&app, &paths[1], &params, crop);
    }
}

#[test]
fn tag_view_1367_stale_service_result_schedules_current_edits_on_first_and_repeated_search() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for repeated in [false, true] {
        let mut app = setup_app_for_test();
        let (paths, mut params, crop) = seed_tag_1367(&mut app);
        if repeated {
            let initial = service_tag_1367(&mut app);
            app.apply_prepared_tag_view_result(initial);
        }
        let result = service_tag_1367(&mut app);
        let stamp = result.page_edits.as_ref().unwrap().stamp;
        params.brightness = 31.0;
        app.adjustment_db
            .as_ref()
            .unwrap()
            .set_page_params(&crate::adjustment_db::normalize_path(&paths[1]), &params)
            .unwrap();
        assert!(!crate::page_edit_write_epoch::PAGE_EDIT_WRITES.accepts(stamp));
        app.apply_prepared_tag_view_result(result);
        assert!(app.page_edit_snapshot.is_none());
        assert!(app.page_edit_reconcile_pending.is_some());
        assert!(
            app.adjustment_page_params.is_empty(),
            "never display the stale projection"
        );
        assert!(app.export_crop_page_settings.is_empty());
        finish_tag_edits_1367(&mut app);
        assert_tag_edits_1367(&app, &paths[1], &params, crop);
    }
}

#[test]
fn tag_view_1367_unprepared_synthetic_list_defers_edits_and_rejects_writes_until_ready() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let result = PreparedTagViewResult::prepare(
        tag_result(
            paths
                .iter()
                .map(|path| tagged(path.clone(), TagViewItemKind::Image, 11))
                .collect(),
        ),
        &app.settings,
    );
    app.apply_prepared_tag_view_result(result);
    assert!(app.page_edit_snapshot.is_none());
    assert!(app.page_edit_reconcile_pending.is_some());
    let key = app.page_path_key(1).unwrap();
    let generation = app.items_generation;
    app.page_dims_cache.record(
        generation,
        1,
        crate::page_dims::PagePixelDimensions::Canonical(
            crate::page_dims::CanonicalPageDimensions::new(100, 100),
        ),
    );
    app.edit_bundle_clipboard = Some(Box::new(crate::edit_bundle::EditBundleClipboard {
        source_label: "saved".into(),
        bundle: crate::edit_bundle::PageEditBundle {
            source_size: [100, 100],
            export_crop: Some(crop),
            ..Default::default()
        },
    }));
    let snapshot = || {
        page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
            &app.items,
            page_edit_snapshot::PageEditAvailability::for_app(&app),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap()
        .snapshot
    };
    let before = snapshot();
    let change = crate::undo_stack::AdjustmentChange {
        scope: app.page_adjust_undo_scope(1),
        before: Some(params.clone()),
        after: None,
    };
    app.push_adjustment_undo_entry(vec![change], "saved edit test".into());
    app.apply_meta_undo();
    assert!(app.meta_undo.can_undo());
    assert!(!app.meta_undo.can_redo());
    let entry = app.meta_undo.pop_undo().unwrap();
    app.meta_undo.push_redo(entry);
    app.apply_meta_redo();
    assert!(app.meta_undo.can_redo());
    assert!(!app.meta_undo.can_undo());
    let mut changed = params.clone();
    changed.brightness = 44.0;
    app.apply_adjustment_panel_edit_frame(
        1,
        AdjustScopeSelection::Page,
        params.clone(),
        changed,
        true,
        true,
        false,
    );
    assert!(!app.adjustment_dragging);
    assert!(app.adjustment_page_params.is_empty());
    let notice = app.fs_feedback_toast.clone();
    app.admit_saved_page_edits();
    assert_eq!(
        app.fs_feedback_toast, notice,
        "repeated admission must not recreate the toast"
    );
    app.enter_export_crop_mode(1);
    assert!(!app.export_crop_mode);
    app.set_export_crop_for_idx(1, None, [100, 100]);
    app.set_page_params(1, Default::default());
    app.clear_page_params(1);
    app.clear_all_page_params();
    app.request_paste_page_edit_bundle(1);
    app.copy_page_edit_bundle(1);
    assert!(app.edit_bundle_copy_pending.is_none());
    assert!(app.edit_bundle_paste_pending.is_none());
    assert!(app.edit_bundle_apply_pending.is_none());
    let after = page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &app.items,
        page_edit_snapshot::PageEditAvailability::for_app(&app),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap()
    .snapshot;
    assert_eq!(before.adjustment, after.adjustment);
    assert_eq!(before.export_crop, after.export_crop);
    assert_eq!(before.mask, after.mask);
    assert_eq!(before.conceal, after.conceal);
    assert_eq!(before.comic, after.comic);
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &params, crop);
    app.copy_page_edit_bundle(1);
    let copy = app
        .edit_bundle_copy_pending
        .take()
        .expect("copy admitted after baseline arrives");
    let bundle = copy
        .rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .unwrap();
    assert_eq!(bundle.export_crop, Some(crop));
    assert_eq!(bundle.adjust, Some(params.clone()));
    app.edit_bundle_clipboard = Some(Box::new(crate::edit_bundle::EditBundleClipboard {
        source_label: copy.source_label,
        bundle,
    }));
    app.request_paste_page_edit_bundle(1);
    assert!(
        app.edit_bundle_paste_pending.is_some(),
        "paste admitted after baseline arrives"
    );
    app.edit_bundle_paste_pending = None;
    app.enter_export_crop_mode(1);
    assert!(app.export_crop_mode);
    assert_eq!(
        app.export_crop_for_idx(1, [100, 100]).unwrap().rect,
        crop.rect
    );
    app.reset_export_crop_mode();
    let mut changed = params;
    changed.brightness = 27.0;
    let original = app.effective_params(1).clone();
    app.apply_adjustment_panel_edit_frame(
        1,
        AdjustScopeSelection::Page,
        original,
        changed.clone(),
        true,
        false,
        false,
    );
    assert_eq!(app.adjustment_page_params.get(&1), Some(&changed));
    app.set_page_params(1, changed.clone());
    assert_eq!(app.adjustment_page_params.get(&1), Some(&changed));
    app.clear_page_params(1);
    assert!(!app.adjustment_page_params.contains_key(&1));
    app.set_export_crop_for_idx(1, None, [100, 100]);
    assert_eq!(app.export_crop_db.as_ref().unwrap().get(&key), None);
}

#[cfg(windows)]
#[test]
fn tag_view_1367_waiting_context_does_not_block_sibling_edits_or_detached_crop() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let folder = app.tmp.path().join("sibling");
    let (sibling, _) = park_search_sibling(&mut app, folder);
    let result = PreparedTagViewResult::prepare(
        tag_result(
            paths
                .iter()
                .map(|path| tagged(path.clone(), TagViewItemKind::Image, 11))
                .collect(),
        ),
        &app.settings,
    );
    app.apply_prepared_tag_view_result(result);
    assert!(app.page_edit_reconcile_pending.is_some());
    app.with_viewer_context(sibling, |owner| {
        assert!(owner.admit_saved_page_edits());
        owner.set_page_params(0, params.clone());
        assert_eq!(owner.adjustment_page_params.get(&0), Some(&params));
    })
    .unwrap();
    assert!(app.page_edit_reconcile_pending.is_some());
    assert!(app.adjustment_page_params.is_empty());
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &params, crop);
    // Headless independent-window bundle: exercise the same tag adoption and crop entry,
    // without creating an HWND or touching the desktop. Edit tools belong to the foreground
    // window, so the user's window has to be in front, not a temporary service projection.
    app.mount_foreground_context_for_test(sibling);
    assert!(app.page_edit_tools_owned_by_projected_context());
    app.items_are_tag_view = false;
    let result = service_tag_1367(&mut app);
    app.apply_prepared_tag_view_result(result);
    let idx = assert_tag_edits_1367(&app, &paths[1], &params, crop);
    app.enter_export_crop_mode(idx);
    assert!(app.export_crop_mode);
    assert_eq!(
        app.export_crop_for_idx(idx, [100, 100]).unwrap().rect,
        crop.rect
    );
}

#[test]
fn tag_view_1367_late_edits_invalidate_the_open_fullscreen_page() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
    let result = service_tag_1367(&mut app);
    assert!(
        result.page_edits.is_none(),
        "an active writer must defer the baseline"
    );
    drop(write);
    app.apply_prepared_tag_view_result(result);
    let key = crate::adjustment_db::normalize_path(&paths[1]);
    let idx = (0..app.items.len())
        .find(|&idx| app.page_path_key(idx).as_deref() == Some(key.as_str()))
        .unwrap();
    app.fullscreen_idx = Some(idx);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    let before = app.erase_mask_generation.get(&idx).copied().unwrap_or(0);
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &params, crop);
    assert_eq!(app.fullscreen_idx, Some(idx));
    assert_eq!(app.viewer_presentation, ViewerPresentation::Fullscreen);
    assert!(app.erase_mask_generation.get(&idx).copied().unwrap_or(0) > before);
}

#[cfg(windows)]
#[test]
fn tag_view_1367_f12_mode_keeps_the_saved_crop() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let result = service_tag_1367(&mut app);
    app.apply_prepared_tag_view_result(result);
    let idx = assert_tag_edits_1367(&app, &paths[1], &params, crop);
    app.fullscreen_idx = Some(idx);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Standalone {
        owner: app.projected_viewer_context_id(),
        generation: app.fs_viewport_generation,
        recreate_after_hide: false,
    });
    // F12's shared command, with no native viewport runner.
    app.toggle_detached_viewer_mode();
    assert_eq!(app.viewer_presentation, ViewerPresentation::DetachedWindow);
    assert!(app.detached_viewer_window_id().is_some());
    if app.page_edit_reconcile_pending.is_some() {
        finish_tag_edits_1367(&mut app);
    }
    assert_eq!(
        app.export_crop_for_idx(idx, [100, 100]).unwrap().rect,
        crop.rect
    );
    app.enter_export_crop_mode(idx);
    assert!(app.export_crop_mode);
}

#[test]
fn tag_view_1367_repeated_search_preserves_volatile_layer_presence() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let initial = service_tag_1367(&mut app);
    app.apply_prepared_tag_view_result(initial);
    let idx = assert_tag_edits_1367(&app, &paths[1], &params, crop);
    let key = app.page_path_key(idx).unwrap();
    let snapshot = app.page_edit_snapshot.as_mut().unwrap();
    snapshot.volatile_keys.insert(key.clone());
    snapshot.local_adjust.insert(key.clone());
    let result = service_tag_1367(&mut app);
    assert!(
        !result
            .page_edits
            .as_ref()
            .unwrap()
            .snapshot
            .local_adjust
            .contains(&key)
    );
    app.apply_prepared_tag_view_result(result);
    assert!(app.local_adjust_pages.contains(&idx));
    assert!(
        app.page_edit_snapshot
            .as_ref()
            .unwrap()
            .volatile_keys
            .contains(&key)
    );
}

#[test]
fn tag_view_1367_prepared_install_retires_the_synthetic_reservation() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let result = PreparedTagViewResult::prepare(
        tag_result(
            paths
                .iter()
                .map(|path| tagged(path.clone(), TagViewItemKind::Image, 11))
                .collect(),
        ),
        &app.settings,
    );
    app.apply_prepared_tag_view_result(result);
    assert!(app.page_edit_reconcile_pending.is_some());
    let prepared = page_edit_snapshot::PageEditSnapshot::load_and_project_stable(
        &app.items,
        page_edit_snapshot::PageEditAvailability::for_app(&app),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    // The same install used by Ctrl+G supersedes a loader's scheduled read.
    app.install_prepared_page_edits(prepared);
    assert!(app.page_edit_reconcile_pending.is_none());
    assert_tag_edits_1367(&app, &paths[1], &params, crop);
}

fn unprepared_tag_list_1367(app: &mut App, paths: &[PathBuf]) {
    let result = PreparedTagViewResult::prepare(
        tag_result(
            paths
                .iter()
                .map(|path| tagged(path.clone(), TagViewItemKind::Image, 11))
                .collect(),
        ),
        &app.settings,
    );
    app.apply_prepared_tag_view_result(result);
    assert!(app.saved_page_edits_pending());
}

#[test]
fn tag_view_1367_rows_changed_in_place_during_the_first_read_still_get_their_edits() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    for running in [false, true] {
        let mut app = setup_app_for_test();
        let (paths, params, crop) = seed_tag_1367(&mut app);
        unprepared_tag_list_1367(&mut app, &paths);
        if running {
            // Two rows fit in one key-order step, so one poll starts the worker.
            app.poll_page_edit_reconciliation(&egui::Context::default());
        }
        assert_eq!(
            matches!(
                app.page_edit_reconcile_pending,
                Some(page_edit_snapshot::ReconcileStatus::Running(_))
            ),
            running
        );
        app.bump_items_generation();
        finish_tag_edits_1367(&mut app);
        assert_tag_edits_1367(&app, &paths[1], &params, crop);
    }
}

#[test]
fn tag_view_1367_waiting_list_accepts_standards_and_complete_page_values() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    unprepared_tag_list_1367(&mut app, &paths);
    let standard = crate::adjustment::AdjustParams {
        contrast: 7.0,
        ..Default::default()
    };
    let favorite = uuid::Uuid::from_u128(1367);
    app.set_favorite_default(favorite, standard.clone());
    assert_eq!(
        app.adjustment_favorite_params.get(&favorite),
        Some(&standard)
    );
    // Removing a favorite drops its standard even while a list is still being read.
    app.apply_favorite_defaults_after_admission([(favorite, None)]);
    assert!(!app.adjustment_favorite_params.contains_key(&favorite));
    app.copy_params_to_global(standard.clone());
    assert_eq!(app.settings.global_preset, standard);
    // A drag that finishes across the list change hands over a complete value.
    let idx = (0..app.items.len())
        .find(|&idx| {
            app.page_path_key(idx).as_deref()
                == Some(crate::adjustment_db::normalize_path(&paths[1]).as_str())
        })
        .unwrap();
    let target = app.page_adjustment_target_for_idx(idx).unwrap();
    let mut finished = params;
    finished.brightness = 62.0;
    assert!(
        app.set_page_params_for_target(&target, finished.clone())
            == crate::app::EditStoreOutcome::Committed
    );
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &finished, crop);
}

fn tag_index_1367(app: &App, path: &Path) -> usize {
    let key = crate::adjustment_db::normalize_path(path);
    (0..app.items.len())
        .find(|&idx| app.page_path_key(idx).as_deref() == Some(key.as_str()))
        .unwrap()
}

#[test]
fn tag_view_1367_first_list_rereads_an_edit_saved_while_leaving_the_old_list() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let current = service_tag_1367(&mut app);
    app.apply_prepared_tag_view_result(current);
    let idx = assert_tag_edits_1367(&app, &paths[1], &params, crop);
    // Stand-in for another list: the next result takes the first-search route.
    app.items_are_tag_view = false;
    app.fullscreen_idx = Some(idx);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    let result = service_tag_1367(&mut app);
    let mut dragged = params.clone();
    dragged.brightness = 48.0;
    app.apply_adjustment_panel_edit_frame(
        idx,
        AdjustScopeSelection::Page,
        params,
        dragged.clone(),
        true,
        true,
        false,
    );
    assert!(app.adjustment_dragging);
    assert!(
        crate::page_edit_write_epoch::PAGE_EDIT_WRITES
            .accepts(result.page_edits.as_ref().unwrap().stamp),
        "the drag is saved only when the old list is left"
    );
    app.apply_prepared_tag_view_result(result);
    assert!(app.saved_page_edits_pending());
    assert!(app.adjustment_page_params.is_empty());
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &dragged, crop);
}

#[test]
fn tag_view_1367_open_picker_takes_the_late_values_instead_of_overwriting_them() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let ctx = egui::Context::default();
    let mut app = setup_app_for_test();
    let (paths, mut params, crop) = seed_tag_1367(&mut app);
    params.colorize.luminance_weight = 37;
    params.upscale_model = Some("auto".into());
    app.adjustment_db
        .as_ref()
        .unwrap()
        .set_page_params(&crate::adjustment_db::normalize_path(&paths[1]), &params)
        .unwrap();
    unprepared_tag_list_1367(&mut app, &paths);
    let idx = tag_index_1367(&app, &paths[1]);
    app.fullscreen_idx = Some(idx);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.ring_picker = Some(Box::new(app.build_ring_picker_state(
        crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
    )));
    let sepia = crate::adjustment::PostFilter::Sepia;
    app.set_ring_picker_post_filter_selection_for_test(&ctx, sepia);
    let picker = app.ring_picker.as_ref().unwrap();
    assert!(
        picker.dirty_rows.is_empty(),
        "the refused choice is not kept"
    );
    assert_eq!(picker.post_filter, crate::adjustment::PostFilter::None);
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &params, crop);
    let picker = app.ring_picker.as_ref().unwrap();
    assert_eq!(picker.original.colorize, params.colorize);
    assert_eq!(picker.upscale_model_key, params.upscale_model);
    app.set_ring_picker_post_filter_selection_for_test(&ctx, sepia);
    app.commit_ring_picker(&ctx);
    params.post_filter = sepia;
    assert_eq!(app.effective_params(idx), &params);
}

/// Moves only the "上" slider of the view trim controls, as the left panel tab does.
fn set_view_trim_top_1367(app: &mut App, idx: usize, percent: f64) -> bool {
    use egui_kittest::kittest::Queryable;
    crate::ui_helpers::panel_slider::begin_panel_slider_recording();
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(460.0, 680.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui(|ui| {
            let ctx = ui.ctx().clone();
            app.draw_view_trim_controls(
                ui,
                &ctx,
                idx,
                crate::ui_fullscreen::SpreadPair::Single,
                420.0,
                640.0,
            );
        });
    harness.run_steps(3);
    let enabled = crate::ui_helpers::panel_slider::take_panel_slider_records()
        .into_iter()
        .find(|record| record.label == "上")
        .unwrap()
        .enabled;
    harness
        .get_by_role_and_label(egui::accesskit::Role::Slider, "上")
        .set_value_accesskit(percent);
    harness.run_steps(3);
    enabled
}

fn prepare_view_trim_book_1367(
    app: &mut crate::app::tests::phase_c_support::AppTestEnv,
    book: &Path,
) -> crate::book_composition::BookCompositionProcessOwner {
    use crate::view_trim::{ViewTrimBookPreference, ViewTrimBookSettings, ViewTrimBookState};
    app.view_trim_db
        .as_ref()
        .unwrap()
        .set_book_state(
            book,
            None,
            ViewTrimBookState {
                preference: ViewTrimBookPreference::Manual,
                book_settings: ViewTrimBookSettings {
                    enabled: true,
                    ..Default::default()
                },
            },
        )
        .unwrap();
    let (service, process) =
        crate::book_composition::BookCompositionService::spawn_at(app.tmp.path().to_owned(), None)
            .unwrap();
    app.install_book_composition_runtime(service.clone());
    let ctx = egui::Context::default();
    app.poll_view_trim_books(&ctx);
    service
        .read_view_trim_books(&ctx)
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .unwrap();
    app.poll_view_trim_books(&ctx);
    process
}

#[test]
fn tag_view_1367_view_trim_waits_for_the_value_saved_after_the_search_was_read() {
    use crate::view_trim::{ViewTrimBookPreference, ViewTrimMargins, ViewTrimPageOverride};
    const REFUSED: &str = "保存した編集を読み込んでいます。終わってから編集してください";
    let trim = |left, top| {
        ViewTrimPageOverride::from_margins(ViewTrimMargins {
            left,
            top,
            ..Default::default()
        })
    };
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, _, _) = seed_tag_1367(&mut app);
    let process = prepare_view_trim_book_1367(&mut app, paths[1].parent().unwrap());
    let key = crate::adjustment_db::normalize_path(&paths[1]);
    let saved = |app: &App| app.view_trim_db.as_ref().unwrap().get_page_override(&key);
    // 1. The search reads the left margin 10 %.
    app.view_trim_db
        .as_ref()
        .unwrap()
        .set_page_override(&key, trim(0.10, 0.0))
        .unwrap();
    let result = service_tag_1367(&mut app);
    // 2. Another window saves 20 % before the list is shown.
    app.view_trim_db
        .as_ref()
        .unwrap()
        .set_page_override(&key, trim(0.20, 0.0))
        .unwrap();
    app.apply_prepared_tag_view_result(result);
    let idx = tag_index_1367(&app, &paths[1]);
    app.fullscreen_idx = Some(idx);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    assert_eq!(
        app.view_trim_book_state_for_idx(idx).preference,
        ViewTrimBookPreference::Manual
    );
    assert!(app.saved_page_edits_pending());
    assert_eq!(
        app.view_trim_page_overrides.get(&idx),
        Some(&trim(0.10, 0.0)),
        "the outdated value stays on screen until the read finishes"
    );
    // 3. While it is read, neither the toolbar nor the left panel tab starts from 10 %.
    app.apply_view_trim_mode_toggle(true);
    assert!(!app.view_trim_mode);
    let refused = |app: &App| {
        app.fs_feedback_toast
            .as_ref()
            .is_some_and(|(text, _, _)| text == REFUSED)
    };
    assert!(refused(&app));
    app.fs_feedback_toast = None;
    assert!(!set_view_trim_top_1367(&mut app, idx, 5.0));
    assert!(app.view_trim_dirty_page_overrides.is_empty());
    assert!(!app.view_trim_save_pending.is_pending());
    assert_eq!(saved(&app), Some(trim(0.20, 0.0)));
    // 4. After the read, changing only the top keeps the left margin 20 %.
    finish_tag_edits_1367(&mut app);
    assert!(app.view_trim_source_controls_ready(idx));
    app.apply_view_trim_mode_toggle(true);
    assert!(app.view_trim_mode);
    assert!(set_view_trim_top_1367(&mut app, idx, 5.0));
    app.persist_pending_view_trim_state();
    app.book_composition_service
        .as_ref()
        .unwrap()
        .read_view_trim_books(&egui::Context::default())
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap()
        .unwrap();
    let stored = saved(&app).unwrap().margins;
    assert!((stored.left - 0.20).abs() < 1e-5, "{stored:?}");
    assert!((stored.top - 0.05).abs() < 1e-5, "{stored:?}");
    process.shutdown_and_join();
}

#[test]
fn tag_view_1367_open_view_trim_panel_refuses_changes_when_a_first_read_begins() {
    use crate::view_trim::{ViewTrimBookPreference, ViewTrimMargins, ViewTrimPageOverride};
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, _, _) = seed_tag_1367(&mut app);
    let process = prepare_view_trim_book_1367(&mut app, paths[1].parent().unwrap());
    let key = crate::adjustment_db::normalize_path(&paths[1]);
    let trim = ViewTrimPageOverride::from_margins(ViewTrimMargins {
        left: 0.20,
        ..Default::default()
    });
    app.view_trim_db
        .as_ref()
        .unwrap()
        .set_page_override(&key, trim)
        .unwrap();
    let result = service_tag_1367(&mut app);
    app.apply_prepared_tag_view_result(result);
    let idx = tag_index_1367(&app, &paths[1]);
    app.fullscreen_idx = Some(idx);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    assert_eq!(
        app.view_trim_book_state_for_idx(idx).preference,
        ViewTrimBookPreference::Manual
    );
    assert!(app.view_trim_source_controls_ready(idx));
    app.apply_view_trim_mode_toggle(true);
    assert!(app.view_trim_mode);
    // The same list is read again in place, so the panel stays open without saved values.
    app.prepare_page_edits_for_current_virtual_items();
    assert!(app.saved_page_edits_pending());
    assert!(app.view_trim_page_overrides.is_empty());
    let book = app.view_trim_book_state_for_idx(idx);
    assert!(!set_view_trim_top_1367(&mut app, idx, 5.0));
    assert_eq!(app.view_trim_book_state_for_idx(idx), book);
    assert!(app.view_trim_page_overrides.is_empty());
    app.apply_view_trim_mode_toggle(false);
    assert!(!app.view_trim_mode, "closing is always allowed");
    finish_tag_edits_1367(&mut app);
    assert_eq!(app.view_trim_page_overrides.get(&idx), Some(&trim));
    assert_eq!(
        app.view_trim_db.as_ref().unwrap().get_page_override(&key),
        Some(trim)
    );
    process.shutdown_and_join();
}

#[test]
fn tag_view_1367_list_fixed_during_the_first_read_still_gets_its_edits() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    unprepared_tag_list_1367(&mut app, &paths);
    app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
    assert!(app.snapshot.is_some());
    assert!(app.saved_page_edits_pending());
    assert!(!app.admit_saved_page_edits());
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &params, crop);
}

#[test]
fn tag_view_1367_replaced_tail_rows_do_not_receive_the_previous_rows_edits() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    unprepared_tag_list_1367(&mut app, &paths);
    let before = tag_index_1367(&app, &paths[1]);
    app.poll_page_edit_reconciliation(&egui::Context::default());
    assert!(matches!(
        app.page_edit_reconcile_pending,
        Some(page_edit_snapshot::ReconcileStatus::Running(_))
    ));
    // Same generation and same count, so only the rows themselves differ.
    let mut rows = app.items.clone();
    rows.reverse();
    app.truncate_item_rows(0);
    for row in rows {
        app.push_tail_item_row(row);
    }
    finish_tag_edits_1367(&mut app);
    let after = assert_tag_edits_1367(&app, &paths[1], &params, crop);
    assert_ne!(before, after);
    assert!(!app.adjustment_page_params.contains_key(&before));
}

#[test]
fn tag_view_1367_first_read_waits_for_an_active_writer() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    unprepared_tag_list_1367(&mut app, &paths);
    let write = crate::page_edit_write_epoch::PAGE_EDIT_WRITES.begin();
    for _ in 0..3 {
        app.poll_page_edit_reconciliation(&egui::Context::default());
        assert!(
            matches!(
                app.page_edit_reconcile_pending,
                Some(page_edit_snapshot::ReconcileStatus::Building(_))
            ),
            "no read can be accepted while the writer runs"
        );
    }
    drop(write);
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &params, crop);
}

#[test]
fn tag_view_1367_started_slider_drag_is_saved_across_a_waiting_read() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = setup_app_for_test();
    let (paths, params, crop) = seed_tag_1367(&mut app);
    let result = service_tag_1367(&mut app);
    app.apply_prepared_tag_view_result(result);
    let idx = assert_tag_edits_1367(&app, &paths[1], &params, crop);
    app.fullscreen_idx = Some(idx);
    let mut dragged = params.clone();
    dragged.brightness = 48.0;
    app.apply_adjustment_panel_edit_frame(
        idx,
        AdjustScopeSelection::Page,
        params,
        dragged.clone(),
        true,
        true,
        false,
    );
    app.page_edit_snapshot = None;
    app.schedule_row_page_edit_prepare(0, None);
    assert!(app.saved_page_edits_pending());
    app.apply_adjustment_panel_edit_frame(
        idx,
        AdjustScopeSelection::Page,
        dragged.clone(),
        dragged.clone(),
        false,
        false,
        false,
    );
    assert!(!app.adjustment_dragging);
    finish_tag_edits_1367(&mut app);
    assert_tag_edits_1367(&app, &paths[1], &dragged, crop);
}
