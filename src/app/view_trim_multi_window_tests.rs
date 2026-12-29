use super::*;
use crate::app::AppTestEnvForTest;
use crate::app::page_edit_snapshot::{PageEditAvailability, PageEditSnapshot};
use crate::book_composition::{BookCompositionProcessOwner, BookCompositionService};
use crate::grid_item::{GridItem, ThumbnailState};
use crate::ui_fullscreen::SpreadPair;
use crate::view_trim::{
    ViewTrimBookPreference, ViewTrimBookState, ViewTrimMargins, ViewTrimPageOverride,
};
use crate::view_trim_db::ViewTrimDb;
use std::path::{Path, PathBuf};
use std::time::Duration;

struct TrimFixture {
    app: AppTestEnvForTest,
    service: BookCompositionService,
    process: BookCompositionProcessOwner,
    book: PathBuf,
}

impl TrimFixture {
    fn new(enabled: bool) -> Self {
        let mut app = crate::app::setup_app_for_test();
        let book = app.tmp.path().join("trim1375-book");
        std::fs::create_dir_all(&book).unwrap();
        let (service, process) =
            BookCompositionService::spawn_at(app.tmp.path().to_owned(), None).unwrap();
        app.install_book_composition_runtime(service.clone());
        install_folder(&mut app, &book);
        app.view_trim_book_preference = ViewTrimBookPreference::Manual;
        app.view_trim_book_settings.enabled = enabled;
        app.view_trim_save_pending = crate::app::view_trim_books::PendingViewTrimSave::CurrentBook;
        app.persist_pending_view_trim_state();
        let mut fixture = Self {
            app,
            service,
            process,
            book,
        };
        fixture.flush();
        fixture
    }

    fn sibling(&mut self) -> crate::app::ViewerContextId {
        let book = self.book.clone();
        self.app
            .build_window_context_for_test(137501, |app| install_folder(app, &book))
    }

    fn flush(&mut self) {
        // A read on the same FIFO fences every preceding book and page write.
        let scope = BookScopeKey::folder(&self.book).unwrap();
        let reply = self
            .service
            .prepare(scope, PageDomain::ImageFolder)
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or_else(|error| {
                panic!(
                    "trim FIFO did not complete: {error}; pending={}, dirty={:?}",
                    self.app.view_trim_save_pending.is_pending(),
                    self.app.view_trim_dirty_page_overrides
                )
            });
        assert!(
            reply.status.is_ok(),
            "trim FIFO barrier: {:?}",
            reply.status
        );
        self.app
            .poll_book_composition_service_for_test(&egui::Context::default());
    }

    fn reopened_db(&mut self) -> ViewTrimDb {
        self.flush();
        ViewTrimDb::open_at(&self.app.tmp.path().join("view_trim.db")).unwrap()
    }

    fn finish(self) {
        self.process.shutdown_and_join();
    }
}

fn install_folder(app: &mut App, book: &Path) {
    app.current_folder = Some(book.to_owned());
    app.items = (0..4)
        .map(|idx| GridItem::Image(book.join(format!("{idx}.jpg"))))
        .collect();
    install_rows(app);
}

