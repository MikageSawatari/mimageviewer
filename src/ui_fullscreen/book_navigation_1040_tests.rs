use super::*;
use crate::app::{BookNavigationAdmission, BookOpenPosition, FsFolderNavigationOrigin};

pub(super) fn ready(ctx: &egui::Context) -> crate::app::AppTestEnvForTest {
    let mut app = page_turn_submission_tests::ready_app(ctx, SpreadMode::Single);
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.settings.page_turn_animation_enabled = false;
    let folder = app.tmp.path().join("books/current");
    std::fs::create_dir_all(&folder).unwrap();
    app.current_folder = Some(folder.clone());
    app.items = (0..4)
        .map(|idx| GridItem::Image(folder.join(format!("{idx}.png"))))
        .collect();
    // Snapshot activation captures the list's items and thumbnails together.
    // ready_app prepares fullscreen textures only, so complete the list fixture here.
    app.thumbnails = vec![ThumbnailState::Pending; app.items.len()];
    app.image_metas = vec![None; app.items.len()];
    app.details_order = app.visible_indices.clone();
    app.top_level_grid_view
        .replace_surface(crate::app::top_level_grid_view::TopLevelGridSurface::Folder);
    app
}

#[test]
fn script_1040_admission_covers_physical_tag_and_unsupported_origins() {
    use crate::app::top_level_grid_view::{
        CollectionGridIdentity, SmartFolderViewState, TopLevelGridSurface, TopLevelSearchView,
    };
    use crate::app::{ListOrderEntry, ListOrderEntryKind, ListOrderScope, ListOrderSnapshot};
    for origin in [
        "physical",
        "tag",
        "collection",
        "smart",
        "snapshot",
        "global",
        "fav",
        "filter",
        "expansion",
        "tag-root",
    ] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx);
        let folder = app.current_folder.clone().unwrap();
        match origin {
            "tag" | "tag-root" => {
                app.tag_view.active = true;
                app.tag_view.run = 7;
                app.top_level_grid_view
                    .begin(TopLevelGridSurface::Search(TopLevelSearchView::Tag), None);
                if origin == "tag" {
                    app.tag_view.nav_stack = vec![folder.clone()];
                    app.list_order = Some(Arc::new(ListOrderSnapshot {
                        owner: app.virtual_list_context_id(),
                        scope: ListOrderScope::Tag { run: 7 },
                        entries: vec![ListOrderEntry {
                            path: folder.clone(),
                            kind: ListOrderEntryKind::Folder,
                        }]
                        .into(),
                    }));
                    assert!(app.list_order_position().is_some());
                }
            }
            "collection" => {
                app.top_level_grid_view.begin(
                    TopLevelGridSurface::Collection(CollectionGridIdentity {
                        collection_id: crate::collection_store::CollectionId::new(),
                    }),
                    None,
                );
            }
            "smart" => {
                let mut state =
                    SmartFolderViewState::root(uuid::Uuid::new_v4(), vec![folder.clone()]);
                assert!(state.enter_containing_path(&folder));
                app.top_level_grid_view
                    .begin(TopLevelGridSurface::SmartFolder(state), None);
                assert!(app.smart_folder_book_navigation_available());
            }
            "snapshot" => {
                app.activate_snapshot(crate::snapshot::SnapshotSourceLabel::Mixed);
                assert!(app.is_snapshot_active());
            }
            "global" => app.global_search.active = true,
            "fav" => app.favsearch.active = true,
            "filter" => app.show_search_bar = true,
            "expansion" => app.items_are_subfolder_expansion_view = true,
            _ => {}
        }
        app.handle_fullscreen_sibling_nav_context_with_position(
            &ctx,
            0,
            false,
            false,
            BookOpenPosition::Last,
        );
        let accepted = matches!(origin, "physical" | "tag");
        assert_eq!(app.folder_nav_in_flight(), accepted, "{origin}");
        if accepted {
            assert_eq!(
                app.fs_holdover_tex
                    .as_deref()
                    .unwrap()
                    .folder_navigation_origin(),
                FsFolderNavigationOrigin::Single(BookNavigationAdmission::ExplicitLast),
                "{origin}"
            );
            assert!(
                matches!(
                    app.pending_folder_nav_mode_for_test(),
                    crate::app::FolderNavMode::SiblingFullscreen {
                        position: BookOpenPosition::Last
                    } | crate::app::FolderNavMode::ListOrder {
                        position: BookOpenPosition::Last,
                        ..
                    }
                ),
                "{origin}"
            );
        } else if matches!(origin, "collection" | "smart" | "snapshot") {
            assert_eq!(
                app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
                Some("この場所では末尾から開けません"),
                "{origin}"
            );
        } else {
            let expected = match origin {
                "filter" => FsNavNoOpReason::LocalFilterActive,
                "expansion" => FsNavNoOpReason::SubfolderExpansion,
                _ => FsNavNoOpReason::SearchSiblingUnsupported,
            };
            assert!(
                matches!(app.fs_boundary_hint, Some(FsBoundaryHint::NavNoOp { reason, .. }) if reason == expected),
                "{origin}"
            );
        }
        app.cancel_pending_folder_nav();
    }
}

