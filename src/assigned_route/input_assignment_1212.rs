use super::*;
use serde_json::{Value, json};
const IDS: &str = include_str!("../../tests/fixtures/input_assignment_1212/ring_ids_v650.json");
const VALID: &str = include_str!("../../tests/fixtures/input_assignment_1212/valid_v650.json");
const SETTINGS: &str =
    include_str!("../../tests/fixtures/input_assignment_1212/settings_v650.json");
const SHARE: &str =
    include_str!("../../tests/fixtures/input_assignment_1212/bindings_v650.mivkeys.json");
fn opened() -> Vec<Screen> {
    Screen::all().collect()
}
/// Frozen v6.5.0 reader: string IDs, original context allowlists, no screens field.
/// Does not call the new parser, canonicalizer or route table.
fn legacy_read(mut value: Value) -> Value {
    let valid: Value = serde_json::from_str(VALID).unwrap();
    value.as_object_mut().unwrap().remove("screens");
    for (profile, ctx, buttons) in [
        ("grid", "grid", false),
        ("image", "image", false),
        ("video", "video", false),
        ("mouse_buttons_grid", "grid_mouse", true),
        ("mouse_buttons_image", "image_mouse", true),
        ("mouse_buttons_video", "video_mouse", true),
    ] {
        if let Some(p) = value.get_mut(profile) {
            let allowed = valid[ctx].as_array().unwrap();
            if buttons {
                for name in ["back", "forward", "middle"] {
                    if let Some(a) = p.get_mut(name) {
                        if !allowed.contains(a) {
                            *a = json!("none");
                        }
                    }
                }
            } else if let Some(slots) = p.get_mut("slots").and_then(Value::as_array_mut) {
                slots.resize(8, json!("none"));
                slots.truncate(8);
                for a in slots {
                    if !allowed.contains(a) {
                        *a = json!("none");
                    }
                }
            }
        }
    }
    for (profile, ctx) in [
        ("mouse_gestures_grid", "grid"),
        ("mouse_gestures_image", "image"),
        ("mouse_gestures_video", "video"),
        ("mouse_gestures_edit", "edit"),
    ] {
        if let Some(rows) = value
            .get_mut(profile)
            .and_then(|p| p.get_mut("bindings"))
            .and_then(Value::as_array_mut)
        {
            for row in rows {
                if !valid[ctx].as_array().unwrap().contains(&row["action"]) {
                    row["action"] = json!("none");
                }
            }
        }
    }
    value
}
#[test]
fn input_assignment_1212_shipped_ids_unknown_and_validity() {
    let ids: Vec<String> = serde_json::from_str(IDS).unwrap();
    assert_eq!(ids.len(), 215);
    let valid: Value = serde_json::from_str(VALID).unwrap();
    for id in ids {
        let a = RingActionId::from_str(&id).unwrap();
        assert_eq!(a.as_str(), id);
        assert_eq!(
            serde_json::from_str::<RingActionId>(&serde_json::to_string(&a).unwrap()).unwrap(),
            a
        );
        for (ctx, name) in [
            (RingShortcutContext::Grid, "grid"),
            (RingShortcutContext::ImageFullscreen, "image"),
            (RingShortcutContext::VideoFullscreen, "video"),
        ] {
            assert_eq!(
                a.is_valid_for_context(ctx),
                valid[name].as_array().unwrap().contains(&json!(id)),
                "{id} {name}"
            );
            assert_eq!(
                a.is_valid_for_mouse_button_context(ctx),
                valid[format!("{name}_mouse")]
                    .as_array()
                    .unwrap()
                    .contains(&json!(id))
            );
            for input in AssignmentInput::all() {
                let r = assigned_route(&a, screen_for_context(ctx), input, &[]);
                assert_eq!(
                    r.retain,
                    match input {
                        AssignmentInput::MouseButton => a.is_valid_for_mouse_button_context(ctx),
                        _ => a.is_valid_for_context(ctx),
                    }
                );
            }
        }
        assert_eq!(
            a.is_valid_for_right_drag_context(RightDragContext::EditMode),
            valid["edit"].as_array().unwrap().contains(&json!(id))
        );
    }
    for s in ["future_operation", "key:FutureUnknown"] {
        let a: RingActionId = serde_json::from_value(json!(s)).unwrap();
        assert!(matches!(a, RingActionId::Unknown(_)));
        assert_eq!(serde_json::to_value(a).unwrap(), json!(s));
    }
}
#[test]
fn input_assignment_1212_exhaustive_routes_and_canonical() {
    let open = opened();
    let mut count = 0;
    for &k in KeyAction::all() {
        let saved = RingActionId::Key(k);
        assert_eq!(RingActionId::from_str(saved.as_str()), Some(saved.clone()));
        if k.is_user_facing() && k.trigger() == KeyTrigger::Press {
            count += 1;
        }
        for s in Screen::all() {
            for i in AssignmentInput::all() {
                let r = assigned_route(&saved, s, i, &open);
                if let Err(reason) = r.selectable {
                    assert!(!reason.message().is_empty());
                }
                if let Ok(route) = r.execution {
                    assert_eq!(route.connection, Connection::Unconnected);
                    assert!(r.selectable.is_err());
                }
                let canonical = canonical(saved.clone(), s, i);
                assert_eq!(canonical.clone(), super::canonical(canonical.clone(), s, i));
                assert_eq!(
                    serde_json::from_value::<RingActionId>(
                        serde_json::to_value(&canonical).unwrap()
                    )
                    .unwrap(),
                    canonical
                );
            }
        }
    }
    assert_eq!(count, 687);
    assert_eq!(
        canonical(
            RingActionId::Key(KeyAction::FsZoomMode),
            Screen::Image,
            AssignmentInput::Gesture
        ),
        RingActionId::Key(KeyAction::FsZoomMode)
    );
    assert_ne!(
        canonical(
            RingActionId::Key(KeyAction::FsZoomMode),
            Screen::Image,
            AssignmentInput::Gesture
        ),
        RingActionId::ImageZoomMode
    );
    assert_eq!(
        assigned_route(
            &RingActionId::Key(KeyAction::VideoPlayPause),
            Screen::Image,
            AssignmentInput::Gesture,
            &open
        )
        .execution
        .unwrap()
        .condition,
        Condition::Animation
    );
}
#[test]
fn input_assignment_1212_inheritance_all_rows_and_roundtrip() {
    let open = opened();
    let mut settings = RingShortcutSettings::default();
    settings.mouse_buttons_image.middle = RingActionId::ImageZoomMode;
    settings.mouse_gestures_image.bindings = vec![MouseGestureBinding::new(
        vec![MouseGestureDirection::Up],
        RingActionId::ImageHome,
    )];
    settings.mouse_gestures_edit.bindings = vec![MouseGestureBinding::new(
        vec![MouseGestureDirection::Up],
        RingActionId::CopyFiles,
    )];
    settings.image.slots[0] = RingActionId::ImageHome;
    for s in Screen::all().filter(|s| s.is_edit() || *s == Screen::PageOverview) {
        for b in [MouseButtonSlot::Back, MouseButtonSlot::Forward] {
            assert_eq!(
                resolve(&settings, s, AssignmentSlot::Button(b), &open).source,
                AssignmentSource::NoAction
            );
        }
        assert_eq!(
            resolve(
                &settings,
                s,
                AssignmentSlot::Button(MouseButtonSlot::Middle),
                &open
            )
            .source,
            AssignmentSource::Image
        );
        let r = resolve(
            &settings,
            s,
            AssignmentSlot::Gesture(&[MouseGestureDirection::Up]),
            &open,
        );
        assert_eq!(
            r.source,
            if s.is_edit() {
                AssignmentSource::EditCommon
            } else {
                AssignmentSource::Image
            }
        );
        assert_eq!(
            r.action,
            if s.is_edit() {
                RingActionId::CopyFiles
            } else {
                RingActionId::ImageHome
            }
        );
        assert_eq!(
            resolve(&settings, s, AssignmentSlot::Ring(RingDirection::Up), &open).source,
            if s.is_edit() {
                AssignmentSource::NoAction
            } else {
                AssignmentSource::Image
            }
        );
    }
    for s in Screen::all().filter(|s| s.is_added()) {
        let mut data = ScreenAssignments::default();
        data.back = Some(RingActionId::None);
        data.middle = Some(RingActionId::CopyFiles);
        data.gestures = vec![MouseGestureBinding::new(
            vec![MouseGestureDirection::Up],
            RingActionId::None,
        )];
        for &d in RingDirection::all() {
            data.ring
                .insert(direction_name(d).into(), RingActionId::None);
        }
        settings.screens.insert(s.name().into(), data);
        assert_eq!(
            resolve(
                &settings,
                s,
                AssignmentSlot::Button(MouseButtonSlot::Back),
                &open
            ),
            ResolvedAssignment {
                action: RingActionId::None,
                source: AssignmentSource::Screen
            }
        );
        assert_eq!(
            resolve(
                &settings,
                s,
                AssignmentSlot::Gesture(&[MouseGestureDirection::Up]),
                &open
            )
            .source,
            AssignmentSource::Screen
        );
        assert_eq!(
            resolve(
                &settings,
                s,
                AssignmentSlot::Button(MouseButtonSlot::Middle),
                &open
            )
            .action,
            RingActionId::CopyFiles
        );
    }
    let json = serde_json::to_string(&settings).unwrap();
    assert_eq!(
        serde_json::from_str::<RingShortcutSettings>(&json).unwrap(),
        settings
    );
    settings
        .screens
        .insert("future_screen".into(), ScreenAssignments::default());
    settings.screens.insert(
        Screen::Grid.name().into(),
        ScreenAssignments {
            back: Some(RingActionId::None),
            ..Default::default()
        },
    );
    settings.sanitize_with_screens(&open);
    assert!(!settings.screens.contains_key("future_screen"));
    assert!(!settings.screens.contains_key("grid"));
    let p = MouseGestureProfile {
        bindings: vec![MouseGestureBinding::new(
            vec![MouseGestureDirection::Up],
            RingActionId::None,
        )],
    };
    assert_eq!(p.match_for_pattern(&[MouseGestureDirection::Down]), None);
    assert_eq!(
        p.match_for_pattern(&[MouseGestureDirection::Up]),
        Some(&RingActionId::None)
    );
}
#[test]
fn input_assignment_1212_v650_fixtures_and_old_reader() {
    let before: Value = serde_json::from_str(SETTINGS).unwrap();
    let mut settings: RingShortcutSettings = serde_json::from_value(before.clone()).unwrap();
    settings.sanitize();
    let after = serde_json::to_value(&settings).unwrap();
    for (key, value) in before.as_object().unwrap() {
        assert_eq!(&after[key], value, "{key}");
    }
    let parsed = crate::operation_customize_share::parse_json(SHARE).unwrap();
    assert_eq!(parsed.bundle.ring_shortcuts, settings);
    assert_eq!(legacy_read(before.clone()), before);
    let open = opened();
    settings.mouse_buttons_image.back = RingActionId::Key(KeyAction::VideoPlayPause);
    settings.mouse_buttons_image.forward = RingActionId::OpenFavorite1;
    settings.screens.insert(
        Screen::Erase.name().into(),
        ScreenAssignments {
            back: Some(RingActionId::None),
            ..Default::default()
        },
    );
    let new = serde_json::to_value(&settings).unwrap();
    let old = legacy_read(new.clone());
    assert_eq!(old["mouse_buttons_image"]["back"], "none");
    assert_eq!(old["mouse_buttons_image"]["forward"], "none");
    assert!(old.get("screens").is_none());
    let mut closed: RingShortcutSettings = serde_json::from_value(new.clone()).unwrap();
    closed.sanitize();
    assert_eq!(serde_json::to_value(closed).unwrap(), old);
    let mut expanded: RingShortcutSettings = serde_json::from_value(new).unwrap();
    expanded.sanitize_with_screens(&open);
    assert_eq!(
        expanded.mouse_buttons_image.back,
        RingActionId::Key(KeyAction::VideoPlayPause)
    );
    assert_eq!(
        expanded.mouse_buttons_image.forward,
        RingActionId::OpenFavorite1
    );
    let mut b = parsed.bundle;
    b.ring_shortcuts = expanded;
    let text = crate::operation_customize_share::to_json(&b).unwrap();
    let imported = crate::operation_customize_share::parse_json_with_screens(&text, &open).unwrap();
    assert_eq!(imported.bundle.ring_shortcuts, b.ring_shortcuts);
    let mut old_bundle: Value = serde_json::from_str(&text).unwrap();
    old_bundle["ring_shortcuts"] = legacy_read(old_bundle["ring_shortcuts"].clone());
    assert!(old_bundle["ring_shortcuts"].get("screens").is_none());
}

