use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

struct Fixture {
    session: Option<Session>,
    now: Instant,
    close: Option<FlipbookCloseReason>,
    discard: bool,
    pass_observations: Vec<(
        FlipbookFrameAt,
        Option<FlipbookFrameAt>,
        Option<FlipbookFrameAt>,
        bool,
        Option<FlipbookCloseReason>,
    )>,
}

fn harness() -> Harness<'static, Fixture> {
    harness_with_size(egui::vec2(1093.0, 614.0))
}

fn harness_with_size(size: egui::Vec2) -> Harness<'static, Fixture> {
    let now = Instant::now();
    let mut harness = crate::test_ui::builder()
        .with_size(size)
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .build_ui_state(
            |ui, fixture: &mut Fixture| {
                let ctx = ui.ctx();
                let session = fixture
                    .session
                    .get_or_insert_with(|| ready_session_for_test(ctx, 10, fixture.now));
                let pass = fixture.pass_observations.len();
                if fixture.discard && pass == 0 {
                    ctx.request_discard("flipbook presentation regression");
                }
                let now = fixture.now
                    + if fixture.discard {
                        Duration::from_millis(pass as u64 * 400)
                    } else {
                        Duration::ZERO
                    };
                if let Some(op) = session.export.as_mut() {
                    let _ = op.poll();
                }
                fixture.close =
                    ui_flipbook(ctx, session, now, [0; 3], 0, 1, &mut Default::default());
                fixture.pass_observations.push((
                    session.presentation.plan.unwrap(),
                    session.presentation.presented,
                    session.presentation.pending_present,
                    ctx.will_discard(),
                    fixture.close,
                ));
            },
            Fixture {
                session: None,
                now,
                close: None,
                discard: false,
                pass_observations: Vec::new(),
            },
        );
    harness.run_steps(4);
    harness
}

fn play_at_two(h: &mut Harness<'_, Fixture>) {
    let now = h.state().now;
    h.state_mut().session.as_mut().unwrap().playback = FlipbookPlayback::Playing {
        anchor_step: 2,
        anchor_time: now,
    };
    h.run_steps(2);
    assert_eq!(
        h.state()
            .session
            .as_ref()
            .unwrap()
            .presentation
            .presented
            .unwrap()
            .frame_index,
        2
    );
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[cfg(windows)]
fn native_key(key: egui::Key, repeat: bool) {
    crate::key_input::set_test_frame(vec![crate::key_input::KeyEdge {
        operation_id: crate::key_input::KeyOperationId::unassigned(),
        source_hwnd: 0,
        source_viewport: egui::ViewportId::ROOT,
        virtual_key: crate::keymap::KeyName::from_egui(key).unwrap().to_vk(),
        scan_code: 0,
        extended: false,
        pressed: true,
        repeat,
        ctrl: false,
        shift: false,
        alt: false,
    }]);
}

fn deliver_key(h: &mut Harness<'_, Fixture>, pressed: egui::Key, repeat: bool, native: bool) {
    if native {
        #[cfg(windows)]
        native_key(pressed, repeat);
    } else {
        let mut event = key(pressed);
        if let egui::Event::Key { repeat: value, .. } = &mut event {
            *value = repeat;
        }
        h.input_mut().events = vec![event];
    }
}

fn click_events(position: egui::Pos2) -> Vec<egui::Event> {
    vec![
        egui::Event::PointerMoved(position),
        egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::PointerButton {
            pos: position,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

fn assert_paused_on_two(h: &Harness<'_, Fixture>) {
    let state = h.state().session.as_ref().unwrap();
    assert!(matches!(
        state.playback,
        FlipbookPlayback::Paused {
            position: 2,
            cycle: 0
        }
    ));
    assert_eq!(state.presentation.plan.unwrap().frame_index, 2);
    assert_eq!(state.presentation.pending_present.unwrap().frame_index, 2);
    // Check the actual paint command as well as the playback model.
    let expected = state.frames[2].as_ref().unwrap().texture.id();
    assert!(h.output().shapes.iter().any(
        |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == expected)
    ));
    for (index, frame) in state.frames.iter().enumerate() {
        if index != 2 {
            let texture = frame.as_ref().unwrap().texture.id();
            assert!(!h.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture)));
        }
    }
}

fn assert_slider_matches_painted_plan(h: &Harness<'_, Fixture>, expected_position: usize) {
    let state = h.state().session.as_ref().unwrap();
    let plan = state.presentation.plan.unwrap();
    assert_eq!(plan.position, expected_position);
    let slider = h.get_by_role_and_label(egui::accesskit::Role::Slider, "位置");
    assert_eq!(
        slider.accesskit_node().data().numeric_value(),
        Some(plan.position as f64),
        "the actual slider must show the current output-frame plan"
    );
    let painted_frames = state
        .frames
        .iter()
        .enumerate()
        .filter_map(|(index, frame)| {
            let texture = frame.as_ref()?.texture.id();
            h.output()
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture))
                .then_some(index)
        })
        .collect::<Vec<_>>();
    assert_eq!(painted_frames, vec![plan.frame_index]);
    let counter = format!("{} / {}", plan.frame_index + 1, state.frames.len());
    assert!(h.output().shapes.iter().any(
        |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == counter.as_str())
    ));
    assert_eq!(state.presentation.pending_present, Some(plan));
}

