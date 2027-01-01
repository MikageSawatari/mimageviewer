use super::*;
use crate::app::book_materialization::{ExtractedSurface, ProjectionRecipe};
use crate::app::file_type_resume::PreparedPageIdentityIndex;
use crate::app::page_edit_snapshot::{PageEditAvailability, PageEditSnapshot};
use crate::app::top_level_grid_view::TopLevelSearchView;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use crate::book_composition::{BookCompositionProcessOwner, BookCompositionService};
use crate::grid_item::ThumbnailState;
use crate::ui_fullscreen::SpreadPair;
use crate::view_trim::{
    ViewTrimApplyMode, ViewTrimBookSettings, ViewTrimMargins, ViewTrimPageOverride,
};
use crate::view_trim_db::{ViewTrimDb, ViewTrimWriteBatch};
use egui_kittest::kittest::Queryable;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

fn manual(left: f32) -> ViewTrimBookState {
    ViewTrimBookState {
        preference: ViewTrimBookPreference::Manual,
        book_settings: ViewTrimBookSettings {
            enabled: true,
            single: ViewTrimMargins {
                left,
                ..Default::default()
            },
            spread_linked: crate::view_trim::ViewTrimLinkedMargins {
                outer: left,
                ..Default::default()
            },
            ..Default::default()
        },
    }
}

fn preference(preference: ViewTrimBookPreference) -> ViewTrimBookState {
    ViewTrimBookState {
        preference,
        ..Default::default()
    }
}

fn prior_state() -> ViewTrimBookState {
    ViewTrimBookState {
        preference: ViewTrimBookPreference::Auto,
        ..manual(0.03)
    }
}

struct Fixture {
    app: AppTestEnvForTest,
    service: BookCompositionService,
    process: BookCompositionProcessOwner,
    prior: PathBuf,
    a: PathBuf,
    b: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let mut app = setup_app_for_test();
        let prior = app.tmp.path().join("trim1396-prior");
        let a = app.tmp.path().join("trim1396-a");
        let b = app.tmp.path().join("trim1396-b");
        for folder in [&prior, &a, &b] {
            std::fs::create_dir_all(folder).unwrap();
            for name in ["01.png", "02.png"] {
                image::RgbImage::new(4, 4).save(folder.join(name)).unwrap();
            }
        }
        app.settings.auto_view_trim_default_enabled = false;
        let (service, process) =
            BookCompositionService::spawn_at(app.tmp.path().to_owned(), None).unwrap();
        app.install_book_composition_runtime(service.clone());
        let mut f = Self {
            app,
            service,
            process,
            prior,
            a,
            b,
        };
        f.seed(&f.prior.clone(), None, prior_state());
        f.seed(&f.a.clone(), None, manual(0.20));
        f.seed(&f.b.clone(), None, preference(ViewTrimBookPreference::None));
        f.install_prior();
        f.read_table();
        f
    }

    fn seed(&self, path: &Path, fallback: Option<&Path>, state: ViewTrimBookState) {
        self.service
            .save_view_trim(ViewTrimWriteBatch {
                book: Some((path.to_owned(), fallback.map(Path::to_owned), state)),
                pages: vec![],
            })
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap();
    }

    fn fence(&self) {
        self.service
            .read_view_trim_books(&egui::Context::default())
            .unwrap()
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap();
    }

    fn read_table(&mut self) {
        let ctx = egui::Context::default();
        self.app.poll_view_trim_books(&ctx);
        self.fence();
        self.app.poll_view_trim_books(&ctx);
        assert!(self.app.view_trim_books.current());
    }

    fn install_prior(&mut self) {
        install_normal(&mut self.app, &self.prior);
        self.app.fullscreen_idx = None;
        assert_eq!(
            self.app.view_trim_book_preference,
            ViewTrimBookPreference::Auto
        );
        assert_eq!(self.app.view_trim_book_settings.single.left, 0.03);
    }

    fn rows(&self) -> Vec<GridItem> {
        vec![
            GridItem::Image(self.a.join("01.png")),
            GridItem::Image(self.a.join("02.png")),
            GridItem::Image(self.b.join("01.png")),
        ]
    }

    fn reopen(&self, book: &Path, fallback: Option<&Path>) -> ViewTrimBookState {
        self.fence();
        ViewTrimDb::open_at(&self.app.tmp.path().join("view_trim.db"))
            .unwrap()
            .load_book_preference_with_fallback(book, fallback)
            .state_or_default()
    }

    fn finish(self) {
        self.process.shutdown_and_join();
    }
}

fn install_normal(app: &mut App, folder: &Path) {
    app.current_folder = Some(folder.to_owned());
    app.zip_nav = None;
    app.items_are_bookmark_view = false;
    app.items_are_reading_history_view = false;
    app.install_new_items(
        vec![
            GridItem::Image(folder.join("01.png")),
            GridItem::Image(folder.join("02.png")),
        ],
        vec![None; 2],
    );
    app.projection_recipe = ProjectionRecipe::OrdinaryList;
    app.page_identity_index = Arc::new(PreparedPageIdentityIndex::prepare(
        &app.items,
        Some(folder),
        app.settings.file_type_visibility.clone(),
    ));
    app.visible_indices = (0..app.items.len()).collect();
    app.details_order = app.visible_indices.clone();
    let key = app.spread_container_key_with_fallback().unwrap();
    app.apply_view_trim_for_key_with_fallback(&key.exact, key.fallback.as_deref());
    load_page_edits(app);
    app.fullscreen_idx = Some(0);
}

