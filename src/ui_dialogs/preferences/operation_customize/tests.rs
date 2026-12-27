use super::right_drag::right_drag_context;
use super::*;

use crate::keymap::{Chord, KeyName, Keymap};

use crate::ring_shortcut::{MouseGestureBinding, MouseGestureDirection as D, RingShortcutSettings};

const ALL_SCREENS: &[Screen] = route::NEW_ASSIGNMENT_SCREENS;

/// The part of a draft that these calculation tests need.
struct Draft {
    settings: Settings,
    assignment_screens: &'static [Screen],
}

fn state() -> Draft {
    Draft {
        settings: Settings::default(),
        assignment_screens: route::NEW_ASSIGNMENT_SCREENS,
    }
}

fn build_current(state: &mut Draft) -> std::sync::Arc<Vec<catalog::Row>> {
    catalog::build(&state.settings, state.assignment_screens)
}

// Writes a saved value as an older version could have left it, without the
// admission of `change::calculate`.
pub(super) fn write_fixture(
    settings: &mut RingShortcutSettings,
    screen: Screen,
    input: &Input,
    value: Option<RingActionId>,
) {
    let value = value.map(|a| route::canonical(a, screen, input.kind()));
    if screen.is_added() {
        let hides_inherited =
            matches!(input, Input::Gesture(p) if inherits_gesture(settings, screen, p));
        let fields = settings.screens.entry(screen.name().into()).or_default();
        match input {
            Input::Button(b) => *fields.button_mut(*b) = value,
            Input::Ring(d) => {
                let key = route::direction_name(*d);
                if let Some(value) = value {
                    fields.ring.insert(key.into(), value);
                } else {
                    fields.ring.remove(key);
                }
            }
            Input::Gesture(p) => {
                if let Some(action) = value {
                    if let Some(b) = fields.gestures.iter_mut().find(|b| b.pattern == *p) {
                        b.action = action;
                    } else if action != RingActionId::None || hides_inherited {
                        fields.gestures.push(MouseGestureBinding {
                            pattern: p.clone(),
                            action,
                        });
                    }
                } else if let Some(index) = fields.gestures.iter().position(|b| b.pattern == *p) {
                    fields.gestures.remove(index);
                }
            }
            _ => return,
        }
        if fields.is_empty() {
            settings.screens.remove(screen.name());
        }
    } else {
        let context = route::legacy_context(screen);
        if let Input::Gesture(pattern) = input {
            if value == Some(RingActionId::None) || value.is_none() {
                if let Some(row) = gesture_rows_mut(settings, screen)
                    .iter_mut()
                    .find(|b| b.pattern == *pattern)
                {
                    row.action = RingActionId::None;
                }
                return;
            }
        }
        let value = value.unwrap_or_default();
        match input {
            Input::Button(b) => {
                let p = settings.mouse_button_profile_mut(context);
                match b {
                    MouseButtonSlot::Back => p.back = value,
                    MouseButtonSlot::Forward => p.forward = value,
                    MouseButtonSlot::Middle => p.middle = value,
                }
            }
            Input::Ring(d) => settings.profile_mut(context).slots[d.slot_index()] = value,
            Input::Gesture(pattern) => {
                let ctx = match context {
                    RingShortcutContext::Grid => RightDragContext::Grid,
                    RingShortcutContext::ImageFullscreen => RightDragContext::ImageFullscreen,
                    RingShortcutContext::VideoFullscreen => RightDragContext::VideoFullscreen,
                };
                let p = settings.mouse_gesture_profile_mut(ctx);
                if let Some(b) = p.bindings.iter_mut().find(|b| b.pattern == *pattern) {
                    b.action = value;
                } else {
                    p.bindings.push(MouseGestureBinding {
                        pattern: pattern.clone(),
                        action: value,
                    });
                }
            }
            _ => {}
        }
    }
}

pub fn gesture_rows_mut(
    settings: &mut RingShortcutSettings,
    screen: Screen,
) -> &mut Vec<MouseGestureBinding> {
    if screen.is_added() {
        &mut settings
            .screens
            .entry(screen.name().into())
            .or_default()
            .gestures
    } else {
        &mut settings
            .mouse_gesture_profile_mut(controls::right_drag_context_for_ring_context(
                route::legacy_context(screen),
            ))
            .bindings
    }
}

/// An added screen's explicit "none" hides the shape it would otherwise inherit.
fn inherits_gesture(settings: &RingShortcutSettings, screen: Screen, pattern: &[D]) -> bool {
    let inherited = if !screen.is_added() {
        return false;
    } else if screen.is_edit() {
        &settings.mouse_gestures_edit.bindings
    } else {
        &settings.mouse_gestures_image.bindings
    };
    inherited
        .iter()
        .find(|b| b.pattern == pattern)
        .is_some_and(|b| b.action != RingActionId::None)
}

#[test]
fn current_input_sources_remain_visible_when_ring_pad_or_gesture_mode_is_disabled() {
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let inputs = [
        Input::Button(MouseButtonSlot::Back),
        Input::Ring(RingDirection::Up),
        Input::Gesture(vec![D::Left, D::Down]),
    ];
    for input in &inputs {
        write_fixture(
            &mut s.settings.ring_shortcuts,
            Screen::Grid,
            input,
            Some(RingActionId::CopyFiles),
        );
    }
    for gamepad in [false, true] {
        for mode in [
            crate::ring_shortcut::RightDragMode::Disabled,
            crate::ring_shortcut::RightDragMode::RingShortcut,
            crate::ring_shortcut::RightDragMode::MouseGesture,
        ] {
            s.settings.gamepad_enabled = gamepad;
            s.settings
                .ring_shortcuts
                .set_right_drag_mode(RightDragContext::Grid, mode);
            let rows = build_current(&mut s);
            let row = rows
                .iter()
                .find(|r| {
                    r.target == controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles)
                })
                .unwrap();
            for (input, groups) in inputs.iter().zip([&row.mouse, &row.ring, &row.gestures]) {
                assert!(
                    groups
                        .iter()
                        .any(|g| &g.input == input && g.screens.contains(&Screen::Grid))
                );
            }
        }
    }
}

