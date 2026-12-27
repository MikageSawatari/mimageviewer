use super::*;
// Smooth scrolling keeps moving a part for some frames, so press only after it
// stands still, away from the clipped edges (or at the end of the scroll).
macro_rules! click {
    ($h:ident,$label:expr) => {{
        let mut pos = None;
        let mut previous: Option<egui::Rect> = None;
        for _ in 0..24 {
            let found = $h.query_by_label($label).map(|n| n.rect());
            if let Some(rect) = found {
                let screen = $h.ctx.content_rect();
                if screen.shrink2(egui::vec2(0.0, 40.0)).contains_rect(rect)
                    || screen.contains_rect(rect) && previous == Some(rect)
                {
                    pos = Some(rect.center());
                    break;
                }
            }
            previous = found;
            $h.event(egui::Event::PointerMoved(egui::pos2(650.0, 350.0)));
            $h.run_steps(1);
            $h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -150.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Wheel,
            });
            $h.run_steps(40);
        }
        let pos = pos.expect($label);
        $h.event(egui::Event::PointerMoved(pos));
        $h.run_steps(1);
        for pressed in [true, false] {
            $h.event(egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            });
            $h.run_steps(1);
        }
        // The parts drawn before the clicked one follow in the next frame.
        $h.run_steps(1);
    }};
}
#[test]
fn operation_screen_settings_choices_write_only_the_target() {
    let rows: [(&str, fn(&mut Settings) -> &mut bool); 5] = [
        (
            "右ドラッグのリングショートカットガイドを表示する",
            |s| &mut s.ring_shortcuts.mouse_ring_help_visible,
        ),
        (
            "マウスジェスチャの登録一覧 / 入力中表示を表示する",
            |s| &mut s.ring_shortcuts.mouse_gesture_help_visible,
        ),
        (
            "マウスジェスチャ実行後の通知を表示する",
            |s| &mut s.ring_shortcuts.mouse_gesture_result_toast_visible,
        ),
        ("ゲームパッドの操作を受け付ける", |s| {
            &mut s.gamepad_enabled
        }),
        (
            "一覧: リングやジェスチャの操作を、右ドラッグを始めた所のファイルに行う",
            |s| &mut s.ring_shortcuts.select_grid_item_on_right_drag_start,
        ),
    ];
    for (label, field) in rows {
        let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
        h.state_mut()
            .0
            .settings
            .ring_shortcuts
            .set_right_drag_mode(RightDragContext::Grid, RightDragMode::MouseGesture);
        h.run_steps(2);
        let mut expected = h.state().0.settings.clone();
        *field(&mut expected) = !*field(&mut expected);
        click!(h, label);
        assert_eq!(h.state().0.settings.ring_shortcuts, expected.ring_shortcuts);
        assert_eq!(
            h.state().0.settings.gamepad_enabled,
            expected.gamepad_enabled
        );
        assert_eq!(h.state().0.settings.keymap, expected.keymap);
    }
    for &context in RightDragContext::all() {
        for mode in [
            RightDragMode::Disabled,
            RightDragMode::MouseGesture,
            RightDragMode::RingShortcut,
        ] {
            let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
            let label = format!(
                "{} / 右ドラッグ: {}",
                input::context_name(context),
                input::mode_name(&mode)
            );
            let mut expected = h.state().0.settings.ring_shortcuts.clone();
            if context == RightDragContext::EditMode && mode == RightDragMode::RingShortcut {
                assert!(h.get_by_label(&label).accesskit_node().is_disabled());
                continue;
            }
            expected.set_right_drag_mode(context, mode);
            click!(h, &label);
            assert_eq!(h.state().0.settings.ring_shortcuts, expected);
        }
    }
}
#[test]
fn operation_screen_settings_reset_cancel_and_accept_use_the_preview() {
    for keys in [true, false] {
        for cancel in [0, 1, 2] {
            let mut h = harness!(
                if keys {
                    "settings_reset_keys"
                } else {
                    "settings_reset_all"
                },
                egui::vec2(1093.0, 614.0),
                1.0
            );
            let before = h.state().0.settings.clone();
            let expected = settings_page::reset(&before, keys);
            assert!(
                h.get_by_label("リングにする")
                    .accesskit_node()
                    .is_disabled()
            );
            click!(h, "リングにする");
            assert_eq!(h.state().0.settings.ring_shortcuts, before.ring_shortcuts);
            assert!(matches!(h.state().0.state.small, SmallWindow::Confirm(_)));

            assert!(
                h.get_by_label("保存して閉じる")
                    .accesskit_node()
                    .is_disabled()
            );
            if cancel == 0 {
                click!(h, "やめる");
            } else if cancel == 1 {
                h.event(key_event(egui::Key::Escape, false));
                h.run_steps(1);
            } else {
                click!(h, "戻す");
            }
            let result = if cancel == 2 {
                &*expected.after
            } else {
                &before
            };
            assert_eq!(h.state().0.settings.keymap, result.keymap);
            assert_eq!(h.state().0.settings.ring_shortcuts, result.ring_shortcuts);
            assert_eq!(h.state().0.settings.gamepad_enabled, result.gamepad_enabled);
        }
    }
}
#[test]
fn operation_screen_settings_small_scroll_and_share_follow_dirty_draft() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = harness!("settings_top", size, scale);
        click!(h, "共有ファイルの読み書き・比較…");
        assert_eq!(h.state().1, Outcome::Share);
        assert!(
            h.ctx
                .content_rect()
                .contains_rect(h.get_by_label("保存して閉じる").rect())
        );
        h.state_mut().0.settings.gamepad_enabled = true;
        h.run_steps(2);
        assert!(
            h.get_by_label("共有ファイルの読み書き・比較…")
                .accesskit_node()
                .is_disabled()
        );
    }
}
#[test]
fn operation_screen_page_link_states_cover_input_kinds() {
    for input in [
        change::Input::Button(MouseButtonSlot::Back),
        change::Input::Button(MouseButtonSlot::Middle),
        change::Input::Ring(RingDirection::Down),
        change::Input::Gesture(vec![MouseGestureDirection::Up]),
    ] {
        let s = Settings::default();
        let action = RingActionId::ToggleDetachedViewer;
        assert_eq!(
            assignment::linked_page(&s, None, &action, input.kind()),
            assignment::PageLink::Linked
        );
        let decision = assignment::linked_page(&s, Some(&input), &action, input.kind());
        if matches!(input, change::Input::Button(MouseButtonSlot::Back)) {
            assert_eq!(decision, assignment::PageLink::IndependentInput);
            assert!(decision.page().contains("連動しません"));
        } else {
            assert_eq!(decision, assignment::PageLink::Linked);
            let mut s = s;
            s.ring_shortcuts = change::calculate(
                &s.ring_shortcuts,
                &change::Request::Assign(vec![
                    change::Assignment {
                        destination: change::Destination::Screen(Screen::Image),
                        input: input.clone(),
                        choice: change::Choice::Action(action.clone()),
                    },
                    change::Assignment {
                        destination: change::Destination::Screen(Screen::PageOverview),
                        input: input.clone(),
                        choice: change::Choice::None,
                    },
                ]),
                OPEN,
            )
            .unwrap()
            .settings;
            assert_eq!(
                assignment::linked_page(&s, Some(&input), &action, input.kind()),
                assignment::PageLink::Separate
            );
        }
    }
}

