use super::*;
use crate::assigned_route::{self as route, AssignmentSlot};
use crate::keymap::OperationScreenId as Screen;
use MouseGestureDirection as D;

pub(crate) fn fixture_actions(context: RightDragContext) -> (RingActionId, RingActionId) {
    let pair = match context {
        RightDragContext::VideoFullscreen => (RingActionId::VideoLoop, RingActionId::VideoMute),
        _ => (RingActionId::CopyFiles, RingActionId::MinimizeWindow),
    };
    assert_ne!(pair.0, pair.1);
    for action in [&pair.0, &pair.1] {
        assert!(
            action.is_valid_for_right_drag_context(context),
            "{context:?}: {action:?}"
        );
        if context == RightDragContext::EditMode {
            assert!(route::edit_common_action(action.clone()).is_ok());
        } else {
            assert!(
                route::assigned_route(
                    action,
                    route::screen_for_right_drag(context),
                    route::AssignmentInput::Gesture,
                    route::NEW_ASSIGNMENT_SCREENS
                )
                .selectable
                .is_ok()
            );
        }
    }
    pair
}

/// v6.6.0 fixture: no screens field; saved order deliberately opposes display order.
pub(crate) fn legacy_fixture() -> RingShortcutSettings {
    let mut json = serde_json::json!({"mouse_flick_enabled":true});
    for (context, name, unsupported) in [
        (
            RightDragContext::Grid,
            "mouse_gestures_grid",
            "image_capture",
        ),
        (
            RightDragContext::ImageFullscreen,
            "mouse_gestures_image",
            "video_capture",
        ),
        (
            RightDragContext::VideoFullscreen,
            "mouse_gestures_video",
            "image_capture",
        ),
        (
            RightDragContext::EditMode,
            "mouse_gestures_edit",
            "video_capture",
        ),
    ] {
        let (a, b) = fixture_actions(context);
        let mut rows = serde_json::json!({"bindings":[
            {"pattern":[], "action":"copy_files"},
            {"pattern":["right","right","down"], "action":"copy_files"},
            {"pattern":["right"], "action":"minimize_window"},
            {"pattern":["right","down"], "action":"minimize_window"},
            {"pattern":["down"], "action":"none"},
            {"pattern":["left"], "action":"future_action"},
            {"pattern":["down"], "action":"copy_files"},
            {"pattern":["up","right"], "action":"unavailable_fixture"},
            {"pattern":["left"], "action":"copy_files"},
            {"pattern":["up","right"], "action":"copy_files"},
            {"pattern":["down","left"], "action":"copy_files"},
            {"pattern":["down","left"], "action":"minimize_window"},
            {"pattern":["up","left"], "action":"copy_files"},
            {"pattern":["down","left"], "action":"copy_files"},
            {"pattern":["up","left"], "action":"copy_files"}
        ]});

        for row in rows["bindings"].as_array_mut().unwrap() {
            if row["action"] == "unavailable_fixture" {
                row["action"] = serde_json::json!(unsupported);
            }
            if row["action"] == "copy_files" {
                row["action"] = serde_json::json!(a.as_str());
            } else if row["action"] == "minimize_window" {
                row["action"] = serde_json::json!(b.as_str());
            }
        }
        let bindings = rows["bindings"].as_array_mut().unwrap();
        bindings.push(serde_json::json!({"pattern":["left","up","down"],"action":unsupported}));
        bindings.push(serde_json::json!({"pattern":["left","up","down"],"action":a.as_str()}));
        json[name] = rows;
    }
    serde_json::from_value(json).unwrap()
}
// Independent released rule. Do not call the production normalizer or deduper.
pub(crate) fn released_pattern(pattern: &[D]) -> Option<Vec<D>> {
    let mut result = Vec::new();
    for &direction in pattern {
        if result.last() != Some(&direction) {
            result.push(direction);
        }
    }
    (!result.is_empty() && result.len() <= 4).then_some(result)
}
pub(crate) fn released_action(
    profile: &MouseGestureProfile,
    pattern: &[D],
    context: RightDragContext,
) -> RingActionId {
    let action = profile
        .bindings
        .iter()
        .find(|b| released_pattern(&b.pattern).as_deref() == Some(pattern))
        .map(|b| b.action.clone())
        .unwrap_or_default();
    // Frozen subset of the v6.6.0 allowlists used by this fixture. No current
    // admission function, canonicalizer or key: parser participates.
    let valid = match (context, action.as_str()) {
        (
            RightDragContext::Grid | RightDragContext::ImageFullscreen | RightDragContext::EditMode,
            "copy_files" | "minimize_window",
        ) => true,
        (RightDragContext::VideoFullscreen, "video_loop" | "video_mute") => true,
        (_, "none" | "future_action" | "image_capture" | "video_capture") => false,
        _ => panic!("not a released fixture action: {:?}", action),
    };
    if valid { action } else { RingActionId::None }
}
pub(crate) fn assert_legacy_boundary(
    original: &RingShortcutSettings,
    normalized: &RingShortcutSettings,
) {
    let patterns: Vec<_> = original
        .mouse_gestures_grid
        .bindings
        .iter()
        .filter_map(|b| released_pattern(&b.pattern))
        .collect();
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
            let expected =
                released_action(original.mouse_gesture_profile(context), pattern, context);
            let actual = route::resolve(
                normalized,
                screen,
                AssignmentSlot::Gesture(pattern),
                route::NEW_ASSIGNMENT_SCREENS,
            );
            assert_eq!(actual.action, expected, "{screen:?} {pattern:?}");
            assert_eq!(
                normalized
                    .mouse_gesture_profile(context)
                    .action_for_pattern(pattern),
                expected
            );
        }
    }
    for &context in RightDragContext::all() {
        let rows = &normalized.mouse_gesture_profile(context).bindings;
        assert_eq!(
            rows.iter().map(|b| b.pattern.clone()).collect::<Vec<_>>(),
            vec![
                vec![D::Right, D::Down],
                vec![D::Right],
                vec![D::Down, D::Left],
                vec![D::Up, D::Left]
            ],
            "{context:?}"
        );
        let (a, b) = fixture_actions(context);
        assert_eq!(
            rows.iter().map(|b| b.action.clone()).collect::<Vec<_>>(),
            vec![a.clone(), b, a.clone(), a]
        );
        assert!(rows.iter().all(|b| b.action != RingActionId::None));
    }
    let mut twice = normalized.clone();
    twice.sanitize();
    assert_eq!(&twice, normalized);
    let mut reloaded: RingShortcutSettings =
        serde_json::from_str(&serde_json::to_string(normalized).unwrap()).unwrap();
    reloaded.sanitize();
    assert_eq!(&reloaded, normalized);
}
#[test]
fn redesign_1319_released_first_match_order_and_no_action_survive_every_screen() {
    let original = legacy_fixture();
    for opened in [&[][..], route::NEW_ASSIGNMENT_SCREENS] {
        let mut normalized = original.clone();
        normalized.sanitize_with_screens(opened);
        assert_legacy_boundary(&original, &normalized);
    }
}
#[test]
fn redesign_1319_added_destinations_keep_first_none_and_independent_owners() {
    let mut settings = legacy_fixture();
    for screen in [Screen::PageOverview, Screen::Erase, Screen::Crop] {
        settings
            .screens
            .entry(screen.name().into())
            .or_default()
            .gestures = vec![
            MouseGestureBinding::new(vec![D::Right], RingActionId::None),
            MouseGestureBinding::new(vec![D::Down, D::Left], RingActionId::CopyFiles),
            MouseGestureBinding::new(vec![D::Right, D::Right], RingActionId::CopyFiles),
        ];
    }
    settings.sanitize();
    for screen in [Screen::PageOverview, Screen::Erase, Screen::Crop] {
        let rows = &settings.screens[screen.name()].gestures;
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            MouseGestureBinding::new(vec![D::Right], RingActionId::None)
        );
        assert_eq!(rows[1].pattern, vec![D::Down, D::Left]);
        assert_eq!(
            route::resolve(
                &settings,
                screen,
                AssignmentSlot::Gesture(&[D::Right]),
                route::NEW_ASSIGNMENT_SCREENS
            )
            .action,
            RingActionId::None
        );
    }
    assert_eq!(
        settings
            .mouse_gestures_image
            .action_for_pattern(&[D::Right]),
        RingActionId::MinimizeWindow
    );
    let once = settings.clone();
    settings.sanitize();
    assert_eq!(settings, once);
}
#[test]
fn redesign_1319_missing_right_drag_materializes_legacy_fallback_without_changing_runtime_modes() {
    for enabled in [false, true] {
        for value in [
            None,
            Some("disabled"),
            Some("ring_shortcut"),
            Some("mouse_gesture"),
            Some("future_mode"),
        ] {
            let mut json = serde_json::json!({"mouse_flick_enabled":enabled});
            for name in ["grid", "image", "video", "edit"] {
                if let Some(value) = value {
                    json[format!("right_drag_{name}")] = value.into();
                }
            }
            let mut settings: RingShortcutSettings = serde_json::from_value(json).unwrap();
            let before: Vec<_> = RightDragContext::all()
                .iter()
                .map(|&c| settings.right_drag_mode(c))
                .collect();
            settings.sanitize();
            for (&context, before) in RightDragContext::all().iter().zip(before) {
                // Pre-existing admission: EditMode cannot execute a ring. Keep it,
                // rather than changing the getter/runtime to satisfy a raw-value test.
                let expected = if context == RightDragContext::EditMode
                    && before == RightDragMode::RingShortcut
                {
                    RightDragMode::Disabled
                } else {
                    before
                };
                assert_eq!(
                    settings.right_drag_mode(context),
                    expected,
                    "{enabled}/{value:?}/{context:?}"
                );
            }
            assert!(
                [
                    &settings.right_drag_grid,
                    &settings.right_drag_image,
                    &settings.right_drag_video,
                    &settings.right_drag_edit
                ]
                .iter()
                .all(|m| m.is_some())
            );
            let once = settings.clone();
            settings.sanitize();
            assert_eq!(settings, once);
        }
    }
    let defaults = RingShortcutSettings::default();
    assert_eq!(
        [
            defaults.right_drag_grid,
            defaults.right_drag_image,
            defaults.right_drag_video,
            defaults.right_drag_edit
        ],
        std::array::from_fn::<_, 4, _>(|_| Some(RightDragMode::Disabled))
    );
}
#[test]
fn redesign_1319_display_order_is_count_then_up_down_left_right() {
    let mut patterns = vec![
        vec![D::Right],
        vec![D::Up, D::Right],
        vec![D::Left],
        vec![D::Down],
        vec![D::Up, D::Down],
        vec![D::Up],
    ];
    patterns.sort_by(|a, b| compare_mouse_gesture_patterns(a, b));
    assert_eq!(
        patterns,
        vec![
            vec![D::Up],
            vec![D::Down],
            vec![D::Left],
            vec![D::Right],
            vec![D::Up, D::Down],
            vec![D::Up, D::Right]
        ]
    );
}