#[test]
fn current_catalog_projects_every_native_key_binding_and_all_input_sources() {
    let started = std::time::Instant::now();
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let initial = build_current(&mut s);
    let mut cases = Vec::new();
    for &action in KeyAction::all().iter().filter(|a| a.is_user_facing()) {
        assert!(
            initial
                .iter()
                .any(|r| r.target == controls::OperationOverviewTarget::Key(action)),
            "{action:?}"
        );
        for (context, native) in crate::ring_shortcut::ring_bindings_for_key_action(action) {
            // The held key cannot be assigned; the toggle owns the shared command.
            let target = if action == KeyAction::FsZoomMode && native == RingActionId::ImageZoomMode
            {
                controls::OperationOverviewTarget::Key(KeyAction::FsZoomModeToggle)
            } else {
                controls::OperationOverviewTarget::Key(action)
            };
            cases.push((target, route::screen_for_context(context), native));
        }
    }
    for &context in RingShortcutContext::all() {
        let screen = route::screen_for_context(context);
        for action in RingActionId::available_for_context(context)
            .into_iter()
            .filter(|a| *a != RingActionId::None && row_owner::key(a, screen).is_none())
        {
            cases.push((
                controls::OperationOverviewTarget::Ring {
                    context,
                    action: action.clone(),
                },
                screen,
                action,
            ));
        }
    }
    // Share a build across every non-overlapping physical slot. Aliases with
    // the same assignment share the slot too, but each logical row is checked.
    type Case = (
        controls::OperationOverviewTarget,
        Screen,
        Input,
        RingActionId,
    );
    let mut batches: Vec<Vec<Case>> = Vec::new();
    for (target, screen, action) in cases {
        for input in [
            Input::Button(MouseButtonSlot::Back),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Left, D::Down]),
        ] {
            let action = route::canonical(action.clone(), screen, input.kind());
            if route::assigned_route(&action, screen, input.kind(), ALL_SCREENS)
                .selectable
                .is_err()
            {
                continue;
            }
            let index = batches
                .iter()
                .position(|batch| {
                    batch
                        .iter()
                        .all(|(_, s, i, a)| *s != screen || *i != input || *a == action)
                })
                .unwrap_or(batches.len());
            if index == batches.len() {
                batches.push(Vec::new());
            }
            batches[index].push((target.clone(), screen, input, action));
        }
    }
    let build_count = batches.len();
    let mut slowest = std::time::Duration::ZERO;
    for batch in batches {
        s.settings.ring_shortcuts = RingShortcutSettings::default();
        for (_, screen, input, action) in &batch {
            write_fixture(
                &mut s.settings.ring_shortcuts,
                *screen,
                input,
                Some(action.clone()),
            );
        }
        let before = s.settings.ring_shortcuts.clone();
        let build_started = std::time::Instant::now();
        let rows = build_current(&mut s);
        slowest = slowest.max(build_started.elapsed());
        for (target, screen, input, _) in batch {
            let row = rows.iter().find(|r| r.target == target).unwrap();
            let groups = match input {
                Input::Button(_) => &row.mouse,
                Input::Ring(_) => &row.ring,
                _ => &row.gestures,
            };
            assert!(
                groups
                    .iter()
                    .any(|g| g.input == input && g.screens.contains(&screen)),
                "{target:?} {screen:?} {input:?}"
            );
        }
        let zoom = rows
            .iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(KeyAction::FsZoomMode))
            .unwrap();
        assert!(zoom.mouse.is_empty() && zoom.ring.is_empty() && zoom.gestures.is_empty());
        assert_eq!(s.settings.ring_shortcuts, before);
    }
    eprintln!(
        "catalog: {build_count} builds, max={slowest:?}, total={:?}",
        started.elapsed()
    );
}