#[cfg(windows)]
#[test]
fn script_1040_detached_physical_uses_existing_sibling_admission() {
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.navigation_scope = crate::app::ViewerNavigationScope::DetachedPhysical;
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    app.detached_viewer_independent_active = true;
    // Main-list filters are deliberately ignored by the existing physical predicate.
    app.global_search.active = true;
    assert!(app.detached_physical_folder_nav_available());
    app.handle_fullscreen_sibling_nav_context_with_position(
        &ctx,
        0,
        false,
        false,
        BookOpenPosition::Last,
    );
    assert!(app.folder_nav_in_flight());
    assert_eq!(
        app.fs_holdover_tex
            .as_deref()
            .unwrap()
            .folder_navigation_origin(),
        FsFolderNavigationOrigin::Single(BookNavigationAdmission::ExplicitLast)
    );
    app.cancel_pending_folder_nav();
}

#[test]
fn script_1040_single_admission_blocks_normal_and_last_requests_and_survives_recapture() {
    for admission in [
        BookNavigationAdmission::ListOrder,
        BookNavigationAdmission::ExplicitLast,
    ] {
        let ctx = egui::Context::default();
        let mut app = ready(&ctx);
        app.fs_holdover_tex = Some(Box::new(FsHoldover::FolderNavigation(
            None,
            FsFolderNavigationOrigin::Single(admission),
        )));
        app.fs_nav_locked_gen = Some(app.items_generation);
        assert!(app.fs_list_order_navigation_blocks_new_target());
        app.capture_fs_nav_holdover(0);
        assert_eq!(
            app.fs_holdover_tex
                .as_deref()
                .unwrap()
                .folder_navigation_origin(),
            FsFolderNavigationOrigin::Single(admission)
        );
        for position in [BookOpenPosition::First, BookOpenPosition::Last] {
            app.handle_fullscreen_sibling_nav_context_with_position(
                &ctx,
                0,
                false,
                false,
                position.clone(),
            );
            app.handle_fullscreen_list_order_nav_context_with_position(
                &ctx, 0, false, false, None, position,
            );
            app.handle_fullscreen_ctrl_nav_context(&ctx, 0, true, false);
            assert!(!app.folder_nav_in_flight());
            assert_eq!(
                app.fs_holdover_tex
                    .as_deref()
                    .unwrap()
                    .folder_navigation_origin(),
                FsFolderNavigationOrigin::Single(admission)
            );
        }
    }
    // The reverse direction also rejects Last before it can replace ordinary preparation.
    let ctx = egui::Context::default();
    let mut app = ready(&ctx);
    app.fs_nav_locked_gen = Some(app.items_generation);
    app.handle_fullscreen_sibling_nav_context_with_position(
        &ctx,
        0,
        false,
        false,
        BookOpenPosition::Last,
    );
    assert!(!app.folder_nav_in_flight());
    assert_eq!(app.fs_nav_locked_gen, Some(app.items_generation));
}

