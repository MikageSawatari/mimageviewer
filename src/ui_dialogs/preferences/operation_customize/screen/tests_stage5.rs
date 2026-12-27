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
