use super::*;
use crate::app::{AppTestEnvForTest, setup_app_for_test};
use egui_kittest::{Harness, kittest::Queryable};
use std::time::{Duration, Instant};

fn fixture() -> AppTestEnvForTest {
    let mut app = setup_app_for_test();
    let folder = app.tmp.path().join("rating-color");
    std::fs::create_dir_all(&folder).unwrap();
    for (name, rgb) in [("a", [255, 0, 0]), ("b", [0, 0, 255]), ("c", [255, 0, 0])] {
        image::RgbImage::from_pixel(8, 8, image::Rgb(rgb))
            .save(folder.join(format!("{name}.png")))
            .unwrap();
    }
    app.load_folder_and_finish_for_test(folder);
    assert_eq!(app.items.len(), 3);
    app.rating_cache.extend([(0, 5), (1, 5), (2, 3)]);
    app.settings.rating_filter = [true; 6];
    app.color_filter.set_query_rgb([255, 0, 0]);
    app.color_filter.enabled = true;
    app
}

fn finish_scan(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.color_filter.pending.is_some() {
        assert!(Instant::now() < deadline, "color scan did not finish");
        app.poll_color_scan(ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(app.color_filter.applied_scope_signature.is_some());
}

fn rating_changed(app: &mut App, ctx: &egui::Context) {
    app.finish_listing_filter_changes(
        ctx,
        ListingFilterChanges {
            rating: true,
            ..Default::default()
        },
    );
}

enum FilterBar {
    Toolbar,
    Facet,
}

struct FilterBarState {
    app: AppTestEnvForTest,
    passes: usize,
}

fn filter_bar_harness(app: AppTestEnvForTest, bar: FilterBar) -> Harness<'static, FilterBarState> {
    filter_bar_harness_with_size_and_theme(app, bar, egui::vec2(1800.0, 900.0), None)
}

fn filter_bar_harness_with_size_and_theme(
    mut app: AppTestEnvForTest,
    bar: FilterBar,
    size: egui::Vec2,
    theme: Option<crate::os_theme::ResolvedTheme>,
) -> Harness<'static, FilterBarState> {
    use crate::settings::ToolbarSectionId as TS;
    for &section in TS::default_order() {
        set_toolbar_section_visible(&mut app.settings, section, section == TS::Rating);
    }
    app.settings.toolbar_section_order = vec![TS::Rating];
    app.settings.show_toolbar_facet_filter = true;
    app.settings.show_facet_sort = false;
    let mut builder = crate::test_ui::builder().with_size(size);
    if let Some(theme) = theme {
        builder = builder.with_theme(match theme {
            crate::os_theme::ResolvedTheme::Light => egui::Theme::Light,
            crate::os_theme::ResolvedTheme::Dark => egui::Theme::Dark,
        });
    }
    builder
        .with_context_setup(move |ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            if let Some(theme) = theme {
                crate::os_theme::apply_resolved(ctx, theme);
            }
            ctx.options_mut(|options| options.max_passes = 1.try_into().unwrap());
        })
        .build_ui_state(
            move |root, state: &mut FilterBarState| {
                crate::test_ui::full_viewport_ui(root, |root| match bar {
                    FilterBar::Toolbar => {
                        state.app.render_toolbar(root);
                    }
                    FilterBar::Facet => {
                        state.app.render_facet_filter_bar(root);
                    }
                });
                state.passes += 1;
            },
            FilterBarState { app, passes: 0 },
        )
}

fn click_in_single_pass_steps(harness: &mut Harness<'_, FilterBarState>, label: &str) {
    let pos = harness.get_by_label(label).rect().center();
    // Node::click queues three events, and Harness::step processes each in its own
    // frame. Supply each edge ourselves so the release is exactly one UI pass.
    let events = [
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ];
    for event in events {
        let passes = harness.state().passes;
        harness.input_mut().events = vec![event];
        harness.step();
        assert_eq!(harness.state().passes, passes + 1);
        assert_eq!(harness.output().platform_output.num_completed_passes, 1);
    }
    // Callers inspect the state immediately, without a settling frame or scan poll.
}

