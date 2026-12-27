//! Regression contracts recovered from the retired-screen comparison.
use super::*;
fn text(
    h: &egui_kittest::Harness<'_, (snapshots::OperationScreenSnapshot, Outcome)>,
) -> Vec<String> {
    h.query_all_by_role(egui::accesskit::Role::Label)
        .filter_map(|n| n.accesskit_node().value())
        .collect()
}
fn press(
    h: &mut egui_kittest::Harness<'_, (snapshots::OperationScreenSnapshot, Outcome)>,
    label: &str,
) {
    let pos = h.get_by_label(label).rect().center();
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
    h.run_steps(3);
}
#[test]
fn operation_screen_candidate_vocabulary_and_trim_match_the_parent_search() {
    let detailed_action = *KeyAction::all()
        .iter()
        .find(|&&a| controls::key_action_detail_label(a).contains("元のページ表示に戻ります"))
        .unwrap();
    for key_use in [false, true] {
        let action = if key_use {
            detailed_action
        } else {
            KeyAction::GridCopyPath
        };
        let query = if key_use {
            "  元のページ表示に戻ります  ".to_owned()
        } else {
            format!("  {}  ", controls::key_action_detail_label(action))
        };
        let mut h = harness!("input_key_add", egui::vec2(1400.0, 900.0), 1.0);
        let d = if key_use {
            action_pick::Draft::key(
                &h.state().0.settings,
                Chord::key(crate::keymap::KeyName::F24),
            )
        } else {
            action_pick::Draft::assignment(
                &h.state().0.settings,
                model::CandidateTarget::Screen(Screen::Grid),
                change::Input::Gesture(vec![MouseGestureDirection::Up]),
            )
        };
        h.state_mut().0.state.small = SmallWindow::ActionPick(d);
        if let SmallWindow::ActionPick(d) = &mut h.state_mut().0.state.small {
            d.search = query;
        }
        h.run_steps(3);
        let row = if let SmallWindow::ActionPick(d) = &h.state().0.state.small {
            d.rows
                .iter()
                .find(|r| r.owner == Some(action))
                .unwrap()
                .label
                .clone()
        } else {
            panic!()
        };
        assert!(h.query_by_label(&format!("操作の候補: {row}")).is_some());
        if let SmallWindow::ActionPick(d) = &h.state().0.state.small {
            for row in &d.rows {
                if let Some(a) = row.owner {
                    for q in [
                        a.description(),
                        a.menu_search_alias(),
                        controls::key_action_context_label(a),
                    ] {
                        assert_eq!(
                            row.search.contains(&q.trim().to_lowercase()),
                            controls::command_matches_query(a, q),
                            "{a:?}/{q}"
                        );
                    }
                }
            }
        }
    }
    let mut h = harness!("detail", egui::vec2(1400.0, 900.0), 1.0);
    let row = h
        .state()
        .0
        .state
        .cache
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find(|r| matches!(r.target, Target::Ring { .. }))
        .unwrap();
    let label = format!("操作を選ぶ: {} / {}", row.place, row.label);
    let query = format!("  {}  ", row.label);
    h.state_mut().0.state.filters.name = query;
    h.run_steps(3);
    assert!(h.query_by_label(&label).is_some());
}
#[test]
fn operation_screen_family_description_keeps_conflict_and_assignment_details() {
    let mut h = harness!("family", egui::vec2(1400.0, 900.0), 1.0);
    h.state_mut().0.state.filters.category =
        KeyAction::GridScriptSlot1.assignment_category().into();
    h.run_steps(3);
    let descriptions: Vec<_> = h
        .query_all_by_role(egui::accesskit::Role::Button)
        .filter_map(|n| n.accesskit_node().description())
        .filter(|s| s.contains("スクリプト操作") && s.contains("重なりあり"))
        .collect();
    assert!(!descriptions.is_empty());
    for d in descriptions {
        for token in ["キー:", "マウス:", "ジェスチャ:", "リング:"] {
            assert!(d.contains(token));
        }
    }
}
#[test]
fn operation_screen_key_result_paints_conflicts_and_errors_in_warning_color() {
    for scene in ["key_overlap", "key_fixed"] {
        let h = harness!(scene, egui::vec2(1400.0, 900.0), 1.0);
        let bounds = h
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("operation_screen_small")))
            .unwrap();
        let warning = h.ctx.global_style().visuals.warn_fg_color;
        assert!(h.output().shapes.iter().any(|s|matches!(&s.shape,egui::epaint::Shape::Text(t)
            if bounds.contains(t.pos) && t.galley.job.sections.iter().any(|s|s.format.color==warning))));
    }
}
#[test]
fn operation_screen_held_input_reason_is_specific_and_painted_once() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    h.state_mut().0.state.selected = Some(Target::Key(KeyAction::FsZoomMode));
    h.run_steps(3);
    let expected = route::assigned_route(
        &RingActionId::Key(KeyAction::FsZoomMode),
        Screen::Image,
        route::AssignmentInput::MouseButton,
        OPEN,
    )
    .selectable
    .unwrap_err()
    .message();
    assert_eq!(text(&h).iter().filter(|s| **s == expected).count(), 1);
    assert!(
        !text(&h)
            .iter()
            .any(|s| s == "この入力には割り当てられません")
    );
}
#[test]
fn operation_screen_diagram_descriptions_follow_modifiers_and_empty_keys() {
    let mut h = harness!("key_before", egui::vec2(1400.0, 900.0), 1.0);
    let shared = Chord::key(crate::keymap::KeyName::F13);
    let single = Chord::key(crate::keymap::KeyName::F14);
    let empty = Chord::key(crate::keymap::KeyName::F24);
    h.state_mut()
        .0
        .settings
        .keymap
        .set_override_chords(KeyAction::GridCopyPath, vec![shared, single]);
    h.state_mut().0.state.changed();
    h.run_steps(3);
    let cached = h.state().0.state.cache.as_ref().unwrap();
    let owners = cached.key_owners.clone();
    let keymap = cached.keymap.clone();
    let expected: Vec<_> = KeyAction::all()
        .iter()
        .copied()
        .filter(|a| [KeyAction::GridCopyPath, KeyAction::GridMinimizeWindow].contains(a))
        .collect();
    assert_eq!(owners.get(&shared).unwrap(), &expected);
    assert_eq!(owners.get(&single).unwrap(), &[KeyAction::GridCopyPath]);
    assert!(!owners.contains_key(&empty));
    for (chord, actions) in [
        (shared, expected.as_slice()),
        (single, &[KeyAction::GridCopyPath][..]),
        (empty, &[][..]),
    ] {
        let mut lines = vec![chord.display_name()];
        if actions.is_empty() {
            lines.push("割り当てなし".into());
        } else {
            lines.extend(actions.iter().map(|&a| {
                format!(
                    "{} / {}",
                    controls::key_action_context_label(a),
                    row_owner::key_label(a)
                )
            }));
        }
        let expected = lines.join("\n");
        let name = chord.key_name().unwrap().display_name();
        assert_eq!(
            h.get_by_role_and_label(egui::accesskit::Role::Button, name)
                .accesskit_node()
                .description()
                .as_deref(),
            Some(expected.as_str())
        );
        let pos = h
            .get_by_role_and_label(egui::accesskit::Role::Button, name)
            .rect()
            .center();
        h.event(egui::Event::PointerMoved(pos));
        h.run_steps(40);
        assert!(text(&h).iter().any(|s| s == &expected));
        let cache = h.state().0.state.cache.as_ref().unwrap();
        assert!(std::sync::Arc::ptr_eq(&owners, &cache.key_owners));
        assert!(std::sync::Arc::ptr_eq(&keymap, &cache.keymap));
    }
    press(&mut h, "Ctrl");
    let name = crate::keymap::KeyName::F13.display_name();
    let d = h
        .get_by_role_and_label(egui::accesskit::Role::Button, name)
        .accesskit_node()
        .description()
        .unwrap();
    assert!(d.contains("Ctrl") && d.contains("割り当てなし"));
    let pos = h
        .get_by_role_and_label(egui::accesskit::Role::Button, name)
        .rect()
        .center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(40);
    assert!(text(&h).iter().any(|s| s == &d));
    let cache = h.state().0.state.cache.as_ref().unwrap();
    assert!(std::sync::Arc::ptr_eq(&owners, &cache.key_owners));
    assert!(std::sync::Arc::ptr_eq(&keymap, &cache.keymap));
    // An ordinary settings mutation invalidates the same cache, including its index.
    let added = Chord::new(true, false, false, crate::keymap::KeyName::F24);
    h.state_mut()
        .0
        .settings
        .keymap
        .set_override_chords(KeyAction::GridCopyPath, vec![shared, single, added]);
    h.state_mut().0.state.changed();
    h.run_steps(3);
    let cache = h.state().0.state.cache.as_ref().unwrap();
    assert!(!std::sync::Arc::ptr_eq(&owners, &cache.key_owners));
    assert!(!std::sync::Arc::ptr_eq(&keymap, &cache.keymap));
    assert_eq!(
        cache.key_owners.get(&added).unwrap(),
        &[KeyAction::GridCopyPath]
    );
    assert!(!owners.contains_key(&added));
    let d = h
        .get_by_role_and_label(
            egui::accesskit::Role::Button,
            crate::keymap::KeyName::F24.display_name(),
        )
        .accesskit_node()
        .description()
        .unwrap();
    assert!(
        d.contains(&added.display_name())
            && d.contains(&row_owner::key_label(KeyAction::GridCopyPath))
    );
}
#[test]
fn operation_screen_mixed_assignment_full_text_names_inactive_screens_and_reasons() {
    let mut h = harness!("visual_detail", egui::vec2(1400.0, 900.0), 1.0);
    let a = KeyAction::ToggleDetachedViewerMode;
    h.state_mut().0.state.filters.name = row_owner::key_label(a);
    h.run_steps(3);
    let row = h
        .state()
        .0
        .state
        .cache
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find(|r| r.target == Target::Key(a))
        .unwrap();
    let label = format!("操作を選ぶ: {} / {}", row.place, row.label);
    let d = h
        .get_by_label(&label)
        .accesskit_node()
        .description()
        .unwrap();
    let mut checked = 0;
    for g in row.gestures.iter().chain(&row.ring) {
        for &screen in &g.screens {
            if let Some(reason) = assignment::reason(&h.state().0.settings, screen, &g.input, true)
            {
                assert!(d.contains(&format!("{}: {reason}", screen.label())), "{d}");
                checked += 1;
            }
        }
    }
    assert!(checked > 0);
}
#[test]
fn operation_screen_raw_changed_keys_filter_restores_only_its_operation() {
    for invalid in [false, true] {
        let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
        let a = KeyAction::GridCopyPath;
        let s = &mut h.state_mut().0;
        s.settings
            .keymap
            .overrides
            .retain(|o| o.action != a.ini_name());
        s.settings
            .keymap
            .overrides
            .push(crate::keymap::KeyBindingOverride {
                action: a.ini_name().into(),
                chords: if invalid {
                    vec!["not-a-key".into()]
                } else {
                    vec![]
                },
            });
        s.state.changed();
        s.state.filters.assignment = AssignmentFilter::ChangedKeys;
        s.state.filters.name = row_owner::key_label(a);
        h.run_steps(3);
        press(
            &mut h,
            &format!("操作を選ぶ: 一覧 / {}", row_owner::key_label(a)),
        );
        let mut expected = h.state().0.settings.keymap.clone();
        expected.remove_override(a);
        press(&mut h, "キーを既定に戻す");
        assert_eq!(h.state().0.settings.keymap, expected);
    }
}
#[test]
fn operation_screen_grouped_aliases_mark_old_and_new_values_and_write_canonical_ids() {
    let mut grouped = 0;
    for (old, new) in [
        (
            RingActionId::ImageHome,
            RingActionId::Key(KeyAction::FsJumpFirst),
        ),
        (
            RingActionId::ImageEnd,
            RingActionId::Key(KeyAction::FsJumpLast),
        ),
        (
            RingActionId::ToggleDetachedViewer,
            RingActionId::Key(KeyAction::ToggleDetachedViewerMode),
        ),
        (
            RingActionId::ImageToggleMetadata,
            RingActionId::Key(KeyAction::FsToggleMetadata),
        ),
    ] {
        let mut h = harness!("input_pick_group", egui::vec2(1400.0, 900.0), 1.0);
        let input = change::Input::Button(MouseButtonSlot::Back);
        let assignments = model::PRIMARY
            .iter()
            .filter(|&&screen| {
                route::assigned_route(
                    &route::canonical(new.clone(), screen, input.kind()),
                    screen,
                    input.kind(),
                    OPEN,
                )
                .selectable
                .is_ok()
            })
            .map(|&screen| change::Assignment {
                destination: change::Destination::Screen(screen),
                input: input.clone(),
                choice: change::Choice::Action(new.clone()),
            })
            .collect();
        let assigned = change::calculate(
            &h.state().0.settings.ring_shortcuts,
            &change::Request::Assign(assignments),
            OPEN,
        )
        .unwrap()
        .settings;
        h.state_mut().0.settings.ring_shortcuts = assigned;
        // An action that only one screen accepts has no value shared by the group,
        // so its current mark belongs to that screen's own picker.
        let target = if model::common(
            &h.state().0.settings.ring_shortcuts,
            &model::Input::Button(MouseButtonSlot::Back),
            OPEN,
        )
        .is_some()
        {
            grouped += 1;
            model::CandidateTarget::Grouped
        } else {
            model::CandidateTarget::Screen(Screen::Image)
        };
        for spelling in [&old, &new] {
            h.state_mut()
                .0
                .settings
                .ring_shortcuts
                .mouse_buttons_image
                .back = if target == model::CandidateTarget::Grouped {
                spelling.clone()
            } else {
                // Loading settings always leaves this spelling for a single screen.
                route::canonical(spelling.clone(), Screen::Image, input.kind())
            };
            let d = action_pick::Draft::assignment(&h.state().0.settings, target, input.clone());
            assert_eq!(
                d.rows
                    .iter()
                    .filter(|r| r.action == old || r.action == new)
                    .count(),
                1
            );
            let label = d
                .rows
                .iter()
                .find(|r| r.current && (r.action == old || r.action == new))
                .unwrap()
                .label
                .clone();
            h.state_mut().0.state.small = SmallWindow::ActionPick(d);
            h.run_steps(3);
            assert!(h.query_by_label(&format!("今の設定: {label}")).is_some());
        }
        h.state_mut()
            .0
            .settings
            .ring_shortcuts
            .mouse_buttons_image
            .back = RingActionId::None;
        let mut d = action_pick::Draft::assignment(
            &h.state().0.settings,
            model::CandidateTarget::Grouped,
            input.clone(),
        );
        let chosen = d
            .rows
            .iter()
            .find(|r| r.action == new || r.action == old)
            .unwrap();
        let label = chosen.label.clone();
        let written = chosen.action.clone();
        d.search = label.clone();
        h.state_mut().0.state.small = SmallWindow::ActionPick(d);
        h.run_steps(3);
        press(&mut h, &format!("操作の候補: {label}"));
        press(&mut h, "変更");
        assert_eq!(
            h.state().0.settings.ring_shortcuts.mouse_buttons_image.back,
            route::canonical(written, Screen::Image, input.kind())
        );
        let d = action_pick::Draft::assignment(
            &h.state().0.settings,
            model::CandidateTarget::Grouped,
            input.clone(),
        );
        for a in [
            KeyAction::GridRotateCw,
            KeyAction::FsRotateCw,
            KeyAction::VideoRotateCw,
        ] {
            assert!(
                d.rows.iter().any(|r| r.owner == Some(a)),
                "rotation must retain its owner: {a:?}"
            );
        }
    }
    assert!(grouped > 0, "one alias must exercise the shared picker");
}
#[test]
fn operation_screen_direct_unavailable_saved_button_can_be_removed() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_buttons_video
        .back = RingActionId::CopyFiles;
    h.state_mut().0.state.changed();
    h.run_steps(3);
    let row = h
        .state()
        .0
        .state
        .cache
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find(|r| {
            r.mouse.iter().any(|g| {
                g.screens.contains(&Screen::Video)
                    && matches!(g.input, model::Input::Button(MouseButtonSlot::Back))
            })
        })
        .unwrap();
    let target = row.target.clone();
    h.state_mut().0.state.selected = Some(target);
    h.run_steps(3);
    let label = format!(
        "{}の割り当てを外す: {}",
        MouseButtonSlot::Back.label(),
        Screen::Video.label()
    );
    press(&mut h, &label);
    if matches!(h.state().0.state.small, SmallWindow::Confirm(_)) {
        press(&mut h, "外す");
    }
    assert_eq!(
        h.state().0.settings.ring_shortcuts.mouse_buttons_video.back,
        RingActionId::None
    );
}
#[test]
fn operation_screen_play_pause_default_and_manual_image_condition_survive_decision() {
    for include_image in [false, true] {
        let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
        let before_image = h
            .state()
            .0
            .settings
            .ring_shortcuts
            .mouse_buttons_image
            .back
            .clone();
        let target = Target::Key(KeyAction::VideoPlayPause);
        let a = add(
            &h.state().0.settings,
            &h.state().0.state,
            &target,
            route::AssignmentInput::MouseButton,
        );
        assert_eq!(a.screens, vec![Screen::Video]);
        h.state_mut().0.state.small = SmallWindow::InputAdd(a);
        h.run_steps(3);
        press(
            &mut h,
            &format!("追加する入力: {}", MouseButtonSlot::Back.label()),
        );
        if include_image {
            press(&mut h, "画像");
            assert!(
                text(&h)
                    .iter()
                    .any(|s| s.contains("アニメーション画像のとき"))
            );
        }
        press(&mut h, "追加");
        for screen in [Screen::Image, Screen::Video] {
            if screen == Screen::Image && !include_image {
                assert_eq!(
                    h.state().0.settings.ring_shortcuts.mouse_buttons_image.back,
                    before_image
                );
            } else {
                assert_eq!(
                    model::resolved(
                        &h.state().0.settings.ring_shortcuts,
                        screen,
                        &model::Input::Button(MouseButtonSlot::Back),
                        OPEN
                    )
                    .action,
                    route::canonical(
                        RingActionId::Key(KeyAction::VideoPlayPause),
                        screen,
                        route::AssignmentInput::MouseButton
                    )
                );
            }
        }
    }
}
#[test]
fn operation_screen_unchanged_frames_reuse_rows_conflicts_and_keymap() {
    let mut h = harness!("key_overlap", egui::vec2(1400.0, 900.0), 1.0);
    let c = h.state().0.state.cache.as_ref().unwrap();
    let owners = c.key_owners.clone();
    let (rows, conflicts, keymap) = (c.rows.clone(), c.conflicts.clone(), c.keymap.clone());
    for _ in 0..12 {
        h.run_steps(1);
        let c = h.state().0.state.cache.as_ref().unwrap();
        assert!(std::sync::Arc::ptr_eq(&owners, &c.key_owners));
        assert!(std::sync::Arc::ptr_eq(&rows, &c.rows));
        assert!(std::sync::Arc::ptr_eq(&conflicts, &c.conflicts));
        assert!(std::sync::Arc::ptr_eq(&keymap, &c.keymap));
    }
}

