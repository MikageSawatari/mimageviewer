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
            app.detached_viewer_borderless_transition
                .map(|t| (format!("{:?}", t.phase), t.target_borderless)),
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
    app.items_generation = app.items_generation.wrapping_add(1);
    configure_page_count(app, ctx, &root.join("book-b"), mode, 96);
    app.settings.video_in_window_mode = matches!(mode, Mode::MainWindow);
    app.note_input_surface(crate::app::ActionSurface::Viewer);
    app.settings.detached_viewer_enabled = false;
    app.settings.detached_viewer_open_images_in_window = false;
    app.show_context_shortcuts_help = false;
    app.settings.always_on_top = false;
    app.cvd_sim.enabled = false;
    assert!(app.open_page_overview(surface(), Default::default()));
    assert_eq!(app.page_overview_view().unwrap().projection.len(), 96);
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
            app.dispatch_added_screen_mouse_navigation_with_screens(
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
            app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
        }
        7 => {
            let command = app.right_drag_mouse_gesture_command_with_screens(
                RightDragContext::ImageFullscreen,
                &[MouseGestureDirection::Up],
                opened,
            );
            app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
        }
        _ => unreachable!(),
    }
}

crate::test_parts::in_parts!(assigned_c1_all_actions_all_entries_match_initial_key_and_have_an_effect_parts => assigned_c1_all_actions_all_entries_match_initial_key_and_have_an_effect [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
fn assigned_c1_all_actions_all_entries_match_initial_key_and_have_an_effect(
    part: usize,
    parts: usize,
) {
    let _foreground = crate::test_native_focus::scoped(1, 1, true);
    let mut failures = Vec::new();
    for mode in [Mode::Fullscreen, Mode::MainWindow, Mode::Detached] {
        for key in crate::test_parts::rows_of(c1_actions(), part, parts) {
            let mut reference = None;
            for entry in 0..9 {
                fixture(mode, |app, ctx| {
                    c1_prepare(app, ctx, mode, key);
                    c1_install(app, key);
                    let before = c1_snapshot(app);
                    let eligible = app.page_overview_executable_actions().contains(&key);
                    let input = viewer_input(app, vec![key_press(egui::Key::F16)]);
                    let output = crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
                        c1_deliver(app, ctx, entry, false)
                    });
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

crate::test_parts::in_parts!(assigned_c1_owner_and_browser_repeat_follow_overview_keys_parts => assigned_c1_owner_and_browser_repeat_follow_overview_keys [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
fn assigned_c1_owner_and_browser_repeat_follow_overview_keys(part: usize, parts: usize) {
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase, cache_keyboard_owner};
    let mut failures = Vec::new();
    for key in crate::test_parts::rows_of(c1_actions(), part, parts) {
        for entry in 1..9 {
            for blocked in 0..4 {
                fixture(Mode::Fullscreen, |app, ctx| {
                    c1_prepare(app, ctx, Mode::Fullscreen, key);
                    c1_install(app, key);
                    let input = viewer_input(app, vec![]);
                    crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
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
                crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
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
                    // Direct legacy button calls inherit the image profile and can close overview.
                    // Browser navigation has no inherited back/forward route on this screen.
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
                    let browser_nav = matches!(entry, 3 | 4);
                    let resolve_button_nav = matches!(entry, 1..=4);
                    let expected = if own {
                        if state == 1 {
                            RingActionId::None
                        } else {
                            RingActionId::Key(key)
                        }
                    } else if resolve_button_nav {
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
                    let guide_expected = if !own && resolve_button_nav {
                        RingActionId::ImagePageOverview
                    } else {
                        expected.clone()
                    };
                    if label
                        != guide_expected.label_for_context(RingShortcutContext::ImageFullscreen)
                    {
                        failures.push(format!(
                            "guide open={open} state={state} entry={entry}: {label}"
                        ));
                    }
                    let before = c1_snapshot(app);
                    let input = viewer_input(app, vec![]);
                    crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
                        c1_deliver_with_screens(app, ctx, entry, false, opened)
                    })
                    .drop_without_applying_deltas();
                    let changed = c1_snapshot(app) != before;
                    let expected_change = if own { state == 2 } else { !browser_nav };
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
        assert_eq!(rows[0].1.action, RingActionId::None);
        assert_eq!(rows[1].1.action, RingActionId::ToggleWindowMode);
    });
}

#[test]
fn assigned_c1_closed_and_unavailable_actions_never_reach_background_image() {
    use crate::app::assigned_action::{AssignedOutcome, RingScriptPhase};
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Fullscreen, |app, ctx| {
        let input = viewer_input(app, vec![]);
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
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
        let context = env.build_active_context_for_test(
            Some(id),
            crate::app::DetachedSource::Image,
            |owner| {
                configure(owner, &ctx, &folder, Mode::Detached);
                c1_install(owner, KeyAction::FsPageOverviewColumnsMore);
            },
        );
        env.with_window_context_for_test(context, |owner| {
            assert!(owner.open_page_overview(surface(), Default::default()));
        });
        contexts.push(context);
        env.transition_detached_window_state(id, DetachedWindowState::Parked, "c1-owner-test");
    }
    let root_before = c1_snapshot(&env);
    let mut sibling_before = None;
    env.with_window_context_for_test(contexts[1], |owner| {
        sibling_before = Some(c1_snapshot(owner))
    });
    env.begin_active_detached_session(12121, crate::app::DetachedSource::Image);
    env.with_window_context_for_test(contexts[0], |owner| {
        let before = c1_snapshot(owner);
        let input = viewer_input(owner, vec![]);
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| c1_deliver(owner, ctx, 6, false))
            .drop_without_applying_deltas();
        assert_ne!(c1_snapshot(owner), before);
    });
    assert_eq!(c1_snapshot(&env), root_before);
    env.with_window_context_for_test(contexts[1], |owner| {
        assert_eq!(Some(c1_snapshot(owner)), sibling_before)
    });
}

crate::test_parts::in_parts!(assigned_c1_front_menu_and_seek_strip_match_the_key_receivers_parts => assigned_c1_front_menu_and_seek_strip_match_the_key_receivers [p0 p1 p2 p3 p4 p5 p6 p7 p8 p9 p10 p11 p12 p13 p14 p15]);
fn assigned_c1_front_menu_and_seek_strip_match_the_key_receivers(part: usize, parts: usize) {
    let mut failures = Vec::new();
    for seek in [false, true] {
        for key in crate::test_parts::rows_of(c1_actions(), part, parts) {
            let mut reference = None;
            for entry in 0..9 {
                fixture(Mode::Fullscreen, |app, ctx| {
                    c1_prepare(app, ctx, Mode::Fullscreen, key);
                    c1_install(app, key);
                    let input = viewer_input(app, vec![key_press(egui::Key::F16)]);
                    crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
                        let id = if seek {
                            egui::Id::unique("fullscreen_still_seek_strip").with("popup")
                        } else {
                            egui::Id::unique("fs_rotation_btn").with("popup")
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
        app.settings
            .ring_shortcuts
            .screens
            .get_mut(Screen::PageOverview.name())
            .unwrap()
            .back = Some(RingActionId::Key(KeyAction::FsPageOverviewColumnsLess));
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
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
            let presses = crate::MouseNavPresses {
                count: 1,
                has_non_repeat: true,
            };
            assert!(
                app.dispatch_added_screen_mouse_navigation_with_screens(
                    ctx,
                    presses,
                    presses,
                    &[Screen::PageOverview]
                )
                .is_some()
            );
            assert_eq!(
                app.page_overview_view().unwrap().preferred_columns,
                before + 1
            );
        })
        .drop_without_applying_deltas();
    });
}

#[test]
fn assigned_added_screens_browser_root_then_viewer_preserves_or_discards_at_receiver() {
    use crate::keymap::OperationScreenId as Screen;
    for editor in [false, true] {
        for blocked in 0..3 {
            fixture(Mode::Fullscreen, |app, ctx| {
                let screen = if editor {
                    Screen::Erase
                } else {
                    Screen::PageOverview
                };
                let key = if editor {
                    KeyAction::ErasePaintMode
                } else {
                    KeyAction::FsPageOverviewColumnsMore
                };
                if editor {
                    app.close_page_overview_with_ctx(ctx);
                    app.erase_mode = true;
                    app.erase_paint_mode = false;
                }
                app.settings.ring_shortcuts.screens.insert(
                    screen.name().into(),
                    crate::assigned_route::ScreenAssignments {
                        forward: Some(RingActionId::Key(key)),
                        ..Default::default()
                    },
                );
                crate::take_pending_mouse_nav();
                crate::record_pending_mouse_nav_for_test(true, false);
                let mut root = viewer_input(app, vec![]);
                root.viewport_id = egui::ViewportId::ROOT;
                root.focused = false;
                root.viewports.insert(
                    egui::ViewportId::ROOT,
                    egui::ViewportInfo {
                        focused: Some(false),
                        ..Default::default()
                    },
                );
                crate::test_ui::run_1212_pass(&ctx, root, |ctx| {
                    app.handle_fullscreen_root_key_input(ctx);
                    assert!(
                        !app.drain_added_screen_navigation_with_screens(ctx, &[screen])
                            .is_some()
                    );
                })
                .drop_without_applying_deltas();
                let columns = app.page_overview_view().map(|v| v.preferred_columns);
                let viewer = viewer_input(app, vec![]);
                crate::test_ui::run_1212_pass(&ctx, viewer, |ctx| {
                    app.show_preferences = blocked == 2;
                    if blocked == 1 {
                        crate::keyboard_input::cache_keyboard_owner(
                            ctx,
                            crate::keyboard_input::KeyboardOwner::TextInput {
                                viewport: ctx.viewport_id(),
                                widget_id: egui::Id::unique("receiver-editor"),
                                phase: crate::keyboard_input::TextInputPhase::Focused,
                            },
                        );
                    }
                    assert_eq!(
                        app.drain_added_screen_navigation_with_screens(ctx, &[screen])
                            .is_some(),
                        blocked == 0
                    );
                    assert_eq!(crate::take_pending_mouse_nav(), Default::default());
                })
                .drop_without_applying_deltas();
                if editor {
                    assert_eq!(app.erase_paint_mode, blocked == 0);
                } else {
                    assert_eq!(
                        app.page_overview_view().unwrap().preferred_columns,
                        columns.unwrap() + u8::from(blocked == 0)
                    );
                }
            });
        }
    }
}

#[test]
fn assigned_c1_owner_resolution_retains_origin_and_drops_closed_overview_command() {
    use crate::assigned_route::AssignmentOrigin;
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Detached, |app, ctx| {
        c1_install(app, KeyAction::FsPageOverviewToggle);
        let window = app.detached_viewer_window_id().unwrap();
        let command = app.right_drag_ring_command_for_owner_with_screens(
            RightDragOwner::DetachedWindow(window),
            RingShortcutContext::ImageFullscreen,
            RingDirection::Up,
            "owner-origin",
            &[Screen::PageOverview],
        );
        assert!(matches!(
            &command,
            RightDragCommand::RingShortcut {
                origin: AssignmentOrigin::Own(Screen::PageOverview),
                action: RingActionId::ImagePageOverview,
                ..
            }
        ));
        app.close_page_overview_with_ctx(ctx);
        let input = viewer_input(app, vec![]);
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
            app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
            assert!(app.page_overview.session().is_none());
        })
        .drop_without_applying_deltas();
    });
}

#[test]
fn assigned_c1_parked_owner_screen_is_read_without_mounting() {
    use crate::assigned_route::{AssignmentOrigin, ScreenAssignments};
    use crate::keymap::OperationScreenId as Screen;
    let ctx = egui::Context::default();
    let mut env = crate::app::setup_app_for_test();
    let root = env.tmp.path().to_path_buf();
    let target =
        env.build_active_context_for_test(Some(12131), crate::app::DetachedSource::Image, |app| {
            configure(app, &ctx, &root, Mode::Detached)
        });
    env.with_window_context_for_test(target, |app| {
        assert!(app.open_page_overview(surface(), Default::default()))
    });
    env.build_active_context_for_test(Some(12132), crate::app::DetachedSource::Image, |app| {
        configure(app, &ctx, &root, Mode::Detached)
    });
    env.settings.ring_shortcuts.image.slots[0] = RingActionId::ImagePageOverview;
    env.settings.ring_shortcuts.screens.insert(
        Screen::PageOverview.name().into(),
        ScreenAssignments {
            ring: [("up".into(), RingActionId::None)].into_iter().collect(),
            ..Default::default()
        },
    );
    let command = env.right_drag_ring_command_for_owner_with_screens(
        RightDragOwner::DetachedWindow(12131),
        RingShortcutContext::ImageFullscreen,
        RingDirection::Up,
        "parked-origin",
        &[Screen::PageOverview],
    );
    assert!(matches!(
        command,
        RightDragCommand::RingShortcut {
            origin: AssignmentOrigin::Own(Screen::PageOverview),
            action: RingActionId::None,
            ..
        }
    ));
    let image = env.right_drag_ring_command_for_owner_with_screens(
        RightDragOwner::DetachedWindow(12132),
        RingShortcutContext::ImageFullscreen,
        RingDirection::Up,
        "image-origin",
        &[Screen::PageOverview],
    );
    assert!(matches!(
        image,
        RightDragCommand::RingShortcut {
            origin: AssignmentOrigin::Legacy(Screen::Image),
            action: RingActionId::ImagePageOverview,
            ..
        }
    ));
}

#[test]
fn assigned_c1_navigation_repeat_has_a_positive_acceptance_path() {
    use crate::keymap::OperationScreenId as Screen;
    for key in [
        KeyAction::FsCtrlNavPrev,
        KeyAction::FsCtrlNavNext,
        KeyAction::FsSiblingPrev,
        KeyAction::FsSiblingNext,
    ] {
        fixture(Mode::Fullscreen, |app, ctx| {
            c1_prepare(app, ctx, Mode::Fullscreen, key);
            c1_install(app, key);
            let input = viewer_input(app, vec![]);
            crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
                assert!(app.page_overview_assignment_allowed(ctx, key, true));
                app.dispatch_mouse_button_with_repeat_and_screens(
                    ctx,
                    MouseButtonSlot::Forward,
                    crate::app::ActionSurface::Viewer,
                    "browser-repeat",
                    true,
                    &[Screen::PageOverview],
                );
                assert!(app.page_overview.session().is_none());
                assert!(app.folder_nav_in_flight());
            })
            .drop_without_applying_deltas();
        });
    }
}

#[test]
fn assigned_c1_duplicate_rows_keep_their_ids_and_legacy_key_is_not_none() {
    use crate::assigned_route::AssignmentOrigin;
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Fullscreen, |app, ctx| {
        app.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![
            crate::ring_shortcut::MouseGestureBinding::new(
                vec![MouseGestureDirection::Up],
                RingActionId::ImageSlideshow,
            ),
            crate::ring_shortcut::MouseGestureBinding::new(
                vec![MouseGestureDirection::Up],
                RingActionId::Key(KeyAction::FsZoomIn),
            ),
        ];
        let bindings = app.assignment_gesture_bindings(
            Screen::PageOverview,
            RightDragContext::ImageFullscreen,
            &[],
        );
        let actions = app.page_overview_executable_actions();
        for ((origin, row), expected) in bindings.iter().zip([
            RingActionId::ImageSlideshow,
            RingActionId::Key(KeyAction::FsZoomIn),
        ]) {
            assert_eq!(row.action, expected);
            assert_eq!(
                app.assignment_action_label(
                    *origin,
                    &row.action,
                    RingShortcutContext::ImageFullscreen,
                    Some(&actions),
                    crate::assigned_route::AssignmentInput::Gesture
                ),
                App::ring_runtime_label_for_actions(
                    RingShortcutContext::ImageFullscreen,
                    &expected,
                    Some(&actions)
                )
            );
        }
        let command = app.right_drag_mouse_gesture_command_with_screens(
            RightDragContext::ImageFullscreen,
            &[MouseGestureDirection::Up],
            &[],
        );
        assert!(matches!(
            &command,
            RightDragCommand::MouseGesture {
                origin: AssignmentOrigin::Legacy(Screen::Image),
                action: RingActionId::ImageSlideshow,
                ..
            }
        ));
        let input = viewer_input(app, vec![]);
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
            app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
        })
        .drop_without_applying_deltas();
        assert!(app.page_overview.session().is_some());
        assert!(!app.slideshow_playing);
        assert!(app.fs_feedback_toast.as_ref().unwrap().0.contains("無効:"));
        app.settings
            .ring_shortcuts
            .mouse_gestures_image
            .bindings
            .remove(0);
        let key_command = app.right_drag_mouse_gesture_command_with_screens(
            RightDragContext::ImageFullscreen,
            &[MouseGestureDirection::Up],
            &[],
        );
        assert!(matches!(
            key_command,
            RightDragCommand::MouseGesture {
                action: RingActionId::Key(KeyAction::FsZoomIn),
                ..
            }
        ));
    });
}

#[test]
fn assigned_c1_edge_noop_is_an_executed_outcome_without_rejection_log() {
    use crate::app::assigned_action::{AssignedOutcome, RingScriptPhase};
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Fullscreen, |app, ctx| {
        let input = viewer_input(app, vec![]);
        crate::test_ui::run_1212_pass(&ctx, input, |ctx| {
            let before = c1_snapshot(app);
            let press = app.assigned_press(
                ctx,
                Screen::PageOverview,
                KeyAction::FsPageOverviewFirst,
                None,
                false,
                "edge-noop",
            );
            assert!(matches!(
                app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                AssignedOutcome::Executed { .. }
            ));
            assert_eq!(c1_snapshot(app), before);
        })
        .drop_without_applying_deltas();
    });
}

crate::test_parts::in_parts!(assigned_pad_target_owner_parts => assigned_pad_key_uses_target_owner_and_repaints_fullscreen_and_f12 [p0 p1 p2 p3 p4 p5 p6 p7]);
fn assigned_pad_key_uses_target_owner_and_repaints_fullscreen_and_f12(part: usize, parts: usize) {
    use crate::keyboard_input::{KeyboardOwner, TextInputPhase, cache_keyboard_owner};
    use crate::keymap::OperationScreenId as Screen;
    let cases = [Mode::Fullscreen, Mode::Detached]
        .into_iter()
        .flat_map(|mode| {
            (0..4).flat_map(move |surface_kind| {
                (0..3).flat_map(move |root_owner| {
                    (0..4).map(move |target_block| (mode, surface_kind, root_owner, target_block))
                })
            })
        })
        .collect::<Vec<_>>();
    for (mode, surface_kind, root_owner, target_block) in
        crate::test_parts::rows_of(cases, part, parts)
    {
        fixture(mode, |app, ctx| {
            let key = if surface_kind == 1 {
                KeyAction::FsPageOverviewColumnsMore
            } else if surface_kind == 0 {
                KeyAction::FsZoomIn
            } else {
                KeyAction::HelpShowContextShortcuts
            };
            if surface_kind != 1 {
                app.close_page_overview_with_ctx(ctx);
            }
            if surface_kind >= 2 {
                let path = app.items[0]
                    .file_operation_path()
                    .unwrap()
                    .with_extension(if surface_kind == 2 { "mp4" } else { "flac" });
                app.items[0] = if surface_kind == 2 {
                    GridItem::Video(path)
                } else {
                    GridItem::Audio(path)
                };
                app.rebuild_page_identities_for_test();
                app.fs_cache.remove(&0); // disconnected egui media owner; no native presenter
            }
            let target = app.fullscreen_viewport_id();
            assert_ne!(target, egui::ViewportId::ROOT);
            app.note_viewer_input_surface_for_test();
            app.settings.ring_shortcuts.image.slots[RingDirection::Up.slot_index()] =
                RingActionId::Key(key);
            app.settings.ring_shortcuts.video.slots[RingDirection::Up.slot_index()] =
                RingActionId::Key(key);
            app.settings.ring_shortcuts.screens.insert(
                Screen::PageOverview.name().into(),
                crate::assigned_route::ScreenAssignments {
                    ring: [("up".into(), RingActionId::Key(key))]
                        .into_iter()
                        .collect(),
                    ..Default::default()
                },
            );
            let target_input = viewer_input(app, vec![]);
            crate::test_ui::run_1212_pass(&ctx, target_input, |ctx| {
                if target_block == 1 {
                    ctx.root_ui(|ui| {
                        let mut text = String::from("target text");
                        ui.text_edit_singleline(&mut text).request_focus();
                    });
                } else {
                    app.keyboard_owner_for_pass(ctx);
                }
                if target_block == 2 {
                    egui::Popup::open_id(ctx, egui::Id::unique("pad-target-popup"));
                }
            })
            .drop_without_applying_deltas();
            let before = (
                app.fs_zoom,
                app.page_overview_view().map(|v| v.preferred_columns),
                app.show_context_shortcuts_help,
            );
            // A headless root pass may retire a child absent from its show tree.
            // Observe the actual target repaint request, before FullOutput drops that child.
            let repaints = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let observed = repaints.clone();
            ctx.set_repaint_observer(move |info| {
                observed
                    .lock()
                    .unwrap()
                    .push((info.viewport_id, info.delay));
            });
            let mut root_input = viewer_input(app, vec![]);
            root_input.viewport_id = egui::ViewportId::ROOT;
            // The desktop backend reports the child size here; column changes read it.
            root_input.viewports.get_mut(&target).unwrap().inner_rect = Some(surface());
            root_input.viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    focused: Some(false),
                    ..Default::default()
                },
            );
            let output = crate::test_ui::run_1212_pass(&ctx, root_input, |ctx| {
                match root_owner {
                    0 => cache_keyboard_owner(
                        ctx,
                        KeyboardOwner::TextInput {
                            viewport: egui::ViewportId::ROOT,
                            widget_id: egui::Id::unique("main-search"),
                            phase: TextInputPhase::Focused,
                        },
                    ),
                    1 => cache_keyboard_owner(
                        ctx,
                        KeyboardOwner::FocusedUi {
                            viewport: egui::ViewportId::ROOT,
                            widget_id: egui::Id::unique("main-button"),
                        },
                    ),
                    _ => {
                        egui::Popup::open_id(ctx, egui::Id::unique("main-only-popup"));
                    }
                }
                app.show_preferences = target_block == 3;
                repaints.lock().unwrap().clear();
                app.trigger_gamepad_ring_action_with_screens(
                    ctx,
                    RingDirection::Up,
                    &[Screen::PageOverview],
                );
            });
            let after = (
                app.fs_zoom,
                app.page_overview_view().map(|v| v.preferred_columns),
                app.show_context_shortcuts_help,
            );
            assert_eq!(
                before != after,
                target_block == 0,
                "{mode:?} surface={surface_kind} root={root_owner} target={target_block}"
            );
            assert_eq!(
                repaints
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(viewport, delay)| *viewport == target && delay.is_zero()),
                target_block == 0,
                "target repaint: {mode:?} surface={surface_kind} root={root_owner} target={target_block}"
            );
            output.drop_without_applying_deltas();
        });
    }
}

