//! Handler-level diagnostic coverage; no native windows, workers or real profile.
use super::*;
use egui_kittest::kittest::Queryable;

#[derive(Default)]
struct Fixture {
    menu: bool,
    flag_off: bool,
    ppp: Option<f32>,
    cover: bool,
    sample_read_only: bool,
    observed_input_kinds: u8,
}

fn harness() -> egui_kittest::Harness<'static, (crate::app::AppTestEnvForTest, Fixture)> {
    let mut app = crate::app::setup_app_for_test();
    app.video_upscale_queue = TaskQueue::new();
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1000.0, 800.0))
        .with_step_dt(0.1)
        .build_ui_state(
            |ui, (app, fixture): &mut (crate::app::AppTestEnvForTest, Fixture)| {
                let ctx = ui.ctx();
                if let Some(ppp) = fixture.ppp.take() {
                    ctx.set_pixels_per_point(ppp);
                }
                if std::mem::take(&mut fixture.menu) {
                    app.record_video_upscale_tasks_menu_request(ctx);
                    app.show_video_upscale_tasks = true;
                }
                if std::mem::take(&mut fixture.flag_off) {
                    app.show_video_upscale_tasks = false;
                }
                app.frame_counter += 1;
                app.show_video_upscale_tasks_window(ctx);
                if fixture.cover {
                    let rect =
                        ctx.memory(|m| m.area_rect(egui::Id::unique("video_upscale_tasks_window")));
                    if let Some(rect) = rect {
                        egui::Window::new("diagnostic cover")
                            .id(egui::Id::unique("diagnostic_cover"))
                            .fixed_pos(rect.center() - egui::vec2(150.0, 80.0))
                            .fixed_size(egui::vec2(300.0, 160.0))
                            .show(ctx, |ui| {
                                ui.label("cover");
                            });
                    }
                }
                if fixture.sample_read_only {
                    let before_layers = ctx.memory(|m| m.layer_ids().collect::<Vec<_>>());
                    let before_events = ctx.input(|i| i.events.clone());
                    for event in &before_events {
                        fixture.observed_input_kinds |= match event {
                            egui::Event::PointerMoved(_) => 1,
                            egui::Event::PointerButton { .. } => 2,
                            egui::Event::Key { .. } => 4,
                            _ => 0,
                        };
                    }
                    let before_hit = ctx.layer_id_at(egui::pos2(400.0, 300.0));
                    let first = app.video_upscale_task_window_observation(ctx);
                    let second = app.video_upscale_task_window_observation(ctx);
                    assert_eq!(first, second);
                    assert_eq!(
                        before_layers,
                        ctx.memory(|m| m.layer_ids().collect::<Vec<_>>())
                    );
                    assert_eq!(before_events, ctx.input(|i| i.events.clone()));
                    assert_eq!(before_hit, ctx.layer_id_at(egui::pos2(400.0, 300.0)));
                }
            },
            (app, Fixture::default()),
        )
}

fn count(lines: &[String], token: &str) -> usize {
    lines.iter().filter(|line| has_fields(line, token)).count()
}

fn has_fields(line: &str, token: &str) -> bool {
    let fields: Vec<_> = token.split_whitespace().collect();
    line.split_whitespace()
        .collect::<Vec<_>>()
        .windows(fields.len())
        .any(|window| window == fields.as_slice())
}

#[test]
fn task_window_diag_handler_sizing_stable_frames_and_menu_settled() {
    let (_, lines) = crate::logger::capture_for_test(|| {
        let mut h = harness();
        h.state_mut().1.menu = true;
        h.run_steps(10);
        h.state_mut().1.menu = true;
        h.run_steps(4);
    });
    assert_eq!(count(&lines, "event=menu_request"), 2);
    assert_eq!(count(&lines, "was_open=false"), 1);
    assert_eq!(count(&lines, "was_open=true"), 1);
    assert_eq!(count(&lines, "event=after_menu "), 2);
    assert_eq!(count(&lines, "event=after_menu_settled "), 2);
    assert_eq!(count(&lines, "event=opened cause=Menu"), 1);
    let outcomes: Vec<_> = lines
        .iter()
        .filter(|l| has_fields(l, "event=outcome"))
        .collect();
    assert_eq!(outcomes.len(), 2);
    assert!(has_fields(outcomes[0], "class=SizingPass"));
    assert!(has_fields(outcomes[0], "visible=false sizing_pass=true"));
    assert!(has_fields(outcomes[1], "class=InBounds"));
}