#[test]
fn operation_screen_plain_arrow_notice_keeps_ordinary_text_color() {
    let mut h = harness!("key_before", egui::vec2(1400.0, 900.0), 1.0);
    let shared = Chord::key(crate::keymap::KeyName::F14);
    for action in [KeyAction::FsRotateCw, KeyAction::FsRotateCcw] {
        h.state_mut()
            .0
            .settings
            .keymap
            .set_override_chords(action, vec![shared]);
    }
    h.state_mut().0.state.changed();
    let mut k = KeyPick::new(KeyAction::FsRotateCw);
    k.select("Right".into());
    h.state_mut().0.state.small = SmallWindow::KeyPick(k);
    h.run_steps(3);
    let message = if let SmallWindow::KeyPick(k) = &h.state().0.state.small {
        let p = k.preview.as_ref().unwrap();
        // The operation's F14 overlap must not colour this unrelated arrow key.
        assert!(!p.notices.is_empty() && p.overlap.is_none());
        p.slot_message.as_ref().unwrap().clone()
    } else {
        panic!()
    };
    let visuals = h.ctx.global_style().visuals.clone();
    let painted: Vec<_> = h
        .output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::epaint::Shape::Text(t) if t.galley.job.text == message => Some(t.clone()),
            _ => None,
        })
        .collect();
    assert!(!painted.is_empty());
    for t in painted {
        // A plain label leaves its section colour open and paints the fallback.
        for section in &t.galley.job.sections {
            let color = t.override_text_color.unwrap_or(
                if section.format.color == egui::Color32::PLACEHOLDER {
                    t.fallback_color
                } else {
                    section.format.color
                },
            );
            assert_eq!(color, visuals.text_color());
            assert_ne!(color, visuals.warn_fg_color);
        }
    }
}