fn install_rows(app: &mut App) {
    app.image_metas = vec![None; app.items.len()];
    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
    app.visible_indices = (0..app.items.len()).collect();
    app.details_order = app.visible_indices.clone();
    app.viewer_navigation_caches.invalidate();
    app.fullscreen_idx = Some(0);
    if let Some(key) = app.spread_container_key_with_fallback() {
        app.apply_view_trim_for_key_with_fallback(&key.exact, key.fallback.as_deref());
    }
    let (snapshot, projection) = PageEditSnapshot::load_and_project(
        &app.items,
        PageEditAvailability::for_app(app),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    app.page_edit_snapshot = Some(Box::new(snapshot));
    app.view_trim_page_overrides = projection.view_trim;
}

fn book_state(app: &App) -> ViewTrimBookState {
    ViewTrimBookState {
        preference: app.view_trim_book_preference,
        book_settings: app.view_trim_book_settings,
    }
}

fn draft_page(app: &mut App, idx: usize, edit: impl FnOnce(&mut ViewTrimMargins)) {
    let mut margins = app
        .view_trim_page_overrides
        .get(&idx)
        .map_or(app.view_trim_book_settings.single, |value| value.margins);
    edit(&mut margins);
    app.view_trim_page_overrides
        .insert(idx, ViewTrimPageOverride::from_margins(margins));
    app.view_trim_dirty_page_overrides.insert(idx);
    app.sync_prepared_page_edit_key_for_idx(idx);
    app.view_trim_save_pending = crate::app::view_trim_books::PendingViewTrimSave::CurrentBook;
}

fn edit_page(app: &mut App, idx: usize, edit: impl FnOnce(&mut ViewTrimMargins)) {
    draft_page(app, idx, edit);
    app.persist_pending_view_trim_state();
}

fn edit_book(app: &mut App, edit: impl FnOnce(&mut ViewTrimMargins)) {
    edit(&mut app.view_trim_book_settings.single);
    app.view_trim_save_pending = crate::app::view_trim_books::PendingViewTrimSave::CurrentBook;
    app.persist_pending_view_trim_state();
}

fn page_margins(db: &ViewTrimDb, key: &str) -> ViewTrimMargins {
    db.get_page_override(key)
        .expect("persisted page override")
        .margins
}

#[test]
fn trim1375_01_page_edits_from_two_windows_survive_reopen() {
    let mut f = TrimFixture::new(true);
    let b = f.sibling();
    let key = f.app.page_path_key(0).unwrap();
    edit_page(&mut f.app, 0, |m| m.left = 0.20);
    f.app
        .with_viewer_context_state(b, |app| {
            edit_page(app, 0, |m| m.top = 0.10);
        })
        .unwrap();
    let expected = ViewTrimMargins {
        left: 0.20,
        top: 0.10,
        ..Default::default()
    };
    assert_eq!(f.app.view_trim_page_overrides[&0].margins, expected);
    assert_eq!(page_margins(&f.reopened_db(), &key), expected);
    f.finish();
}

#[test]
fn trim1375_02_book_edits_from_two_windows_survive_reopen() {
    let mut f = TrimFixture::new(true);
    let b = f.sibling();
    f.app.view_trim_book_settings.spread_separate = true;
    f.app.view_trim_page_spread_separate = true;
    edit_book(&mut f.app, |m| m.left = 0.20);
    f.app
        .with_viewer_context_state(b, |app| {
            assert!(app.view_trim_book_settings.spread_separate);
            assert!(app.view_trim_page_spread_separate);
            edit_book(app, |m| m.top = 0.10);
        })
        .unwrap();
    let expected = ViewTrimMargins {
        left: 0.20,
        top: 0.10,
        ..Default::default()
    };
    assert_eq!(f.app.view_trim_book_settings.single, expected);
    let db = f.reopened_db();
    let state = db
        .load_book_preference_with_fallback(&f.book, None)
        .state_or_default();
    assert_eq!(state.book_settings.single, expected);
    assert!(state.book_settings.spread_separate);
    f.finish();
}

#[test]
fn trim1375_03_page_save_keeps_other_windows_book_edit() {
    let mut f = TrimFixture::new(true);
    let b = f.sibling();
    let key = f.app.page_path_key(0).unwrap();
    edit_book(&mut f.app, |m| m.left = 0.20);
    f.app
        .with_viewer_context_state(b, |app| edit_page(app, 0, |m| m.top = 0.10))
        .unwrap();
    let db = f.reopened_db();
    assert_eq!(
        db.load_book_preference_with_fallback(&f.book, None)
            .state_or_default()
            .book_settings
            .single
            .left,
        0.20
    );
    assert_eq!(page_margins(&db, &key).top, 0.10);
    f.finish();
}

#[test]
fn trim1375_04_removal_reaches_other_window_and_stays_removed() {
    let mut f = TrimFixture::new(true);
    edit_page(&mut f.app, 0, |m| m.left = 0.20);
    f.flush();
    let b = f.sibling();
    let key = f.app.page_path_key(0).unwrap();
    let other = f.app.page_path_key(1).unwrap();
    f.app
        .remove_view_trim_page_overrides_for_spread(0, SpreadPair::Single);
    f.app
        .with_viewer_context_state(b, |app| {
            assert!(!app.view_trim_page_overrides.contains_key(&0));
            assert!(
                !app.page_edit_snapshot
                    .as_ref()
                    .unwrap()
                    .view_trim
                    .contains_key(&key)
            );
            edit_page(app, 1, |m| m.top = 0.10);
        })
        .unwrap();
    let db = f.reopened_db();
    assert_eq!(db.get_page_override(&key), None);
    assert_eq!(page_margins(&db, &other).top, 0.10);
    f.finish();
}

#[test]
fn trim1375_05_new_fork_from_main_list_inherits_saved_trim() {
    let mut f = TrimFixture::new(true);
    let a = f.app.fork_materialized_still_context(&f.book, 0);
    let key = f.app.page_path_key(0).unwrap();
    f.app
        .with_viewer_context_state(a, |app| {
            edit_book(app, |m| m.left = 0.20);
            edit_page(app, 0, |m| m.top = 0.10);
        })
        .unwrap();
    f.app
        .close_and_retire_context(
            a,
            "trim1375_close",
            |app| app.persist_pending_view_trim_state(),
            |_| (),
        )
        .unwrap();
    let b = f.app.fork_materialized_still_context(&f.book, 0);
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(app.view_trim_book_settings.single.left, 0.20);
            assert_eq!(app.view_trim_page_overrides[&0].margins.top, 0.10);
        })
        .unwrap();
    let db = f.reopened_db();
    assert_eq!(
        db.load_book_preference_with_fallback(&f.book, None)
            .state_or_default()
            .book_settings
            .single
            .left,
        0.20
    );
    assert_eq!(page_margins(&db, &key).top, 0.10);
    f.finish();
}

