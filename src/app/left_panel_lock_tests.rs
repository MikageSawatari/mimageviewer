//! Scene/action and viewer ownership regressions for the still left-panel lock.
use super::tests::phase_c_support::setup_app;
use super::*;
use crate::ui_helpers::MetadataPanelOpenState;

fn install(app: &mut App) {
    app.items = vec![GridItem::Image("left-panel.png".into())];
    app.fullscreen_idx = Some(0);
    app.visible_indices = (0..app.items.len()).collect();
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
    app.visible_indices = (0..app.items.len()).collect();
    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
    let draft = app.current_book_bookmark_draft(0).unwrap();
    let key = crate::book_bookmarks::container_key(&draft.container_path);
    app.current_book_bookmarks_key = Some(BookBookmarkProjectionKey {
        container_key: key.clone(),
        visibility: app.listing_file_type_visibility().clone(),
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
            assert!(!app.still_left_panel_eligible(0, false));
            assert!(!app.still_adjustment_blocks_actions());
        }
        app.analysis_mode = false;
        assert!(app.still_left_panel_eligible(0, false));
        assert!(!app.still_adjustment_blocks_actions());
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
fn close_fullscreen_releases_only_its_left_lock() {
    let mut app = setup_app();
    install(&mut app);
    app.fs_info_panel.left_locked = true;
    let other = app.build_window_context_for_test(114_802, |owner| {
        install(owner);
        owner.fs_info_panel.left_locked = true;
        owner.adjustment_mode = MetadataPanelOpenState::ByTouchHandle;
    });
    install_bookmarks(&mut app);
    app.ensure_bookmark_panel_thumbnails(&[0]);
    app.close_fullscreen();
    assert!(app.requested.bookmark_retention.is_none());
    assert!(app.fullscreen_idx.is_none());
    assert!(!app.fs_info_panel.left_locked);
    app.with_viewer_context(other, |owner| {
        assert!(owner.fs_info_panel.left_locked);
        assert_eq!(owner.adjustment_mode, MetadataPanelOpenState::ByTouchHandle);
    })
    .unwrap();
}

// Same metadata and unconsumed queues as still_seek_thumbnail_ownership fixtures.
fn prepare_thumbnail_requests(app: &mut App) {
    app.image_metas = vec![Some((1, 1)); app.items.len()];
    app.reload_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
    app.heavy_io_queue = Some(Arc::new((Mutex::new(Vec::new()), Condvar::new())));
}

fn retained_texture(ctx: &egui::Context, name: &str) -> ThumbnailState {
    ThumbnailState::loaded_raster(
        ctx.load_texture(
            name,
            egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
            egui::TextureOptions::LINEAR,
        ),
        crate::thumb_loader::ThumbLoadOrigin::SourceGenerated {
            evaluated_display_px: 2,
        },
        false,
        2,
        crate::source_coverage::SourceCoverage::FullSource,
        Some((2, 2)),
        None,
    )
}

#[test]
fn bookmark_retention_ignores_width_details_and_preserves_seek_requests() {
    let ctx = egui::Context::default();
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.items.push(GridItem::ZipImage {
        zip_path: "left-lock-book.zip".into(),
        entry_name: "seek.png".into(),
    });
    app.visible_indices = vec![0, 1];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.ensure_bookmark_panel_thumbnails(&[0]);
    app.thumbnails[0] = retained_texture(&ctx, "retained-bookmark");
    app.requested.remove(&0);
    let before = app.thumbnails[0].clone();
    app.settings.grid_view_mode = crate::settings::GridViewMode::Details;
    for width in [1200.0, 800.0, 0.0, 1200.0] {
        ctx.run_pass(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..Default::default()
            },
            |ctx| {
                app.ensure_still_seek_thumbnail_requests(ctx, &[1]);
                app.ensure_bookmark_panel_thumbnails(&[0]);
                app.reconcile_details_thumbnail_keep_owners();
                assert_eq!(app.current_bookmark_panel_thumbnail_pages(), vec![0]);
                assert_eq!(app.still_seek_thumbnail_pages, HashSet::from([1]));
                assert!(app.keep_set.contains(&0));
                assert!(matches!(app.thumbnails[0], ThumbnailState::Loaded { .. }));
                assert!(
                    !app.requested.contains_key(&0),
                    "retained bookmark must not be requested again"
                );
            },
        )
        .drop_without_applying_deltas();
    }
    // A copied handle is independent of this consumer's departure.
    app.settings.fullscreen_left_panel_tab = crate::settings::FullscreenLeftPanelTab::Adjustment;
    app.release_bookmark_thumbnail_retention();
    assert!(app.requested.bookmark_retention.is_none());
    app.reconcile_details_thumbnail_keep_owners();
    assert!(!app.keep_set.contains(&0));
    assert!(app.keep_set.contains(&1));
    assert!(matches!(before, ThumbnailState::Loaded { .. }));
    assert!(matches!(app.thumbnails[0], ThumbnailState::Evicted));
}

// The real render entry owns retention reconciliation; panel clicks use the
// production header renderer in ui_adjustment_panel's shared test fixture.
pub(crate) fn render_boundary(app: &mut App, ctx: &egui::Context) -> bool {
    app.frame_counter += 1;
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            ..Default::default()
        },
        |ui| app.render_fullscreen_viewport(ui),
    )
    .drop_without_applying_deltas();
    app.requested.bookmark_retention.is_some()
}