#[test]
fn operation_screen_review_inherited_owner_and_cross_remove_follow_the_saved_source() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    h.state_mut().0.settings.ring_shortcuts.screens.clear();
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_buttons_image
        .middle = RingActionId::ImageRotateRight;
    h.state_mut().0.state.changed();
    h.run_steps(3);
    let target = Target::Key(KeyAction::FsRotateCw);
    let cache = h.state().0.state.cache.as_ref().unwrap();
    let group = cache
        .rows
        .iter()
        .find(|r| r.target == target)
        .unwrap()
        .mouse
        .iter()
        .find(|g| matches!(g.input, model::Input::Button(MouseButtonSlot::Middle)))
        .unwrap()
        .clone();
    assert!(group.screens.contains(&Screen::Erase));
    assert!(!cache.rows.iter().any(|r| {
        r.target != target
            && r.mouse
                .iter()
                .any(|g| g.input == group.input && g.screens.contains(&Screen::Erase))
    }));
    let rows = assignment::rows(&h.state().0.settings, vec![group]);
    let row = rows
        .iter()
        .find(|r| r.destinations == [change::Destination::Screen(Screen::Image)])
        .unwrap();
    let affected = row.screens.clone();
    let name = format!(
        "{}の割り当てを外す: {}",
        row.input.label(),
        assignment::screens(row)
    );
    h.state_mut().0.state.selected = Some(target);
    h.run_steps(3);
    press(&mut h, &name);
    for screen in affected {
        assert_eq!(
            model::resolved(
                &h.state().0.settings.ring_shortcuts,
                screen,
                &model::Input::Button(MouseButtonSlot::Middle),
                OPEN
            )
            .action,
            RingActionId::None
        );
    }
}
#[test]
fn operation_screen_review_common_names_and_unavailable_saved_values_remain_removable() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    let pattern = vec![MouseGestureDirection::Up, MouseGestureDirection::Right];
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_gestures_edit
        .bindings = vec![crate::ring_shortcut::MouseGestureBinding {
        pattern: pattern.clone(),
        action: RingActionId::ImageSlideshow,
    }];
    h.state_mut().0.state.changed();
    h.run_steps(3);
    let groups = h
        .state()
        .0
        .state
        .cache
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .flat_map(|r| &r.gestures)
        .filter(|g| matches!(&g.input, model::Input::Gesture(p) if *p == pattern))
        .cloned()
        .collect();
    let rows = assignment::rows(&h.state().0.settings, groups);
    assert!(
        rows.iter()
            .any(|r| r.destinations == [change::Destination::EditCommon])
    );
    assert_eq!(
        assignment::common_reason(
            &h.state().0.settings,
            &model::Input::Gesture(pattern.clone()),
            true
        )
        .as_deref(),
        Some("この画面では使えません")
    );
    let row = assignment::Row {
        input: model::Input::Gesture(pattern.clone()),
        screens: vec![Screen::Erase],
        destinations: vec![change::Destination::EditCommon],
    };
    assert_eq!(assignment::screens(&row), "編集画面で共通 (消しゴム)");
    let candidates = action_pick::Draft::assignment(
        &h.state().0.settings,
        model::CandidateTarget::EditCommon,
        change::Input::Gesture(vec![MouseGestureDirection::Up]),
    );
    let candidate = candidates
        .rows
        .iter()
        .find(|r| r.action == RingActionId::ImageSlideshow)
        .expect("unavailable common action remains explainable");
    assert!(candidate.reason.is_some());
    let cached = h.state().0.state.cache.as_ref().unwrap();
    let owner = cached
        .rows
        .iter()
        .find(|r| {
            r.gestures.iter().any(|g| {
                g.screens.contains(&Screen::Erase)
                    && matches!(&g.input, model::Input::Gesture(p) if *p == pattern)
            })
        })
        .unwrap()
        .clone();
    let row = assignment::rows(&h.state().0.settings, owner.gestures.clone())
        .into_iter()
        .find(|r| r.destinations == [change::Destination::EditCommon])
        .unwrap();
    let name = format!(
        "{}の割り当てを外す: {}",
        row.input.label(),
        assignment::screens(&row)
    );
    h.state_mut().0.state.selected = Some(owner.target);
    h.run_steps(3);
    assert!(
        text(&h)
            .iter()
            .any(|s| s.contains("この画面では使えません"))
    );
    press(&mut h, &name);
    assert!(
        h.state()
            .0
            .settings
            .ring_shortcuts
            .mouse_gestures_edit
            .bindings
            .iter()
            .all(|r| r.pattern != pattern)
    );
}
#[test]
fn operation_screen_review_filtered_choices_cannot_commit_on_the_search_frame() {
    for choice in [
        change::Choice::None,
        change::Choice::Inherit,
        change::Choice::Action(RingActionId::ToggleDetachedViewer),
    ] {
        let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
        let mut d = action_pick::Draft::assignment(
            &h.state().0.settings,
            model::CandidateTarget::Screen(Screen::PageOverview),
            change::Input::Button(MouseButtonSlot::Middle),
        );
        d.choice = Some(choice);
        d.search = "no matching operation 1319".into();
        h.state_mut().0.state.small = SmallWindow::ActionPick(d);
        let before = h.state().0.settings.ring_shortcuts.clone();
        h.event(key_event(egui::Key::Enter, false));
        h.run_steps(1);
        assert_eq!(h.state().0.settings.ring_shortcuts, before);
        let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
            panic!("filtered choice must not close")
        };
        assert!(d.choice.is_none() && d.key.is_none());
    }
}
#[test]
fn operation_screen_review_duplicate_keys_remove_without_revalidating_the_remainder() {
    let mut settings = crate::keymap::KeymapSettings::default();
    let own = KeyAction::GridScriptSlot1;
    let peer = KeyAction::ScriptSlot1;
    let a = Chord::key(crate::keymap::KeyName::F13);
    let b = Chord::key(crate::keymap::KeyName::F14);
    settings.set_override_chords(peer, vec![a, a, b]);
    let raw = settings.clone();
    assert_eq!(
        Keymap::for_assignment_preview(&settings).effective_chords(peer),
        vec![a, b]
    );
    for (remove, keep) in [(a, b), (b, a)] {
        let after = change::remove_key(&settings, peer, remove);
        assert_eq!(
            Keymap::for_assignment_preview(&after).effective_chords(peer),
            vec![keep]
        );
    }
    let after = change::add_key(&settings, own, &b.display_name(), true).unwrap();
    assert_eq!(
        Keymap::for_assignment_preview(&after).effective_chords(peer),
        vec![a]
    );
    assert_eq!(settings, raw);
}
#[test]
fn operation_screen_review_restore_gesture_order_is_not_a_dirty_assignment() {
    let mut s = Settings::default();
    OperationCustomizeBundle::defaults().apply_to(&mut s);
    let state = State::new(&s);
    let old = s.ring_shortcuts.clone();
    let p = vec![MouseGestureDirection::Up];
    s.ring_shortcuts = change::calculate(
        &s.ring_shortcuts,
        &change::Request::DeleteGesture(p.clone()),
        OPEN,
    )
    .unwrap()
    .settings;
    s.ring_shortcuts = change::calculate(
        &s.ring_shortcuts,
        &change::Request::ResetInput(change::Input::Gesture(p)),
        OPEN,
    )
    .unwrap()
    .settings;
    assert!(change::assignments_equal(&old, &s.ring_shortcuts));
    assert!(!state.dirty(&s));
    assert!(!settings_page::reset(&s, false).changed);
}
#[test]
fn operation_screen_review_saved_conditions_and_inactive_filter_have_separate_meanings() {
    let mut s = Settings::default();
    s.ring_shortcuts.mouse_buttons_image.middle = RingActionId::Key(KeyAction::VideoPlayPause);
    let input = model::Input::Button(MouseButtonSlot::Middle);
    assert_eq!(
        assignment::annotation(&s, Screen::Image, &input, true).as_deref(),
        Some("アニメーション画像のとき")
    );
    assert!(assignment::reason(&s, Screen::Image, &input, true).is_none());
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    h.state_mut().0.settings = s.clone();
    h.state_mut().0.state.changed();
    h.state_mut().0.state.tab = Tab::Input;
    h.state_mut().0.state.input = input.clone();
    h.run_steps(3);
    assert!(text(&h).iter().any(|s| s == "アニメーション画像のとき"));
    let resolved = model::resolved(&s.ring_shortcuts, Screen::Image, &input, OPEN);
    h.state_mut().0.state.selected = Some(row_owner::resolved_target(
        &resolved,
        Screen::Image,
        input.kind(),
    ));
    h.state_mut().0.state.tab = Tab::Operations;
    h.run_steps(3);
    assert!(
        text(&h)
            .iter()
            .any(|s| s.contains("アニメーション画像のとき"))
    );
    let direction = RingDirection::Down;
    s.gamepad_enabled = false;
    s.ring_shortcuts.set_right_drag_mode(
        RightDragContext::ImageFullscreen,
        RightDragMode::MouseGesture,
    );
    let rows = super::super::super::catalog::build(&s, OPEN);
    let target = rows
        .iter()
        .find(|r| {
            r.ring.iter().any(|g| {
                g.input == model::Input::Ring(direction) && g.screens.contains(&Screen::Image)
            })
        })
        .unwrap()
        .target
        .clone();
    assert!(rows.iter().find(|r| r.target == target).unwrap().inactive);
    s.ring_shortcuts.set_right_drag_mode(
        RightDragContext::ImageFullscreen,
        RightDragMode::RingShortcut,
    );
    assert!(assignment::reason(&s, Screen::Image, &model::Input::Ring(direction), true).is_none());
}
#[test]
fn operation_screen_review_redraw_names_the_shape_once_and_preserves_none_rows() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    let from = vec![MouseGestureDirection::Up];
    let to = vec![
        MouseGestureDirection::Right,
        MouseGestureDirection::Down,
        MouseGestureDirection::Right,
    ];
    let mut g = input_windows::gesture(
        &h.state().0.settings,
        &h.state().0.state,
        GestureUse::Redraw(from.clone()),
    );
    g.pattern = to.clone();
    h.state_mut().0.state.small = SmallWindow::GestureDraw(g);
    h.run_steps(3);
    let expected = format!(
        "{} を → {} に変えます",
        format_mouse_gesture_pattern(&from),
        format_mouse_gesture_pattern(&to)
    );
    assert_eq!(text(&h).iter().filter(|t| **t == expected).count(), 1);
    let before = h.state().0.settings.ring_shortcuts.clone();
    press(&mut h, "変更");
    for screen in model::PRIMARY {
        assert_eq!(
            model::resolved(&before, *screen, &model::Input::Gesture(from.clone()), OPEN).action,
            model::resolved(
                &h.state().0.settings.ring_shortcuts,
                *screen,
                &model::Input::Gesture(to.clone()),
                OPEN
            )
            .action
        );
    }
}
#[test]
fn operation_screen_review_summary_sees_extra_and_common_destinations() {
    let mut s = Settings::default();
    let p = vec![
        MouseGestureDirection::Right,
        MouseGestureDirection::Up,
        MouseGestureDirection::Right,
    ];
    s.ring_shortcuts.mouse_gestures_edit.bindings =
        vec![crate::ring_shortcut::MouseGestureBinding {
            pattern: p.clone(),
            action: RingActionId::ImageRotateRight,
        }];
    let name = model::Input::Gesture(p.clone()).label();
    assert_eq!(
        input::summaries(&s, &[p.clone()]).get(&name).unwrap(),
        "画面ごと"
    );
    let request = change::Request::Assign(vec![change::Assignment {
        destination: change::Destination::Screen(Screen::PageOverview),
        input: change::Input::Gesture(p.clone()),
        choice: change::Choice::None,
    }]);
    s.ring_shortcuts = change::calculate(&s.ring_shortcuts, &request, OPEN)
        .unwrap()
        .settings;
    assert_eq!(input::summaries(&s, &[p]).get(&name).unwrap(), "画面ごと");
}

