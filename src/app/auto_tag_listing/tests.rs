use super::*;
use crate::auto_tags::{
    AutoTagDisplaySettings, AutoTagDisplayStartup, AutoTagRatings, AutoTagReadPolicy,
};
use std::collections::{BTreeSet, HashMap};

fn install(app: &mut App, items: Vec<GridItem>) {
    let len = items.len();
    app.install_new_items(items, vec![Some((17, 23)); len]);
    app.visible_indices = (0..len).collect();
    app.rating_cache = (0..len).map(|idx| (idx, 0)).collect();
    app.auto_tag_dictionary = Some(Box::new(AutoTagDisplayStartup::Ready {
        display: AutoTagDisplaySettings::new(
            AutoTagReadPolicy::from_settings(&app.settings),
            Arc::new(
                crate::tag_dictionary::TagDictionary::from_json(
                    br#"{"format":1,"vocab":"fixture","entries":{}}"#,
                    None,
                    0,
                )
                .unwrap(),
            ),
            app.settings.auto_tag_name_mode,
        ),
        warning: None,
    }));
    for idx in 0..len {
        if let Some(key) = app.auto_tag_listing_key(idx) {
            app.tags_cache.insert(key, Vec::new());
        }
    }
    app.main_auto_tag_listing.seen_writes =
        crate::auto_tags::AUTO_TAG_WRITES.sample().completed_writes;
}

fn row(bucket: usize, tags: &[&str]) -> ListingRow {
    let mut scores = [0.0; 4];
    scores[bucket - 1] = 0.9;
    ListingRow {
        ratings: AutoTagRatings {
            general: scores[0],
            sensitive: scores[1],
            questionable: scores[2],
            explicit: scores[3],
        },
        tags: tags.iter().map(|tag| (*tag).to_string()).collect(),
    }
}

fn rows(app: &App, values: Vec<Option<ListingRow>>) -> HashMap<String, Option<ListingRow>> {
    values
        .into_iter()
        .enumerate()
        .filter_map(|(idx, value)| app.auto_tag_listing_key(idx).map(|key| (key, value)))
        .collect()
}

fn seed(app: &mut App, values: Vec<Option<ListingRow>>) {
    let stamp = app.auto_tag_listing_stamp(0);
    let rows = rows(app, values);
    app.main_auto_tag_listing.reader.seed_for_test(stamp, rows);
}

fn images(app: &mut App, root: &Path, count: usize) {
    app.current_folder = Some(root.to_path_buf());
    install(
        app,
        (0..count)
            .map(|idx| GridItem::Image(root.join(format!("{idx}.png"))))
            .collect(),
    );
}

#[test]
fn listing_keys_are_bounded_and_reused_across_scroll_repaint_and_refresh() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    let count = KEYS_PER_FRAME * 2 + 1;
    images(app, &root, count);
    let ctx = egui::Context::default();
    for frame in 1..=2 {
        app.poll_main_auto_tag_listing(&ctx);
        assert!(app.main_auto_tag_listing.reader.requested_stamp().is_none());
        let ListingKeys::Preparing {
            next_item, keys, ..
        } = &app.main_auto_tag_listing.keys
        else {
            panic!("large listings must prepare keys over multiple frames");
        };
        assert_eq!(*next_item, KEYS_PER_FRAME * frame);
        assert_eq!(keys.len(), *next_item);
    }
    app.poll_main_auto_tag_listing(&ctx);
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("the final bounded batch must finish preparation");
    };
    let original = Arc::clone(keys);
    assert_eq!(original.len(), count);
    assert_eq!(original[0], app.auto_tag_listing_key(0).unwrap());
    assert_eq!(
        original[count - 1],
        app.auto_tag_listing_key(count - 1).unwrap()
    );
    assert_eq!(
        app.main_auto_tag_listing.reader.requested_stamp(),
        Some(app.auto_tag_listing_stamp(0))
    );
    for offset in [28.0, 56.0, 112.0] {
        app.grid_scroll.set_position(offset);
        ctx.request_repaint();
        app.poll_main_auto_tag_listing(&ctx);
        let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
            panic!("scroll and repaint must retain prepared keys");
        };
        assert!(Arc::ptr_eq(&original, keys));
    }
    let stamp = app.auto_tag_listing_stamp(0);
    let old = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    app.main_auto_tag_listing.refresh = Refresh::Queued {
        since: Instant::now() - REFRESH_DELAY,
        changes: 1,
    };
    app.poll_main_auto_tag_listing(&ctx);
    assert!(
        old.send(Ok(HashMap::new())).is_err(),
        "refresh was submitted"
    );
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("a DB refresh must reuse the listing's immutable keys");
    };
    assert!(Arc::ptr_eq(&original, keys));
}