#[test]
fn current_native_alias_contracts_keep_contexts_and_shared_descriptions() {
    use crate::ring_shortcut::ring_bindings_for_key_action as bindings;
    use RingShortcutContext::{Grid, ImageFullscreen as Image, VideoFullscreen as Video};
    for (key, context, ring) in [
        (
            KeyAction::GridPhysicalParentFolder,
            Grid,
            RingActionId::GridPhysicalParentFolder,
        ),
        (
            KeyAction::FsPageOverviewToggle,
            Image,
            RingActionId::ImagePageOverview,
        ),
        (
            KeyAction::GridOrganizeFiles,
            Grid,
            RingActionId::GridOrganizeFiles,
        ),
        (
            KeyAction::FsFitModeCycle,
            Image,
            RingActionId::ImageFitModeCycle,
        ),
        (
            KeyAction::GridOpenPreferences,
            Grid,
            RingActionId::OpenPreferences,
        ),
        (
            KeyAction::GridOpenOperationCustomize,
            Grid,
            RingActionId::OpenOperationCustomize,
        ),
        (
            KeyAction::VideoSeekBackSmall,
            Video,
            RingActionId::VideoSeekBackSmall,
        ),
        (
            KeyAction::VideoSeekForwardSmall,
            Video,
            RingActionId::VideoSeekForwardSmall,
        ),
        (
            KeyAction::VideoSeekBackMedium,
            Video,
            RingActionId::VideoSeekBackMedium,
        ),
        (
            KeyAction::VideoSeekForwardMedium,
            Video,
            RingActionId::VideoSeekForwardMedium,
        ),
        (
            KeyAction::VideoSeekBackLarge,
            Video,
            RingActionId::VideoSeekBackLarge,
        ),
        (
            KeyAction::VideoSeekForwardLarge,
            Video,
            RingActionId::VideoSeekForwardLarge,
        ),
        (
            KeyAction::FsSpreadStepPrev,
            Image,
            RingActionId::ImageSpreadStepPrev,
        ),
        (
            KeyAction::FsSpreadStepNext,
            Image,
            RingActionId::ImageSpreadStepNext,
        ),
    ] {
        assert_eq!(bindings(key), vec![(context, ring.clone())]);
        for input in route::AssignmentInput::all() {
            assert!(
                route::assigned_route(
                    &ring,
                    route::screen_for_context(context),
                    input,
                    ALL_SCREENS
                )
                .selectable
                .is_ok()
            );
        }
    }
    for key in [KeyAction::FsZoomIn, KeyAction::FsZoomOut] {
        assert!(bindings(key).is_empty());
    }
    for (grid, image, ring) in [
        (
            KeyAction::GridCopyFiles,
            KeyAction::FsCopyFiles,
            RingActionId::CopyFiles,
        ),
        (
            KeyAction::GridCopyPath,
            KeyAction::FsCopyPath,
            RingActionId::ImageCopyPath,
        ),
        (
            KeyAction::GridCopyFileName,
            KeyAction::FsCopyFileName,
            RingActionId::ImageCopyFileName,
        ),
        (
            KeyAction::GridCopyImage,
            KeyAction::FsCopyImage,
            RingActionId::ImageCopyToClipboard,
        ),
        (
            KeyAction::GridCopyEditedImage,
            KeyAction::FsCopyEditedImage,
            RingActionId::CopyEditedImage,
        ),
    ] {
        for (key, context) in [(grid, Grid), (image, Image)] {
            assert_eq!(bindings(key), vec![(context, ring.clone())]);
            for input in route::AssignmentInput::all() {
                assert!(
                    route::assigned_route(
                        &ring,
                        route::screen_for_context(context),
                        input,
                        ALL_SCREENS
                    )
                    .selectable
                    .is_ok()
                );
            }
        }
    }
    let mut s = state();
    for (script, count) in [(true, 20), (false, 44)] {
        let rings: Vec<_> = RingActionId::available_for_context(Grid)
            .into_iter()
            .filter(|r| {
                if script {
                    r.script_slot_key_action().is_some()
                } else {
                    r.saved_group_key_action().is_some()
                }
            })
            .collect();
        assert_eq!(rings.len(), count);
        for ring in rings {
            let key = if script {
                ring.script_slot_key_action()
            } else {
                ring.saved_group_key_action()
            }
            .unwrap();
            let actual = bindings(key);
            assert_eq!(actual.len(), 3);
            if script {
                assert_eq!(
                    crate::keymap::compact_key_action_label(key),
                    key.description()
                );
            }
            for &context in RingShortcutContext::all() {
                assert!(actual.contains(&(context, ring.clone())));
                assert_eq!(
                    controls::ring_action_detail_label(&ring, context),
                    controls::key_action_detail_label(key)
                );
                if !script {
                    assert_eq!(ring.label_for_context(context), key.description());
                }
            }
        }
    }
    for &context in RingShortcutContext::all() {
        s.settings.ring_shortcuts.profile_mut(context).slots[0] = RingActionId::ScriptSlot1;
        s.settings.ring_shortcuts.profile_mut(context).slots[1] = RingActionId::OpenCollection1;
    }
    let rows = build_current(&mut s);
    for (key, ring) in [
        (KeyAction::ScriptSlot1, RingActionId::ScriptSlot1),
        (
            KeyAction::GridOpenCollection1,
            RingActionId::OpenCollection1,
        ),
    ] {
        let row = rows
            .iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(key))
            .unwrap();
        assert_eq!(row.ring.iter().flat_map(|g| &g.screens).count(), 3);
        assert!(!rows.iter().any(|r| matches!(&r.target, controls::OperationOverviewTarget::Ring { action, .. } if *action == ring)));
    }
}

#[test]
fn catalog_order_follows_assignments_without_changing_an_old_snapshot() {
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let a = build_current(&mut s);
    let order: Vec<_> = a
        .iter()
        .filter_map(|r| {
            if let controls::OperationOverviewTarget::Key(k) = r.target {
                Some(k)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        order,
        KeyAction::all()
            .iter()
            .copied()
            .filter(|a| a.is_user_facing())
            .collect::<Vec<_>>()
    );
    s.settings
        .keymap
        .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F24)]);
    let b = build_current(&mut s);
    assert_eq!(
        b.iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles))
            .unwrap()
            .keys,
        vec!["F24"]
    );
    assert_ne!(
        a.iter()
            .find(|r| r.target == controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles))
            .unwrap()
            .keys,
        vec!["F24"]
    );
    for context in RightDragContext::all() {
        s.settings
            .ring_shortcuts
            .set_right_drag_mode(*context, crate::ring_shortcut::RightDragMode::MouseGesture);
    }
    write_fixture(
        &mut s.settings.ring_shortcuts,
        Screen::Grid,
        &Input::Button(MouseButtonSlot::Back),
        Some(RingActionId::MinimizeWindow),
    );
    s.settings.keymap.overrides.clear();
    let reset = build_current(&mut s);
    let target = controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles);
    assert_eq!(
        b.iter().find(|r| r.target == target).unwrap().keys,
        vec!["F24"]
    );
    assert_eq!(
        reset.iter().find(|r| r.target == target).unwrap().keys,
        Keymap::default().chord_labels(KeyAction::GridCopyFiles)
    );
}

