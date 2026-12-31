//! Headless ROOT and child-viewport scenario driver. No native windows are launched.

#![cfg(all(test, windows))]

use super::paint_record_test_support::{
    PaintRecord, WhiteCompanionPaintRecord, paint_records, white_companion_paint_records,
    with_capture,
};
use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

mod script_927;

// Observe the actual root-tail decision without re-evaluating it with synthetic mount data.
std::thread_local! {
    static ROOT_FS_CLEANUP_DECISIONS: RefCell<Option<Vec<bool>>> = const { RefCell::new(None) };
}

pub(super) fn record_root_fs_cleanup(pending: bool) {
    ROOT_FS_CLEANUP_DECISIONS.with_borrow_mut(|capture| {
        if let Some(decisions) = capture {
            decisions.push(pending);
        }
    });
}

fn capture_root_fs_cleanup<T>(run: impl FnOnce() -> T) -> (T, Vec<bool>) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ROOT_FS_CLEANUP_DECISIONS.with_borrow_mut(|capture| *capture = None);
        }
    }
    ROOT_FS_CLEANUP_DECISIONS.with_borrow_mut(|capture| {
        assert!(capture.is_none(), "nested root cleanup capture");
        *capture = Some(Vec::new());
    });
    let _reset = Reset;
    let result = run();
    let decisions = ROOT_FS_CLEANUP_DECISIONS.with_borrow_mut(|capture| capture.take().unwrap());
    (result, decisions)
}

#[test]
fn multiwindow_rating_folder_reload_keeps_sibling_order_and_generation() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = super::tests::phase_c_support::setup_app();
    let ctx = egui::Context::default();
    let nav_root = app.tmp.path().join("r2-navigation");
    let main_folder = nav_root.join("a");
    let next_folder = nav_root.join("b");
    std::fs::create_dir_all(&main_folder).unwrap();
    std::fs::create_dir_all(&next_folder).unwrap();
    for name in ["a.jpg", "b.jpg"] {
        std::fs::write(main_folder.join(name), b"image").unwrap();
        std::fs::write(next_folder.join(name), b"image").unwrap();
    }
    let a_key = crate::adjustment_db::normalize_path(&main_folder.join("a.jpg"));
    let b_key = crate::adjustment_db::normalize_path(&main_folder.join("b.jpg"));
    app.rating_db
        .as_ref()
        .unwrap()
        .set_user_rating(&b_key, 5, None)
        .unwrap();
    let spec = crate::rating_sort::RatingSortSpec {
        direction: crate::rating_sort::RatingSortDirection::Desc,
        unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
    };
    crate::rating_sort::with_test_rating_order(spec, || {
        app.load_folder_and_finish_for_test(main_folder.clone());
        wait_for_list_hydration(&mut app, &ctx);
    });
    let main_order = app
        .items
        .iter()
        .map(|item| item.name().into_owned())
        .collect::<Vec<_>>();
    assert_eq!(main_order, ["b.jpg", "a.jpg"]);
    let main_generation = app.items_generation;
    let main_rating_cache = app.rating_cache.clone();
    let main_seen_generation = app.rating_session_write_seen_generation;
    let detached = app.build_active_context_for_test(Some(902), DetachedSource::Image, |_| {});
    crate::rating_sort::with_test_rating_order(spec, || {
        app.with_viewer_context(detached, |mounted| {
            mounted.load_folder_and_finish_for_test(main_folder.clone());
            wait_for_list_hydration(mounted, &ctx);
        })
        .unwrap();
    });
    app.with_viewer_context(detached, |mounted| {
        assert_eq!(
            mounted
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.jpg", "a.jpg"]
        );
    })
    .unwrap();
    app.rating_db
        .as_ref()
        .unwrap()
        .set_user_rating(&a_key, 5, None)
        .unwrap();
    app.rating_db
        .as_ref()
        .unwrap()
        .set_user_rating(&b_key, 4, None)
        .unwrap();
    crate::rating_sort::with_test_rating_order(spec, || {
        app.with_viewer_context(detached, |mounted| {
            mounted.load_folder_and_finish_for_test(main_folder.clone());
            wait_for_list_hydration(mounted, &ctx);
        })
        .unwrap();
    });
    assert_eq!(app.items_generation, main_generation);
    assert_eq!(app.rating_cache, main_rating_cache);
    assert_eq!(
        app.rating_session_write_seen_generation,
        main_seen_generation
    );
    assert_eq!(
        app.items
            .iter()
            .map(|item| item.name().into_owned())
            .collect::<Vec<_>>(),
        main_order
    );
    app.with_viewer_context(detached, |mounted| {
        assert_eq!(
            mounted
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a.jpg", "b.jpg"]
        );
        assert_eq!(mounted.rating_cache.get(&0), Some(&5));
        assert_eq!(mounted.rating_cache.get(&1), Some(&4));
    })
    .unwrap();

    // The detached folder-navigation entry must materialize Rating order in its
    // own bundle, without changing the main bundle still showing the first folder.
    app.rating_db
        .as_ref()
        .unwrap()
        .set_user_rating(
            &crate::adjustment_db::normalize_path(&next_folder.join("b.jpg")),
            5,
            None,
        )
        .unwrap();
    app.with_viewer_context(detached, |mounted| {
        mounted.start_folder_nav(main_folder.clone(), true, FolderNavMode::Grid);
    })
    .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    crate::rating_sort::with_test_rating_order(spec, || {
        loop {
            let applied = app
                .with_viewer_context(detached, |mounted| {
                    if let Some(result) = mounted.poll_folder_nav() {
                        mounted.apply_folder_nav_result(&ctx, result);
                        wait_for_list_hydration(mounted, &ctx);
                        true
                    } else {
                        false
                    }
                })
                .unwrap();
            if applied {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "detached folder nav timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    app.with_viewer_context(detached, |mounted| {
        assert_eq!(
            mounted.current_folder.as_deref(),
            Some(next_folder.as_path())
        );
        assert_eq!(
            mounted
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.jpg", "a.jpg"]
        );
        assert_eq!(mounted.rating_cache.get(&0), Some(&5));
        assert_eq!(mounted.rating_cache.get(&1), Some(&0));
    })
    .unwrap();
    assert_eq!(app.items_generation, main_generation);
    assert_eq!(app.rating_cache, main_rating_cache);
}

const ROOT_SIZE: egui::Vec2 = egui::vec2(1200.0, 800.0);

#[test]
fn rating_publication_reaches_main_and_two_detached_without_reordering_siblings() {
    let _epoch = crate::page_edit_write_epoch::TestEpochScope::fresh();
    let mut app = super::tests::phase_c_support::setup_app();
    let ctx = egui::Context::default();
    let folder = app.tmp.path().join("r3-shared-ratings");
    std::fs::create_dir_all(&folder).unwrap();
    for name in ["a.jpg", "b.jpg"] {
        std::fs::write(folder.join(name), b"image").unwrap();
    }
    let a_key = crate::adjustment_db::normalize_path(&folder.join("a.jpg"));
    let b_key = crate::adjustment_db::normalize_path(&folder.join("b.jpg"));
    app.rating_db
        .as_ref()
        .unwrap()
        .set_user_rating(&b_key, 5, None)
        .unwrap();
    let spec = crate::rating_sort::RatingSortSpec {
        direction: crate::rating_sort::RatingSortDirection::Desc,
        unrated_position: crate::rating_sort::RatingSortUnratedPosition::BelowAll,
    };
    let mut filter = [false; 6];
    filter[5] = true;
    app.settings.rating_filter = filter;
    crate::rating_sort::with_test_rating_order(spec, || {
        app.load_folder_and_finish_for_test(folder.clone());
        wait_for_list_hydration(&mut app, &ctx);
    });
    let main_generation = app.items_generation;
    let first = app.build_active_context_for_test(Some(911), DetachedSource::Image, |_| {});
    let second = app.build_active_context_for_test(Some(912), DetachedSource::Image, |_| {});
    for id in [first, second] {
        crate::rating_sort::with_test_rating_order(spec, || {
            app.with_viewer_context(id, |mounted| {
                mounted.load_folder_and_finish_for_test(folder.clone());
                wait_for_list_hydration(mounted, &ctx);
            })
            .unwrap();
        });
    }
    app.with_viewer_context(first, |mounted| {
        mounted
            .write_user_ratings_shared(&[(a_key.clone(), 5, None), (b_key.clone(), 4, None)])
            .unwrap();
        assert_eq!(
            mounted
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.jpg", "a.jpg"]
        );
        assert_eq!(mounted.rating_cache.get(&0), Some(&4));
        assert_eq!(mounted.rating_cache.get(&1), Some(&5));
        assert_eq!(mounted.visible_indices, [1]);
    })
    .unwrap();
    assert_eq!(app.items_generation, main_generation);
    assert_eq!(
        app.items
            .iter()
            .map(|item| item.name().into_owned())
            .collect::<Vec<_>>(),
        ["b.jpg", "a.jpg"]
    );
    assert_eq!(app.rating_cache.get(&0), Some(&4));
    assert_eq!(app.rating_cache.get(&1), Some(&5));
    assert_eq!(app.visible_indices, [1]);
    let second_generation = app
        .with_viewer_context(second, |mounted| {
            assert_eq!(
                mounted
                    .items
                    .iter()
                    .map(|item| item.name().into_owned())
                    .collect::<Vec<_>>(),
                ["b.jpg", "a.jpg"]
            );
            assert_eq!(mounted.rating_cache.get(&0), Some(&4));
            assert_eq!(mounted.rating_cache.get(&1), Some(&5));
            assert_eq!(mounted.visible_indices, [1]);
            mounted.items_generation
        })
        .unwrap();
    crate::rating_sort::with_test_rating_order(spec, || {
        app.with_viewer_context(first, |mounted| {
            mounted.load_folder_and_finish_for_test(folder.clone());
            wait_for_list_hydration(mounted, &ctx);
        })
        .unwrap();
    });
    app.with_viewer_context(first, |mounted| {
        assert_eq!(
            mounted
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["a.jpg", "b.jpg"]
        );
    })
    .unwrap();
    assert_eq!(app.items_generation, main_generation);
    app.with_viewer_context(second, |mounted| {
        assert_eq!(mounted.items_generation, second_generation);
        assert_eq!(
            mounted
                .items
                .iter()
                .map(|item| item.name().into_owned())
                .collect::<Vec<_>>(),
            ["b.jpg", "a.jpg"]
        );
    })
    .unwrap();
}

const CHILD_SIZE: egui::Vec2 = egui::vec2(960.0, 720.0);

struct ScenarioFrame {
    number: usize,
    records: HashMap<egui::ViewportId, Vec<PaintRecord>>,
    white: HashMap<egui::ViewportId, Vec<WhiteCompanionPaintRecord>>,
    errors: HashMap<egui::ViewportId, Vec<String>>,
    labels: HashMap<egui::ViewportId, Vec<String>>,
}

fn visible_labels(output: &egui::FullOutput) -> Vec<String> {
    fn collect(shape: &egui::Shape, labels: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => labels.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, labels)),
            _ => {}
        }
    }
    let mut labels = vec![];
    for shape in &output.shapes {
        collect(&shape.shape, &mut labels);
    }
    labels
}