fn open_export_dialog(h: &mut Harness<'_, Fixture>) {
    let button = h.get_by_label("書き出し…").rect().center();
    h.hover_at(button);
    h.run_steps(2);
    h.input_mut().events = click_events(button);
    h.step();
    assert!(h.state().session.as_ref().unwrap().export.is_some());
    let window = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("flipbook_export_dialog"),
    );
    // Check ordering even in egui's first, invisible Area sizing frame.
    let layers = h
        .ctx
        .memory(|memory| memory.layer_ids().collect::<Vec<_>>());
    let controls = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("flipbook_controls"),
    );
    assert!(
        layers.iter().position(|layer| *layer == window).unwrap()
            > layers.iter().position(|layer| *layer == controls).unwrap()
    );
    h.step();
    assert_eq!(
        h.ctx.memory(|memory| memory.top_modal_layer()),
        Some(window)
    );
    assert_eq!(
        h.ctx
            .layer_id_at(h.get_by_label("Close window").rect().center()),
        Some(window)
    );
    h.get_by_label("書き出す");
}

#[test]
fn flipbook_export_button_stops_the_presented_frame_and_is_disabled_while_preparing() {
    let mut h = harness();
    play_at_two(&mut h);
    // Hover before advancing time, then stop while the clock predicts a newer frame.
    let button = h.get_by_label("書き出し…").rect().center();
    h.hover_at(button);
    h.run_steps(2);
    let now = h.state().now;
    h.state_mut().now = now + Duration::from_millis(550);
    h.input_mut().events = click_events(button);
    h.step();
    assert_paused_on_two(&h);
    assert!(matches!(
        h.state()
            .session
            .as_ref()
            .unwrap()
            .export
            .as_ref()
            .unwrap()
            .phase,
        export::Phase::Settings { .. }
    ));
    for label in ["書き出す", "キャンセル"] {
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(label).rect())
        );
    }
    let mut preparing = harness();
    let (_tx, rx) = std::sync::mpsc::sync_channel(8);
    preparing.state_mut().session.as_mut().unwrap().preparation = Preparation::Loading {
        worker: worker::Connection {
            rx,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        },
        completed: 0,
        failed: 0,
        purpose: PreparePurpose::Open,
        pass: vec![PassSlot::Pending; 10],
        started: Instant::now(),
    };
    preparing.step();
    assert!(
        preparing
            .get_by_label("書き出し…")
            .accesskit_node()
            .is_disabled()
    );
    let point = preparing.get_by_label("書き出し…").rect().center();
    preparing.input_mut().events = click_events(point);
    preparing.step();
    assert!(preparing.state().session.as_ref().unwrap().export.is_none());
}

#[test]
fn flipbook_export_settings_block_all_playback_inputs_and_cover_the_controls() {
    let mut h = harness();
    play_at_two(&mut h);
    open_export_dialog(&mut h);
    for pressed in [
        egui::Key::Space,
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
        egui::Key::Enter,
    ] {
        h.input_mut().events = vec![key(pressed)];
        h.step();
        assert_paused_on_two(&h);
        assert!(h.state().close.is_none());
        assert!(matches!(
            h.state()
                .session
                .as_ref()
                .unwrap()
                .export
                .as_ref()
                .unwrap()
                .phase,
            export::Phase::Settings { .. }
        ));
    }
    let bar_button = h.get_by_label("再生").rect().center();
    for point in [
        egui::pos2(850.0, 200.0),
        bar_button,
        h.get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
            .rect()
            .center(),
    ] {
        h.hover_at(point);
        h.run_steps(2);
        h.input_mut().events = click_events(point);
        h.step();
        assert_paused_on_two(&h);
        assert!(h.state().session.as_ref().unwrap().export.is_some());
    }
    h.input_mut().events = vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -30.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    }];
    h.step();
    assert_paused_on_two(&h);
    assert!(h.state().close.is_none());
    let save = h.get_by_label("書き出す").rect().center();
    assert_eq!(
        h.ctx.memory(|memory| memory.top_modal_layer()),
        Some(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("flipbook_export_dialog")
        ))
    );
    assert_eq!(
        h.ctx.layer_id_at(save),
        Some(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("flipbook_export_dialog")
        ))
    );
    assert_eq!(h.state().session.as_ref().unwrap().fps, 12);
}

#[test]
fn flipbook_export_settings_escape_claims_both_deliveries_before_discard() {
    let _input = crate::key_input::lock_test_input();
    #[cfg(windows)]
    let deliveries = [(true, false), (false, true), (true, true)];
    #[cfg(not(windows))]
    let deliveries = [(true, false)];
    for (egui_delivery, native) in deliveries {
        let mut h = harness();
        open_export_dialog(&mut h);
        h.state_mut().discard = true;
        h.state_mut().pass_observations.clear();
        if egui_delivery {
            h.input_mut().events = vec![key(egui::Key::Escape)];
        }
        #[cfg(windows)]
        if native {
            native_key(egui::Key::Escape, false);
        }
        #[cfg(not(windows))]
        let _ = native;
        h.step();
        assert!(h.state().session.as_ref().unwrap().export.is_none());
        assert_eq!(h.state().pass_observations.len(), 2);
        assert!(
            h.state()
                .pass_observations
                .iter()
                .all(|pass| pass.4.is_none())
        );
        #[cfg(windows)]
        assert!(!crate::key_input::pressed_key_down(
            egui::ViewportId::ROOT,
            |edge| edge.virtual_key == 0x1B
        ));
    }
}