#[test]
fn operation_screen_review_conditions_group_only_matching_destinations_and_annotations() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    let action = RingActionId::Key(KeyAction::VideoPlayPause);
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_buttons_image
        .middle = action.clone();
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_buttons_video
        .middle = action;
    h.state_mut().0.state.selected = Some(Target::Key(KeyAction::VideoPlayPause));
    h.state_mut().0.state.changed();
    h.run_steps(3);
    let cached = h.state().0.state.cache.as_ref().unwrap();
    let operation = cached
        .rows
        .iter()
        .find(|r| r.target == Target::Key(KeyAction::VideoPlayPause))
        .unwrap();
    let groups = operation
        .mouse
        .iter()
        .filter(|g| g.input == model::Input::Button(MouseButtonSlot::Middle))
        .cloned()
        .collect();
    let rows = assignment::rows(&h.state().0.settings, groups);
    assert_eq!(rows.len(), 2);
    let image = rows
        .iter()
        .find(|r| {
            r.destinations
                .contains(&change::Destination::Screen(Screen::Image))
        })
        .unwrap();
    let video = rows
        .iter()
        .find(|r| {
            r.destinations
                .contains(&change::Destination::Screen(Screen::Video))
        })
        .unwrap();
    assert!(!image.screens.contains(&Screen::Video));
    assert!(!video.screens.contains(&Screen::Image));
    assert_eq!(
        rows.iter()
            .filter(|r| r
                .destinations
                .contains(&change::Destination::Screen(Screen::Image)))
            .count(),
        1
    );
    let painted = text(&h);
    let image_name = assignment::screens(image);
    let video_name = assignment::screens(video);
    assert!(
        painted
            .iter()
            .any(|s| s == &format!("{image_name} アニメーション画像のとき"))
    );
    assert!(painted.iter().any(|s| s == &video_name));
    assert!(
        !painted
            .iter()
            .any(|s| s.contains(&video_name) && s.contains("アニメーション画像のとき"))
    );
}