fn load_page_edits(app: &mut App) {
    let prepared = PageEditSnapshot::load_and_project_stable(
        &app.items,
        PageEditAvailability::for_app(app),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    app.install_prepared_page_edits(prepared);
}

fn adopt_rows(app: &mut App, surface: ExtractedSurface, rows: Vec<GridItem>) {
    let index = Arc::new(PreparedPageIdentityIndex::prepare(
        &rows,
        None,
        app.settings.file_type_visibility.clone(),
    ));
    let count = rows.len();
    app.install_prepared_aggregate_items(
        ProjectionRecipe::ExtractedResult(surface),
        rows,
        vec![None; count],
        index,
    );
    app.visible_indices = (0..app.items.len()).collect();
    app.details_order = app.visible_indices.clone();
    load_page_edits(app);
    app.fullscreen_idx = Some(0);
}

fn click_trim(app: &mut App, idx: usize, pair: SpreadPair, label: &str) {
    let mut harness = crate::test_ui::builder()
        .with_size(egui::vec2(460.0, 680.0))
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui(|ui| {
            let ctx = ui.ctx().clone();
            app.draw_view_trim_controls(ui, &ctx, idx, pair, 420.0, 640.0);
        });
    harness.run();
    harness.get_by_label(label).click();
    harness.run();
}

fn assert_single(app: &App, idx: usize, left: f32) {
    let bbox = app.view_trim_single_bbox(idx).unwrap();
    assert!((bbox.min.x - left).abs() < 0.0001, "{bbox:?}");
}

fn put_auto_pixels(app: &mut App, ctx: &egui::Context, idx: usize, inset: usize) {
    let mut pixels = egui::ColorImage::filled([100, 100], egui::Color32::WHITE);
    for y in inset..100 - inset {
        for x in 20..80 {
            pixels[(x, y)] = egui::Color32::BLACK;
        }
    }
    let tex = ctx.load_texture(
        format!("trim1396-auto-{idx}"),
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.fs_cache.insert(
        idx,
        crate::fs_animation::FsCacheEntry::Static {
            pdf_metadata: None,
            preview: None,
            pdf_rerender_failures: vec![],
            tex,
            pixels: Arc::new(pixels),
            source_dims: Some([100, 100]),
            load_seq: 1,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
}

#[test]
fn trim1396_01_tag_and_global_search_use_source_book_rows() {
    use crate::tag_view::{TagViewEntry, TagViewItemKind, TagViewKindFilter, TagViewResult};
    let mut f = Fixture::new();
    let paths = [f.a.join("01.png"), f.b.join("01.png")];
    f.app.tag_view.active = true;
    f.app.tag_view.last_executed = "alpha".into();
    f.app.apply_tag_view_result(TagViewResult {
        query: "alpha".into(),
        kind_filter: TagViewKindFilter::All,
        entries: paths
            .iter()
            .cloned()
            .map(|path| TagViewEntry {
                path,
                kind: TagViewItemKind::Image,
                mtime: 17,
                file_size: 23,
                applied_at_ms: Some(1),
            })
            .collect(),
        summaries: vec![],
        auto_summaries: vec![],
        truncated: false,
        video_thumb_overrides: Default::default(),
    });
    load_page_edits(&mut f.app);
    let find = |app: &App, path: &Path| {
        app.items
            .iter()
            .position(|item| matches!(item, GridItem::Image(p) if p == path))
            .unwrap()
    };
    assert_single(&f.app, find(&f.app, &paths[0]), 0.20);
    assert_eq!(
        f.app
            .resolved_view_trim_base_mode_for_idx(find(&f.app, &paths[1])),
        ViewTrimApplyMode::None
    );
    f.app.open_global_search();
    let rows = f.rows();
    let count = rows.len();
    f.app.replace_search_view_items(rows, vec![None; count]);
    load_page_edits(&mut f.app);
    assert_single(&f.app, find(&f.app, &paths[0]), 0.20);
    assert_eq!(
        f.app
            .resolved_view_trim_base_mode_for_idx(find(&f.app, &paths[1])),
        ViewTrimApplyMode::None
    );
    f.finish();
}

#[test]
fn trim1396_01_rating_membership_replacement_keeps_source_recipe() {
    use crate::rating_view::{RatingViewBuildResult, RatingViewPreparedItems};
    let mut f = Fixture::new();
    let prepare = |app: &App, items: Vec<GridItem>| {
        let count = items.len();
        let edits = PageEditSnapshot::load_and_project_stable(
            &items,
            PageEditAvailability::for_app(app),
            &AtomicBool::new(false),
        )
        .unwrap()
        .unwrap();
        RatingViewBuildResult {
            stars: 3,
            rows: vec![],
            skipped: 0,
            visibility_notice: None,
            prepared: Some(RatingViewPreparedItems {
                items,
                image_metas: vec![None; count],
                existing_keys: Default::default(),
                pin_map: Default::default(),
                video_items: vec![],
                video_thumb_overrides: Default::default(),
                page_edits: edits,
                rating_stamp: crate::rating_db::RATING_WRITES.sample(),
                tag_stamp: crate::tags_db::TAG_WRITES.sample(),
                rating_cache: (0..count).map(|idx| (idx, 3)).collect(),
                tags_cache: Default::default(),
            }),
        }
    };
    let rows = f.rows();
    let first = prepare(&f.app, rows.clone());
    f.app.apply_rating_view_result(first);
    assert!(f.app.view_trim_uses_source_books());
    assert_single(&f.app, 0, 0.20);
    let sorted = prepare(&f.app, rows.into_iter().rev().collect());
    f.app.apply_rating_membership_view_result(sorted);
    assert!(f.app.view_trim_uses_source_books());
    assert_eq!(
        f.app.resolved_view_trim_base_mode_for_idx(0),
        ViewTrimApplyMode::None
    );
    assert_single(&f.app, 2, 0.20);
    f.finish();
}

#[test]
fn trim1396_01_aggregate_replacement_and_page_override() {
    let mut f = Fixture::new();
    let key = crate::edit_source::page_key_for_grid_item(&f.rows()[0]).unwrap();
    f.app
        .view_trim_db
        .as_ref()
        .unwrap()
        .set_page_override(
            &key,
            ViewTrimPageOverride::from_margins(ViewTrimMargins {
                left: 0.12,
                ..Default::default()
            }),
        )
        .unwrap();
    for surface in [
        ExtractedSurface::Collection,
        ExtractedSurface::SmartFolder,
        ExtractedSurface::SubfolderExpansion,
    ] {
        f.install_prior();
        let rows = f.rows();
        adopt_rows(&mut f.app, surface, rows.clone());
        assert_single(&f.app, 0, 0.12);
        assert_single(&f.app, 1, 0.20);
        assert_eq!(
            f.app.resolved_view_trim_base_mode_for_idx(2),
            ViewTrimApplyMode::None
        );
        adopt_rows(&mut f.app, surface, rows.into_iter().rev().collect());
        assert_single(&f.app, 2, 0.12);
    }
    f.finish();
}

#[test]
fn trim1396_01_bookmark_adoption_uses_each_book() {
    use crate::book_bookmarks::{BookBookmark, BookContainerKind, PageIdentity};
    use crate::bookmark_browser::{BookmarkBrowserRow, BookmarkRowSource};
    let mut f = Fixture::new();
    let rows = [&f.a, &f.b]
        .into_iter()
        .enumerate()
        .map(|(idx, folder)| {
            let bookmark = BookBookmark {
                id: idx as i64 + 1,
                container_key: crate::book_bookmarks::container_key(folder),
                container_path: folder.clone(),
                container_kind: BookContainerKind::ImageFolder,
                page_identity: PageIdentity::RelativePath("01.png".into()),
                page_index_hint: 0,
                created_at_ms: idx as i64,
                title: None,
            };
            BookmarkBrowserRow {
                source: BookmarkRowSource::Book(bookmark),
                item: GridItem::Image(folder.join("01.png")),
                relative_page_provenance: None,
                image_meta: None,
                marker_thumbnail: None,
                created_at_ms: idx as i64,
                missing: false,
            }
        })
        .collect();
    assert!(f.app.install_bookmark_view_rows_with_sources(rows, None));
    assert!(f.app.items_are_bookmark_view);
    load_page_edits(&mut f.app);
    for (idx, item) in f.app.items.iter().enumerate() {
        if item == &GridItem::Image(f.a.join("01.png")) {
            assert_single(&f.app, idx, 0.20);
        } else {
            assert_eq!(
                f.app.resolved_view_trim_base_mode_for_idx(idx),
                ViewTrimApplyMode::None
            );
        }
    }
    f.finish();
}

#[test]
fn trim1396_01_reading_history_surface_keeps_structural_rows_outside_source_books() {
    use crate::reading_history_db::{ReadingHistoryEntry, ReadingHistoryKind};
    let mut f = Fixture::new();
    let entries = [&f.a, &f.b]
        .into_iter()
        .map(|folder| {
            ReadingHistoryEntry::new(
                folder.clone(),
                ReadingHistoryKind::Folder,
                None,
                "trim1396".into(),
                Some(0),
                Some(2),
            )
        })
        .collect();
    f.app.install_reading_history_entries(entries);
    assert!(f.app.items_are_reading_history_view);
    assert!(f.app.view_trim_uses_source_books());
    assert!(!f.app.items.is_empty());
    for idx in 0..f.app.items.len() {
        assert!(f.app.view_trim_source_book(idx).is_none());
    }
    f.finish();
}

#[test]
fn trim1396_01_smart_folder_initial_refresh_and_retained_root() {
    let mut f = Fixture::new();
    f.app.indexer_init.mark_unavailable_if_not_ready();
    f.app.active_quick_folder_slot = None;
    let child = f.b.join("child");
    std::fs::create_dir(&child).unwrap();
    image::RgbImage::new(4, 4)
        .save(child.join("01.png"))
        .unwrap();
    f.service
        .set_view_trim_book(
            SpreadContainerKey {
                exact: child.clone(),
                fallback: None,
            },
            manual(0.15),
            Default::default(),
        )
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap();
    f.read_table();
    let mut definition = crate::settings::SmartFolderDefinition::new("trim1396");
    for root in [&f.a, &f.b] {
        definition.rules.push(crate::settings::SmartFolderRule::new(
            root.clone(),
            true,
            Default::default(),
        ));
    }
    let id = definition.id;
    f.app.settings.smart_folders = vec![definition];
    let ctx = egui::Context::default();
    let settle = |app: &mut App| {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while !app.items_are_smart_folder_view
            || app.smart_folder_busy()
            || app.sidecar_restore_active()
        {
            assert!(
                std::time::Instant::now() < deadline,
                "smart folder did not settle"
            );
            app.poll_smart_folder(&ctx);
            app.poll_sidecar_restore(&ctx);
            std::thread::yield_now();
        }
    };
    f.app.open_smart_folder(id, true);
    settle(&mut f.app);
    let check = |app: &App, name: &str, folder: &Path, expected: ViewTrimBookState| {
        let idx = app
            .items
            .iter()
            .position(|item| item == &GridItem::Image(folder.join(name)))
            .unwrap();
        assert_eq!(app.view_trim_book_state_for_idx(idx), expected);
    };
    check(&f.app, "01.png", &f.a, manual(0.20));
    check(
        &f.app,
        "01.png",
        &f.b,
        preference(ViewTrimBookPreference::None),
    );
    image::RgbImage::new(4, 4).save(f.a.join("03.png")).unwrap();
    f.app.open_smart_folder(id, true);
    settle(&mut f.app);
    check(&f.app, "03.png", &f.a, manual(0.20));
    f.app.open_staged_smart_folder_and_wait(&ctx, &child);
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.15));
    assert!(f.app.restore_smart_folder_for_synthetic_path(
        &crate::app::smart_folder::smart_folder_synthetic_path(id)
    ));
    settle(&mut f.app);
    check(&f.app, "03.png", &f.a, manual(0.20));
    f.finish();
}

#[test]
fn trim1396_01_subfolder_scan_adoption() {
    let mut f = Fixture::new();
    let root = f.app.tmp.path().to_owned();
    let roots = vec![f.a.clone(), f.b.clone()];
    f.app.start_subfolder_expansion_scan_roots(root, roots);
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while f.app.subfolder_expansion_busy() || f.app.sidecar_restore_active() {
        assert!(
            std::time::Instant::now() < deadline,
            "expanded list did not settle"
        );
        f.app.poll_subfolder_expansion(&ctx);
        f.app.poll_sidecar_restore(&ctx);
        std::thread::yield_now();
    }
    assert!(f.app.items_are_subfolder_expansion_view);
    let idx = f
        .app
        .items
        .iter()
        .position(|item| item == &GridItem::Image(f.a.join("01.png")))
        .unwrap();
    assert_single(&f.app, idx, 0.20);
    f.finish();
}

#[test]
fn trim1396_02_mixed_spreads_and_clear_only_editor_book() {
    let mut f = Fixture::new();
    let mut rows = f.rows();
    rows.remove(1);
    let other_key = crate::edit_source::page_key_for_grid_item(&rows[1]).unwrap();
    let other_page = ViewTrimPageOverride::from_margins(ViewTrimMargins {
        top: 0.09,
        ..Default::default()
    });
    let db = f.app.view_trim_db.as_ref().unwrap();
    db.set_page_override(&other_key, other_page).unwrap();
    db.set_page_override(
        &crate::edit_source::page_key_for_grid_item(&rows[0]).unwrap(),
        other_page,
    )
    .unwrap();
    adopt_rows(&mut f.app, ExtractedSurface::Collection, rows);
    assert_eq!(
        f.app.effective_view_trim_apply_mode_for_idx(0),
        ViewTrimApplyMode::Page
    );
    assert_eq!(
        f.app.resolved_view_trim_base_mode_for_idx(1),
        ViewTrimApplyMode::None
    );
    let pair = SpreadPair::Double { left: 0, right: 1 };
    let bbox = f.app.view_trim_spread_content_bboxes(0, 1);
    assert!(bbox.0.is_some() && bbox.1.is_none());
    click_trim(&mut f.app, 0, pair, "本全体");
    f.fence();
    assert_eq!(f.app.view_trim_page_overrides.get(&1), Some(&other_page));
    assert_eq!(
        f.app
            .view_trim_db
            .as_ref()
            .unwrap()
            .get_page_override(&other_key),
        Some(other_page)
    );
    assert!(!f.app.view_trim_page_overrides.contains_key(&0));
    let ctx = egui::Context::default();
    put_auto_pixels(&mut f.app, &ctx, 0, 8);
    put_auto_pixels(&mut f.app, &ctx, 1, 19);
    f.app.fullscreen_idx = Some(1);
    click_trim(&mut f.app, 1, pair, "自動余白カット（本全体）");
    f.fence();
    let mixed = f.app.view_trim_spread_content_bboxes(0, 1);
    assert!(mixed.1.unwrap().min.y > mixed.0.unwrap().min.y);
    f.app.fullscreen_idx = Some(0);
    click_trim(&mut f.app, 0, pair, "自動余白カット（本全体）");
    f.fence();
    let paired = f.app.view_trim_spread_content_bboxes(0, 1);
    assert_eq!(paired.0.unwrap().min.y, paired.1.unwrap().min.y);
    assert!(paired.1.unwrap().min.y < mixed.1.unwrap().min.y);
    f.finish();
}

#[test]
fn trim1396_02_auto_to_page_seeds_the_previously_visible_spread() {
    use crate::view_trim::ViewTrimSpreadSide;
    for partner in [manual(0.13), preference(ViewTrimBookPreference::Auto)] {
        let mut f = Fixture::new();
        {
            let _write = VIEW_TRIM_BOOK_WRITES.begin();
            f.seed(&f.a, None, preference(ViewTrimBookPreference::Auto));
            f.seed(&f.b, None, partner);
        }
        f.read_table();
        let mut rows = f.rows();
        rows.remove(1);
        adopt_rows(&mut f.app, ExtractedSurface::Collection, rows);
        f.app.viewer_presentation = crate::app::ViewerPresentation::Fullscreen;
        f.app.spread_mode = crate::settings::SpreadMode::Ltr;
        f.app.viewer_navigation_caches.invalidate();
        let pair = SpreadPair::Double { left: 0, right: 1 };
        assert_eq!(f.app.resolve_visible_spread_pair(0), pair);
        let ctx = egui::Context::default();
        put_auto_pixels(&mut f.app, &ctx, 0, 8);
        put_auto_pixels(&mut f.app, &ctx, 1, 19);
        let before = f.app.view_trim_spread_content_bboxes(0, 1);
        let mut harness = crate::test_ui::builder()
            .with_size(egui::vec2(460.0, 680.0))
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui(|ui| {
                let ctx = ui.ctx().clone();
                f.app
                    .draw_view_trim_controls(ui, &ctx, 0, pair, 420.0, 640.0);
            });
        harness.run();
        harness.get_by_label("手動設定").click();
        harness.run();
        harness.get_by_label("このページ").click();
        harness.run();
        drop(harness);
        f.fence();
        for (idx, side, expected) in [
            (0, ViewTrimSpreadSide::Left, before.0),
            (1, ViewTrimSpreadSide::Right, before.1),
        ] {
            let saved = f.app.view_trim_page_overrides[&idx].for_spread_side(side);
            let margins = ViewTrimMargins::from_bbox(expected.unwrap());
            for (actual, expected) in [
                (saved.margins.left, margins.left),
                (saved.margins.top, margins.top),
                (saved.margins.right, margins.right),
                (saved.margins.bottom, margins.bottom),
            ] {
                assert!(
                    (actual - expected).abs() < 0.0001,
                    "{saved:?} vs {margins:?}"
                );
            }
            let key = f.app.page_path_key(idx).unwrap();
            assert_eq!(
                f.app.view_trim_db.as_ref().unwrap().get_page_override(&key),
                Some(f.app.view_trim_page_overrides[&idx])
            );
        }
        f.finish();
    }
}

fn zip_nav(path: &Path, entries: &[&str], prefix: &str) -> crate::zip_tree::ZipNavState {
    let tree = Arc::new(crate::zip_tree::ZipTree::build(
        path.to_owned(),
        entries
            .iter()
            .map(|entry_name| crate::zip_loader::ZipImageEntry {
                entry_name: (*entry_name).into(),
                uncompressed_size: 1,
                mtime: 0,
                container_ancestry: vec![],
            })
            .collect(),
    ));
    crate::zip_tree::ZipNavState::restore_prefix(tree, prefix).unwrap()
}

#[test]
fn trim1396_03_source_keys_match_normal_container_keys() {
    let mut f = Fixture::new();
    for item in [
        GridItem::Image(f.a.join("01.png")),
        GridItem::Image(PathBuf::from(r"C:\01.png")),
        GridItem::PdfPage {
            pdf_path: f.a.join("book.pdf"),
            page_num: 0,
            content_type: None,
        },
        GridItem::PdfPage {
            pdf_path: f.a.join("book.epub"),
            page_num: 0,
            content_type: None,
        },
    ] {
        f.app.zip_nav = None;
        f.app.current_folder = Some(match &item {
            GridItem::Image(path) => path.parent().unwrap().to_owned(),
            GridItem::PdfPage { pdf_path, .. } => pdf_path.clone(),
            _ => unreachable!(),
        });
        f.app.items = vec![item];
        assert_eq!(
            f.app.view_trim_source_book(0),
            f.app.spread_container_key_with_fallback()
        );
    }
    for (archive, entry, prefix) in [
        ("plain.zip", "page.png", ""),
        (
            "inner.zip",
            "chapter/inner.zip/page.png",
            "chapter/inner.zip",
        ),
        ("wrapped.zip", "wrapper/page.png", "wrapper"),
        ("cache/converted.zip", "wrapper/page.png", "wrapper"),
        ("direct.rar", "chapter/page.png", "chapter"),
    ] {
        let zip_path = f.a.join(archive);
        f.app.items = vec![GridItem::ZipImage {
            zip_path: zip_path.clone(),
            entry_name: entry.into(),
        }];
        f.app.zip_nav = Some(zip_nav(&zip_path, &[entry], prefix));
        let normal = f.app.spread_container_key_with_fallback().unwrap();
        assert_eq!(f.app.view_trim_source_book(0), Some(normal.clone()));
        // The compared key is also used by the real DB fallback rules.
        if normal.fallback.is_some() {
            f.seed(&zip_path, None, manual(0.13));
            assert_eq!(
                f.reopen(&normal.exact, normal.fallback.as_deref()),
                manual(0.13)
            );
            f.seed(
                &normal.exact,
                normal.fallback.as_deref(),
                ViewTrimBookState::default(),
            );
            assert_eq!(
                f.reopen(&normal.exact, normal.fallback.as_deref()),
                ViewTrimBookState::default()
            );
        }
    }
    f.finish();
}

#[test]
fn trim1396_03_plain_path_cache_preserves_book_keys_and_live_values() {
    let mut f = Fixture::new();
    let pdf_a = f.a.join("book.pdf");
    let pdf_b = f.a.join("other.pdf");
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.seed(&pdf_a, None, manual(0.12));
        f.seed(&pdf_b, None, manual(0.13));
    }
    f.read_table();
    let images = [
        GridItem::Image(f.a.join("01.png")),
        GridItem::Image(f.a.join("02.png")),
        GridItem::Image(f.a.with_file_name("TRIM1396-A").join("01.png")),
        GridItem::Image(f.b.join("01.png")),
    ];
    let pdf_page = |pdf_path, page_num| GridItem::PdfPage {
        pdf_path,
        page_num,
        content_type: None,
    };
    let documents = [
        pdf_page(pdf_a.clone(), 0),
        pdf_page(pdf_a.clone(), 1),
        pdf_page(pdf_a.with_file_name("BOOK.PDF"), 0),
        pdf_page(pdf_b, 0),
    ];
    let table = &mut f.app.view_trim_books;
    let no_draft = PendingViewTrimSave::None;
    for (item, state) in images.iter().zip([
        manual(0.20),
        manual(0.20),
        manual(0.20),
        preference(ViewTrimBookPreference::None),
    ]) {
        assert_eq!(table.state_for_item(Some(item), &no_draft), state);
    }
    for (item, state) in
        documents
            .iter()
            .zip([manual(0.12), manual(0.12), manual(0.12), manual(0.13)])
    {
        assert_eq!(table.state_for_item(Some(item), &no_draft), state);
    }
    assert_eq!(table.normalized_paths.borrow().len(), 6);
    let draft = PendingViewTrimSave::book(source_book_key(&images[0]).unwrap(), manual(0.15));
    assert_eq!(table.state_for_item(Some(&images[2]), &draft), manual(0.15));
    assert_eq!(
        table.state_for_item(Some(&images[3]), &draft),
        preference(ViewTrimBookPreference::None)
    );
    assert_eq!(
        table.state_for_item(Some(&documents[0]), &draft),
        manual(0.12)
    );
    assert_eq!(
        table.publish(&crate::path_key::normalize(&f.a), false, manual(0.14)),
        Some(manual(0.20))
    );
    assert_eq!(
        table.state_for_item(Some(&images[2]), &no_draft),
        manual(0.14)
    );
    assert_eq!(table.normalized_paths.borrow().len(), 6);
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.seed(&f.a, None, manual(0.16));
    }
    f.read_table();
    assert!(f.app.view_trim_books.normalized_paths.borrow().is_empty());
    assert_eq!(
        f.app
            .view_trim_books
            .state_for_item(Some(&images[2]), &no_draft),
        manual(0.16)
    );
    f.finish();
}