#[test]
fn input_assignment_1212_closed_candidate_order() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/input_assignment_1212/choices_v650.json"
    ))
    .unwrap();
    for (ctx, name) in [
        (RingShortcutContext::Grid, "grid"),
        (RingShortcutContext::ImageFullscreen, "image"),
        (RingShortcutContext::VideoFullscreen, "video"),
    ] {
        assert_eq!(
            serde_json::to_value(RingActionId::available_for_context(ctx)).unwrap(),
            fixture[name]
        );
        assert_eq!(
            serde_json::to_value(RingActionId::available_for_mouse_button_context(ctx)).unwrap(),
            fixture[format!("{name}_mouse")]
        );
        let drag = match ctx {
            RingShortcutContext::Grid => RightDragContext::Grid,
            RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
            RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
        };
        assert_eq!(
            serde_json::to_value(RingActionId::available_for_right_drag_context(drag)).unwrap(),
            fixture[name]
        );
    }
    assert_eq!(
        serde_json::to_value(RingActionId::available_for_right_drag_context(
            RightDragContext::EditMode
        ))
        .unwrap(),
        fixture["edit"]
    );
}
#[test]
fn input_assignment_1212_mapping_rows() {
    for (old, keys) in [
        (
            RingActionId::CopyFiles,
            vec![KeyAction::GridCopyFiles, KeyAction::FsCopyFiles],
        ),
        (
            RingActionId::ImageCopyPath,
            vec![KeyAction::GridCopyPath, KeyAction::FsCopyPath],
        ),
        (
            RingActionId::ImageCopyFileName,
            vec![KeyAction::GridCopyFileName, KeyAction::FsCopyFileName],
        ),
        (
            RingActionId::ImageCopyToClipboard,
            vec![KeyAction::GridCopyImage, KeyAction::FsCopyImage],
        ),
        (
            RingActionId::CopyEditedImage,
            vec![KeyAction::GridCopyEditedImage, KeyAction::FsCopyEditedImage],
        ),
        (
            RingActionId::CloseFullscreen,
            vec![KeyAction::FsClose, KeyAction::VideoCloseFullscreen],
        ),
        (
            RingActionId::TreeFolderPrev,
            vec![KeyAction::GridTreeFolderPrev, KeyAction::FsCtrlNavPrev],
        ),
        (
            RingActionId::TreeFolderNext,
            vec![KeyAction::GridTreeFolderNext, KeyAction::FsCtrlNavNext],
        ),
        (
            RingActionId::SiblingFolderPrev,
            vec![KeyAction::GridSiblingFolderPrev, KeyAction::FsSiblingPrev],
        ),
        (
            RingActionId::SiblingFolderNext,
            vec![KeyAction::GridSiblingFolderNext, KeyAction::FsSiblingNext],
        ),
        (
            RingActionId::AddToBook,
            vec![
                KeyAction::GridAddToActiveBook,
                KeyAction::FsAddToActiveBook,
                KeyAction::VideoAddToActiveBook,
            ],
        ),
        (
            RingActionId::AddToCollection,
            vec![
                KeyAction::GridAddToCollectionTarget,
                KeyAction::FsAddToCollectionTarget,
                KeyAction::VideoAddToCollectionTarget,
            ],
        ),
        (
            RingActionId::PinRepresentativeThumb,
            vec![KeyAction::GridPin, KeyAction::FsPin, KeyAction::VideoPin],
        ),
    ] {
        for key in keys {
            for s in Screen::all() {
                assert_eq!(
                    canonical(RingActionId::Key(key), s, AssignmentInput::Gesture),
                    if {
                        let r = assigned_route(&old, s, AssignmentInput::Gesture, &opened());
                        r.retain && r.execution.is_ok()
                    } {
                        old.clone()
                    } else {
                        RingActionId::Key(key)
                    }
                );
            }
        }
    }
    for n in 1..=20 {
        for prefix in ["", "Grid", "FsImage", "FsVideo"] {
            let key = KeyAction::parse_ini_name(&format!("{prefix}ScriptSlot{n}")).unwrap();
            assert_eq!(
                canonical(
                    RingActionId::Key(key),
                    Screen::Grid,
                    AssignmentInput::Gesture
                )
                .as_str(),
                format!("script_slot_{n}")
            );
        }
    }
}