#[test]
fn trim1375_06_exact_books_and_shared_page_keys_are_independent() {
    let mut f = TrimFixture::new(true);
    let book = f.book.clone();
    let other_book = book.join("other");
    let other = f
        .app
        .build_window_context_for_test(137506, |app| install_folder(app, &other_book));
    let b = f.sibling();
    let shared_item = f.app.items[0].clone();
    let search = f.app.build_window_context_for_test(137507, |app| {
        app.current_folder = None;
        app.items = vec![
            shared_item.clone(),
            GridItem::Image(other_book.join("0.jpg")),
            shared_item,
        ];
        install_rows(app);
    });
    let key = f.app.page_path_key(0).unwrap();
    edit_book(&mut f.app, |m| m.left = 0.20);
    edit_page(&mut f.app, 0, |m| m.top = 0.10);
    f.app
        .with_viewer_context_state(other, |app| {
            assert_eq!(book_state(app), ViewTrimBookState::default());
            assert!(app.view_trim_page_overrides.is_empty());
        })
        .unwrap();
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(app.view_trim_book_settings.single.left, 0.20);
            assert_eq!(app.view_trim_page_overrides.len(), 1);
        })
        .unwrap();
    f.app
        .with_viewer_context_state(search, |app| {
            assert!(app.spread_container_key_with_fallback().is_none());
            assert_eq!(book_state(app), ViewTrimBookState::default());
            assert_eq!(app.view_trim_page_overrides[&0].margins.top, 0.10);
            assert_eq!(
                app.view_trim_page_overrides[&2],
                app.view_trim_page_overrides[&0]
            );
            assert!(!app.view_trim_page_overrides.contains_key(&1));
            assert_eq!(
                app.page_edit_snapshot.as_ref().unwrap().view_trim.get(&key),
                app.view_trim_page_overrides.get(&0)
            );
        })
        .unwrap();
    let db = f.reopened_db();
    assert_eq!(page_margins(&db, &key).top, 0.10);
    assert!(
        db.get_page_override(&crate::adjustment_db::normalize_path(
            &other_book.join("0.jpg")
        ))
        .is_none()
    );
    f.finish();
}