#[test]
fn trim1396_03_zip_path_cache_preserves_exact_fallback_and_live_values() {
    let mut f = Fixture::new();
    let archive = f.a.join("book.zip");
    let rows = [
        "wrapper/01.png",
        "wrapper/02.png",
        "wrapper/inner.zip/01.png",
        "wrapper/inner.zip/02.png",
    ]
    .map(|entry_name| GridItem::ZipImage {
        zip_path: archive.clone(),
        entry_name: entry_name.into(),
    });
    let nested = source_book_key(&rows[2]).unwrap();
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.seed(&archive, None, manual(0.12));
        f.seed(&nested.exact, nested.fallback.as_deref(), manual(0.17));
    }
    f.read_table();
    adopt_rows(&mut f.app, ExtractedSurface::Collection, rows.to_vec());
    for _ in 0..2 {
        for (idx, expected) in [0.12, 0.12, 0.17, 0.17].into_iter().enumerate() {
            assert_single(&f.app, idx, expected);
        }
    }
    assert_eq!(
        f.app.view_trim_books.normalized_zip_paths.borrow()[archive.as_os_str()].len(),
        2
    );
    f.app.set_view_trim_editor_state(2, manual(0.15), true);
    f.app.persist_pending_view_trim_state();
    assert_single(&f.app, 3, 0.15);
    f.fence();
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.seed(&archive, None, manual(0.11));
        f.seed(&nested.exact, nested.fallback.as_deref(), manual(0.16));
    }
    f.read_table();
    for _ in 0..2 {
        for (idx, expected) in [0.11, 0.11, 0.16, 0.16].into_iter().enumerate() {
            assert_single(&f.app, idx, expected);
        }
    }
    f.finish();
}