#[test]
fn input_assignment_1212_no_unconnected_production_screen() {
    let ids: Vec<String> = serde_json::from_str(IDS).unwrap();
    let actions: Vec<_> = ids
        .iter()
        .map(|id| RingActionId::from_str(id).unwrap())
        .chain(KeyAction::all().iter().map(|key| RingActionId::Key(*key)))
        .collect();
    for &screen in NEW_ASSIGNMENT_SCREENS {
        for action in &actions {
            for input in AssignmentInput::all() {
                if let Ok(route) =
                    assigned_route(action, screen, input, NEW_ASSIGNMENT_SCREENS).execution
                {
                    assert_ne!(
                        route.connection,
                        Connection::Unconnected,
                        "{screen:?} {action:?} {input:?}"
                    );
                }
            }
        }
    }
}
#[test]
fn input_assignment_1212_inherited_unavailable_messages() {
    let mut settings = RingShortcutSettings::default();
    settings.mouse_buttons_image.middle = RingActionId::QuitApplication;
    for screen in [Screen::Erase, Screen::PageOverview] {
        let r = resolve(
            &settings,
            screen,
            AssignmentSlot::Button(MouseButtonSlot::Middle),
            &opened(),
        );
        assert!(
            r.unavailable_message(screen, AssignmentInput::MouseButton, &opened())
                .unwrap()
                .starts_with("画像と同じ (")
        );
    }
    settings.mouse_gestures_edit.bindings = vec![MouseGestureBinding::new(
        vec![MouseGestureDirection::Up],
        RingActionId::ScriptSlot20,
    )];
    let r = inherited_route(
        &RingActionId::ScriptSlot20,
        Screen::Erase,
        AssignmentInput::Gesture,
        &[],
    );
    assert!(r.retain && r.selectable.is_ok());
    assert_eq!(r.execution, Err(Unavailable::Editing));
}