#[test]
fn toolbar_rating_click_keeps_color_in_same_pass() {
    let mut app = fixture();
    app.settings.rating_filter = [false, false, false, true, false, true];
    let ctx = egui::Context::default();
    app.ensure_color_scan_for_current_scope(&ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0, 2]);
    let mut harness = filter_bar_harness(app, FilterBar::Toolbar);
    click_in_single_pass_steps(&mut harness, &rating_button_label(3));
    let app = &harness.state().app;
    assert_eq!(
        app.settings.rating_filter,
        [false, false, false, false, false, true]
    );
    assert_eq!(app.visible_indices, vec![0]);
    assert!(app.color_filter.enabled);
    assert!(app.color_filter.applied_scope_signature.is_some());
}

#[test]
fn rating_widen_scans_new_candidates_then_combines_color_and_rating() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.rating_filter = [false, false, false, false, false, true];
    rating_changed(&mut app, &ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0]);
    assert_eq!(app.color_filter.palettes.map.len(), 2);
    app.settings.rating_filter[3] = true;
    rating_changed(&mut app, &ctx);
    assert!(app.color_filter.pending.is_some());
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0, 2]);
    assert_eq!(app.color_filter.palettes.map.len(), 3);
}

#[test]
fn suppression_badge_restore_keeps_color_and_rating() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.rating_filter = [false, false, false, false, false, true];
    let folder = app.current_folder.clone().unwrap();
    let filter = app.settings.rating_filter;
    app.rating_filter_suppressed_at = Some((folder, filter));
    app.ensure_color_scan_for_current_scope(&ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0, 2]);
    let mut harness = filter_bar_harness(app, FilterBar::Toolbar);
    click_in_single_pass_steps(&mut harness, "★一時解除中");
    let app = &harness.state().app;
    assert!(app.rating_filter_suppressed_at.is_none());
    assert_eq!(
        app.settings.rating_filter,
        [false, false, false, false, false, true]
    );
    assert_eq!(app.visible_indices, vec![0]);
    assert!(app.color_filter.enabled);
    assert!(app.color_filter.applied_scope_signature.is_some());
}

#[test]
fn clear_all_removes_rating_and_color_together() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    app.settings.rating_filter = [false, false, false, false, false, true];
    rating_changed(&mut app, &ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0]);
    let mut harness = filter_bar_harness(app, FilterBar::Facet);
    click_in_single_pass_steps(&mut harness, "全解除");
    let app = &harness.state().app;
    assert_eq!(
        app.settings.rating_filter,
        crate::settings::default_rating_filter()
    );
    assert_eq!(app.visible_indices, vec![0, 1, 2]);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.pending.is_none());
}

fn content_category_fixture(buckets: &[Option<usize>]) -> AppTestEnvForTest {
    let mut app = fixture();
    app.color_filter.clear_filter();
    app.seed_content_categories_for_test(buckets);
    app.rating_cache.extend([(0, 5), (1, 5), (2, 3)]);
    app.settings.content_category_filter = [true, true, false, false, false];
    app.settings.save();
    let saved = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(
        saved.content_category_filter,
        app.settings.content_category_filter
    );
    assert_ne!(saved.content_category_filter, [true; 5]);
    app.auto_tag_listing_filter_changed();
    app
}

fn assert_content_category_cleared(harness: &mut Harness<'_, FilterBarState>) {
    let app = &harness.state().app;
    assert_eq!(app.settings.content_category_filter, [true; 5]);
    assert_eq!(app.visible_indices, vec![0, 1, 2]);
    let saved = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(saved.content_category_filter, [true; 5]);
    assert_eq!(
        saved.rating_filter,
        crate::settings::default_rating_filter()
    );
    harness.step();
    assert!(harness.query_by_label("区分:未判定,全年齢").is_none());
    assert!(harness.query_by_label("全解除").is_none());
}

#[test]
fn content_category_clear_all_category_only() {
    let app = content_category_fixture(&[Some(1), Some(2), Some(1)]);
    assert_eq!(app.visible_indices, vec![0, 2]);
    let mut harness = filter_bar_harness(app, FilterBar::Facet);
    assert!(harness.query_by_label("区分:未判定,全年齢").is_some());
    assert!(harness.query_by_label("全解除").is_some());
    click_in_single_pass_steps(&mut harness, "全解除");
    assert_content_category_cleared(&mut harness);
}

