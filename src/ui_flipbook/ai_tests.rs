//! AI preparation state transitions use fake result channels and headless textures.
use super::*;
use egui_kittest::{Harness, kittest::Queryable};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};

fn connection() -> (worker::Connection, Sender<worker::Event>, Arc<AtomicBool>) {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    (
        worker::Connection {
            rx,
            cancel: cancel.clone(),
        },
        tx,
        cancel,
    )
}

fn begin_switch(
    state: &mut Session,
    ctx: &egui::Context,
    now: Instant,
) -> (Sender<worker::Event>, Arc<AtomicBool>) {
    let Preparation::Requested { purpose, started } = state.preparation else {
        panic!("a switch request must own preparation before a worker starts");
    };
    assert_eq!(started, now);
    let (worker, tx, cancel) = connection();
    state.begin_preparation(ctx, purpose, started, worker);
    (tx, cancel)
}

fn ready(index: usize) -> worker::Event {
    worker::Event::FrameReady {
        index,
        image: egui::ColorImage::filled([1, 1], egui::Color32::LIGHT_BLUE),
        source_size: [10 + index as u32, 20],
    }
}

fn complete(state: &mut Session, ctx: &egui::Context, now: Instant) -> PollResult {
    let (tx, _) = begin_switch(state, ctx, now);
    for index in 0..state.specs.len() {
        tx.send(ready(index)).unwrap();
    }
    drop(tx);
    let mut result = None;
    let output = ctx.run_pass(Default::default(), |ctx| {
        result = Some(state.poll(ctx, now))
    });
    output.drop_without_applying_deltas();
    result.unwrap()
}

struct Fixture {
    state: Option<Session>,
    now: Instant,
    count: usize,
    discard_once: bool,
    closes: Vec<Option<FlipbookCloseReason>>,
}

fn harness(count: usize) -> Harness<'static, Fixture> {
    let mut h = crate::test_ui::builder()
        .with_size(egui::vec2(1093.0, 614.0))
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
            crate::keyboard_input::install_pass_input_ownership_policy(ctx);
        })
        .build_ui_state(
            |ui, fixture: &mut Fixture| {
                let state = fixture.state.get_or_insert_with(|| {
                    let mut state = ready_session_for_test(ui.ctx(), fixture.count, fixture.now);
                    state.ai_available = true;
                    state
                });
                if fixture.discard_once {
                    fixture.discard_once = false;
                    ui.ctx().request_discard("AI preparation Escape replay");
                }
                fixture.closes.push(ui_flipbook(
                    ui.ctx(),
                    state,
                    fixture.now,
                    [0; 3],
                    0,
                    1,
                    &mut Default::default(),
                ));
            },
            Fixture {
                state: None,
                now: Instant::now(),
                count,
                discard_once: false,
                closes: Vec::new(),
            },
        );
    h.run_steps(4);
    h
}

fn click(h: &mut Harness<'_, Fixture>, label: &str) {
    let pos = h.get_by_label(label).rect().center();
    click_at(h, pos);
}