#[test]
fn trim1396_04_panel_saves_source_book_and_page_then_normal_open() {
    let mut f = Fixture::new();
    let rows = f.rows();
    adopt_rows(
        &mut f.app,
        ExtractedSurface::Search(TopLevelSearchView::Global),
        rows,
    );
    click_trim(&mut f.app, 0, SpreadPair::Single, "トリムなし");
    assert_eq!(
        f.reopen(&f.a, None).preference,
        ViewTrimBookPreference::None
    );
    click_trim(&mut f.app, 0, SpreadPair::Single, "手動設定");
    click_trim(&mut f.app, 0, SpreadPair::Single, "リセット");
    click_trim(&mut f.app, 0, SpreadPair::Single, "このページ");
    // Use the real editor's rail, so the per-page row differs from the book value.
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let frame = |app: &mut App, events| {
        crate::ui_helpers::panel_slider::begin_panel_slider_recording();
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(460.0, 680.0),
                )),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| app.draw_view_trim_controls(ui, &ctx, 0, SpreadPair::Single, 420.0, 640.0),
        )
        .drop_without_applying_deltas();
        crate::ui_helpers::panel_slider::take_panel_slider_records()
            .into_iter()
            .find(|record| record.label == "左")
            .unwrap()
    };
    frame(&mut f.app, vec![]);
    let slider = frame(&mut f.app, vec![]);
    let at = slider.rail_rect.center();
    frame(
        &mut f.app,
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    frame(
        &mut f.app,
        vec![egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    let page = f.app.page_path_key(0).unwrap();
    let expected = f.reopen(&f.a, None);
    let mut expected_book = manual(0.20);
    expected_book.book_settings.single = ViewTrimMargins::default();
    assert_eq!(expected, expected_book);
    let saved_page = f
        .app
        .view_trim_db
        .as_ref()
        .unwrap()
        .get_page_override(&page)
        .unwrap();
    assert!(saved_page.margins.left > 0.0);
    assert_eq!(f.reopen(&f.prior, None), prior_state());
    install_normal(&mut f.app, &f.a);
    assert_eq!(f.app.view_trim_book_state_for_idx(0), expected);
    assert_eq!(f.app.view_trim_page_overrides.get(&0), Some(&saved_page));
    f.finish();
}

#[test]
fn trim1396_05_drag_book_owner_changes_only_when_book_changes() {
    use crate::ui_helpers::panel_slider::{
        begin_panel_slider_recording, take_panel_slider_records,
    };
    let mut f = Fixture::new();
    f.service
        .set_view_trim_book(
            SpreadContainerKey {
                exact: f.b.clone(),
                fallback: None,
            },
            manual(0.05),
            Default::default(),
        )
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap();
    f.read_table();
    let rows = f.rows();
    adopt_rows(&mut f.app, ExtractedSurface::Collection, rows);
    f.app.fs_info_panel.left_locked = true;
    let ctx = egui::Context::default();
    crate::ui_fonts::configure_fonts(&ctx);
    let frame = |app: &mut App, idx: usize, events| {
        begin_panel_slider_recording();
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(460.0, 680.0),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| app.draw_view_trim_controls(ui, &ctx, idx, SpreadPair::Single, 420.0, 640.0),
        )
        .drop_without_applying_deltas();
        take_panel_slider_records()
            .into_iter()
            .find(|record| record.label == "左")
            .unwrap()
    };
    frame(&mut f.app, 0, vec![]);
    let first = frame(&mut f.app, 0, vec![]);
    let start = first.handle_rect.unwrap_or(first.rail_rect).center();
    let at = |fraction| {
        egui::pos2(
            first.rail_rect.left() + first.rail_rect.width() * fraction,
            start.y,
        )
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut f.app,
        0,
        vec![egui::Event::PointerMoved(start), button(start, true)],
    );
    frame(&mut f.app, 0, vec![egui::Event::PointerMoved(at(0.55))]);
    let before = f.app.view_trim_book_state_for_idx(0);
    f.app.persist_pending_view_trim_state();
    f.app.fullscreen_idx = Some(1);
    let same = frame(&mut f.app, 1, vec![egui::Event::PointerMoved(at(0.7))]);
    assert_eq!(first.id, same.id);
    let continued = f.app.view_trim_book_state_for_idx(1);
    assert_ne!(
        before.book_settings.single.left,
        continued.book_settings.single.left
    );
    f.app.persist_pending_view_trim_state();
    f.app.fullscreen_idx = Some(2);
    let other = frame(&mut f.app, 2, vec![egui::Event::PointerMoved(at(0.85))]);
    assert_ne!(same.id, other.id);
    frame(&mut f.app, 2, vec![button(at(0.85), false)]);
    assert_eq!(f.reopen(&f.a, None), continued);
    assert_eq!(f.reopen(&f.b, None), manual(0.05));
    f.finish();
}

fn drain_snapshot_identity_preparation(app: &mut App) {
    let ctx = egui::Context::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while app.sidecar_restore_active() {
        app.poll_sidecar_restore(&ctx);
        assert!(
            std::time::Instant::now() < deadline,
            "snapshot identity preparation did not settle"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn activate_fixed(app: &mut App) {
    app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
    assert!(app.snapshot.is_some());
    assert!(app.view_trim_uses_source_books());
    drain_snapshot_identity_preparation(app);
}

fn deactivate_fixed(app: &mut App) {
    app.deactivate_snapshot();
    drain_snapshot_identity_preparation(app);
    assert!(app.snapshot.is_none());
    assert!(!app.view_trim_uses_source_books());
}

fn save_restored_page(app: &mut App, idx: usize) -> (String, ViewTrimPageOverride) {
    let page = ViewTrimPageOverride::from_margins(ViewTrimMargins {
        top: 0.11,
        ..Default::default()
    });
    let page_key = app.page_path_key(idx).unwrap();
    app.view_trim_page_overrides.insert(idx, page);
    app.view_trim_dirty_page_overrides.insert(idx);
    let restored = app.view_trim_current_book_state();
    app.set_view_trim_editor_state(idx, restored, true);
    app.persist_pending_view_trim_state();
    (page_key, page)
}

fn import_trim_metadata(f: &mut Fixture) {
    let data = f.app.tmp.path().to_owned();
    drop(f.app.tags_db.take().expect("App's idle tags.db connection"));
    let summary = crate::metadata_transfer::import_at(&data, &f.a, &AtomicBool::new(false), |_| {});
    f.app.tags_db = Some(crate::tags_db::TagsDb::open_at(&data.join("tags.db")).unwrap());
    assert_eq!(summary.unwrap().failed_entries, 0);
}

fn install_archive_for_fixed(app: &mut App, archive: &Path, prefix: &str) -> SpreadContainerKey {
    let names = [format!("{prefix}/01.png"), format!("{prefix}/02.png")];
    let nav = zip_nav(archive, &[names[0].as_str(), names[1].as_str()], prefix);
    app.current_folder = Some(archive.to_owned());
    app.items = names
        .into_iter()
        .map(|entry_name| GridItem::ZipImage {
            zip_path: archive.to_owned(),
            entry_name,
        })
        .collect();
    app.image_metas = vec![None; 2];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.visible_indices = vec![0, 1];
    app.fullscreen_idx = None;
    app.zip_nav = Some(nav);
    app.page_identity_index = Arc::new(PreparedPageIdentityIndex::prepare(
        &app.items,
        Some(archive),
        app.settings.file_type_visibility.clone(),
    ));
    app.adopt_archive_recipe();
    let key = app.spread_container_key_with_fallback().unwrap();
    app.apply_view_trim_for_key_with_fallback(&key.exact, key.fallback.as_deref());
    key
}

#[test]
fn trim1396_06_snapshot_restore_reads_saved_archive_level() {
    let mut f = Fixture::new();
    install_normal(&mut f.app, &f.a);
    f.app.fullscreen_idx = None;
    f.app.visible_indices = vec![0, 1];
    activate_fixed(&mut f.app);
    f.app.set_view_trim_editor_state(0, manual(0.12), true);
    f.app.persist_pending_view_trim_state();
    f.fence();
    deactivate_fixed(&mut f.app);
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.12));
    for prefix in ["wrapper", "wrapper/inner.zip"] {
        let archive = f.a.join("book.zip");
        let key = install_archive_for_fixed(&mut f.app, &archive, prefix);
        activate_fixed(&mut f.app);
        f.app.set_view_trim_editor_state(0, manual(0.17), true);
        f.app.persist_pending_view_trim_state();
        f.fence();
        deactivate_fixed(&mut f.app);
        assert_eq!(
            f.app.spread_container_key_with_fallback(),
            Some(key.clone())
        );
        assert_eq!(f.app.view_trim_current_book_state(), manual(0.17));
        save_restored_page(&mut f.app, 1);
        assert_eq!(f.reopen(&key.exact, key.fallback.as_deref()), manual(0.17));
        // The stale table must not hide a completed bulk write.
        activate_fixed(&mut f.app);
        {
            let _write = VIEW_TRIM_BOOK_WRITES.begin();
            f.app
                .view_trim_db
                .as_ref()
                .unwrap()
                .set_book_state(&key.exact, key.fallback.as_deref(), manual(0.19))
                .unwrap();
        }
        assert!(!f.app.view_trim_source_controls_ready(0));
        deactivate_fixed(&mut f.app);
        assert_eq!(f.app.view_trim_current_book_state(), manual(0.19));
        f.read_table();
        assert_eq!(f.app.view_trim_current_book_state(), manual(0.19));
    }
    f.finish();
}

#[test]
fn trim1396_06_snapshot_restore_preserves_queued_save_and_reset() {
    for saved in [manual(0.17), ViewTrimBookState::default()] {
        let mut f = Fixture::new();
        install_normal(&mut f.app, &f.a);
        let a = f.a.clone();
        let normal = f
            .app
            .build_window_context_for_test(139606, |app| install_normal(app, &a));
        f.app.fullscreen_idx = None;
        activate_fixed(&mut f.app);
        {
            let _write = VIEW_TRIM_BOOK_WRITES.begin();
        }
        let ctx = egui::Context::default();
        let (entered, release) = f.service.hold_worker_for_test();
        entered.recv_timeout(Duration::from_secs(30)).unwrap();
        f.app.poll_view_trim_books(&ctx);
        assert!(!f.app.view_trim_source_controls_ready(0));
        f.app
            .with_viewer_context_state(normal, |app| {
                app.set_view_trim_editor_state(0, manual(0.15), true);
                app.persist_pending_view_trim_state();
                app.set_view_trim_editor_state(0, saved, true);
                app.persist_pending_view_trim_state();
            })
            .unwrap();
        assert_eq!(f.service.pending_view_trim_book_state(&a), Some(saved));
        deactivate_fixed(&mut f.app);
        let restored = f.app.view_trim_current_book_state();
        let (page_key, page) = save_restored_page(&mut f.app, 1);
        release.send(()).unwrap();
        assert_eq!(f.reopen(&f.a, None), saved);
        assert_eq!(restored, saved);
        assert_eq!(
            f.app
                .view_trim_db
                .as_ref()
                .unwrap()
                .get_page_override(&page_key),
            Some(page)
        );
        f.app.poll_view_trim_books(&ctx);
        assert_eq!(f.app.view_trim_current_book_state(), saved);
        assert_eq!(
            f.app.view_trim_books.known_book_state(&SpreadContainerKey {
                exact: a,
                fallback: None
            }),
            (saved != ViewTrimBookState::default()).then_some(saved)
        );
        assert_eq!(f.service.pending_view_trim_book_state(&f.a), None);
        f.finish();
    }
}

#[test]
fn trim1396_06_ordinary_book_open_preserves_other_window_queued_save() {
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

    let reset = ViewTrimBookState::default();
    for (zip, previous, saved) in [
        (false, manual(0.20), manual(0.17)),
        (true, manual(0.20), manual(0.17)),
        (false, manual(0.20), reset),
        (false, reset, reset),
    ] {
        let mut f = Fixture::new();
        f.app.settings.auto_fullscreen_zip_pdf = false;
        f.app.settings.auto_fullscreen_image_folders = false;
        let book = if zip {
            let archive = f.a.join("book.zip");
            write_zip(&archive, &["wrapper/01.png", "wrapper/02.png"]);
            archive
        } else {
            f.a.clone()
        };
        let writer = f.app.build_window_context_for_test(139606, |app| {
            if zip {
                install_archive_for_fixed(app, &book, "wrapper");
            } else {
                install_normal(app, &book);
            }
        });
        let key = f
            .app
            .with_viewer_context_state(writer, |app| {
                app.spread_container_key_with_fallback().unwrap()
            })
            .unwrap();
        f.seed(&key.exact, key.fallback.as_deref(), previous);
        let (entered, release) = f.service.hold_worker_for_test();
        entered.recv_timeout(Duration::from_secs(30)).unwrap();
        f.app
            .with_viewer_context_state(writer, |app| {
                app.set_view_trim_editor_state(0, saved, true);
                app.persist_pending_view_trim_state();
            })
            .unwrap();
        assert_eq!(
            f.service.pending_view_trim_book_state(&key.exact),
            Some(saved)
        );
        let stored = f
            .app
            .view_trim_db
            .as_ref()
            .unwrap()
            .load_book_preference_with_fallback(&key.exact, key.fallback.as_deref());
        assert_eq!(stored.state_or_default(), previous);
        assert_eq!(
            stored.allows_legacy_margin_fit_migration(),
            previous == reset
        );
        if saved == reset {
            // Without the queued reset the missing DB row would migrate to Auto.
            f.app.settings.fullscreen_fit_mode = crate::settings::FullscreenFitMode::MarginFit;
            f.app.settings.margin_fit_enabled = true;
        }

        f.app.load_folder(book.clone());
        f.app.finish_physical_navigation_for_test();
        drain_all(&mut f.app);
        assert_eq!(f.app.current_folder.as_ref(), Some(&book));
        assert_eq!(
            f.app.spread_container_key_with_fallback(),
            Some(key.clone())
        );
        assert_eq!(f.app.items.len(), 2);
        assert_eq!(f.app.view_trim_current_book_state(), saved);
        assert_eq!(
            f.service.pending_view_trim_book_state(&key.exact),
            Some(saved)
        );
        let (page_key, page) = save_restored_page(&mut f.app, 1);

        release.send(()).unwrap();
        assert_eq!(f.reopen(&key.exact, key.fallback.as_deref()), saved);
        assert_eq!(
            f.app
                .view_trim_db
                .as_ref()
                .unwrap()
                .get_page_override(&page_key),
            Some(page)
        );
        f.finish();
    }
}

#[test]
fn trim1396_06_bulk_reload_updates_clean_windows_only() {
    let mut f = Fixture::new();
    install_normal(&mut f.app, &f.a);
    let a = f.a.clone();
    let clean = f
        .app
        .build_window_context_for_test(139607, |app| install_normal(app, &a));
    let draft = f.app.build_window_context_for_test(139608, |app| {
        install_normal(app, &a);
        app.set_view_trim_editor_state(0, manual(0.12), true);
    });
    f.app.fullscreen_idx = None;
    activate_fixed(&mut f.app);
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.seed(&a, None, manual(0.18));
    }
    deactivate_fixed(&mut f.app);
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.18));
    f.read_table();
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.18));
    f.app
        .with_viewer_context_state(clean, |app| {
            assert_eq!(app.view_trim_current_book_state(), manual(0.18));
        })
        .unwrap();
    f.app
        .with_viewer_context_state(draft, |app| {
            assert_eq!(app.view_trim_current_book_state(), manual(0.12));
            assert!(app.view_trim_save_pending.is_pending());
        })
        .unwrap();
    f.finish();
}

#[test]
fn trim1396_06_import_and_purge_before_reload_preserve_new_book_value() {
    let mut f = Fixture::new();
    f.seed(&f.a, None, manual(0.18));
    let data = f.app.tmp.path().to_owned();
    crate::metadata_transfer::export_at(&data, &f.a, false, &AtomicBool::new(false), |_| {})
        .unwrap();
    f.seed(&f.a, None, manual(0.20));
    install_normal(&mut f.app, &f.a);
    f.app.fullscreen_idx = None;
    activate_fixed(&mut f.app);
    import_trim_metadata(&mut f);
    assert!(!f.app.view_trim_source_controls_ready(0));
    deactivate_fixed(&mut f.app);
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.18));
    save_restored_page(&mut f.app, 1);
    assert_eq!(f.reopen(&f.a, None), manual(0.18));
    f.read_table();

    activate_fixed(&mut f.app);
    let report = crate::rename_key_migration::purge_removed_paths_at(&data, &[f.a.clone()], &[]);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    deactivate_fixed(&mut f.app);
    assert_eq!(
        f.app.view_trim_current_book_state(),
        ViewTrimBookState::default()
    );
    f.read_table();
    assert_eq!(
        f.app.view_trim_current_book_state(),
        ViewTrimBookState::default()
    );
    save_restored_page(&mut f.app, 1);
    assert_eq!(f.reopen(&f.a, None), ViewTrimBookState::default());
    f.finish();
}

#[test]
fn trim1396_06_detached_ticket_lives_until_write_or_restore() {
    let mut f = Fixture::new();
    install_normal(&mut f.app, &f.a);
    let a = f.a.clone();
    let other = f
        .app
        .build_window_context_for_test(139610, |app| install_normal(app, &a));
    f.app.fullscreen_idx = None;
    activate_fixed(&mut f.app);
    let pending = f
        .app
        .with_viewer_context_state(other, |app| {
            app.set_view_trim_editor_state(0, manual(0.17), true);
            app.take_pending_view_trim_transfer().unwrap()
        })
        .unwrap();
    assert_eq!(
        f.service.pending_view_trim_book_state(&a),
        Some(manual(0.17))
    );
    deactivate_fixed(&mut f.app);
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.17));
    let write = pending.detached_write();
    let data = f.app.tmp.path().to_owned();
    let scope = crate::page_edit_write_epoch::TestEpochScope::capture().unwrap();
    std::thread::spawn(move || {
        let _scope = crate::page_edit_write_epoch::TestEpochScope::enter(scope);
        write.write_at(&data).unwrap();
    })
    .join()
    .unwrap();
    assert_eq!(f.service.pending_view_trim_book_state(&a), None);
    drop(pending);
    f.read_table();
    assert_eq!(f.reopen(&a, None), manual(0.17));
    f.app
        .with_viewer_context_state(other, |app| {
            app.set_view_trim_editor_state(0, manual(0.15), true);
            let pending = app.take_pending_view_trim_transfer().unwrap();
            assert_eq!(
                app.book_composition_service
                    .as_ref()
                    .unwrap()
                    .pending_view_trim_book_state(&a),
                Some(manual(0.15))
            );
            app.restore_pending_view_trim_transfer(pending);
            assert!(app.view_trim_save_pending.is_pending());
        })
        .unwrap();
    assert_eq!(f.service.pending_view_trim_book_state(&a), None);
    f.finish();
}

