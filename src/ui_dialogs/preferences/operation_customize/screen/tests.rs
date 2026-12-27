use super::*;
use egui_kittest::kittest::{NodeT, Queryable};
macro_rules! harness {
    ($scene:expr,$size:expr,$scale:expr) => {{
        let fixture = snapshots::OperationScreenSnapshot::new($scene);
        let mut h = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                crate::ime_focus::install_ime_input_policy(ctx);
            })
            .with_size($size)
            .with_pixels_per_point($scale)
            .build_ui_state(
                |ui, (f, outcome)| {
                    let result = show(
                        ui.ctx(),
                        &mut f.settings,
                        &mut f.state,
                        !crate::ime_focus::ime_input_active(ui.ctx()),
                    );
                    if result != Outcome::None {
                        *outcome = result;
                    }
                },
                (fixture, Outcome::None),
            );
        h.run_steps(8);
        h
    }};
}
fn key_event(key: egui::Key, repeat: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat,
        modifiers: egui::Modifiers::NONE,
    }
}
fn key_release_event(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    }
}
#[test]
fn operation_screen_unchanged_save_and_modal_cancel_preserve_the_draft() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.clone();
    h.get_by_label("保存して閉じる").click();
    h.run_steps(4);
    assert_eq!(h.state().1, Outcome::Save);
    assert_eq!(h.state().0.settings.keymap, before.keymap);
    assert_eq!(h.state().0.settings.ring_shortcuts, before.ring_shortcuts);
    for scene in [
        "key_before",
        "button",
        "direction",
        "draw_before",
        "remove",
        "discard",
    ] {
        for escape in [false, true] {
            let mut h = harness!(scene, egui::vec2(1093.0, 614.0), 1.0);
            let before = h.state().0.settings.clone();
            if escape {
                h.event(key_event(egui::Key::Escape, false));
                h.event(key_release_event(egui::Key::Escape));
            } else {
                h.get_by_label("やめる").click();
            }
            h.run_steps(4);
            assert!(matches!(h.state().0.state.small, SmallWindow::None));
            assert_eq!(h.state().0.settings.keymap, before.keymap);
            assert_eq!(h.state().0.settings.ring_shortcuts, before.ring_shortcuts);
        }
    }
}
#[test]
fn operation_screen_key_capture_text_policy_and_peer_checkbox_are_transactional() {
    for (action, text, valid) in [
        (KeyAction::GridMinimizeWindow, "F24", true),
        (KeyAction::FsNavigatorHold, "Ctrl", true),
        (KeyAction::FsZoomMode, "F24", true),
        (KeyAction::FsScrubZoomHold, "Ctrl+F24", true),
        (KeyAction::FsZoomMode, "Ctrl+F24", false),
        (KeyAction::GridMinimizeWindow, "not-a-key", false),
    ] {
        let mut h = harness!("key_before", egui::vec2(1093.0, 614.0), 1.0);
        h.state_mut().0.state.small = SmallWindow::KeyPick(KeyPick::new(action));
        h.run_steps(4);
        h.get_by_label("文字で入力").click();
        h.run_steps(4);
        let editor = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "追加するキー");
        editor.click();
        h.run_steps(2);
        h.event(egui::Event::Text(text.into()));
        h.run_steps(4);
        assert_eq!(
            windows::can_accept(&h.state().0.state.small, &h.state().0.settings),
            valid,
            "{action:?}/{text}"
        );
        if valid {
            h.get_by_label(windows::accept_label(&h.state().0.state.small))
                .click();
            h.run_steps(4);
            assert!(
                Keymap::for_assignment_preview(&h.state().0.settings.keymap)
                    .effective_chords(action)
                    .contains(
                        &crate::keymap::parse_chord_for_action(action, text)
                            .unwrap()
                            .unwrap()
                    )
            );
        } else {
            assert!(
                h.get_by_label(windows::accept_label(&h.state().0.state.small))
                    .accesskit_node()
                    .is_disabled()
            );
        }
    }
    let mut h = harness!("key_overlap", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_label("F24").click();
    h.run_steps(4);
    let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
        panic!("missing key window")
    };
    assert!(!k.remove_peers);
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .click();
    h.run_steps(4);
    assert!(
        Keymap::for_assignment_preview(&h.state().0.settings.keymap)
            .effective_chords(KeyAction::GridCopyPath)
            .contains(&Chord::key(crate::keymap::KeyName::F14))
    );
}
#[test]
fn operation_screen_small_windows_keep_results_actions_and_parent_fixed_at_both_sizes() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        for scene in [
            "key_before",
            "key_unused",
            "key_overlap",
            "button",
            "direction",
            "draw_before",
            "draw_after",
            "draw_used",
            "remove",
            "discard",
        ] {
            let mut h = harness!(scene, size, scale);
            let accept = h
                .get_by_label(windows::accept_label(&h.state().0.state.small))
                .rect();
            let cancel = h.get_by_label("やめる").rect();
            assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(accept));
            assert!(egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(cancel));
            assert!(
                h.get_by_label("保存して閉じる")
                    .accesskit_node()
                    .is_disabled()
            );
            let before = h.state().0.settings.ring_shortcuts.clone();
            h.get_by_label("保存して閉じる").click();
            h.run_steps(4);
            assert_eq!(h.state().1, Outcome::None);
            assert_eq!(h.state().0.settings.ring_shortcuts, before);
            assert_eq!(
                h.get_by_label(windows::accept_label(&h.state().0.state.small))
                    .rect(),
                accept
            );
            assert_eq!(h.get_by_label("やめる").rect(), cancel);
            h.event(key_event(egui::Key::Enter, false));
            h.run_steps(1);
            let owner = std::mem::discriminant(&h.state().0.state.small);
            let outcome = h.state().1;
            let after_press = OperationCustomizeBundle::from_settings(&h.state().0.settings);
            h.event(key_event(egui::Key::Enter, true));
            h.run_steps(2);
            assert_eq!(std::mem::discriminant(&h.state().0.state.small), owner);
            assert_eq!(h.state().1, outcome);
            assert_eq!(h.state().0.settings.keymap, after_press.keymap);
            assert_eq!(
                h.state().0.settings.ring_shortcuts,
                after_press.ring_shortcuts
            );
            h.event(key_release_event(egui::Key::Enter));
            h.run_steps(1);
        }
    }
}
#[test]
fn operation_screen_confirmation_enter_does_not_decide_and_accept_changes_only_its_destinations() {
    let mut h = harness!("remove", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.ring_shortcuts.clone();
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .focus();
    h.run_steps(1);
    h.event(key_event(egui::Key::Enter, false));
    h.event(key_release_event(egui::Key::Enter));
    h.run_steps(4);
    assert!(matches!(h.state().0.state.small, SmallWindow::Confirm(_)));
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .click();
    h.run_steps(4);
    let after = &h.state().0.settings.ring_shortcuts;
    assert_eq!(after.mouse_buttons_grid.back, RingActionId::None);
    assert_eq!(after.mouse_buttons_image.back, RingActionId::None);
    assert_eq!(after.mouse_buttons_video, before.mouse_buttons_video);
}
#[test]
fn operation_screen_filters_clear_and_number_selection_preserve_family_ownership() {
    let mut h = harness!("family", egui::vec2(1093.0, 614.0), 1.0);
    assert!(h.query_all_by_label_contains("番号").next().is_some());
    h.state_mut().0.state.filters.name = "not-an-operation".into();
    h.run_steps(4);
    assert!(h.state().0.state.selected.is_none());
    h.get_by_label("絞り込みを消す").click();
    h.run_steps(4);
    assert!(h.state().0.state.filters.name.is_empty());
    assert!(h.state().0.state.filters.key.is_empty());
    assert_eq!(h.state().0.state.filters.assignment, AssignmentFilter::All);
}
pub(crate) fn typing_fields() {
    let mut h = harness!("empty", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "操作の名前で検索")
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("最小化".into()));
    h.run_steps(3);
    assert_eq!(h.state().0.state.filters.name, "最小化");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "キーで絞り込む")
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("F13".into()));
    h.run_steps(3);
    assert_eq!(h.state().0.state.filters.key, "F13");
    let mut h = harness!("key_before", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_label("文字で入力").click();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "追加するキー")
        .click();
    h.run_steps(2);
    h.event(egui::Event::Text("F24".into()));
    h.run_steps(3);
    let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
        panic!()
    };
    assert_eq!(k.key_text(), "F24");
}