#[test]
fn flipbook_export_cancel_waits_for_each_terminal_event_including_a_late_success() {
    use crate::depth_export::{DepthExportEvent, DepthExportJob, DepthExportSummary};
    use std::sync::atomic::Ordering;
    for terminal in ["success", "cancel", "failure"] {
        let mut h = harness();
        open_export_dialog(&mut h);
        let (job, events, cancel) = DepthExportJob::controlled_for_test();
        h.state_mut()
            .session
            .as_mut()
            .unwrap()
            .export
            .as_mut()
            .unwrap()
            .phase = export::Phase::Running {
            job: job.into(),
            completed: 0,
            total: 480,
            stopping: false,
            started: Instant::now(),
        };
        h.step();
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("キャンセル").rect())
        );
        h.input_mut().events = vec![key(egui::Key::Escape)];
        h.step();
        assert!(cancel.load(Ordering::Relaxed));
        assert!(matches!(
            h.state()
                .session
                .as_ref()
                .unwrap()
                .export
                .as_ref()
                .unwrap()
                .phase,
            export::Phase::Running { stopping: true, .. }
        ));
        events
            .send(match terminal {
                "success" => DepthExportEvent::Finished(Ok(DepthExportSummary {
                    output: "saved.mp4".into(),
                    bytes: Some(300_000_001),
                    skipped: false,
                })),
                "cancel" => DepthExportEvent::Cancelled,
                _ => DepthExportEvent::Finished(Err("controlled failure".into())),
            })
            .unwrap();
        h.step();
        let phase = &h
            .state()
            .session
            .as_ref()
            .unwrap()
            .export
            .as_ref()
            .unwrap()
            .phase;
        match terminal {
            "success" => {
                assert!(matches!(phase, export::Phase::Finished(_, _)));
                h.get_by_label("保存しました");
                h.get_by_label("投稿先によっては受け付けられないファイルの大きさです (300 MB 超)");
            }
            "cancel" => {
                assert!(matches!(phase, export::Phase::Settings { .. }));
            }
            _ => {
                assert!(matches!(phase, export::Phase::Settings { error: Some(_) }));
                h.get_by_label("書き出せませんでした: controlled failure");
            }
        }
        assert!(h.state().close.is_none());
    }
}

#[test]
fn flipbook_actual_ui_slider_matches_playback_at_one_fps_including_loop_boundary() {
    let mut h = harness();
    let now = h.state().now;
    let state = h.state_mut().session.as_mut().unwrap();
    state.fps = 1;
    state.playback = FlipbookPlayback::Playing {
        anchor_step: 0,
        anchor_time: now,
    };
    // Keep the bar visible throughout the injected eleven-second timeline.
    h.hover_at(egui::pos2(500.0, 580.0));
    for (millis, position) in [
        (0, 0),
        (999, 0),
        (1000, 1),
        (1001, 1),
        (8999, 8),
        (9000, 9),
        (9999, 9),
        (10000, 0),
        (10001, 0),
        (11000, 1),
    ] {
        h.state_mut().now = now + Duration::from_millis(millis);
        h.state_mut().pass_observations.clear();
        h.step();
        assert_slider_matches_painted_plan(&h, position);
        assert_eq!(
            h.state().pass_observations.len(),
            1,
            "playback without input must not need a corrective pass at {millis} ms"
        );
    }
}

#[test]
fn flipbook_actual_ui_paused_arrow_rebuilds_slider_in_the_same_output_frame() {
    let mut h = harness();
    let frame = h.ctx.cumulative_frame_nr();
    h.state_mut().pass_observations.clear();
    h.input_mut().events = vec![key(egui::Key::ArrowRight)];
    h.step();
    assert_eq!(h.ctx.cumulative_frame_nr(), frame + 1);
    let passes = &h.state().pass_observations;
    assert_eq!(passes.len(), 2);
    assert!(passes[0].3);
    assert!(!passes[1].3);
    assert_eq!(passes[0].0.position, 1);
    assert_eq!(passes[0].0, passes[1].0);
    assert!(passes[0].2.is_none());
    assert_eq!(passes[1].2, Some(passes[0].0));
    assert!(passes.iter().all(|pass| pass.1.unwrap().position == 0));
    assert_slider_matches_painted_plan(&h, 1);
}

#[test]
fn flipbook_actual_ui_slider_uses_frozen_plan_across_discarded_passes() {
    let mut h = harness();
    let now = h.state().now;
    let state = h.state_mut().session.as_mut().unwrap();
    state.fps = 1;
    state.playback = FlipbookPlayback::Playing {
        anchor_step: 0,
        anchor_time: now,
    };
    h.state_mut().now = now + Duration::from_millis(1999);
    h.state_mut().discard = true;
    h.state_mut().pass_observations.clear();
    h.hover_at(egui::pos2(500.0, 580.0));
    // The fixture advances time by 400 ms in pass two, past the next boundary.
    h.step();
    let passes = &h.state().pass_observations;
    assert_eq!(passes.len(), 2);
    assert!(passes[0].3);
    assert!(!passes[1].3);
    assert_eq!(passes[0].0.position, 1);
    assert_eq!(passes[0].0, passes[1].0);
    assert!(passes[0].2.is_none());
    assert_slider_matches_painted_plan(&h, 1);
}

#[test]
fn flipbook_actual_ui_slider_alignment_respects_the_single_pass_limit() {
    let mut h = harness();
    h.ctx
        .options_mut(|options| options.max_passes = std::num::NonZeroUsize::new(1).unwrap());
    h.state_mut().pass_observations.clear();
    h.input_mut().events = vec![key(egui::Key::ArrowRight)];
    h.step();
    let passes = &h.state().pass_observations;
    assert_eq!(passes.len(), 1);
    assert!(!passes[0].3);
    assert_eq!(passes[0].0.position, 1);
    assert_eq!(passes[0].2, Some(passes[0].0));
    h.step();
    assert_slider_matches_painted_plan(&h, 1);
}

