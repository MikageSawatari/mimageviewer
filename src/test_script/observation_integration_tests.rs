//! Headless production ingress, immediate child, producer, builder and tail tests.
use super::*;
use crate::app::{App, AppTestEnvForTest, ViewerPresentation};
use crate::settings::SpreadMode;
use eframe::miv_test_script_window_witness::WindowWitnessFixture;
use std::rc::Rc;

const ROOT_HWND: u64 = 0x1234;
const CHILD_HWND: u64 = 0x5678;

fn ready_viewer(ctx: &egui::Context, mode: SpreadMode, in_window: bool) -> AppTestEnvForTest {
    crate::ui_fullscreen::install_fs_navigator_input_tracking(ctx);
    crate::ui_fullscreen::page_turn_submission_tests::install_presentation(ctx);
    let mut app = crate::ui_fullscreen::page_turn_submission_tests::ready_app(ctx, mode);
    app.main_hwnd = Some(ROOT_HWND as _);
    app.initialized = true;
    app.settings.video_in_window_mode = in_window;
    app.settings.detached_viewer_enabled = false;
    app.settings.page_turn_animation_enabled = false;
    app.settings.edit_restore_prompt_enabled = false;
    app.native_video_in_window_active = in_window;
    app.viewer_presentation = if in_window {
        ViewerPresentation::MainWindow
    } else {
        ViewerPresentation::Fullscreen
    };
    // The fake backend already owns its windows. Do not exercise native creation/focus.
    app.fs_viewport_shown = !in_window;
    app.fs_viewport_presentation = (!in_window).then_some(ViewerPresentation::Fullscreen);
    app.thumbnails = vec![crate::grid_item::ThumbnailState::Pending; app.items.len()];
    app.image_metas = vec![None; app.items.len()];
    app.selected = Some(1);
    app
}

fn install_worker() -> (RunnerBridge, mpsc::Receiver<()>) {
    let (mut bridge, rx, _) = runner_bridge(Default::default());
    let (sent, sends) = mpsc::channel();
    bridge.wake = Arc::new(move || {
        let _ = sent.send(());
    });
    let mut active = UiRuntime::new(
        rx,
        Arc::clone(&bridge.snapshot),
        Arc::clone(&bridge.interrupt),
        Arc::clone(&bridge.pointer_regions),
    );
    active.published_seq = Arc::clone(&bridge.published_seq);
    assert!(runtime().lock().unwrap().replace(active).is_none());
    (bridge, sends)
}

fn worker_action(
    bridge: &RunnerBridge,
    sends: &mpsc::Receiver<()>,
    action: KeyAction,
) -> std::thread::JoinHandle<ScriptOutcome> {
    assert!(matches!(
        bridge.action_selection().unwrap(),
        TestScriptActionSelection::LegacyImplicit
    ));
    // Use the registered worker API, its default selection and the real UI receiver.
    let bridge = bridge.clone();
    let worker = std::thread::spawn(move || {
        evaluate_source(
            &format!("run_action(\"{}\", 30000);", action.ini_name()),
            bridge,
        )
    });
    sends.recv_timeout(Duration::from_secs(30)).unwrap();
    worker
}

fn install_child(ctx: &egui::Context, backend: Rc<WindowWitnessFixture>) {
    ctx.set_embed_viewports(false);
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let child = viewport.ids.this;
        assert_ne!(child, egui::ViewportId::ROOT);
        let _scope = backend.enter(ctx, child, CHILD_HWND);
        ctx.run_ui(raw_input(child, child), |ui| {
            assert_eq!(ui.ctx().viewport_id(), child);
            assert_eq!(ui.ctx().input(|i| i.viewport().focused), Some(true));
            (viewport.viewport_ui_cb)(ui);
        })
        .drop_without_applying_deltas();
    });
}

fn raw_input(viewport: egui::ViewportId, focused: egui::ViewportId) -> egui::RawInput {
    let mut raw = egui::RawInput {
        viewport_id: viewport,
        focused: viewport == focused,
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(800.0, 600.0),
        )),
        ..Default::default()
    };
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .focused = Some(focused == egui::ViewportId::ROOT);
    raw.viewports.entry(focused).or_default().focused = Some(true);
    if viewport != egui::ViewportId::ROOT {
        raw.viewports.entry(viewport).or_default().parent = Some(egui::ViewportId::ROOT);
    }
    raw
}

