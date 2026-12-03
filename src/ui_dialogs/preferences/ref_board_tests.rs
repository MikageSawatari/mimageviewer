use super::*;
use crate::ref_board::hotkey::Hotkey;
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn ref_board_hotkeys_registration_failures_filter_each_action_and_result() {
    use crate::ref_board::service::{
        Availability, HotkeyAction, HotkeyRegistration, RefBoardSnapshot,
    };
    let key = "F13".parse().unwrap();
    let other_key = "F14".parse().unwrap();
    let mut committed = crate::ref_board::hotkey_preferences::RefBoardHotkeys::default();
    for stored in [
        &mut committed.menu,
        &mut committed.toggle_display,
        &mut committed.toggle_mode,
        &mut committed.next_board,
        &mut committed.previous_board,
    ] {
        stored.set(key);
    }
    for action in HotkeyAction::ALL {
        for (availability, result_key, registered, expected) in [
            (Availability::Available, key, Some(false), vec![action]),
            (Availability::ChangesStopped, key, Some(false), vec![action]),
            (Availability::Unavailable, key, Some(false), vec![action]),
            (Availability::Unloaded, key, Some(false), vec![]),
            (Availability::Available, key, Some(true), vec![]),
            (Availability::Available, key, None, vec![]),
            (Availability::Available, other_key, Some(false), vec![]),
        ] {
            let snapshot = RefBoardSnapshot {
                availability,
                hotkeys: vec![HotkeyRegistration {
                    action,
                    key: result_key,
                    registered,
                }],
                ..Default::default()
            };
            assert_eq!(
                ref_board_hotkey_registration_failures(&committed, &snapshot),
                expected,
                "{action:?}: {availability:?}, {result_key:?}, {registered:?}"
            );
        }
    }
    assert!(ref_board_hotkey_registration_failures(&committed, &Default::default()).is_empty());
    for stored in [
        &mut committed.menu,
        &mut committed.toggle_display,
        &mut committed.toggle_mode,
        &mut committed.next_board,
        &mut committed.previous_board,
    ] {
        stored.set(Hotkey::None);
    }
    let snapshot = RefBoardSnapshot {
        availability: Availability::Available,
        hotkeys: HotkeyAction::ALL
            .into_iter()
            .map(|action| HotkeyRegistration {
                action,
                key: Hotkey::None,
                registered: Some(false),
            })
            .collect(),
        ..Default::default()
    };
    assert!(ref_board_hotkey_registration_failures(&committed, &snapshot).is_empty());
}

#[test]
fn ref_board_hotkeys_ui_registration_result_uses_committed_keys_and_refreshes() {
    use crate::ref_board::service::{
        Availability, HotkeyAction, HotkeyRegistration, RefBoardSnapshot,
    };
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    assert!(harness.query_by_label("登録できません").is_none());
    let committed_key = harness.state().settings.ref_board_hotkeys.menu.effective();
    let draft_key = "F13".parse().unwrap();
    harness
        .state_mut()
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .ref_board_hotkeys
        .menu
        .set(draft_key);
    let failed = |key| RefBoardSnapshot {
        availability: Availability::Available,
        hotkeys: vec![HotkeyRegistration {
            action: HotkeyAction::Menu,
            key,
            registered: Some(false),
        }],
        ..Default::default()
    };
    harness
        .state()
        .ref_board_service
        .publish_for_test(failed(committed_key));
    harness.run();
    assert!(harness.query_by_label("登録できません").is_some());

    // A late result for the draft is not a result for the committed setting.
    harness
        .state()
        .ref_board_service
        .publish_for_test(failed(draft_key));
    harness.run();
    assert!(harness.query_by_label("登録できません").is_none());

    harness
        .state_mut()
        .settings
        .ref_board_hotkeys
        .menu
        .set(draft_key);
    harness.run();
    assert!(harness.query_by_label("登録できません").is_some());
    for registered in [Some(true), None] {
        let mut snapshot = failed(draft_key);
        snapshot.hotkeys[0].registered = registered;
        harness.state().ref_board_service.publish_for_test(snapshot);
        harness.run();
        assert!(harness.query_by_label("登録できません").is_none());
    }
    let mut snapshot = failed(draft_key);
    snapshot.availability = Availability::Unloaded;
    harness.state().ref_board_service.publish_for_test(snapshot);
    harness.run();
    assert!(harness.query_by_label("登録できません").is_none());
    harness
        .state_mut()
        .settings
        .ref_board_hotkeys
        .menu
        .set(Hotkey::None);
    harness
        .state()
        .ref_board_service
        .publish_for_test(failed(Hotkey::None));
    harness.run();
    assert!(harness.query_by_label("登録できません").is_none());
}

