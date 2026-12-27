use super::*;
use crate::keymap::KeyName;
use MouseGestureDirection as D;
const OPEN: &[Screen] = route::NEW_ASSIGNMENT_SCREENS;
fn one(destination: Destination, input: &Input, choice: Choice) -> Request {
    Request::Assign(vec![Assignment {
        destination,
        input: input.clone(),
        choice,
    }])
}
fn without_target(
    mut settings: RingShortcutSettings,
    destination: Destination,
    input: &Input,
) -> RingShortcutSettings {
    put(&mut settings, destination, input, SavedValue::Absent);
    settings
}
fn selectable_pair(destination: Destination, input: &Input) -> (RingActionId, RingActionId) {
    let screen = match destination {
        Destination::Screen(s) => s,
        Destination::EditCommon => Screen::Image,
    };
    let mut actions = Vec::new();
    for key in KeyAction::all() {
        let action = route::canonical(RingActionId::Key(*key), screen, input.kind());
        let allowed = match destination {
            Destination::Screen(s) => route::assigned_route(&action, s, input.kind(), OPEN)
                .selectable
                .is_ok(),
            Destination::EditCommon => route::edit_common_action(action.clone()).is_ok(),
        };
        if allowed && action != RingActionId::None && !actions.contains(&action) {
            actions.push(action);
        }
        if actions.len() == 2 {
            break;
        }
    }
    assert_eq!(actions.len(), 2, "{destination:?}/{input:?}");
    (actions[0].clone(), actions[1].clone())
}
#[test]
fn redesign_1319_change_table_covers_every_destination_input_and_inheritance() {
    for destination in destinations(OPEN) {
        for input in [
            Input::Button(MouseButtonSlot::Middle),
            Input::Button(MouseButtonSlot::Back),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Up, D::Right]),
        ] {
            if destination == Destination::EditCommon && !matches!(input, Input::Gesture(_)) {
                continue;
            }
            if matches!(destination,Destination::Screen(s) if s.is_edit())
                && matches!(input, Input::Ring(_))
            {
                continue;
            }
            let (a, b) = selectable_pair(destination, &input);
            for has_source in [false, true] {
                let mut settings = RingShortcutSettings::default();
                let source = if matches!(destination,Destination::Screen(s) if s.is_edit())
                    && matches!(input, Input::Gesture(_))
                {
                    Destination::EditCommon
                } else {
                    Destination::Screen(Screen::Image)
                };
                put(
                    &mut settings,
                    source,
                    &input,
                    if has_source {
                        SavedValue::Action(RingActionId::MinimizeWindow)
                    } else {
                        SavedValue::None
                    },
                );
                put(
                    &mut settings,
                    destination,
                    &input,
                    SavedValue::Action(b.clone()),
                );
                for choice in [Choice::Action(a.clone()), Choice::None, Choice::Inherit] {
                    let before = settings.clone();
                    let result =
                        calculate(&settings, &one(destination, &input, choice.clone()), OPEN);
                    assert_eq!(settings, before);
                    if matches!(choice, Choice::Inherit)
                        && !matches!(destination,Destination::Screen(s) if s.is_added())
                    {
                        assert_eq!(result.unwrap_err(), ChangeError::InvalidDestination);
                        continue;
                    }
                    let result = result.unwrap();
                    // Check every byte outside the one saved destination/input.
                    assert_eq!(
                        without_target(result.settings.clone(), destination, &input),
                        without_target(before.clone(), destination, &input),
                        "{destination:?}/{input:?}/{choice:?}/{has_source}"
                    );
                    let expected = match &choice {
                        Choice::Action(a) => SavedValue::Action(a.clone()),
                        Choice::Inherit => SavedValue::Absent,
                        Choice::None => match destination {
                            Destination::Screen(s) if s.is_added() => {
                                // Back/forward never inherit, even when Image owns an action.
                                let has_inherited = has_source
                                    && !matches!(input, Input::Button(MouseButtonSlot::Back));
                                if has_inherited {
                                    SavedValue::None
                                } else {
                                    SavedValue::Absent
                                }
                            }
                            _ if matches!(input, Input::Gesture(_)) => SavedValue::Absent,
                            _ => SavedValue::None,
                        },
                    };
                    assert_eq!(
                        saved_value(&result.settings, destination, &input),
                        expected,
                        "{destination:?}/{input:?}/{has_source}"
                    );
                    if matches!(choice, Choice::None) {
                        if let Destination::Screen(s) = destination {
                            assert_eq!(
                                route::resolve(&result.settings, s, input.slot(), OPEN).action,
                                RingActionId::None,
                                "cross must not revive fallback: {destination:?}/{input:?}"
                            );
                        }
                    }
                    assert!(
                        result
                            .saved
                            .iter()
                            .all(|c| c.destination == destination && c.input == input)
                    );
                }
                // Reset all screens is a single calculation, including EditCommon.
                let reset =
                    calculate(&settings, &Request::ResetInput(input.clone()), OPEN).unwrap();
                for d in destinations(OPEN) {
                    if d == Destination::EditCommon && !matches!(input, Input::Gesture(_)) {
                        continue;
                    }
                    let expected = if matches!(d,Destination::Screen(s) if s.is_added()) {
                        SavedValue::Absent
                    } else {
                        saved_value(&RingShortcutSettings::default(), d, &input)
                    };
                    assert_eq!(saved_value(&reset.settings, d, &input), expected);
                }
            }
        }
    }
}
#[test]
fn redesign_1319_saved_identity_distinguishes_inheritance_but_preserves_old_aliases() {
    let destination = Destination::Screen(Screen::Image);
    let input = Input::Button(MouseButtonSlot::Back);
    let mut settings = RingShortcutSettings::default();
    settings.mouse_buttons_image.back = RingActionId::ImageHome;
    let result = calculate(
        &settings,
        &one(
            destination,
            &input,
            Choice::Action(RingActionId::Key(KeyAction::FsJumpFirst)),
        ),
        OPEN,
    )
    .unwrap();
    assert!(result.saved.is_empty());
    assert_eq!(result.settings, settings);
    assert!(!saved_values_equal(
        &SavedValue::Absent,
        &SavedValue::None,
        Destination::Screen(Screen::Crop),
        &input
    ));
    let input = Input::Gesture(vec![D::Up, D::Right]);
    let action = KeyAction::all()
        .iter()
        .map(|k| route::canonical(RingActionId::Key(*k), Screen::PageOverview, input.kind()))
        .find(|a| {
            route::assigned_route(a, Screen::PageOverview, input.kind(), OPEN)
                .selectable
                .is_ok()
                && route::assigned_route(a, Screen::Image, input.kind(), OPEN)
                    .selectable
                    .is_ok()
        })
        .expect("shared image/page operation");
    put(
        &mut settings,
        Destination::Screen(Screen::Image),
        &input,
        SavedValue::Action(action.clone()),
    );
    let result = calculate(
        &settings,
        &one(
            Destination::Screen(Screen::PageOverview),
            &input,
            Choice::Action(action),
        ),
        OPEN,
    )
    .unwrap();
    assert_eq!(result.saved.len(), 1); // Same action, but now independently saved.
}
#[test]
fn redesign_1319_gesture_redraw_delete_and_occupied_none_are_atomic_and_ordered() {
    let from = vec![D::Right, D::Down];
    let to = vec![D::Up, D::Left];
    let mut settings = RingShortcutSettings::default();
    for d in destinations(OPEN) {
        replace_gesture(
            &mut settings,
            d,
            &from,
            Some(MouseGestureBinding::new(
                from.clone(),
                RingActionId::CopyFiles,
            )),
        );
    }
    replace_gesture(
        &mut settings,
        Destination::Screen(Screen::Crop),
        &to,
        Some(MouseGestureBinding::new(to.clone(), RingActionId::None)),
    );
    assert_eq!(
        calculate(
            &settings,
            &Request::Redraw {
                from: from.clone(),
                to: to.clone()
            },
            OPEN
        )
        .unwrap_err(),
        ChangeError::Occupied(vec![Destination::Screen(Screen::Crop)])
    );
    let before = settings.clone();
    replace_gesture(&mut settings, Destination::Screen(Screen::Crop), &to, None);
    for screen in [Screen::PageOverview, Screen::Erase] {
        replace_gesture(
            &mut settings,
            Destination::Screen(screen),
            &from,
            Some(MouseGestureBinding::new(from.clone(), RingActionId::None)),
        );
    }
    let result = calculate(
        &settings,
        &Request::Redraw {
            from: from.clone(),
            to: to.clone(),
        },
        OPEN,
    )
    .unwrap();
    for d in destinations(OPEN) {
        let old = gesture_rows(&settings, d);
        let new = gesture_rows(&result.settings, d);
        assert_eq!(old.len(), new.len());
        for (a, b) in old.iter().zip(new) {
            assert_eq!(a.action, b.action);
            assert_eq!(
                b.pattern,
                if a.pattern == from {
                    to.clone()
                } else {
                    a.pattern.clone()
                }
            );
        }
    }
    let deleted = calculate(&before, &Request::DeleteGesture(to.clone()), OPEN).unwrap();
    assert_eq!(
        saved_value(
            &deleted.settings,
            Destination::Screen(Screen::Crop),
            &Input::Gesture(to)
        ),
        SavedValue::Absent
    );
    assert!(
        deleted
            .saved
            .iter()
            .all(|c| c.destination == Destination::Screen(Screen::Crop))
    );
}
#[test]
fn redesign_1319_group_changes_report_inherited_effects_and_leave_other_inputs_untouched() {
    let settings = RingShortcutSettings::default();
    let input = Input::Gesture(vec![D::Up, D::Right]);
    let request = Request::Assign(
        model::PRIMARY
            .iter()
            .map(|&s| Assignment {
                destination: Destination::Screen(s),
                input: input.clone(),
                choice: Choice::Action(RingActionId::MinimizeWindow),
            })
            .collect(),
    );
    let result = calculate(&settings, &request, OPEN).unwrap();
    assert_eq!(result.saved.len(), 3);
    assert!(
        result
            .screens
            .iter()
            .any(|s| s.screen == Screen::PageOverview && s.inherited)
    );
    for d in destinations(OPEN) {
        let other = Input::Gesture(vec![D::Down]);
        assert_eq!(
            saved_value(&settings, d, &other),
            saved_value(&result.settings, d, &other)
        );
    }
    let failed = Request::Assign(vec![
        Assignment {
            destination: Destination::Screen(Screen::Grid),
            input: input.clone(),
            choice: Choice::None,
        },
        Assignment {
            destination: Destination::Screen(Screen::Erase),
            input: Input::Ring(RingDirection::Up),
            choice: Choice::Action(RingActionId::CopyFiles),
        },
    ]);
    assert!(calculate(&settings, &failed, OPEN).is_err());
    assert_eq!(settings, RingShortcutSettings::default());
}
#[test]
fn redesign_1319_left_patterns_union_defaults_and_all_saved_destinations_in_fixed_order() {
    let mut settings = RingShortcutSettings::default();
    settings.mouse_gestures_grid.bindings.clear();
    settings
        .screens
        .entry(Screen::Crop.name().into())
        .or_default()
        .gestures
        .push(MouseGestureBinding::new(
            vec![D::Left, D::Up],
            RingActionId::None,
        ));
    settings
        .mouse_gestures_edit
        .bindings
        .push(MouseGestureBinding::new(
            vec![D::Right, D::Down],
            RingActionId::CopyFiles,
        ));
    let patterns = gesture_patterns(&settings, OPEN);
    assert_eq!(
        &patterns[..4],
        &[vec![D::Up], vec![D::Down], vec![D::Left], vec![D::Right]]
    );
    assert!(patterns.contains(&vec![D::Left, D::Up]));
    assert!(patterns.contains(&vec![D::Right, D::Down]));
    assert!(
        patterns
            .windows(2)
            .all(|w| compare_mouse_gesture_patterns(&w[0], &w[1]).is_lt())
    );
}
#[test]
fn redesign_1319_key_add_remove_and_peer_removal_are_atomic_and_use_exact_owners() {
    let own = KeyAction::GridScriptSlot1;
    let peer = KeyAction::ScriptSlot1;
    let chord = Chord::key(KeyName::F13);
    let mut settings = KeymapSettings::default();
    settings.set_override_chords(own, vec![]);
    settings.set_override_chords(peer, vec![chord, Chord::key(KeyName::F14)]);
    let text = chord.display_name();
    let addition = key_addition(&settings, own, &text).unwrap();
    assert_eq!(addition.peers, vec![peer]);
    let before = settings.clone();
    let kept = add_key(&settings, own, &text, false).unwrap();
    assert_eq!(
        Keymap::from_settings(&kept).effective_chords(peer),
        vec![chord, Chord::key(KeyName::F14)]
    );
    let removed = add_key(&settings, own, &text, true).unwrap();
    let keys = Keymap::from_settings(&removed);
    assert_eq!(keys.effective_chords(own), vec![chord]);
    assert_eq!(keys.effective_chords(peer), vec![Chord::key(KeyName::F14)]);
    assert_eq!(settings, before);
    let removed = remove_key(&removed, own, chord);
    assert!(
        Keymap::from_settings(&removed)
            .effective_chords(own)
            .is_empty()
    );
    let mut full = settings.clone();
    full.set_override_chords(
        own,
        vec![
            Chord::key(KeyName::F16),
            Chord::key(KeyName::F17),
            Chord::key(KeyName::F18),
        ],
    );
    assert_eq!(
        add_key(&full, own, &text, true).unwrap_err(),
        KeyError::Full
    );
    assert_eq!(
        Keymap::from_settings(&full).effective_chords(peer),
        vec![chord, Chord::key(KeyName::F14)]
    );
    assert!(add_key(&settings, KeyAction::FsZoomMode, "Ctrl+F13", false).is_err());
    assert!(add_key(&settings, KeyAction::GridScriptSlot1, "not-a-key", true).is_err());
}
#[test]
fn redesign_1319_key_duplicate_peer_removal_preserves_other_keys() {
    // Duplicate saved keys are one effective chord; removing a peer preserves the rest.
    let own = KeyAction::GridScriptSlot1;
    let peer = KeyAction::ScriptSlot1;
    let mut settings = KeymapSettings::default();
    settings.set_override_chords(
        peer,
        [KeyName::F13, KeyName::F14, KeyName::F14]
            .into_iter()
            .map(Chord::key)
            .collect(),
    );
    let before = settings.clone();
    let after = add_key(
        &settings,
        own,
        &Chord::key(KeyName::F13).display_name(),
        true,
    )
    .unwrap();
    assert_eq!(
        Keymap::for_assignment_preview(&after).effective_chords(peer),
        vec![Chord::key(KeyName::F14)]
    );
    assert_eq!(
        Keymap::for_assignment_preview(&after).effective_chords(own),
        vec![Chord::key(KeyName::F13)]
    );
    assert_eq!(settings, before);
}

