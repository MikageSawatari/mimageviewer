//! §1.927 tests use generated images and the real ROOT/child update driver.
use super::*;
use crate::app::operation_script_runtime::{
    MAIN_WINDOW_ONLY_NOTICE, ScriptEligibility, ScriptInputSurface, ScriptInvocation,
    ScriptViewerPlacement,
};
use crate::operation_script::{CompiledOperationScript, OperationScriptState, ScriptContext};

fn install_script(app: &mut App, source: &str) {
    app.settings.operation_script_enabled = true;
    app.operation_script.state =
        OperationScriptState::Ready(Box::new(CompiledOperationScript::compile(source).unwrap()));
}

fn image_app() -> (AppTestEnvForTest, ScenarioDriver) {
    let mut app = setup_app_for_test();
    app.initialized = true;
    app.indexer_init.mark_unavailable_if_not_ready();
    app.settings.fullscreen_keep_on_app_switch = true;
    app.settings.page_turn_animation_enabled = false;
    app.settings.video_in_window_mode = false;
    app.settings.grid_cols = 2;
    let driver = ScenarioDriver::new();
    crate::ui_fullscreen::install_fs_navigator_input_tracking(&driver.ctx);
    let paths = [
        app.tmp.path().join("script-first.png"),
        app.tmp.path().join("script-second.png"),
    ];
    for path in &paths {
        save_portrait(path, [60, 90, 120]);
    }
    app.current_folder = Some(app.tmp.path().to_path_buf());
    app.items = paths.into_iter().map(GridItem::Image).collect();
    app.image_metas = vec![None; 2];
    app.thumbnails = vec![ThumbnailState::Pending; 2];
    app.rebuild_visible_indices();
    app.selected = Some(0);
    app.spread_mode = crate::settings::SpreadMode::Single;
    for idx in 0..2 {
        crate::app::source_texture_test_support::seed(&mut app, &driver.ctx, idx);
    }
    (app, driver)
}