#[test]
fn operation_screen_recheck_native_families_keep_third_number_and_commit_for_each_input() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    let chord = Chord::key(crate::keymap::KeyName::F24);
    let mut checked = [0; 4];
    let mut used_enter = false;
    for kind in 0..4 {
        let screens: Vec<_> = if kind == 3 {
            vec![Screen::Grid]
        } else {
            Screen::all().collect()
        };
        for screen in screens {
            for family in crate::keymap::OPERATION_FAMILIES {
                let input = match kind {
                    0 => change::Input::Button(MouseButtonSlot::Middle),
                    1 => change::Input::Gesture(vec![
                        MouseGestureDirection::Right,
                        MouseGestureDirection::Down,
                        MouseGestureDirection::Right,
                    ]),
                    _ => change::Input::Ring(RingDirection::Down),
                };
                let mut d = if kind == 3 {
                    action_pick::Draft::key(&h.state().0.settings, chord)
                } else {
                    action_pick::Draft::assignment(
                        &h.state().0.settings,
                        model::CandidateTarget::Screen(screen),
                        input.clone(),
                    )
                };
                let Some(first) = d
                    .rows
                    .iter()
                    .find(|r| r.owner == Some(family.actions[0]) && r.reason.is_none())
                else {
                    continue;
                };
                let Some(third) = d
                    .rows
                    .iter()
                    .find(|r| r.owner == Some(family.actions[2]) && r.reason.is_none())
                else {
                    continue;
                };
                let third_action = third.action.clone();
                d.choice = Some(change::Choice::Action(first.action.clone()));
                // A key candidate's label also carries its screen, which is not one search term.
                d.search = row_owner::key_label(family.actions[0]);
                h.state_mut().0.state.small = SmallWindow::ActionPick(d);
                h.run_steps(3);
                assert!(
                    h.query_by_label("候補の番号").is_some(),
                    "{kind} {screen:?} {}",
                    family.title
                );
                press(&mut h, "候補の番号");
                press(&mut h, "候補の番号: 3");
                h.run_steps(2);
                let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
                    panic!("picker")
                };
                assert!(matches!(&d.choice, Some(change::Choice::Action(a)) if *a == third_action));
                let enter = !used_enter;
                if enter {
                    h.event(key_event(egui::Key::Enter, false));
                    h.run_steps(1);
                    h.event(key_release_event(egui::Key::Enter));
                    h.run_steps(1);
                    used_enter = true;
                } else {
                    press(&mut h, if kind == 3 { "追加" } else { "変更" });
                }
                assert!(matches!(h.state().0.state.small, SmallWindow::None));
                if kind == 3 {
                    assert!(
                        Keymap::for_assignment_preview(&h.state().0.settings.keymap)
                            .effective_chords(family.actions[2])
                            .contains(&chord)
                    );
                } else {
                    assert_eq!(
                        model::resolved(
                            &h.state().0.settings.ring_shortcuts,
                            screen,
                            &input::as_model(&input),
                            OPEN
                        )
                        .action,
                        route::canonical(third_action, screen, input.kind())
                    );
                }
                checked[kind] += 1;
            }
        }
    }
    assert!(checked.iter().all(|n| *n > 0));
    let mut d = action_pick::Draft::key(&h.state().0.settings, chord);
    d.choice = Some(change::Choice::Action(RingActionId::Key(
        KeyAction::ScriptSlot3,
    )));
    d.search = "no matching candidate 1319".into();
    h.state_mut().0.state.small = SmallWindow::ActionPick(d);
    h.run_steps(2);
    let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
        panic!("picker")
    };
    assert!(d.choice.is_none());
}
#[test]
fn operation_screen_recheck_mixed_image_inheritance_uses_exact_edit_names() {
    for action in [
        RingActionId::GridHistoryBack,
        RingActionId::ImageRotateRight,
    ] {
        for own in [
            None,
            Some(Screen::Erase),
            Screen::all().find(|s| s.is_edit() && *s != Screen::Erase),
        ] {
            let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
            h.state_mut()
                .0
                .settings
                .ring_shortcuts
                .mouse_buttons_image
                .middle = action.clone();
            if let Some(screen) = own {
                h.state_mut().0.settings.ring_shortcuts = change::calculate(
                    &h.state().0.settings.ring_shortcuts,
                    &change::Request::Assign(vec![change::Assignment {
                        destination: change::Destination::Screen(screen),
                        input: change::Input::Button(MouseButtonSlot::Middle),
                        choice: change::Choice::Action(action.clone()),
                    }]),
                    OPEN,
                )
                .unwrap()
                .settings;
            }
            h.state_mut().0.state.changed();
            h.run_steps(2);
            let input = model::Input::Button(MouseButtonSlot::Middle);
            let resolved = model::resolved(
                &h.state().0.settings.ring_shortcuts,
                Screen::Image,
                &input,
                OPEN,
            );
            let target = row_owner::resolved_target(&resolved, Screen::Image, input.kind());
            let operation = h
                .state()
                .0
                .state
                .cache
                .as_ref()
                .unwrap()
                .rows
                .iter()
                .find(|r| r.target == target)
                .unwrap();
            let rows = assignment::rows(&h.state().0.settings, operation.mouse.clone());
            let row = rows
                .iter()
                .find(|r| {
                    r.input == input
                        && r.destinations
                            .contains(&change::Destination::Screen(Screen::Image))
                })
                .unwrap();
            let name = assignment::screens(row);
            assert_eq!(
                name.contains("編集画面 (画像と同じ)"),
                own.is_none(),
                "{action:?} {own:?}: {name}"
            );
            if let Some(own) = own {
                assert_eq!(
                    row.screens.contains(&own),
                    action == RingActionId::GridHistoryBack
                );
                let parts: Vec<_> = name.split('、').collect();
                if action == RingActionId::GridHistoryBack {
                    assert!(parts.contains(&own.label()));
                }
                for screen in Screen::all().filter(|s| s.is_edit() && *s != own) {
                    let expected = format!("{} (画像と同じ)", screen.label());
                    assert!(
                        parts.contains(&expected.as_str()),
                        "{action:?} {own:?}: {name}"
                    );
                }
            }
            let request = change::Request::Assign(
                row.destinations
                    .iter()
                    .map(|&destination| change::Assignment {
                        destination,
                        input: change::Input::Button(MouseButtonSlot::Middle),
                        choice: change::Choice::None,
                    })
                    .collect(),
            );
            let screens = row.screens.clone();
            h.state_mut().0.state.small = SmallWindow::Confirm(Confirm::Remove(request));
            h.run_steps(2);
            let painted = text(&h).join(" ");
            for screen in screens {
                assert!(
                    painted.contains(screen.label())
                        || (screen.is_edit()
                            && own.is_none()
                            && painted.contains("編集画面 (画像と同じ)"))
                );
            }
        }
    }
}