#[test]
fn ref_board_hotkeys_startup_and_preferences_ok_publish_without_starting_test_board() {
    let mut app = crate::app::setup_app_for_test();
    assert_eq!(
        app.ref_board_service.requested_hotkeys_for_test(),
        app.settings.ref_board_hotkeys.resolved()
    );
    assert!(!app.ref_board_service.started_for_test());
    let mut candidate = app.settings.preferences_snapshot();
    candidate.ref_board_hotkeys.menu.set(Hotkey::None);
    let expected = candidate.ref_board_hotkeys.resolved();
    app.install_headless_preferences_state(candidate);
    app.apply_preferences_dialog(&egui::Context::default());
    assert_eq!(app.ref_board_service.requested_hotkeys_for_test(), expected);
    assert!(!app.ref_board_service.started_for_test());
    let mut candidate = app.settings.preferences_snapshot();
    candidate.ref_board_hotkeys.menu.set("F13".parse().unwrap());
    let expected = candidate.ref_board_hotkeys.resolved();
    app.install_headless_preferences_state(candidate);
    app.apply_preferences_dialog(&egui::Context::default());
    assert_eq!(app.ref_board_service.requested_hotkeys_for_test(), expected);
    assert!(!app.ref_board_service.started_for_test());
}

#[test]
fn ref_board_hotkeys_popup_wheel_does_not_scroll_parent_when_combo_closes() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};

    #[derive(Default)]
    struct State {
        settings: Settings,
        parent: Option<ScrollLayout>,
    }

    fn frame(
        harness: &mut egui_kittest::Harness<'_, State>,
        pass: &mut u32,
        events: Vec<egui::Event>,
    ) {
        // Put all events directly in one RawInput. Harness::event/Node::click
        // would split the closing click and wheel into separate frames.
        *harness.input_mut() = crate::wheel_input::tests::smoothing_input(*pass, events);
        *pass += 1;
        harness.step();
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn wheel() -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -3.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        }
    }

    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(600.0, 400.0))
        .with_step_dt(1.0 / 165.0)
        .build_ui_state(
            |root, state: &mut State| {
                egui::CentralPanel::default().show(root, |ui| {
                    let output = egui::ScrollArea::vertical()
                        .id_salt("ref_board_hotkeys_parent")
                        .max_height(160.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            pages::draw_ref_board_hotkey_row(
                                ui,
                                "メニュー",
                                &mut state.settings.ref_board_hotkeys.menu,
                                false,
                            );
                            ui.add_space(800.0);
                        });
                    state.parent = Some(ScrollLayout::from_output(&output));
                });
            },
            State::default(),
        );
    let mut pass = 0;
    for _ in 0..3 {
        frame(&mut harness, &mut pass, vec![]);
    }
    let parent = harness.state().parent.unwrap();
    parent.assert_height(
        HeightExpectation::Scrolls,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    assert_eq!(parent.offset.y, 0.0);
    let combo_center = harness.get_by_label("メニュー キー").rect().center();
    assert!(parent.inner.contains(combo_center));
    frame(
        &mut harness,
        &mut pass,
        vec![egui::Event::PointerMoved(combo_center)],
    );
    for pressed in [true, false] {
        frame(&mut harness, &mut pass, vec![button(combo_center, pressed)]);
    }
    for _ in 0..2 {
        frame(&mut harness, &mut pass, vec![]);
    }
    let option_rect = harness
        .get_by_role(egui::accesskit::Role::ListBox)
        .get_by_role_and_label(egui::accesskit::Role::Button, "A")
        .rect();
    frame(
        &mut harness,
        &mut pass,
        vec![egui::Event::PointerMoved(option_rect.center())],
    );
    frame(&mut harness, &mut pass, vec![wheel()]);
    frame(&mut harness, &mut pass, vec![]);
    assert!(
        harness
            .get_by_role(egui::accesskit::Role::ListBox)
            .get_by_role_and_label(egui::accesskit::Role::Button, "A")
            .rect()
            .top()
            < option_rect.top(),
        "the wheel must move the popup before closing"
    );
    assert_eq!(harness.state().parent.unwrap().offset.y, parent.offset.y);

    // Click the stable combo body, not a scrolled item. Deliver a fresh wheel
    // event on the release frame, where toggling the combo leaves inner == None.
    frame(
        &mut harness,
        &mut pass,
        vec![egui::Event::PointerMoved(combo_center)],
    );
    frame(&mut harness, &mut pass, vec![button(combo_center, true)]);
    assert!(egui::Popup::is_any_open(&harness.ctx));
    frame(
        &mut harness,
        &mut pass,
        vec![wheel(), button(combo_center, false)],
    );
    assert!(!egui::Popup::is_any_open(&harness.ctx));
    assert!(harness.ctx.input(|input| {
        input
            .raw
            .events
            .iter()
            .any(|event| matches!(event, egui::Event::MouseWheel { .. }))
            && input
                .raw
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::PointerButton { pressed: false, .. }))
    }));
    assert_eq!(harness.state().parent.unwrap().offset.y, parent.offset.y);
    assert_eq!(
        harness.ctx.input(|input| input.smooth_scroll_delta),
        egui::Vec2::ZERO
    );
    for _ in 0..8 {
        frame(&mut harness, &mut pass, vec![]);
        assert_eq!(harness.state().parent.unwrap().offset.y, parent.offset.y);
        assert_eq!(
            harness.ctx.input(|input| input.smooth_scroll_delta),
            egui::Vec2::ZERO
        );
    }
    // Closing owns only that pass and its queued tail; fresh wheel still works.
    frame(&mut harness, &mut pass, vec![wheel()]);
    frame(&mut harness, &mut pass, vec![]);
    assert!(harness.state().parent.unwrap().offset.y > parent.offset.y);
}