#[test]
fn assigned_edit_guide_and_result_share_own_unavailability_but_keep_common_labels() {
    use crate::assigned_route::{AssignmentInput, AssignmentOrigin, AssignmentSlot};
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::MainWindow, |app, ctx| {
        app.close_page_overview_with_ctx(ctx);
        app.erase_mode = true;
        let invalid = RingActionId::Key(KeyAction::FsZoomIn);
        app.settings.ring_shortcuts.screens.insert(
            Screen::Erase.name().into(),
            crate::assigned_route::ScreenAssignments {
                gestures: vec![crate::ring_shortcut::MouseGestureBinding::new(
                    vec![MouseGestureDirection::Up],
                    invalid.clone(),
                )],
                ..Default::default()
            },
        );
        let label = app.assignment_guide_label(
            Screen::Erase,
            AssignmentSlot::Gesture(&[MouseGestureDirection::Up]),
            RingShortcutContext::ImageFullscreen,
            None,
            &[Screen::Erase],
        );
        assert!(label.starts_with("無効:"));
        let reason = crate::assigned_route::Unavailable::WrongScreen(Screen::Erase).message();
        assert!(label.contains(reason.as_str()));
        let command = app.right_drag_mouse_gesture_command_with_screens(
            RightDragContext::EditMode,
            &[MouseGestureDirection::Up],
            &[Screen::Erase],
        );
        app.settings
            .ring_shortcuts
            .mouse_gesture_result_toast_visible = true;
        let command = if let RightDragCommand::MouseGesture {
            context,
            origin,
            action,
            pattern_label,
            ..
        } = command
        {
            RightDragCommand::MouseGesture {
                context,
                origin,
                action,
                pattern_label,
                show_result_toast: true,
            }
        } else {
            panic!("gesture command");
        };
        crate::test_ui::run_1212_pass(&ctx, Default::default(), |ctx| {
            app.execute_right_drag_command_before_fullscreen_render(ctx, command.clone());
        })
        .drop_without_applying_deltas();
        assert_eq!(
            app.fs_feedback_toast.as_ref().map(|toast| toast.0.as_str()),
            Some(format!("[Gesture: ↑ {label}]").as_str())
        );
        for action in [
            invalid,
            RingActionId::ScriptSlot1,
            RingActionId::ImagePixelGrid,
        ] {
            assert_eq!(
                app.assignment_action_label(
                    AssignmentOrigin::Legacy(Screen::Erase),
                    &action,
                    RingShortcutContext::ImageFullscreen,
                    None,
                    AssignmentInput::Gesture
                ),
                App::ring_runtime_label_for_actions(
                    RingShortcutContext::ImageFullscreen,
                    &action,
                    None
                )
            );
        }
    });
}