#[test]
fn trim1396_06_remote_restore_uses_db_until_worker_value_arrives() {
    let mut f = Fixture::new();
    install_normal(&mut f.app, &f.a);
    let key = f.app.spread_container_key_with_fallback().unwrap();
    f.app.fullscreen_idx = None;
    activate_fixed(&mut f.app);
    let mut requested = manual(0.13);
    requested.book_settings.spread_separate = true;
    let expected = ViewTrimBookState {
        book_settings: manual(0.13).book_settings.with_spread_separate(true),
        ..requested
    };
    let (entered, release) = f.service.hold_worker_for_test();
    entered.recv_timeout(Duration::from_secs(30)).unwrap();
    let reply = f
        .service
        .set_view_trim_book(key.clone(), requested, Default::default());
    assert_eq!(f.service.pending_view_trim_book_state(&f.a), None);
    deactivate_fixed(&mut f.app);
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.20));
    release.send(()).unwrap();
    assert_eq!(
        reply
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap(),
        expected
    );
    f.read_table();
    assert_eq!(f.app.view_trim_current_book_state(), expected);

    for state in [expected, ViewTrimBookState::default()] {
        activate_fixed(&mut f.app);
        drop(
            f.service
                .set_view_trim_book(key.clone(), state, Default::default()),
        );
        f.fence();
        deactivate_fixed(&mut f.app);
        assert_eq!(f.app.view_trim_current_book_state(), state);
        f.read_table();
        assert_eq!(f.app.view_trim_current_book_state(), state);
    }
    f.finish();
}

#[test]
fn trim1396_06_archive_restore_prefers_exact_then_queued_root() {
    let mut f = Fixture::new();
    let archive = f.a.join("book.zip");
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.seed(&archive, None, manual(0.12));
    }
    f.read_table();
    let key = install_archive_for_fixed(&mut f.app, &archive, "wrapper/inner.zip");
    assert_eq!(key.fallback.as_deref(), Some(archive.as_path()));
    for exact in [None, Some(manual(0.19))] {
        if let Some(state) = exact {
            let _write = VIEW_TRIM_BOOK_WRITES.begin();
            f.seed(&key.exact, key.fallback.as_deref(), state);
        }
        f.read_table();
        activate_fixed(&mut f.app);
        {
            let _write = VIEW_TRIM_BOOK_WRITES.begin();
        }
        let (entered, release) = f.service.hold_worker_for_test();
        entered.recv_timeout(Duration::from_secs(30)).unwrap();
        let receipt = f.service.save_view_trim(ViewTrimWriteBatch {
            book: Some((archive.clone(), None, manual(0.16))),
            pages: vec![],
        });
        assert_eq!(
            f.service.pending_view_trim_book_state(&archive),
            Some(manual(0.16))
        );
        deactivate_fixed(&mut f.app);
        let restored = f.app.view_trim_current_book_state();
        release.send(()).unwrap();
        receipt
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap();
        assert_eq!(restored, exact.unwrap_or_else(|| manual(0.16)));
        assert_eq!(f.service.pending_view_trim_book_state(&archive), None);
        f.read_table();
    }
    f.finish();
}

#[test]
fn trim1396_06_rename_keeps_old_context_and_unknown_book_reads_db() {
    use crate::rename_key_migration::{acquire_store_maintenance, migrate_book_paths_at};
    let mut f = Fixture::new();
    let a = f.a.clone();
    let old = f
        .app
        .build_window_context_for_test(139609, |app| install_normal(app, &a));
    let renamed = f.app.tmp.path().join("trim1396-renamed");
    std::fs::rename(&a, &renamed).unwrap();
    let data = f.app.tmp.path().to_owned();
    {
        let guard = acquire_store_maintenance(&data, &[]).unwrap();
        let report = migrate_book_paths_at(&data, &[(a, renamed.clone())], &[], &guard);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }
    install_normal(&mut f.app, &renamed);
    f.app.set_view_trim_editor_state(0, manual(0.07), false);
    f.app.fullscreen_idx = None;
    activate_fixed(&mut f.app);
    assert!(!f.app.view_trim_source_controls_ready(0));
    deactivate_fixed(&mut f.app);
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.20));
    f.read_table();
    assert!(
        !f.app
            .view_trim_books
            .rows
            .contains_key(&crate::path_key::normalize(&f.a))
    );
    assert_eq!(
        f.app
            .view_trim_books
            .rows
            .get(&crate::path_key::normalize(&renamed)),
        Some(&manual(0.20))
    );
    f.app
        .with_viewer_context_state(old, |app| {
            assert_eq!(app.view_trim_current_book_state(), manual(0.20));
        })
        .unwrap();
    f.finish();
}

#[test]
fn trim1396_07_publication_to_normal_and_other_result_context_keeps_draft() {
    let mut f = Fixture::new();
    let a = f.a.clone();
    let rows = f.rows();
    let normal = f
        .app
        .build_window_context_for_test(139601, |app| install_normal(app, &a));
    let result = f.app.build_window_context_for_test(139602, |app| {
        adopt_rows(app, ExtractedSurface::Collection, rows.clone())
    });
    adopt_rows(
        &mut f.app,
        ExtractedSurface::Search(TopLevelSearchView::Global),
        rows,
    );
    f.app
        .with_viewer_context_state(result, |app| {
            app.set_view_trim_editor_state(0, manual(0.16), true)
        })
        .unwrap();
    f.app.set_view_trim_editor_state(0, manual(0.15), true);
    f.app.persist_pending_view_trim_state();
    f.app
        .with_viewer_context_state(normal, |app| assert_single(app, 0, 0.15))
        .unwrap();
    f.app
        .with_viewer_context_state(result, |app| {
            assert_single(app, 0, 0.16);
            assert!(app.view_trim_save_pending.is_pending());
            app.persist_pending_view_trim_state();
        })
        .unwrap();
    assert_single(&f.app, 0, 0.16);
    assert_eq!(f.reopen(&a, None), manual(0.16));
    f.finish();
}

#[test]
fn trim1396_07_collection_root_detached_installs_prepared_page_edits() {
    use crate::app::top_level_grid_view::CollectionGridLoadState;
    let mut f = Fixture::new();
    let path = f.a.join("01.png");
    let key = crate::edit_source::page_key_for_grid_item(&GridItem::Image(path.clone())).unwrap();
    let page = ViewTrimPageOverride::from_margins(ViewTrimMargins {
        left: 0.17,
        ..Default::default()
    });
    f.app
        .view_trim_db
        .as_ref()
        .unwrap()
        .set_page_override(&key, page)
        .unwrap();
    crate::app::tests::install_collection_item_for_detached_plan(
        &mut f.app,
        &path,
        crate::collection_store::CollectionResolvedKind::Image,
    );
    f.app.page_identity_index = Arc::new(PreparedPageIdentityIndex::prepare(
        &f.app.items,
        None,
        f.app.settings.file_type_visibility.clone(),
    ));
    let edits = PageEditSnapshot::load_and_project_stable(
        &f.app.items,
        PageEditAvailability::for_app(&f.app),
        &AtomicBool::new(false),
    )
    .unwrap()
    .unwrap();
    let session = f.app.top_level_grid_view.collection_session_mut().unwrap();
    let CollectionGridLoadState::Ready(presentation) = &mut session.load else {
        panic!("collection not ready")
    };
    Arc::make_mut(presentation).page_edit_snapshot = Some(Arc::new(edits.snapshot));
    let plan = f.app.detached_collection_root_image_open_plan(0).unwrap();
    assert!(f.app.start_active_detached_collection_root_image(
        plan,
        &egui::Context::default(),
        None,
        None
    ));
    f.app
        .with_active_viewer_context(|active| {
            assert_eq!(active.view_trim_page_overrides.get(&0), Some(&page));
            assert_single(active, 0, 0.17);
        })
        .unwrap();
    f.finish();
}

#[test]
fn trim1396_08_fifo_read_merges_later_save_and_discards_old_generation() {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let a = f.a.clone();
    let normal = f
        .app
        .build_window_context_for_test(139603, |app| install_normal(app, &a));
    let rows = f.rows();
    adopt_rows(&mut f.app, ExtractedSurface::Collection, rows);
    // A mutation outside the publication boundary makes the read stale.
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.app
            .view_trim_db
            .as_ref()
            .unwrap()
            .set_book_state(&f.a, None, manual(0.14))
            .unwrap();
    }
    let (entered, release) = f.service.hold_worker_for_test();
    entered.recv_timeout(Duration::from_secs(30)).unwrap();
    f.app.poll_view_trim_books(&ctx);
    assert!(!f.app.view_trim_source_controls_ready(0));
    crate::ui_helpers::panel_slider::begin_panel_slider_recording();
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(460.0, 680.0),
            )),
            ..Default::default()
        },
        |ui| {
            f.app
                .draw_view_trim_controls(ui, &ctx, 0, SpreadPair::Single, 420.0, 640.0)
        },
    )
    .drop_without_applying_deltas();
    let records = crate::ui_helpers::panel_slider::take_panel_slider_records();
    assert!(!records.is_empty());
    assert!(records.iter().all(|record| !record.enabled));
    assert!(!f.app.view_trim_save_pending.is_pending());
    // Ordinary books can save even while the table waits, and that save is newer
    // than the FIFO read. Resetting to the default deletes the DB row.
    f.app
        .with_viewer_context_state(normal, |app| {
            app.set_view_trim_editor_state(0, ViewTrimBookState::default(), true);
            app.persist_pending_view_trim_state();
        })
        .unwrap();
    release.send(()).unwrap();
    f.fence();
    f.app.poll_view_trim_books(&ctx);
    assert_eq!(
        f.app.view_trim_book_state_for_idx(0),
        ViewTrimBookState::default()
    );
    assert!(f.app.view_trim_source_controls_ready(0));
    // Remote receipt may be abandoned. The worker still advances the dedicated epoch.
    let reply = f.service.set_view_trim_book(
        SpreadContainerKey {
            exact: a.clone(),
            fallback: None,
        },
        manual(0.16),
        Default::default(),
    );
    drop(reply);
    f.fence();
    assert!(!f.app.view_trim_source_controls_ready(0));
    f.read_table();
    assert_single(&f.app, 0, 0.16);
    // A read that was already queued when a bulk mutation started is rejected.
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
    }
    let (entered, release) = f.service.hold_worker_for_test();
    entered.recv_timeout(Duration::from_secs(30)).unwrap();
    f.app.poll_view_trim_books(&ctx);
    {
        let _write = VIEW_TRIM_BOOK_WRITES.begin();
        f.app
            .view_trim_db
            .as_ref()
            .unwrap()
            .set_book_state(&a, None, manual(0.18))
            .unwrap();
    }
    release.send(()).unwrap();
    f.fence();
    f.app.poll_view_trim_books(&ctx);
    assert!(!f.app.view_trim_source_controls_ready(0));
    f.read_table();
    assert_single(&f.app, 0, 0.18);
    f.finish();
}

#[test]
fn trim1396_08_detached_batch_keeps_table_stale_until_write_and_purge() {
    let mut f = Fixture::new();
    let rows = f.rows();
    adopt_rows(&mut f.app, ExtractedSurface::Collection, rows);
    f.app.set_view_trim_editor_state(0, manual(0.14), true);
    let detached = f.app.take_pending_view_trim_transfer().unwrap();
    assert!(!f.app.view_trim_source_controls_ready(0));
    f.app.poll_view_trim_books(&egui::Context::default());
    assert_single(&f.app, 0, 0.14);
    detached
        .detached_write()
        .write_at(f.app.tmp.path())
        .unwrap();
    drop(detached);
    f.read_table();
    assert_single(&f.app, 0, 0.14);
    let _report =
        crate::rename_key_migration::purge_removed_paths_at(f.app.tmp.path(), &[f.a.clone()], &[]);
    assert!(!f.app.view_trim_source_controls_ready(0));
    f.read_table();
    assert_eq!(
        f.app.view_trim_book_state_for_idx(0),
        ViewTrimBookState::default()
    );
    f.finish();
}