#[test]
fn listing_keys_continue_same_generation_appends_during_preparation() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, KEYS_PER_FRAME + 3);
    let generation = app.items_generation;
    let ctx = egui::Context::default();
    app.poll_main_auto_tag_listing(&ctx);
    app.items.push(GridItem::Image(root.join("appended.png")));
    app.image_metas.push(None);
    app.thumbnails.push(ThumbnailState::Pending);
    app.poll_main_auto_tag_listing(&ctx);
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("same-generation append must retain the prepared prefix");
    };
    assert_eq!(keys.len(), KEYS_PER_FRAME + 4);
    assert_eq!(
        keys.last(),
        app.auto_tag_listing_key(app.items.len() - 1).as_ref()
    );
    assert_eq!(app.items_generation, generation);
    assert_eq!(
        app.main_auto_tag_listing.reader.requested_stamp(),
        Some(app.auto_tag_listing_stamp(0))
    );
}

#[test]
fn listing_keys_discard_preparation_when_the_listing_is_replaced() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, KEYS_PER_FRAME + 1);
    let previous_generation = app.items_generation;
    let ctx = egui::Context::default();
    app.poll_main_auto_tag_listing(&ctx);
    images(app, &root.join("replacement"), 2);
    assert_ne!(app.items_generation, previous_generation);
    app.poll_main_auto_tag_listing(&ctx);
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("replacement listing must prepare its own keys");
    };
    assert_eq!(
        keys.as_slice(),
        &[
            app.auto_tag_listing_key(0).unwrap(),
            app.auto_tag_listing_key(1).unwrap()
        ]
    );
}

#[test]
fn content_category_kind_rules_use_book_and_folder_covers_and_keep_structural_rows() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.auto_fullscreen_image_folders = true;
    install(
        app,
        vec![
            GridItem::Image(root.join("unknown.png")),
            GridItem::ZipFile(root.join("unknown.zip")),
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("cover")),
            GridItem::Video(root.join("video.mp4")),
            GridItem::Audio(root.join("audio.mp3")),
            GridItem::Image(root.join("judged.png")),
            GridItem::ZipFile(root.join("judged.zip")),
            GridItem::PdfFile(root.join("judged.pdf")),
            GridItem::ConvertibleArchive {
                path: root.join("judged.rar"),
                format: crate::archive_converter::ArchiveFormat::Rar,
            },
            GridItem::Stack {
                key: "stack".into(),
                representative: root.join("cover.png"),
                count: 2,
            },
        ],
    );
    app.settings.content_category_filter = [false, false, false, false, true];
    // Nothing has arrived yet; pending never means unclassified.
    assert!((0..app.items.len()).all(|idx| app.passes_content_category_filter(idx)));
    seed(
        app,
        vec![
            None,
            None,
            None,
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
            Some(row(1, &[])),
            Some(row(4, &[])),
            None,
        ],
    );
    let passes: Vec<_> = (0..app.items.len())
        .filter(|idx| app.passes_content_category_filter(*idx))
        .collect();
    assert_eq!(passes, [2, 3, 6, 7, 9, 10]);
    app.settings.content_category_filter = [true, false, false, false, false];
    let passes: Vec<_> = (0..app.items.len())
        .filter(|idx| app.passes_content_category_filter(*idx))
        .collect();
    assert_eq!(passes, [0, 1, 2, 4, 5, 10]);
}

#[test]
fn content_category_ordinary_folder_cover_follows_effective_book_setting() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("books"));
    install(
        app,
        vec![
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("without-record")),
        ],
    );
    seed(app, vec![Some(row(4, &[])), None]);
    app.settings.content_category_filter = [true, true, true, true, false];
    // Reuse the same adopted record: changing the setting must not delete it.
    for (image_folders, zip_pdf, detached, enabled) in [
        (false, true, false, false),
        (true, true, false, true),
        (false, true, false, false),
        (true, false, false, false),
        (true, false, true, true),
    ] {
        app.settings.auto_fullscreen_image_folders = image_folders;
        app.settings.auto_fullscreen_zip_pdf = zip_pdf;
        app.settings.detached_viewer_open_images_in_window = detached;
        assert_eq!(
            app.settings.auto_fullscreen_image_folders_enabled(),
            enabled
        );
        assert_eq!(app.passes_content_category_filter(0), !enabled);
        assert!(app.passes_content_category_filter(1));
        assert_eq!(
            app.facet_content_category_counts(),
            if enabled { [0, 0, 0, 0, 1] } else { [0; 5] }
        );
        app.rebuild_visible_indices();
        let expected = if enabled { vec![1] } else { vec![0, 1] };
        assert_eq!(app.visible_indices, expected);
        assert_eq!(app.facet_candidate_indices(FacetField::Ext), expected);
    }
}