#[test]
fn assigned_pad_live_text_focus_changes_and_retirement_need_no_owner_record() {
    fixture(Mode::Fullscreen, |app, ctx| {
        let target = app.fullscreen_viewport_id();
        let target_input = viewer_input(app, vec![]);
        crate::test_ui::run_1212_pass(&ctx, target_input, |ctx| {
            ctx.root_ui(|ui| {
                let mut text = String::from("text");
                ui.add(egui::TextEdit::singleline(&mut text).id(egui::Id::unique("pad-live-text")))
                    .request_focus();
            });
        })
        .drop_without_applying_deltas();
        assert!(!app.assigned_remote_owner_allowed(ctx, target));
        let target_input = viewer_input(app, vec![]);
        crate::test_ui::run_1212_pass(&ctx, target_input, |ctx| {
            crate::keyboard_input::cache_keyboard_owner(
                ctx,
                crate::keyboard_input::KeyboardOwner::Modal,
            );
            ctx.root_ui(|ui| {
                ui.push_id("pad-live-button", |ui| ui.button("button"))
                    .inner
                    .request_focus();
            });
        })
        .drop_without_applying_deltas();
        assert!(app.assigned_remote_owner_allowed(ctx, target));
        let _ = ctx.retire_viewport(target);
        crate::test_ui::run_1212_pass(&ctx, Default::default(), |_| {})
            .drop_without_applying_deltas();
        assert!(ctx.memory(|memory| memory.focused_in(target)).is_none());
        let target_input = viewer_input(app, vec![]);
        crate::test_ui::run_1212_pass(&ctx, target_input, |_| {}).drop_without_applying_deltas();
        assert!(app.assigned_remote_owner_allowed(ctx, target));
    });
}