fn run_depth_dialog_owner_case(host: &'static str, export: bool) {
    std::thread::spawn(move || {
        let _input = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        // This scenario starts with an already open viewer, after startup navigation.
        app.initialized = true;
        app.indexer_init.mark_unavailable_if_not_ready();
        let mut viewer = if host.starts_with("linked") {
            super::depth_main_window_tests::RootDepthViewer::linked(&mut app)
        } else {
            super::depth_main_window_tests::RootDepthViewer::new(&mut app)
        };
        if export {
            viewer.ready(&mut app);
            viewer.frame(&mut app, vec![]);
            viewer.frame(&mut app, vec![]);
            let button = viewer.label("書き出し…").center();
            viewer.click(&mut app, button, false);
            assert!(app.depth_export_dialog_open());
        } else {
            app.set_fs_exclusive_view(
                crate::fs_exclusive_view::FsExclusiveView::None,
                "addon_owner_scenario",
            );
        }
        if host == "grid" {
            app.close_fullscreen();
        }
        if host == "fullscreen" {
            app.viewer_presentation = ViewerPresentation::Fullscreen;
            app.native_video_in_window_active = false;
            app.settings.video_in_window_mode = false;
        }
        let ctx = viewer.ctx.clone();
        let sibling_id = 88_950;
        let media_path = app.tmp.path().join("disconnected-dialog-media.mp4");
        let render = app.wgpu_render_state.clone();
        let mut sibling = None;
        if host.contains("independent") || host.ends_with("parked-media") {
            let configure = |owner: &mut App| {
                super::depth_view_tests::install_pages(owner, &ctx);
                owner.wgpu_render_state = render.clone();
                crate::app::source_texture_test_support::seed(owner, &ctx, 0);
                owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                owner.detached_viewer_independent_active = true;
                owner.native_video_in_window_active = false;
                owner.set_fs_exclusive_view(
                    crate::fs_exclusive_view::FsExclusiveView::None,
                    "addon_sibling",
                );
                if host.ends_with("video") || host.ends_with("parked-media") {
                    let path = media_path.clone();
                    owner.items[0] = GridItem::Video(path.clone());
                    owner.fs_cache.insert(
                        0,
                        FsCacheEntry::Video {
                            player: Box::new(crate::video::VideoPlayer::disconnected_for_test(
                                path, 3.0,
                            )),
                            load_seq: 0,
                        },
                    );
                }
            };
            sibling = Some(if host.ends_with("parked-media") {
                let id = app.push_window_context_for_test(&ctx, sibling_id, configure);
                app.transition_detached_window_state(
                    sibling_id,
                    DetachedWindowState::ParkedLive,
                    "depth_dialog_test",
                );
                id
            } else {
                app.build_active_context_for_test(
                    Some(sibling_id),
                    DetachedSource::Image,
                    configure,
                )
            });
        }
        if !export {
            app.depth_setup
                .set_status_for_test(crate::addon::AddonStatus::Missing);
            if host == "grid" {
                app.request_depth_addon_setup(&ctx);
            } else {
                app.toggle_depth_parallax(&ctx, 0);
            }
            assert!(app.depth_setup.dialog_open_for_test());
        }
        let mut driver = ScenarioDriver::with_ctx(ctx);
        let expected_presentation = app.viewer_presentation;
        let assert_viewer_alive = |app: &App| {
            if host != "grid" {
                assert_eq!(
                    app.fullscreen_idx,
                    Some(0),
                    "{host}: main viewer remains open"
                );
                assert_eq!(
                    app.viewer_presentation, expected_presentation,
                    "{host}: presentation remains unchanged"
                );
            }
        };
        assert_viewer_alive(&app);
        if host == "fullscreen" {
            driver.focus(app.fullscreen_viewport_id());
        }
        let mut last = driver.root(&mut app);
        assert_viewer_alive(&app);
        for _ in 0..3 {
            last = driver.root(&mut app);
            assert_viewer_alive(&app);
        }
        let title = if export {
            "3D 写真の書き出し"
        } else {
            "3D 写真の追加モデル"
        };
        let dialogs: Vec<_> = last
            .labels
            .iter()
            .filter(|(_, labels)| labels.iter().any(|s| s == title))
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(dialogs.len(), 1, "one dialog in {host}: {:?}", last.labels);
        if host == "grid" || host.starts_with("embedded") {
            assert_eq!(dialogs, vec![egui::ViewportId::ROOT], "{host}");
        } else {
            assert_ne!(
                dialogs[0],
                egui::ViewportId::ROOT,
                "{host}: ROOT must not draw a viewer-owned addon dialog"
            );
        }
        if let Some(sibling) = sibling {
            assert!(
                !app.with_viewer_context(sibling, |owner| owner
                    .depth_addon_dialog_in_mounted_viewer())
                    .unwrap()
            );
            assert!(
                last.labels
                    .get(&App::detached_image_window_viewport_id(sibling_id))
                    .is_some_and(|labels| !labels.iter().any(|s| s == title)),
                "sibling body ran without a main dialog: {host}"
            );
        }
        if host.starts_with("linked") && !export {
            app.close_fullscreen();
            driver.root(&mut app);
            let closed = driver.root(&mut app);
            assert!(
                closed
                    .labels
                    .get(&egui::ViewportId::ROOT)
                    .is_some_and(|labels| labels.iter().any(|s| s == title)),
                "addon returns to actual ROOT update after linked close"
            );
        }
        // Keep the generated viewer fixture alive through the application passes.
        viewer.shapes.clear();
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

macro_rules! depth_dialog_owner_scenario {
    ($name:ident, $host:literal, $export:literal) => {
        #[test]
        fn $name() {
            run_depth_dialog_owner_case($host, $export);
        }
    };
}
depth_dialog_owner_scenario!(multiwindow_depth_addon_grid, "grid", false);

#[test]
fn multiwindow_depth_paused_last_active_resume_close_does_not_register_passive_again() {
    std::thread::spawn(|| {
        for main_fullscreen in [false, true] {
            for depth in [false, true] {
                let mut app = setup_app_for_test();
                app.initialized = true;
                app.indexer_init.mark_unavailable_if_not_ready();
                let mut driver = ScenarioDriver::new();
                crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
                let ctx = driver.ctx.clone();
                super::depth_view_tests::install_pages(&mut app, &ctx);
                app.viewer_presentation = ViewerPresentation::Fullscreen;
                app.native_video_in_window_active = false;
                app.settings.fullscreen_keep_on_app_switch = true;
                if !main_fullscreen {
                    app.fullscreen_idx = None;
                }
                let path = app.tmp.path().join("paused-resume.png");
                save_portrait(&path, [60, 90, 120]);
                let window = 89_100;
                let owner = app.build_active_context_for_test(Some(window), DetachedSource::Image, |app| {
                    configure_active_still(app, &ctx, path, window, egui::Color32::LIGHT_BLUE);
                    if depth {
                        app.set_fs_exclusive_view(
                            crate::fs_exclusive_view::FsExclusiveView::Depth(
                                Box::new(crate::depth_parallax::DepthViewState::new(app.edit_request_owner_context()))),
                            "paused_resume_fixture",
                        );
                    }
                });
                app.last_active_detached_window_id = Some(window);
                assert!(app.pause_current_active_viewer_context(&ctx));
                assert_eq!(app.last_active_detached_window_id, Some(window));
                assert_eq!(app.active_viewer_context_id(), None);
                assert_eq!(app.detached_image_windows.iter().filter(|s| s.id == window).count(), 1);
                assert!(app.activate_detached_image_window_snapshot(&ctx, window));
                assert_eq!(app.active_viewer_context_id(), Some(owner));
                assert_eq!(app.detached_image_windows.iter().filter(|s| s.id == window).count(), 0,
                    "main_fullscreen={main_fullscreen} depth={depth}: active owns no passive snapshot");
                let viewport = App::detached_image_window_viewport_id(window);
                driver.focus(viewport);
                driver.root(&mut app);
                assert_eq!(app.accept_active_detached_window_close(&ctx, window, "paused_resume_close").map(|(accepted, _)| accepted), Some(true));
                assert!(app.locate_window_context(window).is_none());
                assert_eq!(app.viewer_context_residence(owner), ContextResidence::Retired);
                assert!(app.detached_window_state(window).is_none());
                assert!(!app.detached_image_windows.iter().any(|s| s.id == window));
                driver.focus(egui::ViewportId::ROOT);
                // First pass retires the old child; subsequent passes must never
                // seed it again from an orphan passive snapshot.
                for _ in 0..3 {
                    driver.root(&mut app);
                }
                assert!(!driver.known.borrow().contains(&viewport));
                assert!(!driver.callbacks.contains_key(&viewport));
                assert!(!app.deferred_detached_image_window_views.contains_key(&window));
                assert!(app.locate_window_context(window).is_none());
                assert!(app.detached_window_state(window).is_none());
            }
        }
    }).join().unwrap();
}
depth_dialog_owner_scenario!(multiwindow_depth_addon_embedded, "embedded", false);
depth_dialog_owner_scenario!(multiwindow_depth_export_embedded, "embedded", true);
depth_dialog_owner_scenario!(multiwindow_depth_addon_fullscreen, "fullscreen", false);
depth_dialog_owner_scenario!(multiwindow_depth_addon_linked, "linked", false);
depth_dialog_owner_scenario!(multiwindow_depth_export_linked, "linked", true);
depth_dialog_owner_scenario!(
    multiwindow_depth_addon_embedded_independent_still,
    "embedded-independent-still",
    false
);
depth_dialog_owner_scenario!(
    multiwindow_depth_export_embedded_independent_still,
    "embedded-independent-still",
    true
);
depth_dialog_owner_scenario!(
    multiwindow_depth_addon_embedded_independent_video,
    "embedded-independent-video",
    false
);
depth_dialog_owner_scenario!(
    multiwindow_depth_export_embedded_independent_video,
    "embedded-independent-video",
    true
);
depth_dialog_owner_scenario!(
    multiwindow_depth_addon_linked_parked_media,
    "linked-parked-media",
    false
);
depth_dialog_owner_scenario!(
    multiwindow_depth_export_linked_parked_media,
    "linked-parked-media",
    true
);

fn collect_visible_errors(shape: &egui::Shape, errors: &mut Vec<String>) {
    match shape {
        egui::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_visible_errors(shape, errors);
            }
        }
        egui::Shape::Text(text) => {
            let message = text.galley.text();
            if ["失敗", "エラー", "開けません", "読み込めません"]
                .iter()
                .any(|word| message.contains(word))
            {
                errors.push(message.to_owned());
            }
        }
        _ => {}
    }
}

fn error_messages(output: &egui::FullOutput) -> Vec<String> {
    let mut errors = Vec::new();
    for clipped in &output.shapes {
        collect_visible_errors(&clipped.shape, &mut errors);
    }
    errors
}

struct ScenarioDriver {
    ctx: egui::Context,
    frame: eframe::Frame,
    child_outputs: Rc<RefCell<Vec<(egui::ViewportId, egui::FullOutput)>>>,
    focused: Rc<RefCell<Option<egui::ViewportId>>>,
    known: Rc<RefCell<HashSet<egui::ViewportId>>>,
    child_events: Rc<RefCell<HashMap<egui::ViewportId, Vec<egui::Event>>>>,
    callbacks: HashMap<egui::ViewportId, Arc<egui::DeferredViewportUiCallback>>,
    number: usize,
}

#[test]
fn multiwindow_independent_media_exchange_does_not_register_a_and_closes_b_once() {
    std::thread::spawn(|| {
        use super::detached_media_exchange_tests as fixture;
        let mut app = setup_app_for_test();
        app.initialized = true;
        app.indexer_init.mark_unavailable_if_not_ready();
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        let root = app.tmp.path().to_path_buf();
        fixture::install_items(&mut app, &driver.ctx, &root, false);
        let (a, c) = fixture::activate_independent_media(&mut app, &driver.ctx);
        let main = (
            app.items.clone(),
            app.selected,
            app.fullscreen_idx,
            app.items_generation,
        );
        let va = App::detached_image_window_viewport_id(a);
        driver.focus(va);
        driver.root(&mut app);
        assert!(
            driver.known.borrow().contains(&va),
            "A registered its real child output before replacement"
        );
        app.with_active_viewer_context(|owner| {
            fixture::resolve_navigation(owner, &driver.ctx, Some(2), true);
        })
        .unwrap();
        let b = app.active_detached_window_id().unwrap();
        assert_ne!(a, b);
        let vb = App::detached_image_window_viewport_id(b);
        driver.focus(vb);
        for _ in 0..3 {
            driver.root(&mut app);
        }
        assert!(!driver.known.borrow().contains(&va));
        assert!(!driver.callbacks.contains_key(&va));
        assert!(driver.known.borrow().contains(&vb));
        assert_eq!(app.viewer_context_window(c), Some(b));
        assert_eq!(
            (
                app.items.clone(),
                app.selected,
                app.fullscreen_idx,
                app.items_generation
            ),
            main
        );
        app.with_active_viewer_context(|owner| {
            assert!(owner.detached_viewer_independent_active);
            owner.open_fullscreen_from_fs_navigation(&driver.ctx, 3, HistoryTrigger::UserChosen);
        })
        .unwrap();
        assert_eq!(app.active_detached_window_id(), Some(b));
        fixture::install_media(&mut app, 1);
        fixture::open_grid(&mut app, &driver.ctx, 1);
        assert!(
            app.locate_window_context(b).is_some(),
            "new list media preserves the independent still B"
        );
        assert!(app.detached_window_state(b).is_some());
        assert!(app.activate_detached_image_window_snapshot(&driver.ctx, b));
        assert_eq!(
            app.accept_active_detached_window_close(&driver.ctx, b, "exchange_close")
                .map(|(accepted, _)| accepted),
            Some(true)
        );
        assert_eq!(app.viewer_context_residence(c), ContextResidence::Retired);
        driver.focus(egui::ViewportId::ROOT);
        for _ in 0..3 {
            driver.root(&mut app);
        }
        for (id, viewport) in [(a, va), (b, vb)] {
            assert!(app.locate_window_context(id).is_none());
            assert!(app.detached_window_state(id).is_none());
            assert!(!driver.known.borrow().contains(&viewport));
            assert!(!driver.callbacks.contains_key(&viewport));
            assert!(!app.deferred_detached_image_window_views.contains_key(&id));
        }
    })
    .join()
    .unwrap();
}

impl ScenarioDriver {
    fn new() -> Self {
        Self::with_ctx(egui::Context::default())
    }

    fn with_ctx(ctx: egui::Context) -> Self {
        ctx.set_embed_viewports(false);
        crate::ui_fonts::configure_fonts(&ctx);
        let child_outputs = Rc::new(RefCell::new(Vec::new()));
        let focused = Rc::new(RefCell::new(None));
        let known = Rc::new(RefCell::new(HashSet::from([egui::ViewportId::ROOT])));
        let child_events = Rc::new(RefCell::new(
            HashMap::<egui::ViewportId, Vec<egui::Event>>::new(),
        ));
        let injected_events = Rc::clone(&child_events);
        let capture = Rc::clone(&child_outputs);
        let child_focus = Rc::clone(&focused);
        let child_known = Rc::clone(&known);
        egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
            let id = viewport.ids.this;
            child_known.borrow_mut().insert(id);
            let mut input =
                Self::input(id, *child_focus.borrow(), CHILD_SIZE, &child_known.borrow());
            input.events = injected_events.borrow_mut().remove(&id).unwrap_or_default();
            let output = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
            capture.borrow_mut().push((id, output));
        });
        Self {
            ctx,
            frame: eframe::Frame::_new_kittest(),
            child_outputs,
            focused,
            known,
            child_events,
            callbacks: HashMap::new(),
            number: 0,
        }
    }

    fn input(
        id: egui::ViewportId,
        focused: Option<egui::ViewportId>,
        size: egui::Vec2,
        known: &HashSet<egui::ViewportId>,
    ) -> egui::RawInput {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let focused_here = focused.map_or(id == egui::ViewportId::ROOT, |current| id == current);
        let mut input = egui::RawInput {
            viewport_id: id,
            focused: focused_here,
            screen_rect: Some(rect),
            ..Default::default()
        };
        for viewport in known {
            let viewport_rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                if *viewport == egui::ViewportId::ROOT {
                    ROOT_SIZE
                } else {
                    CHILD_SIZE
                },
            );
            let info = input.viewports.entry(*viewport).or_default();
            info.focused = Some(
                focused.map_or(*viewport == egui::ViewportId::ROOT, |current| {
                    *viewport == current
                }),
            );
            info.native_pixels_per_point = Some(1.0);
            info.inner_rect = Some(viewport_rect);
            info.outer_rect = Some(viewport_rect);
            if *viewport != egui::ViewportId::ROOT {
                info.parent = Some(egui::ViewportId::ROOT);
            }
        }
        input
    }

    fn root(&mut self, app: &mut App) -> ScenarioFrame {
        self.root_with_events(app, Vec::new())
    }

    fn root_with_events(&mut self, app: &mut App, events: Vec<egui::Event>) -> ScenarioFrame {
        self.number += 1;
        for (_, output) in self.child_outputs.borrow_mut().drain(..) {
            output.drop_without_applying_deltas();
        }
        let mut input = Self::input(
            egui::ViewportId::ROOT,
            *self.focused.borrow(),
            ROOT_SIZE,
            &self.known.borrow(),
        );
        input.events = events;
        let output = with_capture(|| {
            self.ctx.run_ui(input, |ui| {
                <App as eframe::App>::logic(app, ui.ctx(), &mut self.frame);
                <App as eframe::App>::ui(app, ui, &mut self.frame);
            })
        });
        let mut records = HashMap::new();
        let mut white = HashMap::new();
        let mut errors = HashMap::new();
        let mut labels = HashMap::new();
        labels.insert(egui::ViewportId::ROOT, visible_labels(&output));
        records.insert(
            egui::ViewportId::ROOT,
            paint_records(egui::ViewportId::ROOT, &output),
        );
        white.insert(
            egui::ViewportId::ROOT,
            white_companion_paint_records(egui::ViewportId::ROOT, &output),
        );
        errors.insert(egui::ViewportId::ROOT, error_messages(&output));
        for (id, output) in self.child_outputs.borrow_mut().drain(..) {
            labels.insert(id, visible_labels(&output));
            records.insert(id, paint_records(id, &output));
            white.insert(id, white_companion_paint_records(id, &output));
            errors.insert(id, error_messages(&output));
            output.drop_without_applying_deltas();
        }
        let registered = output
            .viewport_output
            .keys()
            .copied()
            .collect::<HashSet<_>>();
        self.callbacks.retain(|id, _| registered.contains(id));
        let mut known = registered;
        known.insert(egui::ViewportId::ROOT);
        *self.known.borrow_mut() = known;
        for (&id, viewport) in &output.viewport_output {
            if let Some(callback) = &viewport.viewport_ui_cb {
                self.callbacks.insert(id, Arc::clone(callback));
            }
        }
        output.drop_without_applying_deltas();
        ScenarioFrame {
            number: self.number,
            records,
            white,
            errors,
            labels,
        }
    }

    /// Deferred children repaint independently after ROOT registration. Their events
    /// become visible to the App on the next ROOT update.
    fn deferred(&mut self, id: egui::ViewportId) -> ScenarioFrame {
        self.deferred_with_events(id, Vec::new())
    }

    fn deferred_with_events(
        &mut self,
        id: egui::ViewportId,
        events: Vec<egui::Event>,
    ) -> ScenarioFrame {
        self.number += 1;
        let callback = Arc::clone(self.callbacks.get(&id).expect("ROOT registered child"));
        let mut input = Self::input(id, *self.focused.borrow(), CHILD_SIZE, &self.known.borrow());
        input.events = events;
        let output = with_capture(|| self.ctx.run_ui(input, |ui| callback(ui)));
        let mut records = HashMap::new();
        let mut white = HashMap::new();
        let mut errors = HashMap::new();
        let mut labels = HashMap::new();
        labels.insert(id, visible_labels(&output));
        records.insert(id, paint_records(id, &output));
        white.insert(id, white_companion_paint_records(id, &output));
        errors.insert(id, error_messages(&output));
        output.drop_without_applying_deltas();
        ScenarioFrame {
            number: self.number,
            records,
            white,
            errors,
            labels,
        }
    }

    fn focus(&mut self, id: egui::ViewportId) {
        *self.focused.borrow_mut() = Some(id);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParkedActivationCase {
    Click,
    TouchTap,
    Drag,
    TouchDrag,
    ModalInterruption,
    UncapturedModalInterruption,
    ActiveSibling,
    BarClose,
    TouchBarClose,
    OverviewTouchClose,
    OverviewCloseMargin,
    CanonicalFreshClick,
    StateInsideRelease,
    StateOutsideRelease,
    StateReenteredRelease,
    BufferedActiveClick,
}

fn realmachine50_parked_click_case(depth: bool, case: ParkedActivationCase) {
    realmachine50_parked_click_case_with_touch_policy(depth, case, false, false);
}

fn realmachine50_parked_click_case_with_touch_policy(
    depth: bool,
    case: ParkedActivationCase,
    gestures_disabled: bool,
    split_batch: bool,
) {
    realmachine50_parked_click_case_with_decode_delay(
        depth,
        case,
        gestures_disabled,
        split_batch,
        ParkedDecodeDelay::None,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ParkedDecodeDelay {
    None,
    First,
    Second,
}

fn realmachine50_parked_click_case_with_decode_delay(
    depth: bool,
    case: ParkedActivationCase,
    gestures_disabled: bool,
    split_batch: bool,
    decode_delay: ParkedDecodeDelay,
) {
    std::thread::spawn(move || {
        let _input = crate::key_input::lock_test_input();
        crate::touch_correlation::with_gestures_disabled(gestures_disabled, || {
        let mut app = setup_app_for_test();
        app.initialized = true;
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.fullscreen_keep_on_app_switch = true;
        app.settings.page_turn_animation_enabled = false;
        if case == ParkedActivationCase::TouchDrag {
            app.settings.touch_still_chrome_learned = true;
        }
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        let ctx = driver.ctx.clone();
        let paths = [app.tmp.path().join("first.png"), app.tmp.path().join("second.png")];
        for path in &paths { save_portrait(path, [60, 90, 120]); }
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = paths.iter().cloned().map(GridItem::Image).collect();
        app.image_metas = vec![None; 2];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.rebuild_visible_indices();
        app.spread_mode = crate::settings::SpreadMode::Single;
        // 別窓の文脈では世代が改まって捨てられる。表示は実ファイルの読み込みで決まる (§1.1155)。
        for idx in 0..2 {
            super::source_texture_test_support::seed(&mut app, &ctx, idx);
        }
        assert!(app.prepare_detached_context_for_grid_open(&ctx, 0));
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
        let first = app.active_detached_window_id().unwrap();
        let owner = app.locate_window_context(first).unwrap().0;
        assert_ne!(owner, app.viewer_context_main());
        let held_first_decode = (decode_delay == ParkedDecodeDelay::First).then(|| {
            app.with_viewer_context(owner, |viewer| {
                let pending = viewer.fs_pending.get_mut(&0).expect("first page decode must be pending before fixed frames");
                let (sender, empty_rx) = std::sync::mpsc::channel();
                (sender, std::mem::replace(&mut pending.rx, empty_rx))
            }).unwrap()
        });
        driver.focus(App::detached_image_window_viewport_id(first));
        for _ in 0..3 { driver.root(&mut app); }
        if let Some((_held_sender, rx)) = held_first_decode {
            app.with_viewer_context(owner, |viewer| {
                viewer.fs_pending.get_mut(&0).expect("first decode remains pending during fixed frames").rx = rx;
            }).unwrap();
        }
        wait_for_detached_page_display_ready(&mut app, &mut driver, first, "first before sibling open");
        let real_state = matches!(case, ParkedActivationCase::StateInsideRelease | ParkedActivationCase::StateOutsideRelease | ParkedActivationCase::StateReenteredRelease);
        let canonical_input = if real_state || matches!(case, ParkedActivationCase::CanonicalFreshClick | ParkedActivationCase::BufferedActiveClick | ParkedActivationCase::Drag | ParkedActivationCase::TouchDrag | ParkedActivationCase::TouchTap | ParkedActivationCase::BarClose | ParkedActivationCase::TouchBarClose | ParkedActivationCase::OverviewTouchClose | ParkedActivationCase::OverviewCloseMargin) {
            let registration = ctx.viewport_registration(App::detached_image_window_viewport_id(first)).unwrap();
            Some(crate::key_input::register_test_native_input_allocation(registration, 0x7675_0001))
        } else { None };
        if case == ParkedActivationCase::BufferedActiveClick {
            use egui_winit::pointer_input_observer::{NormalizedPointerInput as Phase, PointerInputSource as Source};
            let input = canonical_input.as_ref().unwrap();
            assert!(input.normalized_input(Phase::Pressed(Source::Mouse)).is_none());
            assert!(input.normalized_input(Phase::Released(Source::Mouse)).is_none());
            // Its raw click remains in the backend queue while ROOT opens a
            // sibling. Merely changing callback class must not re-own it.
        }
        app.with_viewer_context(owner, |viewer| {
            assert!(viewer.detached_viewer_independent_active);
            if real_state {
                viewer.fs_zoom = 2.0;
                viewer.fs_pan = egui::vec2(12.0, 8.0);
            }
            if depth {
                viewer.set_fs_exclusive_view(
                    crate::fs_exclusive_view::FsExclusiveView::Depth(
                        Box::new(crate::depth_parallax::DepthViewState::new(viewer.edit_request_owner_context()))),
                    "realmachine50_depth_before_pause",
                );
            }
        }).unwrap();
        if matches!(case, ParkedActivationCase::OverviewTouchClose | ParkedActivationCase::OverviewCloseMargin) {
            app.with_viewer_context(owner, |viewer| {
                // The image fixture seeds items directly. Supply the immutable
                // metadata that normal list hydration prepares before overview.
                viewer.page_identity_index = Arc::new(super::file_type_resume::PreparedPageIdentityIndex::prepare(
                    &viewer.items, viewer.current_folder.as_deref(), viewer.settings.file_type_visibility.clone()));
                assert!(viewer.prepared_page_overview_projection().is_some());
                assert!(viewer.open_page_overview_for_viewer(&ctx),
                    "overview fixture admission={:?}, owner={:?}, barrier={}, sequence={}",
                    viewer.page_overview_unavailable_reason(), viewer.page_overview_active_context_serial(),
                    viewer.page_turn_barrier_active(), viewer.fs_navigation_sequence_blocks_new_target());
            }).unwrap();
            driver.root(&mut app);
        }
        assert!(app.prepare_detached_context_for_grid_open(&ctx, 1));
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(1, HistoryTrigger::UserChosen);
        let second = app.active_detached_window_id().unwrap();
        assert_ne!(second, first);
        // 旧コードではこの assert で落ちた (§1.1155、First の遅延)。
        assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked));
        app.with_viewer_context(owner, |viewer| assert!(!viewer.fs_exclusive_view.is_depth())).unwrap();
        let sibling_owner = app.locate_window_context(second).unwrap().0;
        let held_second_decode = (decode_delay == ParkedDecodeDelay::Second).then(|| {
            assert_eq!(case, ParkedActivationCase::ActiveSibling);
            app.with_viewer_context(sibling_owner, |viewer| {
                let pending = viewer.fs_pending.get_mut(&1).expect("second page decode must be pending before root frame");
                let (sender, empty_rx) = std::sync::mpsc::channel();
                (sender, std::mem::replace(&mut pending.rx, empty_rx))
            }).unwrap()
        });
        driver.focus(App::detached_image_window_viewport_id(second));
        driver.root(&mut app);
        if case != ParkedActivationCase::ActiveSibling {
            assert_eq!(app.accept_active_detached_window_close(&ctx, second, "realmachine50_sibling_close").map(|(accepted, _)| accepted), Some(true));
        }
        let viewport = App::detached_image_window_viewport_id(first);
        let hwnd = 0x7675_0001;
        app.detached_window_hwnd_set(first, hwnd);
        app.set_detached_window_live_hwnds_for_test([hwnd]);
        driver.focus(egui::ViewportId::ROOT);
        for _ in 0..3 { driver.root(&mut app); }
        if let Some((_held_sender, rx)) = held_second_decode {
            app.with_viewer_context(sibling_owner, |viewer| {
                viewer.fs_pending.get_mut(&1).expect("second decode remains pending through root frame and fixed ROOT frames").rx = rx;
            }).unwrap();
        }
        if case == ParkedActivationCase::ActiveSibling {
            // The first window's click is delivered below; its ROOT commit parks second only after this wait.
            wait_for_detached_page_display_ready(&mut app, &mut driver, second, "second before first resumes");
        }
        assert!(driver.callbacks.contains_key(&viewport));
        if matches!(case, ParkedActivationCase::OverviewTouchClose | ParkedActivationCase::OverviewCloseMargin) {
            assert!(app.detached_image_windows.iter().find(|window| window.id == first).unwrap().display.overview().is_some());
        }
        driver.focus(viewport);
        let pos = if case == ParkedActivationCase::OverviewTouchClose {
            let rect = App::page_overview_window_close_rect(egui::Rect::from_min_size(egui::Pos2::ZERO, CHILD_SIZE));
            let pos = egui::pos2(rect.right() - 1.0, rect.center().y);
            assert!(!crate::ui_fullscreen::detached_image_window_bar_close_button_rect(
                egui::Rect::from_min_size(egui::Pos2::ZERO, CHILD_SIZE)).contains(pos));
            pos
        } else if case == ParkedActivationCase::OverviewCloseMargin {
            let rect = crate::ui_fullscreen::detached_image_window_bar_close_button_rect(
                egui::Rect::from_min_size(egui::Pos2::ZERO, CHILD_SIZE));
            let pos = egui::pos2(rect.left() + 1.0, rect.center().y);
            assert!(!App::page_overview_window_close_rect(
                egui::Rect::from_min_size(egui::Pos2::ZERO, CHILD_SIZE)).contains(pos));
            pos
        } else if matches!(case, ParkedActivationCase::BarClose | ParkedActivationCase::TouchBarClose) {
            crate::ui_fullscreen::detached_image_window_bar_close_button_rect(
                egui::Rect::from_min_size(egui::Pos2::ZERO, CHILD_SIZE)).center()
        } else { egui::pos2(80.0, 100.0) };
        let edge = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary,
            pressed, modifiers: egui::Modifiers::NONE };
        if case == ParkedActivationCase::BarClose {
            driver.deferred_with_events(viewport, vec![egui::Event::PointerMoved(pos)]);
        }
        let mut events = vec![egui::Event::PointerMoved(pos), edge(true)];
        if matches!(case, ParkedActivationCase::TouchTap | ParkedActivationCase::TouchDrag | ParkedActivationCase::TouchBarClose | ParkedActivationCase::OverviewTouchClose) {
            let touch = |phase| egui::Event::Touch { device_id: egui::TouchDeviceId(7), id: egui::TouchId(1), phase, pos, force: None };
            events.insert(0, touch(egui::TouchPhase::Start));
            events.push(touch(egui::TouchPhase::End));
        }
        if matches!(case, ParkedActivationCase::Drag | ParkedActivationCase::TouchDrag) {
            if case == ParkedActivationCase::TouchDrag {
                // End and its promoted release follow the motion in a later callback.
                events.pop();
                for moved in [egui::pos2(250.0, 170.0), pos] {
                    events.extend([egui::Event::Touch { device_id: egui::TouchDeviceId(7), id: egui::TouchId(1), phase: egui::TouchPhase::Move, pos: moved, force: None }, egui::Event::PointerMoved(moved)]);
                }
                events.push(egui::Event::Touch { device_id: egui::TouchDeviceId(7), id: egui::TouchId(1), phase: egui::TouchPhase::End, pos, force: None });
            } else {
                events.extend([egui::Event::PointerMoved(egui::pos2(250.0, 170.0)), egui::Event::PointerMoved(pos)]);
            }
        }
        if matches!(case, ParkedActivationCase::ModalInterruption | ParkedActivationCase::UncapturedModalInterruption) {
            let shared = app.deferred_detached_image_window_views[&first].clone();
            let origin = app.detached_activation_request(&ctx, first, DetachedActivationSource::ClientClick);
            if case == ParkedActivationCase::ModalInterruption {
                driver.deferred_with_events(viewport, events.clone());
            } else {
                // Only native control metadata is delivered here; activation
                // must still come from the actual deferred callback below.
                shared.feed_native_activation_boundary(origin.clone(), crate::key_input::NativeClientInputBoundary {
                    operation: egui::Id::unique("uncaptured-modal"), boundary: crate::key_input::NativeClientBoundary::Pressed,
                });
                events.insert(1, egui::Event::PointerInputProvenance(egui::Id::unique("uncaptured-modal")));
            }
            app.show_settings_restore = true;
            assert!(app.common_modal_dialog_open());
            driver.root(&mut app);
            app.show_settings_restore = false;
            driver.root(&mut app);
            if case == ParkedActivationCase::ModalInterruption {
                events = Vec::new();
            } else {
                shared.feed_native_activation_boundary(origin, crate::key_input::NativeClientInputBoundary {
                    operation: egui::Id::unique("uncaptured-modal"), boundary: crate::key_input::NativeClientBoundary::Released,
                });
            }
        }
        events.push(edge(false));
        if matches!(case, ParkedActivationCase::TouchTap | ParkedActivationCase::TouchDrag | ParkedActivationCase::TouchBarClose | ParkedActivationCase::OverviewTouchClose) { events.push(egui::Event::PointerGone); }
        if matches!(case, ParkedActivationCase::CanonicalFreshClick | ParkedActivationCase::Drag | ParkedActivationCase::TouchDrag | ParkedActivationCase::TouchTap | ParkedActivationCase::BarClose | ParkedActivationCase::TouchBarClose | ParkedActivationCase::OverviewTouchClose | ParkedActivationCase::OverviewCloseMargin) {
            use egui_winit::pointer_input_observer::{NormalizedPointerInput as Phase, PointerInputSource as Source};
            let input = canonical_input.as_ref().unwrap();
            let touch = matches!(case, ParkedActivationCase::TouchTap | ParkedActivationCase::TouchDrag | ParkedActivationCase::TouchBarClose | ParkedActivationCase::OverviewTouchClose);
            let source = if touch { Source::Touch(1) } else { Source::Mouse };
            let operation = input.normalized_input(Phase::Pressed(source)).expect("parked canonical owner proves the press");
            if !split_batch && !matches!(case, ParkedActivationCase::Drag | ParkedActivationCase::TouchDrag) {
                assert!(input.normalized_input(Phase::Released(source)).is_none());
            }
            events.insert(if touch { 0 } else { 1 }, egui::Event::PointerInputProvenance(operation));
        }
        let pan_before = app.with_viewer_context(owner, |viewer| (viewer.fs_zoom, viewer.fs_pan)).unwrap();
        if real_state {
            use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
            crate::key_input::install_normalized_pointer_input_observer(&ctx);
            let mut state = realmachine55_pointer_state(&ctx, viewport);
            let mouse = |phase| WindowEvent::MouseInput { device_id: DeviceId::dummy(), state: phase, button: MouseButton::Left };
            state.on_pointer_event(&mouse(ElementState::Pressed), 2.0);
            state.on_pointer_event(&WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: winit::dpi::PhysicalPosition::new(if case == ParkedActivationCase::StateInsideRelease { 500.0 } else { -40.0 }, 340.0) }, 2.0);
            if case != ParkedActivationCase::StateInsideRelease {
                // Captured outside motion followed by TrackMouseEvent's leave.
                state.on_pointer_event(&WindowEvent::CursorLeft { device_id: DeviceId::dummy() }, 2.0);
            }
            if case == ParkedActivationCase::StateReenteredRelease {
                state.on_pointer_event(&WindowEvent::CursorEntered { device_id: DeviceId::dummy() }, 2.0);
                state.on_pointer_event(&WindowEvent::CursorMoved { device_id: DeviceId::dummy(), position: winit::dpi::PhysicalPosition::new(160.0, 200.0) }, 2.0);
            }
            driver.deferred_with_events(viewport, state.egui_input_mut().take().events);
            app.process_deferred_detached_image_window_events_for_test(&ctx);
            assert!(!app.detached_window_deferred_activation_pending(first), "held State drag cannot resume");
            assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked));
            state.on_pointer_event(&mouse(ElementState::Released), 2.0);
            driver.deferred_with_events(viewport, state.egui_input_mut().take().events);
            assert!(!ctx.input_for(viewport, |input| input.pointer.primary_down()), "physical release must terminate egui hold without inventing position");
            if case == ParkedActivationCase::StateOutsideRelease {
                assert_eq!(ctx.input_for(viewport, |input| input.pointer.hover_pos()), None);
            }
        } else if matches!(case, ParkedActivationCase::Drag | ParkedActivationCase::TouchDrag) {
            let release = events.iter().position(|event| matches!(event, egui::Event::Touch { phase: egui::TouchPhase::End, .. }))
                .unwrap_or_else(|| events.iter().position(|event| matches!(event, egui::Event::PointerButton { pressed: false, .. })).unwrap());
            let released = events.split_off(release);
            driver.deferred_with_events(viewport, events);
            app.process_deferred_detached_image_window_events_for_test(&ctx);
            assert!(!app.detached_window_deferred_activation_pending(first), "held drag cannot resume before release");
            assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked));
            assert_eq!(app.with_viewer_context(owner, |viewer| (viewer.fullscreen_idx, viewer.fs_zoom, viewer.fs_pan)).unwrap(), (Some(0), pan_before.0, pan_before.1));
            use egui_winit::pointer_input_observer::{NormalizedPointerInput as Phase, PointerInputSource as Source};
            let source = if case == ParkedActivationCase::TouchDrag { Source::Touch(1) } else { Source::Mouse };
            assert!(canonical_input.as_ref().unwrap().normalized_input(Phase::Released(source)).is_none());
            driver.deferred_with_events(viewport, released);
        } else if split_batch {
            assert_eq!(case, ParkedActivationCase::TouchTap);
            let end = events.iter().position(|event| matches!(event,
                egui::Event::Touch { phase: egui::TouchPhase::End, .. })).unwrap();
            let released = events.split_off(end);
            driver.deferred_with_events(viewport, events);
            app.process_deferred_detached_image_window_events_for_test(&ctx);
            assert!(!app.detached_window_deferred_activation_pending(first));
            assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked));
            assert!(canonical_input.as_ref().unwrap().normalized_input(
                egui_winit::pointer_input_observer::NormalizedPointerInput::Released(
                    egui_winit::pointer_input_observer::PointerInputSource::Touch(1))).is_none());
            driver.deferred_with_events(viewport, released);
        } else {
            driver.deferred_with_events(viewport, events);
        }
        let main = app.viewer_context_main();
        let main_before = app.with_viewer_context_ref(main, |viewer| (viewer.selected(), viewer.items_generation())).unwrap();
        app.process_deferred_detached_image_window_events_for_test(&ctx);
        if matches!(case, ParkedActivationCase::BarClose | ParkedActivationCase::TouchBarClose | ParkedActivationCase::OverviewTouchClose) {
            assert!(app.detached_window_state(first).is_none());
            assert!(app.locate_window_context(first).is_none());
            assert!(!app.detached_window_deferred_activation_pending(first));
            assert!(app.active_detached_window_id().is_none());
            assert_eq!(app.with_viewer_context_ref(main, |viewer| (viewer.selected(), viewer.items_generation())).unwrap(), main_before);
            return;
        }
        if case == ParkedActivationCase::OverviewCloseMargin {
            assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked));
            assert_eq!(app.locate_window_context(first).unwrap().0, owner);
            assert!(!app.detached_window_deferred_activation_pending(first));
            assert!(app.active_detached_window_id().is_none());
            app.with_viewer_context(owner, |viewer| assert!(viewer.page_overview_view().is_some())).unwrap();
            assert_eq!(app.with_viewer_context_ref(main, |viewer| (viewer.selected(), viewer.items_generation())).unwrap(), main_before);
            return;
        }
        if matches!(case, ParkedActivationCase::ModalInterruption | ParkedActivationCase::UncapturedModalInterruption | ParkedActivationCase::BufferedActiveClick) {
            assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked));
            assert!(!app.detached_window_deferred_activation_pending(first));
            assert!(app.active_detached_window_id().is_none());
            driver.root(&mut app);
            let mut fresh = vec![egui::Event::PointerMoved(pos), edge(true), edge(false)];
            if let Some(input) = canonical_input.as_ref() {
                use egui_winit::pointer_input_observer::{NormalizedPointerInput as Phase, PointerInputSource as Source};
                let operation = input.normalized_input(Phase::Pressed(Source::Mouse)).unwrap();
                input.normalized_input(Phase::Released(Source::Mouse));
                fresh.insert(1, egui::Event::PointerInputProvenance(operation));
            }
            driver.deferred_with_events(viewport, fresh);
            app.process_deferred_detached_image_window_events_for_test(&ctx);
        }
        assert!(app.detached_window_deferred_activation_pending(first));
        assert_ne!(app.active_detached_window_id(), Some(first), "callback handoff only queues, root commits");
        driver.root(&mut app);
        assert_eq!(app.active_detached_window_id(), Some(first),
            "the paused viewport received a complete click, even though neither OS sample contained its down edge");
        assert_eq!(app.active_viewer_context_id(), Some(owner));
        assert_eq!(app.viewer_context_window(owner), Some(first));
        assert_eq!(app.with_viewer_context_ref(main, |viewer| (viewer.selected(), viewer.items_generation())).unwrap(), main_before);
        if case == ParkedActivationCase::ActiveSibling {
            // 旧コードでは 2 つ目が閉じられ、ここで落ちた (§1.1155、Second の遅延)
            assert_eq!(app.locate_window_context(second).unwrap().0, sibling_owner);
            assert_eq!(app.viewer_context_window(sibling_owner), Some(second));
            assert_eq!(app.detached_window_state(second), Some(DetachedWindowState::Parked));
            app.with_viewer_context(sibling_owner, |viewer| assert_eq!(viewer.fullscreen_idx, Some(1))).unwrap();
        }
        assert!(!app.detached_image_windows.iter().any(|window| window.id == first));
        app.with_viewer_context(owner, |viewer| assert_eq!(viewer.fullscreen_idx, Some(0),
            "the activation click must not turn the reactivated viewer page")).unwrap();
        driver.root(&mut app);
        assert_eq!(app.active_detached_window_id(), Some(first));
        app.with_viewer_context(owner, |viewer| assert_eq!(viewer.fullscreen_idx, Some(0))).unwrap();
        if real_state || matches!(case, ParkedActivationCase::Drag | ParkedActivationCase::TouchDrag) {
            assert_eq!(app.with_viewer_context(owner, |viewer| (viewer.fs_zoom, viewer.fs_pan)).unwrap(), pan_before,
                "the resume drag must not pan the reactivated viewer");
            if real_state {
                // A zoomed canvas owns clicks as view operations; it does not
                // turn pages. Prove the next fresh drag reaches that same view.
                let start = egui::pos2(CHILD_SIZE.x * 0.5, CHILD_SIZE.y * 0.5);
                let end = start + egui::vec2(40.0, 30.0);
                let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
                for events in [vec![egui::Event::PointerMoved(start), button(start, true)],
                    vec![egui::Event::PointerMoved(end)], vec![button(end, false)]] {
                    driver.child_events.borrow_mut().insert(viewport, events);
                    driver.root(&mut app);
                    assert!(driver.child_events.borrow().is_empty());
                }
                app.with_viewer_context(owner, |viewer| {
                    assert_eq!(viewer.fullscreen_idx, Some(0));
                    assert_eq!(viewer.fs_zoom, pan_before.0);
                    assert_ne!(viewer.fs_pan, pan_before.1, "the next fresh drag must pan the zoomed viewer");
                }).unwrap();
                return;
            }
            let rtl = app.with_viewer_context(owner, |viewer| {
                assert_eq!(viewer.fullscreen_idx, Some(0));
                assert_eq!(viewer.items.len(), 2, "the restored viewer has a next page");
                assert!(viewer.reading_flow.is_paged());
                viewer.input_advances_right_to_left()
            }).unwrap();
            // Use the restored viewer's effective reading direction for its next-page side.
            let next = egui::pos2(CHILD_SIZE.x * if rtl { 0.25 } else { 0.75 }, CHILD_SIZE.y * 0.5);
            assert_eq!(crate::touch_input::classify_tap(&crate::touch_input::TapZoneGeometry {
                surface: egui::Rect::from_min_size(egui::Pos2::ZERO, CHILD_SIZE),
                excluded: Vec::new(),
                behavior: crate::touch_input::TouchSurfaceBehavior::Viewer { accepts_pinch: true, tap_zones: true },
            }, next), crate::touch_input::TapZone::PageSide { left: rtl });
            let button = |pressed| egui::Event::PointerButton { pos: next, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            let mut next_events = vec![egui::Event::PointerMoved(next), button(true), button(false)];
            if case == ParkedActivationCase::TouchDrag {
                let touch = |phase| egui::Event::Touch { device_id: egui::TouchDeviceId(7), id: egui::TouchId(2), phase, pos: next, force: None };
                next_events.insert(0, touch(egui::TouchPhase::Start));
                next_events.insert(3, touch(egui::TouchPhase::End));
                next_events.push(egui::Event::PointerGone);
            }
            driver.child_events.borrow_mut().insert(viewport, next_events);
            driver.root(&mut app);
            app.with_viewer_context(owner, |viewer| assert_eq!(viewer.fullscreen_idx, Some(1),
                "the next normal click/tap must reach the active viewer")).unwrap();
            assert!(driver.child_events.borrow().is_empty());
        }
        });
    }).join().unwrap();
}