fn published(bridge: &RunnerBridge) -> TestScriptSnapshot {
    bridge.latest_snapshot().unwrap()
}

/// Real head builder/UI command ingress, actual render_fullscreen_viewport (including its
/// immediate child callback), then the same builder + publish_tail used by App::ui.
fn frame(
    app: &mut App,
    ctx: &egui::Context,
    backend: &WindowWitnessFixture,
    bridge: &RunnerBridge,
    mut inspect: impl FnMut(&str, &TestScriptSnapshot),
) -> TestScriptSnapshot {
    let _scope = backend.enter(ctx, egui::ViewportId::ROOT, ROOT_HWND);
    let focused = app.test_script_display_viewport();
    ctx.run_ui(raw_input(egui::ViewportId::ROOT, focused), |ui| {
        assert!(!ui_update(ctx, app.test_script_snapshot(ctx), |_| {
            Err("observation tests send no gamepad input".to_string())
        }));
        inspect("head", &published(bridge));
        if app.fullscreen_idx.is_some() {
            app.render_fullscreen_viewport(ui);
        } else {
            app.test_script_grid_handler_for_test(ctx);
        }
        inspect("producer", &published(bridge));
        publish_tail(ctx, app.test_script_snapshot(ctx));
        inspect("tail", &published(bridge));
    })
    .drop_without_applying_deltas();
    published(bridge)
}

fn page_indices(snapshot: &TestScriptSnapshot) -> Vec<usize> {
    snapshot
        .observation
        .pages
        .iter()
        .map(|p| p.page_index)
        .collect()
}

fn proves_current(snapshot: &TestScriptSnapshot, op: u64) -> bool {
    let Some(draw) = &snapshot.observation.draw else {
        return false;
    };
    !snapshot.observation.pages.is_empty()
        && !draw.holdover
        && draw.ops_done_at_draw >= op
        && draw.pages.len() == snapshot.observation.pages.len()
        && draw
            .pages
            .iter()
            .map(|p| &p.identity)
            .collect::<std::collections::HashSet<_>>()
            == snapshot.observation.pages.iter().collect()
        && draw
            .pages
            .iter()
            .all(|p| !matches!(p.kind, DrawKind::Loading))
}

#[test]
fn test_script_mode_key_change_cannot_certify_pre_key_composition() {
    let _serial = crate::key_input::lock_test_input();
    let mut falsely_certified = Vec::new();
    for (old_mode, action, new_mode, expected) in [
        (
            SpreadMode::Ltr,
            KeyAction::FsSpreadSingle,
            SpreadMode::Single,
            vec![0],
        ),
        (
            SpreadMode::Ltr,
            KeyAction::FsSpreadLtrCover,
            SpreadMode::LtrCover,
            vec![0],
        ),
        (
            SpreadMode::LtrCover,
            KeyAction::FsSpreadLtr,
            SpreadMode::Ltr,
            vec![0, 1],
        ),
        (
            SpreadMode::Rtl,
            KeyAction::FsSpreadRtlCover,
            SpreadMode::RtlCover,
            vec![0],
        ),
        (
            SpreadMode::RtlCover,
            KeyAction::FsSpreadRtl,
            SpreadMode::Rtl,
            vec![0, 1],
        ),
    ] {
        let ctx = egui::Context::default();
        let backend = WindowWitnessFixture::new();
        let mut app = ready_viewer(&ctx, old_mode, true);
        let (bridge, sends) = install_worker();
        let _reset = ResetRuntime;
        crate::key_input::arm_test_synthetic_input(ROOT_HWND, egui::ViewportId::ROOT);
        // Settle the real composition and actual mesh submissions before the action.
        let before = frame(&mut app, &ctx, &backend, &bridge, |_, _| {});
        assert!(
            proves_current(&before, 0),
            "fixture must really draw the old mode: {old_mode:?} {before:?}"
        );
        let old_pages = page_indices(&before);
        assert_ne!(old_pages, expected);
        let worker = worker_action(&bridge, &sends, action);
        let after = frame(&mut app, &ctx, &backend, &bridge, |_, _| {});
        assert_eq!(worker.join().unwrap().kind, ScriptOutcomeKind::Success);
        assert_eq!(app.spread_mode, new_mode, "real consumer must change mode");
        assert_eq!(after.ops_done, 1);
        let drawn = after.observation.draw.as_ref().unwrap();
        assert_eq!(
            drawn
                .pages
                .iter()
                .map(|p| p.identity.page_index)
                .collect::<std::collections::BTreeSet<_>>(),
            old_pages.into_iter().collect(),
            "the product intentionally paints the pre-key composition in this pass"
        );
        if proves_current(&after, 1) {
            falsely_certified.push(action);
        }
        let next = frame(&mut app, &ctx, &backend, &bridge, |_, _| {});
        assert_eq!(page_indices(&next), expected);
        assert!(
            proves_current(&next, 1),
            "next pass must certify the new mode: {action:?} {next:?}"
        );
    }
    assert!(
        falsely_certified.is_empty(),
        "old pages falsely certified mode changes: {falsely_certified:?}"
    );
}