#[test]
fn flipbook_actual_ui_held_slider_keeps_plan_playback_and_paint_aligned_across_passes_and_frames() {
    // Include a point near an integer boundary, where a shifted rail would
    // turn the same held pointer into a different frame number.
    for fraction in [0.06, 0.38, 0.72] {
        let mut h = harness();
        play_at_two(&mut h);
        let slider = h
            .get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
            .rect();
        let point = egui::pos2(slider.left() + fraction * slider.width(), slider.center().y);
        h.hover_at(point);
        h.run_steps(2);
        h.state_mut().pass_observations.clear();
        // Press without releasing. The second pass has no new pointer event.
        h.input_mut().events = vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        h.step();
        let passes = &h.state().pass_observations;
        assert_eq!(
            passes.len(),
            2,
            "{fraction}: the changed slider needs a corrective pass"
        );
        assert!(passes[0].3);
        assert!(!passes[1].3);
        assert_eq!(passes[0].0, passes[1].0);
        assert!(passes[0].2.is_none());
        let position = passes[0].0.position;
        assert_ne!(position, 2);
        assert_slider_matches_painted_plan(&h, position);
        assert!(matches!(h.state().session.as_ref().unwrap().playback,
            FlipbookPlayback::Paused { position: stopped, .. } if stopped == position));
        let now = h.state().now;
        for second in 1..=3 {
            h.state_mut().now = now + Duration::from_secs(second);
            h.state_mut().pass_observations.clear();
            h.step();
            assert!(
                h.ctx
                    .input(|input| input.pointer.button_down(egui::PointerButton::Primary))
            );
            assert_eq!(h.ctx.input(|input| input.pointer.hover_pos()), Some(point));
            assert_eq!(h.state().pass_observations.len(), 1);
            assert_slider_matches_painted_plan(&h, position);
            assert!(matches!(h.state().session.as_ref().unwrap().playback,
                FlipbookPlayback::Paused { position: stopped, .. } if stopped == position));
            assert_eq!(
                h.get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
                    .rect(),
                slider,
                "{fraction}: stopping must not shift or resize the held slider"
            );
        }
    }
}

#[test]
fn flipbook_actual_ui_play_pause_button_and_slider_rects_are_stable() {
    let mut h = harness();
    let paused_button = h.get_by_label("再生").rect();
    let paused_slider = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
        .rect();
    play_at_two(&mut h);
    assert_eq!(h.get_by_label("一時停止").rect(), paused_button);
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
            .rect(),
        paused_slider
    );
    h.input_mut().events = vec![key(egui::Key::Space)];
    h.step();
    h.run_steps(2);
    assert_eq!(h.get_by_label("再生").rect(), paused_button);
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
            .rect(),
        paused_slider
    );
}

#[test]
fn flipbook_actual_ui_stops_presented_frame_for_space_click_button_and_enter() {
    for input in ["space", "image", "button", "enter"] {
        let mut h = harness();
        play_at_two(&mut h);
        let pointer = if input == "button" {
            h.get_by_label("一時停止").rect().center()
        } else {
            egui::pos2(500.0, 200.0)
        };
        // Establish the hit-test layer without advancing playback time.
        h.hover_at(pointer);
        h.run_steps(2);
        let now = h.state().now;
        h.state_mut().now = now + Duration::from_millis(550);
        h.input_mut().events = match input {
            "space" => vec![key(egui::Key::Space)],
            "enter" => vec![key(egui::Key::Enter)],
            _ => click_events(pointer),
        };
        h.state_mut().pass_observations.clear();
        h.step();
        assert_paused_on_two(&h);
        assert_eq!(
            h.state().close,
            (input == "enter").then_some(FlipbookCloseReason::OpenInViewer)
        );
        if input == "enter" {
            let passes = &h.state().pass_observations;
            assert_eq!(
                passes.len(),
                1,
                "closing must not request slider realignment"
            );
            assert!(!passes[0].3);
            assert_eq!(passes[0].4, Some(FlipbookCloseReason::OpenInViewer));
        }
        h.run_steps(3);
        assert_paused_on_two(&h);
    }
}

#[test]
fn flipbook_actual_ui_stops_at_first_frame_before_any_output_is_presented() {
    let ctx = egui::Context::default();
    crate::ime_focus::install_ime_input_policy(&ctx);
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 10, now);
    state.playback = FlipbookPlayback::Playing {
        anchor_step: 7,
        anchor_time: now,
    };
    let output = ctx.run_ui(
        egui::RawInput {
            events: vec![key(egui::Key::Space)],
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1093.0, 614.0),
            )),
            ..Default::default()
        },
        |ui| {
            ui_flipbook(
                ui.ctx(),
                &mut state,
                now + Duration::from_secs(1),
                [0; 3],
                0,
                1,
                &mut Default::default(),
            );
        },
    );
    output.drop_without_applying_deltas();
    assert!(matches!(
        state.playback,
        FlipbookPlayback::Paused {
            position: 0,
            cycle: 0
        }
    ));
    assert_eq!(state.presentation.plan.unwrap().frame_index, 0);
}

#[test]
fn flipbook_actual_ui_discarded_pass_does_not_present_or_recompute_plan() {
    let mut h = harness();
    play_at_two(&mut h);
    let now = h.state().now;
    h.state_mut().now = now + Duration::from_millis(100);
    h.state_mut().discard = true;
    h.state_mut().pass_observations.clear();
    h.step();
    let observations = &h.state().pass_observations;
    assert_eq!(observations.len(), 2);
    assert!(observations[0].3);
    assert!(!observations[1].3);
    assert_eq!(observations[0].0, observations[1].0);
    assert_eq!(observations[0].1.unwrap().frame_index, 2);
    assert_eq!(observations[1].1.unwrap().frame_index, 2);
    assert!(observations[0].2.is_none());
    assert_eq!(observations[1].2, Some(observations[0].0));
    let expected_presented = observations.last().unwrap().2;
    h.state_mut().discard = false;
    h.step();
    assert_eq!(
        h.state().session.as_ref().unwrap().presentation.presented,
        expected_presented
    );
}