#[test]
fn realmachine50_parked_depth_window_click_reactivates_after_sibling_close() {
    realmachine50_parked_click_case(true, ParkedActivationCase::Click);
}

#[test]
fn realmachine50_parked_flat_window_click_reactivates_after_sibling_close() {
    realmachine50_parked_click_case(false, ParkedActivationCase::Click);
}

#[test]
fn realmachine50_parked_touch_tap_reactivates_without_page_delivery() {
    realmachine50_parked_click_case(false, ParkedActivationCase::TouchTap);
}
#[test]
fn realmachine50_parked_diagnostic_touch_disable_same_batch_tap_reactivates() {
    realmachine50_parked_click_case_with_touch_policy(
        false,
        ParkedActivationCase::TouchTap,
        true,
        false,
    );
}
#[test]
fn realmachine50_parked_diagnostic_touch_disable_split_batch_tap_reactivates() {
    realmachine50_parked_click_case_with_touch_policy(
        false,
        ParkedActivationCase::TouchTap,
        true,
        true,
    );
}
#[test]
fn realmachine50_parked_diagnostic_touch_disable_bar_close_owns_the_tap() {
    realmachine50_parked_click_case_with_touch_policy(
        false,
        ParkedActivationCase::TouchBarClose,
        true,
        false,
    );
}
#[test]
fn realmachine55_parked_drag_reactivates_without_page_delivery() {
    realmachine50_parked_click_case(false, ParkedActivationCase::Drag);
}
#[test]
fn realmachine55_parked_drag_survives_first_decode_after_fixed_frames() {
    realmachine50_parked_click_case_with_decode_delay(
        false,
        ParkedActivationCase::Drag,
        false,
        false,
        ParkedDecodeDelay::First,
    );
}
#[test]
fn realmachine50_parked_active_sibling_survives_second_decode_after_root_frame() {
    realmachine50_parked_click_case_with_decode_delay(
        false,
        ParkedActivationCase::ActiveSibling,
        false,
        false,
        ParkedDecodeDelay::Second,
    );
}
#[test]
fn realmachine55_real_state_inside_release_resumes_without_page_or_pan() {
    realmachine50_parked_click_case(false, ParkedActivationCase::StateInsideRelease);
}
#[test]
fn realmachine55_real_state_outside_release_resumes_without_page_or_pan() {
    realmachine50_parked_click_case(false, ParkedActivationCase::StateOutsideRelease);
}
#[test]
fn realmachine55_real_state_reentered_release_resumes_without_page_or_pan() {
    realmachine50_parked_click_case(false, ParkedActivationCase::StateReenteredRelease);
}
#[test]
fn realmachine55_parked_touch_drag_reactivates_without_page_or_pan_delivery() {
    realmachine50_parked_click_case(false, ParkedActivationCase::TouchDrag);
}
#[test]
fn realmachine50_parked_modal_interruption_does_not_carry_old_release() {
    realmachine50_parked_click_case(false, ParkedActivationCase::ModalInterruption);
}
#[test]
fn realmachine50_parked_uncaptured_native_press_cannot_cross_brief_modal() {
    realmachine50_parked_click_case(false, ParkedActivationCase::UncapturedModalInterruption);
}
#[test]
fn realmachine50_parked_click_preserves_sibling_binding_and_page() {
    realmachine50_parked_click_case(false, ParkedActivationCase::ActiveSibling);
}
#[test]
fn realmachine50_parked_canonical_client_click_reactivates_the_owning_window() {
    realmachine50_parked_click_case(false, ParkedActivationCase::CanonicalFreshClick);
}
#[test]
fn realmachine50_active_buffered_click_is_not_reowned_after_parking() {
    realmachine50_parked_click_case(false, ParkedActivationCase::BufferedActiveClick);
}
#[test]
fn realmachine50_parked_coalesced_touch_closes_without_previous_bar_target() {
    realmachine50_parked_click_case(false, ParkedActivationCase::TouchBarClose);
}

#[test]
fn realmachine50_parked_overview_actual_close_rect_accepts_coalesced_touch() {
    realmachine50_parked_click_case(false, ParkedActivationCase::OverviewTouchClose);
}

#[test]
fn realmachine50_parked_overview_margin_keeps_command_owner_without_closing() {
    realmachine50_parked_click_case(false, ParkedActivationCase::OverviewCloseMargin);
}

#[test]
fn realmachine50_parked_bar_close_wins_over_client_activation() {
    realmachine50_parked_click_case(false, ParkedActivationCase::BarClose);
}

/// A real egui-winit State with synthetic native events and no desktop window.
fn realmachine55_pointer_state(
    ctx: &egui::Context,
    viewport: egui::ViewportId,
) -> egui_winit::State {
    struct NoDisplay;
    impl winit::raw_window_handle::HasDisplayHandle for NoDisplay {
        fn display_handle(
            &self,
        ) -> Result<
            winit::raw_window_handle::DisplayHandle<'_>,
            winit::raw_window_handle::HandleError,
        > {
            Err(winit::raw_window_handle::HandleError::Unavailable)
        }
    }
    let mut state =
        egui_winit::State::new(ctx.clone(), viewport, &NoDisplay, Some(2.0), None, None);
    state.on_pointer_event(
        &winit::event::WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(160.0, 200.0),
        },
        2.0,
    );
    // The active pass already consumed the original move before parking.
    let _ = state.egui_input_mut().take();
    state
}

fn realmachine55_same_position_reentry_click(state: &mut egui_winit::State) -> Vec<egui::Event> {
    use winit::event::{DeviceId, ElementState, MouseButton, WindowEvent};
    for event in [
        WindowEvent::CursorLeft {
            device_id: DeviceId::dummy(),
        },
        WindowEvent::CursorEntered {
            device_id: DeviceId::dummy(),
        },
        // winit omits CursorMoved on same-client-position reentry.
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: MouseButton::Left,
        },
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Released,
            button: MouseButton::Left,
        },
    ] {
        state
            .on_pointer_event(&event, 2.0)
            .expect("actual pointer event");
    }
    let events = state.egui_input_mut().take().events;
    let positions: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                ..
            } => Some(*pos),
            _ => None,
        })
        .collect();
    assert_eq!(
        positions,
        vec![egui::pos2(80.0, 100.0); 2],
        "same-position Down/Up use retained physical position"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, egui::Event::PointerInputProvenance(_)))
            .count(),
        1,
        "the real State/observer binds one new operation to its parked owner"
    );
    events
}

/// Real State conversion/observer, allocation lease and App lifecycle. Backend
/// WindowId routing/GC remain the responsibility of the separate adapter tests.
fn realmachine55_repeated_client_resume_case(stop_by_sibling: bool, reactivate_sibling: bool) {
    std::thread::spawn(move || {
        use eframe::native_window_input::*;

        let _input = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        app.initialized = true;
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.settings.video_in_window_mode = false;
        app.settings.fullscreen_keep_on_app_switch = false;
        app.settings.page_turn_animation_enabled = false;
        let mut driver = ScenarioDriver::new();
        let ctx = driver.ctx.clone();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        crate::key_input::install_normalized_pointer_input_observer(&ctx);
        set_native_window_input_listener(
            &ctx,
            Arc::new(crate::key_input::TestNativeWindowInputListener),
        )
        .unwrap();

        let paths = [
            app.tmp.path().join("main.png"),
            app.tmp.path().join("sibling.png"),
        ];
        let first_path = app.tmp.path().join("resumed.png");
        for path in paths.iter().chain([&first_path]) {
            save_portrait(path, [60, 90, 120]);
        }
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = paths.iter().cloned().map(GridItem::Image).collect();
        app.image_metas = vec![None; 2];
        app.thumbnails = vec![ThumbnailState::Pending; 2];
        app.rebuild_visible_indices();
        app.spread_mode = crate::settings::SpreadMode::Single;
        // 別窓の文脈では世代が改まって捨てられる。表示は実ファイルの読み込みで決まる (§1.1155)。
        for idx in 0..2 {
            super::source_texture_test_support::seed(&mut app, &ctx, idx);
        }

        let window = 89_155;
        let owner =
            app.build_active_context_for_test(Some(window), DetachedSource::Image, |viewer| {
                configure_active_still(viewer, &ctx, first_path, window, egui::Color32::LIGHT_BLUE);
            });
        let viewport = App::detached_image_window_viewport_id(window);
        driver.focus(viewport);
        driver.root(&mut app);
        let register = |viewport_id, hwnd: u64| {
            register_native_window_allocation(
                &ctx,
                NativeWindowAllocation {
                    viewport_id,
                    registration: ctx.viewport_registration(viewport_id).unwrap(),
                    window_id: NativeWindowId::from(hwnd),
                    windows_hwnd: Some(hwnd as isize),
                },
            )
        };
        let _root_lease = register(egui::ViewportId::ROOT, 0x7675_5500);
        let _first_lease = register(viewport, 0x7675_5501);
        let root_allocation =
            native_window_allocation_witness(&ctx, egui::ViewportId::ROOT).unwrap();
        let first_allocation = native_window_allocation_witness(&ctx, viewport).unwrap();
        let registration = ctx.viewport_registration(viewport).unwrap();
        let input_allocation =
            crate::key_input::native_input_allocation_witness(registration).unwrap();
        let mut pointer_states = std::collections::HashMap::from([(
            viewport,
            realmachine55_pointer_state(&ctx, viewport),
        )]);
        app.set_detached_window_live_hwnds_for_test([0x7675_5501]);
        for _ in 0..2 {
            driver.root(&mut app);
        }
        assert_eq!(app.active_detached_window_id(), Some(window));
        assert_eq!(app.locate_window_context(window).unwrap().0, owner);

        let mut retained_sibling: Option<(
            u64,
            ViewerContextId,
            egui::ViewportRegistration,
            NativeWindowAllocationWitness,
            NativeWindowAllocationLease,
        )> = None;
        // The first sibling round establishes the two existing windows. Then
        // the control performs three B -> A client reactivation round trips.
        let cycles = if reactivate_sibling { 4 } else { 3 };
        for cycle in 0..cycles {
            let (opened_viewport, mut opened_lease, opened_allocation) = if let Some((
                sibling,
                sibling_owner,
                sibling_registration,
                sibling_allocation,
                _lease,
            )) = &retained_sibling
            {
                // This is the part3 control: an already existing sibling resumes
                // through client input and parks A, without another grid open.
                let sibling_viewport = App::detached_image_window_viewport_id(*sibling);
                driver.focus(sibling_viewport);
                for _ in 0..3 {
                    driver.root(&mut app);
                }
                assert!(driver.callbacks.contains_key(&sibling_viewport));
                assert_eq!(
                    ctx.viewport_registration(sibling_viewport),
                    Some(*sibling_registration)
                );
                let sibling_input =
                    crate::key_input::native_input_allocation_witness(*sibling_registration)
                        .unwrap();
                let events = realmachine55_same_position_reentry_click(
                    pointer_states.get_mut(&sibling_viewport).unwrap(),
                );
                driver.deferred_with_events(sibling_viewport, events);
                app.process_deferred_detached_image_window_events_for_test(&ctx);
                assert!(app.detached_window_deferred_activation_pending(*sibling));
                driver.root(&mut app);
                assert_eq!(app.active_detached_window_id(), Some(*sibling));
                assert_eq!(app.active_viewer_context_id(), Some(*sibling_owner));
                assert_eq!(
                    app.detached_window_state(window),
                    Some(DetachedWindowState::Parked)
                );
                assert_eq!(
                    native_window_allocation_witness(&ctx, sibling_viewport),
                    Some(sibling_allocation.clone())
                );
                assert!(sibling_allocation.is_alive());
                assert!(sibling_input.is_current());
                (sibling_viewport, None, sibling_allocation.clone())
            } else {
                let idx = usize::from(stop_by_sibling);
                assert!(app.prepare_detached_context_for_grid_open(&ctx, idx));
                assert_eq!(
                    app.detached_window_state(window),
                    Some(DetachedWindowState::Parked)
                );
                app.detached_viewer_open_next_still_detached_once = stop_by_sibling;
                app.fs_open_intent_from_grid = true.into();
                app.open_fullscreen(idx, HistoryTrigger::UserChosen);
                let opened_viewport = if stop_by_sibling {
                    let sibling = app
                        .active_detached_window_id()
                        .expect("grid opens an independent sibling");
                    assert_ne!(sibling, window);
                    App::detached_image_window_viewport_id(sibling)
                } else {
                    assert_eq!(app.fullscreen_idx, Some(0));
                    assert_eq!(app.viewer_presentation, ViewerPresentation::Fullscreen);
                    app.fullscreen_viewport_id()
                };
                driver.focus(opened_viewport);
                driver.root(&mut app);
                let lease = register(opened_viewport, 0x7675_5510 + cycle);
                let allocation = native_window_allocation_witness(&ctx, opened_viewport).unwrap();
                if reactivate_sibling {
                    pointer_states.insert(
                        opened_viewport,
                        realmachine55_pointer_state(&ctx, opened_viewport),
                    );
                    let sibling = app.active_detached_window_id().unwrap();
                    wait_for_detached_page_display_ready(
                        &mut app,
                        &mut driver,
                        sibling,
                        "retained sibling before first resumes",
                    );
                    retained_sibling = Some((
                        sibling,
                        app.locate_window_context(sibling).unwrap().0,
                        ctx.viewport_registration(opened_viewport).unwrap(),
                        allocation.clone(),
                        lease,
                    ));
                    app.set_detached_window_live_hwnds_for_test([0x7675_5501, 0x7675_5510]);
                    (opened_viewport, None, allocation)
                } else {
                    (opened_viewport, Some(lease), allocation)
                }
            };
            if stop_by_sibling && !reactivate_sibling {
                let sibling = app.active_detached_window_id().unwrap();
                assert_eq!(
                    app.accept_active_detached_window_close(
                        &ctx,
                        sibling,
                        "realmachine55_sibling_close"
                    )
                    .map(|(accepted, _)| accepted),
                    Some(true)
                );
                opened_lease.as_mut().unwrap().retire();
            }
            driver.focus(viewport);
            for _ in 0..3 {
                driver.root(&mut app);
            }
            assert!(
                driver.callbacks.contains_key(&viewport),
                "cycle={cycle}: parked callback remains registered"
            );
            assert_eq!(ctx.viewport_registration(viewport), Some(registration));
            assert_eq!(
                native_window_allocation_witness(&ctx, viewport),
                Some(first_allocation.clone())
            );
            assert!(first_allocation.is_alive());
            assert!(root_allocation.is_alive());
            assert!(input_allocation.is_current());

            let events = realmachine55_same_position_reentry_click(
                pointer_states.get_mut(&viewport).unwrap(),
            );
            driver.deferred_with_events(viewport, events);
            app.process_deferred_detached_image_window_events_for_test(&ctx);
            assert!(
                app.detached_window_deferred_activation_pending(window),
                "cycle={cycle}: client click queues activation"
            );
            driver.root(&mut app);
            assert_eq!(
                app.active_detached_window_id(),
                Some(window),
                "cycle={cycle}: client click resumes the same window"
            );
            assert_eq!(app.active_viewer_context_id(), Some(owner));
            assert_eq!(app.locate_window_context(window).unwrap().0, owner);
            assert_eq!(app.viewer_context_window(owner), Some(window));
            assert!(
                !app.detached_image_windows
                    .iter()
                    .any(|snapshot| snapshot.id == window)
            );
            app.with_viewer_context(owner, |viewer| {
                assert_eq!(
                    viewer.fullscreen_idx,
                    Some(0),
                    "cycle={cycle}: activation does not turn the resumed page"
                )
            })
            .unwrap();

            if !stop_by_sibling {
                // The observed sequence contains a real main-focus close between
                // successive grid opens. Exercise that consumer, not close_fullscreen.
                app.fs_focus_grace_elapsed = true;
                app.reconcile_fullscreen_after_main_focus(&ctx, true, true, false);
                assert_eq!(
                    app.fullscreen_idx, None,
                    "cycle={cycle}: main focus guard closes its own fullscreen"
                );
                opened_lease.as_mut().unwrap().retire();
            }
            if let Some((
                sibling,
                sibling_owner,
                sibling_registration,
                sibling_allocation,
                _lease,
            )) = &retained_sibling
            {
                assert!(opened_allocation.is_alive());
                assert_eq!(
                    app.detached_window_state(*sibling),
                    Some(DetachedWindowState::Parked)
                );
                assert_eq!(
                    app.locate_window_context(*sibling).unwrap().0,
                    *sibling_owner
                );
                assert_eq!(app.viewer_context_window(*sibling_owner), Some(*sibling));
                assert_eq!(
                    ctx.viewport_registration(opened_viewport),
                    Some(*sibling_registration)
                );
                assert_eq!(
                    native_window_allocation_witness(&ctx, opened_viewport),
                    Some(sibling_allocation.clone())
                );
                app.with_viewer_context(*sibling_owner, |viewer| {
                    assert_eq!(
                        viewer.fullscreen_idx,
                        Some(1),
                        "cycle={cycle}: sibling activation preserves its page"
                    )
                })
                .unwrap();
                assert!(
                    app.fullscreen_idx.is_none(),
                    "sibling reactivation does not create main fullscreen"
                );
            } else {
                assert!(!opened_allocation.is_alive());
            }
            driver.root(&mut app);
            assert_eq!(app.active_detached_window_id(), Some(window));
            assert_eq!(ctx.viewport_registration(viewport), Some(registration));
            assert_eq!(
                native_window_allocation_witness(&ctx, viewport),
                Some(first_allocation.clone())
            );
            assert!(first_allocation.is_alive());
            assert!(root_allocation.is_alive());
            assert!(input_allocation.is_current());
        }
    })
    .join()
    .unwrap();
}

#[test]
fn realmachine55_client_resume_survives_repeated_main_focus_close_and_grid_open() {
    realmachine55_repeated_client_resume_case(false, false);
}

#[test]
fn realmachine55_client_resume_survives_repeated_sibling_open_and_close() {
    realmachine55_repeated_client_resume_case(true, false);
}

#[test]
fn realmachine55_client_resume_survives_repeated_sibling_reactivation() {
    realmachine55_repeated_client_resume_case(true, true);
}

fn touch_owner_1430_viewer_fixture(
    detached: bool,
) -> (
    AppTestEnvForTest,
    ScenarioDriver,
    Option<u64>,
    egui::ViewportId,
) {
    let mut app = setup_app_for_test();
    app.initialized = true;
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.detached_viewer_enabled = detached;
    app.settings.detached_viewer_open_images_in_window = detached;
    app.settings.fullscreen_keep_on_app_switch = true;
    app.settings.page_turn_animation_enabled = false;
    app.settings.touch_still_chrome_learned = true;
    app.settings.fullscreen_primary_click = crate::settings::FullscreenPrimaryClickMode::PageTurn;
    app.settings.top_bar_name_display = crate::settings::TopBarNameDisplay::FileNameOnly;
    app.settings.fullscreen_top_bar_locked = false;
    app.settings.fullscreen_seek_bar_locked = false;
    app.settings.still_seek_strip_locked = false;
    let mut driver = ScenarioDriver::new();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
    let paths: Vec<_> = (0..3)
        .map(|i| app.tmp.path().join(format!("touch1430-{i}.png")))
        .collect();
    for path in &paths {
        save_portrait(path, [60, 90, 120]);
    }
    app.current_folder = Some(app.tmp.path().to_path_buf());
    app.items = paths.iter().cloned().map(GridItem::Image).collect();
    app.image_metas = vec![None; paths.len()];
    app.thumbnails = vec![ThumbnailState::Pending; paths.len()];
    app.rebuild_visible_indices();
    app.spread_mode = crate::settings::SpreadMode::Single;
    app.reading_direction = crate::settings::ReadingDirection::Ltr;
    app.reading_flow = crate::settings::ReadingFlow::Paged;
    for idx in 0..paths.len() {
        super::source_texture_test_support::seed(&mut app, &driver.ctx, idx);
    }
    let ctx = driver.ctx.clone();
    let (window, viewport) = if detached {
        assert!(app.prepare_detached_context_for_grid_open(&ctx, 1));
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(1, HistoryTrigger::UserChosen);
        let window = app.active_detached_window_id().expect("detached viewer");
        let viewport = App::detached_image_window_viewport_id(window);
        driver.focus(viewport);
        for _ in 0..3 {
            driver.root(&mut app);
        }
        wait_for_detached_page_display_ready(
            &mut app,
            &mut driver,
            window,
            "touch_owner_1430 first page",
        );
        (Some(window), viewport)
    } else {
        // The existing non-detached open helper waits for the real fullscreen paint.
        collection_order_open(&mut app, &mut driver, false, 1, &paths[1]);
        (None, app.fullscreen_viewport_id())
    };
    assert_eq!(touch_owner_1430_page(&mut app, window), Some(1));
    (app, driver, window, viewport)
}

fn touch_owner_1430_page(app: &mut App, window: Option<u64>) -> Option<usize> {
    if let Some(window) = window {
        app.with_window_viewer_context(window, |viewer| viewer.fullscreen_idx)
            .unwrap()
    } else {
        app.fullscreen_idx
    }
}

fn touch_owner_1430_finger(
    id: u64,
    phase: winit::event::TouchPhase,
    pos: egui::Pos2,
) -> winit::event::WindowEvent {
    winit::event::WindowEvent::Touch(winit::event::Touch {
        device_id: winit::event::DeviceId::dummy(),
        phase,
        location: winit::dpi::PhysicalPosition::new(f64::from(pos.x) * 2.0, f64::from(pos.y) * 2.0),
        force: None,
        id,
    })
}

fn touch_owner_1430_mouse_move(pos: egui::Pos2) -> winit::event::WindowEvent {
    winit::event::WindowEvent::CursorMoved {
        device_id: winit::event::DeviceId::dummy(),
        position: winit::dpi::PhysicalPosition::new(f64::from(pos.x) * 2.0, f64::from(pos.y) * 2.0),
    }
}

fn touch_owner_1430_mouse_button(pressed: bool) -> winit::event::WindowEvent {
    winit::event::WindowEvent::MouseInput {
        device_id: winit::event::DeviceId::dummy(),
        state: if pressed {
            winit::event::ElementState::Pressed
        } else {
            winit::event::ElementState::Released
        },
        button: winit::event::MouseButton::Left,
    }
}

fn touch_owner_1430_events(
    state: &mut egui_winit::State,
    batch: impl IntoIterator<Item = winit::event::WindowEvent>,
) -> Vec<egui::Event> {
    for event in batch {
        let _ = state.on_pointer_event(&event, 2.0).expect("pointer event");
    }
    state.egui_input_mut().take().events
}

fn touch_owner_1430_active_frame(
    app: &mut App,
    driver: &mut ScenarioDriver,
    viewport: egui::ViewportId,
    events: Vec<egui::Event>,
) -> ScenarioFrame {
    driver.child_events.borrow_mut().insert(viewport, events);
    let frame = driver.root(app);
    assert!(
        driver.child_events.borrow().is_empty(),
        "active child must consume its pointer input: {viewport:?}"
    );
    frame
}

fn touch_owner_1430_assert_bars(frame: &ScenarioFrame, viewport: egui::ViewportId, case: &str) {
    let labels = &frame.labels[&viewport];
    assert!(
        labels.iter().any(|label| label == "touch1430-1.png"),
        "{case}: top bar {labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "2 / 3"),
        "{case}: seek bar {labels:?}"
    );
}

#[test]
fn touch_owner_1430_still_viewer_center_and_side_taps_survive_mouse_notifications() {
    std::thread::spawn(|| {
        use winit::event::{DeviceId, TouchPhase as P, WindowEvent as W};
        let _input = crate::key_input::lock_test_input();
        for detached in [false, true] {
            for (fraction, expected) in [(0.25, 0), (0.5, 1), (0.75, 2)] {
                for stray in ["none", "entered", "moved", "left"] {
                    let case = format!("detached={detached} x={fraction} stray={stray}");
                    let (mut app, mut driver, window, viewport) =
                        touch_owner_1430_viewer_fixture(detached);
                    let mut state = realmachine55_pointer_state(&driver.ctx, viewport);
                    let tap = egui::pos2(CHILD_SIZE.x * fraction, CHILD_SIZE.y * 0.5);
                    let remote = egui::pos2(
                        CHILD_SIZE.x * if fraction < 0.5 { 0.75 } else { 0.25 },
                        CHILD_SIZE.y * 0.5,
                    );
                    let events =
                        touch_owner_1430_events(&mut state, [touch_owner_1430_mouse_move(remote)]);
                    touch_owner_1430_active_frame(&mut app, &mut driver, viewport, events);
                    let mut down = vec![touch_owner_1430_finger(1, P::Started, tap)];
                    match stray {
                        "entered" => down.push(W::CursorEntered {
                            device_id: DeviceId::dummy(),
                        }),
                        "moved" => down.push(touch_owner_1430_mouse_move(remote)),
                        "left" => down.push(W::CursorLeft {
                            device_id: DeviceId::dummy(),
                        }),
                        "none" => {}
                        _ => unreachable!(),
                    }
                    let events = touch_owner_1430_events(&mut state, down);
                    touch_owner_1430_active_frame(&mut app, &mut driver, viewport, events);
                    let events = touch_owner_1430_events(
                        &mut state,
                        [touch_owner_1430_finger(1, P::Ended, tap)],
                    );
                    touch_owner_1430_active_frame(&mut app, &mut driver, viewport, events);
                    let frame = driver.root(&mut app);
                    assert_eq!(
                        touch_owner_1430_page(&mut app, window),
                        Some(expected),
                        "{case}"
                    );
                    if fraction == 0.5 {
                        touch_owner_1430_assert_bars(&frame, viewport, &case);
                    }
                }
            }
        }
    })
    .join()
    .unwrap();
}