#[test]
fn task_window_diag_handler_collapse_close_and_reopen() {
    let mut h = harness();
    h.state_mut().1.menu = true;
    h.run_steps(5);
    let (_, collapsed) = crate::logger::capture_for_test(|| {
        h.get_by_label("Hide").click();
        h.run_steps(8);
        h.state_mut().1.menu = true;
        h.run_steps(4);
    });
    assert_eq!(count(&collapsed, "event=outcome class=Collapsed"), 1);
    assert_eq!(count(&collapsed, "event=opened"), 0);
    assert!(
        collapsed
            .iter()
            .any(|l| has_fields(l, "event=after_menu") && has_fields(l, "last_collapsed=true"))
    );
    assert_eq!(count(&collapsed, "event=menu_request was_open=true"), 1);
    let (_, lines) = crate::logger::capture_for_test(|| {
        h.get_by_label("Close window").click();
        h.run_steps(4);
        assert!(!h.state().0.show_video_upscale_tasks);
        h.state_mut().1.menu = true;
        h.run_steps(5);
    });
    assert_eq!(
        count(&lines, "event=outcome class=Collapsed"),
        1,
        "first reopened outcome"
    );
    assert!(
        lines
            .iter()
            .any(|l| has_fields(l, "event=after_menu") && has_fields(l, "last_collapsed=true"))
    );
    assert_eq!(count(&lines, "event=closed cause=CloseButton"), 1);
    assert_eq!(count(&lines, "event=opened cause=Menu"), 1);
    assert!(
        lines
            .iter()
            .any(|l| has_fields(l, "event=menu_request was_open=false"))
    );
}

#[test]
fn task_window_diag_handler_flag_off_and_none_returned_still_log_menu_events() {
    let (_, lines) = crate::logger::capture_for_test(|| {
        let mut h = harness();
        h.state_mut().1.menu = true;
        h.state_mut().1.flag_off = true;
        h.run_steps(4);
    });
    assert_eq!(count(&lines, "event=after_menu show=NotCalled"), 1);
    assert_eq!(count(&lines, "event=after_menu_settled show=NotCalled"), 1);
    assert_eq!(count(&lines, "event=not_shown reason=FlagOff"), 2);
    // Exercise the post-show handler explicitly: the actual Window None path
    // depends on egui's close animation, not on the diagnostic state.
    let (_, lines) = crate::logger::capture_for_test(|| {
        let mut app = crate::app::setup_app_for_test();
        let ctx = egui::Context::default();
        app.record_video_upscale_tasks_menu_request(&ctx);
        app.show_video_upscale_tasks = true;
        app.log_video_upscale_tasks_after_menu(&ctx, ShowResult::NoneReturned);
    });
    assert_eq!(count(&lines, "event=after_menu show=NoneReturned"), 1);
}

#[test]
fn task_window_diag_handler_overlap_ppp_and_read_only_observation() {
    let mut h = harness();
    h.state_mut().1.menu = true;
    h.run_steps(5);
    h.state_mut().1.cover = true;
    h.run_steps(5);
    let observation = h
        .state()
        .0
        .video_upscale_task_window_observation(&h.ctx)
        .into_string();
    for field in [
        "rank_from_top=1",
        "visible_middle_count=2",
        "top_middle_is_window=false",
        "center_is_window=false",
    ] {
        assert_eq!(
            count(std::slice::from_ref(&observation), field),
            1,
            "{observation}"
        );
    }
    let expected_hit = crate::safe_format!(
        "center_hit=Middle:{}",
        mimageviewer_safe_log::StableId::new(egui::Id::unique("diagnostic_cover").value())
    )
    .into_string();
    assert_eq!(count(std::slice::from_ref(&observation), &expected_hit), 1);
    let (_, lines) = crate::logger::capture_for_test(|| {
        h.state_mut().1.menu = true;
        h.state_mut().1.sample_read_only = true;
        h.run_steps(4);
        h.state_mut().1.ppp = Some(1.25);
        h.run_steps(5);
        h.state_mut().1.menu = true;
        h.run_steps(4);
    });
    assert!(
        lines
            .iter()
            .any(|l| has_fields(l, "event=after_menu_settled")
                && has_fields(l, "center_is_window=false"))
    );
    let settled = lines
        .iter()
        .find(|l| has_fields(l, "event=after_menu_settled"))
        .unwrap();
    for field in [
        "rank_from_top=1",
        "visible_middle_count=2",
        "top_middle_is_window=false",
        "center_is_window=false",
        &expected_hit,
    ] {
        assert!(has_fields(settled, field), "{settled}");
    }
    assert!(
        lines
            .iter()
            .any(|l| has_fields(l, "event=menu_request") && has_fields(l, "ppp_changes=1"))
    );
}