#[test]
fn operation_screen_settings_left_click_and_video_combos_are_local() {
    let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
    let mut expected = h.state().0.settings.clone();
    click!(h, "クリックでは送らず、ダブルクリックで閉じる");
    expected.fullscreen_primary_click =
        crate::settings::FullscreenPrimaryClickMode::DoubleClickClose;
    assert_eq!(
        h.state().0.settings.fullscreen_primary_click,
        expected.fullscreen_primary_click
    );
    for action in VideoNormalWheelActionId::available() {
        click!(h, "動画・音声の通常ホイール");
        h.run_steps(2);
        click!(h, action.label());
        expected.ring_shortcuts.video_normal_wheel_action = *action;
        assert_eq!(h.state().0.settings.ring_shortcuts, expected.ring_shortcuts);
    }
    // The closed list must name the saved direction, not only write it.
    for (name, reverse) in [("上へ回すと右", false), ("上へ回すと左", true)] {
        click!(h, "シークバーの上のホイール");
        h.run_steps(2);
        click!(h, name);
        h.run_steps(3);
        expected.ring_shortcuts.seekbar_wheel_reverse = reverse;
        assert_eq!(h.state().0.settings.ring_shortcuts, expected.ring_shortcuts);
        assert_eq!(
            h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "シークバーの上のホイール")
                .accesskit_node()
                .value()
                .as_deref(),
            Some(name)
        );
    }
}
#[test]
fn operation_screen_page_link_captions_and_commit_agree() {
    for kind in [
        route::AssignmentInput::MouseButton,
        route::AssignmentInput::Ring,
        route::AssignmentInput::Gesture,
    ] {
        for separate in [false, true] {
            let mut h = harness!("input_mouse", egui::vec2(1093.0, 614.0), 1.0);
            let action = RingActionId::ToggleDetachedViewer;
            let input = match kind {
                route::AssignmentInput::MouseButton => {
                    change::Input::Button(MouseButtonSlot::Middle)
                }
                route::AssignmentInput::Ring => change::Input::Ring(RingDirection::Down),
                route::AssignmentInput::Gesture => change::Input::Gesture(vec![
                    MouseGestureDirection::Left,
                    MouseGestureDirection::Up,
                    MouseGestureDirection::Right,
                ]),
            };
            {
                let f = &mut h.state_mut().0;
                if separate {
                    f.settings.ring_shortcuts = change::calculate(
                        &f.settings.ring_shortcuts,
                        &change::Request::Assign(vec![
                            change::Assignment {
                                destination: change::Destination::Screen(Screen::Image),
                                input: input.clone(),
                                choice: change::Choice::Action(RingActionId::ImageHome),
                            },
                            change::Assignment {
                                destination: change::Destination::Screen(Screen::PageOverview),
                                input: input.clone(),
                                choice: change::Choice::None,
                            },
                        ]),
                        OPEN,
                    )
                    .unwrap()
                    .settings;
                }
                let mut a = add(
                    &f.settings,
                    &f.state,
                    &Target::Key(KeyAction::ToggleDetachedViewerMode),
                    kind,
                );
                a.selected = Some(input.clone());
                a.screens = vec![Screen::Image];
                if let change::Input::Gesture(p) = &input {
                    f.state.small = SmallWindow::GestureDraw(GestureDraw {
                        purpose: GestureUse::Assign,
                        add: a,
                        points: vec![],
                        pattern: p.clone(),
                        replace: true,
                    });
                } else {
                    f.state.small = SmallWindow::InputAdd(a);
                }
                f.state.changed();
            }
            h.run_steps(3);
            let caption = if separate {
                "画像"
            } else {
                "画像 (ページ一覧も同じ)"
            };
            assert!(
                h.query_all_by_label(caption)
                    .any(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
            );
            click!(h, "追加");
            let resolved = model::resolved(
                &h.state().0.settings.ring_shortcuts,
                Screen::PageOverview,
                &input::as_model(&input),
                OPEN,
            );
            if separate {
                assert_eq!(resolved.action, RingActionId::None);
            } else {
                assert_eq!(
                    resolved.action,
                    route::canonical(action, Screen::Image, kind)
                );
            }
        }
    }
}

#[test]
fn operation_screen_settings_short_click_and_numeric_fields_are_local() {
    for context in [
        RightDragContext::ImageFullscreen,
        RightDragContext::VideoFullscreen,
    ] {
        for action in [
            ViewerShortRightClickAction::CloseFullscreen,
            ViewerShortRightClickAction::None,
            ViewerShortRightClickAction::ContextMenu,
        ] {
            let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
            let mut expected = h.state().0.settings.ring_shortcuts.clone();
            click!(h, &format!("{} / 右クリック短押し", context.label()));
            h.run_steps(2);
            click!(h, action.label());
            expected.set_viewer_short_right_click_action(context, action);
            assert_eq!(h.state().0.settings.ring_shortcuts, expected);
        }
    }
    let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
    click!(h, "動画・音声の通常ホイール");
    h.run_steps(2);
    click!(h, VideoNormalWheelActionId::Seek.label());
    let fields: [(&str, fn(&mut RingShortcutSettings) -> &mut u32); 3] = [
        ("ホイール:", |s| &mut s.video_normal_wheel_seek_secs),
        ("Alt+ホイール:", |s| {
            &mut s.video_normal_wheel_alt_seek_secs
        }),
        ("1 回で動く幅:", |s| &mut s.seekbar_wheel_pixels),
    ];
    for (label, field) in fields {
        let mut expected = h.state().0.settings.ring_shortcuts.clone();
        *field(&mut expected) = 11;
        click!(h, label);
        h.event(egui::Event::Text("11".into()));
        h.run_steps(1);
        h.event(key_event(egui::Key::Enter, false));
        h.run_steps(1);
        h.event(key_release_event(egui::Key::Enter));
        h.run_steps(1);
        assert_eq!(h.state().0.settings.ring_shortcuts, expected);
    }
}

#[test]
fn operation_screen_settings_bulk_and_unchanged_defaults() {
    for mode in [
        RightDragMode::Disabled,
        RightDragMode::MouseGesture,
        RightDragMode::RingShortcut,
    ] {
        let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
        let mut expected = h.state().0.settings.ring_shortcuts.clone();
        for &context in RightDragContext::all() {
            if context != RightDragContext::EditMode || mode != RightDragMode::RingShortcut {
                expected.set_right_drag_mode(context, mode.clone());
            }
        }
        click!(h, &format!("{}にする", input::mode_name(&mode)));
        assert_eq!(h.state().0.settings.ring_shortcuts, expected);
    }
    let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
    {
        let f = &mut h.state_mut().0;
        f.settings = Settings::default();
        OperationCustomizeBundle::defaults().apply_to(&mut f.settings);
        f.state = State::new(&f.settings);
        f.state.tab = Tab::Settings;
    }
    h.run_steps(3);
    click!(h, "すべてのキーを戻す…");
    assert!(
        h.get_by_label("すべてのキーを戻す…")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        h.get_by_label("操作の設定をすべて戻す…")
            .accesskit_node()
            .is_disabled()
    );
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
}

#[test]
fn operation_screen_page_link_back_is_independent_and_choices_do_not_move() {
    let mut h = harness!("input_mouse", egui::vec2(1093.0, 614.0), 1.0);
    let before = model::resolved(
        &h.state().0.settings.ring_shortcuts,
        Screen::PageOverview,
        &model::Input::Button(MouseButtonSlot::Back),
        OPEN,
    )
    .action;
    let mut a = add(
        &h.state().0.settings,
        &h.state().0.state,
        &Target::Key(KeyAction::ToggleDetachedViewerMode),
        route::AssignmentInput::MouseButton,
    );
    a.screens = vec![Screen::Image];
    h.state_mut().0.state.small = SmallWindow::InputAdd(a);
    h.run_steps(3);
    assert!(
        h.query_all_by_label("画像 (ページ一覧も同じ)")
            .any(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
    );
    let footer = h.get_by_label("追加").rect();
    let row = h
        .get_by_label(&format!(
            "追加する入力: {}",
            MouseButtonSlot::Middle.label()
        ))
        .rect();
    click!(
        h,
        &format!("追加する入力: {}", MouseButtonSlot::Middle.label())
    );
    assert!(
        h.query_all_by_label("画像 (ページ一覧も同じ)")
            .any(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
    );
    assert_eq!(h.get_by_label("追加").rect(), footer);
    assert_eq!(
        h.get_by_label(&format!(
            "追加する入力: {}",
            MouseButtonSlot::Middle.label()
        ))
        .rect(),
        row
    );
    click!(
        h,
        &format!("追加する入力: {}", MouseButtonSlot::Back.label())
    );
    assert!(
        h.query_all_by_label("画像")
            .any(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
    );
    assert!(
        h.query_all_by_label("ページ一覧 (戻る・進むは画像と連動しません)")
            .any(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
    );
    assert_eq!(h.get_by_label("追加").rect(), footer);
    assert_eq!(
        h.get_by_label(&format!(
            "追加する入力: {}",
            MouseButtonSlot::Middle.label()
        ))
        .rect(),
        row
    );
    click!(h, "追加");
    assert_eq!(
        model::resolved(
            &h.state().0.settings.ring_shortcuts,
            Screen::PageOverview,
            &model::Input::Button(MouseButtonSlot::Back),
            OPEN
        )
        .action,
        before
    );
}

// Inspect the actual Label nodes: their public text is value(), not the name.
macro_rules! text_rect {
    ($h:ident, $text:expr) => {
        $h.query_all_by_role(egui::accesskit::Role::Label)
            .find(|n| {
                !n.accesskit_node().is_disabled()
                    && n.accesskit_node().value().as_deref() == Some($text)
            })
            .expect($text)
            .rect()
    };
}
#[test]
fn operation_screen_settings_right_click_columns_share_the_measured_button_widths() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = harness!("settings_top", size, scale);
        let header = text_rect!(h, "短い右クリック");
        let drag_header = text_rect!(h, "右ドラッグ");
        for &context in RightDragContext::all() {
            let mode = h
                .get_by_label(&format!(
                    "{} / 右ドラッグ: 未使用",
                    input::context_name(context)
                ))
                .rect();
            assert_eq!(mode.left(), drag_header.left());
            let short = match context {
                RightDragContext::ImageFullscreen | RightDragContext::VideoFullscreen => h
                    .get_by_label(&format!("{} / 右クリック短押し", context.label()))
                    .rect(),
                RightDragContext::Grid => text_rect!(h, "右クリックメニュー (固定)"),
                RightDragContext::EditMode => text_rect!(
                    h,
                    if h.state().0.settings.ring_shortcuts.right_drag_mode(context)
                        == RightDragMode::Disabled
                    {
                        "消しゴム・隠蔽加工の確定"
                    } else {
                        "使いません"
                    }
                ),
            };
            assert_eq!(header.left(), short.left());
        }
        // The same header is present in the window without the short-click column.
        h.state_mut().0.state.small = SmallWindow::RightDrag(
            RightDragContext::all()
                .iter()
                .map(|&c| (c, RightDragMode::Disabled))
                .collect(),
        );
        h.run_steps(3);
        let drag_header = text_rect!(h, "右ドラッグ");
        let first = h
            .query_all_by_label("一覧 / 右ドラッグ: 未使用")
            .find(|n| !n.accesskit_node().is_disabled())
            .unwrap()
            .rect();
        assert_eq!(first.left(), drag_header.left());
        assert!(
            h.query_all_by_role(egui::accesskit::Role::Label)
                .any(|n| !n.accesskit_node().is_disabled()
                    && n.accesskit_node().value().as_deref() == Some("画面"))
        );
    }
}
#[test]
fn operation_screen_settings_grid_explanation_keeps_its_height_when_enabled_changes() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = harness!("settings_top", size, scale);
        h.state_mut()
            .0
            .settings
            .ring_shortcuts
            .set_right_drag_mode(RightDragContext::Grid, RightDragMode::Disabled);
        h.run_steps(3);
        let guide = text_rect!(h, "右ドラッグ中と実行後の案内");
        let before = text_rect!(h, "一覧の右ドラッグが未使用の間は使えません");
        assert!(
            h.get_by_label(
                "一覧: リングやジェスチャの操作を、右ドラッグを始めた所のファイルに行う"
            )
            .accesskit_node()
            .is_disabled()
        );
        click!(h, "一覧 / 右ドラッグ: ジェスチャ");
        let after = text_rect!(h, "(オフのときは、選択中のファイルに行います)");
        assert_eq!(before.top(), after.top());
        assert_eq!(text_rect!(h, "右ドラッグ中と実行後の案内"), guide);
        assert!(
            !h.get_by_label(
                "一覧: リングやジェスチャの操作を、右ドラッグを始めた所のファイルに行う"
            )
            .accesskit_node()
            .is_disabled()
        );
        let label = "一覧: リングやジェスチャの操作を、右ドラッグを始めた所のファイルに行う";
        let checkbox = h
            .get_by_role_and_label(egui::accesskit::Role::CheckBox, label)
            .rect();
        assert!(
            h.ctx.content_rect().contains_rect(checkbox),
            "{size:?}/{scale}: {checkbox:?}"
        );
        let painted = h
            .output()
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) if t.galley.job.text == label => {
                    Some((s.clip_rect, t))
                }
                _ => None,
            })
            .expect("the complete checkbox caption must be painted");
        let glyphs = painted.1.galley.rect.translate(painted.1.pos.to_vec2());
        assert!(
            painted.0.contains_rect(glyphs),
            "caption is clipped: {glyphs:?}"
        );
        assert!(
            checkbox.contains_rect(glyphs),
            "caption must fit its clickable checkbox"
        );
        let mut expected = h.state().0.settings.ring_shortcuts.clone();
        expected.select_grid_item_on_right_drag_start =
            !expected.select_grid_item_on_right_drag_start;
        click!(h, label);
        assert_eq!(h.state().0.settings.ring_shortcuts, expected);
    }
}
#[test]
fn operation_screen_settings_gamepad_warning_and_reset_ranges_are_visible_and_aligned() {
    let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
    click!(h, "ゲームパッドの操作を受け付ける");
    // Reveal the explanations below the checkbox as well as the checkbox.
    h.event(egui::Event::PointerMoved(egui::pos2(650.0, 350.0)));
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -100.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    h.run_steps(40);
    let help = "無効の間は、つないでいてもゲームパッドの操作を受け付けません。割り当ては「入力から決める」で変えます。";
    let warning = "今は無効です。つないでいても操作を受け付けません。";
    assert!(h.ctx.content_rect().contains_rect(text_rect!(h, help)));
    // This fixture starts disabled, so the first click enabled it.
    assert!(h.state().0.settings.gamepad_enabled);
    assert!(
        !h.query_all_by_role(egui::accesskit::Role::Label).any(|n| n
            .accesskit_node()
            .value()
            .as_deref()
            == Some(warning))
    );
    click!(h, "ゲームパッドの操作を受け付ける");
    assert!(h.ctx.content_rect().contains_rect(text_rect!(h, warning)));
    let warning_shape = h
        .output()
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.job.text == warning => Some(t),
            _ => None,
        })
        .unwrap();
    assert!(
        warning_shape
            .galley
            .job
            .sections
            .iter()
            .all(|section| section.format.color == h.ctx.global_style().visuals.warn_fg_color)
    );
    // Open and cancel using the original real-input helper, then inspect the
    // ranges beside both reset buttons at the retained scroll position.
    click!(h, "すべてのキーを戻す…");
    // Cancel the opened confirmation before inspecting the parent's ranges.
    click!(h, "やめる");
    let keys = text_rect!(h, "操作ごとのキーを、すべて既定にします");
    let all = text_rect!(h, "キー・入力の割り当て・動きの設定を、すべて既定にします");
    assert_eq!(keys.left(), all.left());
    assert!(keys.left() > h.get_by_label("すべてのキーを戻す…").rect().right());
    // Both buttons retain their range column when no visible settings differ.
    {
        let f = &mut h.state_mut().0;
        OperationCustomizeBundle::defaults().apply_to(&mut f.settings);
        f.state = State::new(&f.settings);
        f.state.tab = Tab::Settings;
    }
    h.run_steps(3);
    click!(h, "すべてのキーを戻す…");
    let ranges: Vec<_> = h
        .query_all_by_role(egui::accesskit::Role::Label)
        .filter(|n| n.accesskit_node().value().as_deref() == Some("既定のままです"))
        .map(|n| n.rect())
        .collect();
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[0].left(), ranges[1].left());
    assert_eq!(ranges[0].left(), keys.left());
    for label in ["すべてのキーを戻す…", "操作の設定をすべて戻す…"] {
        assert!(h.get_by_label(label).accesskit_node().is_disabled());
    }
}
#[test]
fn operation_screen_settings_reset_table_names_fit_and_empty_defaults_say_none() {
    let mut h = harness!("settings_reset_keys", egui::vec2(1093.0, 614.0), 1.0);
    {
        let f = &mut h.state_mut().0;
        OperationCustomizeBundle::defaults().apply_to(&mut f.settings);
        assert!(
            Keymap::for_assignment_preview(&f.settings.keymap)
                .effective_chords(KeyAction::ScriptSlot1)
                .is_empty()
        );
        f.settings.keymap.set_override_chords(
            KeyAction::ScriptSlot1,
            vec![Chord::key(crate::keymap::KeyName::F13)],
        );
        f.settings
            .keymap
            .overrides
            .push(crate::keymap::KeyBindingOverride {
                action: KeyAction::GridCopyPath.ini_name().into(),
                chords: vec!["not-a-key".into()],
            });
        f.state.small = SmallWindow::Confirm(Confirm::Reset(std::sync::Arc::new(
            settings_page::reset(&f.settings, true),
        )));
    }
    h.run_steps(3);
    assert!(
        h.query_all_by_role(egui::accesskit::Role::Label)
            .any(|n| !n.accesskit_node().is_disabled()
                && n.accesskit_node().value().as_deref() == Some("F13 → なし"))
    );
    let expected = settings_page::reset(&h.state().0.settings, true);
    let invalid = &expected
        .rows
        .iter()
        .find(|(_, text)| text.starts_with("not-a-key → "))
        .unwrap()
        .1;
    assert_eq!(invalid, "not-a-key → なし");
    assert!(
        h.query_all_by_role(egui::accesskit::Role::Label)
            .any(|n| !n.accesskit_node().is_disabled()
                && n.accesskit_node().value().as_deref() == Some(invalid.as_str()))
    );
    let name = controls::contextual_key_action_label(KeyAction::GridCopyPath);
    for label in [
        &name,
        &controls::contextual_key_action_label(KeyAction::ScriptSlot1),
    ] {
        let text = h
            .output()
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::epaint::Shape::Text(t) if &t.galley.job.text == label => Some(t),
                _ => None,
            })
            .unwrap();
        assert_eq!(text.galley.rows.len(), 1, "{label}");
    }
    let all = settings_page::reset(&h.state().0.settings, false);
    h.state_mut().0.state.small = SmallWindow::Confirm(Confirm::Reset(std::sync::Arc::new(all)));
    h.run_steps(3);
    let name = "動きの設定";
    let text = h
        .output()
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.job.text == name => Some(t),
            _ => None,
        })
        .unwrap();
    assert_eq!(text.galley.rows.len(), 1);
}
#[test]
fn operation_screen_settings_legacy_markers_are_not_keys_but_follow_the_old_reset_scope() {
    let mut settings = Settings::default();
    OperationCustomizeBundle::defaults().apply_to(&mut settings);
    settings.keymap.legacy_ini_migration_done = !settings.keymap.legacy_ini_migration_done;
    settings.keymap.legacy_ini_backup = Some("old-import.ini.bak".into());
    let keys = settings_page::reset(&settings, true);
    assert!(!keys.changed);
    assert_eq!(keys.after.keymap, settings.keymap);
    let all = settings_page::reset(&settings, false);
    assert!(all.changed);
    assert_eq!(
        all.rows.iter().find(|(name, _)| name == "キー").unwrap().1,
        "0"
    );
    let mut expected = settings.clone();
    OperationCustomizeBundle::defaults().apply_to(&mut expected);
    assert_eq!(all.after.keymap, expected.keymap);
    let mut h = harness!("settings_top", egui::vec2(1093.0, 614.0), 1.0);
    {
        let f = &mut h.state_mut().0;
        f.settings = settings;
        f.state = State::new(&f.settings);
        f.state.tab = Tab::Settings;
    }
    h.run_steps(3);
    click!(h, "すべてのキーを戻す…");
    assert!(
        h.get_by_label("すべてのキーを戻す…")
            .accesskit_node()
            .is_disabled()
    );
    assert!(
        !h.get_by_label("操作の設定をすべて戻す…")
            .accesskit_node()
            .is_disabled()
    );
    click!(h, "操作の設定をすべて戻す…");
    click!(h, "戻す");
    assert_eq!(h.state().0.settings.keymap, expected.keymap);
    assert_eq!(h.state().0.settings.ring_shortcuts, expected.ring_shortcuts);
}

