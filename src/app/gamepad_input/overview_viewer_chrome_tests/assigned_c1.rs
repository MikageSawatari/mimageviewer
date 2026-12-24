// Uses the existing real-viewer fixture. Tests are intentionally unrun in C1.
use super::*;
fn c1_actions() -> Vec<KeyAction> {
    use crate::assigned_route::{AssignmentInput, action_screens, assigned_route, canonical};
    use crate::keymap::OperationScreenId as Screen;
    KeyAction::all()
        .iter()
        .copied()
        .filter(|&key| {
            action_screens(key).contains(&Screen::PageOverview)
                && assigned_route(
                    &canonical(
                        RingActionId::Key(key),
                        Screen::PageOverview,
                        AssignmentInput::Ring,
                    ),
                    Screen::PageOverview,
                    AssignmentInput::Ring,
                    &[Screen::PageOverview],
                )
                .selectable
                .is_ok()
        })
        .collect()
}

#[test]
fn assigned_c1_document_matches_route_table() {
    let doc = include_str!("../../../../docs/input-assignment-1212-c1-actions.md");
    let rows = doc
        .lines()
        .filter(|line| line.starts_with("| `"))
        .collect::<Vec<_>>();
    let actions = c1_actions();
    assert_eq!(actions.len(), rows.len());
    for action in actions {
        assert!(
            rows.iter()
                .any(|row| row.starts_with(&format!("| `{}` |", action.ini_name()))),
            "{action:?}"
        );
    }
}

fn c1_snapshot(app: &App) -> String {
    format!(
        "{:?}",
        (
            app.page_overview_view()
                .map(|v| (v.cursor, v.preferred_columns)),
            app.fullscreen_idx,
            app.show_context_shortcuts_help,
            app.viewer_presentation,
            app.native_video_in_window_active,
            app.settings.detached_viewer_enabled,
            app.settings.always_on_top,
            app.cvd_sim.enabled,
            app.settings.cvd_sim_kind,
            app.folder_nav_in_flight(),
        )
    )
}

fn c1_prepare(app: &mut App, ctx: &egui::Context, mode: Mode, key: KeyAction) {
    app.close_page_overview_with_ctx(ctx);
    let root = app.current_folder.clone().unwrap();
    for name in ["book-a", "book-b", "book-c"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        image::RgbImage::new(2, 2)
            .save(root.join(name).join("page.png"))
            .unwrap();
    }
    configure_page_count(app, ctx, &root.join("book-b"), mode, 96);
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.show_context_shortcuts_help = false;
    app.settings.always_on_top = false;
    app.cvd_sim.enabled = false;
    assert!(app.open_page_overview(surface(), Default::default()));
    let direction = app.page_overview_direction();
    app.page_overview
        .session_mut()
        .unwrap()
        .set_preferred_columns(4, surface(), direction);
    let movement = if matches!(
        key,
        KeyAction::FsPageOverviewFirst | KeyAction::FsPageOverviewPagePrev
    ) {
        crate::page_overview::PageOverviewCursorMove::Last
    } else {
        crate::page_overview::PageOverviewCursorMove::Right
    };
    let direction = app.page_overview_direction();
    app.move_page_overview_cursor(movement, surface(), direction);
    let ini = format!("[{}]\n{} = F16\n", key.context().ini_name(), key.ini_name());
    app.keymap = crate::keymap::Keymap::from_ini_str(&ini);
}

fn c1_install(app: &mut App, key: KeyAction) {
    use crate::assigned_route::{AssignmentInput, ScreenAssignments, canonical};
    use crate::keymap::OperationScreenId as Screen;
    let action = canonical(
        RingActionId::Key(key),
        Screen::PageOverview,
        AssignmentInput::Ring,
    );
    app.settings.ring_shortcuts.screens.insert(
        Screen::PageOverview.name().into(),
        ScreenAssignments {
            back: Some(action.clone()),
            forward: Some(action.clone()),
            middle: Some(action.clone()),
            gestures: vec![crate::ring_shortcut::MouseGestureBinding::new(
                vec![MouseGestureDirection::Up],
                action.clone(),
            )],
            ring: [("up".into(), action)].into_iter().collect(),
        },
    );
}