#[test]
fn trim1375_06_nested_archive_siblings_do_not_share_fallback_book() {
    use crate::view_trim_db::ViewTrimBookLoad;
    use std::io::{Cursor, Write};

    let mut f = TrimFixture::new(true);
    let root = f.app.tmp.path().join("trim1375.zip");
    let options = zip::write::SimpleFileOptions::default();
    let mut outer = zip::ZipWriter::new(std::fs::File::create(&root).unwrap());
    outer.start_file("cover.jpg", options).unwrap();
    outer.write_all(b"parent page").unwrap();
    for name in ["a.zip", "b.zip"] {
        let mut inner = zip::ZipWriter::new(Cursor::new(Vec::new()));
        inner.start_file("0.jpg", options).unwrap();
        inner.write_all(name.as_bytes()).unwrap();
        let bytes = inner.finish().unwrap().into_inner();
        outer.start_file(name, options).unwrap();
        outer.write_all(&bytes).unwrap();
    }
    outer.finish().unwrap();
    let entries =
        crate::zip_loader::enumerate_image_entries_detailed_readonly_with_cancel(&root, None)
            .unwrap()
            .entries;
    for prefix in ["a.zip/", "b.zip/"] {
        let entry = entries
            .iter()
            .find(|entry| entry.entry_name == format!("{prefix}0.jpg"))
            .unwrap();
        assert_eq!(entry.container_ancestry.len(), 1);
        assert_eq!(entry.container_ancestry[0].navigation_prefix, prefix);
    }
    let tree = Arc::new(crate::zip_tree::ZipTree::build(root.clone(), entries));
    let install = |app: &mut App, prefix: &str| {
        let mut nav = crate::zip_tree::ZipNavState::new(tree.clone());
        if !prefix.is_empty() {
            nav.enter(prefix);
        }
        let (items, _) = nav.materialize_current(crate::settings::SortOrder::FileName);
        app.current_folder = Some(root.clone());
        app.zip_nav = Some(nav);
        app.items = items;
        install_rows(app);
    };
    install(&mut f.app, "");
    let parent_key = f.app.spread_container_key_with_fallback().unwrap();
    assert_eq!(parent_key.exact, root);
    assert!(parent_key.fallback.is_none());
    f.app.view_trim_book_preference = ViewTrimBookPreference::Manual;
    f.app.view_trim_book_settings.enabled = true;
    edit_book(&mut f.app, |m| m.left = 0.20);
    let inherited = book_state(&f.app);
    f.flush();
    let parent = f
        .app
        .build_window_context_for_test(137518, |app| install(app, ""));

    install(&mut f.app, "a.zip/");
    let a_key = f.app.spread_container_key_with_fallback().unwrap();
    let a_page = f.app.page_path_key(0).unwrap();
    assert_eq!(a_key.exact, root.join("a.zip"));
    assert_eq!(a_key.fallback.as_ref(), Some(&parent_key.exact));
    assert_eq!(book_state(&f.app), inherited);
    assert!(matches!(
        f.reopened_db()
            .load_book_preference_with_fallback(&a_key.exact, None),
        ViewTrimBookLoad::Missing
    ));

    // Make the parent's value different after A inherited it, so publishing
    // A's page-save book row to the parent or sibling is observable.
    let parent_state = f
        .app
        .with_viewer_context_state(parent, |app| {
            edit_book(app, |m| m.left = 0.30);
            book_state(app)
        })
        .unwrap();
    assert_eq!(book_state(&f.app), inherited);
    f.flush();
    let b = f
        .app
        .build_window_context_for_test(137508, |app| install(app, "b.zip/"));
    let (b_key, b_page) = f
        .app
        .with_viewer_context_state(b, |app| {
            assert_eq!(book_state(app), parent_state);
            (
                app.spread_container_key_with_fallback().unwrap(),
                app.page_path_key(0).unwrap(),
            )
        })
        .unwrap();
    assert_eq!(b_key.exact, root.join("b.zip"));
    assert_eq!(a_key.fallback, b_key.fallback);
    edit_page(&mut f.app, 0, |m| m.top = 0.10);
    assert_eq!(book_state(&f.app), inherited);
    for id in [parent, b] {
        f.app
            .with_viewer_context_state(id, |app| {
                assert_eq!(book_state(app), parent_state);
                assert!(app.view_trim_page_overrides.is_empty());
            })
            .unwrap();
    }
    let db = f.reopened_db();
    assert!(matches!(
        db.load_book_preference_with_fallback(&a_key.exact, None),
        ViewTrimBookLoad::Stored(state, _) if state == inherited
    ));
    assert_eq!(
        db.load_book_preference_with_fallback(&parent_key.exact, None)
            .state_or_default(),
        parent_state
    );
    assert!(matches!(
        db.load_book_preference_with_fallback(&b_key.exact, None),
        ViewTrimBookLoad::Missing
    ));
    assert_eq!(
        db.load_book_preference_with_fallback(&b_key.exact, b_key.fallback.as_deref())
            .state_or_default(),
        parent_state
    );
    assert_eq!(page_margins(&db, &a_page).top, 0.10);
    assert!(db.get_page_override(&b_page).is_none());
    f.finish();
}