#[test]
fn script_927_multiwindow_real_grid_open_and_passive_command_resume_remain_ineligible() {
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        let (mut app, mut driver) = image_app();
        app.settings.detached_viewer_enabled = true;
        app.settings.detached_viewer_open_images_in_window = true;
        install_script(
            &mut app,
            r#"fn slots() { [#{slot:1,label:"slot",run:"entry"}] }
            fn entry(s) { #{run:["FsZoomIn"],notice:"must not run"} }"#,
        );
        let main = (
            app.items.clone(),
            app.items_generation,
            app.selected,
            app.fullscreen_idx,
        );
        assert!(app.prepare_detached_context_for_grid_open(&driver.ctx, 0));
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(0, HistoryTrigger::UserChosen);
        let first = app
            .active_detached_window_id()
            .expect("real grid open creates child");
        let owner = app.locate_window_context(first).unwrap().0;
        assert_ne!(owner, app.viewer_context_main());
        driver.focus(App::detached_image_window_viewport_id(first));
        for _ in 0..3 {
            driver.root(&mut app);
        }
        let first_before = app
            .with_active_viewer_context(|viewer| {
                assert!(viewer.detached_viewer_independent_active);
                assert_eq!(
                    viewer.script_viewer_placement(),
                    ScriptViewerPlacement::OtherDetachedOrSwitching
                );
                for surface in [ScriptInputSurface::Grid, ScriptInputSurface::Viewer] {
                    assert_eq!(
                        viewer.operation_script_eligibility(
                            &driver.ctx,
                            surface,
                            ScriptInvocation::Slot
                        ),
                        ScriptEligibility::Notify(MAIN_WINDOW_ONLY_NOTICE.into())
                    );
                }
                // The first grid open moved main's seeded cache into this
                // owner. Verify the actual park prerequisite before handoff.
                assert_eq!(viewer.fullscreen_idx, Some(0));
                assert_eq!(
                    viewer
                        .build_active_detached_image_window_snapshot(Some(&driver.ctx))
                        .map(|snapshot| snapshot.id),
                    Some(first),
                    "first generated context must be parkable before opening its sibling"
                );
                (
                    viewer.items.clone(),
                    viewer.items_generation,
                    viewer.fullscreen_idx,
                    viewer.fs_zoom,
                )
            })
            .unwrap();
        assert!(app.prepare_detached_context_for_grid_open(&driver.ctx, 1));
        app.fs_open_intent_from_grid = true.into();
        app.open_fullscreen(1, HistoryTrigger::UserChosen);
        let second = app.active_detached_window_id().unwrap();
        let second_owner = app.locate_window_context(second).unwrap().0;
        assert_ne!(first, second);
        driver.focus(App::detached_image_window_viewport_id(second));
        driver.root(&mut app);
        assert_eq!(
            app.detached_window_state(first),
            Some(DetachedWindowState::Parked)
        );
        let second_before = app
            .with_viewer_context(second_owner, |viewer| {
                // Main's seeded cache moved to the first context, so this new
                // owner has no seeded image. One ROOT frame does not promise
                // decoding has finished. Establish its park prerequisite here;
                // otherwise activation closes it through park_without_snapshot.
                assert_eq!(viewer.fullscreen_idx, Some(1));
                crate::app::source_texture_test_support::seed(viewer, &driver.ctx, 1);
                assert_eq!(
                    viewer
                        .build_active_detached_image_window_snapshot(Some(&driver.ctx))
                        .map(|snapshot| snapshot.id),
                    Some(second),
                    "second generated context must be parkable before resuming the first"
                );
                (
                    viewer.items.clone(),
                    viewer.items_generation,
                    viewer.fullscreen_idx,
                    viewer.fs_zoom,
                )
            })
            .unwrap();
        assert!(app.queue_recognized_detached_right_drag_command(
            first,
            crate::ring_shortcut::RightDragCommand::RingShortcut {
                origin: crate::assigned_route::AssignmentOrigin::Legacy(
                    crate::assigned_route::screen_for_context(
                        crate::ring_shortcut::RingShortcutContext::ImageFullscreen
                    )
                ),
                context: crate::ring_shortcut::RingShortcutContext::ImageFullscreen,
                action: crate::ring_shortcut::RingActionId::ScriptSlot1,
                direction: crate::ring_shortcut::RingDirection::Right,
                source: "script_927_passive",
            },
            "script_927_passive"
        ));
        assert!(app.commit_pending_deferred_detached_window_activation(&driver.ctx));
        assert_eq!(app.active_detached_window_id(), Some(first));
        assert_eq!(
            app.viewer_context_residence(second_owner),
            ContextResidence::AtRest,
            "activation must park the prepared sibling before executing the command"
        );
        assert_eq!(app.viewer_context_window(second_owner), Some(second));
        assert_eq!(
            app.detached_window_state(second),
            Some(DetachedWindowState::Parked)
        );
        app.feedback_toasts_for_test.clear();
        assert_eq!(
            app.with_active_viewer_context(
                |viewer| viewer.execute_pending_right_drag_command_in_mounted_context(&driver.ctx)
            ),
            Some(true)
        );
        // Runtime feedback is also republished after the pre-render finisher.
        // Publication count is not invocation count: observe command consumption
        // and verify that a second attempt produces neither execution nor feedback.
        let publications_after_command = app.feedback_toasts_for_test.len();
        assert!(
            app.feedback_toasts_for_test
                .iter()
                .any(|(text, kind)| text.contains(MAIN_WINDOW_ONLY_NOTICE)
                    && *kind == crate::feedback::FeedbackKind::Warning)
        );
        assert_eq!(
            app.with_active_viewer_context(
                |viewer| viewer.execute_pending_right_drag_command_in_mounted_context(&driver.ctx)
            ),
            Some(false),
            "queued command consumed once"
        );
        assert_eq!(
            app.feedback_toasts_for_test.len(),
            publications_after_command,
            "a consumed command cannot publish another rejection"
        );
        assert!(
            app.feedback_toasts_for_test
                .iter()
                .all(|(text, _)| text != "must not run")
        );
        driver.focus(App::detached_image_window_viewport_id(first));
        driver.root(&mut app);
        app.with_active_viewer_context(|viewer| {
            assert!(viewer.detached_viewer_independent_active);
            assert_eq!(
                viewer.script_viewer_placement(),
                ScriptViewerPlacement::OtherDetachedOrSwitching
            );
            assert_eq!(
                viewer.operation_script_eligibility(
                    &driver.ctx,
                    ScriptInputSurface::Viewer,
                    ScriptInvocation::Slot
                ),
                ScriptEligibility::Notify(MAIN_WINDOW_ONLY_NOTICE.into())
            );
            assert_eq!(
                (
                    viewer.items.clone(),
                    viewer.items_generation,
                    viewer.fullscreen_idx,
                    viewer.fs_zoom
                ),
                first_before
            );
        })
        .unwrap();
        assert_eq!(
            app.with_viewer_context(second_owner, |viewer| (
                viewer.items.clone(),
                viewer.items_generation,
                viewer.fullscreen_idx,
                viewer.fs_zoom
            ))
            .unwrap(),
            second_before
        );
        assert_eq!(
            (
                app.items.clone(),
                app.items_generation,
                app.selected,
                app.fullscreen_idx
            ),
            main
        );
    })
    .join()
    .unwrap();
}