#[test]
fn content_category_preferences_commit_rebuilds_rating_view_for_effective_book_setting() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("books"));
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.detached_viewer_open_images_in_window = false;
    install(
        app,
        vec![
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("without-record")),
            GridItem::Image(root.join("image.png")),
        ],
    );
    app.items_are_rating_view = true;
    app.rating_view_stars = 3;
    app.rating_cache = (0..3).map(|idx| (idx, 3)).collect();
    seed(app, vec![Some(row(4, &[])), None, Some(row(1, &[]))]);
    app.settings.content_category_filter = [true, true, true, true, false];
    let stamp = app.main_auto_tag_listing.reader.requested_stamp();
    assert_eq!(app.visible_indices, [0, 1, 2]);
    // Drive the same commit boundary as Preferences OK, without a manual rebuild.
    // Also change each prerequisite while leaving the image-folder checkbox on.
    for (image_folders, zip_pdf, detached, enabled) in [
        (true, true, false, true),
        (false, true, false, false),
        (true, true, false, true),
        (true, false, false, false),
        (true, false, true, true),
        (true, false, false, false),
    ] {
        let mut edited = (*app.settings).clone();
        edited.auto_fullscreen_image_folders = image_folders;
        edited.auto_fullscreen_zip_pdf = zip_pdf;
        edited.detached_viewer_open_images_in_window = detached;
        app.install_preferences_settings(edited);
        assert_eq!(
            app.settings.auto_fullscreen_image_folders_enabled(),
            enabled
        );
        assert_eq!(
            app.visible_indices,
            if enabled { vec![1, 2] } else { vec![0, 1, 2] }
        );
        assert_eq!(app.main_auto_tag_listing.reader.requested_stamp(), stamp);
        assert!(app.items_are_rating_view);
    }
}

#[test]
fn content_category_preferences_commit_rebuilds_rating_view_for_books_root_change() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let shelf_a = root.join("shelf-a");
    let shelf_b = root.join("shelf-b");
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("other-shelf"));
    app.settings.auto_fullscreen_image_folders = false;
    install(
        app,
        vec![
            GridItem::Folder(shelf_a.join("book-a")),
            GridItem::Folder(shelf_b.join("book-b")),
            GridItem::Folder(root.join("without-record")),
        ],
    );
    app.items_are_rating_view = true;
    app.rating_view_stars = 3;
    app.rating_cache = (0..3).map(|idx| (idx, 3)).collect();
    seed(app, vec![Some(row(4, &[])), Some(row(4, &[])), None]);
    app.settings.content_category_filter = [true, true, true, true, false];
    let stamp = app.main_auto_tag_listing.reader.requested_stamp();
    for (books_root, expected) in [
        (shelf_a.clone(), vec![1, 2]),
        (shelf_b, vec![0, 2]),
        (root.join("other-shelf"), vec![0, 1, 2]),
        (shelf_a, vec![1, 2]),
    ] {
        let mut edited = (*app.settings).clone();
        edited.book_root = Some(books_root);
        app.install_preferences_settings(edited);
        assert_eq!(app.visible_indices, expected);
        assert_eq!(app.main_auto_tag_listing.reader.requested_stamp(), stamp);
        assert!(app.items_are_rating_view);
    }
}

#[test]
fn content_category_first_setup_changes_rebuild_the_listing() {
    use egui_kittest::kittest::Queryable;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.join("books"));
    app.settings.auto_fullscreen_image_folders = false;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.detached_viewer_open_images_in_window = false;
    app.settings.first_setup_completed = false;
    install(app, vec![GridItem::Folder(root.join("ordinary"))]);
    seed(app, vec![Some(row(4, &[]))]);
    app.settings.content_category_filter = [true, true, true, true, false];
    let mut edited = (*app.settings).clone();
    edited.auto_fullscreen_image_folders = true;
    app.install_preferences_settings(edited);
    assert!(app.visible_indices.is_empty());
    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1093.0, 800.0))
        .build_ui_state(
            |ui, env| {
                env.show_first_setup_dialog(ui.ctx());
            },
            env,
        );
    harness.run();
    harness.get_by_label("本はページ一覧を表示して開く").click();
    harness.run();
    assert_eq!(harness.state().visible_indices, [0]);
    harness.get_by_label("本はページを表示して開く").click();
    harness.run();
    assert!(harness.state().visible_indices.is_empty());
    assert!(!harness.state().settings.first_setup_completed);
}

#[test]
fn content_category_compiled_book_cover_applies_with_image_folder_setting_off() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.book_root = Some(root.clone());
    app.settings.auto_fullscreen_image_folders = false;
    install(
        app,
        vec![
            GridItem::Folder(root.join("book")),
            GridItem::Folder(root.join("book").join("ordinary")),
            GridItem::Folder(root.join("without-record")),
        ],
    );
    seed(app, vec![Some(row(4, &[])), Some(row(4, &[])), None]);
    app.settings.content_category_filter = [true, true, true, true, false];
    assert!(!app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(1));
    assert!(app.passes_content_category_filter(2));
    assert_eq!(app.facet_content_category_counts(), [0, 0, 0, 0, 1]);
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [1, 2]);
}