#[test]
fn ref_board_hotkeys_popup_wheel_tail_does_not_scroll_parent_after_selection() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};

    #[derive(Default)]
    struct State {
        settings: Settings,
        parent: Option<ScrollLayout>,
    }

    fn frame(
        harness: &mut egui_kittest::Harness<'_, State>,
        pass: &mut u32,
        events: Vec<egui::Event>,
    ) {
        // Drive real refresh-sized passes: the Harness default dt would drain a
        // wheel notch too quickly to exercise the queued smoothing remainder.
        *harness.input_mut() = crate::wheel_input::tests::smoothing_input(*pass, events);
        *pass += 1;
        harness.step();
    }

    fn key(key: egui::Key, pressed: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn wheel() -> egui::Event {
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -3.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        }
    }

    let mut harness = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(600.0, 400.0))
        .with_step_dt(1.0 / 165.0)
        .build_ui_state(
            |root, state: &mut State| {
                egui::CentralPanel::default().show(root, |ui| {
                    let output = egui::ScrollArea::vertical()
                        .id_salt("ref_board_hotkeys_parent")
                        .max_height(160.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            pages::draw_ref_board_hotkey_row(
                                ui,
                                "メニュー",
                                &mut state.settings.ref_board_hotkeys.menu,
                                false,
                            );
                            ui.add_space(800.0);
                        });
                    state.parent = Some(ScrollLayout::from_output(&output));
                });
            },
            State::default(),
        );
    let mut pass = 0;
    for _ in 0..3 {
        frame(&mut harness, &mut pass, vec![]);
    }
    let parent = harness.state().parent.unwrap();
    parent.assert_height(
        HeightExpectation::Scrolls,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    assert_eq!(parent.offset.y, 0.0);

    let combo_center = harness.get_by_label("メニュー キー").rect().center();
    frame(
        &mut harness,
        &mut pass,
        vec![egui::Event::PointerMoved(combo_center)],
    );
    for pressed in [true, false] {
        frame(
            &mut harness,
            &mut pass,
            vec![egui::Event::PointerButton {
                pos: combo_center,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }],
        );
    }
    for _ in 0..2 {
        frame(&mut harness, &mut pass, vec![]);
    }
    let option_rect = harness
        .get_by_role(egui::accesskit::Role::ListBox)
        .get_by_role_and_label(egui::accesskit::Role::Button, "A")
        .rect();
    // The pointer must remain inside the parent after the popup closes, so a
    // leaked smoothing tail would actually move the parent in this fixture.
    assert!(parent.inner.contains(option_rect.center()));
    frame(
        &mut harness,
        &mut pass,
        vec![egui::Event::PointerMoved(option_rect.center())],
    );
    frame(&mut harness, &mut pass, vec![wheel()]);
    frame(&mut harness, &mut pass, vec![]);
    let after_wheel = harness
        .get_by_role(egui::accesskit::Role::ListBox)
        .get_by_role_and_label(egui::accesskit::Role::Button, "A")
        .rect()
        .top();
    assert!(
        after_wheel < option_rect.top(),
        "the popup must scroll on the wheel event"
    );
    assert_eq!(harness.state().parent.unwrap().offset.y, parent.offset.y);
    frame(&mut harness, &mut pass, vec![]);
    let after_tail = harness
        .get_by_role(egui::accesskit::Role::ListBox)
        .get_by_role_and_label(egui::accesskit::Role::Button, "A")
        .rect()
        .top();
    assert!(
        after_tail < after_wheel,
        "the popup must retain smoothing while open"
    );
    assert_eq!(harness.state().parent.unwrap().offset.y, parent.offset.y);

    // Focus an entry explicitly: the popup's scroll background is focusable too.
    // Selection then uses ArrowDown + Enter, without clicking a scrolled rect.
    harness
        .get_by_role(egui::accesskit::Role::ListBox)
        .get_by_role_and_label(egui::accesskit::Role::Button, "B")
        .focus();
    frame(&mut harness, &mut pass, vec![]);
    frame(
        &mut harness,
        &mut pass,
        vec![key(egui::Key::ArrowDown, true)],
    );
    frame(
        &mut harness,
        &mut pass,
        vec![key(egui::Key::ArrowDown, false)],
    );
    assert!(
        harness
            .get_by_role(egui::accesskit::Role::ListBox)
            .get_by_role_and_label(egui::accesskit::Role::Button, "C")
            .is_focused()
    );
    let projected = harness.ctx.input(|input| input.clone()).begin_pass(
        crate::wheel_input::tests::smoothing_input(pass, vec![]),
        false,
        harness.ctx.pixels_per_point(),
        harness.ctx.options(|options| options.input_options),
    );
    assert!(
        projected.smooth_scroll_delta.y < 0.0,
        "a real smoothing remainder must still exist before closing"
    );
    frame(&mut harness, &mut pass, vec![key(egui::Key::Enter, true)]);
    frame(&mut harness, &mut pass, vec![key(egui::Key::Enter, false)]);
    assert_eq!(
        harness.state().settings.ref_board_hotkeys.menu.effective(),
        "Ctrl+Shift+Alt+C".parse().unwrap()
    );
    // Selectable-value entries need not close on keyboard activation. Escape
    // ends the popup through its normal UI path when it is still open.
    if egui::Popup::is_any_open(&harness.ctx) {
        frame(&mut harness, &mut pass, vec![key(egui::Key::Escape, true)]);
        frame(&mut harness, &mut pass, vec![key(egui::Key::Escape, false)]);
    }
    assert!(!egui::Popup::is_any_open(&harness.ctx));
    assert_eq!(harness.state().parent.unwrap().offset.y, parent.offset.y);
    for _ in 0..8 {
        frame(&mut harness, &mut pass, vec![]);
        assert_eq!(harness.state().parent.unwrap().offset.y, parent.offset.y);
        assert_eq!(
            harness.ctx.input(|input| input.smooth_scroll_delta),
            egui::Vec2::ZERO
        );
    }
    // The close transition must discard once, not keep blocking fresh input.
    frame(&mut harness, &mut pass, vec![wheel()]);
    frame(&mut harness, &mut pass, vec![]);
    assert!(harness.state().parent.unwrap().offset.y > parent.offset.y);
}