#[test]
fn operation_screen_recheck_shadowed_common_is_visible_inactive_and_removable() {
    for (common, own) in [
        (RingActionId::ImageRotateRight, false),
        (RingActionId::ImageRotateRight, true),
        (RingActionId::ImageSlideshow, true),
    ] {
        let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
        let pattern = vec![MouseGestureDirection::Up];
        let input = change::Input::Gesture(pattern.clone());
        h.state_mut()
            .0
            .settings
            .ring_shortcuts
            .mouse_gestures_edit
            .bindings = vec![MouseGestureBinding {
            pattern: pattern.clone(),
            action: common.clone(),
        }];
        let assignments = Screen::all()
            .filter(|s| s.is_edit())
            .map(|screen| change::Assignment {
                destination: change::Destination::Screen(screen),
                input: input.clone(),
                choice: if own {
                    change::Choice::Action(RingActionId::ImageRotateRight)
                } else {
                    change::Choice::None
                },
            })
            .collect();
        h.state_mut().0.settings.ring_shortcuts = change::calculate(
            &h.state().0.settings.ring_shortcuts,
            &change::Request::Assign(assignments),
            OPEN,
        )
        .unwrap()
        .settings;
        h.state_mut().0.state.changed();
        h.run_steps(2);
        let target = row_owner::resolved_target(
            &route::ResolvedAssignment {
                action: common.clone(),
                source: route::AssignmentSource::EditCommon,
            },
            Screen::Erase,
            input.kind(),
        );
        let row = h
            .state()
            .0
            .state
            .cache
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .find(|r| r.target == target)
            .unwrap();
        assert!(row.inactive);
        let rows = assignment::rows(&h.state().0.settings, row.gestures.clone());
        assert!(
            rows.iter()
                .any(|r| r.destinations == [change::Destination::EditCommon])
        );
        if own && common == RingActionId::ImageRotateRight {
            assert!(
                rows.iter()
                    .any(|r| r.destinations != [change::Destination::EditCommon]
                        && r.input == input::as_model(&input))
            );
        }
        h.state_mut().0.state.selected = Some(target);
        h.state_mut().0.state.filters.assignment = AssignmentFilter::Inactive;
        h.run_steps(2);
        let reason = if common == RingActionId::ImageSlideshow {
            "この画面では使えません"
        } else {
            "各画面の設定が優先"
        };
        assert!(text(&h).iter().any(|s| s.contains(reason)));
        press(
            &mut h,
            &format!(
                "{}の割り当てを外す: 編集画面で共通",
                input::as_model(&input).label()
            ),
        );
        assert_eq!(
            change::saved_value(
                &h.state().0.settings.ring_shortcuts,
                change::Destination::EditCommon,
                &input
            ),
            change::SavedValue::Absent
        );
        for screen in Screen::all().filter(|s| s.is_edit()) {
            assert_ne!(
                change::saved_value(
                    &h.state().0.settings.ring_shortcuts,
                    change::Destination::Screen(screen),
                    &input
                ),
                change::SavedValue::Absent
            );
        }
    }
}
#[test]
fn operation_screen_recheck_screen_filter_includes_inherited_mouse_assignments() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_buttons_image
        .middle = RingActionId::ImageRotateRight;
    h.state_mut().0.state.changed();
    h.state_mut().0.state.filters.screen = Some(Screen::Erase);
    h.state_mut().0.state.filters.assignment = AssignmentFilter::Mouse;
    h.run_steps(2);
    let row = h
        .state()
        .0
        .state
        .cache
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find(|r| r.target == Target::Key(KeyAction::FsRotateCw))
        .unwrap();
    let name = format!("操作を選ぶ: {} / {}", row.place, row.label);
    assert!(h.query_by_label(&name).is_some());
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_buttons_image
        .middle = RingActionId::None;
    h.state_mut().0.state.changed();
    h.run_steps(2);
    assert!(h.query_by_label(&name).is_none());
}