#[test]
fn content_category_books_root_is_lazy_and_resolved_once_per_item_pass() {
    use crate::app::main_drop::take_books_root_resolutions_for_test;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    let count = 4;
    install(
        app,
        (0..count)
            .map(|idx| GridItem::Folder(root.join(format!("folder-{idx}"))))
            .collect(),
    );
    seed(app, vec![Some(row(4, &[])); count]);
    app.settings.content_category_filter = [true, true, true, true, false];
    app.settings.auto_fullscreen_zip_pdf = true;
    for book_root in [None, Some(root.join("books"))] {
        app.settings.book_root = book_root;
        for enabled in [false, true] {
            app.settings.auto_fullscreen_image_folders = enabled;
            let expected_resolutions = usize::from(!enabled);
            take_books_root_resolutions_for_test();
            app.rebuild_visible_indices();
            assert_eq!(take_books_root_resolutions_for_test(), expected_resolutions);
            assert_eq!(app.visible_indices.len(), if enabled { 0 } else { count });

            take_books_root_resolutions_for_test();
            assert_eq!(
                app.facet_content_category_counts(),
                if enabled { [0, 0, 0, 0, count] } else { [0; 5] }
            );
            assert_eq!(take_books_root_resolutions_for_test(), expected_resolutions);

            take_books_root_resolutions_for_test();
            let candidates = app.facet_candidate_indices(FacetField::Ext);
            assert_eq!(take_books_root_resolutions_for_test(), expected_resolutions);
            assert_eq!(candidates.len(), if enabled { 0 } else { count });
        }
    }
}

#[test]
fn content_category_books_root_is_not_resolved_without_an_examined_folder_record() {
    use crate::app::main_drop::take_books_root_resolutions_for_test;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.auto_fullscreen_image_folders = false;
    install(
        app,
        vec![
            GridItem::Folder(root.join("without-record")),
            GridItem::Image(root.join("image.png")),
        ],
    );
    app.settings.content_category_filter = [true, true, true, true, false];
    // Neither a pending table nor confirmed missing folder records need the root.
    for confirmed in [false, true] {
        if confirmed {
            seed(app, vec![None, Some(row(4, &[]))]);
        }
        take_books_root_resolutions_for_test();
        app.rebuild_visible_indices();
        app.facet_content_category_counts();
        app.facet_candidate_indices(FacetField::Ext);
        app.content_category_color_candidates_for_test();
        assert_eq!(take_books_root_resolutions_for_test(), 0);
    }
    // An earlier predicate can exclude a record before category classification.
    seed(app, vec![Some(row(4, &[])), Some(row(4, &[]))]);
    app.search_filter = Some([1].into_iter().collect());
    take_books_root_resolutions_for_test();
    app.rebuild_visible_indices();
    app.facet_content_category_counts();
    app.facet_candidate_indices(FacetField::Ext);
    app.content_category_color_candidates_for_test();
    assert_eq!(take_books_root_resolutions_for_test(), 0);
}

#[test]
fn automatic_facet_any_all_untagged_pending_and_own_counts_share_one_tag_branch() {
    use crate::settings::FacetTagMode;
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 4);
    for idx in [0, 1] {
        let key = app.auto_tag_listing_key(idx).unwrap();
        app.tags_cache.insert(key, vec!["manual".into()]);
    }
    seed(
        app,
        vec![Some(row(1, &["sky"])), None, Some(row(4, &["sky"])), None],
    );
    app.settings.facet_filter.tags = BTreeSet::from(["manual".into()]);
    app.settings.facet_filter.auto_tags = BTreeSet::from(["sky".into()]);
    for (mode, expected) in [
        (FacetTagMode::Any, vec![0, 1, 2]),
        (FacetTagMode::All, vec![0]),
    ] {
        app.settings.facet_filter.tag_mode = mode;
        app.rebuild_visible_indices();
        assert_eq!(app.visible_indices, expected);
        assert_eq!(app.facet_candidate_indices(FacetField::Ext), expected);
        assert_eq!(app.content_category_color_candidates_for_test(), expected);
        assert_eq!(app.facet_candidate_indices(FacetField::Tags), [0, 1, 2, 3]);
        assert_eq!(
            app.facet_auto_tag_counts(),
            BTreeMap::from([("sky".into(), 2)])
        );
    }
    app.settings.content_category_filter = [true, true, true, true, false];
    app.auto_tag_listing_filter_changed();
    assert_eq!(
        app.facet_auto_tag_counts(),
        BTreeMap::from([("sky".into(), 1)])
    );
    app.settings.content_category_filter = [true; 5];
    app.settings.facet_filter.tags.clear();
    app.settings.facet_filter.auto_tags.clear();
    app.settings.facet_filter.include_untagged = true;
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices,
        [2, 3],
        "AI tags do not change manual untagged membership"
    );

    app.settings.facet_filter.include_untagged = false;
    app.settings.facet_filter.auto_tags.insert("sky".into());
    app.main_auto_tag_listing.reader.clear();
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices,
        [0, 1, 2, 3],
        "AI-only pending selection is ignored"
    );
    app.settings.facet_filter.tags.insert("manual".into());
    app.rebuild_visible_indices();
    assert_eq!(
        app.visible_indices,
        [0, 1],
        "manual All selection still applies while AI is pending"
    );
}