#[test]
fn operation_screen_key_enter_tab_function_keys_and_repeats_have_one_owner() {
    for key in [
        egui::Key::F13,
        egui::Key::F24,
        egui::Key::Tab,
        egui::Key::Enter,
    ] {
        let mut h = harness!("key_before", egui::vec2(1093.0, 614.0), 1.0);
        let before = h.state().0.settings.keymap.clone();
        h.event(key_event(key, false));
        h.event(key_release_event(key));
        h.run_steps(4);
        let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
            panic!("capture must not also decide")
        };
        let expected = Chord::key(crate::keymap::KeyName::from_egui(key).unwrap());
        assert_eq!(k.key_text(), expected.display_name());
        assert_eq!(h.state().0.settings.keymap, before);
        h.event(key_event(egui::Key::Enter, false));
        h.run_steps(1);
        let owner = std::mem::discriminant(&h.state().0.state.small);
        let after_press = h.state().0.settings.keymap.clone();
        h.event(key_event(egui::Key::Enter, true));
        h.run_steps(2);
        assert_eq!(std::mem::discriminant(&h.state().0.state.small), owner);
        assert_eq!(h.state().0.settings.keymap, after_press);
        h.event(key_release_event(egui::Key::Enter));
        h.run_steps(1);
        if key != egui::Key::F13 {
            h.event(key_event(egui::Key::Enter, false));
            h.event(key_release_event(egui::Key::Enter));
            h.run_steps(4);
            assert!(matches!(h.state().0.state.small, SmallWindow::None));
            assert!(
                Keymap::for_assignment_preview(&h.state().0.settings.keymap)
                    .effective_chords(KeyAction::GridMinimizeWindow)
                    .contains(&expected)
            );
        }
    }
}
#[test]
fn operation_screen_key_peer_removal_reservations_and_three_key_limit_use_the_existing_policy() {
    let mut h = harness!("key_overlap", egui::vec2(1093.0, 614.0), 1.0);
    assert_eq!(
        h.get_by_label("重なるほかの操作から外す")
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .click();
    h.run_steps(4);
    let map = Keymap::for_assignment_preview(&h.state().0.settings.keymap);
    let chord = Chord::key(crate::keymap::KeyName::F14);
    assert!(
        map.effective_chords(KeyAction::GridMinimizeWindow)
            .contains(&chord)
    );
    assert!(
        !map.effective_chords(KeyAction::GridCopyPath)
            .contains(&chord)
    );
    let mut h = harness!("key_before", egui::vec2(1093.0, 614.0), 1.0);
    if let SmallWindow::KeyPick(k) = &mut h.state_mut().0.state.small {
        k.select(Chord::new(false, true, false, crate::keymap::KeyName::Left).display_name());
    }
    h.run_steps(4);
    assert!(h.query_all_by_label_contains("固定").next().is_some());
    assert!(
        !h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .accesskit_node()
            .is_disabled(),
        "reserved navigation is a warning, not a new prohibition"
    );
    let mut h = harness!("key_fixed", egui::vec2(1093.0, 614.0), 1.0);
    assert!(
        h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .accesskit_node()
            .is_disabled()
    );
    assert!(h.query_by_label("使えないキーの名前です").is_some());
    h.get_by_label("やめる").click();
    h.run_steps(2);
    let h = harness!("full", egui::vec2(1093.0, 614.0), 1.0);
    assert!(h.get_by_label("キーを追加…").accesskit_node().is_disabled());
    assert!(
        h.query_by_label("3 つまでです。先に外してください")
            .is_some()
    );
}
#[test]
#[expect(
    deprecated,
    reason = "egui-winit still emits ImeEvent::Enabled/Disabled; tests mirror real input"
)]
fn operation_screen_ime_preedit_does_not_cancel_or_commit_a_key_draft() {
    let mut h = harness!("key_unused", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_label("文字で入力").click();
    h.run_steps(3);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "追加するキー")
        .click();
    h.run_steps(2);
    let before = h.state().0.settings.keymap.clone();
    h.event(egui::Event::Ime(egui::ImeEvent::Enabled));
    h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
        text: "かな".into(),
        active_range_chars: None,
    }));
    h.event(key_event(egui::Key::Enter, false));
    h.event(key_release_event(egui::Key::Enter));
    h.event(key_event(egui::Key::Escape, false));
    h.event(key_release_event(egui::Key::Escape));
    h.run_steps(3);
    assert!(matches!(h.state().0.state.small, SmallWindow::KeyPick(_)));
    assert_eq!(h.state().0.settings.keymap, before);
}
#[test]
fn operation_screen_input_add_is_local_until_decide_and_uses_checked_screens_only() {
    for (scene, input) in [
        ("button", change::Input::Button(MouseButtonSlot::Back)),
        ("direction", change::Input::Ring(RingDirection::Up)),
    ] {
        let mut h = harness!(scene, egui::vec2(1093.0, 614.0), 1.0);
        let before = h.state().0.settings.ring_shortcuts.clone();
        let SmallWindow::InputAdd(a) = &h.state().0.state.small else {
            panic!("input window")
        };
        let checked = a.screens.clone();
        let name = match input {
            change::Input::Button(b) => b.label(),
            change::Input::Ring(d) => d.label(),
            _ => unreachable!(),
        };
        h.get_by_label(&format!("追加する入力: {name}")).click();
        h.run_steps(3);
        assert_eq!(h.state().0.settings.ring_shortcuts, before);
        let expected = change::calculate(
            &before,
            &change::Request::Assign(
                checked
                    .into_iter()
                    .map(|screen| change::Assignment {
                        destination: change::Destination::Screen(screen),
                        input: input.clone(),
                        choice: change::Choice::Action(RingActionId::Key(
                            KeyAction::GridMinimizeWindow,
                        )),
                    })
                    .collect(),
            ),
            OPEN,
        )
        .unwrap();
        h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .click();
        h.run_steps(4);
        assert_eq!(h.state().0.settings.ring_shortcuts, expected.settings);
    }
}
#[test]
fn operation_screen_empty_screen_selection_and_unchanged_input_cannot_decide() {
    let mut h = harness!("button", egui::vec2(1093.0, 614.0), 1.0);
    let SmallWindow::InputAdd(a) = &h.state().0.state.small else {
        panic!()
    };
    let checked = a.screens.clone();
    for screen in checked {
        h.get_by_role_and_label(egui::accesskit::Role::CheckBox, screen.label())
            .click();
        h.run_steps(2);
    }
    h.get_by_label(&format!("追加する入力: {}", MouseButtonSlot::Back.label()))
        .click();
    h.run_steps(2);
    assert!(
        h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, Screen::Grid.label())
        .click();
    h.run_steps(2);
    h.get_by_label(&format!(
        "追加する入力: {}",
        MouseButtonSlot::Middle.label()
    ))
    .click();
    h.run_steps(3);
    assert!(
        h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.query_all_by_label_contains("変わりません")
            .next()
            .is_some()
    );
}
#[test]
fn operation_screen_gesture_strokes_are_a_draft_and_duplicate_replacement_is_explicit() {
    let mut h = harness!("draw_before", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.ring_shortcuts.clone();
    let mut pos = h.get_by_label("ジェスチャを描く枠").rect().center() - egui::vec2(20.0, 20.0);
    h.event(egui::Event::PointerMoved(pos));
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    for delta in [egui::vec2(0.0, 45.0), egui::vec2(40.0, 0.0)] {
        pos += delta;
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    let SmallWindow::GestureDraw(g) = &h.state().0.state.small else {
        panic!()
    };
    assert_eq!(
        g.pattern,
        vec![MouseGestureDirection::Down, MouseGestureDirection::Right]
    );
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
    let request = request(&g.add).unwrap();
    let expected = change::calculate(&before, &request, OPEN).unwrap().settings;
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .click();
    h.run_steps(3);
    assert_eq!(h.state().0.settings.ring_shortcuts, expected);
    let mut h = harness!("draw_used", egui::vec2(1093.0, 614.0), 1.0);
    assert!(
        h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.query_all_by_label_contains("はもう使っています")
            .next()
            .is_some()
    );
    h.get_by_label("今の操作と入れ替える").click();
    h.run_steps(3);
    assert!(
        !h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .accesskit_node()
            .is_disabled()
    );
}
#[test]
fn operation_screen_actual_cross_removes_one_saved_owner_without_reviving_a_fallback() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.ring_shortcuts.clone();
    let name = format!(
        "{}の割り当てを外す: {}",
        MouseButtonSlot::Middle.label(),
        Screen::Grid.label()
    );
    h.get_by_label(&name).click();
    h.run_steps(3);
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
    assert_eq!(
        h.state()
            .0
            .settings
            .ring_shortcuts
            .mouse_buttons_grid
            .middle,
        RingActionId::None
    );
    assert_eq!(
        h.state().0.settings.ring_shortcuts.mouse_buttons_image,
        before.mouse_buttons_image
    );
    let shape = change::Input::Gesture(vec![
        MouseGestureDirection::Down,
        MouseGestureDirection::Left,
    ]);
    let action = RingActionId::ToggleWindowMode;
    let initial = change::calculate(
        &before,
        &change::Request::Assign(vec![change::Assignment {
            destination: change::Destination::Screen(Screen::Image),
            input: shape.clone(),
            choice: change::Choice::Action(action.clone()),
        }]),
        OPEN,
    )
    .unwrap()
    .settings;
    let screen = Screen::PageOverview;
    let candidate = RingActionId::TreeFolderPrev;
    assert!(
        route::assigned_route(&candidate, screen, route::AssignmentInput::Gesture, OPEN)
            .selectable
            .is_ok()
    );
    let initial = change::calculate(
        &initial,
        &change::Request::Assign(vec![change::Assignment {
            destination: change::Destination::Screen(screen),
            input: shape.clone(),
            choice: change::Choice::Action(candidate.clone()),
        }]),
        OPEN,
    )
    .unwrap()
    .settings;
    {
        let f = &mut h.state_mut().0;
        f.settings.ring_shortcuts = initial;
        f.state.changed();
        f.state.selected = Some(row_owner::target(&candidate, screen));
        f.state.reveal = f.state.selected.clone().map(Reveal::Operation);
    }
    h.run_steps(4);
    let name = format!(
        "{}の割り当てを外す: {}",
        format_mouse_gesture_pattern(&[MouseGestureDirection::Down, MouseGestureDirection::Left]),
        screen.label()
    );
    h.get_by_label(&name).click();
    h.run_steps(3);
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
    let resolved = model::resolved(
        &h.state().0.settings.ring_shortcuts,
        screen,
        &model::Input::Gesture(vec![
            MouseGestureDirection::Down,
            MouseGestureDirection::Left,
        ]),
        OPEN,
    );
    assert_eq!(resolved.action, RingActionId::None);
}
#[test]
fn operation_screen_multi_owner_cross_is_confirmed_and_common_gestures_have_one_cross() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    let pattern = vec![MouseGestureDirection::Left, MouseGestureDirection::Down];
    let shape = change::Input::Gesture(pattern.clone());
    {
        let f = &mut h.state_mut().0;
        f.settings.ring_shortcuts = change::calculate(
            &f.settings.ring_shortcuts,
            &change::Request::Assign(
                [Screen::Image, Screen::Video]
                    .into_iter()
                    .map(|screen| change::Assignment {
                        destination: change::Destination::Screen(screen),
                        input: shape.clone(),
                        choice: change::Choice::Action(RingActionId::MinimizeWindow),
                    })
                    .collect(),
            ),
            OPEN,
        )
        .unwrap()
        .settings;
        f.state.changed();
        f.state.selected = Some(Target::Key(KeyAction::FsMinimizeWindow));
        f.state.reveal = f.state.selected.clone().map(Reveal::Operation);
    }
    h.run_steps(4);
    let before = h.state().0.settings.ring_shortcuts.clone();
    let name = format!(
        "{}の割り当てを外す: {}、{}",
        format_mouse_gesture_pattern(&pattern),
        Screen::Image.label(),
        Screen::Video.label()
    );
    h.get_by_label(&name).click();
    h.run_steps(3);
    assert!(matches!(h.state().0.state.small, SmallWindow::Confirm(_)));
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .click();
    h.run_steps(4);
    for screen in [Screen::Image, Screen::Video] {
        assert_eq!(
            model::resolved(
                &h.state().0.settings.ring_shortcuts,
                screen,
                &model::Input::Gesture(pattern.clone()),
                OPEN
            )
            .action,
            RingActionId::None
        );
    }
    let common_action = common_edit_action();
    {
        let f = &mut h.state_mut().0;
        f.settings.ring_shortcuts = change::calculate(
            &f.settings.ring_shortcuts,
            &change::Request::Assign(vec![change::Assignment {
                destination: change::Destination::EditCommon,
                input: shape.clone(),
                choice: change::Choice::Action(common_action.clone()),
            }]),
            OPEN,
        )
        .unwrap()
        .settings;
        f.state.changed();
        f.state.selected = Some(row_owner::target(&common_action, Screen::Erase));
        f.state.reveal = f.state.selected.clone().map(Reveal::Operation);
    }
    h.run_steps(4);
    let common = format!(
        "{}の割り当てを外す: 編集画面で共通 (消しゴム ほか 5 画面も同じ)",
        format_mouse_gesture_pattern(&pattern)
    );
    assert_eq!(h.query_all_by_label(&common).count(), 1);
    h.get_by_label(&common).click();
    h.run_steps(3);
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
    assert_eq!(
        change::saved_value(
            &h.state().0.settings.ring_shortcuts,
            change::Destination::EditCommon,
            &shape
        ),
        change::SavedValue::Absent
    );
}
pub(crate) fn assert_dialog_ownership() {
    let mut h = harness!("key_unused", egui::vec2(1093.0, 614.0), 1.0);
    let selection = h.state().0.state.selected.clone();
    let parent = h.query_all_by_label_contains("操作を選ぶ:").next().unwrap();
    let name = parent.accesskit_node().label().unwrap().to_owned();
    let rect = parent.rect();
    h.event(egui::Event::PointerMoved(rect.center()));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -400.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    assert_eq!(h.get_by_label(&name).rect(), rect);
    h.get_by_label(&name).click();
    h.run_steps(3);
    assert_eq!(h.state().0.state.selected, selection);
    h.get_by_label("やめる").click();
    h.run_steps(1);
    assert_eq!(h.state().0.state.selected, selection);
    assert_eq!(h.state().1, Outcome::None);
}