fn c1_deliver(app: &mut App, ctx: &egui::Context, entry: usize, repeat: bool) {
    c1_deliver_with_screens(
        app,
        ctx,
        entry,
        repeat,
        &[crate::keymap::OperationScreenId::PageOverview],
    );
}

fn c1_deliver_with_screens(
    app: &mut App,
    ctx: &egui::Context,
    entry: usize,
    repeat: bool,
    opened: &[crate::keymap::OperationScreenId],
) {
    match entry {
        0 => {
            let idx = app.fullscreen_idx.unwrap();
            app.handle_fs_key_input(ctx, idx, false);
        }
        1 | 2 | 5 => {
            app.dispatch_mouse_button_with_repeat_and_screens(
                ctx,
                [
                    MouseButtonSlot::Back,
                    MouseButtonSlot::Forward,
                    MouseButtonSlot::Middle,
                ][if entry == 5 { 2 } else { entry - 1 }],
                crate::app::ActionSurface::Viewer,
                "c1-matrix",
                repeat,
                opened,
            );
        }
        3 | 4 => {
            let presses = crate::MouseNavPresses {
                count: 1,
                has_non_repeat: !repeat,
            };
            app.dispatch_page_overview_mouse_navigation_with_screens(
                ctx,
                if entry == 3 {
                    presses
                } else {
                    Default::default()
                },
                if entry == 4 {
                    presses
                } else {
                    Default::default()
                },
                opened,
            );
        }
        8 => {
            app.trigger_gamepad_ring_action_with_screens(ctx, RingDirection::Up, opened);
        }
        6 => {
            let command = app.right_drag_ring_command_with_screens(
                RingShortcutContext::ImageFullscreen,
                RingDirection::Up,
                "c1-ring",
                opened,
            );
            app.execute_right_drag_command_before_fullscreen_render(ctx, command);
        }
        7 => {
            let command = app.right_drag_mouse_gesture_command_with_screens(
                RightDragContext::ImageFullscreen,
                &[MouseGestureDirection::Up],
                opened,
            );
            app.execute_right_drag_command_before_fullscreen_render(ctx, command);
        }
        _ => unreachable!(),
    }
}