#[test]
fn operation_screen_recheck_current_number_never_represents_a_different_selection() {
    for filter in [false, true] {
        let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
        h.state_mut()
            .0
            .settings
            .ring_shortcuts
            .mouse_buttons_grid
            .middle = RingActionId::ScriptSlot20;
        let mut d = action_pick::Draft::assignment(
            &h.state().0.settings,
            model::CandidateTarget::Screen(Screen::Grid),
            change::Input::Button(MouseButtonSlot::Middle),
        );
        let first = d
            .rows
            .iter()
            .find(|r| r.owner == Some(KeyAction::ScriptSlot1))
            .unwrap();
        let name = format!("操作の候補: {}", first.label);
        d.category = first.category.into();
        d.choice = Some(change::Choice::Action(first.action.clone()));
        let current = d.rows.iter().find(|r| r.current).unwrap().label.clone();
        h.state_mut().0.state.small = SmallWindow::ActionPick(d);
        h.state_mut().0.state.changed();
        h.run_steps(2);
        press(&mut h, "候補の番号");
        press(&mut h, "候補の番号: 3");
        h.run_steps(2);
        assert_eq!(
            h.get_by_label(&name).accesskit_node().toggled(),
            Some(egui::accesskit::Toggled::True)
        );
        assert_ne!(
            h.get_by_label(&format!("今の設定: {current}"))
                .accesskit_node()
                .toggled(),
            Some(egui::accesskit::Toggled::True)
        );
        if filter {
            let before = h.state().0.settings.ring_shortcuts.clone();
            let SmallWindow::ActionPick(d) = &mut h.state_mut().0.state.small else {
                panic!("picker")
            };
            d.search = current;
            h.run_steps(2);
            let SmallWindow::ActionPick(d) = &h.state().0.state.small else {
                panic!("picker")
            };
            assert!(d.choice.is_none() && d.key.is_none());
            assert!(h.get_by_label("変更").accesskit_node().is_disabled());
            h.event(key_event(egui::Key::Enter, false));
            h.run_steps(1);
            assert_eq!(h.state().0.settings.ring_shortcuts, before);
        } else {
            press(&mut h, "変更");
            assert_eq!(
                h.state()
                    .0
                    .settings
                    .ring_shortcuts
                    .mouse_buttons_grid
                    .middle,
                RingActionId::ScriptSlot3
            );
        }
    }
}
#[test]
fn operation_screen_recheck_modifier_releases_preserve_the_chord_until_a_new_press() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    let mut k = KeyPick::new(KeyAction::GridMinimizeWindow);
    k.purpose = KeyPurpose::Inspect;
    h.state_mut().0.state.small = SmallWindow::KeyPick(k);
    let mods = egui::Modifiers {
        ctrl: true,
        shift: true,
        ..Default::default()
    };
    h.event(egui::Event::ModifiersChanged(mods));
    h.run_steps(1);
    h.event(egui::Event::Key {
        key: egui::Key::F5,
        physical_key: Some(egui::Key::F5),
        pressed: true,
        repeat: false,
        modifiers: mods,
    });
    h.run_steps(1);
    h.event(egui::Event::Key {
        key: egui::Key::F5,
        physical_key: Some(egui::Key::F5),
        pressed: false,
        repeat: false,
        modifiers: mods,
    });
    h.run_steps(1);
    for modifiers in [egui::Modifiers::CTRL, egui::Modifiers::NONE] {
        h.event(egui::Event::ModifiersChanged(modifiers));
        h.run_steps(1);
        h.run_steps(2);
        let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
            panic!("inspect")
        };
        assert_eq!(
            k.key_text(),
            Chord::new(true, true, false, crate::keymap::KeyName::F5).display_name()
        );
    }
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::CTRL));
    h.run_steps(1);
    h.run_steps(1);
    let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
        panic!("inspect")
    };
    assert_eq!(k.key_text(), "Ctrl");
}
#[cfg(windows)]
#[test]
fn operation_screen_recheck_windows_capture_uses_first_nonrepeat_edge_and_native_order() {
    let _guard = crate::key_input::lock_test_input();
    let edge = |virtual_key, repeat, ctrl, shift| crate::key_input::KeyEdge {
        operation_id: crate::key_input::KeyOperationId::unassigned(),
        source_hwnd: 1,
        source_viewport: egui::ViewportId::ROOT,
        virtual_key,
        scan_code: 0,
        extended: false,
        pressed: true,
        repeat,
        ctrl,
        shift,
        alt: false,
    };
    for (edges, expected) in [
        (
            vec![
                edge(0x7D, false, false, false),
                edge(0x0D, false, false, false),
            ],
            Some(Chord::key(crate::keymap::KeyName::F14)),
        ),
        (
            vec![
                edge(0x7D, false, false, false),
                edge(0x7D, true, false, false),
            ],
            Some(Chord::key(crate::keymap::KeyName::F14)),
        ),
        (vec![edge(0x0D, false, false, false)], None),
        (
            vec![
                edge(0x2E, false, false, true),
                edge(0x0D, false, false, false),
            ],
            Some(Chord::new(
                false,
                true,
                false,
                crate::keymap::KeyName::Delete,
            )),
        ),
        (
            vec![edge(0x0D, false, true, false)],
            Some(Chord::new(
                true,
                false,
                false,
                crate::keymap::KeyName::Enter,
            )),
        ),
    ] {
        let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
        let mut k = KeyPick::new(KeyAction::GridMinimizeWindow);
        k.purpose = KeyPurpose::Inspect;
        k.select(Chord::key(crate::keymap::KeyName::F13).display_name());
        h.state_mut().0.state.small = SmallWindow::KeyPick(k);
        crate::key_input::set_test_frame_for_viewport(h.ctx.viewport_id(), edges);
        h.run_steps(1);
        crate::key_input::clear_test_frame();
        if let Some(expected) = expected {
            let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
                panic!("capture must not decide")
            };
            assert_eq!(k.key_text(), expected.display_name());
        } else {
            assert!(matches!(h.state().0.state.small, SmallWindow::None));
        }
    }
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    let mut k = KeyPick::new(KeyAction::GridMinimizeWindow);
    k.purpose = KeyPurpose::Inspect;
    h.state_mut().0.state.small = SmallWindow::KeyPick(k);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::CTRL));
    h.run_steps(1);
    crate::key_input::set_test_frame_for_viewport(
        h.ctx.viewport_id(),
        vec![crate::key_input::KeyEdge {
            extended: true,
            ..edge(0x11, false, true, false)
        }],
    );
    h.run_steps(1);
    crate::key_input::clear_test_frame();
    h.run_steps(2);
    let SmallWindow::KeyPick(k) = &h.state().0.state.small else {
        panic!("inspect")
    };
    assert_eq!(
        k.key_text(),
        crate::keymap::ModKind::RightCtrl.settings_name()
    );
    crate::key_input::clear_test_frame();
    let mut k = KeyPick::new(KeyAction::GridMinimizeWindow);
    k.purpose = KeyPurpose::Inspect;
    k.select(Chord::key(crate::keymap::KeyName::F13).display_name());
    h.state_mut().0.state.small = SmallWindow::KeyPick(k);
    crate::key_input::set_test_frame_for_viewport(h.ctx.viewport_id(), Vec::new());
    h.event(key_event(egui::Key::Enter, false));
    h.run_steps(1);
    crate::key_input::clear_test_frame();
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
    h.run_steps(2);
    assert!(matches!(h.state().0.state.small, SmallWindow::None));
}