#[test]
fn operation_screen_number_changes_and_peer_navigation_select_the_requested_virtual_row() {
    let mut h = harness!("family", egui::vec2(1093.0, 614.0), 1.0);
    let anchor = h.get_by_label("番号").rect();
    h.get_by_label("番号").click();
    h.run_steps(3);
    h.query_all_by_label("3")
        .min_by(|a, b| {
            (a.rect().left() - anchor.left())
                .abs()
                .total_cmp(&(b.rect().left() - anchor.left()).abs())
        })
        .unwrap()
        .click();
    h.run_steps(4);
    assert_eq!(
        h.state().0.state.selected,
        Some(Target::Key(KeyAction::GridScriptSlot3))
    );
    assert!(h.query_by_label("番号").is_some());
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    let name = format!(
        "相手を開く: {}",
        controls::contextual_key_action_label(KeyAction::GridCopyPath)
    );
    h.get_by_label(&name).click();
    h.run_steps(4);
    assert_eq!(
        h.state().0.state.selected,
        Some(Target::Key(KeyAction::GridCopyPath))
    );
    let name = format!(
        "操作を選ぶ: 一覧 / {}",
        row_owner::key_label(KeyAction::GridCopyPath)
    );
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label(&name).rect())
    );
}
#[test]
fn operation_screen_removing_a_key_and_restoring_defaults_do_not_change_other_actions() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.keymap.clone();
    let chord = Chord::key(crate::keymap::KeyName::F13);
    h.get_by_label(&format!(
        "{}から{}を外す",
        row_owner::key_label(KeyAction::GridMinimizeWindow),
        chord.display_name()
    ))
    .click();
    h.run_steps(3);
    let map = Keymap::for_assignment_preview(&h.state().0.settings.keymap);
    assert!(
        map.effective_chords(KeyAction::GridMinimizeWindow)
            .is_empty()
    );
    assert_eq!(
        map.effective_chords(KeyAction::GridCopyPath),
        Keymap::for_assignment_preview(&before).effective_chords(KeyAction::GridCopyPath)
    );
    h.get_by_label("キーを既定に戻す").click();
    h.run_steps(3);
    assert!(
        h.state()
            .0
            .settings
            .keymap
            .override_chord_labels(KeyAction::GridMinimizeWindow)
            .is_none()
    );
    assert!(
        h.get_by_label("キーを既定に戻す")
            .accesskit_node()
            .is_disabled()
    );
}
#[test]
fn operation_screen_dropdown_escape_is_not_a_modal_cancel_and_the_parent_escape_is_a_noop() {
    let mut h = harness!("key_before", egui::vec2(1093.0, 614.0), 1.0);
    let popup = egui::Id::unique("operation_screen_keyboard_popup_contract");
    egui::Popup::open_id(&h.ctx, popup);
    h.event(key_event(egui::Key::Escape, false));
    h.event(key_release_event(egui::Key::Escape));
    h.run_steps(1);
    assert!(matches!(h.state().0.state.small, SmallWindow::KeyPick(_)));
    egui::Popup::close_all(&h.ctx);
    h.event(key_event(egui::Key::Escape, false));
    h.event(key_release_event(egui::Key::Escape));
    h.run_steps(3);
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
    let selected = h.state().0.state.selected.clone();
    h.event(key_event(egui::Key::Escape, false));
    h.event(key_release_event(egui::Key::Escape));
    h.run_steps(3);
    assert_eq!(h.state().1, Outcome::None);
    assert_eq!(h.state().0.state.selected, selected);
}