#[test]
fn redesign_1319_settings_migration_and_db_read_keep_released_first_match() {
    let original = legacy_fixture();
    let mut settings: crate::settings::Settings =
        serde_json::from_value(serde_json::json!({"ring_shortcuts":original})).unwrap();
    crate::settings::apply_load_time_migrations(&mut settings);
    assert_legacy_boundary(&original, &settings.ring_shortcuts);
    let tmp = tempfile::tempdir().unwrap();
    let db = crate::settings_db::SettingsDb::create_new(tmp.path()).unwrap();
    settings.ring_shortcuts = original.clone();
    db.save_full(&settings).unwrap();
    let mut loaded = db.load_into_settings().unwrap();
    crate::settings::apply_load_time_migrations(&mut loaded);
    assert_legacy_boundary(&original, &loaded.ring_shortcuts);
}
#[test]
fn redesign_1319_default_and_reset_profiles_are_already_boundary_fixed_points() {
    for mut settings in [
        RingShortcutSettings::default(),
        RingShortcutSettings::clean_install_defaults(),
    ] {
        let original = settings.clone();
        settings.sanitize();
        assert_eq!(settings, original);
        for &context in RightDragContext::all() {
            settings.reset_mouse_gesture_profile(context);
        }
        let original = settings.clone();
        settings.sanitize();
        assert_eq!(settings, original);
    }
}