#[test]
fn content_category_and_ai_tags_skip_all_book_interiors_but_keep_physical_listing() {
    use book_materialization::{BookScope, ProjectionRecipe};
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    app.settings.content_category_filter = [false; 5];
    app.settings.facet_filter.auto_tags.insert("sky".into());
    for recipe in [
        ProjectionRecipe::Book(BookScope::Document(root.join("book.pdf"))),
        ProjectionRecipe::Book(BookScope::Archive {
            logical_root: root.join("book.zip"),
            prefix: vec![],
        }),
        ProjectionRecipe::Book(BookScope::ImageFolder(root.clone())),
        ProjectionRecipe::Book(BookScope::CompiledFolder(root.clone())),
    ] {
        app.projection_recipe = recipe;
        let before = app.main_auto_tag_listing.reader.requested_stamp();
        app.poll_main_auto_tag_listing(&egui::Context::default());
        assert_eq!(app.main_auto_tag_listing.reader.requested_stamp(), before);
        assert!(app.passes_content_category_filter(0));
        assert!(app.passes_facet_filter(0, None));
        assert!(app.facet_auto_tag_counts().is_empty());
        assert!(!app.auto_tag_listing_available());
        assert_eq!(app.facet_content_category_counts(), [0; 5]);
    }
    app.projection_recipe = ProjectionRecipe::OrdinaryList;
    assert!(app.auto_tag_listing_available());
    assert!(!app.passes_content_category_filter(0));
    assert!(!app.passes_facet_filter(0, None));
}

#[test]
fn content_category_counts_exclude_own_filter_but_keep_other_candidates() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 6);
    seed(
        app,
        vec![
            None,
            Some(row(1, &[])),
            Some(row(2, &[])),
            Some(row(3, &[])),
            Some(row(4, &[])),
            Some(row(4, &[])),
        ],
    );
    app.settings.content_category_filter = [false, true, false, false, false];
    assert_eq!(app.facet_content_category_counts(), [1, 1, 1, 1, 2]);
    app.rebuild_visible_indices();
    assert_eq!(app.visible_indices, [1]);
    assert_eq!(app.facet_candidate_indices(FacetField::Ext), [1]);

    app.search_filter = Some(vec![0, 1, 3, 4].into_iter().collect());
    app.settings.rating_filter = [false, false, true, false, false, false];
    app.rating_cache.insert(0, 2);
    app.rating_cache.insert(1, 2);
    app.rating_cache.insert(3, 2);
    app.rating_cache.insert(4, 1);
    assert_eq!(app.facet_content_category_counts(), [1, 1, 0, 1, 0]);
    app.settings.facet_filter.exts.insert("png".into());
    assert_eq!(app.facet_content_category_counts(), [1, 1, 0, 1, 0]);
    app.settings.facet_filter.exts = BTreeSet::from(["jpg".into()]);
    assert_eq!(app.facet_content_category_counts(), [0; 5]);
}

#[test]
fn content_category_counts_do_not_misclassify_pending_or_structural_rows() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.auto_fullscreen_image_folders = true;
    install(
        app,
        vec![
            GridItem::Image(root.join("pending.png")),
            GridItem::Image(root.join("unknown.png")),
            GridItem::Folder(root.join("ordinary")),
            GridItem::Folder(root.join("cover")),
            GridItem::Video(root.join("video.mp4")),
            GridItem::Audio(root.join("audio.mp3")),
            GridItem::ZipFile(root.join("cover.zip")),
        ],
    );
    assert_eq!(app.facet_content_category_counts(), [0; 5]);
    // A partial table must not turn an as-yet-unread image into unclassified.
    let pending_key = app.auto_tag_listing_key(0).unwrap();
    let mut values = rows(
        app,
        vec![
            None,
            None,
            None,
            Some(row(2, &[])),
            Some(row(4, &[])),
            None,
            Some(row(3, &[])),
        ],
    );
    values.remove(&pending_key);
    let stamp = app.auto_tag_listing_stamp(0);
    app.main_auto_tag_listing
        .reader
        .seed_for_test(stamp, values);
    app.settings.content_category_filter = [false; 5];
    assert_eq!(app.facet_content_category_counts(), [3, 0, 1, 1, 0]);
    assert!(app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(2));
}

#[test]
fn adopted_unchanged_listing_preserves_unselected_navigation_and_pending_scroll() {
    for page in [None, Some(6)] {
        for request in 0..4 {
            let mut env = crate::app::setup_app_for_test();
            let root = env.tmp.path().to_path_buf();
            let app = &mut env.app;
            images(app, &root, 8);
            seed(app, vec![Some(row(1, &["sky"])); 8]);
            app.rebuild_visible_indices();
            assert_eq!(
                app.facet_auto_tag_counts(),
                BTreeMap::from([("sky".into(), 8)])
            );
            app.selected = None;
            app.fullscreen_idx = page;
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.grid_click_selection_anchor =
                Some(GridClickSelectionAnchor::new(2, app.items_generation));
            app.checked = [0, 2].into_iter().collect();
            app.grid_scroll.set_position(56.0);
            app.grid_scroll.set_reveal_requested(false);
            app.grid_scroll.set_row_anchor(Some(3));
            match request {
                0 => {
                    app.grid_scroll.take_request();
                }
                1 => {}
                2 => app.grid_scroll.set_reveal_requested(true),
                3 => app.grid_scroll.request_edge(GridScrollIntent::Bottom),
                _ => unreachable!(),
            }
            let scroll = app.grid_scroll.clone();
            let grid = app.current_grid_order().to_vec();
            let reader = app.current_reader_order().to_vec();
            let stamp = app.auto_tag_listing_stamp(0);
            let values = rows(app, vec![Some(row(1, &["forest"])); 8]);
            let reply = app
                .main_auto_tag_listing
                .reader
                .controlled_request_for_test(stamp);
            reply.send(Ok(values)).unwrap();

            app.poll_main_auto_tag_listing(&egui::Context::default());

            assert_eq!(app.selected, None, "page={page:?} request={request}");
            assert_eq!(app.fullscreen_idx, page);
            assert_eq!(app.current_grid_order(), grid);
            assert_eq!(app.current_reader_order(), reader);
            assert_eq!(app.grid_scroll, scroll, "page={page:?} request={request}");
            assert_eq!(
                app.grid_click_selection_anchor
                    .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
                Some(2)
            );
            assert_eq!(
                app.checked.iter().copied().collect::<BTreeSet<_>>(),
                BTreeSet::from([0, 2])
            );
            assert!(app.main_auto_tag_listing.facet_counts.is_none());
            assert_eq!(
                app.facet_auto_tag_counts(),
                BTreeMap::from([("forest".into(), 8)])
            );
            assert_eq!(app.items_generation, stamp.generation);
        }
    }
}