#[test]
fn operation_screen_opening_frame_disables_parent_and_cancel_does_not_reach_save() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.keymap.clone();
    h.get_by_label("キーを追加…").click();
    h.run_steps(1);
    assert!(matches!(h.state().0.state.small, SmallWindow::KeyPick(_)));
    assert!(
        h.get_by_label("保存して閉じる")
            .accesskit_node()
            .is_disabled()
    );
    // The harness gives each queued event its own frame. Send the release after
    // looking at the frame that closed the window.
    h.event(key_event(egui::Key::Escape, false));
    h.run_steps(1);
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
    assert!(
        h.get_by_label("保存して閉じる")
            .accesskit_node()
            .is_disabled()
    );
    h.event(key_release_event(egui::Key::Escape));
    h.run_steps(2);
    assert_eq!(h.state().0.settings.keymap, before);
    assert_eq!(h.state().1, Outcome::None);
}
#[test]
fn operation_screen_changing_key_or_input_keeps_the_modal_rect_and_footer_exactly_fixed() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = harness!("key_before", size, scale);
        let modal = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
            .unwrap();
        let accept = h
            .get_by_label(windows::accept_label(&h.state().0.state.small))
            .rect();
        let cancel = h.get_by_label("やめる").rect();
        for key in [egui::Key::F24, egui::Key::F13] {
            h.event(key_event(key, false));
            h.event(key_release_event(key));
            h.run_steps(3);
            assert_eq!(
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
                    .unwrap(),
                modal
            );
            assert_eq!(
                h.get_by_label(windows::accept_label(&h.state().0.state.small))
                    .rect(),
                accept
            );
            assert_eq!(h.get_by_label("やめる").rect(), cancel);
        }
        h.get_by_label("文字で入力").click();
        h.run_steps(2);
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "追加するキー")
            .click();
        h.run_steps(1);
        h.event(egui::Event::Text("not-a-key".into()));
        h.run_steps(3);
        assert!(
            h.get_by_label(windows::accept_label(&h.state().0.state.small))
                .accesskit_node()
                .is_disabled()
        );
        assert_eq!(
            h.ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
                .unwrap(),
            modal
        );
        assert_eq!(h.get_by_label("やめる").rect(), cancel);
        let mut h = harness!("button", size, scale);
        let modal = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
            .unwrap();
        let accept = h
            .get_by_label(windows::accept_label(&h.state().0.state.small))
            .rect();
        for b in [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ] {
            h.get_by_label(&format!("追加する入力: {}", b.label()))
                .click();
            h.run_steps(3);
            assert_eq!(
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
                    .unwrap(),
                modal
            );
            assert_eq!(
                h.get_by_label(windows::accept_label(&h.state().0.state.small))
                    .rect(),
                accept
            );
        }
    }
}
#[test]
fn operation_screen_modifier_hold_capture_and_long_gesture_limits_do_not_write() {
    let mut h = harness!("key_before", egui::vec2(1093.0, 614.0), 1.0);
    h.state_mut().0.state.small = SmallWindow::KeyPick(KeyPick::new(KeyAction::FsNavigatorHold));
    h.run_steps(2);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::CTRL));
    h.run_steps(1);
    let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
        panic!()
    };
    assert_eq!(k.key_text(), crate::keymap::ModKind::Ctrl.settings_name());
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run_steps(2);
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .click();
    h.run_steps(3);
    assert!(
        Keymap::for_assignment_preview(&h.state().0.settings.keymap)
            .effective_chords(KeyAction::FsNavigatorHold)
            .contains(&Chord::modifier(crate::keymap::ModKind::Ctrl))
    );
    let mut h = harness!("draw_before", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.ring_shortcuts.clone();
    let mut pos = h.get_by_label("ジェスチャを描く枠").rect().center();
    h.event(egui::Event::PointerMoved(pos));
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    for delta in [
        egui::vec2(40.0, 0.0),
        egui::vec2(0.0, 40.0),
        egui::vec2(-40.0, 0.0),
        egui::vec2(0.0, -40.0),
    ]
    .into_iter()
    .cycle()
    .take(9)
    {
        pos += delta;
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(1);
    }
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(3);
    assert!(
        h.query_by_label("8 動作までです。もう一度描いてください。")
            .is_some()
    );
    assert!(
        h.get_by_label(windows::accept_label(&h.state().0.state.small))
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
}

#[test]
fn operation_screen_top_band_and_decision_rows_are_inside_both_small_viewports() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = harness!("detail", size, scale);
        let viewport = h.ctx.content_rect();
        let names = [
            "操作から探す",
            "入力から決める",
            "動きの設定",
            "変更を捨てて閉じる",
            "保存して閉じる",
        ];
        let rects: Vec<_> = names
            .iter()
            .map(|name| h.get_by_label(name).rect())
            .collect();
        for rect in &rects {
            assert!(viewport.contains_rect(*rect), "{size:?}/{scale}/{rect:?}");
        }
        for pair in rects.windows(2) {
            assert!(!pair[0].intersects(pair[1]));
        }
        let before = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen")))
            .unwrap();
        h.get_by_label("キーを追加…").click();
        h.run_steps(3);
        assert_eq!(
            h.ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_screen")))
                .unwrap(),
            before
        );
        for name in ["追加", "やめる", "F13", "F24"] {
            assert!(
                viewport.contains_rect(
                    h.get_by_role_and_label(egui::accesskit::Role::Button, name)
                        .rect()
                ),
                "{name}/{size:?}/{scale}"
            );
        }
    }
}