#[test]
fn redesign_1319_legacy_json_import_migrates_before_writing_its_database() {
    let guard = crate::settings_db::DataDirOverrideGuard::new();
    let original = legacy_fixture();
    let mut settings = crate::settings::Settings::default();
    settings.ring_shortcuts = original.clone();
    std::fs::write(
        guard.path().join("settings.json"),
        serde_json::to_string(&settings).unwrap(),
    )
    .unwrap();
    let (db, loaded) = crate::settings_db::migrate_from_settings_json(guard.path()).unwrap();
    assert_legacy_boundary(&original, &loaded.ring_shortcuts);
    assert_legacy_boundary(&original, &db.load_into_settings().unwrap().ring_shortcuts);
}

/// 512 unique, canonical eight-stroke shapes fit the public frame limit but
/// exceed a single response item's budget even after normalizing saved rows.
pub(crate) fn large_distinct_gesture_bindings() -> Vec<MouseGestureBinding> {
    let mut rows = Vec::new();
    for mut number in 0..65_536 {
        let mut pattern = Vec::new();
        for _ in 0..8 {
            pattern.push([D::Up, D::Down, D::Left, D::Right][number % 4]);
            number /= 4;
        }
        if pattern.windows(2).any(|pair| pair[0] == pair[1]) {
            continue;
        }
        rows.push(MouseGestureBinding::new(
            pattern,
            RingActionId::MinimizeWindow,
        ));
        if rows.len() == 512 {
            break;
        }
    }
    assert_eq!(rows.len(), 512);
    assert_eq!(
        rows.iter()
            .map(|r| r.pattern.clone())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        rows.len()
    );
    let mut settings = RingShortcutSettings::default();
    settings.mouse_gestures_image.bindings = rows.clone();
    settings.sanitize();
    assert_eq!(settings.mouse_gestures_image.bindings, rows);
    rows
}