#[test]
fn ref_board_hotkeys_ui_cannot_remove_last_modifier_for_letters_or_digits() {
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    for key in ["A", "D0"] {
        for modifier in ["Ctrl", "Shift", "Alt"] {
            let hotkey: Hotkey = format!("{modifier}+{key}").parse().unwrap();
            harness
                .state_mut()
                .pref_state
                .as_mut()
                .unwrap()
                .settings
                .ref_board_hotkeys
                .menu
                .set(hotkey);
            harness.run_steps(2);
            let label = format!("メニュー {modifier}");
            assert!(harness.get_by_label(&label).accesskit_node().is_disabled());
            harness.get_by_label(&label).click();
            harness.run_steps(2);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ref_board_hotkeys
                    .menu
                    .effective(),
                hotkey
            );
        }
    }
    // Removing one of several modifiers is still allowed.
    harness
        .state_mut()
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .ref_board_hotkeys
        .menu
        .set("Ctrl+Alt+A".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Ctrl").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .ref_board_hotkeys
            .menu
            .effective(),
        "Alt+A".parse().unwrap()
    );
    assert!(
        harness
            .get_by_label("メニュー Alt")
            .accesskit_node()
            .is_disabled()
    );
    // Function keys may have no modifiers.
    harness
        .state_mut()
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .ref_board_hotkeys
        .menu
        .set("Alt+F1".parse().unwrap());
    harness.run_steps(2);
    harness.get_by_label("メニュー Alt").click();
    harness.run_steps(2);
    assert_eq!(
        harness
            .state()
            .pref_state
            .as_ref()
            .unwrap()
            .settings
            .ref_board_hotkeys
            .menu
            .effective(),
        "F1".parse().unwrap()
    );
}