#[test]
fn trim1396_08_restore_transfer_preserves_current_book_state() {
    let mut f = Fixture::new();
    install_normal(&mut f.app, &f.a);
    f.app.set_view_trim_editor_state(0, manual(0.14), true);
    let pending = f.app.take_pending_view_trim_transfer().unwrap();
    // A newer in-memory value in the same ordinary book must survive restoration.
    f.app.set_view_trim_editor_state(0, manual(0.16), false);
    f.app.restore_pending_view_trim_transfer(pending);
    assert_eq!(
        f.app.pending_view_trim_book().map(|(key, _)| key.exact),
        Some(f.a.clone())
    );
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.16));
    let pending = f.app.take_pending_view_trim_transfer().unwrap();

    // A failed transfer may return after another book has been opened.
    install_normal(&mut f.app, &f.b);
    let current = preference(ViewTrimBookPreference::None);
    assert_eq!(f.app.view_trim_current_book_state(), current);
    f.app.restore_pending_view_trim_transfer(pending);
    assert_eq!(f.app.view_trim_current_book_state(), current);
    assert_eq!(f.app.view_trim_book_state_for_idx(0), current);
    assert_eq!(
        f.app.pending_view_trim_book(),
        Some((
            SpreadContainerKey {
                exact: f.a.clone(),
                fallback: None
            },
            manual(0.16)
        ))
    );
    f.app.persist_pending_view_trim_state();
    assert_eq!(f.reopen(&f.a, None), manual(0.16));
    assert_eq!(f.reopen(&f.b, None), current);
    assert_eq!(f.app.view_trim_current_book_state(), current);
    f.finish();
}

#[test]
fn trim1396_08_store_copy_rename_import_zip_and_cleanup_reload_table() {
    use crate::rename_key_migration::{
        StoreCopyPathMapping, acquire_store_maintenance, copy_stores_at, migrate_book_paths_at,
    };
    let mut f = Fixture::new();
    let data = f.app.tmp.path().to_owned();
    let copied = data.join("trim1396-copied");
    let renamed = data.join("trim1396-renamed");
    std::fs::create_dir(&copied).unwrap();
    let rows = f.rows();
    adopt_rows(&mut f.app, ExtractedSurface::Collection, rows);
    let copy = copy_stores_at(&data, &[StoreCopyPathMapping::exact(&f.a, &copied)]);
    assert!(copy.errors.is_empty(), "{:?}", copy.errors);
    assert!(!f.app.view_trim_source_controls_ready(0));
    f.read_table();
    assert_eq!(
        f.app
            .view_trim_books
            .rows
            .get(&crate::path_key::normalize(&copied)),
        Some(&manual(0.20))
    );
    std::fs::rename(&copied, &renamed).unwrap();
    {
        let guard = acquire_store_maintenance(&data, &[]).unwrap();
        let report =
            migrate_book_paths_at(&data, &[(copied.clone(), renamed.clone())], &[], &guard);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
    }
    f.read_table();
    assert!(
        !f.app
            .view_trim_books
            .rows
            .contains_key(&crate::path_key::normalize(&copied))
    );
    assert_eq!(
        f.app
            .view_trim_books
            .rows
            .get(&crate::path_key::normalize(&renamed)),
        Some(&manual(0.20))
    );

    // Use the real container import codec and attached transaction, including a
    // value that differs from the live table after the export.
    let cancel = AtomicBool::new(false);
    crate::metadata_transfer::export_at(&data, &f.a, false, &cancel, |_| {}).unwrap();
    f.app.set_view_trim_editor_state(0, manual(0.07), true);
    f.app.persist_pending_view_trim_state();
    f.fence();
    import_trim_metadata(&mut f);
    assert!(!f.app.view_trim_source_controls_ready(0));
    f.read_table();
    assert_single(&f.app, 0, 0.20);

    // The common ZIP metadata copy owns the epoch even without an originating context.
    let control = crate::image_folder_zip::ConversionControl::default();
    let manifest = crate::image_folder_zip::prepare_manifest(&f.b, None, &control).unwrap();
    let plan = crate::image_folder_zip_metadata::prepare_metadata(
        &data,
        &manifest,
        false,
        &Default::default(),
        &control,
    )
    .unwrap();
    let published = crate::image_folder_zip::write_zip(&manifest, &control, |_, _| {})
        .unwrap()
        .publish(&manifest, &control)
        .unwrap();
    crate::image_folder_zip_metadata::apply_metadata(&data, &manifest, &plan).unwrap();
    drop(published);
    assert!(!f.app.view_trim_source_controls_ready(0));
    f.read_table();
    assert_eq!(
        f.app
            .view_trim_books
            .rows
            .get(&crate::path_key::normalize(&manifest.destination)),
        Some(&preference(ViewTrimBookPreference::None))
    );

    // The normal cleanup scan excludes drive-stripped stores, even for missing books.
    let missing = data.join("trim1396-missing");
    f.service
        .set_view_trim_book(
            SpreadContainerKey {
                exact: missing.clone(),
                fallback: None,
            },
            manual(0.19),
            Default::default(),
        )
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap();
    f.read_table();
    let result = crate::metadata_cleanup::spawn_scan(data.clone(), data.join("books"))
        .rx
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    let crate::metadata_cleanup::WorkerResult::Scan(mut scan) = result else {
        panic!("cleanup scan canceled")
    };
    scan.include_missing_folders = true;
    let missing_key = crate::path_key::normalize(&missing);
    assert!(!scan.candidate_keys().any(|key| key == missing_key.as_str()));
    assert!(scan.excluded.iter().any(|entry| {
        entry.store == "表示トリム"
            && entry.rows > 0
            && entry.reason == "ドライブ文字を保存しないキーから実体を安全に逆引きできないため"
    }));
    let result = crate::metadata_cleanup::spawn_delete(data.clone(), data.join("books"), scan)
        .rx
        .recv_timeout(Duration::from_secs(30))
        .unwrap();
    let crate::metadata_cleanup::WorkerResult::Delete(delete) = result else {
        panic!("cleanup did not return")
    };
    assert!(delete.errors.is_empty(), "{:?}", delete.errors);
    f.read_table();
    assert_eq!(f.reopen(&missing, None), manual(0.19));
    assert_eq!(
        f.app.view_trim_books.rows.get(&missing_key),
        Some(&manual(0.19))
    );
    f.finish();
}

#[test]
fn trim1396_09_ordinary_book_panel_does_not_wait_for_shared_table() {
    let mut f = Fixture::new();
    let _write = VIEW_TRIM_BOOK_WRITES.begin();
    assert!(f.app.view_trim_source_controls_ready(0));
    assert_eq!(f.app.view_trim_book_state_for_idx(0), prior_state());
    f.app.fullscreen_idx = Some(0);
    click_trim(&mut f.app, 0, SpreadPair::Single, "手動設定");
    assert_eq!(
        f.app.view_trim_current_book_state().preference,
        ViewTrimBookPreference::Manual
    );
    drop(_write);
    f.finish();
}

// Regression 1.1466: exercise the actual row-adoption and save service boundaries.
fn trim1466_write_zip(path: &Path, entries: &[&str]) {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 12)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for entry in entries {
        zip.start_file(*entry, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zip, png.get_ref()).unwrap();
    }
    zip.finish().unwrap();
}

fn trim1466_settle(app: &mut App, ctx: &egui::Context) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        app.poll_open_path_classification(ctx);
        app.poll_collection_history_transition(ctx);
        app.poll_zip_enumerate();
        app.poll_sidecar_restore(ctx);
        app.poll_book_composition_service_for_test(ctx);
        app.poll_fs_nav_lock(ctx);
        if app.zip_enumerate_pending.is_none()
            && app.top_level_grid_view.open_path_classification().is_none()
            && app
                .top_level_grid_view
                .history_navigation_transition()
                .is_none()
            && !app.sidecar_restore_active()
            && !app.book_composition.is_pending()
            && !app.book_composition_permission.pending()
            && !app.fs_nav_deferred_reopen_wait_active()
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "trim navigation did not settle"
        );
        std::thread::yield_now();
    }
}

fn trim1466_key(archive: &Path, prefix: &str) -> SpreadContainerKey {
    let segments = prefix
        .split('/')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    crate::spread_db::container_key_with_fallback(archive, &segments)
}

fn trim1466_open_zip(
    f: &mut Fixture,
    ctx: &egui::Context,
    entries: &[&str],
    a: &str,
    b: &str,
) -> (PathBuf, SpreadContainerKey, SpreadContainerKey) {
    let archive = f.app.tmp.path().join("trim1466.zip");
    trim1466_write_zip(&archive, entries);
    let a = trim1466_key(&archive, a);
    let b = trim1466_key(&archive, b);
    f.seed(&a.exact, a.fallback.as_deref(), manual(0.04));
    f.seed(&b.exact, b.fallback.as_deref(), manual(0.09));
    f.app.indexer_init = crate::app::IndexerInit::Unavailable;
    f.app.settings.detached_viewer_open_images_in_window = false;
    f.app.settings.auto_fullscreen_zip_pdf = false;
    assert!(matches!(
        f.app
            .load_folder_or_convert_archive_with_auto_fullscreen(archive.clone(), false),
        crate::app::FolderOpenOutcome::Loaded | crate::app::FolderOpenOutcome::Classifying
    ));
    trim1466_settle(&mut f.app, ctx);
    assert_eq!(f.app.current_folder.as_deref(), Some(archive.as_path()));
    assert!(f.app.fullscreen_idx.is_none());
    (archive, a, b)
}

fn trim1466_open_level(app: &mut App, ctx: &egui::Context, prefix: &str) {
    let mut level = String::new();
    for segment in prefix.split('/').filter(|segment| !segment.is_empty()) {
        level.push_str(segment);
        level.push('/');
        app.zip_nav_enter(&level);
        trim1466_settle(app, ctx);
    }
    let idx = app
        .items
        .iter()
        .position(|item| matches!(item, GridItem::ZipImage { .. }))
        .unwrap();
    app.open_fullscreen(idx, crate::app::HistoryTrigger::UserChosen);
    trim1466_settle(app, ctx);
    assert_eq!(app.fullscreen_idx, Some(idx));
}

fn trim1466_draft(app: &mut App, saved: ViewTrimBookState) -> (String, ViewTrimPageOverride) {
    let idx = app.fullscreen_idx.unwrap();
    assert!(app.view_trim_prepare_draft(idx));
    app.set_view_trim_editor_state(idx, saved, true);
    let page = ViewTrimPageOverride::from_margins(ViewTrimMargins {
        top: 0.13,
        ..Default::default()
    });
    app.view_trim_page_overrides.insert(idx, page);
    app.view_trim_dirty_page_overrides.insert(idx);
    app.sync_prepared_page_edit_key_for_idx(idx);
    assert!(app.view_trim_save_pending.is_pending());
    (app.page_path_key(idx).unwrap(), page)
}

fn trim1466_assert_saved(
    f: &Fixture,
    source: &SpreadContainerKey,
    destination: &SpreadContainerKey,
    page: &(String, ViewTrimPageOverride),
    expected: ViewTrimBookState,
    destination_page: Option<(usize, &str, ViewTrimPageOverride)>,
) {
    assert_eq!(f.reopen(&source.exact, None), manual(0.17), "source book");
    assert_eq!(
        f.reopen(&destination.exact, None),
        expected,
        "destination book"
    );
    assert_eq!(
        f.app.spread_container_key_with_fallback().as_ref(),
        Some(destination)
    );
    assert_eq!(
        f.app.view_trim_current_book_state(),
        expected,
        "destination display"
    );
    assert!(!f.app.view_trim_save_pending.is_pending());
    assert!(f.app.view_trim_dirty_page_overrides.is_empty());
    let db = ViewTrimDb::open_at(&f.app.tmp.path().join("view_trim.db")).unwrap();
    assert_eq!(
        db.get_page_override(&page.0),
        Some(page.1),
        "departing page"
    );
    if let Some((idx, key, _)) = destination_page {
        assert_eq!(f.app.page_path_key(idx).as_deref(), Some(key));
    }
    for idx in 0..f.app.items.len() {
        if let Some(key) = f.app.page_path_key(idx) {
            assert_ne!(key, page.0);
            let expected = destination_page
                .filter(|(row, _, _)| *row == idx)
                .map(|(_, _, value)| value);
            assert_eq!(
                db.get_page_override(&key),
                expected,
                "destination page {key}"
            );
            assert_eq!(
                f.app.view_trim_page_overrides.get(&idx).copied(),
                expected,
                "destination page in memory {key}"
            );
        }
    }
}