#[test]
fn bookmark_transient_then_lock_unlock_and_close_button_retires_at_render() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    use crate::ui_adjustment_panel::left_panel_lock_1148_tests::{click_lock, draw_frame};
    use crate::ui_helpers::LeftPanelPresentation::{Locked, Transient};
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.fs_info_panel.left_locked = false;
    app.adjustment_mode = MetadataPanelOpenState::ByPointer;
    draw_frame(&ctx, &mut app, Transient, vec![]);
    assert!(app.keep_set.contains(&0));
    assert!(app.requested.bookmark_retention.is_none());
    click_lock(&ctx, &mut app, Transient);
    draw_frame(&ctx, &mut app, Locked, vec![]);
    assert_eq!(
        app.requested.bookmark_retention.as_ref().unwrap().pages,
        HashSet::from([0])
    );
    click_lock(&ctx, &mut app, Locked);
    assert!(!app.fs_info_panel.left_locked);
    // Actual close button: rightmost 24pt control in the 292pt header.
    let pos = egui::pos2(272.0, 18.0);
    draw_frame(
        &ctx,
        &mut app,
        Transient,
        vec![egui::Event::PointerMoved(pos)],
    );
    for pressed in [true, false] {
        draw_frame(
            &ctx,
            &mut app,
            Transient,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    assert_eq!(app.adjustment_mode, MetadataPanelOpenState::Closed);
    render_boundary(&mut app, &ctx);
    assert!(app.requested.bookmark_retention.is_none());
    // Main leaves eviction to its ordinary projection, including grid owners.
    app.reconcile_details_thumbnail_keep_owners();
    assert!(!app.keep_set.contains(&0));
}

#[test]
fn bookmark_empty_book_and_sibling_tab_change_retire_at_render() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    use crate::ui_adjustment_panel::left_panel_lock_1148_tests::draw_frame;
    use crate::ui_helpers::LeftPanelPresentation::Locked;
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    let child = app.build_window_context_for_test(114_807, |owner| {
        install(owner);
        install_bookmarks(owner);
        owner.items.push(GridItem::ZipImage {
            zip_path: "empty-book.zip".into(),
            entry_name: "empty.png".into(),
        });
        owner.visible_indices = vec![0, 1];
        owner.thumbnails.push(ThumbnailState::Pending);
        draw_frame(&ctx, owner, Locked, vec![]);
        assert_eq!(
            owner.requested.bookmark_retention.as_ref().unwrap().pages,
            HashSet::from([0])
        );
        owner.fullscreen_idx = Some(1);
        render_boundary(owner, &ctx);
        // Publish a confirmed empty result, not the still-loading placeholder.
        let mut key =
            owner
                .current_book_bookmarks_key
                .clone()
                .unwrap_or(BookBookmarkProjectionKey {
                    container_key: String::new(),
                    visibility: owner.listing_file_type_visibility().clone(),
                    context_id: owner.virtual_list_context_id(),
                    items_generation: owner.items_generation,
                });
        key.container_key = crate::book_bookmarks::container_key(Path::new("empty-book.zip"));
        owner.current_book_bookmarks_key = Some(key);
        owner.current_book_bookmarks_request = None;
        owner.current_book_bookmarks.clear();
        draw_frame(&ctx, owner, Locked, vec![]);
        assert!(!owner.keep_set.contains(&0));
        let retained = owner.requested.bookmark_retention.as_ref().unwrap();
        assert_eq!(retained.container, PathBuf::from("empty-book.zip"));
        assert!(retained.pages.is_empty());
    });
    app.with_window_context_for_test(child, |owner| {
        install(owner);
        install_bookmarks(owner);
        owner.items.push(GridItem::ZipImage {
            zip_path: "left-lock-book.zip".into(),
            entry_name: "other.png".into(),
        });
        owner.thumbnails.push(ThumbnailState::Pending);
        owner.visible_indices = vec![0, 1];
        render_boundary(owner, &ctx);
        draw_frame(&ctx, owner, Locked, vec![]);
        owner.fullscreen_idx = Some(1);
        assert!(owner.keep_set.contains(&0));
    });
    // Change the shared tab through the other window's actual header button.
    draw_frame(&ctx, &mut app, Locked, vec![]);
    let pos = egui::pos2(30.0, 18.0);
    draw_frame(&ctx, &mut app, Locked, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        draw_frame(
            &ctx,
            &mut app,
            Locked,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    assert_eq!(
        app.settings.fullscreen_left_panel_tab,
        crate::settings::FullscreenLeftPanelTab::Adjustment
    );
    app.with_window_context_for_test(child, |owner| {
        render_boundary(owner, &ctx);
        assert!(owner.requested.bookmark_retention.is_none());
        assert!(!owner.keep_set.contains(&0));
    });
}

#[test]
fn detached_bookmarks_keep_without_viewport_geometry_and_do_not_touch_sibling_clones() {
    let ctx = egui::Context::default();
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.thumbnails[0] = retained_texture(&ctx, "shared-bookmark");
    let copied = app.thumbnails[0].clone();
    let child = app.build_window_context_for_test(114_805, |owner| {
        install(owner);
        install_bookmarks(owner);
        owner.thumbnails[0] = copied.clone();
        owner.ensure_bookmark_panel_thumbnails(&[0]);
    });
    app.with_window_context_for_test(child, |owner| {
        assert_eq!(owner.current_bookmark_panel_thumbnail_pages(), vec![0]);
        for _ in 0..3 {
            owner.reconcile_details_thumbnail_keep_owners();
            owner.ensure_bookmark_panel_thumbnails(&[0]);
            assert!(matches!(owner.thumbnails[0], ThumbnailState::Loaded { .. }));
            assert!(!owner.requested.contains_key(&0));
        }
        owner.release_bookmark_thumbnail_retention();
        assert!(owner.requested.bookmark_retention.is_none());
        assert!(
            matches!(owner.thumbnails[0], ThumbnailState::Loaded { .. }),
            "the displayed page survives retention departure"
        );
    });
    assert!(matches!(app.thumbnails[0], ThumbnailState::Loaded { .. }));
}

#[test]
fn book_identity_and_analysis_keep_never_build_reading_order_or_cold_spread() {
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.visible_indices.clear();
    assert!(app.current_book_identity(0).is_some());
    app.visible_indices = vec![0];
    app.keep_set.insert(0);
    app.spread_mode = crate::settings::SpreadMode::Ltr;
    app.analysis_mode = true;
    assert!(app.current_bookmark_panel_thumbnail_pages().is_empty());
    assert!(app.rotation_cache.is_empty());
}

#[test]
fn bookmark_f11_suppression_uses_open_and_detached_unlocked_keep_matches_other_owners() {
    let mut app = setup_app();
    install(&mut app);
    install_bookmarks(&mut app);
    app.keep_set.insert(0);
    app.viewer_presentation = ViewerPresentation::Fullscreen;
    app.settings.fullscreen_chrome_suppression.info = true;
    assert!(app.current_bookmark_panel_thumbnail_pages().is_empty());
    app.adjustment_mode = MetadataPanelOpenState::ByTouchHandle;
    assert_eq!(app.current_bookmark_panel_thumbnail_pages(), vec![0]);
    let child = app.build_window_context_for_test(114_806, |owner| {
        install(owner);
        install_bookmarks(owner);
        owner.fs_info_panel.left_locked = false;
        owner.keep_set = HashSet::from([0]);
        owner.settings.grid_view_mode = crate::settings::GridViewMode::Details;
    });
    let ctx = egui::Context::default();
    app.with_window_context_for_test(child, |owner| {
        assert!(owner.current_bookmark_panel_thumbnail_pages().is_empty());
        owner.ensure_still_seek_thumbnail_requests(&ctx, &[0]);
        assert_eq!(owner.keep_set, HashSet::from([0]));
        owner.ensure_still_seek_thumbnail_requests(&ctx, &[]);
        assert!(owner.keep_set.is_empty());
        owner.adjustment_mode = MetadataPanelOpenState::ByPointer;
        owner.ensure_bookmark_panel_thumbnails(&[0]);
        assert!(
            owner.requested.bookmark_retention.is_none(),
            "unlocked viewers retain the master lifecycle"
        );
        owner.close_fullscreen_adjustment_panel();
        assert_eq!(
            owner.keep_set,
            HashSet::from([0]),
            "no new detached per-frame withdrawal"
        );
        owner.reconcile_details_thumbnail_keep_owners();
        assert!(owner.keep_set.is_empty());
    });
}

#[test]
fn bookmark_departure_preserves_hover_seek_display_and_unrelated_copies() {
    let mut app = setup_app();
    install(&mut app);
    let child = app.build_window_context_for_test(114_808, |owner| {
        install(owner);
        install_bookmarks(owner);
        let item = owner.items[0].clone();
        owner.items.resize(6, item);
        owner.thumbnails = vec![ThumbnailState::Pending; 6];
        owner.ensure_bookmark_panel_thumbnails(&[0, 1, 2, 3]);
        owner.keep_set.insert(5); // A copied thumbnail unrelated to this consumer.
        owner.details_hover_thumb_idx = Some(1);
        owner.still_seek_thumbnail_pages.insert(2);
        owner.fullscreen_idx = Some(3);
    });
    app.with_window_context_for_test(child, |owner| {
        owner.release_bookmark_thumbnail_retention();
        assert_eq!(owner.keep_set, HashSet::from([1, 2, 3, 5]));
    });
}

#[test]
fn detached_locked_bookmark_rows_accumulate_only_within_the_current_book() {
    use crate::ui_adjustment_panel::left_panel_lock_1148_tests::draw_frame;
    use crate::ui_helpers::LeftPanelPresentation::Locked;
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    let mut app = setup_app();
    install(&mut app);
    let child = app.build_window_context_for_test(114_809, |owner| {
        install(owner);
        install_bookmarks(owner);
        owner.items = (0..26)
            .map(|idx| GridItem::ZipImage {
                zip_path: "left-lock-book.zip".into(),
                entry_name: format!("page-{idx}.png"),
            })
            .collect();
        owner.visible_indices = (0..26).collect();
        owner.thumbnails = vec![retained_texture(&ctx, "row-retention"); 26];
        owner.thumbnails[24] = ThumbnailState::Pending;
        prepare_thumbnail_requests(owner);
        owner.details_hover_thumb_idx = Some(1);
        owner.still_seek_thumbnail_pages.insert(2);
        owner.keep_set = HashSet::from([1, 2, 25]);
    });
    app.with_window_context_for_test(child, |owner| {
        // Include protected hover/seek pages once, then delete them from the list.
        let lists = std::iter::once(vec![1, 2, 3])
            .chain((3..24).map(|idx| vec![idx, idx + 1]))
            .chain(std::iter::once(Vec::new()));
        let mut accumulated = HashSet::new();
        for indices in lists {
            owner.current_book_bookmarks = indices
                .iter()
                .map(|&idx| {
                    let draft = owner.current_book_bookmark_draft(idx).unwrap();
                    crate::book_bookmarks::BookBookmark {
                        id: idx as i64 + 1,
                        container_key: crate::book_bookmarks::container_key(&draft.container_path),
                        container_path: draft.container_path,
                        container_kind: draft.container_kind,
                        page_identity: draft.page_identity,
                        page_index_hint: idx,
                        created_at_ms: 0,
                        title: None,
                    }
                })
                .collect();
            accumulated.extend(indices);
            let expected = accumulated.clone();
            // Repeat an unchanged draw as well as the deletion/addition transition.
            for _ in 0..2 {
                draw_frame(&ctx, owner, Locked, vec![]);
                assert!(owner.fs_info_panel.left_locked);
                let mut retained = expected.clone();
                retained.extend([1, 2]); // All visited bookmarks survive until this consumer departs.
                assert_eq!(
                    owner.requested.bookmark_retention.as_ref().unwrap().pages,
                    retained
                );
                let mut kept = expected.clone();
                kept.extend([1, 2, 25]);
                assert_eq!(owner.keep_set, kept);
                assert!(matches!(
                    owner.thumbnails[25],
                    ThumbnailState::Loaded { .. }
                ));
                assert!(
                    owner
                        .requested
                        .bookmark_retention
                        .as_ref()
                        .unwrap()
                        .pages
                        .len()
                        <= owner.items.len()
                );
                if expected.contains(&24) {
                    assert!(owner.requested.contains_key(&24));
                    assert!(
                        owner
                            .reload_queue
                            .as_ref()
                            .unwrap()
                            .0
                            .lock()
                            .unwrap()
                            .iter()
                            .any(|request| request.idx == 24)
                    );
                }
            }
        }
        owner.items[0] = GridItem::ZipImage {
            zip_path: "next-book.zip".into(),
            entry_name: "next.png".into(),
        };
        render_boundary(owner, &ctx);
        let retained = owner.requested.bookmark_retention.as_ref().unwrap();
        assert_eq!(retained.container, PathBuf::from("next-book.zip"));
        assert!(retained.pages.is_empty());
        for idx in 3..25 {
            assert!(!owner.keep_set.contains(&idx));
        }
    });
}

// Complete the existing projection channel deterministically at the worker boundary.
fn confirm_bookmark_rows(app: &mut App, rows: Vec<crate::book_bookmarks::BookBookmark>) {
    let (tx, rx) = mpsc::channel();
    app.current_book_bookmarks_request.as_mut().unwrap().stage =
        CurrentBookBookmarksStage::Projecting(rx);
    tx.send(crate::bookmark_browser::BookBookmarkProjection {
        bookmarks: rows,
        notice: None,
    })
    .unwrap();
    app.poll_current_book_bookmark_projection();
    assert!(app.current_book_bookmarks_request.is_none());
    assert!(app.current_book_bookmarks_key.is_some());
}

#[test]
fn bookmark_reload_and_detached_seek_changes_keep_unchanged_thumbnails() {
    use crate::ui_adjustment_panel::left_panel_lock_1148_tests::draw_frame;
    use crate::ui_helpers::LeftPanelPresentation::Locked;
    for delete in [false, true] {
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        let mut app = setup_app();
        let (service, _events) =
            crate::book_bookmarks::BookBookmarkService::with_event_sender_for_test();
        app.book_bookmark_service = Some(service);
        let child = app.build_window_context_for_test(114_811, |owner| {
            install(owner);
            install_bookmarks(owner);
            owner.items = (0..4)
                .map(|idx| GridItem::ZipImage {
                    zip_path: "left-lock-book.zip".into(),
                    entry_name: format!("{idx}.png"),
                })
                .collect();
            owner.visible_indices = vec![0, 1, 2, 3];
            owner.thumbnails = vec![retained_texture(&ctx, "reload-bookmark"); 4];
            prepare_thumbnail_requests(owner);
            owner.current_book_bookmarks = (1..3)
                .map(|idx| {
                    let draft = owner.current_book_bookmark_draft(idx).unwrap();
                    crate::book_bookmarks::BookBookmark {
                        id: idx as i64,
                        container_key: crate::book_bookmarks::container_key(&draft.container_path),
                        container_path: draft.container_path,
                        container_kind: draft.container_kind,
                        page_identity: draft.page_identity,
                        page_index_hint: idx,
                        created_at_ms: 0,
                        title: None,
                    }
                })
                .collect();
        });
        app.with_window_context_for_test(child, |owner| {
            draw_frame(&ctx, owner, Locked, vec![]);
            let mut rows = owner.current_book_bookmarks.clone();
            if delete {
                owner.remove_book_bookmark(1);
                rows.remove(0);
            } else {
                owner.set_book_bookmark_title(1, "renamed".into());
                rows[0].title = Some("renamed".into());
            }
            assert!(owner.current_book_bookmarks_key.is_none());
            assert!(owner.current_book_bookmarks.is_empty());
            for _ in 0..2 {
                draw_frame(&ctx, owner, Locked, vec![]);
                assert!(owner.current_book_bookmarks_request.is_some());
                owner.ensure_still_seek_thumbnail_requests(&ctx, &[3]);
                assert_eq!(owner.still_seek_thumbnail_pages, HashSet::from([3]));
                owner.ensure_still_seek_thumbnail_requests(&ctx, &[]);
                assert!(owner.still_seek_thumbnail_pages.is_empty());
                assert_eq!(
                    owner.requested.bookmark_retention.as_ref().unwrap().pages,
                    HashSet::from([1, 2])
                );
                for idx in [1, 2] {
                    assert!(matches!(
                        owner.thumbnails[idx],
                        ThumbnailState::Loaded { .. }
                    ));
                    assert!(!owner.requested.contains_key(&idx));
                }
            }
            confirm_bookmark_rows(owner, rows);
            draw_frame(&ctx, owner, Locked, vec![]);
            assert!(matches!(owner.thumbnails[2], ThumbnailState::Loaded { .. }));
            assert!(!owner.requested.contains_key(&2));
            assert!(matches!(owner.thumbnails[1], ThumbnailState::Loaded { .. }));
            assert!(!owner.requested.contains_key(&1));
            assert_eq!(
                owner.requested.bookmark_retention.as_ref().unwrap().pages,
                HashSet::from([1, 2])
            );
        });
    }
}

#[test]
fn deleted_bookmark_stays_after_navigation_until_tab_departure() {
    use crate::ui_adjustment_panel::left_panel_lock_1148_tests::draw_frame;
    use crate::ui_helpers::LeftPanelPresentation::Locked;
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    let mut app = setup_app();
    let (service, _events) =
        crate::book_bookmarks::BookBookmarkService::with_event_sender_for_test();
    app.book_bookmark_service = Some(service);
    let child = app.build_window_context_for_test(114_812, |owner| {
        install(owner);
        install_bookmarks(owner);
        for idx in 1..3 {
            owner.items.push(GridItem::ZipImage {
                zip_path: "left-lock-book.zip".into(),
                entry_name: format!("{idx}.png"),
            });
        }
        owner.visible_indices = vec![0, 1, 2];
        owner.thumbnails = vec![retained_texture(&ctx, "deleted-display"); 3];
        owner.still_seek_thumbnail_pages.insert(2);
    });
    app.with_window_context_for_test(child, |owner| {
        draw_frame(&ctx, owner, Locked, vec![]);
        owner.remove_book_bookmark(1);
        draw_frame(&ctx, owner, Locked, vec![]);
        confirm_bookmark_rows(owner, Vec::new());
        draw_frame(&ctx, owner, Locked, vec![]);
        assert!(owner.current_book_bookmarks.is_empty());
        assert_eq!(
            owner.requested.bookmark_retention.as_ref().unwrap().pages,
            HashSet::from([0])
        );
        assert!(matches!(owner.thumbnails[0], ThumbnailState::Loaded { .. }));
        owner.fullscreen_idx = Some(1);
        draw_frame(&ctx, owner, Locked, vec![]);
        assert_eq!(
            owner.requested.bookmark_retention.as_ref().unwrap().pages,
            HashSet::from([0])
        );
        assert!(matches!(owner.thumbnails[0], ThumbnailState::Loaded { .. }));
        owner.settings.fullscreen_left_panel_tab =
            crate::settings::FullscreenLeftPanelTab::Adjustment;
        render_boundary(owner, &ctx);
        assert!(owner.requested.bookmark_retention.is_none());
        assert!(!owner.keep_set.contains(&0));
        assert!(matches!(owner.thumbnails[0], ThumbnailState::Evicted));
        // The real viewport draws no seek strip here, so it withdraws the seek pages itself.
        assert!(owner.still_seek_thumbnail_pages.is_empty());
    });
}

#[test]
fn unlocked_retained_bookmark_addition_survives_detached_seek_until_panel_close() {
    #[cfg(windows)]
    let _input = crate::key_input::lock_test_input();
    use crate::ui_adjustment_panel::left_panel_lock_1148_tests::{click_lock, draw_frame};
    use crate::ui_helpers::LeftPanelPresentation::{Locked, Transient};
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    crate::ui_fonts::configure_fonts(&ctx);
    let mut app = setup_app();
    let (service, events) =
        crate::book_bookmarks::BookBookmarkService::with_event_sender_for_test();
    app.book_bookmark_service = Some(service);
    let child = app.build_window_context_for_test(114_813, |owner| {
        install(owner);
        install_bookmarks(owner);
        for idx in 1..3 {
            owner.items.push(GridItem::ZipImage {
                zip_path: "left-lock-book.zip".into(),
                entry_name: format!("{idx}.png"),
            });
        }
        owner.visible_indices = vec![0, 1, 2];
        owner.thumbnails = vec![retained_texture(&ctx, "unlock-addition"); 3];
        owner.thumbnails[1] = ThumbnailState::Pending;
        prepare_thumbnail_requests(owner);
    });
    app.with_window_context_for_test(child, |owner| {
        draw_frame(&ctx, owner, Locked, vec![]);
        click_lock(&ctx, owner, Locked);
        assert!(!owner.fs_info_panel.left_locked);
        assert_eq!(owner.adjustment_mode, MetadataPanelOpenState::ByPointer);
        let mut rows = owner.current_book_bookmarks.clone();
        let draft = owner.current_book_bookmark_draft(1).unwrap();
        let added = crate::book_bookmarks::BookBookmark {
            id: 2,
            container_key: crate::book_bookmarks::container_key(&draft.container_path),
            container_path: draft.container_path,
            container_kind: draft.container_kind,
            page_identity: draft.page_identity,
            page_index_hint: 1,
            created_at_ms: 0,
            title: None,
        };
        owner.add_current_book_bookmark(1);
        assert_eq!(owner.book_bookmark_pending_requests.len(), 1);
        let request_id = *owner.book_bookmark_pending_requests.iter().next().unwrap();
        events
            .send(crate::book_bookmarks::BookBookmarkEvent::Added {
                request_id,
                result: Ok((added.clone(), true)),
            })
            .unwrap();
        owner.poll_book_bookmark_service_responses();
        assert!(owner.current_book_bookmarks_key.is_none());
        draw_frame(&ctx, owner, Transient, vec![]);
        rows.push(added);
        confirm_bookmark_rows(owner, rows);
        draw_frame(&ctx, owner, Transient, vec![]);
        assert_eq!(
            owner.requested.bookmark_retention.as_ref().unwrap().pages,
            HashSet::from([0, 1])
        );
        assert!(owner.requested.contains_key(&1));
        assert!(
            owner
                .reload_queue
                .as_ref()
                .unwrap()
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|req| req.idx == 1)
        );
        // Inject a completed cache hit through the real result consumer.
        let message = crate::thumb_loader::ThumbMsg::from_legacy_parts(
            1,
            Some(egui::ColorImage::filled([2, 2], egui::Color32::WHITE)),
            crate::thumb_loader::ThumbLoadOrigin::FinalCache,
            false,
            None,
            Some((2, 2)),
            None,
            false,
            false,
            owner.input_seq,
            owner.items_generation,
        );
        owner.poll_thumbnail_result_for_test(&ctx, message);
        assert!(matches!(owner.thumbnails[1], ThumbnailState::Loaded { .. }));
        assert!(!owner.requested.contains_key(&1));
        owner
            .reload_queue
            .as_ref()
            .unwrap()
            .0
            .lock()
            .unwrap()
            .clear();
        for pages in [&[2][..], &[][..], &[2][..]] {
            owner.ensure_still_seek_thumbnail_requests(&ctx, pages);
            assert_eq!(
                owner.still_seek_thumbnail_pages,
                pages.iter().copied().collect::<HashSet<_>>()
            );
            draw_frame(&ctx, owner, Transient, vec![]);
            for idx in [0, 1] {
                assert!(matches!(
                    owner.thumbnails[idx],
                    ThumbnailState::Loaded { .. }
                ));
                assert!(!owner.requested.contains_key(&idx));
            }
            assert!(
                owner
                    .reload_queue
                    .as_ref()
                    .unwrap()
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .all(|req| req.idx != 0 && req.idx != 1)
            );
        }
        owner.fullscreen_idx = Some(2);
        owner.close_fullscreen_adjustment_panel();
        render_boundary(owner, &ctx);
        assert!(owner.requested.bookmark_retention.is_none());
        for idx in [0, 1] {
            assert!(!owner.keep_set.contains(&idx));
            assert!(matches!(owner.thumbnails[idx], ThumbnailState::Evicted));
        }
    });
}