#[test]
fn book_1040_endpoint_matches_end_for_mixed_first_page_and_suppressed_continuous() {
    for flow in [
        ReadingFlow::Paged,
        ReadingFlow::Vertical,
        ReadingFlow::Horizontal,
    ] {
        for first_video in [false, true] {
            for suppression in ["none", "analysis", "compare", "edit", "panorama"] {
                let ctx = egui::Context::default();
                let mut app = ready(&ctx);
                app.reading_flow = flow;
                let folder = app.current_folder.clone().unwrap();
                app.items[3] = GridItem::Video(folder.join("last.mp4"));
                if first_video {
                    app.items[0] = GridItem::Video(folder.join("first.mp4"));
                }
                match suppression {
                    "analysis" => app.analysis_mode = true,
                    "compare" => app.compare_view_mode = crate::app::CompareViewMode::PinnedNormal,
                    "edit" => app.erase_mode = true,
                    "panorama" => {
                        if let Some(FsCacheEntry::Static { source_dims, .. }) =
                            app.fs_cache.get_mut(&0)
                        {
                            *source_dims = Some([240, 120]);
                        }
                        app.fs_exclusive_view = crate::fs_exclusive_view::FsExclusiveView::Panorama(
                            crate::panorama::PanoramaState::new(
                                0.0,
                                0.0,
                                crate::panorama::PanoProjection::Perspective,
                            ),
                        );
                        if !first_video {
                            assert!(app.is_panorama_mode_active(0));
                        }
                    }
                    _ => {}
                }
                app.fullscreen_idx = None;
                let candidate = app.normal_fullscreen_entry_candidate(true).unwrap();
                assert_eq!(candidate, 0);
                let original_idx = app.fullscreen_idx;
                let original_cache_len = app.fs_cache.len();
                let endpoint = app.fullscreen_boundary_endpoint(candidate, true).unwrap();
                assert_eq!(app.fullscreen_idx, original_idx);
                assert_eq!(app.fs_cache.len(), original_cache_len);
                assert!(app.fs_boundary_hint.is_none());
                assert_eq!(
                    app.fullscreen_boundary_jump_target(candidate, true),
                    Some(endpoint)
                );
                assert_eq!(
                    endpoint,
                    if !flow.is_paged() && !first_video && suppression == "none" {
                        2
                    } else {
                        3
                    }
                );
                // Physical still-only admission must keep the same policy at the final endpoint.
                assert_eq!(
                    app.fullscreen_boundary_endpoint_filtered(candidate, true, false),
                    Some(2)
                );
                assert_eq!(
                    app.fullscreen_boundary_endpoint(endpoint, true),
                    Some(endpoint)
                );
                assert!(app.fs_boundary_hint.is_none());
                assert_eq!(app.fullscreen_boundary_jump_target(endpoint, true), None);
                assert!(matches!(
                    app.fs_boundary_hint,
                    Some(FsBoundaryHint::Edge { at_end: true, .. })
                ));
            }
        }
    }
}