#[test]
fn operation_screen_settings_reset_omits_inert_keys_and_names_empty_and_unreadable_values() {
    let default_action = KeyAction::GridToggleDetailsView;
    assert_eq!(
        Keymap::default().chord_labels(default_action),
        vec!["Alt+-".to_owned()]
    );
    for case in 0..3 {
        let mut s = Settings::default();
        OperationCustomizeBundle::defaults().apply_to(&mut s);
        let action = if case == 1 {
            default_action
        } else {
            KeyAction::ScriptSlot1
        };
        s.keymap.overrides.push(crate::keymap::KeyBindingOverride {
            action: action.ini_name().into(),
            chords: if case == 2 {
                vec!["not-a-key".into()]
            } else {
                Vec::new()
            },
        });
        let keys = settings_page::reset(&s, true);
        let all = settings_page::reset(&s, false);
        assert_eq!(keys.changed, case != 0);
        assert_eq!(all.changed, case != 0);
        assert_eq!(
            all.rows.iter().find(|(name, _)| name == "キー").unwrap().1,
            if case == 0 { "0" } else { "1" }
        );
        if case == 0 {
            assert_eq!(keys.rows.len(), 1);
            assert_eq!(keys.after.keymap, s.keymap);
            continue;
        }
        assert_eq!(keys.rows.len(), 2);
        let expected = if case == 1 {
            "なし → Alt+-"
        } else {
            "not-a-key → なし"
        };
        assert_eq!(keys.rows[1].1, expected);
        let mut h = harness!("empty", egui::vec2(1093.0, 614.0), 1.0);
        h.state_mut().0.settings = s;
        h.state_mut().0.state.small =
            SmallWindow::Confirm(Confirm::Reset(std::sync::Arc::new(keys)));
        h.run_steps(3);
        assert!(
            h.query_all_by_role(egui::accesskit::Role::Label)
                .any(|n| !n.accesskit_node().is_disabled()
                    && n.accesskit_node().value().as_deref() == Some(expected))
        );
    }
}
