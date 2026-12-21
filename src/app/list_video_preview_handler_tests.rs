//! Headless calls through the real grid preview admission and hit-test boundary.
//! Paths are inert; every synthetic dwell is shorter than the decoder-start threshold.
use super::App;
use super::tests::{
    AiRuntimeFixture,
    phase_c_support::{AppTestEnv, setup_app_with_ai_runtime},
};
use crate::{grid_item::GridItem, settings::GridViewMode};
use std::time::{Duration, Instant};

const POINTER: egui::Pos2 = egui::pos2(45.0, 45.0);
const ORIGIN: egui::Pos2 = egui::pos2(20.0, 20.0);
const CELL: egui::Vec2 = egui::vec2(100.0, 100.0);

fn fixture() -> AppTestEnv {
    let mut env = setup_app_with_ai_runtime(AiRuntimeFixture::NotStarted);
    env.window_visible = true;
    env.settings.thumb_video_hover_preview = true;
    env.settings.grid_view_mode = GridViewMode::Thumbnail;
    env.show_whats_new = false;
    env.show_mouse_nav_migration_prompt = false;
    env.network_data_dir_notice = None;
    env.items = vec![GridItem::Video(env.tmp.path().join("not-created.mp4"))];
    env.visible_indices = vec![0];
    env.last_prefetch_scroll_at = None;
    env.last_scroll_event_at = None;
    assert!(!env.any_dialog_open());
    assert!(env.grid_item_input_allowed());
    env
}

fn input(events: Vec<egui::Event>) -> egui::RawInput {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400.0, 300.0),
        )),
        focused: true,
        events,
        ..Default::default()
    };
    let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
    viewport.focused = Some(true);
    viewport.minimized = Some(false);
    viewport.occluded = Some(false);
    input
}

fn movement() -> Vec<egui::Event> {
    vec![egui::Event::PointerMoved(POINTER)]
}

#[derive(Clone, Copy)]
enum Hit {
    Cell,
    Elsewhere,
    Missing,
}

fn frame(
    app: &mut App,
    ctx: &egui::Context,
    input: egui::RawInput,
    now: Instant,
    hit: Hit,
    scrolling: bool,
    touch: bool,
    clip: Option<egui::Rect>,
) {
    ctx.run_ui(input, |ui| {
        if let Some(clip) = clip {
            ui.set_clip_rect(clip);
        }
        app.service_list_video_preview(ui, ORIGIN, 1, CELL, scrolling, touch, now);
        let rect = match hit {
            Hit::Cell => egui::Rect::from_min_size(ORIGIN, CELL),
            Hit::Elsewhere => egui::Rect::from_min_size(egui::pos2(240.0, 200.0), CELL),
            Hit::Missing => return,
        };
        ui.interact(rect, ui.scope_id().with(0usize), egui::Sense::click());
    })
    .drop_without_applying_deltas();
}