fn trim1466_dfs(forward: bool, slideshow: bool) {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (archive, a, b) = trim1466_open_zip(
        &mut f,
        &ctx,
        &["A/01.png", "A/02.png", "B/01.png", "B/02.png"],
        "A",
        "B",
    );
    let (source, destination, prefix, expected) = if forward {
        (&a, &b, "A", manual(0.09))
    } else {
        (&b, &a, "B", manual(0.04))
    };
    trim1466_open_level(&mut f.app, &ctx, prefix);
    assert_eq!(
        f.app.spread_container_key_with_fallback().as_ref(),
        Some(source)
    );
    assert_eq!(
        f.app.view_trim_current_book_state(),
        if forward { manual(0.04) } else { manual(0.09) }
    );
    let idx = f.app.fullscreen_idx.unwrap();
    assert_eq!(idx, 0);
    let destination_entry = if forward { "B/01.png" } else { "A/01.png" };
    let destination_page_key = crate::adjustment_db::zip_entry_key(&archive, destination_entry);
    let destination_override = ViewTrimPageOverride::from_margins(ViewTrimMargins {
        left: 0.08,
        ..Default::default()
    });
    f.service
        .save_view_trim(ViewTrimWriteBatch {
            book: None,
            pages: vec![(destination_page_key.clone(), destination_override)],
        })
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap();
    let destination_page = Some((idx, destination_page_key.as_str(), destination_override));
    let page = trim1466_draft(&mut f.app, manual(0.17));
    assert!(
        f.app
            .zip_nav_dfs_fullscreen((!slideshow).then_some(&ctx), idx, forward)
    );
    // The real save and destination hydration happen in the row install, before
    // the deferred reader opens the new page.
    trim1466_assert_saved(&f, source, destination, &page, expected, destination_page);
    trim1466_settle(&mut f.app, &ctx);
    trim1466_assert_saved(&f, source, destination, &page, expected, destination_page);
    f.finish();
}

#[test]
fn trim1466_ctrl_down_preserves_destination_book() {
    trim1466_dfs(true, false);
}

#[test]
fn trim1466_ctrl_up_preserves_destination_book() {
    trim1466_dfs(false, false);
}

#[test]
fn trim1466_slideshow_preserves_destination_book() {
    trim1466_dfs(true, true);
}

#[test]
fn trim1466_bookmark_prefix_preserves_destination_book() {
    use crate::book_bookmarks::{BookBookmark, BookContainerKind, PageIdentity};
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (archive, a, b) = trim1466_open_zip(&mut f, &ctx, &["A/01.png", "B/01.png"], "A", "B");
    trim1466_open_level(&mut f.app, &ctx, "A");
    let page = trim1466_draft(&mut f.app, manual(0.17));
    let bookmark = BookBookmark {
        id: 1,
        container_key: crate::book_bookmarks::container_key(&archive),
        container_path: archive,
        container_kind: BookContainerKind::Zip,
        page_identity: PageIdentity::ArchiveEntry("B/01.png".into()),
        page_index_hint: 0,
        created_at_ms: 1,
        title: None,
    };
    assert!(f.app.enter_book_bookmark_archive_prefix(&bookmark));
    assert!(f.app.book_bookmark_item_idx(&bookmark).is_some());
    trim1466_assert_saved(&f, &a, &b, &page, manual(0.09), None);
    trim1466_settle(&mut f.app, &ctx);
    f.finish();
}

fn trim1466_grid_level_change(enter: bool) {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (_, a, b) = trim1466_open_zip(
        &mut f,
        &ctx,
        &["A/01.png", "A/B/01.png", "C/01.png"],
        "A",
        "A/B",
    );
    let (source, destination, prefix, expected) = if enter {
        (&a, &b, "A", manual(0.09))
    } else {
        (&b, &a, "A/B", manual(0.04))
    };
    trim1466_open_level(&mut f.app, &ctx, prefix);
    let page = trim1466_draft(&mut f.app, manual(0.17));
    f.app.close_fullscreen_to_page_list();
    assert!(
        !f.app.view_trim_save_pending.is_pending(),
        "grid close, enter={enter}"
    );
    if enter {
        f.app.zip_nav_enter("A/B/");
    } else {
        assert!(f.app.zip_nav_back());
    }
    trim1466_settle(&mut f.app, &ctx);
    trim1466_assert_saved(&f, source, destination, &page, expected, None);
    f.finish();
}

#[test]
fn trim1466_grid_enter_saves_on_reader_close() {
    trim1466_grid_level_change(true);
}

#[test]
fn trim1466_grid_back_saves_on_reader_close() {
    trim1466_grid_level_change(false);
}

#[test]
fn trim1466_grid_inner_book_activation_saves_on_reader_close() {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (_, a, b) = trim1466_open_zip(
        &mut f,
        &ctx,
        &["A/01.png", "A/B/01.png", "C/01.png"],
        "A",
        "A/B",
    );
    trim1466_open_level(&mut f.app, &ctx, "A");
    let page = trim1466_draft(&mut f.app, manual(0.17));
    f.app.close_fullscreen_to_page_list();
    assert!(!f.app.view_trim_save_pending.is_pending());
    let idx = f
        .app
        .items
        .iter()
        .position(|item| {
            matches!(
                item, GridItem::ZipDir { dir_prefix, .. } if dir_prefix == "A/B/"
            )
        })
        .unwrap();
    f.app.settings.auto_fullscreen_zip_pdf = true;
    f.app.selected = Some(idx);
    assert_eq!(
        f.app.activate_main_zipdir(idx, &ctx),
        crate::app::ZipDirActivationOutcome::BookRequested
    );
    trim1466_settle(&mut f.app, &ctx);
    trim1466_assert_saved(&f, &a, &b, &page, manual(0.09), None);
    f.finish();
}

#[test]
fn trim1466_chosen_list_return_saves_before_changing_level() {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (_, a, b) = trim1466_open_zip(&mut f, &ctx, &["01.png", "A/01.png", "B/01.png"], "A", "");
    let idx = f
        .app
        .items
        .iter()
        .position(|item| {
            matches!(
                item, GridItem::ZipDir { dir_prefix, .. } if dir_prefix == "A/"
            )
        })
        .unwrap();
    f.app.settings.auto_fullscreen_zip_pdf = true;
    f.app.selected = Some(idx);
    assert_eq!(
        f.app.activate_main_zipdir(idx, &ctx),
        crate::app::ZipDirActivationOutcome::BookRequested
    );
    trim1466_settle(&mut f.app, &ctx);
    let page = trim1466_draft(&mut f.app, manual(0.17));
    f.app.handle_fullscreen_close_request();
    let nav = f
        .app
        .take_pending_return_to_parent_nav()
        .expect("chosen list return");
    assert!(matches!(
        &nav,
        crate::ui_main::AddressBarNav::ZipListReturn(_)
    ));
    assert!(f.app.apply_fullscreen_close_nav_immediate(nav));
    trim1466_settle(&mut f.app, &ctx);
    trim1466_assert_saved(&f, &a, &b, &page, manual(0.09), None);
    f.finish();
}

#[test]
fn trim1466_required_page_after_visible_adoption() {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (archive, a, b) = trim1466_open_zip(&mut f, &ctx, &["A/01.png", "B/01.png"], "A", "B");
    trim1466_open_level(&mut f.app, &ctx, "A");
    let page = trim1466_draft(&mut f.app, manual(0.17));
    // Required targets resolve after the physical listing's close/adoption.
    assert!(
        f.app.prepare_required_fullscreen_navigation(
            &ctx,
            crate::app::FsNavigationPurpose::Ordinary,
        )
    );
    assert!(!f.app.view_trim_save_pending.is_pending());
    f.app.finish_required_fullscreen_load(
        crate::snapshot::SnapshotTarget::ZipImage {
            zip_path: archive,
            entry_name: "B/01.png".into(),
        },
        crate::app::HistoryTrigger::UserChosen,
    );
    trim1466_settle(&mut f.app, &ctx);
    let idx = f.app.fullscreen_idx.expect("required page");
    assert!(
        matches!(&f.app.items[idx], GridItem::ZipImage { entry_name, .. } if entry_name == "B/01.png")
    );
    trim1466_assert_saved(&f, &a, &b, &page, manual(0.09), None);
    f.finish();
}

#[test]
fn trim1466_branch_only_archive_after_reader_close() {
    use crate::app::book_composition_permission::BookDfsContinuation;
    use crate::app::{ArchiveBookEntry, BookOpenPosition, FullscreenNavTarget};
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (_, a, b) = trim1466_open_zip(&mut f, &ctx, &["A/01.png", "B/01.png"], "A", "B");
    trim1466_open_level(&mut f.app, &ctx, "A");
    let page = trim1466_draft(&mut f.app, manual(0.17));
    f.app.close_fullscreen_to_page_list();
    assert!(!f.app.view_trim_save_pending.is_pending());
    assert!(f.app.zip_nav_back());
    trim1466_settle(&mut f.app, &ctx);
    // A branch-only level contains no editable page. The previous reader has
    // already been saved by the close/adoption boundary.
    assert!(matches!(
        f.app.find_fullscreen_nav_target_filtered_at(
            true,
            ArchiveBookEntry::Dfs(BookDfsContinuation::Navigation { forward: false }),
            &BookOpenPosition::Last,
        ),
        Some(FullscreenNavTarget::ArchiveBook(_))
    ));
    trim1466_assert_saved(&f, &a, &b, &page, manual(0.09), None);
    trim1466_settle(&mut f.app, &ctx);
    f.finish();
}

#[test]
fn trim1466_reload_saves_before_prepared_zip_nav_adoption() {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (_, a, b) = trim1466_open_zip(&mut f, &ctx, &["A/01.png", "B/01.png"], "A", "B");
    trim1466_open_level(&mut f.app, &ctx, "A");
    let page = trim1466_draft(&mut f.app, manual(0.17));
    f.app.reload_current_folder_preserving_override();
    trim1466_settle(&mut f.app, &ctx);
    assert!(!f.app.view_trim_save_pending.is_pending());
    assert_eq!(
        f.app.spread_container_key_with_fallback().as_ref(),
        Some(&a)
    );
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.17));
    assert!(f.app.zip_nav_back());
    trim1466_settle(&mut f.app, &ctx);
    f.app.zip_nav_enter("B/");
    trim1466_settle(&mut f.app, &ctx);
    trim1466_assert_saved(&f, &a, &b, &page, manual(0.09), None);
    f.finish();
}

#[test]
fn trim1466_same_book_preserves_converted_archive_identity_route() {
    for direct_cache in [true, false] {
        let mut f = Fixture::new();
        let source = f.app.tmp.path().join("trim1466-source.7z");
        std::fs::write(&source, b"original source").unwrap();
        let cache = f.app.archive_cache_db.as_ref().unwrap().clone();
        let cached = cache.reserve_cache_zip_path(&source).unwrap();
        trim1466_write_zip(&cached, &["A/01.png", "A/02.png"]);
        let metadata = std::fs::metadata(&source).unwrap();
        cache
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&metadata),
                metadata.len() as i64,
                crate::archive_converter::ArchiveFormat::SevenZ,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                2,
                false,
            )
            .unwrap();
        let key = install_archive_for_fixed(&mut f.app, &cached, "A");
        assert!(crate::archive_cache::is_under_cache_root(&cached));
        let expected = if direct_cache {
            cached.clone()
        } else {
            f.app.archive_source_override = Some(source.clone());
            // The already opened ordinary book still owns its original alias even
            // if the backing conversion becomes stale while the viewer is open.
            std::fs::write(&source, b"original source was changed").unwrap();
            source
        };
        f.app.content_identity_recorder =
            crate::content_identity::ContentIdentityRecorder::spawn_at_for_test(
                f.app.tmp.path().join("trim1466-cache-identity.db"),
            );
        f.app.set_view_trim_editor_state(0, manual(0.17), true);
        f.app.persist_pending_view_trim_state();
        let entry = f
            .app
            .content_identity_recorder
            .as_ref()
            .unwrap()
            .recv_update_for_test(Duration::from_secs(30))
            .unwrap();
        assert_eq!(
            entry.file_key,
            crate::path_key::normalize_keep_drive(&expected),
            "direct_cache={direct_cache}"
        );
        assert_eq!(f.reopen(&key.exact, None), manual(0.17));
        assert!(!f.app.view_trim_save_pending.is_pending());
        f.finish();
    }
}

#[test]
fn trim1466_physical_folder_install_saves_departing_book() {
    let mut f = Fixture::new();
    let a = f.a.clone();
    let b = f.b.clone();
    f.app.load_folder(a.clone());
    f.app.finish_physical_navigation_for_test();
    f.seed(&b, None, manual(0.09));
    f.app
        .open_fullscreen(0, crate::app::HistoryTrigger::UserChosen);
    let page = trim1466_draft(&mut f.app, manual(0.17));
    f.app.load_folder(b.clone());
    f.app.finish_physical_navigation_for_test();
    trim1466_assert_saved(
        &f,
        &SpreadContainerKey {
            exact: a,
            fallback: None,
        },
        &SpreadContainerKey {
            exact: b,
            fallback: None,
        },
        &page,
        manual(0.09),
        None,
    );
    f.finish();
}