#[test]
fn redesign_1319_key_policies_invalid_saved_text_and_modifier_cross_use_the_existing_writer() {
    let own = KeyAction::GridScriptSlot1;
    let mut settings = KeymapSettings::default();
    settings.overrides.push(crate::keymap::KeyBindingOverride {
        action: own.ini_name().into(),
        chords: vec!["not-a-key".into(), Chord::key(KeyName::F16).settings_name()],
    });
    let before = settings.clone();
    let added = add_key(
        &settings,
        own,
        &Chord::key(KeyName::F13).display_name(),
        false,
    )
    .unwrap();
    assert_eq!(settings, before);
    assert_eq!(
        Keymap::from_settings(&added).effective_chords(own),
        vec![Chord::key(KeyName::F16), Chord::key(KeyName::F13)]
    );
    assert!(
        added
            .overrides
            .iter()
            .filter(|r| r.action == own.ini_name())
            .all(|r| !r.chords.iter().any(|t| t == "not-a-key"))
    );
    let held = KeyAction::FsNavigatorHold;
    let ctrl = crate::keymap::parse_chord_for_action(held, "Ctrl")
        .unwrap()
        .unwrap();
    let shift = crate::keymap::parse_chord_for_action(held, "Shift")
        .unwrap()
        .unwrap();
    settings.set_override_chords(held, vec![ctrl, shift]);
    let removed = remove_key(&settings, held, ctrl);
    assert_eq!(
        Keymap::from_settings(&removed).effective_chords(held),
        vec![shift]
    );
    assert_eq!(
        Keymap::from_settings(&removed).effective_chords(own),
        Keymap::from_settings(&settings).effective_chords(own)
    );
    for action in [
        KeyAction::FsScrubZoomHold,
        KeyAction::EraseScrubZoomHold,
        KeyAction::ConcealScrubZoomHold,
        KeyAction::CropScrubZoomHold,
        KeyAction::TextScrubZoomHold,
        KeyAction::LaScrubZoomHold,
    ] {
        let result = add_key(&KeymapSettings::default(), action, "Ctrl+Space", false).unwrap();
        let expected = crate::keymap::parse_chord_for_action(action, "Ctrl+Space")
            .unwrap()
            .unwrap();
        assert!(
            Keymap::from_settings(&result)
                .effective_chords(action)
                .contains(&expected)
        );
    }
    let defaults = KeymapSettings::default();
    let chord = Keymap::from_settings(&defaults).effective_chords(KeyAction::GridCopyFiles)[0];
    assert_eq!(
        add_key(
            &defaults,
            KeyAction::GridCopyFiles,
            &chord.display_name(),
            false
        )
        .unwrap(),
        defaults,
        "a no-op must not add an override"
    );
}
#[test]
fn redesign_1319_reserved_keys_are_warnings_and_partial_owners_are_not_removed() {
    let settings = KeymapSettings::default();
    let action = KeyAction::GridScriptSlot1;
    let result = add_key(&settings, action, "Shift+Left", true).unwrap();
    assert!(
        Keymap::from_settings(&result)
            .binding_conflicts()
            .iter()
            .any(|c| c.reserved_kind.is_some()
                && (c.action == action || c.other_action == Some(action)))
    );
    let mut settings = KeymapSettings::default();
    let chord = crate::keymap::parse_chord_for_action(KeyAction::FsScrubZoomHold, "Ctrl+Space")
        .unwrap()
        .unwrap();
    settings.set_override_chords(KeyAction::FsScrubZoomHold, vec![chord]);
    // A modifier-only overlapping owner does not own the Ctrl+Space chord.
    let modifier = crate::keymap::parse_chord_for_action(KeyAction::FsNavigatorHold, "Ctrl")
        .unwrap()
        .unwrap();
    settings.set_override_chords(KeyAction::FsNavigatorHold, vec![modifier]);
    let addition = key_addition(&settings, KeyAction::FsPageNScrollNext, "Ctrl+Space").unwrap();
    assert!(!addition.peers.contains(&KeyAction::FsNavigatorHold));
    let result = add_key(&settings, KeyAction::FsPageNScrollNext, "Ctrl+Space", true).unwrap();
    assert_eq!(
        Keymap::from_settings(&result).effective_chords(KeyAction::FsNavigatorHold),
        vec![modifier]
    );
}

#[test]
fn redesign_1319_reset_action_keys_restores_only_the_named_action_and_removes_raw_overrides() {
    let mut settings = KeymapSettings::default();
    settings.overrides.push(crate::keymap::KeyBindingOverride {
        action: KeyAction::GridCopyPath.ini_name().into(),
        chords: vec!["not-a-key".into()],
    });
    settings.set_override_chords(KeyAction::GridScriptSlot1, vec![Chord::key(KeyName::F24)]);
    let before = settings.clone();
    let result = reset_action_keys(&settings, KeyAction::GridCopyPath).unwrap();
    assert_eq!(settings, before);
    assert!(
        result
            .override_chord_labels(KeyAction::GridCopyPath)
            .is_none()
    );
    assert_eq!(
        Keymap::for_assignment_preview(&result).effective_chords(KeyAction::GridCopyPath),
        KeyAction::GridCopyPath
            .default_chords()
            .iter()
            .collect::<Vec<_>>()
    );
    assert_eq!(
        result.override_chord_labels(KeyAction::GridScriptSlot1),
        before.override_chord_labels(KeyAction::GridScriptSlot1)
    );
}