#[test]
fn redesign_1319_development_eight_strokes_and_key_ids_survive_independently_of_released_oracle() {
    let screen = Screen::Grid;
    let key = crate::keymap::KeyAction::all()
        .iter()
        .copied()
        .find(|k| {
            let a = RingActionId::Key(*k);
            route::canonical(a.clone(), screen, route::AssignmentInput::Gesture) == a
                && route::assigned_route(
                    &a,
                    screen,
                    route::AssignmentInput::Gesture,
                    route::NEW_ASSIGNMENT_SCREENS,
                )
                .selectable
                .is_ok()
        })
        .unwrap();
    let mut settings = RingShortcutSettings::default();
    settings.mouse_gestures_grid.bindings = (5..=8)
        .map(|n| {
            MouseGestureBinding::new(
                (0..n)
                    .map(|i| if i % 2 == 0 { D::Up } else { D::Down })
                    .collect(),
                RingActionId::Key(key),
            )
        })
        .collect();
    let before = settings.mouse_gestures_grid.clone();
    settings.sanitize();
    assert_eq!(settings.mouse_gestures_grid, before);
}

#[test]
fn redesign_1319_publicly_savable_four_stroke_rows_keep_the_released_first_match() {
    let mut settings = RingShortcutSettings::default();
    for &context in RightDragContext::all() {
        let (a, b) = fixture_actions(context);
        settings.mouse_gesture_profile_mut(context).bindings = vec![
            MouseGestureBinding::new(vec![D::Right, D::Down], a.clone()),
            MouseGestureBinding::new(vec![D::Right], b.clone()),
            MouseGestureBinding::new(vec![D::Right, D::Down], b.clone()),
            MouseGestureBinding::new(vec![D::Down], RingActionId::None),
            MouseGestureBinding::new(vec![D::Down], b),
            MouseGestureBinding::new(vec![D::Up, D::Left], a),
        ];
    }
    let before = settings.clone();
    settings.sanitize();
    for &context in RightDragContext::all() {
        let old = before.mouse_gesture_profile(context);
        for row in &old.bindings {
            assert!(row.pattern.len() <= 4 && !row.action.as_str().starts_with("key:"));
            let expected = released_action(old, &row.pattern, context);
            assert_eq!(
                settings
                    .mouse_gesture_profile(context)
                    .action_for_pattern(&row.pattern),
                expected
            );
            let screen = route::screen_for_right_drag(context);
            assert_eq!(
                route::resolve(
                    &settings,
                    screen,
                    AssignmentSlot::Gesture(&row.pattern),
                    route::NEW_ASSIGNMENT_SCREENS
                )
                .action,
                expected
            );
        }
        let rows = &settings.mouse_gesture_profile(context).bindings;
        assert_eq!(
            rows,
            &vec![
                old.bindings[0].clone(),
                old.bindings[1].clone(),
                old.bindings[5].clone()
            ]
        );
    }
}
