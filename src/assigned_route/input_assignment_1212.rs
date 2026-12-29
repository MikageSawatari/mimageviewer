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
fn legacy_read(value: Value) -> Value {
    legacy_try_read(value).unwrap()
}
fn legacy_try_read(mut value: Value) -> Result<Value, &'static str> {
    let ids: Vec<String> = serde_json::from_str(IDS).unwrap();
    let canonical = |value: &mut Value| -> Result<(), &'static str> {
        let name = value
            .as_str()
            .ok_or("v6.5.0 requires string action IDs")?
            .trim()
            .to_ascii_lowercase();
        *value = json!(if ids.contains(&name) {
            name
        } else {
            "none".into()
        });
        Ok(())
    };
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
                        canonical(a)?;
                        if !allowed.contains(a) {
                            *a = json!("none");
                        }
                    }
                }
            } else if let Some(slots) = p.get_mut("slots").and_then(Value::as_array_mut) {
                if slots.iter().any(|action| !action.is_string()) {
                    return Err("v6.5.0 requires string action IDs");
                }
                slots.resize(8, json!("none"));
                slots.truncate(8);
                for a in slots {
                    canonical(a)?;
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
            for row in rows.iter_mut() {
                if row.get("action").is_none() {
                    row["action"] = json!("none");
                }
                canonical(&mut row["action"])?;
                let mut pattern = Vec::new();
                if let Some(raw) = row.get("pattern") {
                    for direction in raw.as_array().ok_or("pattern must be an array")? {
                        let name = direction
                            .as_str()
                            .ok_or("direction must be a string")?
                            .trim()
                            .to_ascii_lowercase();
                        let d = match name.as_str() {
                            "u" | "up" | "↑" | "上" => Some("up"),
                            "d" | "down" | "↓" | "下" => Some("down"),
                            "l" | "left" | "←" | "左" => Some("left"),
                            "r" | "right" | "→" | "右" => Some("right"),
                            _ => None,
                        };
                        if let Some(d) = d {
                            if pattern.last() != Some(&json!(d)) {
                                pattern.push(json!(d));
                            }
                        }
                    }
                }
                row["pattern"] = json!(pattern);
                if !valid[ctx].as_array().unwrap().contains(&row["action"]) {
                    row["action"] = json!("none");
                }
            }
            rows.retain(|row| {
                row["pattern"]
                    .as_array()
                    .is_some_and(|p| !p.is_empty() && p.len() <= 4)
            });
        }
    }
    if let Some(pair) = value
        .get("mouse_back_forward_action")
        .and_then(Value::as_str)
    {
        let actions = match pair {
            "folder_history_prev_next" => Some(("grid_history_back", "grid_history_forward")),
            "tree_folder_prev_next" => Some(("tree_folder_prev", "tree_folder_next")),
            _ => None,
        };
        if let Some((back, forward)) = actions {
            for name in [
                "mouse_buttons_grid",
                "mouse_buttons_image",
                "mouse_buttons_video",
            ] {
                value[name] = json!({"back":back,"forward":forward,"middle":"none"});
            }
            value["mouse_nav_prompt_done"] = json!(true);
        }
        value["mouse_back_forward_action"] = json!("none");
    }
    Ok(value)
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
                    let connected = route.kind == RouteKind::Grid
                        || (s == Screen::Image && route.kind == RouteKind::Image)
                        || (s == Screen::Video && route.kind == RouteKind::Video)
                        || (s == Screen::PageOverview && route.kind == RouteKind::PageOverview)
                        || s.is_edit();
                    assert_eq!(
                        route.connection,
                        if connected {
                            Connection::Connected
                        } else {
                            Connection::Unconnected
                        }
                    );
                    assert_eq!(r.selectable.is_ok(), connected);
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
    assert_eq!(count, 722);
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
    let mut expected = before.clone();
    // Saved up/down/up: keep the first up, and the intervening down in place.
    let original_rows = before["mouse_gestures_edit"]["bindings"]
        .as_array()
        .unwrap();
    assert_eq!(original_rows.len(), 3);
    expected["mouse_gestures_edit"]["bindings"] = json!([original_rows[0], original_rows[1]]);
    for (key, value) in expected.as_object().unwrap() {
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
    closed.sanitize_with_screens(&[]);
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
    let mut expected = serde_json::to_value(&b).unwrap();
    expected["ring_shortcuts"] = after;
    expected["ring_shortcuts"]["mouse_buttons_image"]["back"] = json!("none");
    expected["ring_shortcuts"]["mouse_buttons_image"]["forward"] = json!("none");
    assert_eq!(old_bundle, expected);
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
    use crate::ui_dialogs::preferences::operation_customize::model::{Input, description};
    let mut settings = RingShortcutSettings::default();
    settings.mouse_buttons_image.middle = RingActionId::QuitApplication;
    let input = Input::Button(MouseButtonSlot::Middle);
    for (screen, reason) in [
        (Screen::Erase, "編集中は働きません"),
        (Screen::PageOverview, "ページ一覧では働きません"),
    ] {
        let r = resolve(
            &settings,
            screen,
            AssignmentSlot::Button(MouseButtonSlot::Middle),
            &opened(),
        );
        assert_eq!(r.source, AssignmentSource::Image);
        assert_eq!(
            r.unavailable_message(screen, AssignmentInput::MouseButton, &opened())
                .as_deref(),
            Some(reason)
        );
        assert_eq!(
            description(&settings, screen, &input, &opened()),
            format!("{reason} (画像と同じ設定: アプリを終了)")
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
    let r = resolve(
        &settings,
        Screen::Erase,
        AssignmentSlot::Gesture(&[MouseGestureDirection::Up]),
        &opened(),
    );
    assert_eq!(r.source, AssignmentSource::EditCommon);
    assert_eq!(
        r.unavailable_message(Screen::Erase, AssignmentInput::Gesture, &opened())
            .as_deref(),
        Some("編集中は働きません")
    );
    let name = crate::keymap::compact_key_action_label(
        RingActionId::ScriptSlot20.script_slot_key_action().unwrap(),
    );
    assert_eq!(
        description(
            &settings,
            Screen::Erase,
            &Input::Gesture(vec![MouseGestureDirection::Up]),
            &opened()
        ),
        format!("編集中は働きません (編集画面で共通の設定: {name})")
    );
    // Explicit per-screen settings and legacy settings use the same plain-setting suffix.
    settings
        .screens
        .entry(Screen::Erase.name().into())
        .or_default()
        .middle = Some(RingActionId::QuitApplication);
    let r = resolve(
        &settings,
        Screen::Erase,
        AssignmentSlot::Button(MouseButtonSlot::Middle),
        &opened(),
    );
    assert_eq!(r.source, AssignmentSource::Screen);
    let reason = r
        .unavailable_message(Screen::Erase, AssignmentInput::MouseButton, &opened())
        .unwrap();
    assert_eq!(
        description(&settings, Screen::Erase, &input, &opened()),
        format!("{reason} (設定: アプリを終了)")
    );
    settings.mouse_buttons_grid.middle = RingActionId::Key(crate::keymap::KeyAction::FsZoomIn);
    let r = resolve(
        &settings,
        Screen::Grid,
        AssignmentSlot::Button(MouseButtonSlot::Middle),
        &opened(),
    );
    assert_eq!(r.source, AssignmentSource::Legacy);
    let reason = r
        .unavailable_message(Screen::Grid, AssignmentInput::MouseButton, &opened())
        .unwrap();
    let name = crate::keymap::compact_key_action_label(crate::keymap::KeyAction::FsZoomIn);
    assert_eq!(
        description(&settings, Screen::Grid, &input, &opened()),
        format!("{reason} (設定: {name})")
    );
    // Working inherited-none and non-inherited Back retain their distinct descriptions.
    settings.screens.clear();
    settings.mouse_buttons_image.middle = RingActionId::None;
    assert_eq!(
        description(&settings, Screen::Erase, &input, &opened()),
        "画像と同じ (なし)"
    );
    assert_eq!(
        description(
            &settings,
            Screen::Erase,
            &Input::Button(MouseButtonSlot::Back),
            &opened()
        ),
        "何も起きない"
    );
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
    // The toggle owns this row, never the held FsZoomMode.
    assert_eq!(
        row_key(&RingActionId::ImageZoomMode, Screen::Image),
        Some(KeyAction::FsZoomModeToggle)
    );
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
                    if screen == Screen::PageOverview || screen.is_edit() {
                        assert_eq!(route.connection, Connection::Connected);
                        assert!(own.selectable.is_ok());
                    } else {
                        assert_eq!(route.connection, Connection::Unconnected);
                        assert!(own.selectable.is_err());
                    }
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
            Connection::Connected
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

#[test]
fn input_assignment_1212_no_command_is_left_to_the_ring_only() {
    let ids: Vec<String> = serde_json::from_str(IDS).unwrap();
    let missing: std::collections::BTreeSet<_> = ids
        .into_iter()
        .filter(|id| {
            let a = RingActionId::from_str(id).unwrap();
            a != RingActionId::None && Screen::all().all(|s| row_key(&a, s).is_none())
        })
        .collect();
    assert!(missing.is_empty(), "{missing:?}");
}
#[test]
fn input_assignment_1212_screens_reading_and_warning_compatibility() {
    let baseline: Value = serde_json::from_str(SETTINGS).unwrap();
    let mut plain: RingShortcutSettings = serde_json::from_value(baseline.clone()).unwrap();
    plain.sanitize_with_screens(&[]);
    let base_bundle: Value = serde_json::from_str(SHARE).unwrap();
    let base = crate::operation_customize_share::parse_json_with_screens(SHARE, &[]).unwrap();
    for screens in [
        json!({"erase":{"back":"none"}}),
        json!({"future":{"back":42}}),
        json!({"erase":{"back":42}}),
        json!(42),
    ] {
        let mut settings = baseline.clone();
        settings["screens"] = screens.clone();
        let mut full = serde_json::to_value(crate::settings::Settings::default()).unwrap();
        full["ring_shortcuts"] = settings.clone();
        let mut loaded: crate::settings::Settings = serde_json::from_value(full).unwrap();
        loaded.ring_shortcuts.sanitize_with_screens(&[]);
        assert_eq!(loaded.ring_shortcuts, plain);
        let mut parsed: RingShortcutSettings = serde_json::from_value(settings).unwrap();
        parsed.sanitize_with_screens(&[]);
        assert_eq!(parsed, plain);
        let mut bundle = base_bundle.clone();
        bundle["ring_shortcuts"]["screens"] = screens;
        let parsed =
            crate::operation_customize_share::parse_json_with_screens(&bundle.to_string(), &[])
                .unwrap();
        assert_eq!(parsed.bundle, base.bundle);
        assert_eq!(parsed.ignored_items, base.ignored_items);
        assert_eq!(parsed.warnings, base.warnings);
    }
    let mut mixed = baseline;
    mixed["screens"] = json!({"erase":{"back":"none"},"text":{"back":42},"future":42});
    let parsed: RingShortcutSettings = serde_json::from_value(mixed).unwrap();
    assert_eq!(parsed.screens.len(), 1);
    assert!(parsed.screens.contains_key("erase"));
}
#[test]
fn input_assignment_1212_edit_common_and_alias_warnings() {
    let mut bundle: Value = serde_json::from_str(SHARE).unwrap();
    bundle["ring_shortcuts"]["mouse_gestures_edit"] =
        json!({"bindings":[{"pattern":["up"],"action":"key:FsCopyImage"}]});
    bundle["ring_shortcuts"]["mouse_buttons_grid"]["back"] = json!("key:GridMoveFirst");
    let parsed =
        crate::operation_customize_share::parse_json_with_screens(&bundle.to_string(), &opened())
            .unwrap();
    assert_eq!(parsed.ignored_items, 0);
    assert!(
        !parsed
            .warnings
            .iter()
            .any(|s| s.contains("標準値へ置き換え"))
    );
    assert_eq!(
        parsed.bundle.ring_shortcuts.mouse_gestures_edit.bindings[0].action,
        RingActionId::ImageCopyToClipboard
    );
    assert_eq!(
        parsed.bundle.ring_shortcuts.mouse_buttons_grid.back,
        RingActionId::GridMoveFirst
    );
}
#[test]
fn input_assignment_1212_legacy_reader_types_and_normalization() {
    for action in [json!(42), json!({"key":"VideoPlayPause"}), Value::Null] {
        assert!(legacy_try_read(json!({"image":{"slots":[action.clone()]}})).is_err());
        assert!(
            legacy_try_read(
                json!({"mouse_gestures_edit":{"bindings":[{"pattern":["up"],"action":action}]}})
            )
            .is_err()
        );
    }
    let result=legacy_try_read(json!({"image":{"slots":[" IMAGE_HOME "]},"mouse_gestures_edit":{"bindings":[{"pattern":[" U ","up","bad","下"],"action":" COPY_FILES "},{"pattern":[],"action":"none"}]}})).unwrap();
    assert_eq!(result["image"]["slots"][0], "image_home");
    assert_eq!(
        result["mouse_gestures_edit"]["bindings"],
        json!([{"pattern":["up","down"],"action":"copy_files"}])
    );
}
#[test]
fn input_assignment_1212_key_inheritance_and_conditions() {
    let open = opened();
    for screen in Screen::all().filter(|s| s.is_added()) {
        for key in [
            KeyAction::HelpShowContextShortcuts,
            KeyAction::ToggleAlwaysOnTop,
            KeyAction::FsCopyImage,
        ] {
            assert_eq!(
                inherited_route(
                    &RingActionId::Key(key),
                    screen,
                    AssignmentInput::Gesture,
                    &open
                )
                .execution,
                Err(if screen.is_edit() {
                    Unavailable::Editing
                } else {
                    Unavailable::PageOverview
                })
            );
        }
    }
    assert_eq!(
        inherited_route(
            &RingActionId::ImagePageOverview,
            Screen::Erase,
            AssignmentInput::Gesture,
            &open
        )
        .execution,
        Err(Unavailable::Editing)
    );
    assert!(
        inherited_route(
            &RingActionId::ImagePageOverview,
            Screen::Erase,
            AssignmentInput::Gesture,
            &open
        )
        .retain
    );
    assert_eq!(
        assigned_route(
            &RingActionId::Key(KeyAction::UndoLastAction),
            Screen::Video,
            AssignmentInput::Gesture,
            &open
        )
        .execution
        .unwrap()
        .condition,
        Condition::MusicOnly
    );
    for key in [
        KeyAction::VideoTileMode,
        KeyAction::VideoRotateCw,
        KeyAction::VideoRotateCcw,
        KeyAction::VideoSeekStripToggle,
    ] {
        assert_eq!(
            assigned_route(
                &RingActionId::Key(key),
                Screen::Video,
                AssignmentInput::Gesture,
                &open
            )
            .execution
            .unwrap()
            .condition,
            Condition::VideoOnly
        );
    }
}

#[test]
fn input_assignment_1212_own_key_screens_and_new_aliases() {
    assert_eq!(action_screens(KeyAction::GridScriptSlot1), &[Screen::Grid]);
    assert_eq!(action_screens(KeyAction::FsCopyFiles), &[Screen::Image]);
    assert_eq!(
        action_screens(KeyAction::GridOpenFavorite1),
        &[Screen::Grid]
    );
    for (key, id, screen) in [
        (
            KeyAction::GridMoveFirst,
            RingActionId::GridMoveFirst,
            Screen::Grid,
        ),
        (
            KeyAction::GridMoveLast,
            RingActionId::GridMoveLast,
            Screen::Grid,
        ),
        (
            KeyAction::GridHistoryBack,
            RingActionId::GridHistoryBack,
            Screen::Grid,
        ),
        (
            KeyAction::GridHistoryForward,
            RingActionId::GridHistoryForward,
            Screen::Grid,
        ),
        (
            KeyAction::FsJumpFirst,
            RingActionId::ImageHome,
            Screen::Image,
        ),
        (KeyAction::FsJumpLast, RingActionId::ImageEnd, Screen::Image),
    ] {
        for input in AssignmentInput::all() {
            assert_eq!(canonical(RingActionId::Key(key), screen, input), id);
        }
        assert_eq!(row_key(&id, screen), Some(key));
    }
    for key in [KeyAction::FsJumpFirst, KeyAction::FsJumpLast] {
        for input in AssignmentInput::all() {
            assert_eq!(
                canonical(RingActionId::Key(key), Screen::Video, input),
                RingActionId::Key(key)
            );
        }
    }
}

// Fixed inventory from fullscreen's music gates, handle_video_input and native
// dispatch. Do not derive the expected set from key_condition or canonical.
#[test]
fn input_assignment_1212_complete_condition_inventory() {
    use KeyAction::*;
    let video_only = [
        FsDisplayMirrorToggle,
        FsPanorama,
        FsPanoramaProjection,
        FsResetView,
        VideoCapture,
        VideoPin,
        VideoFrameStepBack,
        VideoFrameStepForward,
        VideoFrameJumpBackSmall,
        VideoFrameJumpForwardSmall,
        VideoFrameJumpBackMedium,
        VideoFrameJumpForwardMedium,
        VideoFrameJumpBackLarge,
        VideoFrameJumpForwardLarge,
        VideoTileMode,
        VideoRotateCw,
        VideoRotateCcw,
        VideoSeekStripToggle,
        VideoScaleFilterNext,
        VideoAnime4kRemeasure,
        VideoPerfOverlay,
        VideoAddToActiveBook,
        VideoSeekStripCycle,
        VideoSeekStripNone,
        VideoSeekStripThumbnails,
        VideoSeekStripWaveform,
        VideoAdjustSlot1,
        VideoAdjustSlot2,
        VideoAdjustSlot3,
        VideoAdjustSlot4,
        VideoAdjustSlot5,
        VideoAdjustSlot6,
        VideoAdjustSlot7,
        VideoAdjustSlot8,
        VideoAdjustSlot9,
        VideoAdjustSlot10,
    ];
    let mut expected: Vec<_> = video_only
        .into_iter()
        .map(|k| (k, Screen::Video, Condition::VideoOnly))
        .collect();
    expected.extend([
        (VideoExternalPlayer, Screen::Video, Condition::VideoFile),
        (VideoToggleAudioMode, Screen::Video, Condition::VideoFile),
        (UndoLastAction, Screen::Video, Condition::MusicOnly),
        (VideoPlayPause, Screen::Image, Condition::Animation),
    ]);
    let mut seen = std::collections::HashSet::new();
    for &key in KeyAction::all() {
        for screen in Screen::all() {
            if let Ok(route) = assigned_route(
                &RingActionId::Key(key),
                screen,
                AssignmentInput::Gesture,
                &opened(),
            )
            .execution
            {
                let condition = expected
                    .iter()
                    .find(|(k, s, _)| *k == key && *s == screen)
                    .map(|(_, _, c)| *c)
                    .unwrap_or(Condition::Always);
                assert_eq!(route.condition, condition, "{key:?} {screen:?}");
                if condition != Condition::Always {
                    assert!(seen.insert((key, screen)));
                }
            }
        }
    }
    assert_eq!(seen.len(), expected.len());
    let ids: Vec<String> = serde_json::from_str(IDS).unwrap();
    let legacy = [
        (RingActionId::VideoCapture, Condition::VideoOnly),
        (RingActionId::PinRepresentativeThumb, Condition::VideoOnly),
        (RingActionId::VideoTileMode, Condition::VideoOnly),
        (RingActionId::AddToBook, Condition::VideoOnly),
        (RingActionId::VideoExternalPlayer, Condition::VideoFile),
    ];
    let mut seen_legacy = Vec::new();
    for id in ids {
        let action = RingActionId::from_str(&id).unwrap();
        for screen in Screen::all() {
            for input in AssignmentInput::all() {
                if let Ok(route) = assigned_route(&action, screen, input, &opened()).execution {
                    let expected = if screen == Screen::Video {
                        legacy
                            .iter()
                            .find(|(a, _)| *a == action)
                            .map(|(_, c)| *c)
                            .unwrap_or(Condition::Always)
                    } else {
                        Condition::Always
                    };
                    assert_eq!(route.condition, expected, "{action:?} {screen:?} {input:?}");
                    if expected != Condition::Always && input == AssignmentInput::Ring {
                        seen_legacy.push(action.clone());
                    }
                }
            }
        }
    }
    assert_eq!(seen_legacy.len(), legacy.len());
}
#[test]
fn input_assignment_1212_partial_screen_fields_survive() {
    let raw = json!({"screens":{
        "erase":{"back":42,"middle":"none","gestures":[{"pattern":["up"],"action":"key:EraseUndo"},{"pattern":[42],"action":"none"},{"pattern":["down"],"action":"none"}]},
        "page_overview":{"back":"none","middle":false,"ring":{"up":"image_page_overview","down":42,"left":"none"}},
        "text":{"gestures":42,"forward":"none"},
        "crop":{"ring":false,"middle":"none"}
    }});
    let parsed: RingShortcutSettings = serde_json::from_value(raw).unwrap();
    let erase = &parsed.screens["erase"];
    assert_eq!(erase.back, None);
    assert_eq!(erase.middle, Some(RingActionId::None));
    assert_eq!(erase.gestures.len(), 2);
    assert_eq!(
        erase.gestures[0].action,
        RingActionId::Key(KeyAction::EraseUndo)
    );
    let page = &parsed.screens["page_overview"];
    assert_eq!(page.back, Some(RingActionId::None));
    assert_eq!(page.middle, None);
    assert_eq!(page.ring.len(), 2);
    assert_eq!(page.ring["up"], RingActionId::ImagePageOverview);
    assert_eq!(page.ring["left"], RingActionId::None);
    assert_eq!(parsed.screens["text"].forward, Some(RingActionId::None));
    assert_eq!(parsed.screens["crop"].middle, Some(RingActionId::None));
    let mut closed = parsed;
    closed.sanitize_with_screens(&[]);
    assert!(closed.screens.is_empty());
}
#[test]
fn input_assignment_1212_edit_common_reason_precedence() {
    assert_eq!(
        edit_common_action(RingActionId::Key(KeyAction::FsZoomMode)),
        Err(Unavailable::Hold)
    );
    assert_eq!(
        edit_common_action(RingActionId::Key(KeyAction::EraseSpacePan)),
        Err(Unavailable::Hold)
    );
    for action in [
        RingActionId::QuitApplication,
        RingActionId::CloseMainWindow,
        RingActionId::ImageFitModeCycle,
        RingActionId::Key(KeyAction::FsFitModeCycle),
    ] {
        assert_eq!(edit_common_action(action), Err(Unavailable::EditingSafety));
    }
    assert_eq!(
        edit_common_action(RingActionId::Key(KeyAction::TextConfirm)),
        Err(Unavailable::EditCommon)
    );
}
#[test]
fn input_assignment_1212_legacy_pair_exact_match() {
    for (pair, expected) in [
        (
            "folder_history_prev_next",
            Some(("grid_history_back", "grid_history_forward")),
        ),
        (
            "tree_folder_prev_next",
            Some(("tree_folder_prev", "tree_folder_next")),
        ),
        (" TREE_FOLDER_PREV_NEXT ", None),
        ("TREE_FOLDER_PREV_NEXT", None),
        (" tree_folder_prev_next ", None),
        ("future", None),
        ("none", None),
    ] {
        let baseline: Value = serde_json::from_str(SETTINGS).unwrap();
        let mut value = baseline.clone();
        value["mouse_back_forward_action"] = json!(pair);
        let parsed = legacy_try_read(value).unwrap();
        for profile in [
            "mouse_buttons_grid",
            "mouse_buttons_image",
            "mouse_buttons_video",
        ] {
            let expected = if let Some((back, forward)) = expected {
                json!({"back":back,"forward":forward,"middle":"none"})
            } else {
                baseline[profile].clone()
            };
            assert_eq!(parsed[profile], expected, "{pair} {profile}");
        }
        assert_eq!(parsed["mouse_back_forward_action"], "none");
    }
}

#[test]
fn input_assignment_1212_screen_gesture_unknown_direction_does_not_shadow() {
    let mut settings: RingShortcutSettings = serde_json::from_value(json!({
        "screens": {"erase": {"gestures": [
            {"pattern": ["up", "bogus"], "action": "none"},
            {"pattern": ["up"], "action": "key:EraseUndo"}
        ]}},
        "mouse_gestures_edit": {"bindings": [
            {"pattern": ["up", "bogus"], "action": "none"},
            {"pattern": ["up"], "action": "image_home"}
        ]}
    }))
    .unwrap();
    let up = [MouseGestureDirection::Up];
    assert_eq!(settings.screens["erase"].gestures.len(), 1);
    assert_eq!(settings.mouse_gestures_edit.bindings.len(), 2);
    assert_eq!(settings.mouse_gestures_edit.bindings[0].pattern, up);
    let open = [Screen::Erase];
    settings.sanitize_with_screens(&open);
    assert_eq!(
        resolve(
            &settings,
            Screen::Erase,
            AssignmentSlot::Gesture(&up),
            &open
        ),
        ResolvedAssignment {
            action: RingActionId::Key(KeyAction::EraseUndo),
            source: AssignmentSource::Screen,
        }
    );
    // The old common profile shortens the pattern. Its first None still
    // shadows the later action, then the load boundary removes that empty row.
    assert!(settings.mouse_gestures_edit.bindings.is_empty());
    assert_eq!(
        settings.mouse_gestures_edit.action_for_pattern(&up),
        RingActionId::None
    );
}

#[test]
fn input_assignment_1212_screen_gesture_array_row_does_not_shadow() {
    let mut settings: RingShortcutSettings = serde_json::from_value(json!({
        "screens": {"erase": {"gestures": [
            [["up", "bogus"], "none"],
            {"pattern": ["up"], "action": "key:EraseUndo"}
        ]}},
        "mouse_gestures_edit": {"bindings": [[["up", "bogus"], "none"]]}
    }))
    .unwrap();
    assert_eq!(settings.screens["erase"].gestures.len(), 1);
    assert_eq!(settings.mouse_gestures_edit.bindings.len(), 1);
    settings.sanitize_with_screens(&[Screen::Erase]);
    assert_eq!(
        settings.screens["erase"].gestures[0].action,
        RingActionId::Key(KeyAction::EraseUndo)
    );
    assert!(settings.mouse_gestures_edit.bindings.is_empty());
    assert_eq!(
        settings
            .mouse_gestures_edit
            .action_for_pattern(&[MouseGestureDirection::Up]),
        RingActionId::None
    );
}

#[test]
fn input_assignment_1212_edit_common_rejection_distinguishes_edit_destination() {
    for (action, expected) in [
        (
            RingActionId::Key(KeyAction::EraseUndo),
            Unavailable::EditCommon,
        ),
        (
            RingActionId::Key(KeyAction::TextConfirm),
            Unavailable::EditCommon,
        ),
        (
            RingActionId::Key(KeyAction::GridMoveFirst),
            Unavailable::NotForEditing,
        ),
        (
            RingActionId::Key(KeyAction::VideoMute),
            Unavailable::NotForEditing,
        ),
        (RingActionId::Key(KeyAction::FsZoomMode), Unavailable::Hold),
        (
            RingActionId::Key(KeyAction::FsFitModeCycle),
            Unavailable::EditingSafety,
        ),
        (
            RingActionId::Unknown("future".to_owned()),
            Unavailable::Unknown,
        ),
    ] {
        assert_eq!(edit_common_action(action), Err(expected));
    }
    assert_eq!(
        Unavailable::NotForEditing.message(),
        "編集画面では使えない操作です"
    );
    // A1's release gate and its unconnected receivers must not make a valid
    // edit operation appear to be unavailable in every edit screen.
    let action = RingActionId::Key(KeyAction::EraseUndo);
    assert_eq!(
        assigned_route(&action, Screen::Erase, AssignmentInput::Gesture, &[]).selectable,
        Err(Unavailable::KeyOnly)
    );
    assert_eq!(
        assigned_route(
            &action,
            Screen::Erase,
            AssignmentInput::Gesture,
            &[Screen::Erase]
        )
        .selectable,
        Ok(())
    );
    assert_eq!(edit_common_action(action), Err(Unavailable::EditCommon));
}