#[test]
fn trim1375_07_reanchor_only_for_changed_visible_pages_or_book() {
    use crate::displayed_image_transform::{
        DisplayedImageTransform, DisplayedImageTransformInput, FullscreenPageLayoutKind,
        RectPixelFit, ResolvedDisplayPlacement,
    };
    let mut f = TrimFixture::new(true);
    let b = f.sibling();
    f.app
        .with_viewer_context_state(b, |app| {
            app.reading_flow = crate::settings::ReadingFlow::Vertical;
            app.fullscreen_idx = Some(2);
            app.fullscreen_page_layout
                .begin(FullscreenPageLayoutKind::Continuous);
            for idx in [2, 3] {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(0.0, idx as f32 * 10.0),
                    egui::vec2(10.0, 10.0),
                );
                let transform = DisplayedImageTransform::resolve(DisplayedImageTransformInput {
                    mirror_x: false,
                    pixel_fit: RectPixelFit::Texels,
                    page_idx: idx,
                    viewport_rect: rect,
                    source_size: rect.size(),
                    texture_size: rect.size(),
                    rotation: crate::rotation_db::Rotation::None,
                    free_rotation_rad: 0.0,
                    content_bbox: None,
                    fit_mode: crate::fullscreen_specified_scale::FullscreenFitInput::legacy(
                        crate::settings::FullscreenFitMode::Page,
                    ),
                    fit_scale_limits: Default::default(),
                    pixels_per_point: 1.0,
                    placement: ResolvedDisplayPlacement::Normal { zoom_pan: None },
                })
                .unwrap();
                app.fullscreen_page_layout.push(transform);
            }
            assert!(app.continuous_reading_active_for_idx(2));
            app.fs_vertical_scroll = 37.0;
            app.continuous_reading_scroll_transition = None;
        })
        .unwrap();
    edit_page(&mut f.app, 0, |m| m.left = 0.20);
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(app.fs_vertical_scroll, 37.0);
            assert!(app.continuous_reading_scroll_transition.is_none());
        })
        .unwrap();
    edit_page(&mut f.app, 3, |m| m.top = 0.10);
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(app.fs_vertical_scroll, 0.0);
            assert!(matches!(
                app.continuous_reading_scroll_transition,
                Some(crate::app::ContinuousReadingScrollTransition::AwaitingReanchor { .. })
            ));
            assert_eq!(
                app.fullscreen_page_layout
                    .page_indices()
                    .collect::<Vec<_>>(),
                vec![2, 3]
            );
            app.fs_vertical_scroll = 41.0;
            app.continuous_reading_scroll_transition = None;
        })
        .unwrap();
    edit_book(&mut f.app, |m| m.left = 0.12);
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(app.fs_vertical_scroll, 0.0);
            assert!(matches!(
                app.continuous_reading_scroll_transition,
                Some(crate::app::ContinuousReadingScrollTransition::AwaitingReanchor { .. })
            ));
            assert_eq!(app.fullscreen_idx, Some(2));
            app.fs_vertical_scroll = 52.0;
            app.continuous_reading_scroll_transition = None;
        })
        .unwrap();
    edit_book(&mut f.app, |m| m.left = 0.12);
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(app.fs_vertical_scroll, 52.0);
            assert!(app.continuous_reading_scroll_transition.is_none());
        })
        .unwrap();
    let db = f.reopened_db();
    assert_eq!(
        db.load_book_preference_with_fallback(&f.book, None)
            .state_or_default()
            .book_settings
            .single
            .left,
        0.12
    );
    assert_eq!(
        page_margins(&db, &f.app.page_path_key(3).unwrap()).top,
        0.10
    );
    f.finish();
}