#[test]
fn test_script_worker_v1_actions_reach_focused_root_and_immediate_fullscreen_consumers() {
    let _serial = crate::key_input::lock_test_input();
    let actions = [
        KeyAction::GridOpenSelected,
        KeyAction::GridMoveFirst,
        KeyAction::GridMoveLast,
        KeyAction::GridPagePrev,
        KeyAction::GridPageNext,
        KeyAction::FsClose,
        KeyAction::FsBackToList,
        KeyAction::FsPagePrev,
        KeyAction::FsPageNext,
        KeyAction::FsJumpFirst,
        KeyAction::FsJumpLast,
        KeyAction::FsSpreadSingle,
        KeyAction::FsViewSpread,
        KeyAction::FsSpreadLtr,
        KeyAction::FsSpreadLtrCover,
        KeyAction::FsSpreadRtl,
        KeyAction::FsSpreadRtlCover,
        KeyAction::FsReadingDirectionToggle,
        KeyAction::FsFitModeCycle,
        KeyAction::FsZoomIn,
        KeyAction::FsZoomOut,
        KeyAction::FsRotateCw,
        KeyAction::FsRotateCcw,
    ];
    assert_eq!(actions.len(), 23);
    for in_window in [true, false] {
        for action in actions {
            let ctx = egui::Context::default();
            let backend = Rc::new(WindowWitnessFixture::new());
            install_child(&ctx, Rc::clone(&backend));
            let mut app = ready_viewer(&ctx, SpreadMode::Single, in_window);
            let is_grid = action.ini_name().starts_with("Grid");
            if is_grid {
                app.fullscreen_idx = None;
            }
            let target = app.test_script_display_viewport();
            crate::key_input::arm_test_synthetic_input(
                if target == egui::ViewportId::ROOT {
                    ROOT_HWND
                } else {
                    CHILD_HWND
                },
                target,
            );
            let (bridge, sends) = install_worker();
            let _reset = ResetRuntime;
            let ready = frame(&mut app, &ctx, &backend, &bridge, |_, _| {});
            assert_eq!(
                ready.observation.surface.as_ref().unwrap().viewport_id,
                target
            );
            assert!(ready.focused && ready.target_rendered);
            let worker = worker_action(&bridge, &sends, action);
            let delivered = frame(&mut app, &ctx, &backend, &bridge, |phase, state| {
                if phase == "head" {
                    assert_eq!(state.ops_done, 0);
                }
            });
            let outcome = worker.join().unwrap();
            assert_eq!(
                outcome.kind,
                ScriptOutcomeKind::Success,
                "{in_window} {action:?}: {}",
                outcome.message
            );
            assert_eq!(delivered.ops_done, 1, "{in_window} {action:?}");
            assert!(
                runtime()
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .pending_actions
                    .iter()
                    .all(|pending| !pending.request.is_pending())
            );
        }
    }
}