#[test]
fn touch_owner_1430_still_viewer_same_batch_center_end_and_right_mouse_press() {
    std::thread::spawn(|| {
        use winit::event::TouchPhase as P;
        let _input = crate::key_input::lock_test_input();
        for detached in [false, true] {
            let case = format!("detached={detached}");
            let (mut app, mut driver, window, viewport) = touch_owner_1430_viewer_fixture(detached);
            let mut state = realmachine55_pointer_state(&driver.ctx, viewport);
            let center = egui::pos2(CHILD_SIZE.x * 0.5, CHILD_SIZE.y * 0.5);
            let right = egui::pos2(CHILD_SIZE.x * 0.75, CHILD_SIZE.y * 0.5);
            let events = touch_owner_1430_events(&mut state, [touch_owner_1430_mouse_move(right)]);
            touch_owner_1430_active_frame(&mut app, &mut driver, viewport, events);
            let events = touch_owner_1430_events(
                &mut state,
                [touch_owner_1430_finger(1, P::Started, center)],
            );
            touch_owner_1430_active_frame(&mut app, &mut driver, viewport, events);
            let _ = state
                .on_pointer_event(&touch_owner_1430_finger(1, P::Ended, center), 2.0)
                .unwrap();
            let _ = state
                .on_pointer_event_with_button_position(
                    &touch_owner_1430_mouse_button(true),
                    2.0,
                    Some((
                        winit::dpi::PhysicalPosition::new(
                            (right.x * 2.0) as i32,
                            (right.y * 2.0) as i32,
                        ),
                        winit::dpi::PhysicalSize::new(
                            (CHILD_SIZE.x * 2.0) as u32,
                            (CHILD_SIZE.y * 2.0) as u32,
                        ),
                    )),
                )
                .unwrap();
            let events = state.egui_input_mut().take().events;
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. })),
                "{case}: {events:?}"
            );
            touch_owner_1430_active_frame(&mut app, &mut driver, viewport, events);
            let frame = driver.root(&mut app);
            assert_eq!(touch_owner_1430_page(&mut app, window), Some(1), "{case}");
            touch_owner_1430_assert_bars(&frame, viewport, &case);
        }
    })
    .join()
    .unwrap();
}

fn touch_owner_1430_parked_pair() -> (
    AppTestEnvForTest,
    ScenarioDriver,
    u64,
    egui::ViewportId,
    u64,
    egui::ViewportId,
) {
    let (mut app, mut driver, first, viewport) = touch_owner_1430_viewer_fixture(true);
    let first = first.unwrap();
    let ctx = driver.ctx.clone();
    crate::key_input::register_test_native_input_allocation(
        ctx.viewport_registration(viewport).unwrap(),
        0x7675_1430,
    );
    crate::key_input::install_normalized_pointer_input_observer(&ctx);
    assert!(app.prepare_detached_context_for_grid_open(&ctx, 2));
    app.fs_open_intent_from_grid = true.into();
    app.open_fullscreen(2, HistoryTrigger::UserChosen);
    let second = app.active_detached_window_id().unwrap();
    assert_ne!(second, first);
    assert_eq!(
        app.detached_window_state(first),
        Some(DetachedWindowState::Parked)
    );
    let sibling = App::detached_image_window_viewport_id(second);
    app.detached_window_hwnd_set(first, 0x7675_1430);
    app.detached_window_hwnd_set(second, 0x7675_1431);
    app.set_detached_window_live_hwnds_for_test([0x7675_1430, 0x7675_1431]);
    driver.focus(sibling);
    for _ in 0..3 {
        driver.root(&mut app);
    }
    wait_for_detached_page_display_ready(&mut app, &mut driver, second, "touch_owner_1430 sibling");
    assert!(driver.callbacks.contains_key(&viewport));
    (app, driver, first, viewport, second, sibling)
}

#[test]
fn touch_owner_1430_two_detached_windows_keep_mouse_and_finger_independent() {
    std::thread::spawn(|| {
        use winit::event::TouchPhase as P;
        let _input = crate::key_input::lock_test_input();
        let (mut app, mut driver, first, viewport, second, sibling) =
            touch_owner_1430_parked_pair();
        let ctx = driver.ctx.clone();
        let mut finger = realmachine55_pointer_state(&ctx, viewport);
        let mut mouse = realmachine55_pointer_state(&ctx, sibling);
        let tap = egui::pos2(80.0, 100.0);
        driver.focus(viewport);
        driver.deferred_with_events(
            viewport,
            touch_owner_1430_events(&mut finger, [touch_owner_1430_finger(1, P::Started, tap)]),
        );
        app.process_deferred_detached_image_window_events_for_test(&ctx);
        assert!(!app.detached_window_deferred_activation_pending(first));
        assert_eq!(
            app.detached_window_state(first),
            Some(DetachedWindowState::Parked)
        );
        // The still-held finger in A must not stop the active viewer's mouse in B.
        driver.focus(sibling);
        let left = egui::pos2(CHILD_SIZE.x * 0.25, CHILD_SIZE.y * 0.5);
        for batch in [
            vec![touch_owner_1430_mouse_move(left)],
            vec![touch_owner_1430_mouse_button(true)],
            vec![touch_owner_1430_mouse_button(false)],
        ] {
            touch_owner_1430_active_frame(
                &mut app,
                &mut driver,
                sibling,
                touch_owner_1430_events(&mut mouse, batch),
            );
        }
        assert_eq!(touch_owner_1430_page(&mut app, Some(second)), Some(1));
        assert!(!app.detached_window_deferred_activation_pending(first));
        assert_eq!(touch_owner_1430_page(&mut app, Some(first)), Some(1));
        driver.focus(viewport);
        driver.deferred_with_events(
            viewport,
            touch_owner_1430_events(&mut finger, [touch_owner_1430_finger(1, P::Ended, tap)]),
        );
        app.process_deferred_detached_image_window_events_for_test(&ctx);
        assert!(app.detached_window_deferred_activation_pending(first));
        driver.root(&mut app);
        assert_eq!(app.active_detached_window_id(), Some(first));
        assert_eq!(touch_owner_1430_page(&mut app, Some(first)), Some(1));
        assert_eq!(touch_owner_1430_page(&mut app, Some(second)), Some(1));
    })
    .join()
    .unwrap();
}

#[test]
fn touch_owner_1430_cancelled_parked_finger_cannot_activate_but_new_mouse_release_can() {
    std::thread::spawn(|| {
        use winit::event::TouchPhase as P;
        let _input = crate::key_input::lock_test_input();
        let (mut app, mut driver, first, viewport, second, _) = touch_owner_1430_parked_pair();
        let ctx = driver.ctx.clone();
        assert_eq!(app.accept_active_detached_window_close(&ctx, second, "touch_owner_1430_sibling_close").map(|(accepted, _)| accepted), Some(true));
        driver.focus(egui::ViewportId::ROOT);
        for _ in 0..3 { driver.root(&mut app); }
        assert!(driver.callbacks.contains_key(&viewport));
        driver.focus(viewport);
        let mut state = realmachine55_pointer_state(&ctx, viewport);
        let tap = egui::pos2(80.0, 100.0);
        let events = touch_owner_1430_events(&mut state, [touch_owner_1430_finger(1, P::Started, tap)]);
        let finger_marker = events.iter().find_map(|event| match event { egui::Event::PointerInputProvenance(id) => Some(*id), _ => None }).expect("parked finger press marker");
        driver.deferred_with_events(viewport, events);
        app.process_deferred_detached_image_window_events_for_test(&ctx);
        assert!(!app.detached_window_deferred_activation_pending(first));
        // The first mouse press cancels the missing finger terminal and creates a fresh operation.
        let _ = state.on_pointer_event_with_button_position(&touch_owner_1430_mouse_button(true), 2.0,
            Some((winit::dpi::PhysicalPosition::new(400, 400), winit::dpi::PhysicalSize::new((CHILD_SIZE.x * 2.0) as u32, (CHILD_SIZE.y * 2.0) as u32)))).unwrap();
        let events = state.egui_input_mut().take().events;
        assert!(events.iter().any(|event| matches!(event, egui::Event::Touch { id, phase: egui::TouchPhase::Cancel, .. } if id.0 == 1)), "{events:?}");
        let mouse_marker = events.iter().find_map(|event| match event { egui::Event::PointerInputProvenance(id) => Some(*id), _ => None }).expect("fresh mouse press marker");
        assert_ne!(finger_marker, mouse_marker);
        driver.deferred_with_events(viewport, events);
        app.process_deferred_detached_image_window_events_for_test(&ctx);
        assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked));
        assert!(!app.detached_window_deferred_activation_pending(first));
        assert!(app.active_detached_window_id().is_none());
        let events = touch_owner_1430_events(&mut state, [touch_owner_1430_mouse_button(false)]);
        driver.deferred_with_events(viewport, events);
        app.process_deferred_detached_image_window_events_for_test(&ctx);
        assert!(app.detached_window_deferred_activation_pending(first));
        driver.root(&mut app);
        assert_eq!(app.active_detached_window_id(), Some(first));
        assert_eq!(touch_owner_1430_page(&mut app, Some(first)), Some(1));
    }).join().unwrap();
}

#[test]
fn touch_owner_1430_parked_mouse_takeover_activates_only_on_finger_end() {
    std::thread::spawn(|| {
        use super::detached_window_manager::DetachedActivationIntent;
        use winit::event::TouchPhase as P;
        for same_batch in [false, true] {
            let _input = crate::key_input::lock_test_input();
            let case = format!("same_batch={same_batch}");
            let (mut app, mut driver, first, viewport, second, _) = touch_owner_1430_parked_pair();
            let ctx = driver.ctx.clone();
            assert_eq!(
                app.accept_active_detached_window_close(&ctx, second, "touch_owner_1430_mouse_takeover")
                    .map(|(accepted, _)| accepted),
                Some(true), "{case}"
            );
            driver.focus(egui::ViewportId::ROOT);
            for _ in 0..3 {
                driver.root(&mut app);
            }
            assert!(driver.callbacks.contains_key(&viewport), "{case}");
            driver.focus(viewport);
            let mut state = realmachine55_pointer_state(&ctx, viewport);
            let mouse = egui::pos2(80.0, 100.0);
            let tap = egui::pos2(300.0, 260.0);
            for event in [touch_owner_1430_mouse_move(mouse), touch_owner_1430_mouse_button(true)] {
                let _ = state.on_pointer_event(&event, 2.0).expect("mouse input");
            }
            let mouse_marker = state.egui_input_mut().events.iter().find_map(|event| match event {
                egui::Event::PointerInputProvenance(id) => Some(*id),
                _ => None,
            }).expect("parked mouse press marker");
            if !same_batch {
                driver.deferred_with_events(viewport, state.egui_input_mut().take().events);
                app.process_deferred_detached_image_window_events_for_test(&ctx);
                assert!(!app.detached_window_deferred_activation_pending(first), "{case}: mouse held");
                assert!(app.active_detached_window_id().is_none(), "{case}: mouse held");
            }
            let before = state.egui_input_mut().events.len();
            let _ = state.on_pointer_event(&touch_owner_1430_finger(1, P::Started, tap), 2.0).expect("finger input");
            let events = state.egui_input_mut().take().events;
            let handoff = &events[before..];
            assert!(matches!(
                handoff,
                [egui::Event::PointerButtonReleased { button: egui::PointerButton::Primary, .. },
                 egui::Event::PointerInputProvenance(marker),
                 egui::Event::Touch { phase: egui::TouchPhase::Start, .. },
                 egui::Event::PointerMoved(_),
                 egui::Event::PointerButton { pressed: true, .. }]
                if *marker != mouse_marker
            ), "{case}: {handoff:?}");
            driver.deferred_with_events(viewport, events);
            let shared = &app.deferred_detached_image_window_views[&first];
            assert!(
                !shared.events.lock().unwrap().iter().any(|event| matches!(event,
                    DeferredDetachedImageWindowEvent::Activation { .. }
                )),
                "{case}: takeover must not emit an activation request"
            );
            app.process_deferred_detached_image_window_events_for_test(&ctx);
            assert_eq!(app.detached_window_state(first), Some(DetachedWindowState::Parked), "{case}");
            assert!(!app.detached_window_deferred_activation_pending(first), "{case}: both physical contacts are held");
            assert!(app.active_detached_window_id().is_none(), "{case}");
            let events = touch_owner_1430_events(&mut state, [touch_owner_1430_finger(1, P::Ended, tap)]);
            driver.deferred_with_events(viewport, events);
            app.process_deferred_detached_image_window_events_for_test(&ctx);
            let intent = app.detached_window_manager.activation_intent(first);
            assert!(matches!(intent, Some(DetachedActivationIntent::Discrete(request))
                if request.source == DetachedActivationSource::TouchTap),
                "{case}: expected touch activation, got {intent:?}"
            );
            driver.root(&mut app);
            assert_eq!(app.active_detached_window_id(), Some(first), "{case}");
            assert_eq!(touch_owner_1430_page(&mut app, Some(first)), Some(1), "{case}");
        }
    }).join().unwrap();
}

fn records_for(frame: &ScenarioFrame, id: egui::ViewportId) -> &[PaintRecord] {
    frame.records.get(&id).map(Vec::as_slice).unwrap_or(&[])
}

fn nearly(a: f32, b: f32, px_tolerance: f32) -> bool {
    (a - b).abs() <= px_tolerance
}

fn visible_clip(record: &PaintRecord) -> egui::Rect {
    let bounds = record
        .vertices
        .iter()
        .fold(egui::Rect::NOTHING, |mut bounds, vertex| {
            bounds.extend_with(vertex.pos);
            bounds
        });
    record.clip.intersect(bounds)
}

fn same_paint(before: &PaintRecord, after: &PaintRecord, ppp: f32) -> bool {
    let position_tolerance = 1.0 / ppp;
    let _texture_identity_can_change = before.texture != after.texture;
    // Active can submit a full-viewport clip while frozen pages submit their
    // exact image clip. Compare the effective visible clip; retain raw clips
    // in PaintRecord for diagnostics and to catch any actual crop difference.
    let before_clip = visible_clip(before);
    let after_clip = visible_clip(after);
    before.viewport == after.viewport
        && before.provenance == after.provenance
        && before.vertices.len() == after.vertices.len()
        && before.vertices.iter().zip(&after.vertices).all(|(a, b)| {
            nearly(a.pos.x, b.pos.x, position_tolerance)
                && nearly(a.pos.y, b.pos.y, position_tolerance)
                && nearly(a.uv.x, b.uv.x, 1e-4)
                && nearly(a.uv.y, b.uv.y, 1e-4)
        })
        && nearly(before_clip.min.x, after_clip.min.x, position_tolerance)
        && nearly(before_clip.min.y, after_clip.min.y, position_tolerance)
        && nearly(before_clip.max.x, after_clip.max.x, position_tolerance)
        && nearly(before_clip.max.y, after_clip.max.y, position_tolerance)
}

fn assert_i2_stable_paint(
    scenario: &str,
    viewport: egui::ViewportId,
    before: &ScenarioFrame,
    after: &ScenarioFrame,
    ppp: f32,
) {
    let before_paint = records_for(before, viewport);
    let after_paint = records_for(after, viewport);
    assert!(
        !before_paint.is_empty()
            && before_paint.len() == after_paint.len()
            && before_paint
                .iter()
                .zip(after_paint)
                .all(|(a, b)| same_paint(a, b, ppp)),
        "I2 scenario={scenario} frame={} -> {} before={before_paint:#?} after={after_paint:#?}",
        before.number,
        after.number,
    );
}

fn assert_i1_open_or_paint(
    scenario: &str,
    window_alive: bool,
    window_id: u64,
    viewport: egui::ViewportId,
    before: &ScenarioFrame,
    after: &ScenarioFrame,
) -> bool {
    let before_paint = records_for(before, viewport);
    let after_paint = records_for(after, viewport);
    let explicit_error = after
        .errors
        .get(&viewport)
        .is_some_and(|messages| !messages.is_empty());
    assert!(
        window_alive || explicit_error,
        "I1 scenario={scenario} frame={} -> {} window={window_id} vanished without an explicit error before={before_paint:#?} after={after_paint:#?} errors={:#?}",
        before.number,
        after.number,
        after.errors,
    );
    !after_paint.is_empty() || explicit_error
}

#[test]
#[should_panic(expected = "vanished without an explicit error")]
fn multiwindow_scenario_i1_ignores_root_and_sibling_errors() {
    let target = egui::ViewportId::from_hash_of("target");
    let sibling = egui::ViewportId::from_hash_of("sibling");
    let before = ScenarioFrame {
        number: 0,
        records: HashMap::new(),
        white: HashMap::new(),
        errors: HashMap::new(),
        labels: HashMap::new(),
    };
    let after = ScenarioFrame {
        number: 1,
        records: HashMap::new(),
        white: HashMap::new(),
        labels: HashMap::new(),
        errors: HashMap::from([
            (egui::ViewportId::ROOT, vec!["root error".to_owned()]),
            (sibling, vec!["sibling error".to_owned()]),
            (target, Vec::new()),
        ]),
    };
    assert_i1_open_or_paint("I1 sibling error", false, 7, target, &before, &after);
}

#[derive(Debug, PartialEq)]
struct StableContent {
    viewport_size: egui::Vec2,
    pixels_per_point: f32,
    items_generation: u64,
    item: String,
    page: usize,
    spread_mode: crate::settings::SpreadMode,
    singleton_preference: crate::settings::SingletonSpreadEndpointPreferences,
    singleton_enabled: crate::settings::SingletonSpreadEndpointSettings,
}

fn stable_content(app: &App, window_id: u64) -> Option<StableContent> {
    let (context, _) = app
        .locate_window_context(window_id)
        .expect("window retains its viewer-context binding");
    app.with_viewer_context_ref(context, |owner| {
        let page = owner.fullscreen_idx()?;
        let item = owner.items().get(page)?.perf_key();
        if owner.fs_pending_for_test().contains_key(&page)
            || app
                .sidecar_restore
                .as_ref()
                .is_some_and(|restore| restore.target_context() == context)
        {
            return None;
        }
        let (spread_mode, singleton_preference) = owner.spread_placement_for_test();
        Some(StableContent {
            viewport_size: CHILD_SIZE,
            pixels_per_point: 1.0,
            items_generation: owner.items_generation(),
            item,
            page,
            spread_mode,
            singleton_preference,
            singleton_enabled: crate::settings::SingletonSpreadEndpointSettings {
                first: app.settings.singleton_spread_first_enabled,
                last: app.settings.singleton_spread_last_enabled,
            },
        })
    })
    .expect("window retains its viewer context")
}

fn stable_content_blocker(app: &App, window_id: u64) -> String {
    let (context, _) = app
        .locate_window_context(window_id)
        .expect("window retains its viewer-context binding");
    app.with_viewer_context_ref(context, |owner| {
        let page = owner.fullscreen_idx();
        let fs_pending = owner.fs_pending_for_test();
        let pending = page
            .and_then(|page| fs_pending.get(&page))
            .map(|value| format!("{:?} load_seq={}", value.purpose, value.load_seq));
        format!(
            "context={context:?} generation={} page={page:?} items={} pending={pending:?} pending_pages={:?} sidecar_restore={:?} startup_open_path_resolve_pending={}",
            owner.items_generation(),
            owner.items().len(),
            fs_pending.keys().copied().collect::<Vec<_>>(),
            app.sidecar_restore.as_ref().map(|restore| restore.diagnostic_for_test()),
            app.startup_open_path_resolve_pending.is_some(),
        )
    })
    .expect("window retains its viewer context")
}

/// Wait for the park snapshot's page, completed decode and display material.
/// These fixtures show a single page of an ordinary image for the first time, with no holdover,
/// so the snapshot uses material from resolve_fs_display_material(page, true).
/// Revisit this readiness check before reusing it for scenarios with a holdover.
fn wait_for_detached_page_display_ready(
    app: &mut App,
    driver: &mut ScenarioDriver,
    window_id: u64,
    label: &str,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let (context, _) = app
            .locate_window_context(window_id)
            .expect("window retains its viewer-context binding while waiting for display");
        let page = app
            .with_viewer_context_ref(context, |owner| {
                owner
                    .fullscreen_idx()
                    .filter(|page| !owner.fs_pending_for_test().contains_key(page))
            })
            .expect("window retains its viewer context");
        // ContextRef exposes pending/cache state, but the production material resolver
        // belongs to App. Project the same owner to check the actual snapshot prerequisite.
        if page.is_some_and(|page| {
            app.with_viewer_context(context, |owner| {
                owner.resolve_fs_display_material(page, true).is_some()
            })
            .expect("window retains its viewer context")
        }) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{label}: window {window_id} did not reach display readiness; {}; fs_cache_pages={:?}",
            stable_content_blocker(app, window_id),
            app.with_viewer_context_ref(context, |owner| {
                owner.fs_cache().keys().copied().collect::<Vec<_>>()
            })
            .expect("window retains its viewer context"),
        );
        driver.root(app);
        std::thread::yield_now();
    }
}

// I2 compares completed content before and after parking. A preview may paint
// while its final load is still pending, so every baseline uses both facts.
fn stable_paint_frame(
    app: &mut App,
    driver: &mut ScenarioDriver,
    window_id: u64,
    require_white: bool,
) -> ScenarioFrame {
    let viewport = App::detached_image_window_viewport_id(window_id);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let frame = driver.root(app);
        if !records_for(&frame, viewport).is_empty()
            && (!require_white
                || frame
                    .white
                    .get(&viewport)
                    .is_some_and(|records| !records.is_empty()))
            && stable_content(app, window_id).is_some()
        {
            return frame;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "window {window_id}: paint did not reach stable content; frame={} records={:#?}",
            frame.number,
            frame.records,
        );
    }
}

fn save_portrait(path: &std::path::Path, color: [u8; 3]) {
    let image = image::RgbImage::from_pixel(600, 900, image::Rgb(color));
    image.save(path).expect("real scenario image");
}

fn configure_active_still(
    app: &mut App,
    ctx: &egui::Context,
    path: std::path::PathBuf,
    window_id: u64,
    color: egui::Color32,
) {
    configure_active_still_pages(
        app,
        ctx,
        &[path],
        0,
        window_id,
        color,
        crate::settings::SingletonSpreadPlacementPreference::Place.into(),
    );
    app.spread_mode = crate::settings::SpreadMode::Ltr;
}

fn configure_active_still_pages(
    app: &mut App,
    ctx: &egui::Context,
    paths: &[std::path::PathBuf],
    page: usize,
    window_id: u64,
    color: egui::Color32,
    preference: crate::settings::SingletonSpreadEndpointPreferences,
) {
    app.current_folder = paths
        .first()
        .and_then(|path| path.parent())
        .map(std::path::Path::to_path_buf);
    app.top_level_grid_view
        .replace_surface(crate::app::top_level_grid_view::TopLevelGridSurface::Folder);
    app.items = paths.iter().cloned().map(GridItem::Image).collect();
    app.thumbnails = vec![ThumbnailState::Pending; paths.len()];
    app.image_metas = vec![None; paths.len()];
    app.visible_indices = (0..paths.len()).collect();
    app.details_order = (0..paths.len()).collect();
    app.fullscreen_idx = Some(page);
    app.viewer_presentation = ViewerPresentation::DetachedWindow;
    app.detached_viewer_independent_active = true;
    app.spread_mode = crate::settings::SpreadMode::LtrCover;
    app.singleton_spread_endpoint_preferences = preference;
    for idx in 0..paths.len() {
        app.record_page_dims_for_spread(idx, (600, 900));
    }
    let pixels = egui::ColorImage::filled([600, 900], color);
    let texture = ctx.load_texture(
        format!("scenario_window_{window_id}"),
        pixels.clone(),
        egui::TextureOptions::LINEAR,
    );
    app.fs_cache.insert(
        page,
        FsCacheEntry::Static {
            preview: None,
            pdf_rerender_failures: Vec::new(),
            pdf_metadata: None,
            tex: texture,
            pixels: Arc::new(pixels),
            source_dims: Some([600, 900]),
            load_seq: window_id,
            animation: crate::fs_animation::StaticAnimationState::Still,
        },
    );
}