#[test]
fn trim1466_pages_only_without_book_key() {
    let mut f = Fixture::new();
    let before = f
        .service
        .read_view_trim_books(&egui::Context::default())
        .unwrap()
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap();
    f.app.current_folder = None;
    assert!(f.app.view_trim_editor_book_key(0).is_none());
    f.app.fullscreen_idx = Some(0);
    let page = trim1466_draft(&mut f.app, manual(0.17));
    assert!(matches!(
        f.app.view_trim_save_pending,
        PendingViewTrimSave::PagesOnly
    ));
    f.app.persist_pending_view_trim_state();
    let after = f
        .service
        .read_view_trim_books(&egui::Context::default())
        .unwrap()
        .recv_timeout(Duration::from_secs(30))
        .unwrap()
        .unwrap();
    assert_eq!(before, after);
    let db = ViewTrimDb::open_at(&f.app.tmp.path().join("view_trim.db")).unwrap();
    assert_eq!(db.get_page_override(&page.0), Some(page.1));
    assert!(!f.app.view_trim_save_pending.is_pending());
    f.finish();
}

#[test]
fn trim1466_same_book_page_move_saves_latest_editor_state() {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (_, a, b) = trim1466_open_zip(
        &mut f,
        &ctx,
        &["A/01.png", "A/02.png", "B/01.png"],
        "A",
        "B",
    );
    trim1466_open_level(&mut f.app, &ctx, "A");
    let page = trim1466_draft(&mut f.app, manual(0.17));
    f.app.set_view_trim_editor_state(0, manual(0.18), false);
    assert_eq!(
        f.app.pending_view_trim_book(),
        Some((a.clone(), manual(0.18)))
    );
    f.app
        .open_fullscreen(1, crate::app::HistoryTrigger::UserChosen);
    trim1466_settle(&mut f.app, &ctx);
    assert_eq!(f.app.fullscreen_idx, Some(1));
    assert_eq!(f.reopen(&a.exact, a.fallback.as_deref()), manual(0.18));
    assert_eq!(f.reopen(&b.exact, b.fallback.as_deref()), manual(0.09));
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.18));
    assert!(!f.app.view_trim_save_pending.is_pending());
    let db = ViewTrimDb::open_at(&f.app.tmp.path().join("view_trim.db")).unwrap();
    assert_eq!(db.get_page_override(&page.0), Some(page.1));
    f.finish();
}

#[test]
fn trim1466_pending_book_survives_metadata_import_refresh() {
    use crate::app::metadata_import_refresh::{ContainerStateResult, ContextResult};
    let mut f = Fixture::new();
    let a = f.a.clone();
    install_normal(&mut f.app, &a);
    let page = trim1466_draft(&mut f.app, manual(0.17));
    let imported = manual(0.12);
    f.seed(&a, None, imported);
    let result = ContextResult {
        context_id: f.app.projected_viewer_context_id(),
        items_generation: f.app.items_generation,
        rating_cache: None,
        tags_cache: None,
        current_rating: None,
        page_state: None,
        folder_pin_map: None,
        folder_pin_materializations: None,
        video_pin_blobs: None,
        video_items: None,
        container_state: Some(ContainerStateResult {
            spread: None,
            final_cover_spread_preference: Default::default(),
            singleton_spread_endpoint_preferences: Default::default(),
            page_alone_preferences: Default::default(),
            view_trim: ViewTrimDb::open_at(&f.app.tmp.path().join("view_trim.db"))
                .unwrap()
                .load_book_preference_with_fallback(&a, None),
        }),
        shift_read: None,
    };
    assert!(
        f.app
            .apply_current_metadata_import_terminal_result(result, Default::default())
    );
    assert_eq!(f.app.view_trim_current_book_state(), imported);
    assert_eq!(f.app.pending_view_trim_book().unwrap().1, imported);
    f.app.persist_pending_view_trim_state();
    assert_eq!(f.reopen(&a, None), imported);
    let db = ViewTrimDb::open_at(&f.app.tmp.path().join("view_trim.db")).unwrap();
    assert_eq!(db.get_page_override(&page.0), Some(page.1));
    assert!(!f.app.view_trim_save_pending.is_pending());
    f.finish();
}

#[test]
fn trim1466_restored_departing_book_records_original_identity() {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let (archive, a, _) = trim1466_open_zip(&mut f, &ctx, &["A/01.png", "B/01.png"], "A", "B");
    trim1466_open_level(&mut f.app, &ctx, "A");
    let idx = f.app.fullscreen_idx.unwrap();
    f.app.set_view_trim_editor_state(idx, manual(0.17), true);
    let pending = f.app.take_pending_view_trim_transfer().unwrap();
    f.app.close_fullscreen_to_page_list();
    let second = f.app.tmp.path().join("trim1466-second.zip");
    trim1466_write_zip(&second, &["01.png"]);
    assert!(matches!(
        f.app
            .load_folder_or_convert_archive_with_auto_fullscreen(second.clone(), false),
        crate::app::FolderOpenOutcome::Loaded | crate::app::FolderOpenOutcome::Classifying
    ));
    trim1466_settle(&mut f.app, &ctx);
    assert_eq!(f.app.current_folder.as_deref(), Some(second.as_path()));
    f.app.content_identity_recorder =
        crate::content_identity::ContentIdentityRecorder::spawn_at_for_test(
            f.app.tmp.path().join("trim1466-identity.db"),
        );
    f.app.restore_pending_view_trim_transfer(pending);
    f.app.persist_pending_view_trim_state();
    let entry = f
        .app
        .content_identity_recorder
        .as_ref()
        .unwrap()
        .recv_update_for_test(Duration::from_secs(30))
        .unwrap();
    assert_eq!(
        entry.file_key,
        crate::path_key::normalize_keep_drive(&archive)
    );
    assert_eq!(f.reopen(&a.exact, a.fallback.as_deref()), manual(0.17));
    assert!(!f.app.view_trim_save_pending.is_pending());
    f.finish();
}

fn trim1466_converted_archive_identity_after_navigation(
    direct_cache: bool,
    stale_source: bool,
    reload: bool,
) {
    let mut f = Fixture::new();
    let ctx = egui::Context::default();
    let source = f.app.tmp.path().join("trim1466-navigation-source.7z");
    std::fs::write(&source, b"original source").unwrap();
    let cache = f.app.archive_cache_db.as_ref().unwrap().clone();
    let cached = cache.reserve_cache_zip_path(&source).unwrap();
    let entries = ["A/01.png", "A/02.png", "B/01.png", "B/02.png"];
    trim1466_write_zip(&cached, &entries);
    // A real cache enumeration requires a complete origin manifest. These
    // directory levels are plain directories in the converted archive.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&cached)
        .unwrap();
    let mut zip = zip::ZipWriter::new_append(file).unwrap();
    let manifest = crate::archive_origin::ArchiveOriginManifest {
        version: 1,
        images: entries
            .iter()
            .map(|name| ((*name).to_owned(), Vec::new()))
            .collect(),
    };
    zip.start_file(
        crate::archive_origin::MANIFEST_ENTRY,
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    std::io::Write::write_all(&mut zip, &serde_json::to_vec(&manifest).unwrap()).unwrap();
    zip.finish().unwrap();
    let metadata = std::fs::metadata(&source).unwrap();
    cache
        .record(
            &source,
            crate::ui_helpers::mtime_secs(&metadata),
            metadata.len() as i64,
            crate::archive_converter::ArchiveFormat::SevenZ,
            &cached,
            std::fs::metadata(&cached).unwrap().len() as i64,
            entries.len() as u32,
            false,
        )
        .unwrap();
    assert!(crate::archive_cache::is_under_cache_root(&cached));
    let a = trim1466_key(&cached, "A");
    let b = trim1466_key(&cached, "B");
    f.seed(&a.exact, a.fallback.as_deref(), manual(0.04));
    f.seed(&b.exact, b.fallback.as_deref(), manual(0.09));
    f.app.indexer_init = crate::app::IndexerInit::Unavailable;
    f.app.settings.detached_viewer_open_images_in_window = false;
    f.app.settings.auto_fullscreen_zip_pdf = false;

    let alias = (!direct_cache).then_some(source.as_path());
    let input_seq = f.app.input_seq;
    f.app.load_zip_as_folder_with_prepared_enumeration(
        cached.clone(),
        input_seq,
        None,
        if direct_cache {
            crate::app::ZipCacheRouting::Lookup
        } else {
            crate::app::ZipCacheRouting::ProvenBacking
        },
        alias,
        crate::app::StartupListIntent::ExplicitList,
    );
    trim1466_settle(&mut f.app, &ctx);
    assert_eq!(f.app.current_folder.as_deref(), Some(cached.as_path()));
    assert_eq!(f.app.archive_source_override.as_deref(), alias);
    trim1466_open_level(&mut f.app, &ctx, "A");
    assert_eq!(
        f.app.spread_container_key_with_fallback().as_ref(),
        Some(&a)
    );
    assert_eq!(f.app.view_trim_current_book_state(), manual(0.04));

    if stale_source {
        // The displayed backing and its accepted alias survive this change.
        // Reverse cache lookup must not replace that live identity decision.
        std::fs::write(&source, b"original source was changed").unwrap();
    }
    assert_eq!(
        cache.snapshot_for_cached_zip(&cached).unwrap().is_current(),
        !stale_source,
    );
    let expected = alias.unwrap_or(cached.as_path());
    f.app.content_identity_recorder =
        crate::content_identity::ContentIdentityRecorder::spawn_at_for_test(
            f.app.tmp.path().join("trim1466-navigation-identity.db"),
        );
    let idx = f.app.fullscreen_idx.unwrap();
    // Only the book is dirty. A page write would independently record an
    // identity and could obscure the book's incorrect recording route.
    f.app.set_view_trim_editor_state(idx, manual(0.17), true);
    assert!(f.app.view_trim_save_pending.is_pending());
    assert!(f.app.view_trim_dirty_page_overrides.is_empty());

    if reload {
        // Exercise the enumeration-first refresh route. It clears zip_nav before
        // the installer closes the reader, so the current key temporarily has
        // only the archive root. Reloading the same backing preserves its alias.
        let intent = f.app.current_list_refresh_intent();
        f.app.load_zip_as_folder(cached.clone(), intent);
        assert!(f.app.zip_nav.is_none());
        assert!(f.app.view_trim_save_pending.is_pending());
        assert_eq!(f.app.archive_source_override.as_deref(), alias);
    } else {
        assert!(f.app.zip_nav_dfs_fullscreen(Some(&ctx), idx, true));
    }
    trim1466_settle(&mut f.app, &ctx);

    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    let recorder = f.app.content_identity_recorder.as_ref().unwrap();
    let entry = loop {
        // Navigation may also publish a reading-position observation. Only an
        // Edit record can be evidence for the trim save.
        let update = recorder.recv_update_for_test(
            deadline.saturating_duration_since(std::time::Instant::now()),
        ).unwrap_or_else(|error| panic!(
            "missing trim edit identity: direct_cache={direct_cache}, stale_source={stale_source}, reload={reload}: {error}"
        ));
        if update.last_edit_at > 0 {
            break update;
        }
    };
    assert_eq!(
        entry.file_key,
        crate::path_key::normalize_keep_drive(expected),
        "direct_cache={direct_cache}, stale_source={stale_source}, reload={reload}",
    );
    assert_eq!(f.reopen(&a.exact, None), manual(0.17));
    assert_eq!(f.reopen(&b.exact, None), manual(0.09));
    assert_eq!(
        f.app.spread_container_key_with_fallback().as_ref(),
        Some(if reload { &a } else { &b })
    );
    assert_eq!(
        f.app.view_trim_current_book_state(),
        if reload { manual(0.17) } else { manual(0.09) }
    );
    assert_eq!(f.app.archive_source_override.as_deref(), alias);
    assert!(!f.app.view_trim_save_pending.is_pending());
    f.finish();
}

#[test]
fn trim1466_direct_cache_identity_after_inner_book_move() {
    trim1466_converted_archive_identity_after_navigation(true, false, false);
}

#[test]
fn trim1466_aliased_cache_identity_after_inner_book_move() {
    for stale_source in [false, true] {
        trim1466_converted_archive_identity_after_navigation(false, stale_source, false);
    }
}

#[test]
fn trim1466_direct_cache_identity_after_reload() {
    trim1466_converted_archive_identity_after_navigation(true, false, true);
}

#[test]
fn trim1466_aliased_cache_identity_after_reload() {
    for stale_source in [false, true] {
        trim1466_converted_archive_identity_after_navigation(false, stale_source, true);
    }
}