#[test]
fn closed_screens_preserve_legacy_candidates_and_draft() {
    let mut state = state();
    state.assignment_screens = &[];
    let before = serde_json::to_value(&state.settings).unwrap();
    assert_eq!(model::screens(&[]), model::PRIMARY);
    for &c in RingShortcutContext::all() {
        let s = route::screen_for_context(c);
        for input in route::AssignmentInput::all() {
            let actual: Vec<_> = candidates::inventory(s, input, &[])
                .into_iter()
                .filter(|(_, r)| r.is_ok())
                .map(|(a, _)| a)
                .collect();
            let expected = match input {
                route::AssignmentInput::Ring => RingActionId::available_for_context(c),
                route::AssignmentInput::MouseButton => {
                    RingActionId::available_for_mouse_button_context(c)
                }
                route::AssignmentInput::Gesture => RingActionId::available_for_right_drag_context(
                    controls::right_drag_context_for_ring_context(c),
                ),
            };
            assert_eq!(actual.len(), expected.len());
            for a in expected {
                assert!(actual.contains(&a), "missing {a:?}");
            }
        }
    }
    assert_eq!(serde_json::to_value(&state.settings).unwrap(), before);
}

#[test]
fn unedited_ok_keeps_saved_operation_values_with_closed_and_released_screens() {
    for screens in [&[][..], route::NEW_ASSIGNMENT_SCREENS] {
        unedited_ok_keeps_saved_operation_values(screens);
    }
}