#[test]
fn adopted_listing_color_followup_preserves_unselected_navigation() {
    for page in [None, Some(6)] {
        for hide_other in [false, true] {
            let mut env = crate::app::setup_app_for_test();
            let root = env.tmp.path().to_path_buf();
            let app = &mut env.app;
            images(app, &root, 8);
            seed(app, vec![Some(row(1, &["sky"])); 8]);
            let rgb = [64, 128, 255];
            let palette = crate::color_search::extract_palette_from_rgb_samples(&[rgb]);
            app.color_filter.set_query_rgb(rgb);
            app.color_filter.enabled = true;
            // Image keys use perf_key, and install() supplied these metadata values.
            for item in &app.items {
                app.color_filter.palettes.insert(
                    item.perf_key(),
                    crate::color_search::PaletteEntry {
                        mtime: 17,
                        file_size: 23,
                        palette: palette.clone(),
                    },
                );
            }
            let scope = app.color_current_scope_signature().unwrap();
            app.color_filter.applied_scope_signature = Some(scope);
            app.rebuild_visible_indices();
            app.selected = None;
            app.fullscreen_idx = page;
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.grid_click_selection_anchor =
                Some(GridClickSelectionAnchor::new(2, app.items_generation));
            app.grid_scroll.set_position(56.0);
            app.grid_scroll.set_reveal_requested(false);
            let scroll = app.grid_scroll.clone();
            let stamp = app.auto_tag_listing_stamp(0);
            let values = rows(app, vec![Some(row(1, &["forest"])); 8]);
            let reply = app
                .main_auto_tag_listing
                .reader
                .controlled_request_for_test(stamp);
            reply.send(Ok(values)).unwrap();
            let ctx = egui::Context::default();
            app.poll_main_auto_tag_listing(&ctx);
            assert_eq!(
                app.color_filter_scope_refresh_pending,
                Some(VisibleSelectionPolicy::MetadataPublication)
            );
            assert_eq!(app.current_grid_order(), (0..8).collect::<Vec<_>>());
            assert_eq!(app.selected, None);
            assert_eq!(app.grid_scroll, scroll);
            if hide_other {
                app.color_filter.palettes.insert(
                    app.items[4].perf_key(),
                    crate::color_search::PaletteEntry {
                        mtime: 17,
                        file_size: 23,
                        palette: crate::color_search::extract_palette_from_rgb_samples(&[[
                            255, 0, 0,
                        ]]),
                    },
                );
            }

            // Consume the queued reconciliation through the real fresh-palette path.
            app.poll_color_scan(&ctx);

            assert!(app.color_filter_scope_refresh_pending.is_none());
            assert!(app.color_filter.pending.is_none());
            assert_eq!(app.color_filter.applied_scope_signature, Some(scope));
            assert_eq!(
                app.current_grid_order(),
                (0..8)
                    .filter(|&idx| !hide_other || idx != 4)
                    .collect::<Vec<_>>()
            );
            assert_eq!(app.selected, None);
            assert_eq!(app.fullscreen_idx, page);
            assert_eq!(app.grid_scroll, scroll);
            assert_eq!(
                app.grid_click_selection_anchor
                    .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
                Some(2)
            );
        }
    }
}