#[test]
fn operation_screen_discard_confirmation_preserves_the_draft_until_explicit_decision() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_label(&format!(
        "{}から{}を外す",
        row_owner::key_label(KeyAction::GridMinimizeWindow),
        Chord::key(crate::keymap::KeyName::F13).display_name()
    ))
    .click();
    h.run_steps(3);
    let changed = h.state().0.settings.keymap.clone();
    h.get_by_label("変更を捨てて閉じる").click();
    h.run_steps(3);
    assert!(matches!(
        h.state().0.state.small,
        SmallWindow::Confirm(Confirm::Discard)
    ));
    h.event(key_event(egui::Key::Enter, false));
    h.event(key_release_event(egui::Key::Enter));
    h.run_steps(2);
    assert_eq!(h.state().1, Outcome::None);
    h.get_by_label("やめる").click();
    h.run_steps(3);
    assert_eq!(h.state().0.settings.keymap, changed);
    h.get_by_label("変更を捨てて閉じる").click();
    h.run_steps(3);
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .click();
    h.run_steps(3);
    assert_eq!(h.state().1, Outcome::Discard);
    assert_eq!(h.state().0.settings.keymap, changed);
}

#[test]
fn operation_screen_all_five_filters_clear_together_and_conflicts_replace_other_filters() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_label("画面").click();
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::Button, Screen::Grid.label())
        .click();
    h.run_steps(2);
    assert_eq!(h.state().0.state.filters.screen, Some(Screen::Grid));
    h.get_by_label("分類").click();
    h.run_steps(2);
    h.get_by_label(KeyAction::GridMinimizeWindow.assignment_category())
        .click();
    h.run_steps(2);
    assert_eq!(
        h.state().0.state.filters.category,
        KeyAction::GridMinimizeWindow.assignment_category()
    );
    h.get_by_label("割り当て").click();
    h.run_steps(2);
    h.get_by_label("キーあり").click();
    h.run_steps(2);
    assert_eq!(h.state().0.state.filters.assignment, AssignmentFilter::Keys);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "操作の名前で検索")
        .click();
    h.run_steps(1);
    h.event(egui::Event::Text("最小化".into()));
    h.run_steps(2);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "キーで絞り込む")
        .click();
    h.run_steps(1);
    h.event(egui::Event::Text("F13".into()));
    h.run_steps(2);
    assert!(!h.state().0.state.filters.name.is_empty());
    assert!(!h.state().0.state.filters.key.is_empty());
    h.get_by_label("絞り込みを消す").click();
    h.run_steps(2);
    let f = &h.state().0.state.filters;
    assert!(
        f.name.is_empty()
            && f.key.is_empty()
            && f.category.is_empty()
            && f.screen.is_none()
            && f.assignment == AssignmentFilter::All
    );
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "操作の名前で検索")
        .click();
    h.run_steps(1);
    h.event(egui::Event::Text("nothing".into()));
    h.run_steps(2);
    h.query_all_by_label_contains("重なり ")
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
        .unwrap()
        .click();
    h.run_steps(3);
    let f = &h.state().0.state.filters;
    assert!(f.name.is_empty() && f.key.is_empty() && f.category.is_empty() && f.screen.is_none());
    assert_eq!(f.assignment, AssignmentFilter::Conflicts);
}

#[test]
fn operation_screen_image_inheritance_and_explicit_page_owner_are_distinguished_in_the_actual_detail()
 {
    let pattern = vec![MouseGestureDirection::Up, MouseGestureDirection::Left];
    let input = change::Input::Gesture(pattern.clone());
    let target = row_owner::target(&RingActionId::ToggleWindowMode, Screen::Image);
    for explicit in [false, true] {
        let mut h = harness!("empty", egui::vec2(1093.0, 614.0), 1.0);
        let mut assignments = vec![change::Assignment {
            destination: change::Destination::Screen(Screen::Image),
            input: input.clone(),
            choice: change::Choice::Action(RingActionId::ToggleWindowMode),
        }];
        if explicit {
            assignments.push(change::Assignment {
                destination: change::Destination::Screen(Screen::PageOverview),
                input: input.clone(),
                choice: change::Choice::Action(RingActionId::ToggleWindowMode),
            });
        }
        {
            let f = &mut h.state_mut().0;
            f.settings.ring_shortcuts = change::calculate(
                &f.settings.ring_shortcuts,
                &change::Request::Assign(assignments),
                OPEN,
            )
            .unwrap()
            .settings;
            f.state.selected = Some(target.clone());
            f.state.reveal = f.state.selected.clone().map(Reveal::Operation);
            f.state.changed();
        }
        h.run_steps(4);
        let screens = if explicit {
            "画像、ページ一覧"
        } else {
            "画像 (ページ一覧も同じ)"
        };
        let name = format!(
            "{}の割り当てを外す: {}",
            format_mouse_gesture_pattern(&pattern),
            screens
        );
        h.get_by_label(&name).click();
        h.run_steps(3);
        assert_eq!(
            matches!(h.state().0.state.small, SmallWindow::Confirm(_)),
            explicit
        );
        if explicit {
            h.get_by_label(windows::accept_label(&h.state().0.state.small))
                .click();
            h.run_steps(3);
        }
        for screen in [Screen::Image, Screen::PageOverview] {
            assert_eq!(
                model::resolved(
                    &h.state().0.settings.ring_shortcuts,
                    screen,
                    &model::Input::Gesture(pattern.clone()),
                    OPEN
                )
                .action,
                RingActionId::None
            );
        }
    }
}