fn open_last_or_enter_then_end(
    app: &mut App,
    ctx: &egui::Context,
    target: usize,
    via_last_request: bool,
) {
    let first = app.normal_fullscreen_entry_candidate(true).unwrap();
    let source = app.current_folder.clone();
    app.viewer_presentation = ViewerPresentation::MainWindow;
    app.settings.detached_viewer_open_images_in_window = false;
    app.fullscreen_idx = None;
    app.fullscreen_page_slice = crate::page_split::PageSlice::Full;
    app.fullscreen_open_events_for_test.clear();
    // Exercise the position owner and deferred resolver before the actual open.
    // Supplying the endpoint to page navigation would bypass the Last request.
    assert_eq!(
        app.reopen_fullscreen_after_folder_nav_load_at(
            ctx,
            false,
            false,
            crate::app::HistoryTrigger::UserChosen,
            crate::app::ViewerOpenAdoption::ContextContinuation,
            if via_last_request {
                BookOpenPosition::Last
            } else {
                BookOpenPosition::First
            },
        ),
        "done"
    );
    if !via_last_request {
        assert_eq!(app.fullscreen_idx, Some(first));
        app.reconcile_fullscreen_page_slice(first);
        app.handle_fullscreen_boundary_jump(ctx, first, true, "book_1040_end_parity");
    }
    assert_eq!(app.fullscreen_idx, Some(target));
    let accepted: Vec<_> = app
        .fullscreen_open_events_for_test
        .iter()
        .filter(|event| matches!(event, crate::app::FullscreenOpenTestEvent::Accepted { .. }))
        .cloned()
        .collect();
    let expected_indices = if via_last_request {
        vec![target]
    } else {
        vec![first, target]
    };
    assert_eq!(
        accepted,
        expected_indices
            .into_iter()
            .map(|index| crate::app::FullscreenOpenTestEvent::Accepted {
                source: source.clone(),
                index,
                history_trigger: crate::app::HistoryTrigger::UserChosen,
            })
            .collect::<Vec<_>>()
    );
    assert!(app.fs_boundary_hint.is_none());
}

fn split_endpoint_landing(
    mode: SpreadMode,
    hidden_tail: bool,
    via_last_request: bool,
) -> (
    usize,
    crate::page_split::PageSlice,
    SpreadDisplayComposition,
) {
    let ctx = egui::Context::default();
    let mut app = page_turn_submission_tests::ready_app(&ctx, mode);
    app.current_folder = Some(PathBuf::from("c:/page-turn"));
    app.settings.page_turn_animation_enabled = false;
    if hidden_tail {
        app.visible_indices = vec![0, 1, 2];
    }
    app.viewer_navigation_caches.invalidate();
    let first = app.normal_fullscreen_entry_candidate(true).unwrap();
    let target = if hidden_tail { 2 } else { 3 };
    for idx in [first, target] {
        app.rotation_cache
            .insert(idx, crate::rotation_db::Rotation::None);
    }
    let Some(FsCacheEntry::Static { source_dims, .. }) = app.fs_cache.get_mut(&target) else {
        panic!("the target has a cached source");
    };
    *source_dims = Some([160, 90]);
    app.record_page_dims_for_spread(target, (160, 90));
    open_last_or_enter_then_end(&mut app, &ctx, target, via_last_request);
    assert_eq!(
        app.fullscreen_page_slice,
        crate::page_split::PageSlice::Full
    );
    // The renderer performs the same Full-to-first-half reconciliation after either open.
    app.reconcile_fullscreen_page_slice(target);
    let direction = crate::page_split::SplitDirection::from_spread_mode(mode).unwrap();
    assert_eq!(app.fullscreen_page_slice, direction.first());
    assert_ne!(app.fullscreen_page_slice, direction.second());
    let composition = app.spread_display_composition_for_anchor(target);
    (target, app.fullscreen_page_slice, composition)
}

fn composed_endpoint_landing(
    direction: crate::book_composition::ReadingDirection,
    cover: bool,
    hidden_endpoints: bool,
    via_last_request: bool,
) -> (
    usize,
    crate::page_split::PageSlice,
    SpreadDisplayComposition,
) {
    use crate::book_composition::fixtures;
    let mut book = fixtures::four_page_book(direction);
    book.cover_enabled = cover;
    if hidden_endpoints {
        book.hidden_pages = vec![fixtures::document_page(0), fixtures::document_page(3)];
    }
    let mut app = super::book_composition_tests::composed_app(&book);
    app.reading_flow = ReadingFlow::Paged;
    app.settings.page_turn_animation_enabled = false;
    app.settings.final_cover_spread_enabled = true;
    let first = app.normal_fullscreen_entry_candidate(true).unwrap();
    let target = if hidden_endpoints { 1 } else { 3 };
    let ctx = egui::Context::default();
    open_last_or_enter_then_end(&mut app, &ctx, target, via_last_request);
    app.reconcile_fullscreen_page_slice(target);
    assert_eq!(
        app.fullscreen_page_slice,
        crate::page_split::PageSlice::Full
    );
    assert!(
        matches!(app.items[target], GridItem::PdfPage { page_num, .. }
        if page_num == if hidden_endpoints { 2 } else { 3 })
    );
    if hidden_endpoints {
        assert!(app.items.iter().all(|item| matches!(
            item,
            GridItem::PdfPage {
                page_num: 1 | 2,
                ..
            }
        )));
    }
    let landing = app.spread_display_composition_for_anchor(target);
    if cover {
        assert_eq!(landing.navigation_pages(), vec![target]);
        assert!(
            landing
                .pages_in_reading_order()
                .iter()
                .any(|page| page.idx == first && page.role == SpreadPageRole::FrontCoverSupplement)
        );
        assert_ne!(
            target, first,
            "the supplemental cover is not the terminal reading position"
        );
    } else {
        assert_eq!(landing.navigation_pages(), vec![target - 1, target]);
    }
    (target, app.fullscreen_page_slice, landing)
}

