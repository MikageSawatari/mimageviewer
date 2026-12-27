use super::*;
macro_rules! press {
    ($h:ident,$label:expr) => {{
        let pos = $h.get_by_label($label).rect().center();
        $h.event(egui::Event::PointerMoved(pos));
        $h.run_steps(1);
        for pressed in [true, false] {
            $h.event(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            $h.run_steps(1);
        }
    }};
}
#[test]
pub(super) fn operation_screen_input_tabs_and_new_shapes_preserve_saved_values() {
    let mut h = harness!("input_new_shape", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.ring_shortcuts.clone();
    let input = h.state().0.state.input.clone();
    {
        let f = &mut h.state_mut().0;
        f.state.selected = Some(Target::Key(KeyAction::GridCopyPath));
        f.state.filters.name = row_owner::key_label(KeyAction::GridCopyPath).into();
        f.state.filters.screen = Some(Screen::Grid);
    }
    press!(h, "操作から探す");
    assert_eq!(h.state().0.state.tab, Tab::Operations);
    press!(h, "入力から決める");
    assert_eq!(h.state().0.state.input, input);
    assert_eq!(
        h.state().0.state.selected,
        Some(Target::Key(KeyAction::GridCopyPath))
    );
    assert_eq!(
        h.state().0.state.filters.name,
        row_owner::key_label(KeyAction::GridCopyPath)
    );
    assert_eq!(h.state().0.state.filters.screen, Some(Screen::Grid));
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
}
#[test]
fn operation_screen_input_action_pick_four_uses_cancel_and_commit() {
    for usage in 0..4 {
        for decision in 0..3 {
            let mut h = harness!("input_mouse", egui::vec2(1093.0, 614.0), 1.0);
            let settings = &h.state().0.settings;
            let mut d = match usage {
                0 => action_pick::Draft::assignment(
                    settings,
                    model::CandidateTarget::Screen(Screen::Grid),
                    change::Input::Button(MouseButtonSlot::Middle),
                ),
                1 => action_pick::Draft::assignment(
                    settings,
                    model::CandidateTarget::Grouped,
                    change::Input::Button(MouseButtonSlot::Middle),
                ),
                2 => action_pick::Draft::assignment(
                    settings,
                    model::CandidateTarget::EditCommon,
                    change::Input::Gesture(vec![MouseGestureDirection::Right]),
                ),
                _ => action_pick::Draft::key(settings, Chord::key(crate::keymap::KeyName::F24)),
            };
            let chosen = d
                .rows
                .iter()
                .find(|row| {
                    if row.reason.is_some() {
                        return false;
                    }
                    if let RingActionId::Key(k) = row.action {
                        if crate::keymap::operation_family(k).is_some() {
                            return false;
                        }
                    }
                    match &d.usage {
                        action_pick::Use::Key(chord) => {
                            if let RingActionId::Key(k) = row.action {
                                change::add_key(&settings.keymap, k, &chord.display_name(), false)
                                    .is_ok_and(|v| v != settings.keymap)
                            } else {
                                false
                            }
                        }
                        _ => {
                            let (target, input) = match &d.usage {
                                action_pick::Use::Assignment(t, i) => (*t, i.clone()),
                                _ => unreachable!(),
                            };
                            let destinations: Vec<_> = match target {
                                model::CandidateTarget::Grouped => model::PRIMARY
                                    .iter()
                                    .copied()
                                    .map(change::Destination::Screen)
                                    .collect(),
                                model::CandidateTarget::Screen(s) => {
                                    vec![change::Destination::Screen(s)]
                                }
                                model::CandidateTarget::EditCommon => {
                                    vec![change::Destination::EditCommon]
                                }
                            };
                            change::calculate(
                                &settings.ring_shortcuts,
                                &change::Request::Assign(
                                    destinations
                                        .into_iter()
                                        .map(|destination| change::Assignment {
                                            destination,
                                            input: input.clone(),
                                            choice: change::Choice::Action(row.action.clone()),
                                        })
                                        .collect(),
                                ),
                                OPEN,
                            )
                            .is_ok_and(|diff| !diff.saved.is_empty())
                        }
                    }
                })
                .unwrap();
            let label = chosen.label.clone();
            let query = chosen
                .owner
                .map(row_owner::key_label)
                .unwrap_or_else(|| chosen.label.clone());
            d.search = query;
            let before = OperationCustomizeBundle::from_settings(settings);
            h.state_mut().0.state.small = SmallWindow::ActionPick(d);
            h.run_steps(3);
            press!(h, &format!("操作の候補: {label}"));
            assert!(windows::can_accept(
                &h.state().0.state.small,
                &h.state().0.settings
            ));
            if decision == 2 {
                let f = &h.state().0;
                let SmallWindow::ActionPick(d) = &f.state.small else {
                    unreachable!()
                };
                let expected_ring = action_pick::request(d).map_or_else(
                    || before.ring_shortcuts.clone(),
                    |request| {
                        change::calculate(&before.ring_shortcuts, &request, OPEN)
                            .unwrap()
                            .settings
                    },
                );
                let expected_keys = d.key.as_ref().map_or_else(
                    || before.keymap.clone(),
                    |k| {
                        change::add_key(&before.keymap, k.action, k.key_text(), k.remove_peers)
                            .unwrap()
                    },
                );
                let label = windows::accept_label(&h.state().0.state.small);
                press!(h, label);
                assert_eq!(h.state().0.settings.ring_shortcuts, expected_ring);
                assert_eq!(h.state().0.settings.keymap, expected_keys);
                h.run_steps(3);
                assert_eq!(h.state().0.settings.ring_shortcuts, expected_ring);
                assert_eq!(h.state().0.settings.keymap, expected_keys);
                assert!(matches!(h.state().0.state.small, SmallWindow::None));
                assert!(
                    h.state().0.settings.ring_shortcuts != before.ring_shortcuts
                        || h.state().0.settings.keymap != before.keymap
                );
            } else {
                if decision == 0 {
                    press!(h, "やめる");
                } else {
                    h.event(key_event(egui::Key::Escape, false));
                    h.run_steps(1);
                }
                h.event(key_release_event(egui::Key::Escape));
                h.run_steps(1);
                assert_eq!(h.state().0.settings.ring_shortcuts, before.ring_shortcuts);
                assert_eq!(h.state().0.settings.keymap, before.keymap);
            }
        }
    }
}
#[test]
fn operation_screen_input_notes_and_geometry_at_three_sizes() {
    for (size, scale) in [
        (egui::vec2(1400.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        for scene in [
            "input_gesture",
            "input_ring",
            "input_mouse",
            "input_keyboard_overlap",
            "input_pad",
        ] {
            let h = harness!(scene, size, scale);
            let viewport = h.ctx.content_rect();
            for label in ["保存して閉じる", "変更を捨てて閉じる", "入力から決める"]
            {
                assert!(viewport.contains_rect(h.get_by_label(label).rect()));
            }
            if scene == "input_ring" {
                assert_eq!(
                    h.query_all_by_role(egui::accesskit::Role::Label)
                        .filter(
                            |n| n.accesskit_node().value().as_deref() == Some("リングは使えません")
                        )
                        .count(),
                    1
                );
            }
        }
    }
}
#[test]
fn operation_screen_input_linked_page_cases() {
    for (selected, independent, accepted) in [
        (false, false, true),
        (true, false, true),
        (true, true, true),
        (true, false, false),
    ] {
        let mut h = harness!("button", egui::vec2(1093.0, 614.0), 1.0);
        let input = change::Input::Button(MouseButtonSlot::Middle);
        {
            let f = &mut h.state_mut().0;
            let mut assignments = vec![change::Assignment {
                destination: change::Destination::Screen(Screen::Image),
                input: input.clone(),
                choice: change::Choice::Action(RingActionId::ToggleDetachedViewer),
            }];
            if independent {
                assignments.push(change::Assignment {
                    destination: change::Destination::Screen(Screen::PageOverview),
                    input: input.clone(),
                    choice: change::Choice::None,
                });
            }
            f.settings.ring_shortcuts = change::calculate(
                &f.settings.ring_shortcuts,
                &change::Request::Assign(assignments),
                OPEN,
            )
            .unwrap()
            .settings;
            let target = Target::Key(if accepted {
                KeyAction::ToggleDetachedViewerMode
            } else {
                KeyAction::FsZoomIn
            });
            let mut a = add(&f.settings, &f.state, &target, input.kind());
            if selected {
                a.selected = Some(input.clone());
            }
            f.state.small = SmallWindow::InputAdd(a);
            f.state.changed();
        }
        h.run_steps(3);
        let linked = accepted && (!selected || !independent);
        assert!(
            h.query_all_by_label(assignment::image_name(linked))
                .any(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
        );
        if linked {
            assert!(
                h.query_all_by_label("ページ一覧だけ別に決める")
                    .any(|n| n.accesskit_node().role() == egui::accesskit::Role::CheckBox)
            );
        }
        if accepted {
            let f = &h.state().0;
            assert_eq!(
                assignment::linked_page(
                    &f.settings,
                    selected.then_some(&input),
                    &RingActionId::ToggleDetachedViewer,
                    input.kind()
                ) == assignment::PageLink::Linked,
                linked
            );
        }
    }
}

pub(super) fn typing_fields() {
    let mut h = harness!("input_pick_single", egui::vec2(1093.0, 614.0), 1.0);
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "操作を検索")
        .focus();
    h.run_steps(1);
    h.event(egui::Event::Text("コピー".into()));
    h.run_steps(1);
    let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
        panic!("picker")
    };
    assert_eq!(d.search, "コピー");
}

#[test]
fn operation_screen_input_note_table_matches_rendered_values() {
    for pad in [false, true] {
        let mut h = harness!("input_gesture", egui::vec2(1400.0, 900.0), 1.0);
        for (ring, mode, short) in [
            (false, RightDragMode::Disabled, "未使用"),
            (
                false,
                RightDragMode::RingShortcut,
                "リングショートカットで使用中",
            ),
            (true, RightDragMode::Disabled, "未使用"),
            (true, RightDragMode::MouseGesture, "ジェスチャで使用中"),
        ] {
            {
                let f = &mut h.state_mut().0;
                f.settings.gamepad_enabled = pad;
                f.settings
                    .ring_shortcuts
                    .set_right_drag_mode(RightDragContext::Grid, mode);
                f.state.input = if ring {
                    model::Input::Ring(RingDirection::Down)
                } else {
                    model::Input::Gesture(vec![MouseGestureDirection::Up])
                };
                f.state.changed();
            }
            h.run_steps(3);
            let place = if ring && pad {
                "パッドでは使えます"
            } else {
                "動きの設定で変更可"
            };
            let expected = format!("{short}（{place}）");
            let note = h
                .query_all_by_role(egui::accesskit::Role::Label)
                .find(|n| n.accesskit_node().value().as_deref() == Some(expected.as_str()))
                .expect("rendered grid note");
            assert_eq!(
                note.accesskit_node().value().as_deref(),
                Some(format!("{short}（{place}）").as_str())
            );
            assert!(h.ctx.content_rect().contains_rect(note.rect()));
        }
    }
}
#[test]
fn operation_screen_input_drawing_new_shape_does_not_save_until_action() {
    let mut h = harness!("input_gesture", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.ring_shortcuts.clone();
    let g = input_windows::gesture(&h.state().0.settings, &h.state().0.state, GestureUse::New);
    h.state_mut().0.state.small = SmallWindow::GestureDraw(g);
    h.run_steps(3);
    let mut pos = h.get_by_label("ジェスチャを描く枠").rect().center() - egui::vec2(20.0, 20.0);
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(1);
    for delta in [
        egui::vec2(0.0, 40.0),
        egui::vec2(40.0, 0.0),
        egui::vec2(0.0, -40.0),
    ] {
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
    h.run_steps(1);
    press!(h, "追加");
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
    press!(h, "操作から探す");
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
}

#[test]
pub(super) fn operation_screen_input_confirm_right_drag_and_inspect_own_their_decisions() {
    for scene in ["input_delete", "input_reset", "input_right_drag"] {
        let mut h = harness!(scene, egui::vec2(1093.0, 614.0), 1.0);
        let before = h.state().0.settings.ring_shortcuts.clone();
        if matches!(h.state().0.state.small, SmallWindow::Confirm(_)) {
            h.event(key_event(egui::Key::Enter, false));
            h.run_steps(1);
            assert!(matches!(h.state().0.state.small, SmallWindow::Confirm(_)));
            h.event(key_release_event(egui::Key::Enter));
            h.run_steps(1);
        }
        press!(h, "やめる");
        assert!(matches!(h.state().0.state.small, SmallWindow::None));
        assert_eq!(h.state().0.settings.ring_shortcuts, before);
    }
    let mut h = harness!("input_keyboard", egui::vec2(1093.0, 614.0), 1.0);
    let before = h.state().0.settings.keymap.clone();
    press!(h, "キーを選ぶ…");
    h.event(key_event(egui::Key::F13, false));
    h.run_steps(1);
    h.event(key_release_event(egui::Key::F13));
    h.run_steps(1);
    press!(h, "選ぶ");
    assert_eq!(
        h.state().0.state.inspected,
        Some(Chord::key(crate::keymap::KeyName::F13))
    );
    assert_eq!(h.state().0.settings.keymap, before);
    // The page behind the window is drawn before the window takes the click.
    h.run_steps(1);
    press!(
        h,
        &format!(
            "操作を開く: {}",
            row_owner::key_label(KeyAction::GridCopyPath)
        )
    );
    assert_eq!(h.state().0.state.tab, Tab::Operations);
    assert_eq!(
        h.state().0.state.selected,
        Some(Target::Key(KeyAction::GridCopyPath))
    );
}
#[test]
fn operation_screen_input_redraw_moves_explicit_none_and_refuses_collisions() {
    let from = vec![
        MouseGestureDirection::Left,
        MouseGestureDirection::Down,
        MouseGestureDirection::Right,
    ];
    let to = vec![
        MouseGestureDirection::Right,
        MouseGestureDirection::Down,
        MouseGestureDirection::Left,
    ];
    let mut h = harness!("input_gesture", egui::vec2(1093.0, 614.0), 1.0);
    {
        let f = &mut h.state_mut().0;
        let mut assignments = vec![
            change::Assignment {
                destination: change::Destination::Screen(Screen::Grid),
                input: change::Input::Gesture(from.clone()),
                choice: change::Choice::Action(RingActionId::Key(KeyAction::GridCopyPath)),
            },
            change::Assignment {
                destination: change::Destination::Screen(Screen::Image),
                input: change::Input::Gesture(from.clone()),
                choice: change::Choice::Action(RingActionId::ToggleDetachedViewer),
            },
            change::Assignment {
                destination: change::Destination::Screen(Screen::Video),
                input: change::Input::Gesture(from.clone()),
                choice: change::Choice::Action(RingActionId::Key(KeyAction::VideoPlayPause)),
            },
            change::Assignment {
                destination: change::Destination::EditCommon,
                input: change::Input::Gesture(from.clone()),
                choice: change::Choice::Action(super::tests::common_edit_action()),
            },
        ];
        assignments.extend(Screen::all().filter(|s| s.is_added()).map(|screen| {
            change::Assignment {
                destination: change::Destination::Screen(screen),
                input: change::Input::Gesture(from.clone()),
                choice: change::Choice::None,
            }
        }));
        f.settings.ring_shortcuts = change::calculate(
            &f.settings.ring_shortcuts,
            &change::Request::Assign(assignments),
            OPEN,
        )
        .unwrap()
        .settings;
        f.state.changed();
        f.state.input = model::Input::Gesture(from.clone());
        let mut g = input_windows::gesture(&f.settings, &f.state, GestureUse::Redraw(from.clone()));
        g.pattern = to.clone();
        f.state.small = SmallWindow::GestureDraw(g);
    }
    let destinations: Vec<_> = Screen::all()
        .map(change::Destination::Screen)
        .chain(std::iter::once(change::Destination::EditCommon))
        .collect();
    let saved: Vec<_> = destinations
        .iter()
        .map(|&d| {
            change::saved_value(
                &h.state().0.settings.ring_shortcuts,
                d,
                &change::Input::Gesture(from.clone()),
            )
        })
        .collect();
    h.run_steps(3);
    press!(h, "変更");
    assert_eq!(
        change::saved_value(
            &h.state().0.settings.ring_shortcuts,
            change::Destination::Screen(Screen::PageOverview),
            &change::Input::Gesture(to.clone())
        ),
        change::SavedValue::None
    );
    for (&destination, old) in destinations.iter().zip(&saved) {
        assert_eq!(
            &change::saved_value(
                &h.state().0.settings.ring_shortcuts,
                destination,
                &change::Input::Gesture(to.clone())
            ),
            old
        );
        assert_eq!(
            change::saved_value(
                &h.state().0.settings.ring_shortcuts,
                destination,
                &change::Input::Gesture(from.clone())
            ),
            change::SavedValue::Absent
        );
    }
    assert_eq!(h.state().0.state.input, model::Input::Gesture(to.clone()));
    let before = h.state().0.settings.ring_shortcuts.clone();
    let mut g = input_windows::gesture(
        &h.state().0.settings,
        &h.state().0.state,
        GestureUse::Redraw(to),
    );
    g.pattern = vec![MouseGestureDirection::Up];
    h.state_mut().0.state.small = SmallWindow::GestureDraw(g);
    h.run_steps(3);
    assert!(h.get_by_label("変更").accesskit_node().is_disabled());
    press!(h, "やめる");
    assert_eq!(h.state().0.settings.ring_shortcuts, before);
    let f = &h.state().0;
    let patterns = &f.state.cache.as_ref().unwrap().patterns;
    let model::Input::Gesture(current) = &f.state.input else {
        unreachable!()
    };
    let index = patterns.iter().position(|p| p == current).unwrap();
    let expected = change::calculate(
        &before,
        &change::Request::DeleteGesture(current.clone()),
        OPEN,
    )
    .unwrap()
    .settings;
    let after_patterns = change::gesture_patterns(&expected, OPEN);
    let next = after_patterns[index.min(after_patterns.len() - 1)].clone();
    press!(h, "削除…");
    press!(h, "削除");
    assert_eq!(h.state().0.settings.ring_shortcuts, expected);
    assert_eq!(h.state().0.state.input, model::Input::Gesture(next));
}

#[test]
fn operation_screen_input_assignment_sources_and_unavailable_notes_are_rendered() {
    let mut h = harness!("input_gesture", egui::vec2(1400.0, 900.0), 1.0);
    let pattern = vec![MouseGestureDirection::Up, MouseGestureDirection::Right];
    {
        let f = &mut h.state_mut().0;
        f.settings.ring_shortcuts = change::calculate(
            &f.settings.ring_shortcuts,
            &change::Request::Assign(vec![
                change::Assignment {
                    destination: change::Destination::Screen(Screen::Image),
                    input: change::Input::Gesture(pattern.clone()),
                    choice: change::Choice::Action(RingActionId::Key(KeyAction::FsZoomIn)),
                },
                change::Assignment {
                    destination: change::Destination::EditCommon,
                    input: change::Input::Gesture(pattern.clone()),
                    choice: change::Choice::Action(super::tests::common_edit_action()),
                },
                change::Assignment {
                    destination: change::Destination::Screen(Screen::Conceal),
                    input: change::Input::Gesture(pattern.clone()),
                    choice: change::Choice::None,
                },
            ]),
            OPEN,
        )
        .unwrap()
        .settings;
        f.state.input = model::Input::Gesture(pattern);
        f.state.changed();
    }
    h.run_steps(3);
    let values: Vec<_> = h
        .query_all_by_role(egui::accesskit::Role::Label)
        .filter_map(|n| n.accesskit_node().value())
        .collect();
    assert!(values.iter().any(|v| v.starts_with("画像と同じ (")));
    assert!(values.iter().any(|v| v.starts_with("共通と同じ (")));
    assert!(values.iter().any(|v| v == "なし"));
    let note = h
        .query_all_by_role(egui::accesskit::Role::Label)
        .find(|n| n.accesskit_node().value().as_deref() == Some("この画面では使えません"))
        .expect("inherited unavailable note");
    assert_eq!(
        note.accesskit_node().value().as_deref(),
        Some("この画面では使えません")
    );
    for label in [
        "変更: 一覧 / ↑→",
        "変更: ページ一覧 / ↑→",
        "変更: 編集画面で共通 / ↑→",
    ] {
        assert!(!h.get_by_label(label).accesskit_node().is_disabled());
    }
}

#[test]
fn operation_screen_input_current_candidate_and_number_order_stay_frozen() {
    let mut h = harness!("input_mouse", egui::vec2(1093.0, 614.0), 1.0);
    let mut d = action_pick::Draft::assignment(
        &h.state().0.settings,
        model::CandidateTarget::Screen(Screen::Grid),
        change::Input::Button(MouseButtonSlot::Back),
    );
    let current = d
        .rows
        .iter()
        .find(|r| r.current)
        .expect("default Back has an action");
    let current_name = format!("今の設定: {}", current.label);
    let old = d.rows.iter().map(|r| r.action.clone()).collect::<Vec<_>>();
    let row = d
        .rows
        .iter()
        .find(|r| r.reason.is_none() && r.owner == Some(KeyAction::GridCopyPath))
        .expect("copy path is selectable");
    let name = row.label.clone();
    d.search = name.clone();
    h.state_mut().0.state.small = SmallWindow::ActionPick(d);
    h.run_steps(3);
    press!(h, &format!("操作の候補: {name}"));
    if let SmallWindow::ActionPick(d) = &mut h.state_mut().0.state.small {
        d.search.clear();
    }
    h.run_steps(3);
    assert!(h.query_by_label(&current_name).is_some());
    let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
        panic!("picker")
    };
    assert_eq!(
        d.rows.iter().map(|r| r.action.clone()).collect::<Vec<_>>(),
        old
    );
    press!(h, &current_name);
    assert!(h.get_by_label("変更").accesskit_node().is_disabled());
    press!(h, "やめる");
}

#[test]
fn operation_screen_input_keyboard_reports_all_owners_and_full_actions() {
    let mut h = harness!("input_keyboard_overlap", egui::vec2(1093.0, 614.0), 1.0);
    for a in [KeyAction::GridCopyPath, KeyAction::GridMinimizeWindow] {
        assert!(
            h.query_by_label(&format!("操作を開く: {}", row_owner::key_label(a)))
                .is_some()
        );
    }
    let conflicts = h.state().0.state.cache.as_ref().unwrap().conflicts.clone();
    for a in [KeyAction::GridCopyPath, KeyAction::GridMinimizeWindow] {
        for notice in super::super::super::key_status::notices(&conflicts, a) {
            if notice.chord == h.state().0.state.inspected.unwrap() {
                let expected = format!(
                    "{} - {}",
                    controls::binding_conflict_kind_label(notice.kind),
                    notice.label
                );
                assert!(
                    h.query_all_by_role(egui::accesskit::Role::Label).any(|n| n
                        .accesskit_node()
                        .value()
                        .as_deref()
                        == Some(expected.as_str()))
                );
            }
        }
    }
    {
        let f = &mut h.state_mut().0;
        f.settings.keymap.set_override_chords(
            KeyAction::GridCopyPath,
            vec![
                Chord::key(crate::keymap::KeyName::F13),
                Chord::key(crate::keymap::KeyName::F14),
                Chord::key(crate::keymap::KeyName::F15),
            ],
        );
        f.state.inspected = Some(Chord::key(crate::keymap::KeyName::F24));
        f.state.changed();
    }
    h.run_steps(3);
    press!(h, "このキーに操作を追加…");
    if let SmallWindow::ActionPick(d) = &mut h.state_mut().0.state.small {
        d.search = row_owner::key_label(KeyAction::GridCopyPath).into();
    }
    h.run_steps(3);
    press!(h, "選べない操作と理由");
    let name = format!(
        "操作の候補: {}",
        controls::contextual_key_action_label(KeyAction::GridCopyPath)
    );
    assert!(h.get_by_label(&name).accesskit_node().is_disabled());
    let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
        panic!("picker")
    };
    assert_eq!(
        d.rows
            .iter()
            .find(|r| r.owner == Some(KeyAction::GridCopyPath))
            .unwrap()
            .reason
            .as_deref(),
        Some("3 つまでです。先に外してください")
    );
}

#[test]
fn operation_screen_input_all_new_window_footers_stay_inside_at_three_sizes() {
    for (size, scale) in [
        (egui::vec2(1400.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        for scene in [
            "input_pick_single",
            "input_pick_group",
            "input_key_add",
            "input_redraw",
            "input_delete",
            "input_reset",
            "input_right_drag",
        ] {
            let mut h = harness!(scene, size, scale);
            let window = h
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
                .unwrap();
            let accept = windows::accept_label(&h.state().0.state.small);
            let accept_rect = h.get_by_label(accept).rect();
            let cancel_rect = h.get_by_label("やめる").rect();
            assert!(h.ctx.content_rect().contains_rect(window));
            assert!(window.contains_rect(accept_rect));
            assert!(window.contains_rect(cancel_rect));
            assert!(!accept_rect.intersects(cancel_rect));
            assert!(
                h.get_by_label("保存して閉じる")
                    .accesskit_node()
                    .is_disabled()
            );
            h.run_steps(3);
            assert_eq!(
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
                    .unwrap(),
                window
            );
            assert_eq!(h.get_by_label(accept).rect(), accept_rect);
            assert_eq!(h.get_by_label("やめる").rect(), cancel_rect);
            press!(h, "やめる");
            assert_eq!(h.state().1, Outcome::None);
        }
    }
}

#[test]
fn operation_screen_input_delete_and_reset_confirmations_write_only_on_decision() {
    for reset in [false, true] {
        for cancel in [false, true] {
            let mut h = harness!("input_reset", egui::vec2(1093.0, 614.0), 1.0);
            // Start from the real input page and open through its header.
            h.state_mut().0.state.small = SmallWindow::None;
            h.run_steps(2);
            let before = h.state().0.settings.ring_shortcuts.clone();
            let request = if reset {
                change::Request::ResetInput(change::Input::Gesture(vec![MouseGestureDirection::Up]))
            } else {
                change::Request::DeleteGesture(vec![MouseGestureDirection::Up])
            };
            let expected = change::calculate(&before, &request, OPEN).unwrap().settings;
            press!(
                h,
                if reset {
                    "既定に戻す…"
                } else {
                    "削除…"
                }
            );
            assert!(matches!(h.state().0.state.small, SmallWindow::Confirm(_)));
            h.event(key_event(egui::Key::Enter, false));
            h.run_steps(1);
            assert_eq!(h.state().0.settings.ring_shortcuts, before);
            assert!(matches!(h.state().0.state.small, SmallWindow::Confirm(_)));
            h.event(key_release_event(egui::Key::Enter));
            h.run_steps(1);
            if cancel {
                h.event(key_event(egui::Key::Escape, false));
                h.run_steps(1);
                assert_eq!(h.state().0.settings.ring_shortcuts, before);
            } else {
                press!(h, if reset { "戻す" } else { "削除" });
                assert_eq!(h.state().0.settings.ring_shortcuts, expected);
                // A default shape is still listed after deletion, so keep it selected.
                assert_eq!(
                    h.state().0.state.input,
                    model::Input::Gesture(vec![MouseGestureDirection::Up])
                );
            }
            assert!(matches!(h.state().0.state.small, SmallWindow::None));
        }
    }
}

#[test]
fn operation_screen_input_right_drag_bulk_is_local_and_edit_ring_is_disabled() {
    for commit in [false, true] {
        let mut h = harness!("input_right_drag", egui::vec2(960.0, 540.0), 2.0);
        let before = h.state().0.settings.ring_shortcuts.clone();
        let keys = h.state().0.settings.keymap.clone();
        let footer = h.get_by_label("変更").rect();
        let window = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
            .unwrap();
        press!(h, "リングにする");
        assert_eq!(h.state().0.settings.ring_shortcuts, before);
        assert!(
            h.get_by_label("編集画面 / 右ドラッグ: リング")
                .accesskit_node()
                .is_disabled()
        );
        assert_eq!(h.get_by_label("変更").rect(), footer);
        assert_eq!(
            h.ctx
                .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
                .unwrap(),
            window
        );
        press!(h, if commit { "変更" } else { "やめる" });
        let mut expected = before;
        if commit {
            for &context in RightDragContext::all() {
                if context != RightDragContext::EditMode {
                    expected.set_right_drag_mode(context, RightDragMode::RingShortcut);
                }
            }
        }
        assert_eq!(h.state().0.settings.ring_shortcuts, expected);
        assert_eq!(h.state().0.settings.keymap, keys);
    }
}

#[test]
fn operation_screen_input_action_pick_number_changes_the_action_without_moving_the_window() {
    let mut h = harness!("input_mouse", egui::vec2(1093.0, 614.0), 1.0);
    let mut d = action_pick::Draft::assignment(
        &h.state().0.settings,
        model::CandidateTarget::Screen(Screen::Grid),
        change::Input::Button(MouseButtonSlot::Middle),
    );
    let row = d
        .rows
        .iter()
        .find(|r| r.owner == Some(KeyAction::ScriptSlot1) && r.reason.is_none())
        .expect("global scripts can be assigned from the grid");
    let first = row.action.clone();
    d.choice = Some(change::Choice::Action(first));
    h.state_mut().0.state.small = SmallWindow::ActionPick(d);
    h.run_steps(3);
    let window = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
        .unwrap();
    let footer = h.get_by_label("変更").rect();
    press!(h, "候補の番号");
    h.run_steps(3);
    let pos = h
        .query_all_by_label("候補の番号: 3")
        .find(|n| !n.accesskit_node().is_disabled())
        .expect("third number")
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(1);
    }
    let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
        panic!("picker")
    };
    let Some(change::Choice::Action(action)) = &d.choice else {
        panic!("choice")
    };
    assert_eq!(
        d.rows.iter().find(|r| r.action == *action).unwrap().owner,
        Some(KeyAction::ScriptSlot3)
    );
    assert_eq!(
        h.ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
            .unwrap(),
        window
    );
    assert_eq!(h.get_by_label("変更").rect(), footer);
    let chosen = action.clone();
    press!(h, "変更");
    assert_eq!(
        model::resolved(
            &h.state().0.settings.ring_shortcuts,
            Screen::Grid,
            &model::Input::Button(MouseButtonSlot::Middle),
            OPEN
        )
        .action,
        chosen
    );
}

#[test]
fn operation_screen_input_picker_list_uses_remaining_height_and_has_one_none() {
    for (size, scale, minimum) in [
        (egui::vec2(1400.0, 900.0), 1.0, 10),
        (egui::vec2(1093.0, 614.0), 1.0, 10),
        (egui::vec2(960.0, 540.0), 2.0, 5),
    ] {
        let h = harness!("input_pick_single", size, scale);
        let header = h.get_by_label("候補の一覧の見出し").rect();
        let bottom = h
            .query_all_by_role(egui::accesskit::Role::Label)
            .find(|n| n.accesskit_node().value().as_deref() == Some("操作を選んでください"))
            .expect("result prompt")
            .rect()
            .top();
        let rows: Vec<_> = h
            .query_all_by_role(egui::accesskit::Role::Button)
            .filter(|n| {
                n.accesskit_node().label().is_some_and(|name| {
                    name.starts_with("操作の候補:")
                        || name.starts_with("今の設定:")
                        || name == "なし"
                })
            })
            .map(|n| n.rect())
            .filter(|r| r.top() >= header.bottom() && r.bottom() <= bottom)
            .collect();
        assert!(rows.len() >= minimum, "{size:?}: {}", rows.len());
        assert_eq!(
            h.query_all_by_role(egui::accesskit::Role::Button)
                .filter(|n| {
                    !n.accesskit_node().is_disabled()
                        && n.accesskit_node().label().as_deref() == Some("なし")
                })
                .count(),
            1
        );
        for rect in rows {
            assert_eq!(rect.left(), header.left());
            assert_eq!(rect.width(), header.width());
        }
        let bars: Vec<_> = h
            .query_all_by_role(egui::accesskit::Role::ScrollBar)
            .filter(|n| !n.accesskit_node().is_disabled())
            .collect();
        assert!(
            bars.len() <= 1,
            "only the candidate list scrolls before selection"
        );
    }
}
#[test]
fn operation_screen_input_button_choices_fit_below_two_screen_rows() {
    for (size, scale) in [
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = harness!("button", size, scale);
        let mut a = add(
            &h.state().0.settings,
            &h.state().0.state,
            &Target::Key(KeyAction::ToggleDetachedViewerMode),
            route::AssignmentInput::MouseButton,
        );
        a.selected = Some(change::Input::Button(MouseButtonSlot::Middle));
        h.state_mut().0.state.small = SmallWindow::InputAdd(a);
        h.run_steps(3);
        let bottom = h.get_by_label("追加").rect().top();
        let rects: Vec<_> = [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ]
        .iter()
        .map(|b| {
            h.get_by_label(&format!("追加する入力: {}", b.label()))
                .rect()
        })
        .collect();
        assert!(
            rects
                .iter()
                .all(|r| r.bottom() < bottom && h.ctx.content_rect().contains_rect(*r))
        );
        assert!(rects.windows(2).all(|r| r[0].bottom() <= r[1].top()));
    }
}
#[test]
fn operation_screen_input_mode_summary_includes_four_contexts_and_grid_wins_ties() {
    use RightDragMode::{Disabled as D, MouseGesture as G, RingShortcut as R};
    for (values, expected) in [
        (
            [G, G, R, D],
            "ジェスチャ (動画・音声: リング、編集画面: 未使用)",
        ),
        (
            [D, G, G, D],
            "未使用 (画像・ページ一覧: ジェスチャ、動画・音声: ジェスチャ)",
        ),
        ([G, G, G, G], "ジェスチャ"),
        (
            [R, D, G, D],
            "未使用 (一覧: リング、動画・音声: ジェスチャ)",
        ),
    ] {
        let mut s = Settings::default();
        for (&context, mode) in RightDragContext::all().iter().zip(values) {
            s.ring_shortcuts.set_right_drag_mode(context, mode);
        }
        assert_eq!(input::mode_summary(&s.ring_shortcuts), expected);
    }
    let h = harness!("input_ring", egui::vec2(1093.0, 614.0), 1.0);
    assert!(h.query_all_by_role(egui::accesskit::Role::Label).any(|n| {
        n.accesskit_node().value().is_some_and(|v| {
            v.contains("（パッドでは使えます）") || v.contains("（動きの設定で変更可）")
        })
    }));
}
#[test]
fn operation_screen_input_redraw_and_confirmation_titles_name_the_shape() {
    for (scene, title) in [
        ("input_redraw", "ジェスチャ ↑ を描き直す"),
        ("input_delete", "ジェスチャ ↑ を削除しますか"),
        ("input_reset", "ジェスチャ ↑ を全部の画面で既定に戻しますか"),
    ] {
        let h = harness!(scene, egui::vec2(1093.0, 614.0), 1.0);
        assert!(
            h.query_all_by_role(egui::accesskit::Role::Label).any(|n| n
                .accesskit_node()
                .value()
                .as_deref()
                == Some(title))
        );
        if scene == "input_redraw" {
            let texts = h
                .query_all_by_role(egui::accesskit::Role::Label)
                .filter_map(|n| n.accesskit_node().value())
                .collect::<Vec<_>>()
                .join(" ");
            assert!(texts.contains("「一覧」「画像」「動画・音声」でもう使っています"));
        }
    }
}

#[test]
fn operation_screen_input_keyboard_columns_share_header_origins() {
    for (size, scale) in [
        (egui::vec2(1400.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let h = harness!("input_keyboard_overlap", size, scale);
        let heading = h
            .query_all_by_role(egui::accesskit::Role::Label)
            .find(|n| n.accesskit_node().value().as_deref() == Some("操作"))
            .expect("operation column")
            .rect();
        for a in [KeyAction::GridCopyPath, KeyAction::GridMinimizeWindow] {
            let link = h
                .get_by_label(&format!("操作を開く: {}", row_owner::key_label(a)))
                .rect();
            assert_eq!(link.left(), heading.left());
            assert!(h.ctx.content_rect().contains_rect(link));
        }
        let buttons: Vec<_> = [KeyAction::GridCopyPath, KeyAction::GridMinimizeWindow]
            .iter()
            .map(|&a| {
                h.get_by_label(&format!(
                    "{} から {} を外す",
                    row_owner::key_label(a),
                    Chord::key(crate::keymap::KeyName::F13).display_name()
                ))
                .rect()
            })
            .collect();
        assert_eq!(buttons[0].left(), buttons[1].left());
        assert!(!buttons[0].intersects(buttons[1]));
        assert!(
            buttons[1].top() - buttons[0].bottom() >= h.ctx.global_style().spacing.item_spacing.y
        );
    }
}

#[test]
fn operation_screen_input_names_are_complete_and_right_pane_keeps_its_width() {
    for (size, scale) in [
        (egui::vec2(1400.0, 900.0), 1.0),
        (egui::vec2(1093.0, 614.0), 1.0),
        (egui::vec2(960.0, 540.0), 2.0),
    ] {
        let mut h = harness!("input_mouse", size, scale);
        {
            let f = &mut h.state_mut().0;
            f.settings.ring_shortcuts = change::calculate(
                &f.settings.ring_shortcuts,
                &change::Request::Assign(
                    model::PRIMARY
                        .iter()
                        .map(|&screen| change::Assignment {
                            destination: change::Destination::Screen(screen),
                            input: change::Input::Button(MouseButtonSlot::Back),
                            choice: change::Choice::Action(RingActionId::GridHistoryBack),
                        })
                        .collect(),
                ),
                OPEN,
            )
            .unwrap()
            .settings;
            f.state.changed();
        }
        h.run_steps(3);
        let pane = h
            .query_all_by_role(egui::accesskit::Role::Label)
            .find(|n| n.accesskit_node().value().as_deref() == Some("画面"))
            .expect("screen heading")
            .rect();
        if scale == 1.0 {
            assert!(
                h.ctx.content_rect().right()
                    - 12.0
                    - pane.left()
                    - h.ctx.global_style().spacing.scroll.allocated_width()
                    >= 730.0
            );
        }
        for expected in ["ホイールクリック", "フォルダ履歴を戻る"] {
            let text = h
                .output()
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text)
                        if text.galley.job.text == expected && text.pos.x < pane.left() =>
                    {
                        Some(text)
                    }
                    _ => None,
                })
                .expect("complete selector text");
            assert!(!text.galley.elided, "{size:?}: {expected}");
            let glyphs = text.galley.rect.translate(text.pos.to_vec2());
            assert!(glyphs.right() < pane.left());
            assert!(h.ctx.content_rect().contains_rect(glyphs));
        }
    }
}
#[test]
fn operation_screen_input_unused_key_has_an_explanation_instead_of_empty_headers() {
    let mut h = harness!("input_keyboard_overlap", egui::vec2(1093.0, 614.0), 1.0);
    h.state_mut().0.state.inspected = Some(Chord::key(crate::keymap::KeyName::F24));
    h.run_steps(3);
    assert!(
        h.query_all_by_role(egui::accesskit::Role::Label).any(|n| n
            .accesskit_node()
            .value()
            .as_deref()
            == Some("このキーを使う操作はありません"))
    );
    assert!(
        !h.query_all_by_role(egui::accesskit::Role::Label).any(|n| n
            .accesskit_node()
            .value()
            .as_deref()
            == Some("重なり"))
    );
    assert!(h.query_all_by_label_contains(" を外す").next().is_none());
}

#[test]
fn operation_screen_input_script_priority_is_specific_to_the_selected_chord() {
    let mut h = harness!("input_keyboard", egui::vec2(1400.0, 900.0), 1.0);
    let f13 = Chord::key(crate::keymap::KeyName::F13);
    let f14 = Chord::key(crate::keymap::KeyName::F14);
    {
        let f = &mut h.state_mut().0;
        f.settings.keymap.overrides.clear();
        f.settings
            .keymap
            .set_override_chords(KeyAction::ScriptSlot1, vec![f13, f14]);
        f.settings
            .keymap
            .set_override_chords(KeyAction::GridScriptSlot2, vec![f13]);
        f.state.tab = Tab::Input;
        f.state.input = model::Input::Keyboard;
        f.state.inspected = Some(f13);
        f.state.changed();
    }
    h.run_steps(3);
    let message = format!(
        "一覧では『{}』が優先されます",
        controls::contextual_key_action_label(KeyAction::GridScriptSlot2)
    );
    assert!(
        h.query_all_by_role(egui::accesskit::Role::Label).any(|n| n
            .accesskit_node()
            .value()
            .as_deref()
            == Some(message.as_str()))
    );
    h.state_mut().0.state.inspected = Some(f14);
    h.run_steps(2);
    assert!(!h.query_all_by_role(egui::accesskit::Role::Label).any(|n| {
        n.accesskit_node()
            .value()
            .is_some_and(|text| text.contains("が優先されます"))
    }));
}
#[test]
fn operation_screen_rows_expose_full_descriptions_and_all_four_assignments() {
    let mut h = harness!("visual_detail", egui::vec2(1400.0, 900.0), 1.0);
    h.state_mut().0.state.filters.name = row_owner::key_label(KeyAction::GridCopyPath).into();
    h.run_steps(3);
    let label = format!(
        "操作を選ぶ: 一覧 / {}",
        row_owner::key_label(KeyAction::GridCopyPath)
    );
    let node = h.get_by_label(&label);
    let description = node.accesskit_node().description().unwrap();
    for text in [
        controls::key_action_detail_label(KeyAction::GridCopyPath),
        "キー:",
        "マウス:",
        "ジェスチャ:",
        "リング:",
    ] {
        assert!(description.contains(text), "{description}");
    }
}
