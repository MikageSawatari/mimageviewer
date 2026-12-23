//! Scene/action and viewer ownership regressions for the still left-panel lock.
use super::tests::phase_c_support::setup_app;
use super::*;
use crate::ui_helpers::{LeftPanelPresentation, MetadataPanelOpenState};

fn install(app: &mut App) {
    app.items = vec![GridItem::Image("left-panel.png".into())];
    app.fullscreen_idx = Some(0);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.settings.fullscreen_side_panel_mode = crate::settings::FsSidePanelMode::ClickToShow;
}

fn install_bookmarks(app: &mut App) {
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Bookmarks;
    app.fs_info_panel.left_locked = true;
    app.fs_info_panel.locked = true;
    app.items = vec![GridItem::ZipImage {
        zip_path: "left-lock-book.zip".into(),
        entry_name: "page.png".into(),
    }];
    let draft = app.current_book_bookmark_draft(0).unwrap();
    let key = crate::book_bookmarks::container_key(&draft.container_path);
    app.current_book_bookmarks_key = Some(BookBookmarkProjectionKey {
        container_key: key.clone(),
        visibility: *app.listing_file_type_visibility(),
        context_id: app.virtual_list_context_id(),
        items_generation: app.items_generation,
    });
    app.current_book_bookmarks
        .push(crate::book_bookmarks::BookBookmark {
            id: 1,
            container_key: key,
            container_path: draft.container_path,
            container_kind: draft.container_kind,
            page_identity: draft.page_identity,
            page_index_hint: 0,
            created_at_ms: 0,
            title: None,
        });
}

#[test]
fn locked_still_panel_allows_actions_but_dragging_stops_them() {
    let mut app = setup_app();
    install(&mut app);
    for open in [
        MetadataPanelOpenState::ByPointer,
        MetadataPanelOpenState::ByTouchHandle,
    ] {
        app.adjustment_mode = open;
        app.fs_info_panel.left_locked = false;
        assert!(app.still_adjustment_blocks_actions());
        app.fs_info_panel.left_locked = true;
        assert!(!app.still_adjustment_blocks_actions());
        app.adjustment_dragging = true;
        assert!(app.still_adjustment_blocks_actions());
        assert!(!app.still_adjustment_is_transient());
        assert!(!app.close_click_side_panels());
        assert!(!app.close_touch_owned_side_panels());
        assert_eq!(app.adjustment_mode, open);
        app.adjustment_dragging = false;
    }
}

#[test]
fn ineligible_scene_does_not_reinterpret_retained_open_as_adjustment_work() {
    let mut app = setup_app();
    install(&mut app);
    app.fs_info_panel.left_locked = true;
    for open in [
        MetadataPanelOpenState::ByPointer,
        MetadataPanelOpenState::ByTouchHandle,
    ] {
        app.adjustment_mode = open;
        app.analysis_mode = true;
        for _ in 0..3 {
            assert!(!app.still_left_panel_eligible(0, false, false));
            assert!(!app.still_adjustment_blocks_actions());
        }
        app.analysis_mode = false;
        assert!(app.still_left_panel_eligible(0, false, false));
        assert!(!app.still_adjustment_blocks_actions());
    }
}