fn slot_key() -> egui::Event {
    egui::Event::Key {
        key: egui::Key::F13,
        physical_key: Some(egui::Key::F13),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[test]
fn script_927_multiwindow_linked_slot_grid_events_and_notifications_keep_their_owners() {
    std::thread::spawn(|| {
        let _input = crate::key_input::lock_test_input();
        let (mut app, mut driver) = image_app();
        app.settings.detached_viewer_enabled = false;
        app.settings.detached_viewer_open_images_in_window = false;
        app.keymap = crate::keymap::Keymap::from_ini_str("[Global]\nScriptSlot1 = F13\n");
        app.fullscreen_idx = Some(0);
        app.viewer_presentation = ViewerPresentation::Fullscreen;
        app.toggle_detached_viewer_mode();
        let linked = app.detached_viewer_window_id().unwrap();
        let viewport = App::detached_image_window_viewport_id(linked);
        driver.focus(viewport);
        for _ in 0..3 { driver.root(&mut app); }
        assert_eq!(app.script_viewer_placement(), ScriptViewerPlacement::LinkedDetachedAtRest);
        let sibling = app.build_window_context_for_test(927_111, |viewer| {
            crate::app::seed_snapshot_context_for_test(viewer, r"C:\script-sibling", &[r"C:\script-sibling\page.jpg"]);
            viewer.fullscreen_idx = Some(0);
            viewer.fs_zoom = 3.0;
        });
        let sibling_before = app.with_viewer_context(sibling, |viewer| (viewer.items.clone(), viewer.items_generation, viewer.fullscreen_idx, viewer.fs_zoom)).unwrap();
        install_script(&mut app, r#"fn slots() { [#{slot:1,label:"slot",run:"entry"}] }
            fn entry(s) { if s.context == "grid" { #{run:["GridColumnCount5"],notice:"main list slot"} } else { #{run:["FsPixelGrid"],notice:"linked viewer slot"} } }
            fn on_event(s) { if "select" in s.events { #{run:["GridColumnCount7"],notice:"main list select"} } else { #{run:[],notice:"unexpected view event"} } }"#);
        driver.root(&mut app);
        app.fs_feedback_toast = None;
        app.feedback_toasts_for_test.clear();
        app.fs_pixel_grid_enabled = false;
        driver.child_events.borrow_mut().insert(viewport, vec![slot_key()]);
        let output = driver.root(&mut app);
        assert!(app.fs_pixel_grid_enabled, "one slot invocation toggles the pixel grid on; two would turn it off");
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "linked viewer slot");
        assert_eq!(app.fs_feedback_toast_surface, Some(ActionSurface::Viewer));
        // The owning pass draws overlays before its script tail executes.
        // Check the published state now, and the visible viewer label on the
        // following frame; ROOT must exclude it in both frames.
        assert!(output.labels.get(&egui::ViewportId::ROOT).unwrap().iter().all(|text| !text.contains("linked viewer slot")));
        assert!(app.feedback_toasts_for_test.iter().any(|(text, _)| text == "linked viewer slot"));
        let output = driver.root(&mut app);
        assert!(output.labels.get(&viewport).unwrap().iter().any(|text| text.contains("linked viewer slot")));
        assert!(output.labels.get(&egui::ViewportId::ROOT).unwrap().iter().all(|text| !text.contains("linked viewer slot")), "the next ROOT pass must also keep the viewer notice off the list");
        app.fs_feedback_toast = None;
        driver.root(&mut app);
        assert!(app.fs_feedback_toast.is_none(), "viewer slot did not change main event baseline");
        app.selected = Some(1);
        driver.focus(egui::ViewportId::ROOT);
        driver.root(&mut app);
        assert_eq!(app.settings.grid_cols, 7);
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "main list select");
        assert_eq!(app.fs_feedback_toast_surface, Some(ActionSurface::MainWindow));
        app.fs_feedback_toast = None;
        let output = driver.root_with_events(&mut app, vec![slot_key()]);
        assert_eq!(app.settings.grid_cols, 5);
        assert_eq!(app.fs_feedback_toast.as_ref().unwrap().0, "main list slot");
        assert_eq!(app.fs_feedback_toast_surface, Some(ActionSurface::MainWindow));
        assert!(output.labels.get(&egui::ViewportId::ROOT).unwrap().iter().any(|text| text.contains("main list slot")));
        assert!(output.labels.get(&viewport).unwrap().iter().all(|text| !text.contains("main list slot")));
        assert_eq!(app.with_viewer_context(sibling, |viewer| (viewer.items.clone(), viewer.items_generation, viewer.fullscreen_idx, viewer.fs_zoom)).unwrap(), sibling_before);
        assert_eq!(app.collect_operation_script_snapshot(ScriptInputSurface::Viewer).context, ScriptContext::FsImage);
    }).join().unwrap();
}
