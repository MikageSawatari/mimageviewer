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
        "popup",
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
            "popup" => egui::Popup::open_id(&ctx, egui::Id::unique("preview_test_popup")),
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