#[test]
fn trim1375_08_receiver_pending_page_and_book_win_when_saved() {
    let mut f = TrimFixture::new(true);
    let b = f.sibling();
    f.app
        .with_viewer_context_state(b, |app| {
            app.view_trim_book_settings.single.top = 0.10;
            draft_page(app, 0, |m| m.top = 0.18);
        })
        .unwrap();
    edit_book(&mut f.app, |m| m.left = 0.20);
    edit_page(&mut f.app, 0, |m| m.left = 0.20);
    let (expected_book, expected_page) = f
        .app
        .with_viewer_context_state(b, |app| {
            assert_eq!(app.view_trim_book_settings.single.top, 0.10);
            assert_eq!(app.view_trim_book_settings.single.left, 0.0);
            assert_eq!(app.view_trim_page_overrides[&0].margins.top, 0.18);
            assert_eq!(app.view_trim_page_overrides[&0].margins.left, 0.0);
            assert!(app.view_trim_save_pending.is_pending());
            assert_eq!(
                app.view_trim_dirty_page_overrides,
                std::collections::HashSet::from([0])
            );
            app.persist_pending_view_trim_state();
            (book_state(app), app.view_trim_page_overrides[&0])
        })
        .unwrap();
    assert_eq!(book_state(&f.app), expected_book);
    assert_eq!(f.app.view_trim_page_overrides[&0], expected_page);
    let db = f.reopened_db();
    assert_eq!(
        db.load_book_preference_with_fallback(&f.book, None)
            .state_or_default(),
        expected_book
    );
    assert_eq!(
        db.get_page_override(&f.app.page_path_key(0).unwrap()),
        Some(expected_page)
    );
    f.finish();
}