fn click_at(h: &mut Harness<'_, Fixture>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.run_steps(2);
    h.input_mut().events = vec![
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
    h.run_steps(2);
}

fn key(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}

#[cfg(windows)]
fn native_escape() {
    crate::key_input::set_test_routed_frame(vec![crate::key_input::KeyEdge {
        operation_id: crate::key_input::KeyOperationId::unassigned(),
        source_hwnd: 0,
        source_viewport: egui::ViewportId::ROOT,
        virtual_key: crate::keymap::KeyName::from_egui(egui::Key::Escape)
            .unwrap()
            .to_vk(),
        scan_code: 0,
        extended: false,
        pressed: true,
        repeat: false,
        ctrl: false,
        shift: false,
        alt: false,
    }]);
}

#[test]
fn flipbook_ai_actual_toggle_pauses_presented_and_resumes_even_from_paused() {
    for was_playing in [false, true] {
        let mut h = harness(4);
        let now = h.state().now;
        let state = h.state_mut().state.as_mut().unwrap();
        state.playback = if was_playing {
            FlipbookPlayback::Playing {
                anchor_step: 2,
                anchor_time: now,
            }
        } else {
            FlipbookPlayback::Paused {
                position: 2,
                cycle: 0,
            }
        };
        h.run_steps(2);
        assert_eq!(
            h.state()
                .state
                .as_ref()
                .unwrap()
                .presentation
                .presented
                .unwrap()
                .frame_index,
            2
        );
        click(&mut h, "AI 拡大");
        let ctx = h.ctx.clone();
        let state = h.state_mut().state.as_mut().unwrap();
        assert!(matches!(
            state.playback,
            FlipbookPlayback::Paused {
                position: 2,
                cycle: 0
            }
        ));
        assert!(matches!(state.preparation, Preparation::Requested {
            purpose: PreparePurpose::Switch { target: FrameVariant::AiUpscaled, resume }, ..
        } if resume == was_playing));
        assert!(!complete(state, &ctx, now).fatal);
        assert_eq!(state.variant, FrameVariant::AiUpscaled);
        assert!(matches!(state.playback, FlipbookPlayback::Playing { .. }));
        assert_eq!(state.at(state.step(now)).frame_index, 2);
    }
}

#[test]
fn flipbook_ai_actual_off_toggle_restores_previous_playback_state() {
    for was_playing in [false, true] {
        let mut h = harness(4);
        let now = h.state().now;
        let state = h.state_mut().state.as_mut().unwrap();
        state.variant = FrameVariant::AiUpscaled;
        state.playback = if was_playing {
            FlipbookPlayback::Playing {
                anchor_step: 1,
                anchor_time: now,
            }
        } else {
            FlipbookPlayback::Paused {
                position: 1,
                cycle: 0,
            }
        };
        h.run_steps(2);
        click(&mut h, "AI 拡大");
        let ctx = h.ctx.clone();
        let state = h.state_mut().state.as_mut().unwrap();
        assert!(matches!(state.preparation, Preparation::Requested {
            purpose: PreparePurpose::Switch { target: FrameVariant::Original, resume }, ..
        } if resume == was_playing));
        assert!(!complete(state, &ctx, now).fatal);
        assert_eq!(state.variant, FrameVariant::Original);
        assert_eq!(
            matches!(state.playback, FlipbookPlayback::Playing { .. }),
            was_playing
        );
        assert_eq!(state.at(state.step(now)).frame_index, 1);
    }
}

#[test]
fn flipbook_ai_cancel_button_cancels_worker_and_restores_paused_original() {
    let mut h = harness(4);
    let ctx = h.ctx.clone();
    let now = h.state().now;
    let state = h.state_mut().state.as_mut().unwrap();
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (_tx, cancel) = begin_switch(state, &ctx, now);
    h.run_steps(2);
    click(&mut h, "キャンセル");
    assert!(cancel.load(Ordering::Relaxed));
    let state = h.state_mut().state.as_mut().unwrap();
    assert!(matches!(
        state.preparation,
        Preparation::Requested {
            purpose: PreparePurpose::Switch {
                target: FrameVariant::Original,
                resume: false
            },
            ..
        }
    ));
    assert!(!complete(state, &ctx, now).fatal);
    assert_eq!(state.variant, FrameVariant::Original);
    assert!(matches!(state.playback, FlipbookPlayback::Paused { .. }));
}

#[test]
fn flipbook_ai_escape_both_deliveries_and_discard_restore_without_closing() {
    let _input = crate::key_input::lock_test_input();
    #[cfg(windows)]
    let deliveries = [(true, false), (false, true), (true, true)];
    #[cfg(not(windows))]
    let deliveries = [(true, false)];
    for (egui_delivery, native_delivery) in deliveries {
        let mut h = harness(4);
        let ctx = h.ctx.clone();
        let now = h.state().now;
        let state = h.state_mut().state.as_mut().unwrap();
        state.request_switch(FrameVariant::AiUpscaled, now);
        let (_tx, cancel) = begin_switch(state, &ctx, now);
        h.run_steps(2);
        h.state_mut().closes.clear();
        h.state_mut().discard_once = true;
        h.ctx
            .memory_mut(|memory| memory.request_focus(egui::Id::unique("ai-cancel-focus")));
        if egui_delivery {
            h.input_mut().events = vec![key(egui::Key::Escape)];
        }
        #[cfg(windows)]
        if native_delivery {
            native_escape();
        }
        #[cfg(not(windows))]
        let _ = native_delivery;
        h.step();
        assert!(
            h.state().closes.len() >= 2,
            "discard must replay the UI pass"
        );
        assert!(h.state().closes.iter().all(Option::is_none));
        assert!(cancel.load(Ordering::Relaxed));
        assert!(!h.ctx.input(|input| input.key_pressed(egui::Key::Escape)));
        #[cfg(windows)]
        assert!(!crate::key_input::pressed_key_down(
            egui::ViewportId::ROOT,
            |edge| edge.virtual_key == 0x1b
        ));
        assert!(matches!(
            h.state().state.as_ref().unwrap().preparation,
            Preparation::Requested {
                purpose: PreparePurpose::Switch {
                    target: FrameVariant::Original,
                    resume: false
                },
                ..
            }
        ));
    }
}

#[test]
fn flipbook_ai_failure_reports_reason_and_cancels_before_original_restore() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 4, now);
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (tx, cancel) = begin_switch(&mut state, &ctx, now);
    tx.send(worker::Event::AiFailed {
        message: "injected inference failure".into(),
    })
    .unwrap();
    let result = state.poll(&ctx, now);
    assert!(!result.fatal);
    assert_eq!(
        result.ai_error.as_deref(),
        Some("injected inference failure")
    );
    assert!(cancel.load(Ordering::Relaxed));
    assert!(matches!(
        state.preparation,
        Preparation::Requested {
            purpose: PreparePurpose::Switch {
                target: FrameVariant::Original,
                resume: false
            },
            ..
        }
    ));
    assert!(!complete(&mut state, &ctx, now).fatal);
    assert!(matches!(state.playback, FlipbookPlayback::Paused { .. }));
    assert_eq!(state.variant, FrameVariant::Original);
}