#[test]
fn content_category_clear_all_empty_selection() {
    let mut app = content_category_fixture(&[Some(1), Some(2), Some(1)]);
    app.settings.content_category_filter = [false; 5];
    app.settings.save();
    let saved = crate::settings_db::SettingsDb::open(app.tmp.path())
        .unwrap()
        .load_into_settings()
        .unwrap();
    assert_eq!(saved.content_category_filter, [false; 5]);
    app.auto_tag_listing_filter_changed();
    assert!(app.visible_indices.is_empty());
    let mut harness = filter_bar_harness(app, FilterBar::Facet);
    assert!(harness.query_by_label("区分:").is_some());
    click_in_single_pass_steps(&mut harness, "全解除");
    assert_content_category_cleared(&mut harness);
    assert!(harness.query_by_label("区分:").is_none());
}

#[test]
fn content_category_clear_all_rating_and_category() {
    let mut app = content_category_fixture(&[Some(1), Some(2), Some(1)]);
    app.settings.rating_filter = [false, false, false, false, false, true];
    rating_changed(&mut app, &egui::Context::default());
    // Category hides row 1; stars hide row 2. Neither alone returns all rows.
    assert_eq!(app.visible_indices, vec![0]);
    let mut harness = filter_bar_harness(app, FilterBar::Facet);
    let rating_chip = format!("★:{}", rating_button_label(5));
    assert!(harness.query_by_label(&rating_chip).is_some());
    assert!(harness.query_by_label("区分:未判定,全年齢").is_some());
    click_in_single_pass_steps(&mut harness, "全解除");
    assert_eq!(harness.state().app.settings.rating_filter, [true; 6]);
    assert_content_category_cleared(&mut harness);
    assert!(harness.query_by_label(&rating_chip).is_none());
}

#[test]
fn content_category_clear_all_book_keeps_saved_selection() {
    use crate::app::book_materialization::{BookScope, ProjectionRecipe};
    for with_rating in [false, true] {
        let mut app = content_category_fixture(&[Some(1), Some(2), Some(1)]);
        app.projection_recipe =
            ProjectionRecipe::Book(BookScope::Document(app.tmp.path().join("book.pdf")));
        let selection = app.settings.content_category_filter;
        if with_rating {
            app.settings.rating_filter = [false, false, false, false, false, true];
        }
        app.rebuild_visible_indices();
        assert!(!app.auto_tag_listing_available());
        assert_eq!(
            app.visible_indices,
            if with_rating {
                vec![0, 1]
            } else {
                vec![0, 1, 2]
            }
        );
        let mut harness = filter_bar_harness(app, FilterBar::Facet);
        assert!(harness.query_by_label("区分:未判定,全年齢").is_none());
        assert_eq!(harness.query_by_label("全解除").is_some(), with_rating);
        let rating_chip = format!("★:{}", rating_button_label(5));
        assert_eq!(harness.query_by_label(&rating_chip).is_some(), with_rating);
        if with_rating {
            click_in_single_pass_steps(&mut harness, "全解除");
            let app = &harness.state().app;
            assert_eq!(app.settings.rating_filter, [true; 6]);
            assert_eq!(app.visible_indices, vec![0, 1, 2]);
            let saved = crate::settings_db::SettingsDb::open(app.tmp.path())
                .unwrap()
                .load_into_settings()
                .unwrap();
            assert_eq!(saved.content_category_filter, selection);
            harness.step();
            assert!(harness.query_by_label("全解除").is_none());
            assert!(harness.query_by_label(&rating_chip).is_none());
        }
        assert_eq!(
            harness.state().app.settings.content_category_filter,
            selection
        );
    }
}