#[test]
fn task_window_diag_handler_observation_preserves_layers_and_pointer_key_events() {
    let mut h = harness();
    h.state_mut().1.menu = true;
    h.run_steps(5);
    h.state_mut().1.sample_read_only = true;
    let pos = egui::pos2(950.0, 750.0);
    h.input_mut().events.extend([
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
        egui::Event::Key {
            key: egui::Key::F8,
            physical_key: Some(egui::Key::F8),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::Key {
            key: egui::Key::F8,
            physical_key: Some(egui::Key::F8),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    h.run_steps(1);
    assert_eq!(
        h.state().1.observed_input_kinds,
        7,
        "all injected input kinds must reach the observation"
    );
}

#[test]
fn task_window_diag_handler_registered_opens_after_real_registration() {
    assert_registered_open_cause(false);
}

#[test]
fn task_window_diag_handler_menu_then_registration_keeps_menu_cause() {
    assert_registered_open_cause(true);
}

fn assert_registered_open_cause(menu_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut app = crate::app::setup_app_for_test();
    app.video_upscale_queue = TaskQueue::new();
    app.video_upscale_queue_path = dir.path().join("queue.json");
    app.video_upscale_queue_lock =
        Some(crate::video::upscale::queue::QueueLock::acquire(dir.path()).unwrap());
    let source = dir.path().join("source.mkv");
    app.video_upscale = Some(VideoUpscaleState {
        source_path: source.clone(),
        options: VideoUpscaleOptions::default(),
        preflight: Some(VideoUpscalePreflight {
            source_path: source.clone(),
            output_path: dir.path().join("output.mkv"),
            sidecar_path: dir.path().join("output.json"),
            output_exists: false,
            work_dir_conflict: None,
            info: crate::video::upscale::job::VideoInfo {
                width: 320,
                height: 240,
                fps_num: 30,
                fps_den: 1,
                source_time_base: crate::video::upscale::manifest::TimeBase::new(1, 30),
                estimated_frames: Some(30),
                duration_secs: Some(1.0),
            },
        }),
        phase: VideoUpscalePhase::Configure,
        rx: mpsc::channel().1,
    });
    let (_, lines) = crate::logger::capture_for_test(|| {
        let mut first = true;
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, app: &mut crate::app::AppTestEnvForTest| {
                    if std::mem::take(&mut first) {
                        if menu_first {
                            app.record_video_upscale_tasks_menu_request(ui.ctx());
                            app.show_video_upscale_tasks = true;
                        }
                        app.register_current_video_upscale_task();
                        assert!(app.show_video_upscale_tasks);
                        assert_eq!(app.video_upscale_queue.tasks.len(), 1);
                    }
                    app.show_video_upscale_tasks_window(ui.ctx());
                },
                app,
            );
        h.run_steps(4);
    });
    let cause = if menu_first { "Menu" } else { "Registered" };
    assert_eq!(count(&lines, &format!("event=opened cause={cause}")), 1);
    assert_eq!(count(&lines, "event=opened"), 1);
}

#[test]
fn task_window_diag_handler_real_tools_menu_click_reaches_window() {
    use crate::keymap::{MenuCommandId, default_menu_layout_settings, resolve_menu_layout};
    let mut app = crate::app::setup_app_for_test();
    app.video_upscale_queue = TaskQueue::new();
    app.settings.menu_layout = default_menu_layout_settings();
    let layout = resolve_menu_layout(&app.settings.menu_layout);
    let parent = layout
        .menus
        .iter()
        .find(|menu| {
            menu.commands
                .contains(&MenuCommandId::VideoShowUpscaleTasks)
        })
        .expect("default layout must expose the task window command")
        .id;
    let label = app
        .keymap
        .menu_command_label(MenuCommandId::VideoShowUpscaleTasks);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1600.0, 900.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                app.frame_counter = ui.ctx().cumulative_frame_nr();
                app.note_main_chrome_pointer_block_transition(ui.ctx());
                app.render_menubar(ui);
                app.show_video_upscale_tasks_window(ui.ctx());
            },
            app,
        );
    h.run_steps(4);
    for was_open in [false, true] {
        if was_open {
            // egui places a new window at the content rect's top-left, over the
            // test's menu bar. Move it below so the second click reaches the menu.
            let id = egui::Id::unique("video_upscale_tasks_window");
            let mut state = egui::AreaState::load(&h.ctx, id).expect("window area state");
            state.set_left_top_pos(egui::pos2(16.0, 400.0));
            h.ctx.memory_mut(|m| {
                m.areas_mut()
                    .set_state(egui::LayerId::new(egui::Order::Middle, id), state)
            });
            h.run_steps(2);
        }
        let (_, lines) = crate::logger::capture_for_test(|| {
            h.get_by_label(parent.label()).click();
            h.run_steps(2);
            h.get_by_label(&label).click();
            h.run_steps(5);
        });
        assert!(h.state().show_video_upscale_tasks);
        assert_eq!(
            count(&lines, &format!("event=menu_request was_open={was_open}")),
            1
        );
        assert_eq!(
            count(&lines, "event=opened cause=Menu"),
            usize::from(!was_open)
        );
        assert_eq!(count(&lines, "event=opened"), usize::from(!was_open));
        assert_eq!(count(&lines, "event=after_menu"), 1);
        assert_eq!(count(&lines, "event=after_menu_settled"), 1);
        let after = lines
            .iter()
            .find(|l| count(std::slice::from_ref(l), "event=after_menu") == 1)
            .unwrap();
        let settled = lines
            .iter()
            .find(|l| count(std::slice::from_ref(l), "event=after_menu_settled") == 1)
            .unwrap();
        let frame = |line: &str| {
            line.split_whitespace()
                .find_map(|field| {
                    field
                        .strip_prefix("frame=")
                        .map(|value| value.parse::<u64>().unwrap())
                })
                .unwrap()
        };
        assert!(frame(settled) >= frame(after) + 2);
        for field in [
            "rank_from_top=0",
            "top_middle_is_window=true",
            "center_is_window=true",
        ] {
            assert_eq!(count(std::slice::from_ref(settled), field), 1, "{settled}");
        }
    }
}

#[test]
fn task_window_diag_handler_popup_overlap_clears_after_settled() {
    use crate::keymap::{
        Keymap, KeymapSettings, MenuCommandId, TopMenuId, menu_commands_for_parent,
    };
    let keymap = Keymap::from_settings(&KeymapSettings::default());
    let label = keymap.menu_command_label(MenuCommandId::VideoShowUpscaleTasks);
    let commands: Vec<_> = menu_commands_for_parent(TopMenuId::Tools)
        .map(|s| s.id)
        .collect();
    let (_, lines) = crate::logger::capture_for_test(|| {
        let mut app = crate::app::setup_app_for_test();
        app.video_upscale_queue = TaskQueue::new();
        app.show_video_upscale_tasks = true;
        let context = std::rc::Rc::new(std::cell::RefCell::new(None));
        let saved_context = context.clone();
        let mut h = crate::test_ui::builder()
            .with_context_setup(move |ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                *saved_context.borrow_mut() = Some(ctx.clone());
            })
            .with_size(egui::vec2(1000.0, 800.0))
            .build_ui_state(
                move |ui, app: &mut crate::app::AppTestEnvForTest| {
                    let ctx = ui.ctx().clone();
                    let rect =
                        ctx.memory(|m| m.area_rect(egui::Id::unique("video_upscale_tasks_window")));
                    let menu_pos = rect.map_or(egui::pos2(20.0, 20.0), |r| {
                        r.center() - egui::vec2(100.0, 150.0)
                    });
                    egui::Area::new(egui::Id::unique("diagnostic_tools_menu"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(menu_pos)
                        .show(&ctx, |ui| {
                            ui.menu_button("ツール", |ui| {
                                let command = crate::ui_tools_menu::draw(
                                    ui,
                                    &commands,
                                    &keymap,
                                    crate::ui_tools_menu::ToolsMenuState {
                                        convert_enabled: false,
                                        combine_disabled_reason: None,
                                        flipbook_disabled_reason: None,
                                        combine_reopen_disabled_reason: None,
                                        caption_disabled_reason: None,
                                        auto_tag_disabled_reason: None,
                                        caption_progress_available: false,
                                        auto_tag_progress_available: false,
                                        transcript_disabled_reason: None,
                                        transcript_progress_available: false,
                                        video_selected: false,
                                        video_upscale_disabled_reason: None,
                                    },
                                );
                                if command == Some(MenuCommandId::VideoShowUpscaleTasks) {
                                    app.record_video_upscale_tasks_menu_request(&ctx);
                                    app.show_video_upscale_tasks = true;
                                }
                            });
                        });
                    app.show_video_upscale_tasks_window(&ctx);
                },
                app,
            );
        h.run_steps(3);
        h.get_by_label("ツール").click();
        h.run_steps(3);
        let observation = h
            .state()
            .video_upscale_task_window_observation(context.borrow().as_ref().unwrap());
        assert!(
            has_fields(observation.as_str(), "center_is_window=false"),
            "popup must overlap the task window center: {observation}"
        );
        h.get_by_label(&label).click();
        h.run_steps(5);
        assert!(h.state().show_video_upscale_tasks);
    });
    assert_eq!(count(&lines, "event=menu_request was_open=true"), 1);
    assert_eq!(count(&lines, "event=after_menu "), 1);
    assert_eq!(count(&lines, "event=after_menu_settled "), 1);
    assert!(lines.iter().any(
        |l| has_fields(l, "event=after_menu_settled") && has_fields(l, "center_is_window=true")
    ));
}