#[test]
fn flipbook_actual_ui_popup_owns_arrows_enter_and_escape() {
    let mut h = harness();
    let combo = h
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "速さ")
        .rect()
        .center();
    h.hover_at(combo);
    h.run_steps(2);
    h.input_mut().events = click_events(combo);
    h.step();
    assert!(crate::keyboard_input::popup_owns_keyboard(&h.ctx));
    for pressed in [
        egui::Key::ArrowDown,
        egui::Key::ArrowUp,
        egui::Key::Enter,
        egui::Key::Escape,
    ] {
        if !crate::keyboard_input::popup_owns_keyboard(&h.ctx) {
            h.input_mut().events = click_events(combo);
            h.step();
        }
        let position = match h.state().session.as_ref().unwrap().playback {
            FlipbookPlayback::Paused { position, .. } => position,
            _ => panic!("fixture paused"),
        };
        h.input_mut().events = vec![key(pressed)];
        h.step();
        assert!(h.state().close.is_none());
        assert!(
            matches!(h.state().session.as_ref().unwrap().playback, FlipbookPlayback::Paused { position: current, .. } if current == position)
        );
    }
}

fn assert_escape_owner_survives_discard(popup: bool, egui_delivery: bool, native_delivery: bool) {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness();
    let popup_id = if popup {
        let combo = h
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "速さ")
            .rect()
            .center();
        h.hover_at(combo);
        h.run_steps(2);
        h.input_mut().events = click_events(combo);
        h.run_steps(2);
        Some(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap())
    } else {
        h.get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
            .focus();
        h.run_steps(2);
        assert!(h.ctx.memory(|memory| memory.focused().is_some()));
        None
    };
    h.state_mut().discard = true;
    h.state_mut().pass_observations.clear();
    if egui_delivery {
        h.input_mut().events = vec![key(egui::Key::Escape)];
    }
    if native_delivery {
        #[cfg(windows)]
        native_key(egui::Key::Escape, false);
    }
    h.step();
    let passes = &h.state().pass_observations;
    assert_eq!(passes.len(), 2);
    assert!(passes[0].3);
    assert!(!passes[1].3);
    assert!(passes.iter().all(|pass| pass.4.is_none()));
    assert!(h.state().close.is_none());
    if let Some(id) = popup_id {
        assert!(!egui::Popup::is_id_open(&h.ctx, id));
    } else {
        assert!(h.ctx.memory(|memory| memory.focused().is_none()));
    }
    assert!(!h.ctx.input(|input| input.key_pressed(egui::Key::Escape)));
    #[cfg(windows)]
    assert!(!crate::key_input::pressed_key_down(
        egui::ViewportId::ROOT,
        |edge| edge.virtual_key == 0x1B
    ));
}

#[test]
fn flipbook_actual_ui_popup_escape_is_consumed_before_a_discarded_pass_replays() {
    assert_escape_owner_survives_discard(true, true, false);
}

#[cfg(windows)]
#[test]
fn flipbook_actual_ui_popup_escape_claims_both_deliveries_before_discard() {
    assert_escape_owner_survives_discard(true, true, true);
    assert_escape_owner_survives_discard(true, false, true);
}

#[test]
fn flipbook_actual_ui_focused_widget_escape_is_consumed_before_discard() {
    assert_escape_owner_survives_discard(false, true, false);
    #[cfg(windows)]
    {
        assert_escape_owner_survives_discard(false, true, true);
        assert_escape_owner_survives_discard(false, false, true);
    }
}

fn assert_space_repeats_keep_the_presented_frame(native: bool) {
    let _input = crate::key_input::lock_test_input();
    let mut h = harness();
    play_at_two(&mut h);
    let now = h.state().now;
    h.state_mut().now = now + Duration::from_millis(550);
    deliver_key(&mut h, egui::Key::Space, false, native);
    h.step();
    assert_paused_on_two(&h);
    for second in 1..=4 {
        h.state_mut().now = now + Duration::from_secs(second);
        deliver_key(&mut h, egui::Key::Space, true, native);
        h.step();
        assert_paused_on_two(&h);
        assert!(h.state().close.is_none());
        assert!(!h.ctx.input(|input| input.key_pressed(egui::Key::Space)));
        #[cfg(windows)]
        assert!(!crate::key_input::pressed_key_down(
            egui::ViewportId::ROOT,
            |edge| edge.virtual_key == 0x20
        ));
    }
}

#[test]
fn flipbook_actual_ui_egui_space_repeats_keep_the_paused_frame() {
    assert_space_repeats_keep_the_presented_frame(false);
}

#[cfg(windows)]
#[test]
fn flipbook_actual_ui_native_space_repeats_keep_the_paused_frame() {
    assert_space_repeats_keep_the_presented_frame(true);
}

#[test]
fn flipbook_actual_ui_enter_and_escape_repeats_are_consumed_without_retriggering() {
    let _input = crate::key_input::lock_test_input();
    for native in [false, true] {
        if native && !cfg!(windows) {
            continue;
        }
        for pressed in [egui::Key::Enter, egui::Key::Escape] {
            let mut h = harness();
            play_at_two(&mut h);
            deliver_key(&mut h, pressed, false, native);
            h.step();
            assert_eq!(
                h.state().close,
                Some(if pressed == egui::Key::Enter {
                    FlipbookCloseReason::OpenInViewer
                } else {
                    FlipbookCloseReason::UserClose
                })
            );
            for _ in 0..3 {
                deliver_key(&mut h, pressed, true, native);
                h.step();
                assert!(h.state().close.is_none());
                assert!(!h.ctx.input(|input| input.key_pressed(pressed)));
                #[cfg(windows)]
                assert!(!crate::key_input::pressed_key_down(
                    egui::ViewportId::ROOT,
                    |edge| edge.virtual_key
                        == crate::keymap::KeyName::from_egui(pressed).unwrap().to_vk()
                ));
            }
        }
    }
}