#[test]
fn content_category_clear_all_bookmark_duplicate_rows_keep_selection_and_shift_anchor() {
    use crate::bookmark_browser::{BookmarkBrowserRow, BookmarkRowSource, MediaFilter};
    for selected in [0, 1] {
        let mut app = setup_app_for_test();
        let root = app.tmp.path().to_path_buf();
        let video = root.join("same.mp4");
        let audio = root.join("other.mp3");
        app.current_folder = Some(root);
        app.items = vec![
            GridItem::Video(video.clone()),
            GridItem::Video(video.clone()),
            GridItem::Video(video),
            GridItem::Audio(audio),
        ];
        app.seed_content_categories_for_test(&[None; 4]);
        app.bookmark_browser_rows = app
            .items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let (path, is_audio) = match item {
                    GridItem::Video(path) => (path.clone(), false),
                    GridItem::Audio(path) => (path.clone(), true),
                    _ => unreachable!(),
                };
                BookmarkBrowserRow {
                    source: BookmarkRowSource::Media {
                        id: idx as i64 + 1,
                        path,
                        pts_secs: (idx + 1) as f64 * 10.0,
                        title: None,
                        is_audio,
                    },
                    item: item.clone(),
                    relative_page_provenance: None,
                    image_meta: None,
                    marker_thumbnail: None,
                    created_at_ms: idx as i64,
                    missing: false,
                }
            })
            .collect();
        app.items_are_bookmark_view = true;
        app.bookmark_media_filter = MediaFilter::Video;
        app.settings.content_category_filter = [true, false, false, false, false];
        app.auto_tag_listing_filter_changed();
        assert_eq!(app.visible_indices, vec![0, 1, 2]);
        let shift = 1 - selected;
        app.selected = Some(selected);
        app.grid_click_selection_anchor = Some(crate::app::GridClickSelectionAnchor::new(
            shift,
            app.items_generation,
        ));
        let mut harness = filter_bar_harness(app, FilterBar::Facet);
        assert!(harness.query_by_label("区分:未判定").is_some());
        click_in_single_pass_steps(&mut harness, "全解除");
        let app = &harness.state().app;
        assert_eq!(app.selected, Some(selected));
        assert_eq!(
            app.grid_click_selection_anchor
                .and_then(|anchor| anchor.index_for_generation(app.items_generation)),
            Some(shift)
        );
        assert_eq!(app.visible_indices, vec![0, 1, 2, 3]);
        assert_eq!(app.bookmark_media_filter, MediaFilter::All);
        assert_eq!(app.settings.content_category_filter, [true; 5]);
        harness.step();
        assert!(harness.query_by_label("全解除").is_none());
        assert!(harness.query_by_label("区分:未判定").is_none());
    }
}

#[test]
fn content_category_clear_all_color_and_category() {
    let mut app = content_category_fixture(&[Some(1), Some(1), Some(2)]);
    let ctx = egui::Context::default();
    app.color_filter.set_query_rgb([255, 0, 0]);
    app.color_filter.enabled = true;
    app.ensure_color_scan_for_current_scope(&ctx);
    finish_scan(&mut app, &ctx);
    assert_eq!(app.visible_indices, vec![0]);
    let mut harness = filter_bar_harness(app, FilterBar::Facet);
    let color_chip = format!("画像色 {}", crate::color_search::hex_rgb([255, 0, 0]));
    assert!(harness.query_by_label(&color_chip).is_some());
    assert!(harness.query_by_label("区分:未判定,全年齢").is_some());
    click_in_single_pass_steps(&mut harness, "全解除");
    let app = &harness.state().app;
    assert_eq!(app.visible_indices, vec![0, 1, 2]);
    assert!(!app.color_filter.enabled);
    assert!(app.color_filter.pending.is_none());
    assert_content_category_cleared(&mut harness);
    assert!(harness.query_by_label(&color_chip).is_none());
    assert!(harness.state().app.color_filter.pending.is_none());
}

#[test]
#[ignore = "review PNGs; requires MIV_REVIEW_IMAGES_DIR"]
fn content_category_clear_all_review_images() {
    let Some(dir) = std::env::var_os("MIV_REVIEW_IMAGES_DIR") else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, theme) in [
        ("light", crate::os_theme::ResolvedTheme::Light),
        ("dark", crate::os_theme::ResolvedTheme::Dark),
    ] {
        for scenario in ["category", "rating_category", "wrapped"] {
            let mut app = content_category_fixture(&[Some(1), Some(2), Some(1)]);
            if scenario != "category" {
                app.settings.rating_filter = [false, false, false, false, false, true];
            }
            if scenario == "wrapped" {
                app.settings
                    .facet_filter
                    .tags
                    .extend(["風景".into(), "お気に入り".into()]);
                app.settings.facet_filter.exts.insert("png".into());
                app.settings
                    .facet_filter
                    .ai_models
                    .insert("画像モデル".into());
            }
            app.rebuild_visible_indices();
            let width = if scenario == "wrapped" { 640.0 } else { 1800.0 };
            let mut harness = filter_bar_harness_with_size_and_theme(
                app,
                FilterBar::Facet,
                egui::vec2(width, 300.0),
                Some(theme),
            );
            harness.run();
            harness
                .render()
                .unwrap()
                .save(dir.join(format!("content_category_clear_all_{scenario}_{name}.png")))
                .unwrap();
            assert_eq!(
                harness.ctx.global_style().visuals.dark_mode,
                theme == crate::os_theme::ResolvedTheme::Dark,
                "scenario={scenario}, theme={name}"
            );
        }
    }
}
