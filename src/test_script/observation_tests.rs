use super::observation::*;
use super::tests::{local_runtime, ready_snapshot, runner_bridge, window_snapshot};
use super::*;
use std::io::{self, Write};

#[derive(Clone, Default)]
struct Bytes(Arc<Mutex<Vec<u8>>>);
impl Write for Bytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct ResetRuntime;
impl Drop for ResetRuntime {
    fn drop(&mut self) {
        runtime().lock().unwrap().take();
    }
}

fn surface(viewport: egui::ViewportId) -> SurfaceIdentity {
    SurfaceIdentity {
        context_serial: 0,
        viewport_id: viewport,
        hwnd: 0x1234,
        backend_token: 17,
    }
}

fn page(index: usize) -> PageIdentity {
    PageIdentity {
        context_serial: 0,
        items_generation: 3,
        page_index: index,
        item_identity: format!("page-{index}"),
    }
}

#[test]
fn test_script_three_operations_trace_before_send_and_keep_legacy_return_values() {
    let (mut bridge, rx, _) = runner_bridge(ready_snapshot());
    let bytes = Bytes::default();
    bridge.observation.lock().unwrap().trace =
        Some(TraceWriter::for_test(Box::new(bytes.clone()), 0));
    let (entered_tx, entered_rx) = mpsc::channel();
    let (permit_tx, permit_rx) = mpsc::channel();
    let permit_rx = Mutex::new(permit_rx);
    bridge.wake = Arc::new(move || {
        entered_tx.send(()).unwrap();
        permit_rx.lock().unwrap().recv().unwrap();
    });
    spawn_script_source(
        r#"
        if last_op() != 0 { fail("last_op 0"); }
        tap_key("Right"); if last_op() != 1 { fail("last_op 1"); }
        run_action("FsZoomIn"); if last_op() != 2 { fail("last_op 2"); }
        click_widget("close"); if last_op() != 3 { fail("last_op 3"); }
        trace(#{t:"step", target:#{name:"page", indices:[1,2]}, ok:true});
    "#
        .into(),
        bridge,
    )
    .unwrap();
    loop {
        // Block the fake UI bridge before send returns. A trace written after
        // send would still be absent here, even though the command is queued.
        entered_rx.recv_timeout(Duration::from_secs(30)).unwrap();
        let command = rx.recv_timeout(Duration::from_secs(30)).unwrap();
        let lines: Vec<serde_json::Value> = String::from_utf8(bytes.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        let has_op = |n| lines.iter().any(|l| l["t"] == "op" && l["op"] == n);
        match &command {
            UiCommand::Key(_) => assert!(has_op(1)),
            UiCommand::RunAction { .. } => assert!(has_op(2)),
            UiCommand::ClickWidget { .. } => assert!(has_op(3)),
            _ => {}
        }
        permit_tx.send(()).unwrap();
        match command {
            UiCommand::RunAction { request, .. } => {
                assert!(request.try_deliver());
            }
            UiCommand::ClickWidget { op, reply, .. } => {
                assert_eq!(op, 3);
                reply.send(Ok(())).unwrap();
            }
            UiCommand::Finished(outcome) => {
                assert_eq!(
                    outcome.kind,
                    ScriptOutcomeKind::Success,
                    "{}",
                    outcome.message
                );
                break;
            }
            _ => {}
        }
    }
    let text = String::from_utf8(bytes.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(
        lines
            .iter()
            .filter(|l| l["t"] == "op")
            .map(|l| l["op"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    for (op, stage) in [
        (1, "queued"),
        (2, "consumer_delivered"),
        (3, "widget_located"),
    ] {
        assert!(lines.iter().any(|l| l["op"] == op && l["stage"] == stage));
    }
    assert!(
        lines
            .iter()
            .any(|l| l["t"] == "step" && l["target"]["indices"] == serde_json::json!([1, 2]))
    );
}

#[test]
fn test_script_contiguous_completion_is_published_with_tail_state_without_another_pass() {
    let mut active = local_runtime();
    let (tx, _) = mpsc::sync_channel(1);
    let request = ActionRequest::new(Instant::now() + RUN_ACTION_TIMEOUT, tx);
    request.op.store(2, Ordering::Relaxed);
    active.queue_action(
        KeyAction::FsZoomIn,
        TestScriptActionSelection::LegacyImplicit,
        request,
        true,
    );
    active
        .publish_snapshot(TestScriptSnapshot::default())
        .unwrap();
    assert!(active.consume_action(None, KeyAction::FsZoomIn));
    assert_eq!(active.operations.contiguous, 0);
    active.input_ops_at_tail.push(1);
    // App::ui's final statement is publish_tail: after update_frame's early returns,
    // sidecar/favorite/external-tool checkpoints, startup maximize/cleanup, perf and startup
    // trace finalization. No App mutation follows it in the owning ROOT pass.
    active
        .publish_snapshot(TestScriptSnapshot {
            publish_phase: "tail".into(),
            selected_index: 7,
            snapshot_frame: 12,
            ..Default::default()
        })
        .unwrap();
    let published = active.snapshot.read().unwrap();
    assert_eq!(
        (
            published.ops_done,
            published.publish_seq,
            published.selected_index,
            published.snapshot_frame
        ),
        (2, 2, 7, 12)
    );
    assert_eq!(published.publish_phase, "tail");
}

#[test]
fn test_script_wait_done_does_not_send_or_wake_and_timeout_is_script_failure() {
    let (bridge, rx, wakes) = runner_bridge(TestScriptSnapshot {
        ops_done: 3,
        publish_seq: 9,
        ..ready_snapshot()
    });
    assert_eq!(
        evaluate_source("wait_done(3, 1000);", bridge.clone()).kind,
        ScriptOutcomeKind::Success
    );
    assert_eq!(
        evaluate_source("wait_done(4, 0);", bridge).kind,
        ScriptOutcomeKind::ScriptFailure
    );
    assert_eq!(wakes.load(Ordering::Relaxed), 0);
    assert!(rx.try_recv().is_err());
}

#[test]
fn test_script_tail_merges_only_same_root_pass_surface_and_complete_page_identity() {
    let fs = egui::ViewportId::from_hash_of("ordinary-fullscreen");
    let owner = surface(fs);
    let input = FullscreenInputObservation {
        root_pass: 7,
        fs_idx: 1,
        surface: owner.clone(),
        pages: vec![page(1), page(2)],
        focused: true,
        target_rendered: true,
        raw_key_permit: true,
        ime_active: true,
        text_input_or_pending_focus: true,
        popup_open: true,
        keyboard_owner_blocked: true,
        discrete_permit: false,
    };
    for mismatch in ["none", "pass", "surface", "page", "generation", "item"] {
        let mut active = local_runtime();
        active.fullscreen_input = Some(input.clone());
        let mut s = TestScriptSnapshot {
            root_pass: 7,
            fs_idx: 1,
            target_viewport: format!("{fs:?}"),
            publish_phase: "tail".into(),
            ..Default::default()
        };
        s.observation.surface = Some(owner.clone());
        s.observation.pages = input.pages.clone();
        match mismatch {
            "pass" => s.root_pass += 1,
            "surface" => s.observation.surface.as_mut().unwrap().backend_token += 1,
            "page" => {
                s.observation.pages.pop();
            }
            "generation" => s.observation.pages[0].items_generation += 1,
            "item" => s.observation.pages[0].item_identity.push('!'),
            _ => {}
        }
        active.publish_snapshot(s).unwrap();
        let s = active.snapshot.read().unwrap();
        for value in [
            s.focused,
            s.target_rendered,
            s.fullscreen_raw_key_permit,
            s.ime_active,
            s.text_input_or_pending_focus,
            s.popup_open,
        ] {
            assert_eq!(value, mismatch == "none", "{mismatch}");
        }
        assert_eq!(s.publish_seq, 1);
    }
}

#[test]
fn test_script_partial_input_publication_keeps_publish_sequence() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    let owner = surface(egui::ViewportId::ROOT);
    let mut active = local_runtime();
    let mut s = ready_snapshot();
    s.fs_idx = 1;
    s.observation.surface = Some(owner.clone());
    s.observation.pages = vec![page(1)];
    active.publish_snapshot(s).unwrap();
    *runtime().lock().unwrap() = Some(active);
    let _reset = ResetRuntime;
    publish_fullscreen_input_state(
        &ctx,
        Some(owner),
        vec![page(1)],
        1,
        true,
        true,
        true,
        false,
        false,
        false,
        false,
    );
    assert_eq!(
        runtime()
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .snapshot
            .read()
            .unwrap()
            .publish_seq,
        1
    );
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn test_script_draws_capture_operation_at_submission_and_final_selection_only() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    *runtime().lock().unwrap() = Some(local_runtime());
    let _reset = ResetRuntime;
    let owner = surface(egui::ViewportId::ROOT);
    let proves_current = |d: &FrameDraw, expected: &[PageIdentity], op| {
        !expected.is_empty()
            && !d.holdover
            && d.ops_done_at_draw >= op
            && d.pages.len() == expected.len()
            && d.pages
                .iter()
                .map(|p| &p.identity)
                .collect::<std::collections::HashSet<_>>()
                == expected.iter().collect()
            && d.pages.iter().all(|p| !matches!(p.kind, DrawKind::Loading))
    };
    begin_draw(&ctx);
    record_page(
        &ctx,
        page(1),
        DrawKind::Content(TestScriptPaintSourceKind::FullOrProcessed),
    );
    runtime()
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .operations
        .mark(1);
    record_page(&ctx, page(2), DrawKind::Error);
    finish_draw(&ctx, Some(owner.clone()), false);
    let drawn = runtime().lock().unwrap().as_ref().unwrap().surface_draws[&owner].clone();
    assert_eq!(
        (
            drawn.pages[0].ops_done_at_draw,
            drawn.pages[1].ops_done_at_draw,
            drawn.ops_done_at_draw
        ),
        (0, 1, 0)
    );
    assert!(!proves_current(&drawn, &[page(1), page(2)], 1));
    assert!(!proves_current(&drawn, &[], 0));
    assert!(!proves_current(&drawn, &[page(1)], 0));
    assert!(proves_current(&drawn, &[page(1), page(2)], 0));
    // A current page drawn under a final overlay is not part of the selected unit.
    begin_draw(&ctx);
    record_page(&ctx, page(3), DrawKind::Error);
    begin_draw(&ctx);
    record_page(
        &ctx,
        page(0),
        DrawKind::Content(TestScriptPaintSourceKind::CatalogThumbnail),
    );
    finish_draw(&ctx, Some(owner.clone()), true);
    let drawn = runtime().lock().unwrap().as_ref().unwrap().surface_draws[&owner].clone();
    assert!(drawn.holdover);
    assert_eq!(
        drawn
            .pages
            .iter()
            .map(|p| p.identity.clone())
            .collect::<Vec<_>>(),
        [page(0)]
    );
    assert!(!proves_current(&drawn, &[page(3)], 1));
    assert!(!proves_current(&drawn, &[page(0)], 1));
    begin_draw(&ctx);
    record_page(&ctx, page(1), DrawKind::Loading);
    finish_draw(&ctx, Some(owner.clone()), false);
    assert_eq!(
        runtime().lock().unwrap().as_ref().unwrap().surface_draws[&owner].pages[0].kind,
        DrawKind::Loading
    );
    assert!(!proves_current(
        &runtime().lock().unwrap().as_ref().unwrap().surface_draws[&owner],
        &[page(1)],
        1
    ));
    ctx.end_pass().drop_without_applying_deltas();
}

#[test]
fn test_script_tail_preserves_legacy_exact_window_input_without_cross_surface_join() {
    let viewport = egui::ViewportId::from_hash_of("existing-detached");
    let identity = TestScriptWindowIdentity::Detached {
        window_id: 7,
        context_serial: 0,
        viewport_id: viewport,
        host_incarnation: 1,
        hwnd: 0x1234,
        backend_token: 17,
    };
    let input = FullscreenInputObservation {
        root_pass: 7,
        fs_idx: 1,
        surface: surface(viewport),
        pages: vec![page(1)],
        focused: true,
        target_rendered: true,
        raw_key_permit: true,
        ime_active: false,
        text_input_or_pending_focus: false,
        popup_open: false,
        keyboard_owner_blocked: false,
        discrete_permit: true,
    };
    for stale in [false, true] {
        let mut window = window_snapshot(identity.clone(), 3, 1, "page-1");
        if stale {
            window.items_generation += 1;
        }
        let mut snapshot = TestScriptSnapshot {
            root_pass: 7,
            fs_idx: 1,
            target_viewport: format!("{viewport:?}"),
            windows: vec![window],
            ..Default::default()
        };
        input.merge(&mut snapshot);
        assert_eq!(snapshot.fullscreen_raw_key_permit, !stale);
        assert!(snapshot.observation.surface.is_none());
        assert!(snapshot.observation.blockers.is_empty());
    }
}

#[test]
fn test_script_page_turn_selftest_preconditions_keep_their_meaning_after_tail() {
    let viewport = egui::ViewportId::from_hash_of("ordinary-fullscreen");
    let mut active = local_runtime();
    active.fullscreen_input = Some(FullscreenInputObservation {
        root_pass: 7,
        fs_idx: 1,
        surface: surface(viewport),
        pages: vec![page(1)],
        focused: true,
        target_rendered: true,
        raw_key_permit: true,
        ime_active: false,
        text_input_or_pending_focus: false,
        popup_open: false,
        keyboard_owner_blocked: false,
        discrete_permit: true,
    });
    let mut fs = TestScriptSnapshot {
        root_pass: 7,
        fs_idx: 1,
        snapshot_frame: 12,
        publish_phase: "tail".into(),
        is_fullscreen: true,
        current_is_still_image: true,
        target_registered: true,
        target_viewport: format!("{viewport:?}"),
        has_previous_page: true,
        has_next_page: true,
        ..Default::default()
    };
    fs.observation.surface = Some(surface(viewport));
    fs.observation.pages = vec![page(1)];
    active.publish_snapshot(fs).unwrap();
    let fs = active.snapshot.read().unwrap().clone();
    assert_eq!(
        fs.snapshot_frame, 12,
        "tail cannot satisfy an existing snapshot_frame > 12 barrier"
    );
    let grid = TestScriptSnapshot {
        target_rendered: true,
        items_len: 6,
        ..ready_snapshot()
    };
    let (bridge, _rx, _) = runner_bridge(grid.clone());
    let mut engine = build_engine(bridge);
    let states = [grid, fs];
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = calls.clone();
    engine.register_fn(
        "wait_until",
        move |ctx: NativeCallContext,
              condition: FnPtr,
              _: rhai::INT|
              -> Result<(), Box<EvalAltResult>> {
            let index = count.fetch_add(1, Ordering::Relaxed);
            if condition.call_within_context::<bool>(&ctx, (states[index].to_rhai_map(),))? {
                Ok(())
            } else {
                Err(rhai_error("existing selftest precondition changed"))
            }
        },
    );
    let source = include_str!("../../scripts/page-turn/selftest.rhai")
        .split("set_repeat(250")
        .next()
        .unwrap();
    let _ = engine.eval::<Dynamic>(source).unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn test_script_trace_io_failure_and_size_limit_are_environment_failure() {
    struct Fail;
    impl Write for Fail {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::other("injected trace failure"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    for trace in [
        TraceWriter::for_test(Box::new(Fail), 0),
        TraceWriter::for_test(Box::new(io::sink()), 16 * 1024 * 1024),
    ] {
        let (bridge, rx, wakes) = runner_bridge(ready_snapshot());
        bridge.observation.lock().unwrap().trace = Some(trace);
        let outcome = evaluate_source("tap_key(\"Right\");", bridge);
        assert_eq!(outcome.kind, ScriptOutcomeKind::EnvironmentFailure);
        assert_eq!(outcome.kind.exit_code(), 2);
        assert_eq!(wakes.load(Ordering::Relaxed), 0);
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn test_script_trace_uses_create_new_and_flushes_complete_json_lines() {
    let temp = tempfile::tempdir().unwrap();
    let mut writer = TraceWriter::open(temp.path()).unwrap();
    writer.write(serde_json::json!({"t":"one"})).unwrap();
    let text = std::fs::read_to_string(temp.path().join("trace.jsonl")).unwrap();
    assert!(text.ends_with('\n'));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(text.trim()).unwrap()["t"],
        "one"
    );
    assert!(TraceWriter::open(temp.path()).is_err());
}

#[test]
fn test_script_worker_trace_creation_failure_is_environment_failure_without_overwriting_evidence() {
    let temp = tempfile::tempdir().unwrap();
    std::fs::write(temp.path().join("trace.jsonl"), "previous evidence").unwrap();
    let (bridge, rx, _) = runner_bridge(ready_snapshot());
    spawn_script_path(
        temp.path().join("unused.rhai"),
        temp.path().to_owned(),
        bridge,
    )
    .unwrap();
    let commands = super::tests::receive_through_finished(&rx);
    assert!(
        matches!(commands.last(), Some(UiCommand::Finished(outcome)) if outcome.kind == ScriptOutcomeKind::EnvironmentFailure && outcome.kind.exit_code() == 2)
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("trace.jsonl")).unwrap(),
        "previous evidence"
    );
}

#[cfg(feature = "test-script")]
#[test]
fn test_script_tap_up_is_done_only_at_the_tail_of_its_actual_raw_input_pass() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    crate::key_input::install_synthetic_input_plugin(&ctx);
    crate::key_input::arm_test_synthetic_input(0x1234, egui::ViewportId::ROOT);
    let now = Instant::now();
    crate::key_input::enqueue_test_synthetic_command(SyntheticKeyCommand::down(
        now,
        SyntheticNavigationKey::Right,
        SyntheticModifiers::default(),
    ));
    crate::key_input::enqueue_test_synthetic_command(
        SyntheticKeyCommand::up(now, SyntheticNavigationKey::Right).with_test_script_op(1),
    );
    *runtime().lock().unwrap() = Some(local_runtime());
    let _reset = ResetRuntime;
    ctx.run_pass(
        egui::RawInput {
            time: Some(1.0),
            ..Default::default()
        },
        |ctx| {
            assert!(ctx.input(|i| {
                i.events
                    .iter()
                    .any(|e| matches!(e, egui::Event::Key { pressed: false, .. }))
            }));
            assert_eq!(
                runtime()
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .operations
                    .contiguous,
                0
            );
            publish_tail(
                ctx,
                TestScriptSnapshot {
                    selected_index: 4,
                    ..Default::default()
                },
            );
        },
    )
    .drop_without_applying_deltas();
    let guard = runtime().lock().unwrap();
    let snapshot = guard.as_ref().unwrap().snapshot.read().unwrap();
    assert_eq!((snapshot.ops_done, snapshot.selected_index), (1, 4));
}

#[test]
fn test_script_double_widget_click_finishes_only_after_second_up_pass_tail() {
    let _serial = crate::key_input::lock_test_input();
    *runtime().lock().unwrap() = Some(local_runtime());
    let _reset = ResetRuntime;
    WIDGET_CLICK_DRIVER.with(|d| {
        d.borrow_mut().active = Some(WidgetClick {
            op: 1,
            point: egui::pos2(10.0, 10.0),
            phase: WidgetClickPhase::DoubleDown,
        })
    });
    for phase in 0..4 {
        let mut raw = egui::RawInput::default();
        append_widget_click_events(&mut raw);
        let mut guard = runtime().lock().unwrap();
        let active = guard.as_mut().unwrap();
        assert_eq!(active.operations.contiguous, 0);
        assert_eq!(active.input_ops_at_tail.len(), usize::from(phase == 3));
        active
            .publish_snapshot(TestScriptSnapshot {
                publish_phase: "tail".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(active.operations.contiguous, u64::from(phase == 3));
    }
    assert!(!widget_click_in_progress());
}

#[cfg(feature = "test-script")]
#[test]
fn test_script_ordinary_fullscreen_surface_accepts_two_actual_content_meshes() {
    let _serial = crate::key_input::lock_test_input();
    let mut app = crate::app::setup_app_for_test();
    app.fullscreen_idx = Some(0);
    app.settings.video_in_window_mode = false;
    app.items = vec![
        crate::grid_item::GridItem::Image("left.png".into()),
        crate::grid_item::GridItem::Image("right.png".into()),
    ];
    let ctx = egui::Context::default();
    let viewport = app.fullscreen_viewport_id();
    let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
    let _scope = backend.enter(&ctx, viewport, 0x1234);
    let owner = app
        .test_script_surface_identity(viewport)
        .expect("ordinary fullscreen observation identity");
    assert!(
        app.test_script_root_window_identity(viewport).is_none(),
        "action Root identity remains ROOT-only"
    );
    *runtime().lock().unwrap() = Some(local_runtime());
    let _reset = ResetRuntime;
    let mut raw = egui::RawInput {
        viewport_id: viewport,
        ..Default::default()
    };
    raw.viewports.insert(viewport, Default::default());
    ctx.run_pass(raw, |ctx| {
        ctx.root_ui(|ui| {
            begin_draw(ctx);
            for idx in 0..2 {
                let tex = ctx.load_texture(
                    format!("page-{idx}"),
                    egui::ColorImage::filled([2, 2], egui::Color32::WHITE),
                    Default::default(),
                );
                let proof = app
                    .test_script_resource_content_proof(
                        idx,
                        &tex,
                        TestScriptPaintSourceKind::FullOrProcessed,
                    )
                    .unwrap();
                let resource = crate::gpu_lanczos::FullscreenPaintResource::direct(tex.clone())
                    .with_test_script_content_proof(proof);
                let mut mesh = egui::Mesh::with_texture(tex.id());
                mesh.add_rect_with_uv(
                    ui.max_rect(),
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
                ui.painter().add(egui::Shape::mesh(mesh));
                record_drawn_paint(ui.painter(), &resource, "fixture".into());
            }
            finish_draw(ctx, Some(owner.clone()), false);
        })
    })
    .drop_without_applying_deltas();
    let guard = runtime().lock().unwrap();
    let drawn = &guard.as_ref().unwrap().surface_draws[&owner];
    assert_eq!(drawn.pages.len(), 2);
    assert!(
        drawn
            .pages
            .iter()
            .all(|p| matches!(p.kind, DrawKind::Content(_)))
    );
    assert_ne!(drawn.pages[0].identity, drawn.pages[1].identity);
}

#[test]
fn test_script_click_widget_rejects_ordinary_fullscreen_as_script_failure() {
    let mut snapshot = ready_snapshot();
    snapshot.is_fullscreen = true;
    snapshot.observation.surface = Some(surface(egui::ViewportId::from_hash_of("fullscreen")));
    let (bridge, rx, _) = runner_bridge(snapshot);
    let outcome = evaluate_source("click_widget(\"close\");", bridge);
    assert_eq!(outcome.kind, ScriptOutcomeKind::ScriptFailure);
    assert!(outcome.message.contains("ROOT display surface"));
    assert!(rx.try_recv().is_err());
}

#[cfg(feature = "test-script")]
#[test]
fn test_script_v1_actions_reach_real_handlers_for_both_display_configurations() {
    use crate::app::ViewerPresentation;
    use crate::grid_item::GridItem;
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
            let backend = eframe::miv_test_script_window_witness::WindowWitnessFixture::new();
            let _scope = backend.enter(&ctx, egui::ViewportId::ROOT, 0x1234);
            let witness = eframe::miv_test_script_window_witness::active().unwrap();
            let mut app = crate::app::setup_app_for_test();
            app.main_hwnd = Some(0x1234);
            app.settings.video_in_window_mode = in_window;
            app.settings.detached_viewer_enabled = false;
            app.settings.page_turn_animation_enabled = false;
            app.settings.edit_restore_prompt_enabled = false;
            app.items = (0..6)
                .map(|i| GridItem::Image(PathBuf::from(format!(r"C:\nightly-fixture\{i}.png"))))
                .collect();
            app.thumbnails = (0..6)
                .map(|_| crate::grid_item::ThumbnailState::Pending)
                .collect();
            app.selected = Some(2);
            let is_grid = action.ini_name().starts_with("Grid");
            if !is_grid {
                app.fullscreen_idx = Some(2);
                app.viewer_presentation = ViewerPresentation::Fullscreen;
            }
            let owner = TestScriptWindowIdentity::Root {
                context_serial: 0,
                hwnd: 0x1234,
                backend_token: witness.token(),
            };
            let mut input = egui::RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .focused = Some(true);
            ctx.begin_pass(input);
            let mut active = local_runtime();
            active
                .publish_windows(vec![window_snapshot(
                    owner.clone(),
                    app.items_generation,
                    2,
                    "image",
                )])
                .unwrap();
            let (tx, rx) = mpsc::sync_channel(1);
            let request = ActionRequest::new(Instant::now() + RUN_ACTION_TIMEOUT, tx);
            request.op.store(1, Ordering::Relaxed);
            active.queue_action(
                action,
                TestScriptActionSelection::Targeted(owner.clone()),
                request,
                true,
            );
            assert!(runtime().lock().unwrap().replace(active).is_none());
            let _reset = ResetRuntime;
            publish_action_pass_owner(&ctx, Some(owner));
            if is_grid {
                app.test_script_grid_handler_for_test(&ctx);
            } else if in_window {
                app.handle_fs_key_input(&ctx, 2, false);
            } else {
                app.handle_fullscreen_root_key_input(&ctx);
            }
            assert_eq!(
                rx.try_recv(),
                Ok(Ok(())),
                "in_window={in_window} action={action:?}"
            );
            assert_eq!(
                runtime()
                    .lock()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .operations
                    .contiguous,
                1
            );
            ctx.end_pass().drop_without_applying_deltas();
        }
    }
}

#[cfg(feature = "test-script")]
#[test]
fn test_script_real_error_and_spread_missing_page_draws_are_observed_not_inferred() {
    let _serial = crate::key_input::lock_test_input();
    let ctx = egui::Context::default();
    let mut app = crate::app::setup_app_for_test();
    app.items = vec![
        crate::grid_item::GridItem::Image("broken.png".into()),
        crate::grid_item::GridItem::Image("missing.png".into()),
    ];
    app.fullscreen_idx = Some(0);
    app.fs_cache
        .insert(0, crate::fs_animation::FsCacheEntry::Failed);
    *runtime().lock().unwrap() = Some(local_runtime());
    let _reset = ResetRuntime;
    let owner = surface(egui::ViewportId::ROOT);
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            begin_draw(ctx);
            app.test_script_draw_page_for_test(ui, 0, true);
            finish_draw(ctx, Some(owner.clone()), false);
        })
    })
    .drop_without_applying_deltas();
    let drawn = runtime().lock().unwrap().as_ref().unwrap().surface_draws[&owner].clone();
    assert_eq!(drawn.pages.len(), 1);
    assert_eq!(drawn.pages[0].kind, DrawKind::Error);
    ctx.run_pass(egui::RawInput::default(), |ctx| {
        ctx.root_ui(|ui| {
            begin_draw(ctx);
            app.test_script_draw_spread_loading_for_test(ui, 0);
            app.test_script_draw_spread_loading_for_test(ui, 1);
            finish_draw(ctx, Some(owner.clone()), false);
        })
    })
    .drop_without_applying_deltas();
    let drawn = runtime().lock().unwrap().as_ref().unwrap().surface_draws[&owner].clone();
    assert_eq!(drawn.pages.len(), 2);
    assert!(drawn.pages.iter().all(|p| p.kind == DrawKind::Loading));
    assert_eq!(drawn.pages[0].identity.item_identity, "broken.png");
}