#[test]
fn operation_screen_recheck_shadowed_common_description_names_the_source_and_reason() {
    let mut h = harness!("empty", egui::vec2(1400.0, 900.0), 1.0);
    let pattern = vec![MouseGestureDirection::Up];
    h.state_mut()
        .0
        .settings
        .ring_shortcuts
        .mouse_gestures_edit
        .bindings = vec![MouseGestureBinding {
        pattern: pattern.clone(),
        action: RingActionId::ImageRotateRight,
    }];
    let assignments = Screen::all()
        .filter(|s| s.is_edit())
        .map(|screen| change::Assignment {
            destination: change::Destination::Screen(screen),
            input: change::Input::Gesture(pattern.clone()),
            choice: change::Choice::None,
        })
        .collect();
    h.state_mut().0.settings.ring_shortcuts = change::calculate(
        &h.state().0.settings.ring_shortcuts,
        &change::Request::Assign(assignments),
        OPEN,
    )
    .unwrap()
    .settings;
    h.state_mut().0.state.changed();
    h.run_steps(2);
    let row = h
        .state()
        .0
        .state
        .cache
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .find(|r| r.gestures.iter().any(|g| g.screens.is_empty()))
        .unwrap();
    let name = format!("操作を選ぶ: {} / {}", row.place, row.label);
    let filter = row.label.clone();
    h.state_mut().0.state.filters.name = filter;
    h.state_mut().0.state.filters.assignment = AssignmentFilter::Inactive;
    h.run_steps(2);
    let description = h
        .get_by_label(&name)
        .accesskit_node()
        .description()
        .unwrap();
    assert!(description.contains("編集画面で共通: どの編集画面も個別の設定を使っています"));
    assert!(!description.contains("↑ ()"));
    let pos = h.get_by_label(&name).rect().center();
    h.event(egui::Event::PointerMoved(pos));
    h.run_steps(40);
    assert!(text(&h).iter().any(|s| s.contains(&description)));
}

#[test]
fn operation_screen_recheck_inspect_and_assign_prompts_name_their_purpose() {
    for inspect in [false, true] {
        let mut h = harness!("key_before", egui::vec2(1400.0, 900.0), 1.0);
        let SmallWindow::KeyPick(k) = &mut h.state_mut().0.state.small else {
            panic!("picker")
        };
        if inspect {
            k.purpose = KeyPurpose::Inspect;
        }
        h.run_steps(2);
        let expected = if inspect {
            "調べたいキーを押すか、下の図から選びます"
        } else {
            "追加したいキーを押すか、下の図から選びます"
        };
        assert!(text(&h).iter().any(|s| s == expected));
        press(&mut h, "文字で入力");
        assert!(
            h.query_by_label(if inspect {
                "調べるキー"
            } else {
                "追加するキー"
            })
            .is_some()
        );
        assert!(
            h.query_by_label(if inspect {
                "追加するキー"
            } else {
                "調べるキー"
            })
            .is_none()
        );
    }
}