#[test]
fn flipbook_actual_ui_navigation_repeats_still_step_frames() {
    let _input = crate::key_input::lock_test_input();
    for native in [false, true] {
        if native && !cfg!(windows) {
            continue;
        }
        let mut h = harness();
        play_at_two(&mut h);
        let now = h.state().now;
        h.state_mut().session.as_mut().unwrap().pause_presented(now);
        deliver_key(&mut h, egui::Key::ArrowRight, true, native);
        h.step();
        assert!(matches!(
            h.state().session.as_ref().unwrap().playback,
            FlipbookPlayback::Paused { position: 3, .. }
        ));
        assert_eq!(
            h.state()
                .session
                .as_ref()
                .unwrap()
                .presentation
                .pending_present
                .unwrap()
                .frame_index,
            3
        );
    }
}

#[test]
fn flipbook_actual_ui_open_popup_keeps_controls_visible_and_selectable_after_two_seconds() {
    for keyboard_navigation in [false, true] {
        let mut h = harness();
        let combo = h
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "速さ")
            .rect()
            .center();
        h.hover_at(combo);
        h.run_steps(2);
        h.input_mut().events = click_events(combo);
        h.run_steps(2);
        let popup = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
        let candidate = h.get_by_label("10 枚/秒").rect().center();
        h.hover_at(candidate);
        h.run_steps(2);
        if keyboard_navigation {
            h.input_mut().events = vec![key(egui::Key::ArrowDown)];
            h.step();
        }
        let now = h.state().now;
        h.state_mut().now = now + Duration::from_secs(3);
        h.run_steps(2);
        assert!(egui::Popup::is_id_open(&h.ctx, popup));
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "速さ");
        assert!(h.state().session.as_ref().unwrap().controls_until > h.state().now);
        let choice = h.get_by_label("10 枚/秒").rect();
        assert!(
            egui::AreaState::load(&h.ctx, popup)
                .unwrap()
                .rect()
                .contains_rect(choice)
        );
        assert_eq!(
            h.ctx.layer_id_at(choice.center()),
            Some(egui::LayerId::new(egui::Order::Foreground, popup))
        );
        h.input_mut().events = click_events(choice.center());
        h.run_steps(2);
        assert_eq!(h.state().session.as_ref().unwrap().fps, 10);
        assert!(!egui::Popup::is_id_open(&h.ctx, popup));
    }
}

#[test]
fn flipbook_actual_ui_slider_focus_and_bar_wheel_keep_local_ownership() {
    let mut h = harness();
    let slider = h.get_by_role_and_label(egui::accesskit::Role::Slider, "位置");
    let slider_center = slider.rect().center();
    slider.focus();
    h.step();
    h.input_mut().events = vec![key(egui::Key::ArrowRight)];
    h.step();
    // The slider advances once; a leaked fixed arrow would advance twice.
    assert!(matches!(
        h.state().session.as_ref().unwrap().playback,
        FlipbookPlayback::Paused { position: 1, .. }
    ));
    h.hover_at(slider_center);
    h.run_steps(2);
    h.input_mut().events = vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -30.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    }];
    h.step();
    assert!(matches!(
        h.state().session.as_ref().unwrap().playback,
        FlipbookPlayback::Paused { position: 1, .. }
    ));
    // Pointer control of the image remains usable after focusing a slider.
    let image = egui::pos2(500.0, 200.0);
    h.hover_at(image);
    h.run_steps(2);
    h.input_mut().events = click_events(image);
    h.step();
    assert!(matches!(
        h.state().session.as_ref().unwrap().playback,
        FlipbookPlayback::Playing { .. }
    ));
}

#[test]
fn flipbook_actual_ui_wheel_uses_remaining_events_and_consumes_the_scroll_tail() {
    for unit in [
        egui::MouseWheelUnit::Point,
        egui::MouseWheelUnit::Line,
        egui::MouseWheelUnit::Page,
    ] {
        for (delta, expected) in [(1.0, 4), (-1.0, 6)] {
            let mut h = harness();
            h.state_mut().session.as_mut().unwrap().playback = FlipbookPlayback::Paused {
                position: 5,
                cycle: 0,
            };
            h.hover_at(egui::pos2(500.0, 200.0));
            h.run_steps(2);
            for phase in [
                egui::TouchPhase::Start,
                egui::TouchPhase::Move,
                egui::TouchPhase::End,
            ] {
                h.input_mut().events = vec![egui::Event::MouseWheel {
                    unit,
                    delta: egui::vec2(0.0, delta),
                    modifiers: egui::Modifiers::NONE,
                    phase,
                    source: egui::MouseWheelSource::Unknown,
                }];
                h.step();
                let position = if phase == egui::TouchPhase::Start {
                    5
                } else {
                    expected
                };
                assert!(matches!(h.state().session.as_ref().unwrap().playback,
                    FlipbookPlayback::Paused { position: actual, .. } if actual == position));
                if phase == egui::TouchPhase::Move {
                    assert!(h.ctx.input(|input| {
                        input.smooth_scroll_delta == egui::Vec2::ZERO
                            && !input
                                .events
                                .iter()
                                .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
                    }));
                }
            }
            h.run_steps(3);
            assert!(matches!(h.state().session.as_ref().unwrap().playback,
                FlipbookPlayback::Paused { position, .. } if position == expected));
        }
    }
}