#[test]
fn assigned_c1_all_actions_all_entries_match_initial_key_and_have_an_effect() {
    let mut failures = Vec::new();
    for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
        for key in c1_actions() {
            let mut reference = None;
            for entry in 0..9 {
                fixture(mode, |app, ctx| {
                    c1_prepare(app, ctx, mode, key);
                    c1_install(app, key);
                    let before = c1_snapshot(app);
                    let eligible = app.page_overview_executable_actions().contains(&key);
                    let input = viewer_input(app, vec![key_press(egui::Key::F16)]);
                    let output = ctx.run_pass(input, |ctx| c1_deliver(app, ctx, entry, false));
                    let after = c1_snapshot(app);
                    let commands = format!(
                        "{:?}",
                        output
                            .viewport_output
                            .values()
                            .flat_map(|v| v.commands.iter())
                            .collect::<Vec<_>>()
                    );
                    if eligible && before == after && commands == "[]" {
                        failures.push(format!("{mode:?} {key:?} entry={entry}: no effect"));
                    }
                    let observed = (after, commands);
                    if entry == 0 {
                        reference = Some(observed);
                    } else if reference.as_ref() != Some(&observed) {
                        failures.push(format!(
                            "{mode:?} {key:?} entry={entry}: {observed:?} != {reference:?}"
                        ));
                    }
                    output.drop_without_applying_deltas();
                });
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_c1_owner_and_browser_repeat_follow_overview_keys() {
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase, cache_keyboard_owner};
    let mut failures = Vec::new();
    for key in c1_actions() {
        for entry in 1..9 {
            for blocked in 0..4 {
                fixture(Mode::Fullscreen, |app, ctx| {
                    c1_prepare(app, ctx, Mode::Fullscreen, key);
                    c1_install(app, key);
                    let input = viewer_input(app, vec![]);
                    ctx.run_pass(input, |ctx| {
                        let owner = match blocked {
                            0 | 1 => KeyboardOwner::TextInput {
                                viewport: ctx.viewport_id(),
                                widget_id: egui::Id::unique("c1-editor"),
                                phase: if blocked == 0 {
                                    TextInputPhase::Focused
                                } else {
                                    TextInputPhase::ImeComposing
                                },
                            },
                            2 => {
                                app.show_preferences = true;
                                KeyboardOwner::Modal
                            }
                            _ => KeyboardOwner::MainPopup {
                                viewport: ctx.viewport_id(),
                            },
                        };
                        cache_keyboard_owner(ctx, owner);
                        let before = c1_snapshot(app);
                        c1_deliver(app, ctx, entry, false);
                        if c1_snapshot(app) != before {
                            failures.push(format!("{key:?} entry={entry} owner={blocked}"));
                        }
                    })
                    .drop_without_applying_deltas();
                });
            }
        }
        if !matches!(
            key,
            KeyAction::FsCtrlNavPrev
                | KeyAction::FsCtrlNavNext
                | KeyAction::FsSiblingPrev
                | KeyAction::FsSiblingNext
        ) {
            fixture(Mode::Fullscreen, |app, ctx| {
                c1_prepare(app, ctx, Mode::Fullscreen, key);
                c1_install(app, key);
                let input = viewer_input(app, vec![]);
                ctx.run_pass(input, |ctx| {
                    let before = c1_snapshot(app);
                    c1_deliver(app, ctx, 3, true);
                    if c1_snapshot(app) != before {
                        failures.push(format!("repeat: {key:?}"));
                    }
                })
                .drop_without_applying_deltas();
            });
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_c1_absent_none_explicit_and_closed_fields_agree_with_guides() {
    use crate::assigned_route::{AssignmentSlot, AssignmentSource, ScreenAssignments};
    use crate::keymap::OperationScreenId as Screen;
    let mut failures = Vec::new();
    for open in [false, true] {
        for state in 0..3 {
            for entry in 1..9 {
                fixture(Mode::Fullscreen, |app, ctx| {
                    let key = KeyAction::FsPageOverviewColumnsMore;
                    c1_prepare(app, ctx, Mode::Fullscreen, key);
                    // Freeze the legacy behavior explicitly: all inherited slots cancel overview.
                    app.settings.ring_shortcuts.mouse_buttons_image.back =
                        RingActionId::ImagePageOverview;
                    app.settings.ring_shortcuts.mouse_buttons_image.forward =
                        RingActionId::ImagePageOverview;
                    app.settings.ring_shortcuts.mouse_buttons_image.middle =
                        RingActionId::ImagePageOverview;
                    app.settings.ring_shortcuts.image.slots[0] = RingActionId::ImagePageOverview;
                    app.settings.ring_shortcuts.mouse_gestures_image.bindings =
                        vec![crate::ring_shortcut::MouseGestureBinding::new(
                            vec![MouseGestureDirection::Up],
                            RingActionId::ImagePageOverview,
                        )];
                    if state > 0 {
                        c1_install(app, key);
                        if state == 1 {
                            let data = app
                                .settings
                                .ring_shortcuts
                                .screens
                                .get_mut(Screen::PageOverview.name())
                                .unwrap();
                            *data = ScreenAssignments {
                                back: Some(RingActionId::None),
                                forward: Some(RingActionId::None),
                                middle: Some(RingActionId::None),
                                gestures: vec![crate::ring_shortcut::MouseGestureBinding::new(
                                    vec![MouseGestureDirection::Up],
                                    RingActionId::None,
                                )],
                                ring: [("up".into(), RingActionId::None)].into_iter().collect(),
                            };
                        }
                    }
                    let opened: &[Screen] = if open { &[Screen::PageOverview] } else { &[] };
                    let slot = match entry {
                        1 | 3 => AssignmentSlot::Button(MouseButtonSlot::Back),
                        2 | 4 => AssignmentSlot::Button(MouseButtonSlot::Forward),
                        5 => AssignmentSlot::Button(MouseButtonSlot::Middle),
                        7 => AssignmentSlot::Gesture(&[MouseGestureDirection::Up]),
                        _ => AssignmentSlot::Ring(RingDirection::Up),
                    };
                    let resolved =
                        app.resolved_input_assignment(Screen::PageOverview, slot, opened);
                    let own = open && state > 0;
                    let button_nav = matches!(entry, 1..=4);
                    let expected = if own {
                        if state == 1 {
                            RingActionId::None
                        } else {
                            RingActionId::Key(key)
                        }
                    } else if button_nav {
                        RingActionId::None
                    } else {
                        RingActionId::ImagePageOverview
                    };
                    if resolved.action != expected
                        || (resolved.source == AssignmentSource::Screen) != own
                    {
                        failures.push(format!(
                            "resolve open={open} state={state} entry={entry}: {resolved:?}"
                        ));
                    }
                    let pattern = [MouseGestureDirection::Up];
                    let guide_slot = if entry == 7 {
                        AssignmentSlot::Gesture(&pattern)
                    } else if entry == 5 {
                        AssignmentSlot::Button(MouseButtonSlot::Middle)
                    } else if entry <= 4 {
                        AssignmentSlot::Button(if entry == 1 || entry == 3 {
                            MouseButtonSlot::Back
                        } else {
                            MouseButtonSlot::Forward
                        })
                    } else {
                        AssignmentSlot::Ring(RingDirection::Up)
                    };
                    let actions = app.page_overview_executable_actions();
                    let label = app.assignment_guide_label(
                        Screen::PageOverview,
                        guide_slot,
                        RingShortcutContext::ImageFullscreen,
                        Some(&actions),
                        opened,
                    );
                    if label != expected.label_for_context(RingShortcutContext::ImageFullscreen) {
                        failures.push(format!(
                            "guide open={open} state={state} entry={entry}: {label}"
                        ));
                    }
                    let before = c1_snapshot(app);
                    let input = viewer_input(app, vec![]);
                    ctx.run_pass(input, |ctx| {
                        c1_deliver_with_screens(app, ctx, entry, false, opened)
                    })
                    .drop_without_applying_deltas();
                    let changed = c1_snapshot(app) != before;
                    let expected_change = if own { state == 2 } else { !button_nav };
                    if changed != expected_change {
                        failures.push(format!(
                            "execute open={open} state={state} entry={entry}: changed={changed}"
                        ));
                    }
                });
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_c1_gesture_none_match_shadows_only_that_pattern() {
    use crate::assigned_route::{AssignmentSlot, AssignmentSource, ScreenAssignments};
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Fullscreen, |app, _ctx| {
        let settings = &mut app.settings.ring_shortcuts;
        settings.mouse_gestures_image.bindings = vec![
            crate::ring_shortcut::MouseGestureBinding::new(
                vec![MouseGestureDirection::Up],
                RingActionId::ImagePageOverview,
            ),
            crate::ring_shortcut::MouseGestureBinding::new(
                vec![MouseGestureDirection::Down],
                RingActionId::ToggleWindowMode,
            ),
        ];
        settings.screens.insert(
            Screen::PageOverview.name().into(),
            ScreenAssignments {
                gestures: vec![crate::ring_shortcut::MouseGestureBinding::new(
                    vec![MouseGestureDirection::Up],
                    RingActionId::None,
                )],
                ..Default::default()
            },
        );
        for (direction, action, source) in [
            (
                MouseGestureDirection::Up,
                RingActionId::None,
                AssignmentSource::Screen,
            ),
            (
                MouseGestureDirection::Down,
                RingActionId::ToggleWindowMode,
                AssignmentSource::Image,
            ),
        ] {
            let resolved = app.resolved_input_assignment(
                Screen::PageOverview,
                AssignmentSlot::Gesture(&[direction]),
                &[Screen::PageOverview],
            );
            assert_eq!((resolved.action, resolved.source), (action, source));
        }
        let rows = app.assignment_gesture_bindings(
            Screen::PageOverview,
            RightDragContext::ImageFullscreen,
            &[Screen::PageOverview],
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].action, RingActionId::None);
        assert_eq!(rows[1].action, RingActionId::ToggleWindowMode);
    });
}

#[test]
fn assigned_c1_closed_and_unavailable_actions_never_reach_background_image() {
    use crate::app::assigned_action::{AssignedOutcome, RingScriptPhase};
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Fullscreen, |app, ctx| {
        let input = viewer_input(app, vec![]);
        ctx.run_pass(input, |ctx| {
            let before = c1_snapshot(app);
            let zoom = app.fs_zoom;
            for key in [
                KeyAction::FsZoomIn,
                KeyAction::FsPageNext,
                KeyAction::FsClose,
            ] {
                let press =
                    app.assigned_press(ctx, Screen::PageOverview, key, None, false, "c1-invalid");
                assert!(matches!(
                    app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                    AssignedOutcome::Rejected(_)
                ));
                assert_eq!(c1_snapshot(app), before);
                assert_eq!(app.fs_zoom, zoom);
            }
            let stale = app.assigned_press(
                ctx,
                Screen::PageOverview,
                KeyAction::FsPageOverviewToggle,
                None,
                false,
                "c1-closed",
            );
            app.close_page_overview_with_ctx(ctx);
            assert!(matches!(
                app.run_assigned_action(ctx, stale, RingScriptPhase::BeforeRender),
                AssignedOutcome::Rejected(_)
            ));
            assert!(
                app.page_overview.session().is_none(),
                "closed press must not reopen"
            );
        })
        .drop_without_applying_deltas();
    });
}

#[test]
fn assigned_c1_mounted_window_changes_only_its_own_overview() {
    use crate::app::DetachedWindowState;
    let ctx = egui::Context::default();
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    configure(&mut env, &ctx, &root, Mode::MainWindow);
    assert!(env.open_page_overview(surface(), Default::default()));
    let mut contexts = Vec::new();
    for id in [12121, 12122] {
        let folder = root.join(format!("window-{id}"));
        let context = env.push_window_context_for_test(&ctx, id, |owner| {
            configure(owner, &ctx, &folder, Mode::Detached);
            assert!(owner.open_page_overview(surface(), Default::default()));
            c1_install(owner, KeyAction::FsPageOverviewColumnsMore);
        });
        contexts.push(context);
        env.transition_detached_window_state(id, DetachedWindowState::Parked, "c1-owner-test");
    }
    let root_before = c1_snapshot(&env);
    let mut sibling_before = None;
    env.with_window_context_for_test(contexts[1], |owner| {
        sibling_before = Some(c1_snapshot(owner))
    });
    env.with_window_context_for_test(contexts[0], |owner| {
        let before = c1_snapshot(owner);
        let input = viewer_input(owner, vec![]);
        ctx.run_pass(input, |ctx| c1_deliver(owner, ctx, 6, false))
            .drop_without_applying_deltas();
        assert_ne!(c1_snapshot(owner), before);
    });
    assert_eq!(c1_snapshot(&env), root_before);
    env.with_window_context_for_test(contexts[1], |owner| {
        assert_eq!(Some(c1_snapshot(owner)), sibling_before)
    });
}

#[test]
fn assigned_c1_front_menu_and_seek_strip_match_the_key_receivers() {
    let mut failures = Vec::new();
    for seek in [false, true] {
        for key in c1_actions() {
            let mut reference = None;
            for entry in 0..9 {
                fixture(Mode::Fullscreen, |app, ctx| {
                    c1_prepare(app, ctx, Mode::Fullscreen, key);
                    c1_install(app, key);
                    let input = viewer_input(app, vec![key_press(egui::Key::F16)]);
                    ctx.run_pass(input, |ctx| {
                        let id = if seek {
                            egui::Id::unique("fullscreen_still_seek_strip").with("popup")
                        } else {
                            egui::Id::unique("c1-front-menu")
                        };
                        egui::Popup::open_id(ctx, id);
                        c1_deliver(app, ctx, entry, false);
                        let observed = c1_snapshot(app);
                        if entry == 0 {
                            reference = Some(observed);
                        } else if reference.as_ref() != Some(&observed) {
                            failures.push(format!(
                                "seek={seek} {key:?} entry={entry}: {observed} != {reference:?}"
                            ));
                        }
                    })
                    .drop_without_applying_deltas();
                });
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn assigned_c1_xbutton_and_browser_same_pass_coalesce_with_forward_precedence() {
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Fullscreen, |app, ctx| {
        c1_install(app, KeyAction::FsPageOverviewColumnsMore);
        let before = app.page_overview_view().unwrap().preferred_columns;
        let input = viewer_input(
            app,
            vec![egui::Event::PointerButton {
                pos: egui::pos2(50.0, 50.0),
                button: egui::PointerButton::Extra2,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        ctx.run_pass(input, |ctx| {
            let presses = crate::MouseNavPresses {
                count: 1,
                has_non_repeat: true,
            };
            assert!(app.dispatch_page_overview_mouse_navigation_with_screens(
                ctx,
                presses,
                presses,
                &[Screen::PageOverview]
            ));
            assert_eq!(
                app.page_overview_view().unwrap().preferred_columns,
                before + 1
            );
        })
        .drop_without_applying_deltas();
    });
}