#[test]
fn redesign_1319_runtime_gesture_matching_keeps_the_released_action_on_all_screens() {
    use crate::assigned_route::{self as route, AssignmentSlot};
    use crate::keymap::OperationScreenId as Screen;
    use crate::ring_shortcut::redesign_1319_tests::{
        legacy_fixture, released_action, released_pattern,
    };
    fixture(Mode::MainWindow, |app, _ctx| {
        let mut original = legacy_fixture();
        for screen in [Screen::PageOverview, Screen::Erase, Screen::Crop] {
            original
                .screens
                .entry(screen.name().into())
                .or_default()
                .gestures = vec![
                crate::ring_shortcut::MouseGestureBinding::new(
                    vec![MouseGestureDirection::Right],
                    RingActionId::None,
                ),
                crate::ring_shortcut::MouseGestureBinding::new(
                    vec![MouseGestureDirection::Right, MouseGestureDirection::Right],
                    RingActionId::CopyFiles,
                ),
            ];
        }
        app.settings.ring_shortcuts = original.clone();
        app.settings.ring_shortcuts.sanitize();
        let patterns = [
            vec![MouseGestureDirection::Right, MouseGestureDirection::Down],
            vec![MouseGestureDirection::Right],
            vec![MouseGestureDirection::Down],
            vec![MouseGestureDirection::Left],
            vec![MouseGestureDirection::Up, MouseGestureDirection::Right],
            vec![MouseGestureDirection::Down, MouseGestureDirection::Left],
            vec![MouseGestureDirection::Up, MouseGestureDirection::Left],
            vec![
                MouseGestureDirection::Left,
                MouseGestureDirection::Up,
                MouseGestureDirection::Down,
            ],
        ];
        for screen in Screen::all() {
            let context = if screen.is_edit() {
                RightDragContext::EditMode
            } else {
                match screen {
                    Screen::Grid => RightDragContext::Grid,
                    Screen::Video => RightDragContext::VideoFullscreen,
                    _ => RightDragContext::ImageFullscreen,
                }
            };
            for pattern in &patterns {
                let expected = original
                    .screens
                    .get(screen.name())
                    .and_then(|fields| {
                        fields
                            .gestures
                            .iter()
                            .find(|row| released_pattern(&row.pattern).as_ref() == Some(pattern))
                    })
                    .map(|row| row.action.clone())
                    .unwrap_or_else(|| {
                        released_action(original.mouse_gesture_profile(context), pattern, context)
                    });
                let resolved = route::resolve(
                    &app.settings.ring_shortcuts,
                    screen,
                    AssignmentSlot::Gesture(pattern),
                    route::NEW_ASSIGNMENT_SCREENS,
                );
                let (_, matched) = app.resolve_input_origin(
                    screen,
                    AssignmentSlot::Gesture(pattern),
                    route::screen_for_right_drag(context),
                    route::NEW_ASSIGNMENT_SCREENS,
                );
                assert_eq!(resolved.action, expected, "resolve {screen:?} {pattern:?}");
                assert_eq!(matched, expected, "runtime match {screen:?} {pattern:?}");
            }
        }
    });
}
#[test]
fn redesign_1319_sorted_drag_guide_retains_origins_and_finds_selection_after_sorting() {
    use crate::assigned_route::{self as route, AssignmentOrigin};
    use crate::keymap::OperationScreenId as Screen;
    use crate::ring_shortcut::{MouseGestureBinding, MouseGestureState};
    use MouseGestureDirection as D;
    fixture(Mode::MainWindow, |app, _ctx| {
        app.settings.ring_shortcuts.mouse_gestures_image.bindings = vec![
            MouseGestureBinding::new(vec![D::Right], RingActionId::CopyFiles),
            MouseGestureBinding::new(vec![D::Up], RingActionId::ImageSlideshow),
            MouseGestureBinding::new(vec![D::Down], RingActionId::CopyFiles),
        ];
        app.settings
            .ring_shortcuts
            .screens
            .entry(Screen::PageOverview.name().into())
            .or_default()
            .gestures = vec![
            MouseGestureBinding::new(vec![D::Left], RingActionId::None),
            MouseGestureBinding::new(vec![D::Down], RingActionId::ImageSlideshow),
        ];
        app.settings.ring_shortcuts.set_right_drag_mode(
            RightDragContext::ImageFullscreen,
            RightDragMode::MouseGesture,
        );
        let before = app.settings.ring_shortcuts.clone();
        let bindings = app.assignment_gesture_bindings(
            Screen::PageOverview,
            RightDragContext::ImageFullscreen,
            route::NEW_ASSIGNMENT_SCREENS,
        );
        assert_eq!(
            bindings
                .iter()
                .map(|(o, b)| (*o, b.pattern.clone()))
                .collect::<Vec<_>>(),
            vec![
                (AssignmentOrigin::Legacy(Screen::Image), vec![D::Up]),
                (AssignmentOrigin::Own(Screen::PageOverview), vec![D::Down]),
                (AssignmentOrigin::Own(Screen::PageOverview), vec![D::Left]),
                (AssignmentOrigin::Legacy(Screen::Image), vec![D::Right]),
            ]
        );
        let mut gesture = MouseGestureState::new(
            RightDragOwner::Root,
            RightDragContext::ImageFullscreen,
            std::time::Instant::now(),
            egui::pos2(50.0, 50.0),
        );
        gesture.pattern = vec![D::Down];
        gesture.armed = true;
        app.mouse_gesture = Some(gesture);
        let actions = app.page_overview_executable_actions();
        let Some(RightDragGuide::Gesture {
            rows, selected_row, ..
        }) = app.right_drag_guide_for_owner_with_actions_and_screens(
            RightDragOwner::Root,
            RightDragContext::ImageFullscreen,
            Some(&actions),
            route::NEW_ASSIGNMENT_SCREENS,
        )
        else {
            panic!("gesture guide missing");
        };
        assert_eq!(selected_row, Some(1));
        for (row, (origin, binding)) in rows.iter().zip(&bindings) {
            assert_eq!(
                row.value,
                app.assignment_action_label(
                    *origin,
                    &binding.action,
                    RingShortcutContext::ImageFullscreen,
                    Some(&actions),
                    route::AssignmentInput::Gesture
                )
            );
        }
        assert_eq!(
            app.settings.ring_shortcuts, before,
            "display sorting must not reorder saved arrays"
        );
    });
}