#[test]
fn flipbook_actual_ui_small_screen_close_is_visible() {
    let h = harness();
    for label in ["再生", "コマ戻し", "コマ送り", "×"] {
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(label).rect()),
            "{label}"
        );
    }
    for label in ["速さ", "モード", "順番"] {
        let combo = h
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
            .rect();
        let name = h
            .get_by_role_and_label(egui::accesskit::Role::Label, label)
            .rect();
        assert!(h.ctx.content_rect().contains_rect(combo));
        assert!(h.ctx.content_rect().contains_rect(name));
        assert!(
            name.right() < combo.left(),
            "{label} must precede its ComboBox"
        );
        assert!(
            name.top() < combo.bottom() && combo.top() < name.bottom(),
            "{label} must share a row with its ComboBox"
        );
    }
}

#[test]
fn flipbook_actual_ui_hidden_controls_return_on_pointer_movement_and_pause_info_expires() {
    let mut h = harness();
    let now = h.state().now;
    h.state_mut().now = now + Duration::from_secs(3);
    h.step();
    assert!(h.query_by_label("再生").is_none());
    assert!(!h.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains("frame_0.png"))));
    h.hover_at(egui::pos2(400.0, 200.0));
    h.step();
    h.get_by_label("再生");
    assert!(h.output().shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text().contains("frame_0.png"))));
}

#[test]
fn flipbook_actual_ui_first_output_is_opaque_and_paints_the_frame_before_presenting_it() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 3, now);
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1093.0, 614.0));
    let texture = state.frames[0].as_ref().unwrap().texture.id();
    for frame in 0..2 {
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                time: Some(frame as f64 / 60.0),
                ..Default::default()
            },
            |ui| {
                ui_flipbook(
                    ui.ctx(),
                    &mut state,
                    now,
                    [0; 3],
                    0,
                    1,
                    &mut Default::default(),
                );
            },
        );
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Rect(rect) if rect.rect == screen && rect.fill == egui::Color32::BLACK)));
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture && mesh.vertices.iter().all(|vertex| vertex.color == egui::Color32::WHITE))));
        assert_eq!(state.presentation.pending_present.unwrap().frame_index, 0);
        if frame == 0 {
            assert!(state.presentation.presented.is_none());
        } else {
            assert_eq!(state.presentation.presented.unwrap().frame_index, 0);
        }
        output.drop_without_applying_deltas();
    }
}

#[test]
fn flipbook_actual_ui_canvas_click_keeps_controls_and_popup_above_the_image() {
    let mut h = harness();
    let image = egui::pos2(500.0, 200.0);
    h.hover_at(image);
    h.run_steps(2);
    h.input_mut().events = click_events(image);
    h.run_steps(2);
    let close = h.get_by_label("×").rect().center();
    assert_eq!(
        h.ctx.layer_id_at(close),
        Some(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("flipbook_controls")
        ))
    );
    let combo = h
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "速さ")
        .rect()
        .center();
    h.hover_at(combo);
    h.run_steps(2);
    h.input_mut().events = click_events(combo);
    h.run_steps(2);
    let choice_rect = h.get_by_label("12 枚/秒").rect();
    let popup = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
    assert!(
        egui::AreaState::load(&h.ctx, popup)
            .unwrap()
            .rect()
            .contains_rect(choice_rect),
        "12 枚/秒 must be fully visible inside the popup"
    );
    let choice = choice_rect.center();
    let layer = h.ctx.layer_id_at(choice).unwrap();
    assert_eq!(layer.order, egui::Order::Foreground);
    assert_ne!(layer, canvas_layer());
    assert_ne!(layer.id, egui::Id::unique("flipbook_controls"));
    assert_eq!(
        Some(layer.id),
        egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT)
    );
    // Check paint order too: the non-interactive canvas is deliberately
    // excluded from hit-testing, but must still paint behind the controls.
    let texture = h.state().session.as_ref().unwrap().frames[0]
        .as_ref()
        .unwrap()
        .texture
        .id();
    let image_shape = h
        .output()
        .shapes
        .iter()
        .position(
            |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture),
        )
        .unwrap();
    let close_shape = h
        .output()
        .shapes
        .iter()
        .position(
            |shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "×"),
        )
        .unwrap();
    assert!(image_shape < close_shape);
}

#[test]
fn flipbook_actual_ui_all_control_popups_stay_above_controls_and_accept_repeated_selections() {
    for (label, choices) in [
        ("速さ", ["10 枚/秒", "12 枚/秒"]),
        ("モード", ["往復", "1 回"]),
        ("順番", ["逆順", "シャッフル"]),
    ] {
        let mut h = harness();
        for choice_label in choices {
            let combo = h
                .get_by_role_and_label(egui::accesskit::Role::ComboBox, label)
                .rect()
                .center();
            h.hover_at(combo);
            h.run_steps(2);
            h.input_mut().events = click_events(combo);
            h.run_steps(2);
            let popup = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT)
                .expect("clicking the ComboBox must open its popup");
            let choice_rect = h.get_by_label(choice_label).rect();
            assert!(
                egui::AreaState::load(&h.ctx, popup)
                    .unwrap()
                    .rect()
                    .contains_rect(choice_rect),
                "{label}: {choice_label} must be fully visible inside the popup"
            );
            let choice = choice_rect.center();
            assert_eq!(
                h.ctx.layer_id_at(choice),
                Some(egui::LayerId::new(egui::Order::Foreground, popup)),
                "{label}: {choice_label} must receive pointer input above the controls"
            );
            h.hover_at(choice);
            h.run_steps(2);
            h.input_mut().events = click_events(choice);
            h.run_steps(2);
            assert!(
                egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_none(),
                "selecting {choice_label} must close its popup"
            );
            let state = h.state().session.as_ref().unwrap();
            match label {
                "速さ" => assert_eq!(format!("{} 枚/秒", state.fps), choice_label),
                "モード" => assert_eq!(state.mode.label(), choice_label),
                "順番" => assert_eq!(state.order.label(), choice_label),
                _ => unreachable!(),
            }
        }
    }
}