fn unedited_ok_keeps_saved_operation_values(screens: &'static [Screen]) {
    let mut app = crate::app::setup_app_for_test();
    app.settings.ring_shortcuts=serde_json::from_str(r#"{"mouse_buttons_grid":{"back":"copy_files","forward":"none","middle":"none"},"mouse_gestures_image":{"bindings":[{"pattern":["up","right"],"action":"copy_files"}]}}"#).unwrap();
    app.settings.ring_shortcuts.sanitize_with_screens(screens);
    let before =
        crate::operation_customize_share::OperationCustomizeBundle::from_settings(&app.settings);
    let mut draft = super::super::tests::preferences_state_for_test(&app.settings);
    draft.assignment_screens = screens;
    app.apply_operation_customize_state(Box::new(draft));
    assert_eq!(before.ring_shortcuts, app.settings.ring_shortcuts);
    assert_eq!(before.keymap, app.settings.keymap);
    let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
    let persisted = db.load_into_settings().unwrap();
    assert_eq!(before.ring_shortcuts, persisted.ring_shortcuts);
    assert_eq!(before.keymap, persisted.keymap);
}

#[test]
fn common_values_use_canonical_meanings_and_detect_differences() {
    let mut settings = RingShortcutSettings::default();
    let input = Input::Button(MouseButtonSlot::Back);
    for &s in model::PRIMARY {
        write_fixture(&mut settings, s, &input, Some(RingActionId::CopyFiles));
    }
    assert_eq!(
        model::common(&settings, &input, ALL_SCREENS),
        Some(RingActionId::CopyFiles)
    );
    write_fixture(
        &mut settings,
        Screen::Video,
        &input,
        Some(RingActionId::None),
    );
    assert!(model::common(&settings, &input, ALL_SCREENS).is_none());
}

#[test]
fn inheritance_explicit_none_and_own_value_round_trip_through_settings_db() {
    let mut settings = Settings::default();
    let input = Input::Button(MouseButtonSlot::Middle);
    write_fixture(
        &mut settings.ring_shortcuts,
        Screen::Erase,
        &input,
        Some(RingActionId::None),
    );
    write_fixture(
        &mut settings.ring_shortcuts,
        Screen::Crop,
        &input,
        Some(RingActionId::CopyFiles),
    );
    let descriptions: Vec<_> = [Screen::PageOverview, Screen::Erase, Screen::Crop]
        .iter()
        .map(|&s| model::description(&settings.ring_shortcuts, s, &input, ALL_SCREENS))
        .collect();
    assert!(descriptions[0].starts_with("画像と同じ"));
    assert!(descriptions[1].contains("この画面では使わない"));
    assert!(descriptions[2].contains("この画面の設定"));
    let temp = tempfile::tempdir().unwrap();
    let db = crate::settings_db::SettingsDb::create_new(temp.path()).unwrap();
    db.save_full(&settings).unwrap();
    drop(db);
    let db = crate::settings_db::SettingsDb::open(temp.path()).unwrap();
    let loaded = db.load_into_settings().unwrap();
    for (i, s) in [Screen::PageOverview, Screen::Erase, Screen::Crop]
        .iter()
        .enumerate()
    {
        assert_eq!(
            model::description(&loaded.ring_shortcuts, *s, &input, ALL_SCREENS),
            descriptions[i]
        );
    }
}

#[test]
fn all_actions_have_known_categories_and_hidden_reasons_stay_hidden() {
    for &k in KeyAction::all() {
        assert!(candidates::CATEGORIES.contains(&k.assignment_category()));
    }
    for s in Screen::all() {
        for kind in route::AssignmentInput::all() {
            for (a, result) in candidates::inventory(s, kind, ALL_SCREENS) {
                assert!(candidates::CATEGORIES.contains(&candidates::category(&a, s)));
                assert!(!matches!(
                    result,
                    Err(route::Unavailable::Unconnected | route::Unavailable::Unknown)
                ));
            }
        }
    }
}

#[test]
fn every_action_on_a_conflicting_key_and_each_script_scope_remains_independent() {
    let mut s = state();
    let chord = Chord::key(KeyName::F13);
    let actions = [
        KeyAction::ScriptSlot1,
        KeyAction::GridScriptSlot1,
        KeyAction::FsImageScriptSlot1,
        KeyAction::FsVideoScriptSlot1,
    ];
    for a in actions {
        s.settings.keymap.set_override_chords(a, vec![chord]);
    }
    let keymap = Keymap::from_settings(&s.settings.keymap);
    for a in actions {
        assert!(controls::actions_for_chord(&keymap, chord, None).contains(&a));
    }
    s.settings.keymap.disable_action(KeyAction::GridScriptSlot1);
    let keymap = Keymap::from_settings(&s.settings.keymap);
    assert!(
        !controls::actions_for_chord(&keymap, chord, None).contains(&KeyAction::GridScriptSlot1)
    );
    for a in [
        KeyAction::ScriptSlot1,
        KeyAction::FsImageScriptSlot1,
        KeyAction::FsVideoScriptSlot1,
    ] {
        assert!(controls::actions_for_chord(&keymap, chord, None).contains(&a));
    }
}

#[test]
fn all_twenty_script_slots_in_four_scopes_are_individually_editable() {
    let mut s = state();
    let chord = Chord::key(KeyName::F13);
    let mut actions = Vec::new();
    for slot in 1..=20 {
        for prefix in [
            "ScriptSlot",
            "GridScriptSlot",
            "FsImageScriptSlot",
            "FsVideoScriptSlot",
        ] {
            let a = KeyAction::parse_ini_name(&format!("{prefix}{slot}")).unwrap();
            s.settings.keymap.set_override_chords(a, vec![chord]);
            actions.push(a);
        }
    }
    for &target in &actions {
        let mut changed = s.settings.keymap.clone();
        changed.disable_action(target);
        let map = Keymap::from_settings(&changed);
        for &a in &actions {
            assert_eq!(
                map.effective_chords(a).contains(&chord),
                a != target,
                "{a:?} after changing {target:?}"
            );
        }
    }
}

#[test]
fn assignment_names_and_inline_conditions_are_literal_and_screen_scoped() {
    assert_eq!(
        route::Condition::VideoOnly.inline_message(),
        "動画のとき。音楽では使えません"
    );
    assert_eq!(KeyAction::GlobalOpenFolder.assignment_category(), "場所");
    assert!(candidates::CATEGORIES.contains(&"ウィンドウ"));
    assert_eq!(
        KeyAction::ToggleDetachedViewerMode.assignment_category(),
        "ウィンドウ"
    );
    assert_eq!(drag_context_label(RightDragContext::EditMode), "編集画面");
    assert_eq!(RightDragContext::EditMode.label(), "編集モード");
}

fn persisted_catalog_contract(kind: route::AssignmentInput) {
    for screen in Screen::all() {
        let mut declared = RingActionId::available_for_context(route::legacy_context(screen));
        declared.extend(
            KeyAction::all()
                .iter()
                .copied()
                .filter(|k| k.is_user_facing())
                .map(RingActionId::Key),
        );
        let mut expected = Vec::new();
        for a in declared {
            let a = route::canonical(a, screen, kind);
            if a != RingActionId::None
                && route::assigned_route(&a, screen, kind, ALL_SCREENS)
                    .selectable
                    .is_ok()
                && !expected.contains(&a)
            {
                expected.push(a);
            }
        }
        let actual: Vec<_> = candidates::inventory(screen, kind, ALL_SCREENS)
            .into_iter()
            .filter(|(a, r)| *a != RingActionId::None && r.is_ok())
            .map(|(a, _)| a)
            .collect();
        assert_eq!(actual.len(), expected.len());
        assert!(expected.iter().all(|a| actual.contains(a)));
        let capacity = match kind {
            route::AssignmentInput::MouseButton => 3,
            route::AssignmentInput::Ring => 8,
            route::AssignmentInput::Gesture => expected.len().max(1),
        };
        for batch in expected.chunks(capacity) {
            let mut s = state();
            s.assignment_screens = ALL_SCREENS;
            let mut cases = Vec::new();
            for (i, action) in batch.iter().enumerate() {
                let input = match kind {
                    route::AssignmentInput::MouseButton => Input::Button(
                        [
                            MouseButtonSlot::Back,
                            MouseButtonSlot::Forward,
                            MouseButtonSlot::Middle,
                        ][i],
                    ),
                    route::AssignmentInput::Ring => Input::Ring(RingDirection::all()[i]),
                    route::AssignmentInput::Gesture => {
                        let mut n = i;
                        let mut pattern = vec![D::all()[n % 4]];
                        n /= 4;
                        for _ in 1..8 {
                            let previous = pattern.last().unwrap();
                            let choices: Vec<_> =
                                D::all().iter().copied().filter(|d| d != previous).collect();
                            pattern.push(choices[n % 3]);
                            n /= 3;
                        }
                        Input::Gesture(pattern)
                    }
                };
                write_fixture(
                    &mut s.settings.ring_shortcuts,
                    screen,
                    &input,
                    Some(action.clone()),
                );
                cases.push((input, action.clone()));
            }
            let json = serde_json::to_string(&s.settings.ring_shortcuts).unwrap();
            s.settings.ring_shortcuts = serde_json::from_str(&json).unwrap();
            s.settings.ring_shortcuts.sanitize_with_screens(ALL_SCREENS);
            let rows = build_current(&mut s);
            for (input, action) in cases {
                let found: Vec<_> = rows
                    .iter()
                    .filter(|r| {
                        let groups = match kind {
                            route::AssignmentInput::MouseButton => &r.mouse,
                            route::AssignmentInput::Ring => &r.ring,
                            route::AssignmentInput::Gesture => &r.gestures,
                        };
                        groups
                            .iter()
                            .any(|g| g.input == input && g.screens.contains(&screen))
                    })
                    .collect();
                assert_eq!(found.len(), 1, "{screen:?}: {action:?}");
                let expected_owner = independent_owner(&action, screen);
                assert_eq!(found[0].target, expected_owner, "{screen:?} {action:?}");
                assert!(row_owner::accepts(
                    &found[0].target,
                    screen,
                    kind,
                    ALL_SCREENS
                ));

                let target = match &found[0].target {
                    controls::OperationOverviewTarget::Key(k) => RingActionId::Key(*k),
                    controls::OperationOverviewTarget::Ring { action, .. } => action.clone(),
                };
                assert!(
                    model::equivalent(&action, screen, &target, screen, kind),
                    "{action:?} != {target:?}"
                );
                assert_eq!(
                    model::resolved(&s.settings.ring_shortcuts, screen, &input, ALL_SCREENS).action,
                    action
                );
            }
        }
    }
}

#[test]
fn every_selectable_screen_action_has_exactly_one_catalog_row() {
    persisted_catalog_contract(route::AssignmentInput::Gesture);
}

#[test]
fn persisted_buttons_have_one_independently_declared_owner() {
    persisted_catalog_contract(route::AssignmentInput::MouseButton);
}

#[test]
fn persisted_ring_has_one_independently_declared_owner() {
    persisted_catalog_contract(route::AssignmentInput::Ring);
}

#[test]
fn shared_collection_and_copy_assignments_have_only_their_semantic_owner() {
    let mut s = state();
    let input = Input::Button(MouseButtonSlot::Back);
    for screen in model::PRIMARY {
        write_fixture(
            &mut s.settings.ring_shortcuts,
            *screen,
            &input,
            Some(RingActionId::OpenCollection1),
        );
    }
    let rows = build_current(&mut s);
    let owners: Vec<_> = rows
        .iter()
        .filter(|r| r.mouse.iter().any(|g| g.input == input))
        .collect();
    assert_eq!(owners.len(), 1);
    assert_eq!(
        owners[0].target,
        controls::OperationOverviewTarget::Key(KeyAction::GridOpenCollection1)
    );
    assert_eq!(owners[0].mouse[0].screens, model::PRIMARY);
    for screen in model::PRIMARY {
        write_fixture(
            &mut s.settings.ring_shortcuts,
            *screen,
            &input,
            Some(RingActionId::CopyFiles),
        );
    }
    let rows = build_current(&mut s);
    for screen in model::PRIMARY {
        let owners: Vec<_> = rows
            .iter()
            .filter(|r| {
                r.mouse
                    .iter()
                    .any(|g| g.input == input && g.screens.contains(screen))
            })
            .collect();
        assert_eq!(owners.len(), 1, "{screen:?}");
        assert_eq!(
            owners[0].target,
            match screen {
                Screen::Grid => controls::OperationOverviewTarget::Key(KeyAction::GridCopyFiles),
                Screen::Image => controls::OperationOverviewTarget::Key(KeyAction::FsCopyFiles),
                _ => controls::OperationOverviewTarget::Ring {
                    context: RingShortcutContext::VideoFullscreen,
                    action: RingActionId::CopyFiles
                },
            }
        );
    }
}

fn independent_owner(action: &RingActionId, screen: Screen) -> controls::OperationOverviewTarget {
    use controls::OperationOverviewTarget as Target;
    if let RingActionId::Key(key) = action {
        return Target::Key(*key);
    }
    if let Some(key) = action
        .script_slot_key_action()
        .or_else(|| action.saved_group_key_action())
    {
        return Target::Key(key);
    }
    let release = KeyAction::all().iter().copied().find(|k| {
        !(*k == KeyAction::FsZoomMode && *action == RingActionId::ImageZoomMode)
            && crate::ring_shortcut::ring_bindings_for_key_action(*k)
                .iter()
                .any(|(c, a)| route::screen_for_context(*c) == screen && a == action)
    });
    release
        .or_else(|| route::row_key(action, screen))
        .map(Target::Key)
        .unwrap_or_else(|| Target::Ring {
            context: route::legacy_context(screen),
            action: action.clone(),
        })
}

#[test]
fn stage4_retained_non_candidates_survive_unrelated_edit_ok_and_reload() {
    let mut actions = Vec::new();
    for &context in RingShortcutContext::all() {
        actions.extend(RingActionId::available_for_context(context));
    }
    actions.extend(KeyAction::all().iter().copied().map(RingActionId::Key));
    let mut checked = 0;
    let mut retained_non_candidates = 0;
    for &screen in model::PRIMARY {
        for input in [
            Input::Button(MouseButtonSlot::Back),
            Input::Ring(RingDirection::Up),
            Input::Gesture(vec![D::Up, D::Right]),
        ] {
            // The list depends only on the screen and the input.
            let inventory =
                candidates::inventory(screen, input.kind(), route::NEW_ASSIGNMENT_SCREENS);
            for action in &actions {
                let mut ring = RingShortcutSettings::default();
                write_fixture(&mut ring, screen, &input, Some(action.clone()));
                ring.sanitize();
                let retained =
                    model::resolved(&ring, screen, &input, route::NEW_ASSIGNMENT_SCREENS).action;
                if retained == RingActionId::None {
                    continue;
                }
                checked += 1;
                if inventory.iter().any(|(a, r)| *a == retained && r.is_ok()) {
                    continue;
                }
                retained_non_candidates += 1;
                let mut app = crate::app::setup_app_for_test();
                app.settings.ring_shortcuts = ring;
                let before = model::resolved(
                    &app.settings.ring_shortcuts,
                    screen,
                    &input,
                    route::NEW_ASSIGNMENT_SCREENS,
                )
                .action;
                let mut draft = super::super::tests::preferences_state_for_test(&app.settings);
                draft.settings.gamepad_enabled = !draft.settings.gamepad_enabled;
                app.apply_operation_customize_state(Box::new(draft));
                let db = crate::settings_db::SettingsDb::open(app.tmp.path()).unwrap();
                let loaded = db.load_into_settings().unwrap();
                assert_eq!(
                    model::resolved(
                        &loaded.ring_shortcuts,
                        screen,
                        &input,
                        route::NEW_ASSIGNMENT_SCREENS
                    )
                    .action,
                    before
                );
            }
        }
    }
    assert!(
        checked > 0,
        "the full retained-action domain must be exercised"
    );
    assert_eq!(
        retained_non_candidates, 0,
        "shipped primary-screen normalization and selectable candidates must agree"
    );
}

#[test]
fn selectable_candidate_accessible_names_are_unique_on_every_screen_and_input() {
    let mut collisions = Vec::new();
    let targets: Vec<_> = Screen::all()
        .map(model::CandidateTarget::Screen)
        .chain([
            model::CandidateTarget::Grouped,
            model::CandidateTarget::EditCommon,
        ])
        .collect();
    for target in targets {
        for input in route::AssignmentInput::all() {
            if target == model::CandidateTarget::EditCommon
                && input != route::AssignmentInput::Gesture
            {
                continue;
            }
            let rows = candidates::build_rows(target, input, ALL_SCREENS);
            for (i, row) in rows.iter().enumerate() {
                let selectable = row.result.is_ok();
                for other in rows.iter().skip(i + 1) {
                    let other_selectable = other.result.is_ok();
                    if (selectable || other_selectable) && row.accessible == other.accessible {
                        collisions.push(format!(
                            "{target:?}/{input:?}: {} ({selectable}) / {} ({other_selectable}) => {}",
                            row.action.as_str(), other.action.as_str(), row.accessible
                        ));
                    }
                }
            }
        }
    }
    assert!(
        collisions.is_empty(),
        "duplicate candidate names:\n{}",
        collisions.join("\n")
    );
}

#[test]
fn default_targets_remove_exactly_the_two_non_usual_primary_screen_pairs() {
    use controls::OperationOverviewTarget as Target;
    let mut s = state();
    s.assignment_screens = ALL_SCREENS;
    let rows = build_current(&mut s);
    let mut removed = Vec::new();
    for row in rows.iter() {
        let target = &row.target;
        let available: Vec<_> = catalog::screens(&s.settings, s.assignment_screens)
            .into_iter()
            .filter(|&screen| {
                route::AssignmentInput::all().into_iter().any(|input| {
                    row_owner::accepts(target, screen, input, ALL_SCREENS)
                        || row_owner::stored_settings(
                            &s.settings,
                            ALL_SCREENS,
                            target,
                            screen,
                            input,
                        )
                })
            })
            .collect();
        let primary: Vec<_> = available
            .iter()
            .copied()
            .filter(|s| model::PRIMARY.contains(s))
            .collect();
        let before = if primary.is_empty() {
            available
        } else {
            primary
        };
        let a = match target {
            Target::Key(k) => RingActionId::Key(*k),
            Target::Ring { action, .. } => action.clone(),
        };
        let mut expected: Vec<_> = before
            .iter()
            .copied()
            .filter(|&screen| {
                if !model::PRIMARY.contains(&screen) {
                    return true;
                }
                let conditions: Vec<_> = route::AssignmentInput::all()
                    .into_iter()
                    .filter(|&i| row_owner::accepts(target, screen, i, ALL_SCREENS))
                    .map(|i| {
                        route::assigned_route(
                            &route::canonical(a.clone(), screen, i),
                            screen,
                            i,
                            ALL_SCREENS,
                        )
                        .execution
                    })
                    .collect();
                conditions.is_empty()
                    || !conditions.iter().all(|r| {
                        r.as_ref().is_ok_and(|r| {
                            matches!(
                                r.condition,
                                route::Condition::Animation | route::Condition::MusicOnly
                            )
                        })
                    })
            })
            .collect();
        if expected.is_empty() {
            expected = before.clone();
        }
        let actual = catalog::select_targets(&s.settings, ALL_SCREENS, None, target);
        assert_eq!(actual, expected, "{target:?}");
        for screen in before {
            if !expected.contains(&screen) {
                removed.push((target.clone(), screen));
            }
        }
    }
    removed.sort_by_key(|p| format!("{p:?}"));
    let mut expected = vec![
        (Target::Key(KeyAction::VideoPlayPause), Screen::Image),
        (Target::Key(KeyAction::UndoLastAction), Screen::Video),
    ];
    expected.sort_by_key(|p| format!("{p:?}"));
    assert_eq!(removed, expected);
    assert_eq!(
        catalog::select_targets(
            &s.settings,
            ALL_SCREENS,
            Some(Screen::Image),
            &Target::Key(KeyAction::VideoPlayPause)
        ),
        vec![Screen::Image]
    );
}

#[test]
fn condition_usual_content_classification_lists_every_condition() {
    use route::Condition::*;
    for (condition, expected) in [
        (Always, true),
        (Animation, false),
        (VideoOnly, true),
        (VideoFile, true),
        (MusicOnly, false),
    ] {
        assert_eq!(condition.works_for_usual_content(), expected);
    }
}

#[test]
fn operation_scroll_style_has_fixed_solid_sized_floating_bars() {
    let old = pref_panel_scroll_style();
    let new = operation_scroll_style();
    assert!(new.floating);
    assert_eq!(new.allocated_width(), old.allocated_width());
    assert_eq!(new.floating_width, old.bar_width);
    assert_eq!(new.bar_width, old.bar_width);
    assert_eq!(new.bar_inner_margin, old.bar_inner_margin);
    assert_eq!(new.bar_outer_margin, old.bar_outer_margin);
    for opacity in [
        new.dormant_handle_opacity,
        new.active_handle_opacity,
        new.interact_handle_opacity,
        new.dormant_background_opacity,
        new.active_background_opacity,
        new.interact_background_opacity,
    ] {
        assert_eq!(opacity, 1.0);
    }
}

#[test]
fn ux_family_table_covers_every_numbered_sequence_and_candidate_owner() {
    use std::collections::{BTreeMap, HashSet};
    let mut groups = BTreeMap::<String, Vec<KeyAction>>::new();
    for &key in KeyAction::all() {
        let name = key.ini_name();
        let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
        if prefix != name {
            groups.entry(prefix.into()).or_default().push(key);
        }
    }
    let mut all = HashSet::new();
    for (id, family) in crate::keymap::OPERATION_FAMILIES.iter().enumerate() {
        let first = family.actions[0];
        for (index, &key) in family.actions.iter().enumerate() {
            assert!(all.insert(key));
            assert_eq!(crate::keymap::operation_family(key), Some(id));
            assert_eq!(key.context(), first.context());
            assert_eq!(key.assignment_category(), first.assignment_category());
            let name = key.ini_name();
            let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
            assert_eq!(name[prefix.len()..].parse::<usize>().unwrap(), index + 1);
        }
    }
    assert_eq!(crate::keymap::OPERATION_FAMILIES.len(), 14);
    assert_eq!(all.len(), 230);
    for keys in groups.values().filter(|keys| keys.len() >= 10) {
        for key in keys {
            assert!(all.contains(key), "{key:?}");
        }
    }
    for screen in Screen::all() {
        for input in route::AssignmentInput::all() {
            for row in candidates::build_rows(screen.into(), input, ALL_SCREENS) {
                if let Some(key) = row_owner::key(&row.action, screen) {
                    let name = key.ini_name();
                    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
                    if groups.get(prefix).is_some_and(|keys| keys.len() >= 10) {
                        assert!(all.contains(&key));
                    }
                }
            }
        }
    }
}

#[test]
fn ux_family_arrangement_preserves_members_and_other_rows() {
    let rows = [
        KeyAction::GlobalOpenFolder,
        KeyAction::ScriptSlot1,
        KeyAction::ScriptSlot2,
        KeyAction::GridCopyFiles,
    ];
    let mut open = std::collections::BTreeSet::new();
    let closed = families::arrange(&rows, |a| Some(*a), &open);
    assert_eq!(
        closed,
        vec![
            families::Entry::Action(0),
            families::Entry::Family {
                id: 0,
                members: vec![1, 2]
            },
            families::Entry::Action(3)
        ]
    );
    open.insert(0);
    let expanded = families::arrange(&rows, |a| Some(*a), &open);
    assert_eq!(expanded.len(), 5);
    assert_eq!(expanded[0], closed[0]);
    assert_eq!(expanded[4], closed[2]);
}

#[test]
fn ux_assignment_availability_covers_every_screen_mode_and_pad_state() {
    use crate::ring_shortcut::RightDragMode as M;
    let mut s = state();
    for screen in Screen::all() {
        for mode in [M::Disabled, M::MouseGesture, M::RingShortcut] {
            s.settings
                .ring_shortcuts
                .set_right_drag_mode(right_drag_context(screen), mode.clone());
            for pad in [false, true] {
                s.settings.gamepad_enabled = pad;
                assert_eq!(
                    right_drag::input_works(&s.settings, screen, route::AssignmentInput::Gesture),
                    mode == M::MouseGesture
                );
                assert_eq!(
                    right_drag::input_works(&s.settings, screen, route::AssignmentInput::Ring),
                    !screen.is_edit() && (mode == M::RingShortcut || pad)
                );
            }
        }
    }
}

#[test]
fn ux_script_overlap_uses_dispatch_order_and_refuses_a_third_operation_or_fixed_key() {
    let own = KeyAction::GridScriptSlot1;
    let peer = KeyAction::ScriptSlot1;
    let mut s = state();
    for key in [own, peer] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
    }
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    let conflicts = map.presented_binding_conflicts();
    let winner = crate::app::operation_script_runtime::script_slot_actions(own.context())
        .find(|k| [own, peer].contains(k))
        .unwrap();
    assert_eq!(
        key_status::overlap_message(&map, &conflicts, own, Chord::key(KeyName::F13)),
        Some(format!(
            "一覧では『{}』が優先されます",
            controls::contextual_key_action_label(winner)
        ))
    );
    s.settings
        .keymap
        .set_override_chords(KeyAction::GridCopyFiles, vec![Chord::key(KeyName::F13)]);
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            own,
            Chord::key(KeyName::F13)
        )
        .as_deref(),
        Some(key_status::OVERLAP_MESSAGE)
    );
    for key in [own, peer] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::Esc)]);
    }
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            own,
            Chord::key(KeyName::Esc)
        )
        .as_deref(),
        Some(key_status::OVERLAP_MESSAGE)
    );
}