fn prime(app: &mut App, ctx: &egui::Context, now: Instant) {
    app.list_video_preview.cancel("test_reset");
    frame(
        app,
        ctx,
        input(movement()),
        now,
        Hit::Cell,
        false,
        false,
        None,
    );
    assert!(app.list_video_preview.test_motion().is_some());
    frame(
        app,
        ctx,
        input(vec![]),
        now + Duration::from_millis(1),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_eq!(app.list_video_preview.test_state(), "dwelling");
}

fn assert_cancelled(app: &App, case: &str) {
    assert_eq!(app.list_video_preview.test_state(), "idle", "{case}");
    assert!(app.list_video_preview.test_motion().is_none(), "{case}");
    assert!(
        app.list_video_preview.test_last_service_pass().is_some(),
        "{case}"
    );
}

#[test]
fn list_video_preview_handler_first_hit_waits_and_retains_motion_without_restarting_dwell() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    let now = Instant::now();
    frame(
        &mut app,
        &ctx,
        input(movement()),
        now,
        Hit::Missing,
        false,
        false,
        None,
    );
    assert_eq!(app.list_video_preview.test_state(), "idle");
    let mark = app.list_video_preview.test_motion().unwrap();
    assert_eq!(mark.0.idx, 0);
    assert_eq!(mark.0.items_generation, app.items_generation);
    assert_eq!(mark.1, now);
    // Several unknown-response passes retain the original motion, rather than
    // requiring another physical movement or resetting the dwell clock.
    frame(
        &mut app,
        &ctx,
        input(vec![]),
        now + Duration::from_millis(40),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_eq!(app.list_video_preview.test_motion(), Some(mark.clone()));
    frame(
        &mut app,
        &ctx,
        input(vec![]),
        now + Duration::from_millis(80),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_eq!(app.list_video_preview.test_state(), "dwelling");
    assert_eq!(app.list_video_preview.test_motion(), Some(mark));
    frame(
        &mut app,
        &ctx,
        input(movement()),
        now + Duration::from_millis(100),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_eq!(
        app.list_video_preview.test_motion().unwrap().1,
        now + Duration::from_millis(100)
    );
}

#[test]
fn list_video_preview_handler_admission_rejections_cancel_existing_dwell() {
    let mut app = fixture();
    let now = Instant::now();
    for case in [
        "disabled",
        "details",
        "root_hidden",
        "minimized",
        "occluded",
        "unfocused",
        "unknown_focus",
        "modal",
        "external_drag",
        "touch",
        "scrolling",
        "prefetch_recent",
        "scroll_recent",
        "wheel",
    ] {
        let ctx = egui::Context::default();
        prime(&mut app, &ctx, now);
        let mut raw = input(vec![]);
        match case {
            "disabled" => app.settings.thumb_video_hover_preview = false,
            "details" => app.settings.grid_view_mode = GridViewMode::Details,
            "root_hidden" => app.window_visible = false,
            "minimized" => {
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .minimized = Some(true)
            }
            "occluded" => {
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .occluded = Some(true)
            }
            "unfocused" => {
                raw.focused = false;
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .focused = Some(false);
            }
            "unknown_focus" => {
                raw.viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .focused = None
            }
            "modal" => app.show_about_dialog = true,
            "external_drag" => app.main_drop.borrow_mut().external_drag_active = true,
            "prefetch_recent" => app.last_prefetch_scroll_at = Some(now),
            "scroll_recent" => app.last_scroll_event_at = Some(now),
            "wheel" => raw.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, 1.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            }),
            "touch" | "scrolling" => {}
            _ => unreachable!(),
        }
        frame(
            &mut app,
            &ctx,
            raw,
            now + Duration::from_millis(2),
            Hit::Cell,
            case == "scrolling",
            case == "touch",
            None,
        );
        assert_cancelled(&app, case);
        app.settings.thumb_video_hover_preview = true;
        app.settings.grid_view_mode = GridViewMode::Thumbnail;
        app.window_visible = true;
        app.show_about_dialog = false;
        app.main_drop.borrow_mut().external_drag_active = false;
        app.last_prefetch_scroll_at = None;
        app.last_scroll_event_at = None;
    }
}

#[test]
fn list_video_preview_handler_shared_grid_input_barrier_cancels_dwell() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    let now = Instant::now();
    prime(&mut app, &ctx, now);
    let view = std::sync::Arc::new(crate::filename_stack::StackView::build(
        app.tmp.path().to_path_buf(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        app.settings.stack_separator,
        app.settings.sort_order,
    ));
    app.stack_view = Some(std::sync::Arc::clone(&view));
    app.stack_return_state = Some(crate::filename_stack_ui::StackReturnState::Refreshing { view });
    assert!(
        !app.any_dialog_open(),
        "exercise the grid gate independently of modal admission"
    );
    assert!(!app.grid_item_input_allowed());
    frame(
        &mut app,
        &ctx,
        input(vec![]),
        now + Duration::from_millis(2),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_cancelled(&app, "grid input owner");
    app.stack_return_state = None;
    app.stack_view = None;
}

#[test]
fn list_video_preview_handler_every_mouse_button_and_same_frame_click_cancel_dwell() {
    let mut app = fixture();
    let now = Instant::now();
    for button in [
        egui::PointerButton::Primary,
        egui::PointerButton::Secondary,
        egui::PointerButton::Middle,
        egui::PointerButton::Extra1,
        egui::PointerButton::Extra2,
    ] {
        for released in [false, true] {
            let ctx = egui::Context::default();
            prime(&mut app, &ctx, now);
            let mut events = vec![egui::Event::PointerButton {
                pos: POINTER,
                button,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }];
            if released {
                events.push(egui::Event::PointerButton {
                    pos: POINTER,
                    button,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            frame(
                &mut app,
                &ctx,
                input(events),
                now + Duration::from_millis(2),
                Hit::Cell,
                false,
                false,
                None,
            );
            assert_cancelled(&app, "mouse button");
        }
    }
}

#[test]
fn list_video_preview_handler_item_geometry_clip_and_false_response_cancel_dwell() {
    let mut app = fixture();
    let now = Instant::now();
    for case in [
        "image",
        "missing_item",
        "missing_visible",
        "before_origin",
        "next_column",
        "next_row",
        "cell_margin",
        "pointer_gone",
        "clip",
        "response_false",
    ] {
        let ctx = egui::Context::default();
        prime(&mut app, &ctx, now);
        let mut events = vec![];
        let mut clip = None;
        match case {
            "image" => app.items[0] = GridItem::Image(app.tmp.path().join("not-created.jpg")),
            "missing_item" => app.visible_indices[0] = 999,
            "missing_visible" => app.visible_indices.clear(),
            "before_origin" => events.push(egui::Event::PointerMoved(egui::pos2(19.0, 45.0))),
            "next_column" => events.push(egui::Event::PointerMoved(egui::pos2(145.0, 45.0))),
            "next_row" => events.push(egui::Event::PointerMoved(egui::pos2(45.0, 145.0))),
            "cell_margin" => events.push(egui::Event::PointerMoved(egui::pos2(21.0, 45.0))),
            "pointer_gone" => events.push(egui::Event::PointerGone),
            "clip" => clip = Some(egui::Rect::from_min_size(egui::pos2(200.0, 200.0), CELL)),
            "response_false" => {
                // Replace the previous-pass widget at the same id with one
                // that does not cover the pointer; geometric cell hit alone
                // must never bypass Response::hovered().
                ctx.run_ui(input(vec![]), |ui| {
                    ui.interact(
                        egui::Rect::from_min_size(egui::pos2(240.0, 200.0), CELL),
                        ui.scope_id().with(0usize),
                        egui::Sense::click(),
                    );
                })
                .drop_without_applying_deltas();
            }
            _ => unreachable!(),
        }
        frame(
            &mut app,
            &ctx,
            input(events),
            now + Duration::from_millis(2),
            Hit::Elsewhere,
            false,
            false,
            clip,
        );
        assert_cancelled(&app, case);
        app.items = vec![GridItem::Video(app.tmp.path().join("not-created.mp4"))];
        app.visible_indices = vec![0];
    }
}

#[test]
fn list_video_preview_handler_scroll_cooldown_boundary_accepts_fresh_motion() {
    let mut app = fixture();
    let now = Instant::now();
    for prefetch in [false, true] {
        for elapsed in [299, 300, 301] {
            let ctx = egui::Context::default();
            app.list_video_preview.cancel("test_reset");
            let stamp = now - Duration::from_millis(elapsed);
            app.last_prefetch_scroll_at = prefetch.then_some(stamp);
            app.last_scroll_event_at = (!prefetch).then_some(stamp);
            frame(
                &mut app,
                &ctx,
                input(movement()),
                now,
                Hit::Cell,
                false,
                false,
                None,
            );
            assert_eq!(
                app.list_video_preview.test_motion().is_some(),
                elapsed >= 300
            );
            assert_eq!(app.list_video_preview.test_state(), "idle");
        }
    }
}

#[test]
fn list_video_preview_handler_smooth_scroll_without_new_wheel_event_cancels_dwell() {
    let mut app = fixture();
    let now = Instant::now();
    let ctx = egui::Context::default();
    prime(&mut app, &ctx, now);
    ctx.run_ui(input(vec![]), |ui| {
        ui.ctx()
            .input_mut(|i| i.smooth_scroll_delta = egui::vec2(0.0, 1.0));
        app.service_list_video_preview(
            ui,
            ORIGIN,
            1,
            CELL,
            false,
            false,
            now + Duration::from_millis(2),
        );
    })
    .drop_without_applying_deltas();
    assert_cancelled(&app, "smooth scroll without wheel event");
}

#[test]
fn list_video_preview_handler_reenabled_setting_requires_new_mouse_motion() {
    let mut app = fixture();
    let ctx = egui::Context::default();
    let now = Instant::now();
    prime(&mut app, &ctx, now);
    app.settings.thumb_video_hover_preview = false;
    frame(
        &mut app,
        &ctx,
        input(vec![]),
        now + Duration::from_millis(2),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_cancelled(&app, "disabled");
    app.settings.thumb_video_hover_preview = true;
    frame(
        &mut app,
        &ctx,
        input(vec![]),
        now + Duration::from_millis(3),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_cancelled(&app, "stationary after reenable");
    frame(
        &mut app,
        &ctx,
        input(movement()),
        now + Duration::from_millis(4),
        Hit::Cell,
        false,
        false,
        None,
    );
    assert_eq!(app.list_video_preview.test_state(), "dwelling");
    assert_eq!(
        app.list_video_preview.test_motion().unwrap().1,
        now + Duration::from_millis(4)
    );
}

#[test]
fn list_video_preview_handler_rendered_popup_blocks_but_tooltip_keeps_dwell() {
    let mut app = fixture();
    let now = Instant::now();
    for tooltip in [false, true] {
        let ctx = egui::Context::default();
        prime(&mut app, &ctx, now);
        let mark = app.list_video_preview.test_motion();
        ctx.run_ui(input(vec![]), |ui| {
            let anchor = egui::pos2(240.0, 200.0);
            let id = egui::Id::unique("preview_popup_or_tooltip");
            if tooltip {
                assert!(
                    egui::Tooltip::always_open(ctx.clone(), ui.layer_id(), id, anchor)
                        .show(|ui| {
                            ui.label("tooltip");
                        })
                        .is_some()
                );
                assert!(!ctx.any_popup_open(), "a tooltip is not a blocking popup");
            } else {
                assert!(
                    egui::Popup::new(id, ctx.clone(), anchor, ui.layer_id())
                        .open(true)
                        .show(|ui| {
                            ui.label("popup");
                        })
                        .is_some()
                );
                assert!(
                    ctx.any_popup_open(),
                    "test must render an actual popup before service"
                );
            }
            app.service_list_video_preview(
                ui,
                ORIGIN,
                1,
                CELL,
                false,
                false,
                now + Duration::from_millis(2),
            );
            ui.interact(
                egui::Rect::from_min_size(ORIGIN, CELL),
                ui.scope_id().with(0usize),
                egui::Sense::click(),
            );
        })
        .drop_without_applying_deltas();
        if tooltip {
            assert_eq!(app.list_video_preview.test_state(), "dwelling");
            assert_eq!(app.list_video_preview.test_motion(), mark);
        } else {
            assert_cancelled(&app, "rendered popup");
        }
    }
}

// Exercise the actual eframe root driver as well as the narrow admission seam above.
#[cfg(windows)]
mod root_connection {
    use super::*;
    use crate::app::list_video_preview::HoverTarget;
    use std::sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    fn prepared() -> (AppTestEnv, egui::Context, eframe::HeadlessEpiIntegration) {
        let mut env = fixture();
        env.initialized = true;
        env.settings.update_check_enabled = false;
        env.settings.minimize_to_tray_on_close = false;
        env.indexer_init = crate::app::IndexerInit::Unavailable;
        env.last_main_focused = true;
        env.settings.creative_luts.clear();
        env.creative_lut_library = crate::creative_lut::CreativeLutLibrary::default();
        env.current_folder = Some(env.tmp.path().to_path_buf());
        env.thumbnails = vec![crate::grid_item::ThumbnailState::NoArt];
        env.image_metas = vec![None];
        env.selected = Some(0);
        let ctx = egui::Context::default();
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        let backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
        (env, ctx, backend)
    }
    fn raw(events: Vec<egui::Event>) -> egui::RawInput {
        let mut raw = input(events);
        raw.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(960.0, 640.0),
        ));
        raw
    }
    fn full(backend: &mut eframe::HeadlessEpiIntegration, app: &mut App, events: Vec<egui::Event>) {
        backend
            .update(app, raw(events))
            .drop_without_applying_deltas();
    }
    fn settle(env: &mut AppTestEnv, backend: &mut eframe::HeadlessEpiIntegration) -> egui::Pos2 {
        full(backend, &mut env.app, vec![]);
        full(backend, &mut env.app, vec![]);
        env.selected_cell_rect
            .expect("the real ROOT thumbnail grid was painted")
            .center()
    }
    fn target(app: &App) -> HoverTarget {
        let GridItem::Video(path) = &app.items[0] else {
            panic!("video fixture");
        };
        HoverTarget {
            items_generation: app.items_generation,
            idx: 0,
            path: path.clone(),
        }
    }
    struct Replay {
        armed: Arc<AtomicBool>,
        passes: Arc<AtomicUsize>,
    }
    impl egui::Plugin for Replay {
        fn debug_name(&self) -> &'static str {
            "list_video_preview_replay"
        }
        fn on_end_pass(&mut self, ui: &mut egui::Ui) {
            if self.armed.load(Ordering::Relaxed) {
                self.passes.fetch_add(1, Ordering::Relaxed);
                if ui.ctx().current_pass_index() == 0 {
                    ui.ctx().request_discard("preview retry coverage");
                }
            }
        }
    }
    #[test]
    fn list_video_preview_connection_logic_ui_and_two_pass_preserve_session_and_dwell_clock() {
        let (mut env, ctx, mut backend) = prepared();
        let pos = settle(&mut env, &mut backend);
        full(
            &mut backend,
            &mut env.app,
            vec![egui::Event::PointerMoved(pos)],
        );
        let t = target(&env);
        let at = Instant::now() + Duration::from_secs(120);
        let armed = Arc::new(AtomicBool::new(false));
        let passes = Arc::new(AtomicUsize::new(0));
        ctx.add_plugin(Replay {
            armed: armed.clone(),
            passes: passes.clone(),
        });
        for active in [false, true] {
            if active {
                env.list_video_preview.test_activate(t.clone(), at, &ctx);
            } else {
                env.list_video_preview.test_seed_dwell(t.clone(), at);
            }
            let expected = if active { "active" } else { "dwelling" };
            for retry in [false, true] {
                armed.store(retry, Ordering::Relaxed);
                passes.store(0, Ordering::Relaxed);
                full(&mut backend, &mut env.app, vec![]);
                assert_eq!(env.list_video_preview.test_state(), expected);
                assert_eq!(env.list_video_preview.test_target(), Some(t.clone()));
                if active {
                    assert_eq!(env.list_video_preview.test_started(), Some(at));
                } else {
                    assert_eq!(
                        env.list_video_preview.test_motion().unwrap().1,
                        at,
                        "logic and redraw do not reset the 300ms origin"
                    );
                }
                if retry {
                    assert_eq!(
                        passes.load(Ordering::Relaxed),
                        2,
                        "exercise an actual discarded pass and retry"
                    );
                }
            }
            armed.store(false, Ordering::Relaxed);
        }
    }
    // Resume UI on the already-combined input after the genuine logic-only call.
    struct UiOnly<'a>(&'a mut App);
    impl eframe::App for UiOnly<'_> {
        fn logic(&mut self, _: &egui::Context, _: &mut eframe::Frame) {}
        fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
            <App as eframe::App>::ui(self.0, ui, frame);
        }
    }
    #[test]
    fn list_video_preview_connection_logic_only_cancels_and_same_frame_ui_cannot_restart() {
        let (mut env, ctx, mut backend) = prepared();
        let pos = settle(&mut env, &mut backend);
        for case in ["minimized", "unfocused", "tray"] {
            full(
                &mut backend,
                &mut env.app,
                vec![egui::Event::PointerMoved(pos)],
            );
            let t = target(&env);
            let at = Instant::now() + Duration::from_secs(120);
            env.list_video_preview.test_seed_dwell(t, at);
            let mut blocked = raw(vec![]);
            match case {
                "minimized" => {
                    blocked
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .minimized = Some(true)
                }
                "unfocused" => {
                    blocked.focused = false;
                    blocked
                        .viewports
                        .get_mut(&egui::ViewportId::ROOT)
                        .unwrap()
                        .focused = Some(false);
                }
                "tray" => env.window_visible = false,
                _ => unreachable!(),
            }
            let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
            let (_, remaining) = backend.update_logic_only(&mut env.app, blocked);
            assert_eq!(ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT), frame);
            assert_cancelled(&env, case);
            backend
                .update(&mut UiOnly(&mut env.app), remaining)
                .drop_without_applying_deltas();
            assert_cancelled(&env, "UI on blocked logic frame");
            env.window_visible = true;
            full(&mut backend, &mut env.app, vec![]);
            assert_cancelled(&env, "restored stationary pointer");
            full(
                &mut backend,
                &mut env.app,
                vec![egui::Event::PointerMoved(pos)],
            );
            assert!(
                env.list_video_preview.test_motion().is_some(),
                "fresh movement can dwell again"
            );
        }
    }
    #[test]
    fn list_video_preview_connection_tray_close_in_logic_blocks_same_frame_motion() {
        let (mut env, ctx, mut backend) = prepared();
        let pos = settle(&mut env, &mut backend);
        full(
            &mut backend,
            &mut env.app,
            vec![egui::Event::PointerMoved(pos)],
        );
        let t = target(&env);
        env.list_video_preview
            .test_seed_dwell(t, Instant::now() + Duration::from_secs(120));
        env.settings.minimize_to_tray_on_close = true;
        env.tray_controller = Some(crate::tray::TrayController::controller_for_test());
        assert!(env.window_visible);
        assert!(env.root_hover_eligible(&ctx));
        let mut close = raw(vec![egui::Event::PointerMoved(pos + egui::vec2(1.0, 0.0))]);
        close
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let (output, remaining) = backend.update_logic_only(&mut env.app, close);
        assert!(
            !env.window_visible,
            "the real logic service must hide to tray first"
        );
        assert!(!backend.should_close());
        assert!(
            output.viewport_commands[&egui::ViewportId::ROOT]
                .contains(&egui::ViewportCommand::CancelClose)
        );
        assert_cancelled(&env, "tray close during logic");
        assert!(
            remaining
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::PointerMoved(_)))
        );
        backend
            .update(&mut UiOnly(&mut env.app), remaining)
            .drop_without_applying_deltas();
        assert_cancelled(&env, "same-frame motion while tray-hidden");
    }
    #[test]
    fn list_video_preview_connection_ui_without_thumbnail_grid_finishes_session() {
        let (mut env, ctx, mut backend) = prepared();
        let pos = settle(&mut env, &mut backend);
        full(
            &mut backend,
            &mut env.app,
            vec![egui::Event::PointerMoved(pos)],
        );
        let t = target(&env);
        env.list_video_preview
            .test_activate(t, Instant::now(), &ctx);
        // Details paints the same list through its other renderer and does not
        // call thumbnail preview service. The outer App::ui finish_pass owns cleanup.
        env.settings.grid_view_mode = GridViewMode::Details;
        full(&mut backend, &mut env.app, vec![]);
        assert_eq!(env.list_video_preview.test_state(), "idle");
        assert!(env.list_video_preview.test_motion().is_none());
        env.settings.grid_view_mode = GridViewMode::Thumbnail;
        full(&mut backend, &mut env.app, vec![]);
        assert_eq!(env.list_video_preview.test_state(), "idle");
    }
    #[test]
    fn list_video_preview_connection_geometry_column_change_cancels_before_same_cell_service() {
        let (mut env, ctx, mut backend) = prepared();
        let pos = settle(&mut env, &mut backend);
        full(
            &mut backend,
            &mut env.app,
            vec![egui::Event::PointerMoved(pos)],
        );
        let t = target(&env);
        env.list_video_preview
            .test_activate(t, Instant::now(), &ctx);
        let old = env.settings.grid_cols;
        // Every producer (Alt+number, scripts, pad) writes this setting; none
        // needs a preview-specific cancellation branch.
        env.settings.grid_cols = if old == 3 { 4 } else { 3 };
        full(&mut backend, &mut env.app, vec![]);
        assert_eq!(env.list_video_preview.test_state(), "idle");
        assert!(env.list_video_preview.test_motion().is_none());
        full(&mut backend, &mut env.app, vec![]);
        assert_eq!(
            env.list_video_preview.test_state(),
            "idle",
            "stationary pointer must not restart after geometry changes"
        );
    }
    fn root_progress_shapes_use_product_completion(hit_first: bool, media_secs: f64, ppp: f32) {
        let (mut env, ctx, mut backend) = prepared();
        env.settings.grid_cols = 2;
        env.settings.grid_background_double_click_parent = hit_first;
        env.settings.thumb_show_type_icon = true;
        env.settings.thumb_show_resume_meter = true;
        let input_at_scale = |events| {
            let mut input = raw(events);
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(ppp);
            input
        };
        for _ in 0..2 {
            backend
                .update(&mut env.app, input_at_scale(vec![]))
                .drop_without_applying_deltas();
        }
        let pos = env
            .selected_cell_rect
            .expect("real ROOT cell at the requested scale")
            .center();
        backend
            .update(
                &mut env.app,
                input_at_scale(vec![egui::Event::PointerMoved(pos)]),
            )
            .drop_without_applying_deltas();
        let t = target(&env);
        env.tags_cache.insert(
            crate::tags_db::item_key_for_path(&t.path),
            vec!["visible-tag".into()],
        );
        env.checked.insert(0);
        env.items_are_bookmark_view = true;
        env.bookmark_browser_rows = vec![crate::bookmark_browser::BookmarkBrowserRow {
            source: crate::bookmark_browser::BookmarkRowSource::Media {
                id: 1,
                path: t.path.clone(),
                pts_secs: 45.0,
                title: Some("visible-bookmark".into()),
                is_audio: false,
            },
            item: env.items[0].clone(),
            relative_page_provenance: None,
            image_meta: None,
            marker_thumbnail: None,
            created_at_ms: 0,
            missing: false,
        }];
        env.list_video_preview
            .test_activate(t.clone(), Instant::now(), &ctx);
        env.list_video_preview
            .test_show_frame(&ctx, media_secs, Some(10.0));
        let output = crate::test_ui::headless_paint_output(
            backend.update(&mut env.app, input_at_scale(vec![])),
        );
        assert!((ctx.pixels_per_point() - ppp).abs() < 0.0001);
        let texture = env
            .list_video_preview_shown(0)
            .expect("shown preview from the real ROOT drawing path")
            .texture
            .id();
        assert_eq!(env.list_video_preview.test_state(), "active");
        let cell = env
            .selected_cell_rect
            .expect("the actual ROOT cell was painted");
        let row = env
            .bookmark_view_row(0)
            .expect("real bookmark data must be present");
        let time = row.badge_label();
        // Layout inspection measures only. It never draws a line or decoration;
        // every shape below comes from actual App::ui / its product redraw path.
        let painter = ctx.layer_painter(egui::LayerId::background());
        let layout = crate::app::layout_cell_overlays(
            &painter,
            cell,
            crate::thumb_overlay_layout::EditBadgeFlags::default(),
            0,
            &env.items[0],
            &env.thumbnails[0],
            env.cell_tag_list(0),
            Some(&time),
            row.title(),
            false,
            env.settings.video_thumbnail_indicator,
            env.settings.audio_thumbnail_indicator,
            true,
            None,
            None,
            None,
            env.settings.thumb_show_resume_meter,
            crate::thumb_overlay_layout::ThumbnailNameStyle::from_settings(&env.settings),
            true,
            false,
        );
        let kind = layout.type_icon.as_ref().expect("type icon placement").rect;
        let tag = layout.top_left.tag.as_ref().expect("tag placement").rect;
        let bookmark_time = layout
            .top_left
            .bookmark_time
            .as_ref()
            .expect("bookmark time placement")
            .rect;
        let bookmark_title = layout
            .bookmark_title
            .as_ref()
            .expect("bookmark title placement")
            .rect;
        let check = layout.check.expect("check placement");
        let shapes = &output.shapes;
        let last_image = shapes
            .iter()
            .rposition(|s| matches!(&s.shape,egui::Shape::Mesh(m) if m.texture_id==texture))
            .expect("ROOT paints the shown preview frame");
        let palette = crate::os_theme::list_video_preview_progress_palette(
            ctx.global_style().visuals.dark_mode,
        );
        let track = shapes
            .iter()
            .enumerate()
            .skip(last_image + 1)
            .find_map(|(i, s)| match &s.shape {
                egui::Shape::Rect(r) if r.fill == palette.track && cell.contains_rect(r.rect) => {
                    Some(i)
                }
                _ => None,
            })
            .expect("product caller must paint the track after the latest cell image");
        let egui::Shape::Rect(track_shape) = &shapes[track].shape else {
            unreachable!()
        };
        let track_rect = track_shape.rect;
        let inner = cell.shrink(4.0);
        assert!((track_rect.left() - (inner.left() * ppp).ceil() / ppp).abs() < 0.0001);
        assert!((track_rect.right() - (inner.right() * ppp).floor() / ppp).abs() < 0.0001);
        assert!((track_rect.bottom() - (inner.top() * ppp).floor() / ppp).abs() < 0.0001);
        assert!(track_rect.top() >= cell.top() + 1.0 - 0.0001);
        assert!(track_rect.height() > 0.0 && track_rect.height() <= 3.0 + 0.0001);
        let meter = layout
            .book_resume_meter
            .expect("saved-position meter placement");
        assert!((track_rect.left() - (meter.left() * ppp).ceil() / ppp).abs() < 0.0001);
        assert!((track_rect.right() - (meter.right() * ppp).floor() / ppp).abs() < 0.0001);
        crate::app::grid_paint::assert_preview_progress_decoration_clearance(
            &painter, track_rect, cell, inner, &layout,
        );
        let fill = shapes
            .iter()
            .enumerate()
            .skip(track + 1)
            .find_map(|(i, s)| match &s.shape {
                egui::Shape::Rect(r) if r.fill == palette.fill && cell.contains_rect(r.rect) => {
                    Some(i)
                }
                _ => None,
            });
        if media_secs == 0.0 {
            assert!(fill.is_none(), "zero position must have no fill shape");
        } else {
            assert_eq!(
                fill,
                Some(track + 1),
                "product caller must paint fill after track"
            );
        }
        for (name, rect) in [
            ("type icon", kind),
            ("tag", tag),
            ("bookmark time", bookmark_time),
            ("bookmark title", bookmark_title),
        ] {
            let indices: Vec<_> = shapes
                .iter()
                .enumerate()
                .skip(last_image + 1)
                .filter_map(|(i, s)| {
                    matches!(&s.shape,egui::Shape::Rect(r) if r.rect==rect).then_some(i)
                })
                .collect();
            assert!(
                !indices.is_empty(),
                "actual {name} plate must have been drawn"
            );
            assert!(
                indices.iter().all(|i| *i < track),
                "{name} must be behind the line"
            );
        }
        let check_index = shapes.iter().enumerate().skip(last_image+1).find_map(|(i,s)| {
            matches!(&s.shape,egui::Shape::Circle(c) if c.center==check.center() && c.fill==egui::Color32::from_rgb(40,140,40)).then_some(i)
        }).expect("actual check shape");
        assert!(check_index < track);
    }

    #[test]
    fn list_video_preview_connection_root_shapes_finish_progress_after_all_overlays() {
        for ppp in [1.0, 1.25] {
            root_progress_shapes_use_product_completion(false, 8.0, ppp);
        }
    }
    #[test]
    fn list_video_preview_connection_hit_first_finishes_progress_after_all_overlays() {
        for ppp in [1.0, 1.25] {
            root_progress_shapes_use_product_completion(true, 8.0, ppp);
        }
    }
    #[test]
    fn list_video_preview_connection_zero_position_keeps_root_track_without_fill() {
        for hit_first in [false, true] {
            for ppp in [1.0, 1.25] {
                root_progress_shapes_use_product_completion(hit_first, 0.0, ppp);
            }
        }
    }
}