#[test]
fn ref_board_hotkeys_ui_adds_ctrl_when_selecting_alphanumeric_without_modifiers() {
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    for initial in ["none", "F1"] {
        // Both choices are visible without scrolling the popup. Digits use the same
        // validate-then-add-Ctrl path; hotkey.rs covers that digits need a modifier.
        for (choice, expected) in [("A", "Ctrl+A"), ("B", "Ctrl+B")] {
            harness
                .state_mut()
                .pref_state
                .as_mut()
                .unwrap()
                .settings
                .ref_board_hotkeys
                .menu
                .set(initial.parse().unwrap());
            harness.run_steps(2);
            harness.get_by_label("メニュー キー").click();
            harness.run_steps(2);
            harness
                .get_by_role(egui::accesskit::Role::ListBox)
                .get_by_role_and_label(egui::accesskit::Role::Button, choice)
                .click();
            harness.run_steps(2);
            assert_eq!(
                harness
                    .state()
                    .pref_state
                    .as_ref()
                    .unwrap()
                    .settings
                    .ref_board_hotkeys
                    .menu
                    .effective(),
                expected.parse().unwrap()
            );
            assert!(
                harness
                    .get_by_label("メニュー Ctrl")
                    .accesskit_node()
                    .is_disabled()
            );
            // Editing stays in the draft until OK.
            assert_eq!(
                harness.state().settings.ref_board_hotkeys,
                Default::default()
            );
        }
    }
    harness.get_by_label("  OK  ").click();
    harness.run_steps(2);
    assert_eq!(
        harness.state().settings.ref_board_hotkeys.menu.effective(),
        "Ctrl+B".parse().unwrap()
    );
}

#[test]
fn ref_board_hotkeys_ui_render_and_cancel_retain_invalid_saved_value() {
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    let mut raw = serde_json::to_value(&harness.state().settings.ref_board_hotkeys).unwrap();
    raw["menu"] = serde_json::json!("F12");
    let hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.state_mut().settings.ref_board_hotkeys = hotkeys;
    harness
        .state_mut()
        .pref_state
        .as_mut()
        .unwrap()
        .settings
        .ref_board_hotkeys = serde_json::from_value(raw.clone()).unwrap();
    harness.run_steps(2);
    assert_eq!(
        serde_json::to_value(
            &harness
                .state()
                .pref_state
                .as_ref()
                .unwrap()
                .settings
                .ref_board_hotkeys
        )
        .unwrap(),
        raw
    );
    harness.get_by_label("メニュー キー").click();
    harness.run_steps(2);
    harness.get_by_label("A").click();
    harness.run_steps(2);
    harness.get_by_label("キャンセル").click();
    harness.run_steps(2);
    assert_eq!(
        serde_json::to_value(&harness.state().settings.ref_board_hotkeys).unwrap(),
        raw
    );
}

#[test]
fn ref_board_hotkeys_ui_all_controls_fit_small_preferences_window() {
    use crate::test_ui::scroll_layout::{HeightExpectation, ScrollLayout};
    let mut harness = super::tests::preferences_view_harness(PreferencesPage::RefBoard);
    harness.run_steps(2);
    let (page, layout) = harness
        .ctx
        .data(|data| {
            data.get_temp::<(PreferencesPage, ScrollLayout)>(egui::Id::unique(
                "preferences_right_panel_layout",
            ))
        })
        .unwrap();
    assert_eq!(page, PreferencesPage::RefBoard);
    layout.assert_height(
        HeightExpectation::Fits,
        harness.ctx.content_rect(),
        harness.ctx.pixels_per_point(),
    );
    assert!(layout.content.x <= layout.inner.width() + 1.0 / harness.ctx.pixels_per_point());
    for operation in [
        "メニュー",
        "付箋を出す / 隠す",
        "見るだけ / 動かせる",
        "次のボード",
        "前のボード",
    ] {
        for control in ["Ctrl", "Shift", "Alt", "キー"] {
            let label = format!("{operation} {control}");
            assert!(
                layout
                    .inner
                    .contains_rect(harness.get_by_label(&label).rect()),
                "{label}"
            );
        }
    }
    for label in ["  OK  ", "キャンセル"] {
        assert!(
            harness
                .ctx
                .content_rect()
                .contains_rect(harness.get_by_label(label).rect()),
            "{label}"
        );
    }
}