#[test]
fn ux_script_overlap_checks_default_third_bindings_too() {
    let mut s = state();
    let third = KeyAction::GridCopyFiles;
    let chord = Keymap::from_settings(&s.settings.keymap).effective_chords(third)[0];
    for key in [KeyAction::GridScriptSlot1, KeyAction::ScriptSlot1] {
        s.settings.keymap.set_override_chords(key, vec![chord]);
    }
    assert!(s.settings.keymap.override_chord_labels(third).is_none());
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            KeyAction::GridScriptSlot1,
            chord
        )
        .as_deref(),
        Some(key_status::OVERLAP_MESSAGE)
    );
}

#[test]
fn ux_global_script_pair_uses_contextual_names_without_a_leading_screen() {
    let mut s = state();
    let own = KeyAction::ScriptSlot1;
    for key in [own, KeyAction::ScriptSlot2] {
        s.settings
            .keymap
            .set_override_chords(key, vec![Chord::key(KeyName::F13)]);
    }
    let map = Keymap::for_assignment_preview(&s.settings.keymap);
    assert_eq!(
        key_status::overlap_message(
            &map,
            &map.presented_binding_conflicts(),
            own,
            Chord::key(KeyName::F13)
        ),
        Some(format!(
            "『{}』が優先されます",
            controls::contextual_key_action_label(own)
        ))
    );
}