#[test]
fn input_assignment_1212_row_keys_follow_screen() {
    assert_eq!(
        row_key(&RingActionId::CloseFullscreen, Screen::Video),
        Some(KeyAction::VideoCloseFullscreen)
    );
    assert_eq!(
        row_key(&RingActionId::CopyFiles, Screen::Grid),
        Some(KeyAction::GridCopyFiles)
    );
    assert_eq!(
        row_key(&RingActionId::CopyFiles, Screen::Image),
        Some(KeyAction::FsCopyFiles)
    );
    assert_eq!(
        row_key(&RingActionId::ScriptSlot1, Screen::Video),
        Some(KeyAction::FsVideoScriptSlot1)
    );
    assert_eq!(row_key(&RingActionId::ImageZoomMode, Screen::Image), None);
}

#[test]
fn input_assignment_1212_canonical_preserves_every_destination() {
    let open = opened();
    for &key in KeyAction::all() {
        for screen in Screen::all() {
            for input in AssignmentInput::all() {
                let action = RingActionId::Key(key);
                if assigned_route(&action, screen, input, &open)
                    .execution
                    .is_err()
                {
                    continue;
                }
                let saved = canonical(action, screen, input);
                let route = assigned_route(&saved, screen, input, &open);
                assert!(
                    route.retain && route.execution.is_ok(),
                    "{key:?} {screen:?} {input:?}"
                );
                let back = row_key(&saved, screen).expect("canonical row must resolve to a key");
                assert!(
                    assigned_route(&RingActionId::Key(back), screen, input, &open)
                        .execution
                        .is_ok()
                );
                assert_eq!(canonical(RingActionId::Key(back), screen, input), saved);
            }
        }
    }
    for (key, screen) in [
        (KeyAction::FsToggleMetadata, Screen::Video),
        (KeyAction::FsPageOverviewToggle, Screen::Video),
        (KeyAction::ToggleDetachedViewerMode, Screen::Grid),
    ] {
        for input in AssignmentInput::all() {
            assert_eq!(
                canonical(RingActionId::Key(key), screen, input),
                RingActionId::Key(key)
            );
        }
    }
}
#[test]
fn input_assignment_1212_own_fields_inheritance_and_connections() {
    let open = opened();
    let ids: Vec<String> = serde_json::from_str(IDS).unwrap();
    for id in ids {
        let action = RingActionId::from_str(&id).unwrap();
        let common = inherited_route(&action, Screen::Erase, AssignmentInput::Gesture, &open);
        assert_eq!(
            common.retain,
            action.is_valid_for_right_drag_context(RightDragContext::EditMode)
        );
        assert_eq!(common.selectable.is_ok(), common.retain);
        for screen in Screen::all().filter(|s| s.is_edit() || *s == Screen::PageOverview) {
            for input in AssignmentInput::all() {
                let own = assigned_route(&action, screen, input, &open);
                if let Ok(route) = own.execution {
                    assert_eq!(route.connection, Connection::Unconnected);
                    assert!(own.selectable.is_err());
                } else {
                    assert!(!own.retain && own.selectable.is_err());
                }
            }
        }
    }
    for screen in Screen::all().filter(|s| s.is_edit() || *s == Screen::PageOverview) {
        let action = if screen.is_edit() {
            RingActionId::ScriptSlot20
        } else {
            RingActionId::ImageHome
        };
        let own = assigned_route(&action, screen, AssignmentInput::Gesture, &open);
        assert!(!own.retain && own.selectable.is_err() && own.execution.is_err());
        let inherited = inherited_route(&action, screen, AssignmentInput::Gesture, &open);
        assert!(inherited.retain && inherited.selectable.is_ok());
        assert!(inherited.execution.is_err());
        let mut settings = RingShortcutSettings::default();
        settings.mouse_gestures_edit.bindings = vec![MouseGestureBinding::new(
            vec![MouseGestureDirection::Up],
            RingActionId::ScriptSlot20,
        )];
        let mut data = ScreenAssignments::default();
        data.back = Some(action.clone());
        data.gestures = vec![MouseGestureBinding::new(
            vec![MouseGestureDirection::Up],
            action,
        )];
        data.ring.insert("up".into(), RingActionId::CopyFiles);
        settings.screens.insert(screen.name().into(), data);
        settings.sanitize_with_screens(&open);
        let data = &settings.screens[screen.name()];
        assert_eq!(data.back, Some(RingActionId::None));
        assert_eq!(data.gestures[0].action, RingActionId::None);
        if screen.is_edit() {
            assert!(data.ring.is_empty());
        }
        assert_eq!(
            settings.mouse_gestures_edit.bindings[0].action,
            RingActionId::ScriptSlot20
        );
    }
    for screen in [Screen::Image, Screen::Video] {
        assert_eq!(
            assigned_route(
                &RingActionId::OpenFavorite1,
                screen,
                AssignmentInput::MouseButton,
                &open
            )
            .execution
            .unwrap()
            .connection,
            Connection::Unconnected
        );
        assert_eq!(
            assigned_route(
                &RingActionId::OpenFavorite1,
                screen,
                AssignmentInput::Ring,
                &open
            )
            .execution
            .unwrap()
            .connection,
            Connection::Connected
        );
    }
    for screen in Screen::all() {
        for input in AssignmentInput::all() {
            assert_eq!(
                assigned_route(
                    &RingActionId::Unknown("future".into()),
                    screen,
                    input,
                    &open
                )
                .execution,
                Err(Unavailable::Unknown)
            );
        }
    }
}