#[test]
fn flipbook_ai_preparation_blocks_navigation_controls_export_and_disabled_ai() {
    let mut h = harness(4);
    let slider_point = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "位置")
        .rect()
        .center();
    h.state_mut().state.as_mut().unwrap().ai_available = false;
    h.run_steps(2);
    click(&mut h, "AI 拡大");
    assert!(matches!(
        h.state().state.as_ref().unwrap().preparation,
        Preparation::Ready
    ));
    let now = h.state().now;
    h.state_mut()
        .state
        .as_mut()
        .unwrap()
        .request_switch(FrameVariant::AiUpscaled, now);
    h.run_steps(2);
    for label in ["AI 拡大", "書き出し…"] {
        click(&mut h, label);
    }
    for point in [slider_point, egui::pos2(850.0, 200.0)] {
        click_at(&mut h, point);
    }
    h.input_mut().events = vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -30.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    }];
    h.step();
    for pressed in [
        egui::Key::Space,
        egui::Key::ArrowLeft,
        egui::Key::ArrowRight,
        egui::Key::Home,
        egui::Key::End,
        egui::Key::ArrowUp,
        egui::Key::ArrowDown,
        egui::Key::Enter,
    ] {
        h.input_mut().events = vec![key(pressed)];
        h.step();
        assert_eq!(h.state().closes.last(), Some(&None));
    }
    let state = h.state().state.as_ref().unwrap();
    assert!(h.state().closes.iter().all(Option::is_none));
    assert!(matches!(
        state.preparation,
        Preparation::Requested {
            purpose: PreparePurpose::Switch {
                target: FrameVariant::AiUpscaled,
                ..
            },
            ..
        }
    ));
    assert!(matches!(
        state.playback,
        FlipbookPlayback::Paused {
            position: 0,
            cycle: 0
        }
    ));
    assert_eq!(state.fps, DEFAULT_FLIPBOOK_FPS);
    assert_eq!(state.mode, FlipbookMode::Loop);
    assert_eq!(state.order, FlipbookOrder::List);
    assert!(state.export.is_none());
}

#[test]
fn flipbook_ai_failed_pass_and_disconnect_remove_old_textures_specs_and_sizes() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 5, now);
    let old_ids: Vec<_> = state
        .frames
        .iter()
        .map(|frame| frame.as_ref().unwrap().texture.id())
        .collect();
    state.presentation.presented = Some(state.at(3));
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (tx, _) = begin_switch(&mut state, &ctx, now);
    tx.send(ready(0)).unwrap();
    tx.send(worker::Event::FrameFailed {
        index: 1,
        message: "injected decode failure".into(),
    })
    .unwrap();
    tx.send(ready(3)).unwrap();
    drop(tx); // Slots 2 and 4 still contain old textures, but this pass failed.
    let result = state.poll(&ctx, now);
    assert!(!result.fatal);
    assert!(
        result
            .messages
            .iter()
            .any(|message| message.contains("3 枚"))
    );
    assert_eq!(state.specs.len(), 2);
    assert_eq!(state.frames.len(), 2);
    assert_eq!(state.specs[0].display_name, "frame_0.png");
    assert_eq!(state.specs[1].display_name, "frame_3.png");
    assert_eq!(state.frames[1].as_ref().unwrap().source_size, [13, 20]);
    assert_eq!(state.presentation.presented.unwrap().frame_index, 1);
    assert_eq!(state.at(state.step(now)).frame_index, 1);
    for id in old_ids {
        assert!(ctx.tex_manager().read().meta(id).is_none());
    }
}