#[test]
fn page_alone_white_companion_is_drawn_in_active_and_parked_window() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.page_after_cover_alone_enabled = true;
        app.settings.final_cover_spread_enabled = false;
        app.settings.detached_viewer_window_physical_placement =
            Some(crate::app::tests::detached_placement_with_logical_client_for_test(CHILD_SIZE));
        let folder = app.tmp.path().join("page-alone-paint");
        let first = folder.join("first");
        let second = folder.join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let paths = |root: &std::path::Path| {
            (0..3)
                .map(|i| root.join(format!("{i}.png")))
                .collect::<Vec<_>>()
        };
        let first_paths = paths(&first);
        let second_paths = paths(&second);
        for path in first_paths.iter().chain(second_paths.iter()) {
            save_portrait(path, [96, 64, 32]);
        }
        let second_ctx = driver.ctx.clone();
        app.build_active_context_for_test(Some(200), DetachedSource::Book, |active| {
            configure_active_still_pages(
                active,
                &second_ctx,
                &second_paths,
                1,
                200,
                egui::Color32::LIGHT_RED,
                Default::default(),
            );
        });
        assert!(app.pause_current_active_viewer_context(&driver.ctx));
        let first_ctx = driver.ctx.clone();
        app.build_active_context_for_test(Some(100), DetachedSource::Book, |active| {
            configure_active_still_pages(
                active,
                &first_ctx,
                &first_paths,
                1,
                100,
                egui::Color32::LIGHT_BLUE,
                Default::default(),
            );
        });
        assert!(app.settings.page_after_cover_alone_enabled);
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
            window_id: app
                .detached_viewer_window_id()
                .or_else(|| app.active_detached_window_id())
                .expect("fixture owns detached output"),
        });
        app.set_detached_window_live_hwnds_for_test([0x1000, 0x2000]);
        app.detached_window_hwnd_set(100, 0x1000);
        app.detached_window_hwnd_set(200, 0x2000);
        let viewport = App::detached_image_window_viewport_id(100);
        driver.focus(viewport);
        let active = stable_paint_frame(&mut app, &mut driver, 100, true);
        let owner = stable_content(&app, 100).expect("active book state");
        assert_eq!(owner.spread_mode, crate::settings::SpreadMode::LtrCover);
        app.with_window_viewer_context(100, |owner| {
            assert!(owner.page_alone_enabled_for_current_book().after_cover);
            assert_eq!(owner.items.len(), 3);
            assert_eq!(owner.visible_indices, vec![0, 1, 2]);
            assert_eq!(owner.current_reader_order(), &[0, 1, 2]);
            assert!(owner.current_folder.is_some());
            assert!(!owner.show_search_bar);
            assert!(!owner.stack_mode_requested);
            assert!(owner.stack_view.is_none());
            assert!(matches!(
                owner.top_level_grid_view.surface(),
                crate::app::top_level_grid_view::TopLevelGridSurface::Folder
            ));
            let (nav, eligible, projection) = owner.page_alone_test_projection();
            assert_eq!(nav, vec![0, 1, 2]);
            assert!(eligible);
            assert_eq!(projection[1].0, vec![1]);
            assert_eq!(
                projection[1].1,
                crate::displayed_image_transform::SingletonSpreadPlacement::RightWhite
            );
            let painted = owner
                .fullscreen_page_layout
                .page_by_idx(1)
                .expect("the ready real page has a painted transform");
            assert!(
                matches!(
                    painted.transform.placement,
                    crate::displayed_image_transform::ResolvedDisplayPlacement::SingletonSpread {
                        side:
                            crate::displayed_image_transform::SingletonSpreadPlacement::RightWhite,
                        ..
                    }
                ),
                "painted placement={:?}",
                painted.transform.placement
            );
        })
        .unwrap();
        assert_eq!(records_for(&active, viewport).len(), 1, "real page paint");
        let active_white = active.white.get(&viewport).expect("white paint records");
        assert_eq!(active_white.len(), 1, "white draw shape");
        assert_eq!(active_white[0].viewport, viewport);
        assert!(active_white[0].rect.intersects(active_white[0].clip));

        app.queue_deferred_detached_window_activation(200, "page_alone_paint_test");
        let second_viewport = App::detached_image_window_viewport_id(200);
        driver.focus(second_viewport);
        let activated = stable_paint_frame(&mut app, &mut driver, 200, true);
        assert_i1_open_or_paint(
            "page-alone-white",
            true,
            200,
            second_viewport,
            &active,
            &activated,
        );
        assert_eq!(records_for(&activated, second_viewport).len(), 1);
        assert_eq!(activated.white.get(&second_viewport).map(Vec::len), Some(1));
        assert_eq!(
            app.detached_window_state(100),
            Some(DetachedWindowState::Parked)
        );
        let parked = driver.deferred(viewport);
        assert_i2_stable_paint("page-alone-white", viewport, &active, &parked, 1.0);
        let parked_white = parked
            .white
            .get(&viewport)
            .expect("parked white paint records");
        assert_eq!(parked_white.len(), 1, "parked frozen white draw shape");
        assert_eq!(parked_white[0].viewport, viewport);
        assert!((parked_white[0].rect.center().x - active_white[0].rect.center().x).abs() < 1.0);
        assert!((parked_white[0].rect.center().y - active_white[0].rect.center().y).abs() < 1.0);
        for (label, active, parked) in [
            (
                "white width",
                active_white[0].rect.width(),
                parked_white[0].rect.width(),
            ),
            (
                "white height",
                active_white[0].rect.height(),
                parked_white[0].rect.height(),
            ),
            (
                "clip left",
                active_white[0].clip.left(),
                parked_white[0].clip.left(),
            ),
            (
                "clip top",
                active_white[0].clip.top(),
                parked_white[0].clip.top(),
            ),
            (
                "clip right",
                active_white[0].clip.right(),
                parked_white[0].clip.right(),
            ),
            (
                "clip bottom",
                active_white[0].clip.bottom(),
                parked_white[0].clip.bottom(),
            ),
        ] {
            assert!(
                (active - parked).abs() < 1.0,
                "{label} differs between active and parked white paint: {active} vs {parked}"
            );
        }
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn page_alone_white_companion_does_not_paint_as_a_failed_real_texture() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.page_after_cover_alone_enabled = true;
        app.settings.detached_viewer_window_physical_placement =
            Some(crate::app::tests::detached_placement_with_logical_client_for_test(CHILD_SIZE));
        let paths = (0..3)
            .map(|i| app.tmp.path().join(format!("missing-{i}.png")))
            .collect::<Vec<_>>();
        let ctx = driver.ctx.clone();
        app.build_active_context_for_test(Some(100), DetachedSource::Book, |active| {
            configure_active_still_pages(
                active,
                &ctx,
                &paths,
                1,
                100,
                egui::Color32::LIGHT_BLUE,
                Default::default(),
            );
            active.fs_cache.remove(&1);
        });
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
            window_id: app
                .detached_viewer_window_id()
                .or_else(|| app.active_detached_window_id())
                .expect("fixture owns detached output"),
        });
        app.set_detached_window_live_hwnds_for_test([0x1000]);
        app.detached_window_hwnd_set(100, 0x1000);
        let viewport = App::detached_image_window_viewport_id(100);
        driver.focus(viewport);
        let loading = driver.root(&mut app);
        assert!(
            loading.white.get(&viewport).is_none_or(Vec::is_empty),
            "a loading real page cannot make the white decoration appear ready"
        );
        app.fs_cache.insert(1, FsCacheEntry::Failed);
        let failed = driver.root(&mut app);
        assert!(
            failed.white.get(&viewport).is_none_or(Vec::is_empty),
            "a failed real page cannot paint a white decoration"
        );
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_b_activation_keeps_singleton_paint() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.singleton_spread_first_enabled = true;
        app.settings.singleton_spread_last_enabled = false;
        app.settings.detached_viewer_window_physical_placement =
            Some(crate::app::tests::detached_placement_with_logical_client_for_test(CHILD_SIZE));
        let folder = app.tmp.path().join("scenario-b");
        std::fs::create_dir(&folder).unwrap();
        let first_path = folder.join("portrait-a.png");
        let second_path = folder.join("portrait-b.png");
        save_portrait(&first_path, [16, 88, 160]);
        save_portrait(&second_path, [200, 48, 32]);

        // Park a second real-image context, then draw the endpoint singleton in
        // the first context before requesting production activation of the second.
        let second_ctx = driver.ctx.clone();
        app.build_active_context_for_test(Some(200), DetachedSource::Book, |active| {
            configure_active_still(
                active,
                &second_ctx,
                second_path,
                200,
                egui::Color32::LIGHT_RED,
            );
        });
        assert!(app.pause_current_active_viewer_context(&driver.ctx));
        let first_ctx = driver.ctx.clone();
        app.build_active_context_for_test(Some(100), DetachedSource::Book, |active| {
            configure_active_still(
                active,
                &first_ctx,
                first_path,
                100,
                egui::Color32::LIGHT_BLUE,
            );
        });
        app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
            window_id: app
                .detached_viewer_window_id()
                .or_else(|| app.active_detached_window_id())
                .expect("fixture owns detached output"),
        });
        app.set_detached_window_live_hwnds_for_test([0x1000, 0x2000]);
        app.detached_window_hwnd_set(100, 0x1000);
        app.detached_window_hwnd_set(200, 0x2000);
        let first_viewport = App::detached_image_window_viewport_id(100);
        driver.focus(first_viewport);

        let before = stable_paint_frame(&mut app, &mut driver, 100, false);
        assert!(
            !records_for(&before, first_viewport).is_empty(),
            "S-B active singleton must reach a real image mesh: frame={} records={:#?}",
            before.number,
            before.records
        );
        assert_eq!(app.active_detached_window_id(), Some(100));
        let before_state = stable_content(&app, 100).expect("active paint is stable");

        // Focus metadata follows the request, but activation is committed by
        // the same deferred request owner consumed by the ROOT update.
        app.queue_deferred_detached_window_activation(200, "scenario_test_focus");
        driver.focus(App::detached_image_window_viewport_id(200));
        let after_root = driver.root(&mut app);
        assert_eq!(app.active_detached_window_id(), Some(200));
        assert_eq!(
            app.detached_window_state(100),
            Some(DetachedWindowState::Parked)
        );
        let after = driver.deferred(first_viewport);
        let after_state = stable_content(&app, 100).unwrap_or_else(|| {
            panic!(
                "parked paint is stable; {}",
                stable_content_blocker(&app, 100)
            )
        });
        assert_eq!(before_state, after_state, "S-B changes only activation");
        assert_i2_stable_paint(
            "S-B portrait endpoint",
            first_viewport,
            &before,
            &after,
            1.0,
        );
        // The next ROOT pass drains the parked child event.
        let _ = driver.root(&mut app);
        assert!(after_root.number < after.number);
    })
    .join()
    .expect("scenario thread");
}

fn scenario_b_endpoint_fixture(
    label: &str,
    page: usize,
    preference: crate::settings::SingletonSpreadEndpointPreferences,
    global_first: bool,
    global_last: bool,
) -> (AppTestEnvForTest, ScenarioDriver) {
    let mut app = setup_app_for_test();
    // This scenario starts with an already-open viewer/list, not app startup.
    app.initialized = true;
    let mut driver = ScenarioDriver::new();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.detached_viewer_open_images_in_window = true;
    app.settings.singleton_spread_first_enabled = global_first;
    app.settings.singleton_spread_last_enabled = global_last;
    app.settings.final_cover_spread_enabled = false;
    app.settings.detached_viewer_window_physical_placement =
        Some(crate::app::tests::detached_placement_with_logical_client_for_test(CHILD_SIZE));
    let folder = app.tmp.path().join(label);
    let first_folder = folder.join("first");
    let second_folder = folder.join("second");
    std::fs::create_dir_all(&first_folder).unwrap();
    std::fs::create_dir_all(&second_folder).unwrap();
    let first_paths = [first_folder.join("0.png"), first_folder.join("1.png")];
    let second_paths = [second_folder.join("0.png"), second_folder.join("1.png")];
    for (paths, color) in [
        (&first_paths, [16, 88, 160]),
        (&second_paths, [200, 48, 32]),
    ] {
        for path in paths {
            save_portrait(path, color);
        }
    }
    let second_ctx = driver.ctx.clone();
    app.build_active_context_for_test(Some(200), DetachedSource::Book, |active| {
        configure_active_still_pages(
            active,
            &second_ctx,
            &second_paths,
            page,
            200,
            egui::Color32::LIGHT_RED,
            preference,
        );
    });
    assert!(app.pause_current_active_viewer_context(&driver.ctx));
    let first_ctx = driver.ctx.clone();
    app.build_active_context_for_test(Some(100), DetachedSource::Book, |active| {
        configure_active_still_pages(
            active,
            &first_ctx,
            &first_paths,
            page,
            100,
            egui::Color32::LIGHT_BLUE,
            preference,
        );
    });
    app.fs_viewport_output = Some(crate::app::ShownViewportOutput::Detached {
        window_id: app
            .detached_viewer_window_id()
            .or_else(|| app.active_detached_window_id())
            .expect("fixture owns detached output"),
    });
    app.set_detached_window_live_hwnds_for_test([0x1000, 0x2000]);
    app.detached_window_hwnd_set(100, 0x1000);
    app.detached_window_hwnd_set(200, 0x2000);
    let first_viewport = App::detached_image_window_viewport_id(100);
    driver.focus(first_viewport);
    (app, driver)
}

fn scenario_b_endpoint_paint_center(
    label: &str,
    page: usize,
    preference: crate::settings::SingletonSpreadEndpointPreferences,
    global_first: bool,
    global_last: bool,
) -> f32 {
    let (mut app, mut driver) =
        scenario_b_endpoint_fixture(label, page, preference, global_first, global_last);
    let first_viewport = App::detached_image_window_viewport_id(100);
    let before = stable_paint_frame(&mut app, &mut driver, 100, false);
    let before_paint = records_for(&before, first_viewport);
    assert_eq!(
        before_paint.len(),
        1,
        "{label}: expected one real painted page"
    );
    assert_eq!(before_paint[0].provenance.page, page);
    let center_x = visible_clip(&before_paint[0]).center().x;
    let before_state = stable_content(&app, 100).expect("active paint is stable");

    app.queue_deferred_detached_window_activation(200, "scenario_test_focus");
    driver.focus(App::detached_image_window_viewport_id(200));
    let _ = driver.root(&mut app);
    assert_eq!(app.active_detached_window_id(), Some(200));
    assert_eq!(
        app.detached_window_state(100),
        Some(DetachedWindowState::Parked)
    );
    let after = driver.deferred(first_viewport);
    let after_state = stable_content(&app, 100).unwrap_or_else(|| {
        panic!(
            "parked paint is stable; {}",
            stable_content_blocker(&app, 100)
        )
    });
    assert_eq!(
        before_state, after_state,
        "{label}: only activation changes"
    );
    assert_i2_stable_paint(label, first_viewport, &before, &after, 1.0);
    let _ = driver.root(&mut app);
    center_x
}

#[test]
fn multiwindow_i2_last_endpoint_and_mixed_inheritance_affect_real_paint() {
    std::thread::spawn(|| {
        use crate::settings::{
            SingletonSpreadEndpointPreferences as Preferences,
            SingletonSpreadPlacementPreference as Preference,
        };

        let inherited = Preferences::default();
        let last_on = scenario_b_endpoint_paint_center("last-on", 1, inherited, false, true);
        let last_off = scenario_b_endpoint_paint_center("last-off", 1, inherited, false, false);
        assert!(last_on + 20.0 < last_off, "global last must move the painted page left: on={last_on} off={last_off}");

        let mixed_last = Preferences {
            first: Preference::Place,
            last: Preference::FollowGlobal,
        };
        let mixed_last_on =
            scenario_b_endpoint_paint_center("mixed-last-on", 1, mixed_last, false, true);
        let mixed_last_off =
            scenario_b_endpoint_paint_center("mixed-last-off", 1, mixed_last, false, false);
        assert!(mixed_last_on + 20.0 < mixed_last_off, "mixed last inheritance must move real paint: on={mixed_last_on} off={mixed_last_off}");

        let mixed_first = Preferences {
            first: Preference::FollowGlobal,
            last: Preference::Place,
        };
        let mixed_first_on =
            scenario_b_endpoint_paint_center("mixed-first-on", 0, mixed_first, true, false);
        let mixed_first_off =
            scenario_b_endpoint_paint_center("mixed-first-off", 0, mixed_first, false, false);
        assert!(mixed_first_on > mixed_first_off + 20.0, "mixed first inheritance must move real paint: on={mixed_first_on} off={mixed_first_off}");
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_i2_main_sidecar_restore_does_not_block_parked_content_or_paint() {
    std::thread::spawn(|| {
        let label = "I2 main sidecar ownership";
        let (mut app, mut driver) =
            scenario_b_endpoint_fixture(label, 1, Default::default(), false, true);
        let viewport = App::detached_image_window_viewport_id(100);
        let before = stable_paint_frame(&mut app, &mut driver, 100, false);
        let before_state = stable_content(&app, 100).expect("active paint is stable");
        assert!(app.startup_open_path_resolve_pending.is_none());

        let main = app.viewer_context_main();
        let (first, _) = app.locate_window_context(100).unwrap();
        assert_ne!(main, first);
        let folder = app.tmp.path().join("main-hydration");
        std::fs::create_dir(&folder).unwrap();
        let (_thumb_rx, _page_index_tx) = app
            .with_viewer_context(main, |owner| {
                // Use the live-hydration fixture, then hold its receive boundary.
                // No worker scheduling or wall-clock delay determines this state.
                // Match the captured source so ROOT polling retains the live target.
                owner.current_folder = Some(folder.clone());
                let thumb_rx = owner.activate_live_sidecar_restore_for_test(folder);
                let page_index_tx = owner
                    .sidecar_restore
                    .as_mut()
                    .unwrap()
                    .hold_page_index_for_test();
                (thumb_rx, page_index_tx)
            })
            .expect("main hydration owner mounts");
        let main_generation = app
            .with_viewer_context_ref(main, |owner| owner.items_generation())
            .unwrap();
        let restore = app.sidecar_restore.as_ref().unwrap();
        assert!(restore.target_matches(main, main_generation));
        assert!(restore.has_live_continuation_for_test());

        app.queue_deferred_detached_window_activation(200, "i2_main_sidecar_test");
        driver.focus(App::detached_image_window_viewport_id(200));
        driver.root(&mut app);
        assert_eq!(app.active_detached_window_id(), Some(200));
        assert_eq!(
            app.detached_window_state(100),
            Some(DetachedWindowState::Parked)
        );
        let after = driver.deferred(viewport);
        // The main restore must still be live, not a discarded target kept by
        // the pending receiver, at the exact stability check after parking.
        let restore = app.sidecar_restore.as_ref().unwrap();
        assert!(restore.target_matches(main, main_generation));
        assert!(
            restore.has_live_continuation_for_test(),
            "main hydration must remain live after parking and deferred paint"
        );
        let after_state = stable_content(&app, 100).unwrap_or_else(|| {
            panic!(
                "parked paint is stable; {}",
                stable_content_blocker(&app, 100)
            )
        });
        assert_eq!(before_state, after_state, "only activation changes");
        assert_i2_stable_paint(label, viewport, &before, &after, 1.0);
        assert!(app.startup_open_path_resolve_pending.is_none());

        // A restore owned by 100 must still block 100's stability predicate.
        app.sidecar_restore = None;
        let _own_thumb_rx = app
            .with_window_viewer_context(100, |owner| {
                owner.activate_live_sidecar_restore_for_test(owner.current_folder.clone().unwrap())
            })
            .unwrap();
        assert_eq!(
            app.sidecar_restore.as_ref().unwrap().target_context(),
            first
        );
        assert!(stable_content(&app, 100).is_none());
    })
    .join()
    .expect("scenario thread");
}

#[derive(Clone, Copy)]
enum ScenarioABook {
    Folder,
    Zip,
}

fn wait_until(label: &str, timeout: std::time::Duration, mut ready: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + timeout;
    while !ready() {
        assert!(
            std::time::Instant::now() < deadline,
            "wait_until timed out: {label}"
        );
        std::thread::yield_now();
    }
}

fn wait_for_list_hydration(app: &mut App, ctx: &egui::Context) {
    // Ordinary list installs now hydrate their immutable page identity index on
    // the same worker as sidecar restore, including when sidecars are disabled.
    wait_until("list hydration", std::time::Duration::from_secs(10), || {
        app.poll_sidecar_restore(ctx);
        app.sidecar_restore.is_none()
    });
}

fn wait_for_scenario_frames(
    app: &mut App,
    driver: &mut ScenarioDriver,
    label: &str,
    timeout: std::time::Duration,
    ready: impl Fn(&App) -> bool,
) {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        driver.root(app);
        if ready(app) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{label}: sidecar={:?} target={:?} main={:?} local_writes={} bookmarks={} xmp={} spread={} writers={}",
            app.sidecar_restore
                .as_ref()
                .map(|restore| restore.presentation()),
            app.sidecar_restore
                .as_ref()
                .map(|restore| restore.target_context()),
            app.viewer_context_main(),
            app.local_adjust_write_pending.len(),
            app.book_bookmark_pending_requests.len(),
            app.rating_xmp_hydration.is_busy(),
            app.spread_shift_service
                .as_ref()
                .is_some_and(|service| service.is_busy()),
            app.rename_migration_writers_busy(),
        );
        std::thread::yield_now();
    }
}

fn initialize_main_startup(app: &mut AppTestEnvForTest, driver: &mut ScenarioDriver) {
    // Exercise the real first frame, but never enumerate the user's Desktop.
    // Keep the frame's global completion drains running while sidecar quiescence
    // waits for them; polling the restore alone is not a complete app update.
    let folder = app.tmp.path().join("scenario-main-startup");
    std::fs::create_dir(&folder).unwrap();
    app.settings.startup_folder_mode = crate::settings::StartupFolderMode::Specific;
    app.settings.startup_folder_path = Some(folder.clone());
    wait_for_scenario_frames(
        app,
        driver,
        "main startup",
        std::time::Duration::from_secs(30),
        |app| {
            app.initialized
                && app.startup_open_path_resolve_pending.is_none()
                && app.sidecar_restore.is_none()
        },
    );
    assert!(app.initialized);
    assert_eq!(app.current_folder.as_ref(), Some(&folder));
}

fn run_scenario_a(book: ScenarioABook) {
    let label = match book {
        ScenarioABook::Folder => "S-A folder",
        ScenarioABook::Zip => "S-A ZIP",
    };
    let mut app = setup_app_for_test();
    // This scenario starts with an already-open viewer/list, not app startup.
    app.initialized = true;
    let mut driver = ScenarioDriver::new();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.sidecar_backup_enabled = true;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.detached_viewer_open_images_in_window = true;
    app.settings.auto_fullscreen_image_folders = true;
    app.settings.auto_fullscreen_zip_pdf = true;

    let folder = app.tmp.path().join(match book {
        ScenarioABook::Folder => "scenario-a-folder",
        ScenarioABook::Zip => "scenario-a-zip",
    });
    std::fs::create_dir(&folder).unwrap();
    let page = folder.join("page.png");
    save_portrait(&page, [32, 120, 72]);
    let source = match book {
        ScenarioABook::Folder => folder.clone(),
        ScenarioABook::Zip => {
            let path = folder.join("book.zip");
            let file = std::fs::File::create(&path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options: zip::write::FileOptions<'_, ()> = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zip.start_file("page.png", options).unwrap();
            std::io::copy(&mut std::fs::File::open(&page).unwrap(), &mut zip).unwrap();
            zip.finish().unwrap();
            path
        }
    };
    let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
    sidecar.set_adjust("page.png", crate::adjustment::AdjustParams::default());
    assert!(sidecar.flush_blocking(), "valid sidecar must reach disk");
    assert!(matches!(
        crate::sidecar::SidecarFile::load_for_import(&folder),
        crate::sidecar::SidecarImportLoad::Loaded(_)
    ));

    app.build_active_context_for_test(Some(101), DetachedSource::Book, |active| {
        active.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        active.viewer_presentation = ViewerPresentation::DetachedWindow;
        active.detached_viewer_independent_active = true;
    });
    app.with_active_viewer_context(|active| {
        active.pending_auto_fs_open = true;
        // Non-main opens still scan synchronously. Leave their real restore
        // outstanding so the scenario can hold and release its checking owner.
        active.load_folder(source.clone());
    })
    .expect("detached owner mounts for real book open");
    if matches!(book, ScenarioABook::Zip) {
        wait_until(
            "ZIP enumeration",
            std::time::Duration::from_secs(10),
            || {
                app.with_active_viewer_context(|active| active.poll_zip_enumerate())
                    .expect("ZIP owner remains mountable");
                app.sidecar_restore.is_some()
            },
        );
    }
    assert!(
        app.sidecar_restore.is_some(),
        "{label}: real open must start restore"
    );
    let relay = sidecar_restore::SidecarCheckingRelay::new();
    app.attach_sidecar_checking_relay_for_test(Rc::clone(&relay));
    wait_until(
        "sidecar checking completion captured",
        std::time::Duration::from_secs(10),
        || {
            app.poll_sidecar_restore(&driver.ctx);
            relay.captured()
        },
    );
    assert!(
        app.sidecar_restore.is_some(),
        "{label}: held completion stays outstanding"
    );
    let window_id = app.active_detached_window_id().expect("opened window id");
    let viewport = App::detached_image_window_viewport_id(window_id);
    driver.focus(viewport);
    let mut before = ScenarioFrame {
        number: 0,
        records: HashMap::new(),
        white: HashMap::new(),
        errors: HashMap::new(),
        labels: HashMap::new(),
    };
    let held = driver.root(&mut app);
    assert!(
        !assert_i1_open_or_paint(
            label,
            app.detached_window_state(window_id).is_some(),
            window_id,
            viewport,
            &before,
            &held,
        ),
        "{label}: a held restore cannot paint completed content"
    );
    assert!(
        app.sidecar_restore.is_some(),
        "{label}: ROOT cannot consume a held completion"
    );
    before = held;

    relay.release();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let after = driver.root(&mut app);
        if assert_i1_open_or_paint(
            label,
            app.detached_window_state(window_id).is_some(),
            window_id,
            viewport,
            &before,
            &after,
        ) && app.sidecar_restore.is_none()
            && stable_content(&app, window_id).is_some()
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "I1 scenario={label} frame={} -> {} timed out before={:#?} after={:#?}",
            before.number,
            after.number,
            records_for(&before, viewport),
            records_for(&after, viewport)
        );
        before = after;
        std::thread::yield_now();
    }
    assert!(
        app.sidecar_restore.is_none(),
        "{label}: completion delivered once"
    );
}

/// A synthetic search `GridItem::Image` exercises the production detached router, scan,
/// sidecar restore, and lifecycle. Double-click dispatch and search-index integration are T2.
#[test]
fn multiwindow_scenario_search_result_image_sidecar_reaches_paint() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.sidecar_backup_enabled = true;
        app.settings.tag_sidecar_backup_enabled = false;
        app.settings.detached_viewer_open_images_in_window = true;
        // Include startup hydration with sidecars enabled, as in ordinary use.
        initialize_main_startup(&mut app, &mut driver);
        let startup_folder = app.current_folder.clone();

        let folder = app.tmp.path().join("search-hit-parent");
        std::fs::create_dir(&folder).unwrap();
        let page = folder.join("page.png");
        save_portrait(&page, [32, 120, 72]);
        save_portrait(&folder.join("a-before.png"), [120, 32, 72]);
        let search_page = PathBuf::from(page.to_string_lossy().replace('\\', "/"));
        let mut sidecar = crate::sidecar::SidecarFile::new(folder.clone());
        sidecar.set_adjust("page.png", crate::adjustment::AdjustParams::default());
        assert!(sidecar.flush_blocking());
        assert!(matches!(
            crate::sidecar::SidecarFile::load_for_import(&folder),
            crate::sidecar::SidecarImportLoad::Loaded(_)
        ));

        // Double-click dispatch uses this router before the generic image/fullscreen branch.
        app.open_global_search();
        assert_eq!(app.global_search.saved_folder, startup_folder);
        app.global_search.focus_request = false;
        app.global_search.done = true;
        app.replace_search_view_items(vec![GridItem::Image(search_page.clone())], vec![None]);
        wait_for_scenario_frames(
            &mut app,
            &mut driver,
            "search list hydration",
            std::time::Duration::from_secs(10),
            |app| app.sidecar_restore.is_none(),
        );
        let main_before = (
            app.current_folder.clone(),
            app.items.clone(),
            app.items_generation,
        );
        assert!(app.open_grid_container_in_detached_book_context(&driver.ctx, 0));
        let window_id = app.active_detached_window_id().expect("search hit opened a window");
        let viewport = App::detached_image_window_viewport_id(window_id);
        // ROOT retains focus until the newly created child host has received focus.

        let mut scan_outcome = DetachedPhysicalFolderOpenPoll::Waiting;
        wait_until(
            "search hit parent scan",
            std::time::Duration::from_secs(10),
            || {
                scan_outcome = app.with_active_viewer_context(|active| {
                    active.poll_detached_physical_folder_open(&driver.ctx)
                })
                .expect("detached owner remains mountable");
                !matches!(scan_outcome, DetachedPhysicalFolderOpenPoll::Waiting)
            },
        );
        if matches!(scan_outcome, DetachedPhysicalFolderOpenPoll::Failed) {
            // App::update uses this terminal transition for the same failed scan result.
            app.with_active_viewer_context(|active| {
                active.terminate_active_detached_open_before_viewport(
                    "detached_physical_open_failed",
                );
            })
            .expect("detached owner remains mountable");
        }
        assert!(app.sidecar_restore.is_some(), "valid parent sidecar starts a restore");
        let (owner, generation) = app
            .with_active_viewer_context(|active| {
                assert!(active.current_folder.as_deref().is_some_and(|current| {
                    crate::folder_tree::path_eq(current, &folder)
                }));
                (active.projected_viewer_context_id(), active.items_generation)
            })
            .expect("parent restore owner remains mountable");
        assert_ne!(owner, app.viewer_context_main());
        assert!(
            app.sidecar_restore
                .as_ref()
                .unwrap()
                .target_matches(owner, generation)
        );
        let relay = sidecar_restore::SidecarCheckingRelay::new();
        app.attach_sidecar_checking_relay_for_test(Rc::clone(&relay));
        // Hold only this request's Checking delivery; independent completions
        // must continue through the same ROOT phases as ordinary application use.
        wait_for_scenario_frames(
            &mut app,
            &mut driver,
            "search hit sidecar checking completion",
            std::time::Duration::from_secs(10),
            |app| {
                assert!(
                    app.sidecar_restore
                        .as_ref()
                        .is_some_and(|restore| restore.target_matches(owner, generation)),
                    "parent restore must remain owned while Checking is held"
                );
                relay.captured()
            },
        );

        let mut before = ScenarioFrame {
            number: 0,
            records: HashMap::new(),
            white: HashMap::new(),
            errors: HashMap::new(),
        labels: HashMap::new(),
        };
        let held = driver.root(&mut app);
        assert!(
            !assert_i1_open_or_paint(
                "search result image with sidecar",
                app.detached_window_state(window_id).is_some(),
                window_id,
                viewport,
                &before,
                &held,
            ),
            "held sidecar cannot paint completed content"
        );
        before = held;
        relay.release();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            let after = driver.root(&mut app);
            let painted = assert_i1_open_or_paint(
                "search result image with sidecar",
                app.detached_window_state(window_id).is_some(),
                window_id,
                viewport,
                &before,
                &after,
            );
            if painted && app.sidecar_restore.is_none() && stable_content(&app, window_id).is_some() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "search hit never painted: window={:?} sidecar={} fullscreen={:?} pending={:?} paint={:?} errors={:?}",
                app.detached_window_state(window_id),
                app.sidecar_restore.is_some(),
                app.with_active_viewer_context(|active| active.fullscreen_idx),
                app.with_active_viewer_context(|active| active.fs_pending.len()),
                records_for(&after, viewport),
                after.errors,
            );
            before = after;
            std::thread::yield_now();
        }
        assert!(app.items_are_global_search_view, "main search view is unchanged");
        assert_eq!(app.global_search.saved_folder, startup_folder);
        assert_eq!(
            (
                app.current_folder.clone(),
                app.items.clone(),
                app.items_generation
            ),
            main_before,
            "detached parent hydration preserves the main search origin and list"
        );
        assert!(app.items.iter().any(|item| matches!(item, GridItem::Image(path) if path == &search_page)));
        assert!(app.with_active_viewer_context(|active| {
            active.fullscreen_idx.and_then(|idx| active.items.get(idx)).is_some_and(
                |item| matches!(item, GridItem::Image(path) if crate::path_key::eq_keep_drive(path, &search_page)),
            )
        }).unwrap_or(false), "detached viewer selected the requested search hit");
    })
    .join()
    .unwrap();
}