#[test]
fn adopted_changed_listing_reconciles_removed_cursor_and_requests_reveal() {
    for selected in [None, Some(4)] {
        for page in [None, Some(6)] {
            let mut env = crate::app::setup_app_for_test();
            let root = env.tmp.path().to_path_buf();
            let app = &mut env.app;
            images(app, &root, 8);
            app.settings.content_category_filter = [false, true, false, false, false];
            app.rebuild_visible_indices();
            app.selected = selected;
            app.fullscreen_idx = page;
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.grid_click_selection_anchor =
                Some(GridClickSelectionAnchor::new(2, app.items_generation));
            app.checked = [0, 4].into_iter().collect();
            app.grid_scroll.set_position(56.0);
            app.grid_scroll.set_reveal_requested(false);
            let scroll = app.grid_scroll.clone();
            let stamp = app.auto_tag_listing_stamp(0);
            let values = rows(
                app,
                (0..8)
                    .map(|idx| Some(row(if idx == 4 { 2 } else { 1 }, &[])))
                    .collect(),
            );
            let reply = app
                .main_auto_tag_listing
                .reader
                .controlled_request_for_test(stamp);
            reply.send(Ok(values)).unwrap();

            app.poll_main_auto_tag_listing(&egui::Context::default());

            assert_eq!(app.current_grid_order(), [0, 1, 2, 3, 5, 6, 7]);
            assert_eq!(app.current_reader_order(), [0, 1, 2, 3, 5, 6, 7]);
            assert_eq!(app.selected, selected.map(|_| 5));
            assert_eq!(app.fullscreen_idx, page);
            assert_eq!(
                app.grid_click_selection_anchor
                    .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
                Some(if selected.is_some() { 5 } else { 2 })
            );
            assert_eq!(app.checked.iter().copied().collect::<Vec<_>>(), [0]);
            assert_eq!(app.grid_scroll.offset(), 56.0);
            assert_eq!(app.grid_scroll.reveal_requested(), selected.is_some());
            if selected.is_none() {
                assert_eq!(app.grid_scroll, scroll);
            }
            assert_eq!(app.items_generation, stamp.generation);
        }
    }
}

#[test]
fn adopted_listing_preserves_surviving_selection_reader_and_row_scroll() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 8);
    app.settings.content_category_filter = [false, true, false, false, false];
    app.rebuild_visible_indices();
    app.selected = Some(4);
    app.fullscreen_idx = Some(6);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.grid_click_selection_anchor = Some(GridClickSelectionAnchor::new(2, app.items_generation));
    app.checked = [0, 2].into_iter().collect();
    app.grid_scroll.set_position(56.0);
    app.grid_scroll.set_reveal_requested(false);
    let stamp = app.auto_tag_listing_stamp(0);
    let values = rows(
        app,
        (0..8).map(|idx| (idx != 0).then(|| row(1, &[]))).collect(),
    );
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    reply.send(Ok(values)).unwrap();
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert_eq!(app.visible_indices, [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(app.current_reader_order(), [1, 2, 3, 4, 5, 6, 7]);
    assert_eq!(app.selected, Some(4));
    assert_eq!(app.fullscreen_idx, Some(6));
    assert_eq!(
        app.grid_click_selection_anchor
            .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
        Some(2)
    );
    assert_eq!(app.checked.iter().copied().collect::<Vec<_>>(), [2]);
    assert_eq!(app.grid_scroll.offset(), 56.0);
    assert!(!app.grid_scroll.reveal_requested());
    assert_eq!(app.grid_scroll.offset() % 28.0, 0.0);
    assert_eq!(app.items_generation, stamp.generation);
}

#[test]
fn listing_growth_requeries_without_flashing_confirmed_missing_rows() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    app.settings.content_category_filter = [false, true, true, true, true];
    let old_stamp = app.auto_tag_listing_stamp(0);
    let previous_keys = app
        .prepare_main_auto_tag_listing_keys(&egui::Context::default(), old_stamp)
        .unwrap();
    let old = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(old_stamp);
    app.items.push(GridItem::Image(root.join("added.png")));
    app.image_metas.push(None);
    app.thumbnails.push(ThumbnailState::Pending);
    assert!(!app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(1));
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(old.send(Ok(HashMap::new())).is_err());
    let ListingKeys::Ready { keys, .. } = &app.main_auto_tag_listing.keys else {
        panic!("growth must replace the completed key cache");
    };
    assert_eq!(keys.len(), 2);
    assert!(!Arc::ptr_eq(&previous_keys, keys));
    assert_eq!(app.items_generation, old_stamp.generation);
    assert_eq!(
        app.main_auto_tag_listing
            .reader
            .requested_stamp()
            .unwrap()
            .items_len,
        2
    );
    assert!(!app.passes_content_category_filter(0));
    assert!(app.passes_content_category_filter(1));
}