#[test]
fn flipbook_ai_failed_pass_with_fewer_than_two_survivors_is_fatal() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 3, now);
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (tx, _) = begin_switch(&mut state, &ctx, now);
    tx.send(ready(0)).unwrap();
    drop(tx);
    let result = state.poll(&ctx, now);
    assert!(result.fatal);
    assert_eq!(state.frames.len(), 1);
    assert!(
        result
            .messages
            .iter()
            .any(|message| message.contains("2 枚未満"))
    );
}

#[test]
fn flipbook_ai_replacements_free_old_ids_and_share_upload_budget_across_passes() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 12, now);
    let old_ids: Vec<_> = state
        .frames
        .iter()
        .map(|frame| frame.as_ref().unwrap().texture.id())
        .collect();
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (tx, _) = begin_switch(&mut state, &ctx, now);
    for index in 0..12 {
        tx.send(ready(index)).unwrap();
    }
    ctx.tex_manager().write().take_delta().clear();
    let allocated_before = ctx.tex_manager().read().allocated().count();
    assert!(!state.poll(&ctx, now).fatal);
    assert_eq!(state.upload.count, UPLOAD_FRAMES);
    assert_eq!(state.upload.bytes, UPLOAD_FRAMES * 4);
    let mut delta = ctx.tex_manager().write().take_delta();
    let uploaded = delta.set.len();
    let freed = delta.free.len();
    let old_ids_freed = old_ids[..UPLOAD_FRAMES]
        .iter()
        .all(|id| delta.free.contains(id));
    delta.clear(); // This headless test inspects deltas without a renderer.
    assert_eq!(uploaded, UPLOAD_FRAMES);
    assert_eq!(freed, UPLOAD_FRAMES);
    assert!(old_ids_freed);
    assert_eq!(
        ctx.tex_manager().read().allocated().count(),
        allocated_before
    );
    assert!(ctx.tex_manager().read().allocated().count() <= allocated_before + state.upload.count);
    state.poll(&ctx, now); // Discard/retry poll shares the same output-frame budget.
    assert_eq!(state.upload.count, UPLOAD_FRAMES);
    let mut delta = ctx.tex_manager().write().take_delta();
    let no_uploads_or_frees = delta.is_empty();
    delta.clear();
    assert!(no_uploads_or_frees);
    assert!(matches!(
        state.preparation,
        Preparation::Loading {
            completed: UPLOAD_FRAMES,
            ..
        }
    ));
}

#[test]
fn flipbook_ai_byte_budget_has_only_the_first_frame_exception() {
    let ctx = egui::Context::default();
    // Exercise a >32 MiB upload without hitting the default 2048-side limit.
    ctx.input_mut(|input| input.max_texture_side = 4096);
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 3, now);
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (tx, _) = begin_switch(&mut state, &ctx, now);
    state.max_frame_bytes = UPLOAD_BYTES + 4;
    tx.send(worker::Event::FrameReady {
        index: 0,
        source_size: [4096, 2049],
        image: egui::ColorImage::filled([4096, 2049], egui::Color32::BLACK),
    })
    .unwrap();
    tx.send(ready(1)).unwrap();
    state.poll(&ctx, now);
    assert_eq!(state.upload.count, 1);
    assert!(state.upload.bytes > UPLOAD_BYTES);
    state.poll(&ctx, now);
    assert_eq!(state.upload.count, 1);
    assert!(matches!(
        state.preparation,
        Preparation::Loading { completed: 1, .. }
    ));
}