#[test]
fn reset_view_1391_remote_root_text_and_destination_drag_admission() {
    use crate::app::assigned_action::{
        AssignedOutcome, AssignedPress, AssignedSurface, RingScriptPhase,
    };
    use crate::keymap::OperationScreenId as Screen;
    fixture(Mode::Detached, |app, ctx| {
        app.close_page_overview();
        let target = app.fullscreen_viewport_id();
        let press = AssignedPress {
            surface: AssignedSurface::Image,
            screen: Screen::Image,
            action: KeyAction::FsResetView,
            operation_id: None,
            repeat: false,
            source: "reset-view-remote-test",
        };
        let pan = egui::vec2(45., 35.);
        let mouse = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(400., 300.),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        crate::test_ui::run_1212_pass(ctx, viewer_input(app, vec![]), |_| {})
            .drop_without_applying_deltas();
        app.fs_zoom = 2.;
        app.fs_pan = pan;
        crate::test_ui::run_1212_pass(ctx, Default::default(), |ctx| {
            ctx.root_ui(|ui| {
                let mut text = "root text".to_owned();
                ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .id(egui::Id::unique("reset-view-root-text")),
                )
                .request_focus();
            });
            assert!(ctx.egui_wants_keyboard_input());
            assert_eq!(app.assigned_remote_target(ctx, press), Some(target));
            assert!(matches!(
                app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                AssignedOutcome::Fullscreen { .. }
            ));
        })
        .drop_without_applying_deltas();
        assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));

        app.fs_zoom = 2.;
        app.fs_pan = pan;
        crate::test_ui::run_1212_pass(ctx, viewer_input(app, vec![mouse(true)]), |_| {
            app.fs_canvas_drag
                .set_pan_start(Some((egui::pos2(400., 300.), pan)));
        })
        .drop_without_applying_deltas();
        crate::test_ui::run_1212_pass(ctx, Default::default(), |ctx| {
            assert!(!ctx.input(|input| input.pointer.primary_down()));
            assert!(matches!(
                app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                AssignedOutcome::Rejected(_)
            ));
        })
        .drop_without_applying_deltas();
        assert_eq!((app.fs_zoom, app.fs_pan), (2., pan));
        // A release can be missed by a parked backing handler. Its stored start
        // must block this release pass only, even though the state is untouched.
        crate::test_ui::run_1212_pass(ctx, viewer_input(app, vec![mouse(false)]), |_| {})
            .drop_without_applying_deltas();
        crate::test_ui::run_1212_pass(ctx, Default::default(), |ctx| {
            assert!(matches!(
                app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                AssignedOutcome::Rejected(_)
            ));
        })
        .drop_without_applying_deltas();
        crate::test_ui::run_1212_pass(ctx, viewer_input(app, vec![]), |_| {})
            .drop_without_applying_deltas();
        crate::test_ui::run_1212_pass(ctx, Default::default(), |ctx| {
            assert!(matches!(
                app.run_assigned_action(ctx, press, RingScriptPhase::BeforeRender),
                AssignedOutcome::Fullscreen { .. }
            ));
        })
        .drop_without_applying_deltas();
        assert_eq!((app.fs_zoom, app.fs_pan), (1., egui::Vec2::ZERO));
    });
}