#[test]
fn trim1375_transfer_peek_is_read_only_and_take_publishes() {
    let mut f = TrimFixture::new(true);
    let b = f.sibling();
    let before = book_state(&f.app);
    let a_page = f.app.page_path_key(0).unwrap();
    let b_page = f.app.page_path_key(1).unwrap();
    f.app.view_trim_book_settings.single.left = 0.20;
    draft_page(&mut f.app, 0, |m| m.top = 0.10);
    let expected_book = book_state(&f.app);
    let expected_page = f.app.view_trim_page_overrides[&0];

    let inspected = f.app.pending_view_trim_transfer(true).unwrap();
    assert_eq!(
        inspected.batch.book,
        Some((f.book.clone(), None, expected_book))
    );
    assert_eq!(inspected.batch.pages, vec![(a_page.clone(), expected_page)]);
    assert_eq!(inspected.dirty_page_indices, vec![0]);
    assert!(f.app.view_trim_save_pending.is_pending());
    assert_eq!(
        f.app.view_trim_dirty_page_overrides,
        std::collections::HashSet::from([0])
    );
    assert_eq!(book_state(&f.app), expected_book);
    assert_eq!(f.app.view_trim_page_overrides[&0], expected_page);
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(book_state(app), before);
            assert!(app.view_trim_page_overrides.is_empty());
            assert!(!app.view_trim_save_pending.is_pending());
            assert!(app.view_trim_dirty_page_overrides.is_empty());
        })
        .unwrap();

    let taken = f.app.take_pending_view_trim_transfer().unwrap();
    assert_eq!(taken.batch, inspected.batch);
    assert_eq!(taken.dirty_page_indices, inspected.dirty_page_indices);
    assert!(!f.app.view_trim_save_pending.is_pending());
    assert!(f.app.view_trim_dirty_page_overrides.is_empty());
    f.app
        .with_viewer_context_state(b, |app| {
            assert_eq!(book_state(app), expected_book);
            assert_eq!(app.view_trim_page_overrides.get(&0), Some(&expected_page));
            assert_eq!(
                app.page_edit_snapshot
                    .as_ref()
                    .unwrap()
                    .view_trim
                    .get(&a_page),
                Some(&expected_page)
            );
            assert!(!app.view_trim_save_pending.is_pending());
            assert!(app.view_trim_dirty_page_overrides.is_empty());
        })
        .unwrap();

    f.service
        .save_view_trim(taken.batch)
        .recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|error| {
            panic!(
                "trim1375 transfer save did not complete: {error}; pending={}, dirty={:?}",
                f.app.view_trim_save_pending.is_pending(),
                f.app.view_trim_dirty_page_overrides
            )
        })
        .unwrap();
    f.flush();
    f.app
        .with_viewer_context_state(b, |app| edit_page(app, 1, |m| m.bottom = 0.12))
        .unwrap();
    let db = f.reopened_db();
    assert_eq!(
        db.load_book_preference_with_fallback(&f.book, None)
            .state_or_default(),
        expected_book
    );
    assert_eq!(db.get_page_override(&a_page), Some(expected_page));
    assert_eq!(page_margins(&db, &b_page).bottom, 0.12);
    f.finish();
}

#[test]
fn trim1375_11_manual_disabled_panel_open_close_does_not_save() {
    let mut f = TrimFixture::new(false);
    let b = f.sibling();
    let before = book_state(&f.app);
    assert!(!before.book_settings.enabled);
    f.app.apply_view_trim_mode_toggle(true);
    assert!(f.app.view_trim_mode);
    {
        let app = &mut *f.app;
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(460.0, 680.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(|ui| {
                let ctx = ui.ctx().clone();
                app.draw_view_trim_controls(ui, &ctx, 0, SpreadPair::Single, 420.0, 650.0);
            });
        harness.run();
    }
    assert!(f.app.view_trim_book_settings.enabled);
    assert!(!f.app.view_trim_save_pending.is_pending());
    f.app.apply_view_trim_mode_toggle(false);
    f.app.persist_pending_view_trim_state();
    f.app
        .with_viewer_context_state(b, |app| assert_eq!(book_state(app), before))
        .unwrap();
    assert_eq!(
        f.reopened_db()
            .load_book_preference_with_fallback(&f.book, None)
            .state_or_default(),
        before
    );
    f.finish();
}