#[test]
fn flipbook_actual_ui_small_screen_speed_popup_shows_all_sixteen_choices_without_scrolling() {
    let mut h = harness();
    let area_size_before = h.ctx.style_of(h.ctx.theme()).spacing.default_area_size;
    let combo = h
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "速さ")
        .rect();
    h.hover_at(combo.center());
    h.run_steps(2);
    h.input_mut().events = click_events(combo.center());
    h.run_steps(2);
    let popup = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
    let area = egui::AreaState::load(&h.ctx, popup).unwrap();
    let rect = area.rect();
    assert!(area.interactable);
    assert!(h.ctx.content_rect().contains_rect(rect));
    assert!(
        rect.bottom() <= combo.top(),
        "popup must open above the controls"
    );
    assert_eq!(
        h.ctx.style_of(h.ctx.theme()).spacing.default_area_size,
        area_size_before,
        "the popup sizing override must not leak to other Areas"
    );
    assert_eq!(FLIPBOOK_SPEEDS.len(), 16);
    for speed in FLIPBOOK_SPEEDS {
        let label = format!("{speed} 枚/秒");
        let choice = h.get_by_label(&label).rect();
        assert!(
            rect.contains_rect(choice),
            "{label}: {choice:?} outside {rect:?}"
        );
        assert_eq!(
            h.ctx.layer_id_at(choice.center()),
            Some(egui::LayerId::new(egui::Order::Foreground, popup)),
            "{label} must be reachable without scrolling"
        );
    }
}

#[test]
fn flipbook_actual_ui_speed_popup_is_limited_to_available_height_on_a_short_screen() {
    let mut h = harness_with_size(egui::vec2(1093.0, 360.0));
    let combo = h
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "速さ")
        .rect();
    h.hover_at(combo.center());
    h.run_steps(2);
    h.input_mut().events = click_events(combo.center());
    h.run_steps(2);
    let popup = egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).unwrap();
    let area = egui::AreaState::load(&h.ctx, popup).unwrap();
    assert!(area.interactable);
    assert!(h.ctx.content_rect().contains_rect(area.rect()));
    assert!(area.rect().bottom() <= combo.top());
}

#[test]
fn flipbook_user_close_before_any_frame_is_presented_does_not_choose_an_unseen_item() {
    let mut app = crate::app::setup_app_for_test();
    app.items = (0..3)
        .map(|index| crate::grid_item::GridItem::Image(format!("frame_{index}.png").into()))
        .collect();
    app.items_generation = 1;
    app.move_grid_cursor(Some(2), GridCursorIntent::Automatic);
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 3, now);
    state.frames = (0..3).map(|_| None).collect();
    state.presentation.plan = Some(state.at(0));
    app.flipbook = Some(FlipbookSession(Box::new(state)));
    app.close_flipbook(FlipbookCloseReason::UserClose);
    assert_eq!(app.selected, Some(2));
    assert!(app.flipbook.is_none());
}

#[test]
fn flipbook_actual_ui_enter_for_stack_or_stale_item_stays_paused_with_notice() {
    for position in [None, Some((2, 2))] {
        let mut h = harness();
        play_at_two(&mut h);
        let now = h.state().now;
        Arc::make_mut(&mut h.state_mut().session.as_mut().unwrap().specs)[2].grid_position =
            position;
        h.state_mut().now = now + Duration::from_millis(550);
        h.input_mut().events = vec![key(egui::Key::Enter)];
        h.step();
        assert_paused_on_two(&h);
        assert!(h.state().close.is_none());
        let notice = h.state().session.as_ref().unwrap().notice.unwrap();
        assert_eq!(notice.0, "この画像は一覧から開けません");
        assert_eq!(notice.1, h.state().now + Duration::from_secs(2));
    }
}

#[test]
fn flipbook_actual_ui_preparing_paints_source_zero_even_with_reverse_or_shuffle() {
    for order in [FlipbookOrder::Reverse, FlipbookOrder::Shuffle] {
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut state = ready_session_for_test(&ctx, 3, now);
        state.order = order;
        state.frames[1] = None;
        state.frames[2] = None;
        let (_tx, rx) = std::sync::mpsc::sync_channel(8);
        state.preparation = Preparation::Loading {
            worker: worker::Connection {
                rx,
                cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
            completed: 1,
            failed: 0,
            purpose: PreparePurpose::Open,
            pass: vec![PassSlot::Ready, PassSlot::Pending, PassSlot::Pending],
            started: now,
        };
        let texture = state.frames[0].as_ref().unwrap().texture.id();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1093.0, 614.0),
                )),
                ..Default::default()
            },
            |ui| {
                ui_flipbook(
                    ui.ctx(),
                    &mut state,
                    now,
                    [0; 3],
                    0,
                    1,
                    &mut Default::default(),
                );
            },
        );
        assert_eq!(state.presentation.plan.unwrap().frame_index, 0);
        assert!(output.shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Mesh(mesh) if mesh.texture_id == texture)
        ));
        output.drop_without_applying_deltas();
    }
}