#[test]
fn multiwindow_scenario_a_folder_sidecar_restore_reaches_paint() {
    std::thread::spawn(|| run_scenario_a(ScenarioABook::Folder))
        .join()
        .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_a_zip_sidecar_restore_reaches_paint() {
    std::thread::spawn(|| run_scenario_a(ScenarioABook::Zip))
        .join()
        .expect("scenario thread");
}

fn run_multiwindow_rar_tree_nav(
    start_name: &str,
    forward: bool,
    expected_name: &str,
    cache_solid: bool,
    pending_main_conversion: bool,
) {
    run_multiwindow_rar_tree_nav_with_main_conversion(
        start_name,
        forward,
        expected_name,
        cache_solid,
        pending_main_conversion.then_some(false),
    );
}

fn run_multiwindow_rar_tree_nav_with_main_conversion(
    start_name: &str,
    forward: bool,
    expected_name: &str,
    cache_solid: bool,
    main_conversion_visible: Option<bool>,
) {
    let pending_main_conversion = main_conversion_visible.is_some();
    let mut app = setup_app_for_test();
    let mut driver = ScenarioDriver::new();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.detached_viewer_open_images_in_window = true;
    app.settings.auto_fullscreen_image_folders = true;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.archive_file_handling = crate::settings::ArchiveFileHandling::Convert;
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    initialize_main_startup(&mut app, &mut driver);

    let root = app.tmp.path().join("rar-tree-nav");
    std::fs::create_dir(&root).unwrap();
    let fixtures =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/archives/multiwindow-rar-nav");
    for name in [
        "01-direct.rar",
        "02-solid.rar",
        "06-control.zip",
        "08-direct.cbr",
    ] {
        std::fs::copy(fixtures.join(name), root.join(name)).unwrap();
    }
    if cache_solid {
        let source = root.join("02-solid.rar");
        let cached = app.tmp.path().join("solid-nav-cache.zip");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        crate::archive_converter::convert_to_zip(
            &source,
            &cached,
            crate::archive_converter::ArchiveFormat::Rar,
            &cancel,
            None,
        )
        .expect("solid RAR fixture converts to cache ZIP");
        assert!(crate::zip_loader::first_image_entry(&cached, None).is_some());
        let meta = std::fs::metadata(&source).unwrap();
        app.archive_cache_db
            .as_ref()
            .expect("test archive cache")
            .record(
                &source,
                crate::ui_helpers::mtime_secs(&meta),
                meta.len() as i64,
                crate::archive_converter::ArchiveFormat::Rar,
                &cached,
                std::fs::metadata(&cached).unwrap().len() as i64,
                1,
                false,
            )
            .unwrap();
    }
    let images = root.join("10-images");
    std::fs::create_dir(&images).unwrap();
    save_portrait(&images.join("page.png"), [30, 70, 110]);

    let start = root.join(start_name);

    let descriptor = if start_name == "02-solid.rar" {
        // A converted RAR is a supported detached reader: its page list is backed by a ZIP,
        // while effective_folder() retains the original RAR as the DFS starting position.
        assert_eq!(
            crate::rar_loader::inspect_for_direct_read(&start)
                .expect("solid RAR fixture header")
                .decision,
            crate::rar_loader::RarDirectReadDecision::Solid,
        );
        let backing = app.tmp.path().join("solid-converted.zip");
        let cancel = std::sync::atomic::AtomicBool::new(false);
        crate::archive_converter::convert_to_zip(
            &start,
            &backing,
            crate::archive_converter::ArchiveFormat::Rar,
            &cancel,
            None,
        )
        .expect("solid RAR fixture converts to a cache ZIP");
        ViewerContextDescriptor::Zip {
            path: backing,
            target: crate::app::DetachedZipTarget::RootBook,
            archive_source_override: Some(start.clone()),
        }
    } else if start_name.ends_with(".rar") || start_name.ends_with(".cbr") {
        assert_eq!(
            crate::rar_loader::inspect_for_direct_read(&start)
                .expect("RAR fixture header")
                .decision,
            crate::rar_loader::RarDirectReadDecision::Direct,
        );
        ViewerContextDescriptor::Zip {
            path: start.clone(),
            target: crate::app::DetachedZipTarget::RootBook,
            archive_source_override: Some(start.clone()),
        }
    } else if start_name.ends_with(".zip") {
        ViewerContextDescriptor::Zip {
            path: start.clone(),
            target: crate::app::DetachedZipTarget::RootBook,
            archive_source_override: None,
        }
    } else {
        ViewerContextDescriptor::BookFolder {
            path: start.clone(),
        }
    };
    assert!(app.start_active_detached_book_context(descriptor, &driver.ctx, None, None));

    let open_deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        driver.root(&mut app);
        let ready = app
            .with_active_viewer_context(|owner| {
                owner.fullscreen_idx.is_some()
                    && owner.sidecar_restore.is_none()
                    && owner
                        .effective_folder()
                        .is_some_and(|path| crate::folder_tree::path_eq(&path, &start))
            })
            .unwrap_or(false);
        if ready {
            break;
        }
        assert!(
            std::time::Instant::now() < open_deadline,
            "detached start {start_name} did not reach fullscreen: active={:?} convert={} state={:?}",
            app.with_active_viewer_context(|owner| (
                owner.effective_folder(),
                owner.fullscreen_idx,
                owner.sidecar_restore.is_some(),
                owner.zip_enumerate_pending.is_some(),
                owner.folder_pane_open_pending.is_some(),
            )),
            app.archive_convert.is_some(),
            app.active_detached_session
                .map(|session| session.content_phase),
        );
        std::thread::yield_now();
    }
    let window_id = app.active_detached_window_id().expect("separate window id");
    let detached_start_generation = app
        .with_active_viewer_context(|owner| owner.items_generation)
        .expect("detached start generation");
    let main_id = app.viewer_context_main();
    let main_before = app
        .with_viewer_context(main_id, |main| {
            (
                main.current_folder.clone(),
                main.address.clone(),
                main.items.clone(),
                main.selected,
                main.items_generation,
            )
        })
        .expect("main context remains mountable");
    let main_conversion_sender = if pending_main_conversion {
        let (tx, rx) = mpsc::channel();
        app.archive_convert = Some(Box::new(
            crate::ui_dialogs::archive_convert::ArchiveConvertState {
                restore_intent: crate::app::StartupListIntent::ExplicitList,

                src_path: app.tmp.path().join("pending-main.7z"),
                input_seq: app.input_seq,
                format: crate::archive_converter::ArchiveFormat::SevenZ,
                password: None,
                password_input: String::new(),
                phase: crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Scanning,
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
                pending_nav: None,
                pending_direct_nav: None,
                allow_direct_read: false,
                completion:
                    crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::Navigation(
                        main_id,
                    ),
                pending_sibling_output: None,

                auto_fullscreen: false,
                deferred_fullscreen: None,
                suppress_confirm: main_conversion_visible == Some(false),
                suppress_confirm_next_time: false,
            },
        ));
        Some(tx)
    } else {
        None
    };
    let main_conversion_identity = app.archive_convert.as_ref().map(|state| {
        (
            std::ptr::from_ref(state.as_ref()),
            Arc::clone(&state.cancel),
            state.input_seq,
        )
    });
    driver.focus(App::detached_image_window_viewport_id(window_id));
    if main_conversion_visible == Some(true) {
        // 統括判断 (2026-12-15): CLAUDE.md の長い処理のモーダルは兄弟窓にも及ぶ。
        // §4.2 / Q5 の新規受付を検査し、非表示走査中の従来の DFS は別ケースで保つ。
        let main_lock = app
            .with_viewer_context(main_id, |main| {
                main.fs_nav_locked_gen = Some(main.items_generation);
                main.fs_nav_locked_gen
            })
            .expect("main A owns its navigation lock");
        let capture = crate::perf::close_nav::TestCapture::begin(None);
        app.with_active_viewer_context(|owner| {
            assert!(owner.document_open_modal_admission_blocked());
            assert!(owner.folder_nav_pending.is_none());
            assert!(owner.fs_nav_locked_gen.is_none());
            assert!(owner.fs_holdover_tex.is_none());
            assert!(owner.fs_nav_after_pdf_enumerate.is_none());
            assert!(owner.conversion_deferred_fullscreen_reopen().is_none());
            assert!(!owner.pending_auto_fs_open);
            assert!(
                capture.events().is_empty(),
                "modal queries must not log input refusals"
            );
            owner.slideshow_playing = false;
            owner.slideshow_anchor_idx = None;
            owner.slideshow_next_at =
                std::time::Instant::now() + std::time::Duration::from_secs(60);
            let before = (
                owner.current_folder.clone(),
                owner.address.clone(),
                owner.items.clone(),
                owner.items_generation,
                owner.fullscreen_idx,
                owner.selected,
                owner.slideshow_playing,
                owner.slideshow_anchor_idx,
                owner.slideshow_next_at,
                owner.pending_folder_nav_steps,
            );
            let context = owner.projected_viewer_context_id();
            let from = owner.fullscreen_idx.expect("opened page");
            owner.handle_fullscreen_ctrl_nav_context(&driver.ctx, from, forward, false);
            assert_eq!(
                (
                    owner.current_folder.clone(),
                    owner.address.clone(),
                    owner.items.clone(),
                    owner.items_generation,
                    owner.fullscreen_idx,
                    owner.selected,
                    owner.slideshow_playing,
                    owner.slideshow_anchor_idx,
                    owner.slideshow_next_at,
                    owner.pending_folder_nav_steps,
                ),
                before,
                "refused Ctrl DFS must preserve the display without starting slideshow"
            );
            assert!(owner.folder_nav_pending.is_none());
            assert!(owner.fs_nav_locked_gen.is_none());
            assert!(owner.fs_holdover_tex.is_none());
            assert!(owner.fs_nav_after_pdf_enumerate.is_none());
            assert!(owner.conversion_deferred_fullscreen_reopen().is_none());
            assert!(!owner.pending_auto_fs_open);
            assert!(
                capture
                    .events()
                    .contains(&crate::perf::close_nav::TestEvent::ModalRefused {
                        entry: "fullscreen_ctrl_navigation",
                        reason: "archive_convert",
                        context: context.serial(),
                    })
            );
        })
        .expect("detached context mounts for refused Ctrl navigation");
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        app.with_viewer_context(main_id, |main| {
            assert_eq!(main.current_folder, main_before.0);
            assert_eq!(main.address, main_before.1);
            assert_eq!(main.items, main_before.2);
            assert_eq!(main.selected, main_before.3);
            assert_eq!(main.items_generation, main_before.4);
            assert_eq!(main.fs_nav_locked_gen, main_lock);
        })
        .expect("main owner remains mounted after sibling refusal");
        let state = app.archive_convert.as_ref().expect("main A stays pending");
        let (identity, cancel, input_seq) = main_conversion_identity.as_ref().unwrap();
        assert_eq!(std::ptr::from_ref(state.as_ref()), *identity);
        assert!(Arc::ptr_eq(&state.cancel, cancel));
        assert!(!cancel.load(Ordering::Relaxed));
        assert_eq!(state.input_seq, *input_seq);
        assert_eq!(state.src_path, app.tmp.path().join("pending-main.7z"));
        assert!(matches!(
            state.completion,
            crate::ui_dialogs::archive_convert::ArchiveConvertCompletionPolicy::Navigation(context)
                if context == main_id
        ));
        assert!(matches!(
            state.phase,
            crate::ui_dialogs::archive_convert::ArchiveConvertPhase::Scanning
        ));
        assert!(app.archive_convert_dialog_visible());
        return;
    }
    if pending_main_conversion {
        assert!(!app.archive_convert_dialog_visible());
        assert!(!app.document_open_modal_admission_blocked());
    }
    app.with_active_viewer_context(|owner| {
        let from = owner.fullscreen_idx.expect("opened page");
        owner.handle_fullscreen_ctrl_nav_context(&driver.ctx, from, forward, false);
        assert!(
            owner.folder_nav_pending.is_some(),
            "Ctrl navigation must start DFS"
        );
    })
    .expect("detached context mounts for Ctrl navigation");
    wait_until(
        "detached RAR navigation worker result applied",
        std::time::Duration::from_secs(20),
        || {
            driver.root(&mut app);
            app.with_active_viewer_context(|owner| owner.folder_nav_pending.is_none())
                .unwrap_or(false)
        },
    );

    assert_eq!(app.active_detached_window_id(), Some(window_id));
    app.with_viewer_context(main_id, |main| {
        assert_eq!(main.current_folder, main_before.0);
        assert_eq!(main.address, main_before.1);
        assert_eq!(main.items, main_before.2);
        assert_eq!(main.selected, main_before.3);
        assert_eq!(main.items_generation, main_before.4);
    })
    .expect("main context remains mountable after detached navigation");
    let expected = root.join(expected_name);
    app.with_active_viewer_context(|owner| {
        assert_eq!(
            owner.effective_folder().as_deref(),
            Some(expected.as_path()),
            "detached Ctrl tree navigation from {start_name} toward {expected_name}"
        );
        if !pending_main_conversion {
            assert!(
                owner.archive_convert.is_none(),
                "navigation must not request conversion"
            );
        }
    })
    .expect("detached context remains mounted");
    if pending_main_conversion {
        let state = app
            .archive_convert
            .as_ref()
            .expect("main conversion stays pending");
        assert_eq!(state.src_path, app.tmp.path().join("pending-main.7z"));
        assert!(!state.cancel.load(Ordering::Relaxed));
        let (identity, cancel, input_seq) = main_conversion_identity.as_ref().unwrap();
        assert_eq!(std::ptr::from_ref(state.as_ref()), *identity);
        assert!(Arc::ptr_eq(&state.cancel, cancel));
        assert_eq!(state.input_seq, *input_seq);
        assert_eq!(state.completion.context(), main_id);
    }
    if expected_name.ends_with(".rar") || expected_name.ends_with(".cbr") {
        let viewport = App::detached_image_window_viewport_id(window_id);
        wait_until(
            "detached archive landing enumerates and paints its first page",
            std::time::Duration::from_secs(20),
            || {
                let frame = driver.root(&mut app);
                let expected_paint = app
                    .with_active_viewer_context(|owner| {
                        let index = owner.fullscreen_idx?;
                        if owner.zip_enumerate_pending.is_some()
                            || owner.effective_folder().as_deref() != Some(expected.as_path())
                            || owner.items_generation == detached_start_generation
                        {
                            return None;
                        }
                        Some((
                            owner.projected_viewer_context_id(),
                            owner.items_generation,
                            owner.items.get(index)?.perf_key(),
                            index,
                        ))
                    })
                    .flatten();
                expected_paint.is_some_and(|(context, generation, item, page)| {
                    records_for(&frame, viewport).iter().any(|record| {
                        record.provenance.context == context
                            && record.provenance.items_generation == generation
                            && record.provenance.item == item
                            && record.provenance.page == page
                    })
                })
            },
        );
        app.with_viewer_context(main_id, |main| {
            assert_eq!(main.current_folder, main_before.0);
            assert_eq!(main.address, main_before.1);
            assert_eq!(main.items, main_before.2);
            assert_eq!(main.selected, main_before.3);
            assert_eq!(main.items_generation, main_before.4);
        })
        .expect("main context survives archive paint");
    }
    if let Some(sender) = main_conversion_sender {
        // A was valid while sibling B moved. A later main request C retires only A;
        // an old worker result has no receiver through which to replace C or B.
        let sibling_after_nav = app
            .with_active_viewer_context(|owner| {
                (
                    owner.current_folder.clone(),
                    owner.address.clone(),
                    owner.items.clone(),
                    owner.items_generation,
                    owner.fullscreen_idx,
                    owner.selected,
                    owner.fs_nav_locked_gen,
                )
            })
            .expect("sibling B remains mounted after painting");
        let cancel = &main_conversion_identity.as_ref().unwrap().1;
        let replacement = app.tmp.path().join("replacement-main");
        std::fs::create_dir(&replacement).unwrap();
        save_portrait(&replacement.join("page.png"), [80, 40, 20]);
        let main_after_replacement = app
            .with_viewer_context(main_id, |main| {
                main.load_folder_and_finish_for_test(replacement.clone());
                wait_for_list_hydration(main, &driver.ctx);
                assert_eq!(main.current_folder.as_deref(), Some(replacement.as_path()));
                (
                    main.current_folder.clone(),
                    main.address.clone(),
                    main.items.clone(),
                    main.items_generation,
                    main.selected,
                )
            })
            .expect("main replacement C mounts its own owner");
        assert!(cancel.load(Ordering::Relaxed));
        assert!(app.archive_convert.is_none());
        assert!(
            sender
                .send(
                    crate::ui_dialogs::archive_convert::ArchiveConvertMsg::ScanDone(Ok(
                        crate::ui_dialogs::archive_convert::ArchiveScanOutcome::CachedZip {
                            source: app.tmp.path().join("pending-main.7z"),
                            path: root.join("06-control.zip"),
                        },
                    ))
                )
                .is_err(),
            "retired A must drop its receiver before its old worker completes"
        );
        app.service_archive_convert(&driver.ctx);
        assert!(app.archive_convert.is_none());
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        app.with_viewer_context(main_id, |main| {
            assert_eq!(
                (
                    main.current_folder.clone(),
                    main.address.clone(),
                    main.items.clone(),
                    main.items_generation,
                    main.selected,
                ),
                main_after_replacement
            );
        })
        .unwrap();
        app.with_active_viewer_context(|owner| {
            assert_eq!(
                (
                    owner.current_folder.clone(),
                    owner.address.clone(),
                    owner.items.clone(),
                    owner.items_generation,
                    owner.fullscreen_idx,
                    owner.selected,
                    owner.fs_nav_locked_gen,
                ),
                sibling_after_nav
            );
            assert_eq!(
                owner.effective_folder().as_deref(),
                Some(expected.as_path())
            );
            assert!(owner.fullscreen_idx.is_some());
            assert!(owner.folder_nav_pending.is_none());
        })
        .expect("late A cannot replace the sibling B reader");
    }
}

#[test]
fn multiwindow_rar_nav_direct_forward_skips_solid() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav("01-direct.rar", true, "06-control.zip", false, false)
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_rar_nav_cbr_backward_reaches_zip() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav("08-direct.cbr", false, "06-control.zip", false, false)
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_rar_nav_zip_forward_reaches_direct_cbr() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav("06-control.zip", true, "08-direct.cbr", false, false)
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_rar_nav_image_folder_backward_reaches_direct_cbr() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav("10-images", false, "08-direct.cbr", false, false)
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_rar_nav_converted_solid_start_reaches_zip() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav("02-solid.rar", true, "06-control.zip", false, false)
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_rar_nav_validated_cache_hit_lands_on_solid_archive() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav("01-direct.rar", true, "02-solid.rar", true, false)
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_rar_nav_visible_main_conversion_refuses_sibling_ctrl_dfs() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav_with_main_conversion(
            "06-control.zip",
            true,
            "08-direct.cbr",
            false,
            Some(true),
        )
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_rar_nav_hidden_main_scan_keeps_conversion_request_and_grid() {
    std::thread::spawn(|| {
        run_multiwindow_rar_tree_nav("06-control.zip", true, "08-direct.cbr", false, true)
    })
    .join()
    .expect("scenario thread");
}

/// The collection order is A (folder one/2), B (folder two/1), C (folder
/// one/1). Each physical folder also has unregistered neighbours.
fn collection_order_fixture(
    app: &mut App,
    driver: &mut ScenarioDriver,
    temp: &std::path::Path,
) -> [std::path::PathBuf; 3] {
    use crate::collection_store::{
        CollectionRegistration, CollectionResolvedKind, CollectionStoreRuntime,
    };
    let first_folder = temp.join("collection-order-one");
    let second_folder = temp.join("collection-order-two");
    std::fs::create_dir(&first_folder).unwrap();
    std::fs::create_dir(&second_folder).unwrap();
    let a = first_folder.join("2.png");
    let b = second_folder.join("1.png");
    let c = first_folder.join("1.png");
    for (path, color) in [
        (first_folder.join("0.png"), [10, 20, 30]),
        (c.clone(), [30, 40, 50]),
        (a.clone(), [50, 60, 70]),
        (first_folder.join("3.png"), [70, 80, 90]),
        (second_folder.join("0.png"), [90, 100, 110]),
        (b.clone(), [110, 120, 130]),
        (second_folder.join("2.png"), [130, 140, 150]),
    ] {
        save_portrait(&path, color);
    }
    let runtime =
        CollectionStoreRuntime::start_at(temp.join("collection.db")).expect("collection actor");
    let client = runtime.client();
    app.install_collection_runtime(runtime);
    wait_until(
        "collection actor ready",
        std::time::Duration::from_secs(5),
        || {
            app.poll_collection_ui(&driver.ctx);
            matches!(app.collection_store_client_for_read(), Ok(Some(_)))
        },
    );
    let created = client
        .create_collection("Cross-folder order".into())
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap()
        .unwrap();
    let registrations = [&a, &b, &c]
        .map(|path| {
            CollectionRegistration::from_trusted_path(path, CollectionResolvedKind::Image).unwrap()
        })
        .to_vec();
    client
        .add_batch(created.collection_id(), created.revision(), registrations)
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap()
        .unwrap();
    app.open_collection_grid_from_navigation(created.collection_id());
    wait_until(
        "collection grid installed",
        std::time::Duration::from_secs(10),
        || {
            app.poll_collection_ui(&driver.ctx);
            app.poll_collection_grid(&driver.ctx);
            app.poll_sidecar_restore(&driver.ctx);
            app.items.len() == 3 && app.sidecar_restore.is_none()
        },
    );
    assert_eq!(
        app.items,
        [&a, &b, &c]
            .map(|path| GridItem::Image(path.clone()))
            .to_vec(),
        "the production collection grid must install registration order"
    );
    [a, b, c]
}

fn collection_order_add_folder(
    app: &mut App,
    driver: &mut ScenarioDriver,
    temp: &std::path::Path,
    name: &str,
    expected_index: usize,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let folder = temp.join(name);
    std::fs::create_dir(&folder).unwrap();
    let page = folder.join("page.png");
    save_portrait(&page, [140, 80, 30]);
    let session = app.top_level_grid_view.collection_session().unwrap();
    let prepared = session.prepared().unwrap();
    let client = app.collection_store_client_for_read().unwrap().unwrap();
    client
        .add_batch(
            prepared.collection_id,
            prepared.collection_revision,
            vec![
                crate::collection_store::CollectionRegistration::from_trusted_path(
                    &folder,
                    crate::collection_store::CollectionResolvedKind::Folder,
                )
                .unwrap(),
            ],
        )
        .unwrap()
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap()
        .unwrap();
    wait_until(
        "collection folder entry",
        std::time::Duration::from_secs(10),
        || {
            driver.root(app);
            matches!(app.items.get(expected_index), Some(GridItem::Folder(path)) if path == &folder)
                && app.sidecar_restore.is_none()
        },
    );
    (folder, page)
}

fn collection_order_current_path(app: &mut App, detached: bool) -> Option<std::path::PathBuf> {
    let current = |owner: &App| {
        owner
            .fullscreen_idx
            .and_then(|idx| owner.items.get(idx))
            .and_then(|item| match item {
                GridItem::Image(path) => Some(path.clone()),
                _ => None,
            })
    };
    if detached {
        app.with_active_viewer_context(|owner| current(owner))
            .flatten()
    } else {
        current(app)
    }
}

fn collection_order_painted(
    frame: &ScenarioFrame,
    viewport: Option<egui::ViewportId>,
    path: &std::path::Path,
) -> bool {
    let key = GridItem::Image(path.to_path_buf()).perf_key();
    match viewport {
        Some(viewport) => records_for(frame, viewport)
            .iter()
            .any(|record| record.provenance.item == key),
        None => frame
            .records
            .values()
            .flatten()
            .any(|record| record.provenance.item == key),
    }
}

fn collection_order_open(
    app: &mut App,
    driver: &mut ScenarioDriver,
    detached: bool,
    index: usize,
    path: &std::path::Path,
) {
    app.selected = Some(index);
    let viewport = if detached {
        let main_items = app.items.clone();
        let main_generation = app.items_generation;
        let main_surface_generation = app.top_level_grid_view.generation();
        let main_scroll = app.grid_scroll.offset();
        let main_prepared = std::sync::Arc::clone(
            app.top_level_grid_view
                .collection_session()
                .and_then(|session| session.prepared())
                .expect("installed collection root"),
        );
        driver.focus(egui::ViewportId::ROOT);
        driver.root_with_events(
            app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let window_id = app.active_detached_window_id().expect("detached grid open");
        assert_eq!(app.items, main_items, "opening must preserve the main list");
        assert_eq!(app.items_generation, main_generation);
        assert_eq!(app.selected, Some(index));
        assert_eq!(app.grid_scroll.offset(), main_scroll);
        assert_eq!(
            app.top_level_grid_view.generation(),
            main_surface_generation
        );
        assert!(std::sync::Arc::ptr_eq(
            app.top_level_grid_view
                .collection_session()
                .and_then(|session| session.prepared())
                .expect("main presentation retained"),
            &main_prepared,
        ));
        app.with_active_viewer_context(|owner| {
            assert_eq!(
                owner.items, main_items,
                "new owner needs the complete root order"
            );
            assert_ne!(owner.items_generation, main_generation);
            assert_eq!(
                owner.visible_indices,
                (0..main_items.len()).collect::<Vec<_>>()
            );
            assert_eq!(
                owner.navigation_scope,
                ViewerNavigationScope::CollectionRoot
            );
            assert!(owner.current_folder.is_none());
            assert!(owner.folder_pane_open_pending.is_none(), "no physical scan");
            let session = owner
                .top_level_grid_view
                .collection_session()
                .expect("root session");
            assert!(matches!(
                session.position,
                super::top_level_grid_view::CollectionGridPosition::Root
            ));
            assert_eq!(
                session.installed_items_generation,
                Some(owner.items_generation)
            );
            assert!(std::sync::Arc::ptr_eq(
                session.prepared().expect("prepared"),
                &main_prepared
            ));
        })
        .expect("detached owner");
        let viewport = App::detached_image_window_viewport_id(window_id);
        driver.focus(viewport);
        Some(viewport)
    } else {
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(index, HistoryTrigger::UserChosen);
        assert_eq!(
            collection_order_current_path(app, false).as_deref(),
            Some(path),
            "full grid open before first frame"
        );
        // A real fullscreen open moves focus off ROOT. Leaving the fake main
        // viewport focused correctly triggers the production focus-close guard
        // after its grace period, making this scenario depend on machine load.
        let viewport = app.fullscreen_viewport_id();
        driver.focus(viewport);
        Some(viewport)
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let frame = driver.root(app);
        let actual = collection_order_current_path(app, detached);
        if actual.as_deref() == Some(path) && collection_order_painted(&frame, viewport, path) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "collection image did not paint: expected={} actual={actual:?} viewport={viewport:?} frame={} records={:#?} errors={:?}",
            path.display(),
            frame.number,
            frame.records,
            frame.errors,
        );
        std::thread::yield_now();
    }
}