#[test]
fn flipbook_ai_eta_threshold_and_original_restore_visibility_use_actual_renderer() {
    assert_eq!(
        ai_remaining_text(Duration::from_secs(120), 9, 40),
        Some("残り時間を計算中".into())
    );
    assert_eq!(
        ai_remaining_text(Duration::from_secs(120), 10, 40),
        Some("残り約 6 分".into())
    );
    assert_eq!(ai_remaining_text(Duration::from_secs(120), 40, 40), None);
    let mut h = harness(40);
    let ctx = h.ctx.clone();
    let now = h.state().now;
    let state = h.state_mut().state.as_mut().unwrap();
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (_tx, _) = begin_switch(state, &ctx, now);
    h.state_mut().now = now + Duration::from_secs(120);
    if let Preparation::Loading { completed, .. } =
        &mut h.state_mut().state.as_mut().unwrap().preparation
    {
        *completed = 9;
    }
    h.run_steps(2);
    h.get_by_label("残り時間を計算中");
    if let Preparation::Loading { completed, .. } =
        &mut h.state_mut().state.as_mut().unwrap().preparation
    {
        *completed = 10;
    }
    h.run_steps(2);
    h.get_by_label("残り約 6 分");
    if let Preparation::Loading { completed, .. } =
        &mut h.state_mut().state.as_mut().unwrap().preparation
    {
        *completed = 40;
    }
    h.run_steps(2);
    assert!(h.query_by_label("残り約 6 分").is_none());
    h.state_mut()
        .state
        .as_mut()
        .unwrap()
        .cancel_preparation(now);
    h.run_steps(2);
    assert!(h.query_by_label("残り時間を計算中").is_none());
    assert!(h.query_by_label("キャンセル").is_none());
    h.get_by_label("×");
}

#[test]
fn flipbook_ai_switch_completion_waits_for_next_output_frame_and_preserves_presentation() {
    let ctx = egui::Context::default();
    let now = Instant::now();
    let mut state = ready_session_for_test(&ctx, 3, now);
    let shown = state.at(2);
    let pending = state.at(1);
    state.presentation.presented = Some(shown);
    state.request_switch(FrameVariant::AiUpscaled, now);
    let (tx, _) = begin_switch(&mut state, &ctx, now);
    for index in 0..3 {
        tx.send(ready(index)).unwrap();
    }
    let output = ctx.run_pass(Default::default(), |ctx| {
        state.presentation.begin(ctx.cumulative_frame_nr());
        state.presentation.plan = Some(shown);
        state.presentation.pending_present = Some(pending);
        assert!(!state.poll(ctx, now).fatal);
        assert!(matches!(
            state.preparation,
            Preparation::Loading { completed: 3, .. }
        ));
        assert_eq!(state.presentation.plan, Some(shown));
        assert_eq!(state.presentation.presented, Some(shown));
        assert_eq!(state.presentation.pending_present, Some(pending));
    });
    output.drop_without_applying_deltas();
    assert!(!state.poll(&ctx, now).fatal);
    assert!(matches!(state.preparation, Preparation::Ready));
    assert_eq!(state.presentation.presented, Some(shown));
    assert_eq!(state.presentation.pending_present, Some(pending));
    assert_eq!(state.at(state.step(now)).frame_index, shown.frame_index);
}

#[test]
fn flipbook_ai_transparent_materials_follow_background_independently_of_fullscreen_ai() {
    let mut app = crate::app::setup_app_for_test();
    for background in [0, 1, 2] {
        app.fs_transparent_bg_mode = background;
        for enabled in [false, true] {
            app.settings.ai_upscale_enabled = enabled;
            app.ai_upscale_enabled = enabled;
            assert_eq!(
                app.flipbook_ai_materials().policy.transparent_bg_mode,
                u8::from(background == 1),
                "background={background}, fullscreen AI={enabled}",
            );
        }
    }
}

#[test]
fn flipbook_ai_all_close_reasons_cancel_the_owned_preparation_worker() {
    for reason in [
        FlipbookCloseReason::UserClose,
        FlipbookCloseReason::OpenInViewer,
        FlipbookCloseReason::PrepareFailed,
        FlipbookCloseReason::RemoteAcquired,
        FlipbookCloseReason::AppExit,
    ] {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        let now = Instant::now();
        let mut state = ready_session_for_test(&ctx, 3, now);
        for spec in Arc::make_mut(&mut state.specs) {
            spec.grid_position = None;
        }
        state.request_switch(FrameVariant::AiUpscaled, now);
        let (_tx, cancel) = begin_switch(&mut state, &ctx, now);
        app.flipbook = Some(FlipbookSession(Box::new(state)));
        app.close_flipbook(reason);
        assert!(app.flipbook.is_none());
        assert!(
            cancel.load(Ordering::Relaxed),
            "{reason:?} retained its worker"
        );
    }
}