#[test]
fn operation_screen_ime_owns_enter_even_when_the_decision_button_has_focus() {
    let mut h = harness!("key_unused", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.keymap.clone();
    h.get_by_label(windows::accept_label(&h.state().0.state.small))
        .focus();
    h.run_steps(1);
    h.event(egui::Event::Ime(egui::ImeEvent::Preedit {
        text: "かな".into(),
        active_range_chars: None,
    }));
    h.event(key_event(egui::Key::Enter, false));
    h.event(key_release_event(egui::Key::Enter));
    h.run_steps(1);
    assert!(matches!(h.state().0.state.small, SmallWindow::KeyPick(_)));
    assert_eq!(h.state().0.settings.keymap, before);
}

#[test]
fn operation_screen_opening_key_pick_does_not_capture_its_parent_enter_on_a_discard_pass() {
    let mut h = harness!("detail", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_label("キーを追加…").focus();
    h.run_steps(1);
    h.event(key_event(egui::Key::Enter, false));
    h.event(key_release_event(egui::Key::Enter));
    h.run_steps(1);
    let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
        panic!("the parent opens exactly one key window")
    };
    assert!(k.key_text().is_empty());
    assert!(
        h.get_by_label("保存して閉じる")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
pub(super) fn operation_screen_layout_rows_sections_and_filters_are_visible_at_all_sizes() {
    for (size, scale, minimum) in [
        (egui::vec2(1400.0, 900.0), 1.0, 20),
        (egui::vec2(1093.0, 614.0), 1.0, 8),
        (egui::vec2(960.0, 540.0), 2.0, 8),
    ] {
        let h = harness!("detail", size, scale);
        let viewport = h.ctx.content_rect();
        let search = h.get_by_label("操作の名前で検索").rect();
        let filter = h.get_by_label("割り当て").rect();
        assert!(filter.top() >= search.bottom());
        let rows: Vec<_> = h
            .query_all_by_label_contains("操作を選ぶ:")
            .map(|n| n.rect())
            .filter(|r| {
                viewport.contains_rect(*r)
                    && r.top() > h.get_by_label("操作の一覧の見出し").rect().bottom()
            })
            .collect();
        assert!(rows.len() >= minimum, "{size:?}: {}", rows.len());
        for p in rows.windows(2) {
            assert!(p[0].bottom() <= p[1].top());
        }
        let headings: Vec<_> = [
            "キー",
            "マウスのボタン",
            "ジェスチャ",
            "リング / パッド X+方向",
        ]
        .into_iter()
        .map(|n| h.get_by_label(n).rect())
        .collect();
        for p in headings.windows(2) {
            assert!(p[0].bottom() < p[1].top());
        }
        for r in &headings {
            assert!(viewport.contains_rect(*r));
        }
        for (i, title) in ["マウスのボタン", "ジェスチャ", "リング / パッド X+方向"]
            .iter()
            .enumerate()
        {
            let name = format!(
                "{}に{}を追加",
                label(&Target::Key(KeyAction::GridMinimizeWindow)),
                title
            );
            let button = h.get_by_label(&name).rect();
            assert!((button.center().y - headings[i + 1].center().y).abs() <= 2.0);
            assert!(button.left() > headings[i + 1].right());
        }
        let add = h.get_by_label("キーを追加…").rect();
        assert!((add.center().y - headings[0].center().y).abs() <= 2.0);
        let header = h.get_by_label("操作の一覧の見出し").rect();
        for (i, r) in headings.iter().enumerate() {
            assert!(r.left() > header.right());
            let button = if i == 0 {
                h.get_by_label("キーを追加…").rect()
            } else {
                let title = ["マウスのボタン", "ジェスチャ", "リング / パッド X+方向"][i - 1];
                h.get_by_label(&format!(
                    "{}に{}を追加",
                    label(&Target::Key(KeyAction::GridMinimizeWindow)),
                    title
                ))
                .rect()
            };
            assert!(viewport.contains_rect(button));
        }
        let controls: Vec<_> = [
            "操作の名前で検索",
            "キーで絞り込む",
            "画面",
            "分類",
            "割り当て",
            "絞り込みを消す",
        ]
        .into_iter()
        .map(|n| h.get_by_label(n).rect())
        .collect();
        for (i, a) in controls.iter().enumerate() {
            assert!(a.bottom() <= header.top());
            assert!(viewport.contains_rect(*a));
            for b in &controls[i + 1..] {
                assert!(!a.intersects(*b));
            }
        }
    }
}
#[test]
fn operation_screen_keyboard_keys_fit_without_overlap_at_all_sizes() {
    for (size, scale) in [
        (egui::vec2(1400.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let h = harness!("key_before", size, scale);
        let window = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
            .unwrap();
        let result_top = h.get_by_label("キーを選んでください").rect().top();
        let mut rects = Vec::new();
        for row in controls::keyboard_picker_main_rows()
            .into_iter()
            .chain(controls::keyboard_picker_navigation_rows())
            .chain(controls::keyboard_picker_numpad_rows())
        {
            for cell in row {
                let name = match cell {
                    controls::KeyboardPickerCell::Key(key, _) => key.display_name(),
                    controls::KeyboardPickerCell::Disabled(name) => *name,
                    _ => continue,
                };
                {
                    let rect = h
                        .get_by_role_and_label(egui::accesskit::Role::Button, name)
                        .rect();
                    assert!(window.contains_rect(rect));
                    assert!(rect.bottom() < result_top);
                    for other in &rects {
                        assert!(!rect.intersects(*other));
                    }
                    rects.push(rect);
                }
            }
        }
        for rect in &rects {
            // The dimmed parent also paints text here. The key is painted last.
            let text = h
                .output()
                .shapes
                .iter()
                .rev()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) if rect.contains(text.pos) => Some(text),
                    _ => None,
                })
                .expect("every key paints its name");
            let glyphs = text.galley.rect.translate(text.pos.to_vec2());
            assert!(
                rect.contains_rect(glyphs),
                "{}: {glyphs:?} outside {rect:?}",
                text.galley.job.text
            );
            assert_eq!(text.galley.rows.len(), 1);
        }
        let bounds = rects.iter().copied().reduce(|a, b| a.union(b)).unwrap();
        assert!(bounds.width() > window.width() * 0.7);
    }
}

#[test]
fn operation_screen_compact_windows_use_their_space_and_fitting_content_has_no_bar() {
    for (size, scale) in [
        (egui::vec2(1400.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        for scene in ["key_before", "button", "draw_before", "remove", "discard"] {
            let h = harness!(scene, size, scale);
            let window = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
                .unwrap();
            let mut bands: Vec<_> = h
                .query_all_by_role(egui::accesskit::Role::Label)
                .chain(h.query_all_by_role(egui::accesskit::Role::Button))
                .chain(h.query_all_by_role(egui::accesskit::Role::CheckBox))
                .filter(|n| !n.accesskit_node().is_disabled())
                .map(|n| n.rect())
                .filter(|r| window.contains_rect(*r))
                .map(|r| (r.top(), r.bottom()))
                .collect();
            if scene == "draw_before" {
                let r = h.get_by_label("ジェスチャを描く枠").rect();
                bands.push((r.top(), r.bottom()));
            }
            bands.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut filled = 0.0f32;
            let mut end = f32::NEG_INFINITY;
            for (a, b) in bands {
                filled += (b - a.max(end)).max(0.0);
                end = end.max(b);
            }
            assert!(
                filled >= window.height() * 0.5,
                "{scene}/{size:?}: occupied {filled}, window {}",
                window.height()
            );
            if matches!(scene, "button" | "remove" | "discard") {
                assert!(
                    !h.query_all_by_role(egui::accesskit::Role::ScrollBar)
                        .any(|n| window.contains_rect(n.rect())),
                    "{scene}: a fitting window must not show a bar"
                );
            }
        }
    }
}

#[test]
fn operation_screen_reason_rows_keep_saved_owners_together_and_crosses_local() {
    let mut h = harness!("visual_detail", egui::vec2(1400.0, 900.0), 1.0);
    let pattern = vec![MouseGestureDirection::Down, MouseGestureDirection::Right];
    let own = h.state().0.state.selected.clone().unwrap();
    let row = h
        .state()
        .0
        .state
        .cache
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find(|r| r.target == own)
        .unwrap();
    let groups: Vec<_> = row
        .gestures
        .iter()
        .filter(|g| g.input == model::Input::Gesture(pattern.clone()))
        .cloned()
        .collect();
    let rows = assignment::rows(&h.state().0.settings, groups);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].screens, vec![Screen::Grid]);
    assert_eq!(
        rows[1].screens,
        vec![Screen::Image, Screen::Video, Screen::PageOverview]
    );
    assert_eq!(rows[1].destinations.len(), 2);
    let input = model::Input::Gesture(pattern.clone());
    let names: Vec<_> = rows
        .iter()
        .map(|row| {
            format!(
                "{}の割り当てを外す: {}",
                input.label(),
                assignment::screens(row)
            )
        })
        .collect();
    for name in &names {
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(name).rect())
        );
    }
    h.get_by_label(&names[0]).click();
    h.run_steps(3);
    assert_eq!(
        model::resolved(
            &h.state().0.settings.ring_shortcuts,
            Screen::Grid,
            &input,
            OPEN
        )
        .action,
        RingActionId::None
    );
    for screen in [Screen::Image, Screen::Video, Screen::PageOverview] {
        assert_eq!(
            row_owner::target(
                &model::resolved(&h.state().0.settings.ring_shortcuts, screen, &input, OPEN).action,
                screen
            ),
            own
        );
    }
    h.get_by_label(&names[1]).click();
    h.run_steps(3);
    h.get_by_label("外す").click();
    h.run_steps(3);
    for screen in [
        Screen::Grid,
        Screen::Image,
        Screen::Video,
        Screen::PageOverview,
    ] {
        assert_eq!(
            model::resolved(&h.state().0.settings.ring_shortcuts, screen, &input, OPEN).action,
            RingActionId::None
        );
    }
    let mut h = harness!("visual_detail", egui::vec2(1400.0, 900.0), 1.0);
    {
        let f = &mut h.state_mut().0;
        f.settings.ring_shortcuts.set_right_drag_mode(
            RightDragContext::VideoFullscreen,
            RightDragMode::RingShortcut,
        );
        f.state.changed();
    }
    h.run_steps(3);
    for screens in ["一覧", "画像 (ページ一覧も同じ)", "動画・音声"] {
        let name = format!("{}の割り当てを外す: {screens}", input.label());
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label(&name).rect())
        );
    }
}
#[test]
fn operation_screen_family_empty_counts_and_gesture_result_lines_are_painted() {
    let h = harness!("family", egui::vec2(1400.0, 900.0), 1.0);
    assert!(!h.output().shapes.iter().any(
        |s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.job.text.contains("0 個"))
    ));
    assert!(h.output().shapes.iter().any(
        |s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.job.text.contains("2 個"))
    ));
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let h = harness!("visual_draw_used", size, scale);
        let bottom = h.get_by_label("追加").rect().top();
        let diffs: Vec<_> = h
            .query_all_by_role(egui::accesskit::Role::Label)
            .filter(|n| {
                !n.accesskit_node().is_disabled()
                    && n.accesskit_node()
                        .value()
                        .is_some_and(|t| t.contains(" → "))
            })
            .map(|n| n.rect())
            .collect();
        assert_eq!(diffs.len(), 3);
        for rect in diffs {
            assert!(h.ctx.content_rect().contains_rect(rect));
            assert!(rect.bottom() < bottom);
        }
        // The linked screen is said by the check itself, so the result does not repeat it.
        assert!(
            h.query_by_label(&format!(
                "{}も同じに変わります",
                Screen::PageOverview.label()
            ))
            .is_none()
        );
        let linked = h.get_by_label("画像 (ページ一覧も同じ)").rect();
        assert!(linked.bottom() < bottom);
        assert!(h.ctx.content_rect().contains_rect(linked));
    }
}