fn collection_order_page_turn(
    app: &mut App,
    driver: &mut ScenarioDriver,
    detached: bool,
    forward: bool,
) {
    let turn = |owner: &mut App| {
        let from = owner.fullscreen_idx.expect("image is open");
        owner.handle_fs_navigation(
            &driver.ctx,
            false,
            false,
            None,
            None,
            None,
            crate::ui_fullscreen::FsPageNav::Delta(if forward { 1 } else { -1 }),
            None,
            from,
        );
    };
    if detached {
        app.with_active_viewer_context(turn)
            .expect("detached owner");
    } else {
        turn(app);
    }
}

fn collection_order_slideshow_tick(app: &mut App, driver: &mut ScenarioDriver, detached: bool) {
    let tick = |owner: &mut App| {
        let from = owner.fullscreen_idx.expect("image is open");
        owner.slideshow_playing = true;
        owner.slideshow_anchor_idx = Some(from);
        owner.slideshow_next_at = std::time::Instant::now();
        // This is the production timer entry, which calls advance_slideshow.
        owner.handle_fs_navigation(
            &driver.ctx,
            false,
            false,
            None,
            None,
            None,
            crate::ui_fullscreen::FsPageNav::None,
            None,
            from,
        );
    };
    if detached {
        app.with_active_viewer_context(tick)
            .expect("detached owner");
    } else {
        tick(app);
    }
}

fn collection_order_observe(
    app: &mut App,
    driver: &mut ScenarioDriver,
    detached: bool,
    expected: &std::path::Path,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let viewport = detached.then(|| {
        App::detached_image_window_viewport_id(
            app.active_detached_window_id()
                .expect("detached window stays open"),
        )
    });
    loop {
        let frame = driver.root(app);
        let actual = collection_order_current_path(app, detached);
        let (pending, display_pending) = if detached {
            app.with_active_viewer_context(|owner| {
                (
                    owner.top_level_grid_view.collection_navigation_pending(),
                    owner.fs_nav_is_locked(),
                )
            })
            .expect("detached collection navigation owner")
        } else {
            (
                app.top_level_grid_view.collection_navigation_pending(),
                app.fs_nav_is_locked(),
            )
        };
        // The collection request hands its target to the fullscreen display sequence. A
        // painted thumbnail can precede that sequence's terminal readiness, when another Ctrl
        // action is still deliberately blocked. Observe both typed owners before issuing the
        // next action; a wrong target after both finish remains a hard failure.
        if !pending
            && !display_pending
            && actual.as_deref() == Some(expected)
            && collection_order_painted(&frame, viewport, expected)
        {
            return;
        }
        if !pending && !display_pending && actual.as_deref() != Some(expected) {
            assert_eq!(
                actual.as_deref(),
                Some(expected),
                "frame={} detached={detached} slideshow={} idx={:?} items={} records={:#?} errors={:?}",
                frame.number,
                app.slideshow_playing,
                app.fullscreen_idx,
                app.items.len(),
                frame.records,
                frame.errors,
            );
        }
        assert!(
            std::time::Instant::now() < deadline,
            "collection navigation did not paint: expected={} actual={actual:?} pending={pending} display_pending={display_pending} viewport={viewport:?} frame={} records={:#?} errors={:?}",
            expected.display(),
            frame.number,
            frame.records,
            frame.errors,
        );
        std::thread::yield_now();
    }
}

#[test]
fn multiwindow_scenario_collection_order_full_mode_control() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = false;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, b, _c] = collection_order_fixture(&mut app, &mut driver, &temp);
        collection_order_open(&mut app, &mut driver, false, 0, &a);
        collection_order_page_turn(&mut app, &mut driver, false, true);
        collection_order_observe(&mut app, &mut driver, false, &b);
        collection_order_page_turn(&mut app, &mut driver, false, false);
        collection_order_observe(&mut app, &mut driver, false, &a);
        collection_order_slideshow_tick(&mut app, &mut driver, false);
        collection_order_observe(&mut app, &mut driver, false, &b);
    })
    .join()
    .expect("scenario thread");
}

fn run_detached_collection_order_case(open_index: usize, forward: Option<bool>) {
    let mut app = setup_app_for_test();
    // This scenario starts with an already-open viewer/list, not app startup.
    app.initialized = true;
    let mut driver = ScenarioDriver::new();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.detached_viewer_open_images_in_window = true;
    driver.root(&mut app);
    let temp = app.tmp.path().to_path_buf();
    let [a, b, _c] = collection_order_fixture(&mut app, &mut driver, &temp);
    let opened = if open_index == 0 { &a } else { &b };
    let expected = if open_index == 0 { &b } else { &a };
    collection_order_open(&mut app, &mut driver, true, open_index, opened);
    if let Some(forward) = forward {
        collection_order_page_turn(&mut app, &mut driver, true, forward);
    } else {
        collection_order_slideshow_tick(&mut app, &mut driver, true);
    }
    collection_order_observe(&mut app, &mut driver, true, expected);
}

#[test]
fn multiwindow_scenario_collection_order_detached_next() {
    std::thread::spawn(|| run_detached_collection_order_case(0, Some(true)))
        .join()
        .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_order_detached_prev() {
    std::thread::spawn(|| run_detached_collection_order_case(1, Some(false)))
        .join()
        .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_order_detached_slideshow() {
    std::thread::spawn(|| run_detached_collection_order_case(0, None))
        .join()
        .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_detached_boundaries_and_spread() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, b, c] = collection_order_fixture(&mut app, &mut driver, &temp);
        collection_order_open(&mut app, &mut driver, true, 1, &b);
        app.with_active_viewer_context(|owner| {
            owner.handle_fullscreen_boundary_jump(&driver.ctx, 1, false, "test_home");
        })
        .expect("detached root");
        collection_order_observe(&mut app, &mut driver, true, &a);
        app.with_active_viewer_context(|owner| {
            let from = owner.fullscreen_idx.expect("Home landed");
            owner.handle_fullscreen_boundary_jump(&driver.ctx, from, true, "test_end");
        })
        .expect("detached root");
        collection_order_observe(&mut app, &mut driver, true, &c);
        app.with_active_viewer_context(|owner| {
            owner.spread_mode = crate::settings::SpreadMode::Ltr;
            let nav = owner.visible_indices.clone();
            let units = owner.spread_display_unit_pages_for_test(&nav);
            assert!(
                units
                    .iter()
                    .any(|unit| unit.contains(&0) && unit.contains(&1)),
                "spread must pair portraits across source folders: {units:?}"
            );
        })
        .expect("detached root");
        app.with_active_viewer_context(|owner| {
            let from = owner.fullscreen_idx.unwrap();
            owner.handle_fullscreen_boundary_jump(&driver.ctx, from, false, "test_spread_home");
        })
        .expect("detached root");
        collection_order_observe(&mut app, &mut driver, true, &a);
        collection_order_page_turn(&mut app, &mut driver, true, true);
        collection_order_observe(&mut app, &mut driver, true, &c);
        app.with_active_viewer_context(|owner| {
            let from = owner.fullscreen_idx.unwrap();
            owner.handle_fullscreen_boundary_jump(
                &driver.ctx,
                from,
                false,
                "test_spread_slideshow_home",
            );
        })
        .expect("detached root");
        collection_order_observe(&mut app, &mut driver, true, &a);
        collection_order_slideshow_tick(&mut app, &mut driver, true);
        collection_order_observe(&mut app, &mut driver, true, &c);
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_passive_reopen_without_bundle() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, b, _] = collection_order_fixture(&mut app, &mut driver, &temp);
        collection_order_open(&mut app, &mut driver, true, 0, &a);
        let window_id = app.active_detached_window_id().expect("detached window");
        let viewport_id = App::detached_image_window_viewport_id(window_id);
        let placement = app.active_detached_viewer_current_placement();
        assert!(app.park_and_close_current_active_detached_viewer(&driver.ctx));
        let snapshot = app
            .detached_image_windows
            .iter()
            .find(|window| window.id == window_id)
            .expect("parked still snapshot");
        assert_eq!(snapshot.title, "2.png - mimageviewer");
        assert_eq!(snapshot.location_display, "2.png");
        assert!(snapshot.reopen_collection_root.is_some());
        assert!(snapshot.reopen_descriptor.is_none(), "no physical fallback");
        let (old_context, residence) = app.locate_window_context(window_id).expect("parked bundle");
        assert_eq!(residence, ContextResidence::AtRest);
        app.retire_context(
            old_context,
            "test_force_absent_collection_root_bundle",
            |_| (),
        )
        .expect("retire parked bundle");
        assert!(app.locate_window_context(window_id).is_none());
        assert!(matches!(
            app.right_drag_viewer_identity_for_window_id(window_id),
            Some(DetachedRightDragViewerIdentity::ReopenCollectionRoot { .. })
        ));
        assert!(app.activate_detached_image_window_snapshot(&driver.ctx, window_id));
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        assert_eq!(
            App::detached_image_window_viewport_id(window_id),
            viewport_id
        );
        assert_eq!(app.active_detached_viewer_current_placement(), placement);
        collection_order_observe(&mut app, &mut driver, true, &a);
        collection_order_page_turn(&mut app, &mut driver, true, true);
        collection_order_observe(&mut app, &mut driver, true, &b);
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_removed_source_reopen_current_behavior() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, _, _] = collection_order_fixture(&mut app, &mut driver, &temp);
        collection_order_open(&mut app, &mut driver, true, 0, &a);
        let window_id = app.active_detached_window_id().unwrap();
        assert!(app.park_and_close_current_active_detached_viewer(&driver.ctx));
        let (old_context, ContextResidence::AtRest) = app.locate_window_context(window_id).unwrap()
        else {
            panic!("parked still owns an AtRest bundle");
        };
        app.retire_context(old_context, "test_removed_source_reopen", |_| ())
            .unwrap();
        std::fs::remove_file(&a).unwrap();

        // §1.269: both physical and collection reopen currently commit before async decode.
        assert!(app.activate_detached_image_window_snapshot(&driver.ctx, window_id));
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        assert!(
            !app.detached_image_windows
                .iter()
                .any(|window| window.id == window_id)
        );
        app.with_window_viewer_context(window_id, |owner| {
            assert_eq!(
                owner.navigation_scope,
                ViewerNavigationScope::CollectionRoot
            );
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert_eq!(owner.items[0], GridItem::Image(a.clone()));
            assert!(owner.folder_pane_open_pending.is_none());
        })
        .expect("reopened window has one complete owner");
        wait_until(
            "removed-source decode terminal",
            std::time::Duration::from_secs(10),
            || {
                driver.root(&mut app);
                app.with_active_viewer_context(|owner| {
                    owner.fs_pending.is_empty() && owner.fs_upload_backlog.is_empty()
                })
                .unwrap_or(false)
            },
        );
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        app.with_active_viewer_context(|owner| {
            assert_eq!(owner.fullscreen_idx, Some(0));
            assert!(
                matches!(owner.fs_cache.get(&0), Some(FsCacheEntry::Failed)),
                "missing source terminates as a failed image in the committed owner"
            );
        })
        .unwrap();
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_detached_edit_delete_and_reopen() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, _b, c] = collection_order_fixture(&mut app, &mut driver, &temp);
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .and_then(|session| session.prepared())
            .expect("root prepared");
        let collection_id = prepared.collection_id;
        let revision = prepared.collection_revision;
        let removed_entry = prepared.entries[1].entry_id;
        let client = app.collection_store_client_for_read().unwrap().unwrap();
        collection_order_open(&mut app, &mut driver, true, 0, &a);
        let window_id = app.active_detached_window_id().unwrap();
        let placement = app.active_detached_viewer_current_placement();
        let removed = client
            .remove_entries(collection_id, revision, vec![removed_entry])
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        wait_until(
            "detached collection edit watch",
            std::time::Duration::from_secs(10),
            || {
                driver.root(&mut app);
                app.with_active_viewer_context(|owner| {
                    let session = owner.top_level_grid_view.collection_session().unwrap();
                    session.wanted_revision >= removed.revision()
                        && owner.fullscreen_idx == Some(0)
                        && owner.items.len() == 3
                })
                .unwrap_or(false)
            },
        );
        collection_order_page_turn(&mut app, &mut driver, true, true);
        collection_order_observe(&mut app, &mut driver, true, &c);
        client
            .delete_collection(collection_id, removed.revision())
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        wait_until(
            "detached collection delete watch",
            std::time::Duration::from_secs(10),
            || {
                driver.root(&mut app);
                app.with_active_viewer_context(|owner| {
                    matches!(
                        owner
                            .top_level_grid_view
                            .collection_session()
                            .map(|session| &session.load),
                        Some(super::top_level_grid_view::CollectionGridLoadState::Deleted { .. })
                    ) && owner.fullscreen_idx.is_some()
                })
                .unwrap_or(false)
            },
        );
        assert_eq!(
            collection_order_current_path(&mut app, true).as_deref(),
            Some(c.as_path())
        );
        assert!(app.park_and_close_current_active_detached_viewer(&driver.ctx));
        let parked = app
            .detached_image_windows
            .iter()
            .find(|window| window.id == window_id)
            .unwrap();
        assert!(parked.reopen_collection_root.is_some());
        assert!(super::detached_window_references_removed(
            parked,
            None,
            &|key| key == crate::adjustment_db::normalize_path(&c),
        ));
        assert!(!super::detached_window_references_removed(
            parked,
            None,
            &|key| key == collection_id.as_uuid().to_string(),
        ));
        let (old_context, _) = app.locate_window_context(window_id).unwrap();
        app.retire_context(old_context, "test_deleted_collection_reopen", |_| ())
            .unwrap();
        assert!(app.activate_detached_image_window_snapshot(&driver.ctx, window_id));
        assert_eq!(app.active_detached_viewer_current_placement(), placement);
        collection_order_observe(&mut app, &mut driver, true, &c);
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_f12_modes() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = false;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, b, _] = collection_order_fixture(&mut app, &mut driver, &temp);
        collection_order_open(&mut app, &mut driver, false, 0, &a);
        app.toggle_detached_viewer_mode();
        assert!(
            app.settings.detached_viewer_enabled,
            "F12 is enabled in full mode"
        );
        assert!(matches!(
            app.top_level_grid_view.surface(),
            super::top_level_grid_view::TopLevelGridSurface::Collection(_)
        ));
        collection_order_page_turn(&mut app, &mut driver, false, true);
        collection_order_observe(&mut app, &mut driver, false, &b);

        // In always-new mode the same operation is intentionally disabled for still images.
        app.settings.detached_viewer_open_images_in_window = true;
        let before = app.settings.detached_viewer_enabled;
        app.toggle_detached_viewer_mode();
        assert_eq!(app.settings.detached_viewer_enabled, before);
        assert!(matches!(
            app.top_level_grid_view.surface(),
            super::top_level_grid_view::TopLevelGridSurface::Collection(_)
        ));
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_detached_bs_and_esc() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, _, _] = collection_order_fixture(&mut app, &mut driver, &temp);
        collection_order_open(&mut app, &mut driver, true, 0, &a);
        app.with_active_viewer_context(|owner| {
            let from = owner.fullscreen_idx.unwrap();
            owner.handle_fs_navigation(
                &driver.ctx,
                false,
                true,
                None,
                None,
                None,
                crate::ui_fullscreen::FsPageNav::None,
                None,
                from,
            );
            assert!(owner.fullscreen_idx.is_none(), "BS closes the leaf");
            assert!(matches!(
                owner.top_level_grid_view.surface(),
                super::top_level_grid_view::TopLevelGridSurface::Collection(_)
            ));
        })
        .expect("detached owner");
        assert!(matches!(
            app.top_level_grid_view.surface(),
            super::top_level_grid_view::TopLevelGridSurface::Collection(_)
        ));

        collection_order_open(&mut app, &mut driver, true, 0, &a);
        let closed_id = app.active_detached_window_id().unwrap();
        app.with_active_viewer_context(|owner| {
            let from = owner.fullscreen_idx.unwrap();
            owner.handle_fs_navigation(
                &driver.ctx,
                true,
                false,
                None,
                None,
                None,
                crate::ui_fullscreen::FsPageNav::None,
                None,
                from,
            );
        })
        .expect("detached owner");
        driver.root(&mut app);
        assert_ne!(app.active_detached_window_id(), Some(closed_id));
        assert!(matches!(
            app.top_level_grid_view.surface(),
            super::top_level_grid_view::TopLevelGridSurface::Collection(_)
        ));
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_sibling_watch_owners() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, b, _c] = collection_order_fixture(&mut app, &mut driver, &temp);
        let prepared = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap();
        let collection_id = prepared.collection_id;
        let revision = prepared.collection_revision;
        let removed_entry = prepared.entries[2].entry_id;
        let client = app.collection_store_client_for_read().unwrap().unwrap();
        collection_order_open(&mut app, &mut driver, true, 0, &a);
        let first_id = app.active_detached_window_id().unwrap();
        let first_placement = app.active_detached_viewer_current_placement();
        collection_order_open(&mut app, &mut driver, true, 1, &b);
        let second_id = app.active_detached_window_id().unwrap();
        assert_ne!(first_id, second_id);
        let first_context = app.locate_window_context(first_id).unwrap().0;
        let before = app
            .with_viewer_context(first_context, |owner| {
                owner
                    .top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .wanted_revision
            })
            .unwrap();
        let removed = client
            .remove_entries(collection_id, revision, vec![removed_entry])
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        wait_until(
            "active sibling watch",
            std::time::Duration::from_secs(10),
            || {
                driver.root(&mut app);
                app.with_active_viewer_context(|owner| {
                    owner
                        .top_level_grid_view
                        .collection_session()
                        .unwrap()
                        .wanted_revision
                        >= removed.revision()
                })
                .unwrap_or(false)
            },
        );
        assert_eq!(
            app.with_viewer_context(first_context, |owner| {
                owner
                    .top_level_grid_view
                    .collection_session()
                    .unwrap()
                    .wanted_revision
            })
            .unwrap(),
            before,
            "active polling must not drain the parked sibling watch"
        );
        assert!(app.activate_detached_image_window_snapshot(&driver.ctx, first_id));
        assert_eq!(app.active_detached_window_id(), Some(first_id));
        assert_eq!(
            app.active_detached_viewer_current_placement(),
            first_placement
        );
        collection_order_observe(&mut app, &mut driver, true, &a);
        wait_until(
            "resumed sibling watch",
            std::time::Duration::from_secs(10),
            || {
                driver.root(&mut app);
                app.with_active_viewer_context(|owner| {
                    owner
                        .top_level_grid_view
                        .collection_session()
                        .unwrap()
                        .wanted_revision
                        >= removed.revision()
                })
                .unwrap_or(false)
            },
        );
        assert!(
            app.detached_image_windows
                .iter()
                .any(|window| window.id == second_id)
        );
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_async_sibling_result_is_owner_scoped() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, _b, c] = collection_order_fixture(&mut app, &mut driver, &temp);
        collection_order_open(&mut app, &mut driver, true, 0, &a);
        let first_id = app.active_detached_window_id().unwrap();
        collection_order_page_turn(&mut app, &mut driver, true, true);
        wait_until(
            "first window async snapshot",
            std::time::Duration::from_secs(5),
            || {
                app.with_active_viewer_context(|owner| {
                    if matches!(
                        owner.top_level_grid_view.collection_navigation_pending_for_test(),
                        Some(super::collection_navigation::CollectionNavigationPending::Snapshot { .. })
                    ) {
                        return true;
                    }
                    if matches!(
                        owner.top_level_grid_view.collection_navigation_pending_for_test(),
                        Some(super::collection_navigation::CollectionNavigationPending::RequestNeeded { .. })
                    ) {
                        owner.poll_collection_navigation(&driver.ctx);
                    }
                    matches!(
                        owner.top_level_grid_view.collection_navigation_pending_for_test(),
                        Some(super::collection_navigation::CollectionNavigationPending::Snapshot { .. })
                    )
                })
                .unwrap_or(false)
            },
        );
        collection_order_open(&mut app, &mut driver, true, 2, &c);
        let second_id = app.active_detached_window_id().unwrap();
        assert_ne!(first_id, second_id);
        for _ in 0..4 {
            driver.root(&mut app);
        }
        let first_context = app
            .locate_window_context(first_id)
            .expect("parked first owner")
            .0;
        assert!(
            app.with_viewer_context(first_context, |owner| {
                owner
                    .top_level_grid_view
                    .collection_navigation_pending_for_test()
                    .is_none()
            })
            .unwrap(),
            "parking gives the first window's async request a terminal cancellation"
        );
        assert_eq!(
            collection_order_current_path(&mut app, true).as_deref(),
            Some(c.as_path()),
            "the first window's async result must not land in the second"
        );
        assert!(app.activate_detached_image_window_snapshot(&driver.ctx, first_id));
        assert_eq!(app.active_detached_window_id(), Some(first_id));
        collection_order_observe(&mut app, &mut driver, true, &a);
        assert!(
            app.detached_image_windows
                .iter()
                .any(|window| window.id == second_id)
        );
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_ctrl_outer_navigation() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.auto_fullscreen_image_folders = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [a, _, _] = collection_order_fixture(&mut app, &mut driver, &temp);
        let (_, first_page) =
            collection_order_add_folder(&mut app, &mut driver, &temp, "outer-first", 3);
        let (_, second_page) =
            collection_order_add_folder(&mut app, &mut driver, &temp, "outer-second", 4);
        collection_order_open(&mut app, &mut driver, true, 0, &a);
        let window_id = app.active_detached_window_id().unwrap();
        app.with_active_viewer_context(|owner| {
            owner.handle_fullscreen_ctrl_nav_context(&driver.ctx, 0, true, false);
        })
        .unwrap();
        collection_order_observe(&mut app, &mut driver, true, &first_page);
        app.with_active_viewer_context(|owner| {
            let from = owner.fullscreen_idx.unwrap();
            owner.handle_fullscreen_ctrl_nav_context(&driver.ctx, from, true, false);
        })
        .unwrap();
        collection_order_observe(&mut app, &mut driver, true, &second_page);
        app.with_active_viewer_context(|owner| {
            let from = owner.fullscreen_idx.unwrap();
            owner.handle_fullscreen_ctrl_nav_context(&driver.ctx, from, false, false);
        })
        .unwrap();
        collection_order_observe(&mut app, &mut driver, true, &first_page);
        assert_eq!(app.active_detached_window_id(), Some(window_id));
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_slideshow_next_folder() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.auto_fullscreen_image_folders = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [_, _, c] = collection_order_fixture(&mut app, &mut driver, &temp);
        let (folder, page) = collection_order_add_folder(&mut app, &mut driver, &temp, "collection-registered-book", 3);
        collection_order_open(&mut app, &mut driver, true, 2, &c);
        app.with_active_viewer_context(|owner| {
            owner.settings.slideshow_end_action =
                crate::settings::SlideshowEndAction::NextFolder;
        })
        .unwrap();
        collection_order_slideshow_tick(&mut app, &mut driver, true);
        wait_until("detached NextFolder child landing", std::time::Duration::from_secs(10), || {
            driver.root(&mut app);
            app.with_active_viewer_context(|owner| {
                owner.fullscreen_idx.and_then(|idx| owner.items.get(idx))
                    == Some(&GridItem::Image(page.clone()))
                    && matches!(owner.top_level_grid_view.collection_session().map(|session| &session.position),
                        Some(super::top_level_grid_view::CollectionGridPosition::PhysicalSource { .. }))
            })
            .unwrap_or(false)
        });
        assert!(folder.is_dir());
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_collection_root_detached_folder_child_restore() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.auto_fullscreen_image_folders = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let _ = collection_order_fixture(&mut app, &mut driver, &temp);
        let (folder, page) = collection_order_add_folder(
            &mut app,
            &mut driver,
            &temp,
            "collection-registered-book",
            3,
        );
        let collection_id = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .identity
            .collection_id;
        let main_items = app.items.clone();
        app.selected = Some(3);
        driver.focus(egui::ViewportId::ROOT);
        driver.root_with_events(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        wait_until(
            "detached folder child open",
            std::time::Duration::from_secs(10),
            || {
                driver.root(&mut app);
                app.with_active_viewer_context(|owner| {
                    owner.fullscreen_idx.and_then(|idx| owner.items.get(idx))
                        == Some(&GridItem::Image(page.clone()))
                        && matches!(
                            owner.top_level_grid_view.return_to(),
                            Some(super::top_level_grid_view::TopLevelGridRestore::Collection(
                                _
                            ))
                        )
                })
                .unwrap_or(false)
            },
        );
        let window_id = app.active_detached_window_id().unwrap();
        app.with_active_viewer_context(|owner| {
            assert!(
                owner
                    .current_folder
                    .as_deref()
                    .is_some_and(|path| crate::folder_tree::path_eq(path, &folder))
            );
            let restore = match owner
                .top_level_grid_view
                .return_to()
                .expect("collection return")
            {
                super::top_level_grid_view::TopLevelGridRestore::Collection(restore) => {
                    restore.clone()
                }
                other => panic!("expected collection restore, got {other:?}"),
            };
            owner.close_fullscreen();
            owner.open_collection_grid(collection_id, Some(restore));
        })
        .unwrap();
        wait_until(
            "detached child restored root",
            std::time::Duration::from_secs(10),
            || {
                app.with_active_viewer_context(|owner| {
                    owner.poll_collection_grid(&driver.ctx);
                    owner.poll_sidecar_restore(&driver.ctx);
                    owner.items == main_items
                        && owner.sidecar_restore.is_none()
                        && matches!(
                            owner
                                .top_level_grid_view
                                .collection_session()
                                .map(|session| &session.position),
                            Some(super::top_level_grid_view::CollectionGridPosition::Root)
                        )
                })
                .unwrap_or(false)
            },
        );
        assert_eq!(app.active_detached_window_id(), Some(window_id));
        assert_eq!(app.items, main_items);
    })
    .join()
    .expect("scenario thread");
}

#[test]
fn multiwindow_scenario_noncollection_image_controls_remain_physical() {
    use super::top_level_grid_view::{TopLevelGridSurface, TopLevelSearchView};
    for surface in [
        TopLevelGridSurface::Search(TopLevelSearchView::Global),
        TopLevelGridSurface::Rating { stars: 5 },
        TopLevelGridSurface::ReadingHistory(ReadingHistoryRootRestore::unavailable()),
    ] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        app.settings.detached_viewer_open_images_in_window = true;
        let folder = app.tmp.path().join("physical-control");
        std::fs::create_dir(&folder).unwrap();
        let image = folder.join("page.png");
        save_portrait(&image, [40, 70, 100]);
        app.top_level_grid_view.begin(surface.clone(), None);
        app.items = vec![GridItem::Image(image.clone())];
        app.image_metas = vec![None];
        app.visible_indices = vec![0];
        app.selected = Some(0);
        app.items_are_global_search_view = matches!(surface, TopLevelGridSurface::Search(_));
        app.items_are_rating_view = matches!(surface, TopLevelGridSurface::Rating { .. });
        app.items_are_reading_history_view =
            matches!(surface, TopLevelGridSurface::ReadingHistory(_));
        assert!(matches!(
            app.detached_grid_item_open_plan(0, false),
            DetachedBuild::Built(DetachedGridItemOpenPlan::Descriptor {
                descriptor: ViewerContextDescriptor::Image { .. },
                collection_restore: None,
            })
        ));
        assert!(app.open_grid_container_in_detached_book_context(&ctx, 0));
        app.with_active_viewer_context(|owner| {
            assert_eq!(
                owner.navigation_scope,
                ViewerNavigationScope::DetachedPhysical
            );
            assert!(owner.folder_pane_open_pending.is_some());
            assert!(owner.top_level_grid_view.collection_session().is_none());
        })
        .expect("physical image owner");
    }
}