#[test]
fn book_1040_last_matches_existing_end_with_spread_split_and_hidden() {
    use crate::book_composition::ReadingDirection as CompositionDirection;
    for direction in [CompositionDirection::Ltr, CompositionDirection::Rtl] {
        for cover in [false, true] {
            for hidden_endpoints in [false, true] {
                assert_eq!(
                    composed_endpoint_landing(direction, cover, hidden_endpoints, true),
                    composed_endpoint_landing(direction, cover, hidden_endpoints, false),
                    "{direction:?}, cover={cover}, hidden={hidden_endpoints}",
                );
            }
        }
    }
    for mode in [SpreadMode::SplitLtr, SpreadMode::SplitRtl] {
        for hidden_tail in [false, true] {
            assert_eq!(
                split_endpoint_landing(mode, hidden_tail, true),
                split_endpoint_landing(mode, hidden_tail, false),
                "{mode:?}, hidden_tail={hidden_tail}",
            );
        }
    }
}

#[test]
fn book_1053_ready_saved_landing_respects_hidden_pages_and_spread() {
    use crate::app::{BookResumeRead, HistoryTrigger, ViewerOpenAdoption};
    use crate::book_composition::{ReadingDirection as CompositionDirection, fixtures};
    use crate::book_resume_db::{PageIdentity, ReadingPosition};

    for direction in [CompositionDirection::Ltr, CompositionDirection::Rtl] {
        for hidden in [false, true] {
            let mut book = fixtures::four_page_book(direction);
            if hidden {
                book.hidden_pages = vec![fixtures::document_page(2)];
            }
            let mut app = super::book_composition_tests::composed_app(&book);
            let source = app.current_folder.clone().unwrap();
            let raw_page = crate::app::book_materialization::document_page_item(&source, 2);
            let position = BookOpenPosition::Saved(BookResumeRead::Captured {
                key: crate::book_resume_key::BookResumeKey::legacy(&source),
                position: Some(ReadingPosition {
                    page: 2,
                    identity: PageIdentity::for_item(&raw_page, None),
                }),
            });
            app.viewer_presentation = ViewerPresentation::MainWindow;
            app.settings.detached_viewer_open_images_in_window = false;
            app.settings.page_turn_animation_enabled = false;
            app.reading_flow = ReadingFlow::Paged;
            app.fullscreen_idx = None;
            let ctx = egui::Context::default();
            assert_eq!(
                app.reopen_fullscreen_after_folder_nav_load_at(
                    &ctx,
                    false,
                    false,
                    HistoryTrigger::UserChosen,
                    ViewerOpenAdoption::ContextContinuation,
                    position,
                ),
                "done"
            );
            let expected = if hidden { 0 } else { 2 };
            assert_eq!(app.fullscreen_idx, Some(expected));
            let landing = app.spread_display_composition_for_anchor(expected);
            assert_eq!(landing.navigation_pages(), vec![expected, expected + 1]);
            assert_eq!(app.reading_direction, composition_view_direction(direction));
        }
    }
}