fn existing_selftest_wait(fullscreen: bool) -> String {
    let source = include_str!("../../scripts/page-turn/selftest.rhai");
    let start = if fullscreen {
        source.find("log(\"self-test: wait for fullscreen").unwrap()
    } else {
        0
    };
    let rest = &source[start..];
    let wait = rest.find("wait_until(").unwrap();
    let rest = &rest[wait..];
    // Only change the timeout into the existing API's immediate-probe form.
    rest[..rest.find(");").unwrap() + 2].replace("20000", "0")
}

#[test]
fn test_script_actual_head_child_tail_and_next_root_frame_preserve_existing_waits() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let backend = Rc::new(WindowWitnessFixture::new());
    install_child(&ctx, Rc::clone(&backend));
    let mut app = ready_viewer(&ctx, SpreadMode::Single, false);
    let (bridge, _sends) = install_worker();
    let _reset = ResetRuntime;
    app.fullscreen_idx = None;
    crate::key_input::arm_test_synthetic_input(ROOT_HWND, egui::ViewportId::ROOT);
    frame(&mut app, &ctx, &backend, &bridge, |phase, _| {
        if phase == "head" {
            assert_eq!(
                evaluate_source(&existing_selftest_wait(false), bridge.clone()).kind,
                ScriptOutcomeKind::Success
            );
        }
    });
    app.fullscreen_idx = Some(1);
    let child = app.fullscreen_viewport_id();
    crate::key_input::register_test_synthetic_target(CHILD_HWND, child);
    crate::key_input::arm_test_synthetic_input(CHILD_HWND, child);
    // Warm the child's backend witness; all snapshots still come from production builders.
    frame(&mut app, &ctx, &backend, &bridge, |_, _| {});
    let mut head = None;
    let mut producer = None;
    let mut barrier = String::new();
    let fullscreen_wait = existing_selftest_wait(true);
    let tail = frame(&mut app, &ctx, &backend, &bridge, |phase, state| {
        if phase == "head" {
            head = Some(state.clone());
            barrier = format!(
                "wait_until(|s| s.snapshot_frame > {}, 0);",
                state.snapshot_frame
            );
            assert!(!state.target_rendered && !state.fullscreen_raw_key_permit);
            assert_eq!(
                evaluate_source(&fullscreen_wait, bridge.clone()).kind,
                ScriptOutcomeKind::ScriptFailure
            );
        } else if phase == "producer" {
            producer = Some(state.clone());
            assert!(state.target_rendered && state.fullscreen_raw_key_permit && state.focused);
        } else {
            assert!(state.target_rendered && state.fullscreen_raw_key_permit && state.focused);
            assert_eq!(
                evaluate_source(&fullscreen_wait, bridge.clone()).kind,
                ScriptOutcomeKind::Success
            );
        }
        // All three existing snapshot_frame users require a strictly later ROOT frame.
        assert_eq!(
            evaluate_source(&barrier, bridge.clone()).kind,
            ScriptOutcomeKind::ScriptFailure
        );
    });
    let head = head.unwrap();
    let producer = producer.unwrap();
    assert_eq!(head.root_pass, tail.root_pass);
    assert_eq!(head.snapshot_frame, tail.snapshot_frame);
    assert_eq!(
        head.publish_seq, producer.publish_seq,
        "partial producer must not publish a whole snapshot"
    );
    assert_eq!(tail.publish_seq, head.publish_seq + 1);
    assert_eq!(
        tail.observation.surface.as_ref().unwrap().viewport_id,
        child
    );
    assert_eq!(tail.observation.pages.len(), 1);
    frame(&mut app, &ctx, &backend, &bridge, |phase, state| {
        if phase == "head" {
            assert!(state.snapshot_frame > tail.snapshot_frame);
            assert!(state.root_pass > tail.root_pass);
            assert!(
                !state.target_rendered && !state.fullscreen_raw_key_permit,
                "previous pass must not merge into a new head"
            );
            assert_eq!(
                evaluate_source(&barrier, bridge.clone()).kind,
                ScriptOutcomeKind::Success
            );
        }
    });
}