#[test]
fn multiwindow_scenario_collection_parked_live_eof_owner_poll() {
    use crate::collection_store::{
        CollectionRegistration, CollectionResolvedKind, CollectionStoreRuntime,
    };
    for is_audio in [false, true] {
        let mut app = setup_app_for_test();
        let ctx = egui::Context::default();
        let temp = app.tmp.path().to_path_buf();
        let first = temp.join(if is_audio { "first.flac" } else { "first.mp4" });
        let second = temp.join(if is_audio {
            "second.flac"
        } else {
            "second.mp4"
        });
        std::fs::write(&first, b"fixture").unwrap();
        std::fs::write(&second, b"fixture").unwrap();
        let runtime = CollectionStoreRuntime::start_at(temp.join("media-collection.db"))
            .expect("collection actor");
        let client = runtime.client();
        app.install_collection_runtime(runtime);
        wait_until(
            "media collection actor ready",
            std::time::Duration::from_secs(5),
            || {
                app.poll_collection_ui(&ctx);
                matches!(app.collection_store_client_for_read(), Ok(Some(_)))
            },
        );
        let created = client
            .create_collection("Media EOF".into())
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        let kind = if is_audio {
            CollectionResolvedKind::Audio
        } else {
            CollectionResolvedKind::Video
        };
        let registrations = [&first, &second]
            .map(|path| CollectionRegistration::from_trusted_path(path, kind).unwrap())
            .to_vec();
        client
            .add_batch(created.collection_id(), created.revision(), registrations)
            .unwrap()
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
            .unwrap();
        app.open_collection_grid_from_navigation(created.collection_id());
        wait_until(
            "media collection root",
            std::time::Duration::from_secs(10),
            || {
                app.poll_collection_ui(&ctx);
                app.poll_collection_grid(&ctx);
                app.poll_sidecar_restore(&ctx);
                app.items.len() == 2 && app.sidecar_restore.is_none()
            },
        );
        let grid = app.top_level_grid_view.clone();
        let items = app.items.clone();
        let metas = app.image_metas.clone();
        let page_identity_index =
            Arc::new(super::file_type_resume::PreparedPageIdentityIndex::prepare(
                &items,
                None,
                app.settings.file_type_visibility.clone(),
            ));
        let window_id = if is_audio { 711 } else { 710 };
        let source = first.clone();
        app.push_window_context_for_test(&ctx, window_id, move |owner| {
            owner.top_level_grid_view = grid;
            owner.install_prepared_aggregate_items(
                crate::app::book_materialization::ProjectionRecipe::ExtractedResult(
                    crate::app::book_materialization::ExtractedSurface::Collection,
                ),
                items,
                metas,
                page_identity_index,
            );
            owner
                .top_level_grid_view
                .collection_session_mut()
                .unwrap()
                .installed_items_generation = Some(owner.items_generation);
            owner.fullscreen_idx = Some(0);
            owner.viewer_presentation = ViewerPresentation::DetachedWindow;
            owner.video_continuous_mode = crate::video::VideoContinuousMode::Continuous;
            let player = crate::video::VideoPlayer::disconnected_for_test(source, 3.0);
            // The EOF request must own the player's actual transport generation.
            owner.video_continuous_last_eof = Some((0, player.current_seek_serial()));
            owner.fs_cache.insert(
                0,
                FsCacheEntry::Video {
                    player: Box::new(player),
                    load_seq: 0,
                },
            );
            owner.set_detached_window_binding_for_test(Some(window_id));
        });
        app.transition_detached_window_state(
            window_id,
            DetachedWindowState::ParkedLive,
            "test_eof",
        );
        assert!(
            app.with_window_viewer_context(window_id, |owner| {
                let (_, seek_serial) = owner.video_continuous_last_eof.unwrap();
                if is_audio {
                    owner.start_collection_music_eof_navigation(&ctx, 0, seek_serial)
                } else {
                    owner.start_collection_video_eof_navigation(&ctx, 0, seek_serial)
                }
            })
            .unwrap()
        );
        assert!(
            app.with_window_viewer_context(window_id, |owner| {
                matches!(
                    owner
                        .top_level_grid_view
                        .collection_navigation_pending_for_test(),
                    Some(
                        super::collection_navigation::CollectionNavigationPending::Snapshot { .. }
                    )
                )
            })
            .unwrap()
        );
        wait_until(
            "ParkedLive EOF landing",
            std::time::Duration::from_secs(10),
            || {
                app.poll_parked_live_detached_windows(&ctx);
                app.with_window_viewer_context(window_id, |owner| {
                    owner.fullscreen_idx == Some(1)
                        && match owner.items.get(1) {
                            Some(GridItem::Audio(path)) if is_audio => {
                                crate::folder_tree::path_eq(path, &second)
                            }
                            Some(GridItem::Video(path)) if !is_audio => {
                                crate::folder_tree::path_eq(path, &second)
                            }
                            _ => false,
                        }
                })
                .unwrap_or(false)
            },
        );
        assert_eq!(app.fullscreen_idx, None, "main must not consume parked EOF");
    }
}

#[test]
fn multiwindow_scenario_collection_root_stale_grid_open_is_terminal() {
    std::thread::spawn(|| {
        let mut app = setup_app_for_test();
        // This scenario starts with an already-open viewer/list, not app startup.
        app.initialized = true;
        let mut driver = ScenarioDriver::new();
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_open_images_in_window = true;
        driver.root(&mut app);
        let temp = app.tmp.path().to_path_buf();
        let [first, _, _] = collection_order_fixture(&mut app, &mut driver, &temp);
        let main_items = app.items.clone();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .installed_items_generation = None;
        assert!(matches!(
            app.detached_grid_item_open_plan(0, false),
            DetachedBuild::Built(DetachedGridItemOpenPlan::CollectionRootUnavailable)
        ));
        assert!(app.open_grid_container_in_detached_book_context(&driver.ctx, 0));
        assert_eq!(app.items, main_items);
        assert!(app.active_detached_window_id().is_none());

        let entry = app
            .top_level_grid_view
            .collection_session()
            .unwrap()
            .prepared()
            .unwrap()
            .entries[0]
            .clone();
        app.top_level_grid_view
            .collection_session_mut()
            .unwrap()
            .position = super::top_level_grid_view::CollectionGridPosition::PhysicalSource {
            entry_id: entry.entry_id,
            source_key: entry.source_key,
            path: first.parent().unwrap().to_path_buf(),
        };
        assert!(matches!(
            app.detached_grid_item_open_plan(0, false),
            DetachedBuild::Built(DetachedGridItemOpenPlan::Descriptor { .. })
        ));
    })
    .join()
    .expect("scenario thread");
}

fn independent_depth_dialog_scenario(export: bool, running_close: bool) {
    std::thread::spawn(move || {
        let _input = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        app.initialized = true;
        app.indexer_init.mark_unavailable_if_not_ready();
        // Main is the embedded viewer beside an independent child, not a linked
        // F12 viewer competing for the active session's child viewport identity.
        let viewer = super::depth_main_window_tests::RootDepthViewer::new(&mut app);
        let ctx = viewer.ctx.clone();
        app.set_fs_exclusive_view(
            crate::fs_exclusive_view::FsExclusiveView::None,
            "independent_owner_fixture",
        );
        let child =
            app.build_active_context_for_test(Some(88_980), DetachedSource::Image, |owner| {
                super::depth_view_tests::install_pages(owner, &ctx);
                crate::app::source_texture_test_support::seed(owner, &ctx, 0);
                owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                owner.detached_viewer_independent_active = true;
                owner.native_video_in_window_active = false;
            });
        app.with_viewer_context(child, |owner| {
            owner.mark_active_detached_viewport_rendered(&ctx);
            if export {
                super::depth_view_tests::install_ready_depth_for_export(owner);
                viewer.ready(owner);
                super::depth_view_tests::record_ready_display(owner, &ctx);
                owner.open_depth_export(&ctx, 0);
                assert!(owner.depth_export_dialog_open());
            } else {
                owner
                    .depth_setup
                    .set_status_for_test(crate::addon::AddonStatus::Missing);
                owner.toggle_depth_parallax(&ctx, 0);
                assert!(owner.depth_setup.dialog_open_for_test());
            }
        })
        .unwrap();
        let viewport = App::detached_image_window_viewport_id(88_980);
        let mut driver = ScenarioDriver::with_ctx(ctx.clone());
        driver.focus(viewport);
        let title = if export {
            "3D 写真の書き出し"
        } else {
            "3D 写真の追加モデル"
        };
        // Match run_depth_dialog_owner_case: egui's first Area/Window pass only
        // sizes the newly shown window and intentionally emits no visible title.
        // Check lifetime on those setup passes too, then require unique placement
        // on several settled passes rather than treating sizing as missing UI.
        for pass in 0..7 {
            let frame = driver.root(&mut app);
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.viewer_presentation, ViewerPresentation::MainWindow);
            assert!(app.fullscreen_embedded_still_active());
            app.with_viewer_context(child, |owner| {
                assert_eq!(owner.fullscreen_idx, Some(0));
                assert_eq!(
                    owner.viewer_presentation,
                    ViewerPresentation::DetachedWindow
                );
            })
            .unwrap();
            if pass < 4 {
                continue;
            }
            let surfaces: Vec<_> = frame
                .labels
                .iter()
                .filter(|(_, labels)| labels.iter().any(|s| s == title))
                .map(|(id, _)| *id)
                .collect();
            assert_eq!(
                surfaces,
                vec![viewport],
                "independent owner only: {:?}",
                frame.labels
            );
        }
        let draws_in_main = if export {
            app.depth_export_dialog_in_mounted_viewer()
        } else {
            app.depth_addon_dialog_in_mounted_viewer()
        };
        assert!(!draws_in_main);
        if running_close {
            app.depth_setup.set_dialog_running_for_test();
            assert!(!app.depth_setup.modal_open());
            assert!(!app.document_open_modal_admission_blocked());
            app.close_fullscreen(); // Main is now a grid; independent owner remains live.
            assert_eq!(
                app.accept_active_detached_window_close(&ctx, 88_980, "addon_running_close")
                    .map(|(accepted, _)| accepted),
                Some(true)
            );
            for _ in 0..2 {
                driver.root(&mut app);
            }
            let frame = driver.root(&mut app);
            let surfaces: Vec<_> = frame
                .labels
                .iter()
                .filter(|(_, labels)| labels.iter().any(|s| s == title))
                .map(|(id, _)| *id)
                .collect();
            assert_eq!(surfaces, vec![egui::ViewportId::ROOT]);
            assert!(!app.common_modal_dialog_open());
        }
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}

#[test]
fn multiwindow_depth_independent_addon_dialog_is_drawn_only_in_owner_live_pass() {
    independent_depth_dialog_scenario(false, false);
}
#[test]
fn multiwindow_depth_independent_export_dialog_is_drawn_only_in_owner_live_pass() {
    independent_depth_dialog_scenario(true, false);
}

#[test]
fn mangajanai_dialog_owner_surface_and_sibling_remain_independent() {
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        app.initialized = true;
        app.indexer_init.mark_unavailable_if_not_ready();
        // Main stays embedded; only the independent child owns the active session slot.
        let viewer = super::depth_main_window_tests::RootDepthViewer::new(&mut app);
        let ctx = viewer.ctx.clone();
        app.set_fs_exclusive_view(
            crate::fs_exclusive_view::FsExclusiveView::None,
            "manga_fixture",
        );
        let child =
            app.build_active_context_for_test(Some(88_990), DetachedSource::Image, |owner| {
                super::depth_view_tests::install_pages(owner, &ctx);
                super::source_texture_test_support::seed(owner, &ctx, 0);
                owner.viewer_presentation = ViewerPresentation::DetachedWindow;
                owner.detached_viewer_independent_active = true;
                owner.native_video_in_window_active = false;
            });
        app.mangajanai_addon
            .set_state_for_test(crate::mangajanai_addon::InstallationState::Missing);
        let main_params = app.effective_params(0).clone();
        let main_generation = app.items_generation;
        app.with_viewer_context(child, |owner| {
            owner.mark_active_detached_viewport_rendered(&ctx);
            owner.settings.ai_feature_mode = crate::settings::AiFeatureMode::HighQuality;
            let value = crate::ai::upscale_selection::MangaOverlay::parse("mono:auto");
            assert!(!owner.admit_manga_overlay(&ctx, value));
            owner.mangajanai_setup.confirm_for_test();
            assert!(owner.mangajanai_addon_dialog_in_mounted_viewer());
            assert!(!owner.mangajanai_addon_dialog_on_main());
            assert!(owner.depth_independent_modal_owned_by(child));
        })
        .unwrap();
        assert!(!app.mangajanai_addon_dialog_in_mounted_viewer());
        assert!(!app.depth_independent_modal_owned_by(app.edit_request_owner_context()));
        let mut driver = ScenarioDriver::with_ctx(ctx.clone());
        let assert_embedded_main = |app: &App| {
            assert_eq!(app.fullscreen_idx, Some(0));
            assert_eq!(app.viewer_presentation, ViewerPresentation::MainWindow);
            assert!(app.fullscreen_embedded_still_active());
        };
        driver.focus(App::detached_image_window_viewport_id(88_990));
        for pass in 0..7 {
            let frame = driver.root(&mut app);
            assert_embedded_main(&app);
            app.with_viewer_context(child, |owner| {
                assert_eq!(owner.fullscreen_idx, Some(0));
                assert_eq!(
                    owner.viewer_presentation,
                    ViewerPresentation::DetachedWindow
                );
            })
            .unwrap();
            if pass >= 4 {
                let surfaces: Vec<_> = frame
                    .labels
                    .iter()
                    .filter(|(_, labels)| {
                        labels
                            .iter()
                            .any(|s| s == crate::ui_dialogs::mangajanai_addon::DIALOG_TITLE)
                    })
                    .map(|(id, _)| *id)
                    .collect();
                assert_eq!(
                    surfaces,
                    vec![App::detached_image_window_viewport_id(88_990)]
                );
            }
        }
        assert_eq!(app.items_generation, main_generation);
        assert_eq!(app.effective_params(0), &main_params);
        assert_eq!(
            app.accept_active_detached_window_close(&ctx, 88_990, "manga_modal_close")
                .map(|(accepted, _)| accepted),
            Some(false)
        );
        app.mangajanai_setup.close_for_test();
        assert_eq!(app.mangajanai_setup.dialog_owner_context(), None);
        assert!(!app.document_open_modal_admission_blocked());
        let main = app.edit_request_owner_context();
        app.request_mangajanai_setup(&ctx, Some(main));
        app.mangajanai_setup.confirm_for_test();
        assert!(app.mangajanai_addon_dialog_on_main());
        assert!(app.mangajanai_addon_dialog_in_mounted_viewer());
        app.with_viewer_context(child, |owner| {
            assert!(!owner.mangajanai_addon_dialog_in_mounted_viewer());
            assert!(!owner.depth_independent_modal_owned_by(child));
        })
        .unwrap();
        driver.focus(egui::ViewportId::ROOT);
        for _ in 0..6 {
            driver.root(&mut app);
            assert_embedded_main(&app);
        }
        let frame = driver.root(&mut app);
        assert_embedded_main(&app);
        let surfaces: Vec<_> = frame
            .labels
            .iter()
            .filter(|(_, labels)| {
                labels
                    .iter()
                    .any(|s| s == crate::ui_dialogs::mangajanai_addon::DIALOG_TITLE)
            })
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(surfaces, vec![egui::ViewportId::ROOT]);
        app.mangajanai_setup.close_for_test();
        assert_eq!(app.mangajanai_setup.dialog_owner_context(), None);
        crate::key_input::clear_test_frame();
    })
    .join()
    .unwrap();
}
#[test]
fn multiwindow_depth_independent_running_addon_returns_to_actual_root_after_os_close() {
    independent_depth_dialog_scenario(false, true);
}

fn depth_transition_pdf(path: &Path) {
    // Same tiny two-page, valid-xref fixture used by collection-return tests.
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [4 0 R 6 0 R] /Count 2 >>",
        "<< /Length 0 >>\nstream\nendstream",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 3 0 R >>",
        "<< /Length 0 >>\nstream\nendstream",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 100 100] /Contents 5 0 R >>",
    ];
    let mut bytes = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (index, object) in objects.iter().enumerate() {
        offsets.push(bytes.len());
        bytes.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes());
    }
    let xref = bytes.len();
    bytes.extend_from_slice(b"xref\n0 7\n0000000000 65535 f \n");
    for offset in offsets {
        bytes.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    bytes.extend_from_slice(
        format!("trailer\n<< /Size 7 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    std::fs::write(path, bytes).unwrap();
}

fn depth_accepted_transition_case(kind: &str, export: bool) {
    // Keep the path-scoped in-process PDF worker registered until App and every
    // outstanding PDF request have dropped, as in collection-return fixtures.
    let mut _pdf_backend = None;
    let mut app = setup_app_for_test();
    app.initialized = true;
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.sidecar_backup_enabled = false;
    app.settings.tag_sidecar_backup_enabled = false;
    app.settings.auto_fullscreen_image_folders = true;
    app.settings.auto_fullscreen_zip_pdf = true;
    app.settings.book_nav_resume = crate::settings::ResumeMode::FromStart;
    let ctx = egui::Context::default();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
    let nav_root = app.tmp.path().join("depth-accepted-transition");
    let current = nav_root.join("a");
    std::fs::create_dir_all(&current).unwrap();
    save_portrait(&current.join("old.png"), [90, 100, 110]);
    let target = match kind {
        "folder" => {
            let target = nav_root.join("b");
            std::fs::create_dir(&target).unwrap();
            save_portrait(&target.join("new.png"), [110, 120, 130]);
            target
        }
        "zip" => {
            let target = nav_root.join("b.zip");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&target).unwrap());
            let options: zip::write::FileOptions<'_, ()> = zip::write::FileOptions::default();
            zip.start_file("new.png", options).unwrap();
            std::io::copy(
                &mut std::fs::File::open(current.join("old.png")).unwrap(),
                &mut zip,
            )
            .unwrap();
            zip.finish().unwrap();
            target
        }
        "pdf" => {
            let target = nav_root.join("b.pdf");
            depth_transition_pdf(&target);
            target
        }
        _ => unreachable!(),
    };
    if kind == "pdf" {
        _pdf_backend = Some(crate::pdf_loader::RemotePdfTestBackend::for_path(&target));
    }
    super::depth_view_tests::install_pages(&mut app, &ctx);
    let main_generation = app.items_generation;
    let owner = app.build_active_context_for_test(Some(88_995), DetachedSource::Book, |owner| {
        super::depth_view_tests::install_pages(owner, &ctx);
        owner.current_folder = Some(current.clone());
        owner.navigation_scope = ViewerNavigationScope::DetachedPhysical;
        owner.viewer_presentation = ViewerPresentation::DetachedWindow;
        owner.detached_viewer_independent_active = true;
        if export {
            super::depth_view_tests::install_ready_depth_for_export(owner);
        }
    });
    app.depth_setup
        .set_status_for_test(crate::addon::AddonStatus::Missing);
    app.with_viewer_context(owner, |mounted| {
        mounted.mark_active_detached_viewport_rendered(&ctx);
        assert!(!mounted.active_detached_transition_outstanding());
        if export {
            super::depth_view_tests::record_ready_display(mounted, &ctx);
            assert!(mounted.capture_depth_export(&ctx, true).is_some());
        }
        let enumeration_export_capture =
            export.then(|| mounted.capture_depth_export(&ctx, true).unwrap());
        mounted.start_folder_nav(current.clone(), true, FolderNavMode::Fullscreen { landing: crate::app::FolderNavLanding::Configured });
        assert!(mounted.active_detached_transition_outstanding());
        if export {
            mounted.open_depth_export(&ctx, 0);
        } else {
            mounted.toggle_depth_parallax(&ctx, 0);
        }
        assert!(!mounted.depth_export_dialog_open());
        assert!(!mounted.depth_setup.dialog_open_for_test());
        assert_eq!(
            mounted.fs_feedback_toast.as_ref().unwrap().0,
            "読み込みが終わってから使ってください"
        );
        let mut result = None;
        wait_until(
            "accepted depth folder-nav result",
            std::time::Duration::from_secs(10),
            || {
                result = mounted.poll_folder_nav();
                result.is_some()
            },
        );
        let result = result.unwrap();
        assert_eq!(result.target.as_ref().unwrap().logical_source(), target);
        mounted.apply_folder_nav_result(&ctx, result);
        // Enumeration is a continuation of the accepted request, not a new modal.
        if kind == "zip" {
            assert!(mounted.zip_enumerate_pending.is_some());
        }
        if kind == "pdf" {
            assert!(mounted.pdf_enumerate_pending.is_some());
        }
        if kind != "folder" {
            assert!(mounted.active_detached_transition_outstanding());
            // The normal reopen path has retired the old viewer; D cannot acquire
            // a model modal from that no-image interval. Do not restore stale items.
            assert!(mounted.fullscreen_idx.is_none());
            mounted.toggle_depth_parallax(&ctx, 0);
            assert!(!mounted.depth_setup.dialog_open_for_test());
            assert!(!mounted.depth_export_dialog_open());
            if let Some(capture) = enumeration_export_capture {
                // A capture accepted from the last image can outlive its paint.
                // Exercise its actual admission owner during enumeration too.
                mounted.admit_depth_export(&ctx, capture);
                assert_eq!(
                    mounted.fs_feedback_toast.as_ref().unwrap().0,
                    "読み込みが終わってから使ってください"
                );
                assert!(!mounted.depth_export_dialog_open());
            }
            assert!(
                !mounted.document_open_modal_admission_blocked(),
                "accepted enumeration must be free to finish"
            );
        }
        let reopen_deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
                mounted.poll_zip_enumerate();
                mounted.poll_pdf_enumerate();
                mounted.poll_sidecar_restore(&ctx);
                mounted.finish_page_identity_preparation_for_test();
                // PDF's deferred reopen can transfer to the ordinary document
                // composition/read owner after enumeration. Poll that owner as
                // update_active_viewer_context does; sidecar polling alone cannot
                // adopt its projection or consume the retained fullscreen open.
                mounted.poll_book_composition_read(&ctx);
                if mounted.fullscreen_idx.is_some()
                    && mounted.zip_enumerate_pending.is_none()
                    && mounted.pdf_enumerate_pending.is_none()
                    && !mounted.sidecar_restore_active()
                {
                    mounted.mark_active_detached_viewport_rendered(&ctx);
                }
                if mounted.fullscreen_idx.is_some()
                    && mounted.current_folder.as_deref() == Some(target.as_path())
                    && !mounted.active_detached_transition_outstanding()
                    && !mounted.sidecar_restore_active()
                {
                    break;
                }
                assert!(std::time::Instant::now() < reopen_deadline,
                    "{kind}: accepted transition did not reopen: folder={:?}, idx={:?}, rows={}, pdf_pending={}, zip_pending={}, hydration={}, composition_pending={}, deferred_reopen={}, outstanding={}, feedback={:?}",
                    mounted.current_folder, mounted.fullscreen_idx, mounted.items.len(),
                    mounted.pdf_enumerate_pending.is_some(), mounted.zip_enumerate_pending.is_some(),
                    mounted.sidecar_restore_active(), mounted.book_composition.is_pending(),
                    mounted.fs_nav_after_pdf_enumerate.is_some(), mounted.active_detached_transition_outstanding(),
                    mounted.fs_feedback_toast);
                std::thread::yield_now();
        }
        assert_eq!(mounted.edit_request_owner_context(), owner);
        assert_eq!(mounted.active_detached_window_id(), Some(88_995));
        assert_eq!(
            mounted.viewer_presentation,
            ViewerPresentation::DetachedWindow
        );
        assert_eq!(mounted.fullscreen_idx, Some(0));
        assert!(!mounted.active_detached_window_is_closing());
        assert!(!mounted.depth_setup.dialog_open_for_test());
        assert!(!mounted.depth_export_dialog_open());
        // Positive control: with the continuation gone the same window can start a modal.
        mounted
            .depth_setup
            .set_status_for_test(crate::addon::AddonStatus::Missing);
        mounted.toggle_depth_parallax(&ctx, 0);
        assert!(mounted.depth_setup.confirming_for_test());
        assert_eq!(mounted.depth_setup.dialog_owner_context(), Some(owner));
    })
    .unwrap();
    assert_eq!(app.items_generation, main_generation);
    assert_eq!(app.fullscreen_idx, Some(0));
    assert_eq!(app.active_viewer_context_id(), Some(owner));
}

#[test]
fn multiwindow_depth_accepted_folder_transition_rejects_entry_and_export_then_reopens_same_context()
{
    for export in [false, true] {
        depth_accepted_transition_case("folder", export);
    }
}
#[test]
fn multiwindow_depth_accepted_zip_transition_rejects_entry_and_export_then_reopens_same_context() {
    for export in [false, true] {
        depth_accepted_transition_case("zip", export);
    }
}
#[test]
fn multiwindow_depth_accepted_pdf_transition_rejects_entry_and_export_then_reopens_same_context() {
    for export in [false, true] {
        depth_accepted_transition_case("pdf", export);
    }
}

// T1/T2: exercise the real root update and then the production tail predicate.
#[test]
fn section1165_t1_t2_root_idle_detached_output_is_not_main_cleanup() {
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        let mut app = setup_app_for_test();
        app.initialized = true;
        app.indexer_init.mark_unavailable_if_not_ready();
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        app.settings.fullscreen_keep_on_app_switch = true;
        app.settings.page_turn_animation_enabled = false;
        let mut driver = ScenarioDriver::new();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
        let path = app.tmp.path().join("section1165.png");
        save_portrait(&path, [60, 90, 120]);
        app.current_folder = Some(app.tmp.path().to_path_buf());
        app.items = vec![GridItem::Image(path)];
        app.image_metas = vec![None];
        app.thumbnails = vec![ThumbnailState::Pending];
        app.rebuild_visible_indices();
        super::source_texture_test_support::seed(&mut app, &driver.ctx, 0);
        assert!(app.prepare_detached_context_for_grid_open(&driver.ctx, 0));
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
        let window_id = app.active_detached_window_id().unwrap();
        let owner = app.locate_window_context(window_id).unwrap().0;
        driver.focus(App::detached_image_window_viewport_id(window_id));
        for _ in 0..4 {
            let (_, cleanup_decisions) = capture_root_fs_cleanup(|| driver.root(&mut app));
            assert_eq!(app.projected_viewer_context_id(), app.viewer_context_main());
            assert!(app.fullscreen_idx.is_none());
            app.with_viewer_context_ref(owner, |child| assert!(child.fullscreen_idx().is_some())).unwrap();
            assert!(matches!(app.fs_viewport_output, Some(ShownViewportOutput::Detached { window_id: id }) if id == window_id));
            assert_eq!(app.fs_viewport_output.unwrap().owner_context(&app), Some(owner));
            assert!(!cleanup_decisions.is_empty(), "real root tail must have been observed");
            assert!(cleanup_decisions.iter().all(|pending| !pending), "real root consumed an idle child cleanup request: {cleanup_decisions:?}");
        }
    }).join().unwrap();
}