#[test]
fn narrow_hidden_bookmark_panel_has_no_retained_thumbnail_consumer() {
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.keep_set.insert(0);
    let rect = egui::Rect::from_min_size(egui::pos2(30., 20.), egui::vec2(800., 600.));
    let wide = egui::Rect::from_min_size(rect.min, egui::vec2(1200., 600.));
    assert_eq!(
        app.bookmark_panel_thumbnail_pages_for_rect(Some(wide)),
        vec![0]
    );
    assert_eq!(
        app.still_left_panel_presentation_for_rect(rect, 0, false, false, 0.),
        LeftPanelPresentation::Hidden
    );
    assert!(
        app.bookmark_panel_thumbnail_pages_for_rect(Some(rect))
            .is_empty()
    );
    assert!(app.current_bookmark_panel_thumbnail_pages().is_empty());
    app.adjustment_mode = MetadataPanelOpenState::ByPointer;
    assert_eq!(
        app.still_left_panel_presentation_for_rect(rect, 0, false, false, 0.),
        LeftPanelPresentation::Transient
    );
    assert_eq!(
        app.bookmark_panel_thumbnail_pages_for_rect(Some(rect)),
        vec![0]
    );
    app.adjustment_mode = MetadataPanelOpenState::Closed;
    app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
    let ctx = egui::Context::default();
    for (bounds, expected) in [(wide, true), (rect, false)] {
        app.keep_set.insert(0);
        let mut input = egui::RawInput {
            screen_rect: Some(bounds),
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .inner_rect = Some(bounds);
        ctx.run_pass(input, |ctx| {
            // The seek/overview producer must not erase the visible bookmark owner.
            app.ensure_still_seek_thumbnail_requests(ctx, &[]);
        })
        .drop_without_applying_deltas();
        assert_eq!(app.keep_set.contains(&0), expected);
    }
}

#[test]
fn left_panel_lock_and_transient_state_belong_to_each_viewer_context() {
    let mut app = setup_app();
    install(&mut app);
    app.fs_info_panel.left_locked = true;
    app.adjustment_mode = MetadataPanelOpenState::ByPointer;
    let original = app.stash_mounted_and_start_fresh("left_lock_context_test");
    assert!(!app.fs_info_panel.left_locked);
    app.adjustment_mode = MetadataPanelOpenState::ByTouchHandle;
    app.with_viewer_context(original, |owner| {
        assert!(owner.fs_info_panel.left_locked);
        assert_eq!(owner.adjustment_mode, MetadataPanelOpenState::ByPointer);
        owner.reset_fs_side_panel_runtime_for_file_change();
        assert!(owner.fs_info_panel.left_locked);
        assert_eq!(owner.adjustment_mode, MetadataPanelOpenState::Closed);
    })
    .unwrap();
    assert!(!app.fs_info_panel.left_locked);
    assert_eq!(app.adjustment_mode, MetadataPanelOpenState::ByTouchHandle);
}

#[test]
fn detached_bookmark_keep_uses_its_window_width_and_drops_hidden_demand() {
    let mut app = setup_app();
    install(&mut app);
    app.keep_set.insert(0);
    let main_keep = app.keep_set.clone();
    let child = app.build_window_context_for_test(114_801, |owner| {
        install(owner);
        install_bookmarks(owner);
        owner.keep_set.insert(0);
    });
    let child_viewport = App::detached_image_window_viewport_id(114_801);
    let ctx = egui::Context::default();
    for (width, expected) in [(1200., true), (800., false), (1200., true)] {
        let root = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
        let child_rect = egui::Rect::from_min_size(egui::pos2(100., 40.), egui::vec2(width, 700.));
        let mut input = egui::RawInput {
            screen_rect: Some(root),
            ..Default::default()
        };
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .inner_rect = Some(root);
        input
            .viewports
            .entry(child_viewport)
            .or_default()
            .inner_rect = Some(child_rect);
        ctx.run_pass(input, |ctx| {
            app.with_window_context_for_test(child, |owner| {
                assert_eq!(owner.projected_viewer_context_id(), child);
                owner.keep_set.insert(0);
                owner.reconcile_still_bookmark_thumbnail_keep_for_frame(ctx);
                assert_eq!(owner.keep_set.contains(&0), expected);
            });
        })
        .drop_without_applying_deltas();
        assert_eq!(app.keep_set, main_keep);
    }
}

#[test]
fn close_fullscreen_releases_only_its_left_lock() {
    let mut app = setup_app();
    install(&mut app);
    app.fs_info_panel.left_locked = true;
    let other = app.build_window_context_for_test(114_802, |owner| {
        install(owner);
        owner.fs_info_panel.left_locked = true;
        owner.adjustment_mode = MetadataPanelOpenState::ByTouchHandle;
    });
    app.close_fullscreen();
    assert!(app.fullscreen_idx.is_none());
    assert!(!app.fs_info_panel.left_locked);
    app.with_viewer_context(other, |owner| {
        assert!(owner.fs_info_panel.left_locked);
        assert_eq!(owner.adjustment_mode, MetadataPanelOpenState::ByTouchHandle);
    })
    .unwrap();
}

#[test]
fn hidden_bookmark_keep_never_hydrates_cold_spread_rotations() {
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.items.push(GridItem::ZipImage {
        zip_path: "left-lock-book.zip".into(),
        entry_name: "second.png".into(),
    });
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
    assert!(app.rotation_cache.is_empty());
    assert!(app.current_bookmark_panel_thumbnail_pages().is_empty());
    assert!(
        app.bookmark_panel_thumbnail_pages_for_rect(Some(rect))
            .is_empty()
    );
    assert!(
        app.rotation_cache.is_empty(),
        "hidden consumer must not read cold topology"
    );
    app.analysis_mode = true;
    assert!(
        app.bookmark_panel_thumbnail_pages_for_rect(Some(rect))
            .is_empty()
    );
    assert!(
        app.rotation_cache.is_empty(),
        "analysis must only peek the prepared spread"
    );
}

#[test]
fn overview_retires_locked_bookmark_keep_without_resolving_spread() {
    use crate::page_overview::{
        PageOverviewEntry, PageOverviewMetadata, PageOverviewPage, PageOverviewProjection,
        PageOverviewStamp, PageOverviewState,
    };
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.keep_set.insert(0);
    let wide = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 700.));
    assert_eq!(
        app.bookmark_panel_thumbnail_pages_for_rect(Some(wide)),
        vec![0]
    );
    let metadata = Arc::new(
        PageOverviewMetadata::new([PageOverviewEntry {
            items_idx: 0,
            page: Arc::new(PageOverviewPage {
                identity: crate::book_resume_db::PageIdentity::for_item(&app.items[0], None)
                    .unwrap(),
                label: Arc::from("page"),
                white_companion: None,
            }),
        }])
        .unwrap(),
    );
    let projection = Arc::new(PageOverviewProjection::new(metadata, Arc::new(vec![0])).unwrap());
    let stamp = PageOverviewStamp {
        context_serial: app.projected_viewer_context_id().serial(),
        items_generation: app.items_generation,
        reader_order_revision: 1,
        incarnation: 1,
    };
    app.page_overview =
        PageOverviewState::open(projection, stamp, 0, 5, wide, Default::default()).unwrap();
    assert!(!app.still_left_panel_eligible(0, false, false));
    assert!(
        app.bookmark_panel_thumbnail_pages_for_rect(Some(wide))
            .is_empty()
    );
    assert!(app.rotation_cache.is_empty());
}