#[test]
fn automatic_notifications_coalesce_and_store_and_write_publications_refresh_main() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    let stamp = app.auto_tag_listing_stamp(0);
    let key = app.auto_tag_listing_key(0).unwrap();
    let old = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    app.on_auto_tags_changed(&key);
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(matches!(
        app.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
    // No sleeps: advance just the batching clock, then confirm the old read
    // lost its receiver even though the listing generation did not change.
    app.main_auto_tag_listing.refresh = Refresh::Queued {
        since: Instant::now() - REFRESH_DELAY,
        changes: 1,
    };
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(old.send(Ok(HashMap::new())).is_err());
    assert_eq!(app.items_generation, stamp.generation);

    let descriptor = crate::rename_key_migration::STORES
        .iter()
        .find(|store| store.table == "auto_tag_items")
        .unwrap();
    let mut effects = crate::rename_key_migration::StoreMutationEffects::default();
    effects.record_rows_changed(descriptor, 1);
    app.apply_auto_tag_store_effects(&effects);
    assert!(matches!(
        app.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
    app.main_auto_tag_listing.refresh = Refresh::Clean;
    // FIFO automatic-only jobs and imports publish on the same dedicated epoch.
    drop(crate::auto_tags::AUTO_TAG_WRITES.begin_for_key(&key));
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(matches!(
        app.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
}

#[test]
fn automatic_filter_changes_invalidate_color_scope_and_schedule_reconciliation() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    app.color_filter.enabled = true;
    app.color_filter.applied_scope_signature = Some(17);
    app.settings.content_category_filter[0] = false;
    app.auto_tag_listing_filter_changed();
    assert!(app.color_filter.applied_scope_signature.is_none());
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(VisibleSelectionPolicy::General)
    );
    app.color_filter_scope_refresh_pending = None;
    app.color_filter.applied_scope_signature = Some(18);
    let stamp = app.auto_tag_listing_stamp(0);
    let values = rows(app, vec![None]);
    let reply = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    reply.send(Ok(values)).unwrap();
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(app.color_filter.applied_scope_signature.is_none());
    assert_eq!(
        app.color_filter_scope_refresh_pending,
        Some(VisibleSelectionPolicy::MetadataPublication)
    );
}

#[test]
fn display_revision_retires_old_read_and_reenters_the_existing_listing_loader() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let app = &mut env.app;
    images(app, &root, 1);
    seed(app, vec![None]);
    assert!(
        app.top_level_grid_view
            .history_navigation_transition()
            .is_none()
    );
    let stamp = app.auto_tag_listing_stamp(0);
    let old = app
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    app.settings.auto_tag_threshold_general = 0.7;
    app.apply_auto_tag_display_settings();
    assert_eq!(app.auto_tag_read_context().unwrap().settings_version, 1);
    app.poll_main_auto_tag_listing(&egui::Context::default());
    assert!(old.send(Ok(HashMap::new())).is_err());
    assert!(app.main_auto_tag_listing.reader.requested_stamp().is_none());
    // Reloading a physical listing first enters the existing history preflight;
    // the direct-navigation scan slot does not own this initial phase.
    let Some(crate::app::HistoryNavigationTransition::Physical(request)) =
        app.top_level_grid_view.history_navigation_transition()
    else {
        panic!("expected the existing physical listing reload request");
    };
    assert_eq!(request.path, root);
    assert!(matches!(
        request.phase,
        crate::app::PhysicalHistoryPhase::Preflighting { .. }
    ));
    assert!(matches!(
        request.restore_intent,
        crate::app::StartupListIntent::RefreshList { .. }
    ));
}

#[cfg(windows)]
#[test]
fn sibling_mounts_and_non_main_scopes_do_not_request_read_or_invalidate_main_table() {
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    images(&mut env.app, &root, 1);
    seed(&mut env.app, vec![None]);
    env.settings.content_category_filter = [false; 5];
    env.settings.facet_filter.auto_tags.insert("sky".into());
    let stamp = env.auto_tag_listing_stamp(0);
    let reply = env
        .main_auto_tag_listing
        .reader
        .controlled_request_for_test(stamp);
    let same_item = env.items[0].clone();
    let sibling = env.build_window_context_for_test(29_946, |owner| {
        owner.items = vec![same_item];
        owner.image_metas = vec![None];
        owner.thumbnails = vec![ThumbnailState::Pending];
    });
    env.with_viewer_context(sibling, |owner| {
        assert!(!owner.auto_tag_listing_owned_by_main());
        owner.mark_main_auto_tag_listing_dirty();
        owner.poll_main_auto_tag_listing(&egui::Context::default());
        assert!(matches!(
            owner.main_auto_tag_listing.keys,
            ListingKeys::Empty
        ));
        assert!(owner.passes_content_category_filter(0));
        assert!(owner.passes_facet_filter(0, None));
        assert!(owner.facet_auto_tag_counts().is_empty());
        assert!(matches!(
            owner.main_auto_tag_listing.refresh,
            Refresh::Clean
        ));
        assert_eq!(
            owner.main_auto_tag_listing.reader.requested_stamp(),
            Some(stamp)
        );
    })
    .unwrap();
    assert!(!env.passes_content_category_filter(0));
    for scope in [
        ViewerNavigationScope::DetachedPhysical,
        ViewerNavigationScope::CollectionRoot,
    ] {
        env.navigation_scope = scope;
        env.mark_main_auto_tag_listing_dirty();
        env.poll_main_auto_tag_listing(&egui::Context::default());
        assert!(matches!(env.main_auto_tag_listing.keys, ListingKeys::Empty));
        assert!(env.passes_content_category_filter(0));
        assert!(env.passes_facet_filter(0, None));
        assert!(env.facet_auto_tag_counts().is_empty());
        assert_eq!(
            env.main_auto_tag_listing.reader.requested_stamp(),
            Some(stamp)
        );
    }
    env.navigation_scope = ViewerNavigationScope::Main;
    reply.send(Ok(HashMap::new())).unwrap();
    assert!(!matches!(
        env.main_auto_tag_listing.refresh,
        Refresh::Queued { .. }
    ));
}