#[test]
fn operation_screen_removal_table_fits_its_rows_and_only_scrolls_when_needed() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
        (egui::vec2(960.0, 260.0), 1.0),
    ] {
        let mut h = harness!("remove", size, scale);
        if size.y >= 540.0 {
            assert!(
                !h.query_all_by_role(egui::accesskit::Role::ScrollBar)
                    .any(|n| !n.accesskit_node().is_disabled())
            );
            for name in ["画面", Screen::Grid.label(), Screen::Image.label()] {
                let rect = h
                    .query_all_by_role(egui::accesskit::Role::Label)
                    .find(|n| {
                        !n.accesskit_node().is_disabled()
                            && n.accesskit_node().value().as_deref() == Some(name)
                    })
                    .unwrap()
                    .rect();
                assert!(rect.bottom() < h.get_by_label("やめる").rect().top());
            }
        }
        let destinations: Vec<_> = Screen::all()
            .map(change::Destination::Screen)
            .chain(std::iter::once(change::Destination::EditCommon))
            .collect();
        let input = change::Input::Gesture(vec![MouseGestureDirection::Up]);
        let assignments = destinations
            .iter()
            .map(|&destination| {
                let action = match destination {
                    change::Destination::Screen(screen) => {
                        super::super::candidates::inventory(screen, input.kind(), OPEN)
                            .into_iter()
                            .find(|(action, result)| {
                                *action != RingActionId::None
                                    && result.is_ok()
                                    && route::assigned_route(action, screen, input.kind(), OPEN)
                                        .execution
                                        .is_ok()
                            })
                            .unwrap_or_else(|| {
                                panic!("no executable gesture candidate for {screen:?}")
                            })
                            .0
                    }
                    change::Destination::EditCommon => common_edit_action(),
                };
                change::Assignment {
                    destination,
                    input: input.clone(),
                    choice: change::Choice::Action(action),
                }
            })
            .collect();
        let prepared = change::calculate(
            &h.state().0.settings.ring_shortcuts,
            &change::Request::Assign(assignments),
            OPEN,
        )
        .unwrap()
        .settings;
        for &destination in &destinations {
            assert!(
                matches!(
                    change::saved_value(&prepared, destination, &input),
                    change::SavedValue::Action(_)
                ),
                "{destination:?}"
            );
        }
        h.state_mut().0.settings.ring_shortcuts = prepared;
        h.state_mut().0.state.changed();
        h.state_mut().0.state.small =
            SmallWindow::Confirm(Confirm::Remove(change::Request::Assign(
                destinations
                    .iter()
                    .map(|&destination| change::Assignment {
                        destination,
                        input: change::Input::Gesture(vec![MouseGestureDirection::Up]),
                        choice: change::Choice::None,
                    })
                    .collect(),
            )));
        h.run_steps(4);
        let window = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
            .unwrap();
        assert!(h.ctx.content_rect().contains_rect(window));
        assert!(window.contains_rect(h.get_by_label("やめる").rect()));
        let scrolls = h
            .query_all_by_role(egui::accesskit::Role::ScrollBar)
            .any(|n| !n.accesskit_node().is_disabled());
        assert_eq!(scrolls, size.y < 540.0);
        if !scrolls {
            let mut lefts = Vec::new();
            for name in std::iter::once("画面")
                .chain(Screen::all().map(Screen::label))
                .chain(std::iter::once("編集画面で共通"))
            {
                let rect = h
                    .query_all_by_role(egui::accesskit::Role::Label)
                    .find(|n| {
                        !n.accesskit_node().is_disabled()
                            && n.accesskit_node().value().as_deref() == Some(name)
                    })
                    .unwrap()
                    .rect();
                assert!(window.contains_rect(rect));
                assert!(rect.bottom() < h.get_by_label("やめる").rect().top());
                lefts.push(rect.left());
            }
            assert!(lefts.iter().all(|x| (*x - lefts[0]).abs() <= 1.0));
        }
    }
}
#[test]
fn operation_screen_overlap_glyphs_start_at_the_detail_left_edge() {
    for size in [egui::vec2(1400.0, 900.0), egui::vec2(1093.0, 614.0)] {
        let h = harness!("visual_detail", size, 1.0);
        let left = h
            .get_by_role_and_label(egui::accesskit::Role::Label, "キー")
            .rect()
            .left();
        let text = h
            .output()
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) if t.galley.job.text.starts_with("F13:") => Some(t),
                _ => None,
            })
            .unwrap();
        assert!((text.pos.x + text.galley.rect.left() - left).abs() <= 1.0);
        assert!(!text.galley.elided);
        for row in &text.galley.rows {
            assert!((text.pos.x + row.rect().left() - left).abs() <= 1.0);
        }
    }
}
#[test]
fn operation_screen_shared_script_link_preserves_number_and_clears_filters() {
    let mut h = harness!("family", egui::vec2(1093.0, 614.0), 1.0);
    h.state_mut().0.state.selected = Some(Target::Key(KeyAction::GridScriptSlot3));
    h.state_mut().0.state.filters.category =
        KeyAction::GridScriptSlot3.assignment_category().into();
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("その行を開く").count(), 1);
    assert_eq!(
        h.query_all_by_role(egui::accesskit::Role::Label)
            .filter(|n| n.accesskit_node().value().as_deref() == Some("全体共通の行で割り当てます"))
            .count(),
        1
    );
    h.get_by_label("その行を開く").click();
    h.run_steps(4);
    assert_eq!(
        h.state().0.state.selected,
        Some(Target::Key(KeyAction::ScriptSlot3))
    );
    assert!(h.state().0.state.filters.is_empty());
    assert!(h.query_by_label("その行を開く").is_none());
    let name = format!(
        "操作を選ぶ: 全体共通 / {}",
        crate::keymap::OPERATION_FAMILIES
            [crate::keymap::operation_family(KeyAction::ScriptSlot3).unwrap()]
        .title
    );
    assert!(
        h.ctx
            .content_rect()
            .contains_rect(h.get_by_label(&name).rect())
    );
    h.get_by_label("番号").click();
    h.run_steps(2);
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::Button, "3")
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}
#[test]
fn operation_screen_clear_filters_disabled_state_keeps_its_position() {
    let mut h = harness!("empty", egui::vec2(1093.0, 614.0), 1.0);
    let rect = h.get_by_label("絞り込みを消す").rect();
    assert!(
        h.get_by_label("絞り込みを消す")
            .accesskit_node()
            .is_disabled()
    );
    h.state_mut().0.state.filters.name = "Script".into();
    h.run_steps(3);
    assert!(
        !h.get_by_label("絞り込みを消す")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(h.get_by_label("絞り込みを消す").rect(), rect);
    h.get_by_label("絞り込みを消す").click();
    h.run_steps(3);
    assert!(h.state().0.state.filters.is_empty());
    assert!(
        h.get_by_label("絞り込みを消す")
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(h.get_by_label("絞り込みを消す").rect(), rect);
}

#[path = "tests_stage3.rs"]
mod stage3;

pub(crate) fn typing_input_fields() {
    stage3::typing_fields();
}
pub(crate) fn stage3_contract() {
    stage3::operation_screen_input_tabs_and_new_shapes_preserve_saved_values();
    stage3::operation_screen_input_confirm_right_drag_and_inspect_own_their_decisions();
}

pub(super) fn common_edit_action() -> RingActionId {
    KeyAction::all()
        .iter()
        .map(|&key| {
            route::canonical(
                RingActionId::Key(key),
                Screen::Erase,
                route::AssignmentInput::Gesture,
            )
        })
        .find(|action| {
            *action != RingActionId::None
                && Screen::all().filter(|s| s.is_edit()).all(|screen| {
                    row_owner::accepts(
                        &row_owner::target(action, Screen::Erase),
                        screen,
                        route::AssignmentInput::Gesture,
                        OPEN,
                    )
                })
        })
        .expect("one operation must work on every edit screen")
}

#[path = "tests_settings.rs"]
mod settings_tests;

#[path = "tests_app.rs"]
mod app_tests;

#[path = "tests_stage5.rs"]
mod stage5;

#[test]
fn operation_screen_yielded_default_owner_notice_matches_both_add_entry_points() {
    let target = KeyAction::GridMinimizeWindow;
    let media = KeyAction::ToggleOtherMediaPlayback;
    let chord = Chord::shift(crate::keymap::KeyName::Space);
    for from_input in [false, true] {
        for owner_case in 0..3 {
            let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
            {
                let fixture = &mut h.state_mut().0;
                fixture.settings.keymap = crate::keymap::KeymapSettings::default();
                match owner_case {
                    1 => fixture
                        .settings
                        .keymap
                        .set_override_chords(media, vec![chord]),
                    2 => fixture
                        .settings
                        .keymap
                        .set_override_chords(KeyAction::EraseToolBrush, vec![chord]),
                    _ => {}
                }
                fixture.state.changed();
                if from_input {
                    fixture.state.tab = Tab::Input;
                    fixture.state.input = model::Input::Keyboard;
                    fixture.state.inspected = Some(chord);
                } else {
                    fixture.state.selected = Some(Target::Key(target));
                    fixture.state.filters.name = row_owner::key_label(target);
                }
            }
            h.run_steps(3);
            if from_input {
                h.get_by_label("このキーに操作を追加…").click();
                h.run_steps(3);
                let SmallWindow::ActionPick(d) = &mut h.state_mut().0.state.small else {
                    panic!("action picker")
                };
                let label = d
                    .rows
                    .iter()
                    .find(|r| r.owner == Some(target))
                    .unwrap()
                    .label
                    .clone();
                d.search = row_owner::key_label(target);
                h.run_steps(3);
                h.get_by_label(&format!("操作の候補: {label}")).click();
                h.run_steps(3);
            } else {
                h.get_by_label("キーを追加…").click();
                h.run_steps(3);
                let SmallWindow::KeyPick(k) = &mut h.state_mut().0.state.small else {
                    panic!("key picker")
                };
                k.select(chord.display_name());
                h.run_steps(3);
            }
            let preview = match &h.state().0.state.small {
                SmallWindow::KeyPick(k) => k.preview.as_ref().unwrap(),
                SmallWindow::ActionPick(d) => d.key.as_ref().unwrap().preview.as_ref().unwrap(),
                _ => panic!("add window"),
            };
            let owner = if owner_case == 2 {
                KeyAction::EraseToolBrush
            } else {
                media
            };
            assert!(preview.owners.contains(&owner));
            assert_eq!(
                preview.relinquished_owners,
                if owner_case == 0 { vec![media] } else { vec![] }
            );
            assert!(!preview.notices.iter().any(|n| {
                preview
                    .relinquished_owners
                    .contains(&n.peer.unwrap_or(target))
                    && n.chord == chord
            }));
            let name = controls::contextual_key_action_label(owner);
            let lines: Vec<_> = h
                .query_all_by_role(egui::accesskit::Role::Label)
                .filter(|n| !n.accesskit_node().is_disabled())
                .filter_map(|n| n.accesskit_node().value())
                .collect();
            if owner_case == 0 {
                assert!(
                    lines.contains(&format!("{name} (このキーは外れます)")),
                    "{lines:?}"
                );
                assert!(name.contains("音楽・動画の再生 / 一時停止 (別ウィンドウも)"));
            } else {
                assert!(!lines.iter().any(|s| s.contains("(このキーは外れます)")));
                if owner_case == 1 {
                    assert!(
                        preview
                            .notices
                            .iter()
                            .any(|n| n.peer == Some(media) && n.chord == chord)
                    );
                    assert!(lines.iter().any(|s| s.starts_with(&format!("{name} - "))));
                } else {
                    assert!(lines.contains(&name));
                    assert!(
                        !preview
                            .notices
                            .iter()
                            .any(|n| n.peer == Some(owner) && n.chord == chord)
                    );
                }
            }
            h.get_by_label("追加").click();
            h.run_steps(3);
            assert!(matches!(h.state().0.state.small, SmallWindow::None));
            let keys = Keymap::for_assignment_preview(&h.state().0.settings.keymap);
            assert!(keys.effective_chords(target).contains(&chord));
            if owner_case == 0 {
                assert!(!keys.effective_chords(media).contains(&chord));
                assert!(keys.override_chords(media).is_none());
                assert!(
                    !h.state()
                        .0
                        .settings
                        .keymap
                        .overrides
                        .iter()
                        .any(|o| o.action == media.ini_name())
                );
            } else {
                assert!(keys.effective_chords(owner).contains(&chord));
            }
        }
    }
}
