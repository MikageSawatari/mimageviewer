//! Assignment catalogue and default destinations, independent of UI drafts.
use super::model::Input;
use super::*;
use controls::OperationOverviewTarget as Target;
use std::sync::Arc;
#[derive(Clone)]
pub struct InputGroup {
    pub input: Input,
    pub screens: Vec<Screen>,
}
#[derive(Clone)]
pub struct Row {
    pub target: Target,
    pub label: String,
    pub place: String,
    pub category: &'static str,
    pub keys: Vec<String>,
    pub mouse: Vec<InputGroup>,
    pub gestures: Vec<InputGroup>,
    pub ring: Vec<InputGroup>,
    pub conflict: bool,
    pub inactive: bool,
}
pub(super) fn visible_assignment(
    assigned: &route::ResolvedAssignment,
    screen: Screen,
    input: &Input,
    opened: &[Screen],
) -> bool {
    if assigned.source == route::AssignmentSource::EditCommon
        && row_owner::common_execution(&assigned.action, input.kind(), opened).is_ok()
    {
        return assigned
            .unavailable_message(screen, input.kind(), opened)
            .is_none();
    }
    !matches!(assigned.source, route::AssignmentSource::Image)
        || assigned
            .unavailable_message(screen, input.kind(), opened)
            .is_none()
}

pub(super) fn screens(settings: &Settings, opened: &[Screen]) -> Vec<Screen> {
    Screen::all()
        .filter(|s| {
            !s.is_added()
                || opened.contains(s)
                || settings.ring_shortcuts.screens.contains_key(s.name())
        })
        .collect()
}
pub(super) fn build(settings: &Settings, opened: &[Screen]) -> Arc<Vec<Row>> {
    let keymap = crate::keymap::Keymap::for_assignment_preview(&settings.keymap);
    let conflicts = keymap.presented_binding_conflicts();
    let patterns = change::gesture_patterns(&settings.ring_shortcuts, opened);
    let mut values: Vec<Row> = KeyAction::all()
        .iter()
        .copied()
        .filter(|a| a.is_user_facing())
        .map(|a| Row {
            target: Target::Key(a),
            place: String::new(),
            label: row_owner::key_label(a),
            category: a.assignment_category(),
            keys: keymap.chord_labels(a),
            mouse: vec![],
            gestures: vec![],
            ring: vec![],
            inactive: false,
            conflict: conflicts
                .iter()
                .any(|c| c.action == a || c.other_action == Some(a)),
        })
        .collect();
    let mut native = Vec::new();
    {
        for &context in RingShortcutContext::all() {
            let s = route::screen_for_context(context);
            for a in RingActionId::available_for_context(context)
                .into_iter()
                .filter(|a| *a != RingActionId::None && row_owner::key(a, s).is_none())
            {
                native.push(Row {
                    label: row_owner::label(&a, s),
                    place: String::new(),
                    category: candidates::category(&a, s),
                    target: Target::Ring { context, action: a },
                    keys: vec![],
                    mouse: vec![],
                    gestures: vec![],
                    ring: vec![],
                    conflict: false,
                    inactive: false,
                });
            }
        }
    }
    for s in screens(settings, opened) {
        for input in route::AssignmentInput::all() {
            for (a, result) in candidates::inventory(s, input, opened) {
                if a == RingActionId::None || result.is_err() {
                    continue;
                }
                let target = row_owner::target(&a, s);
                if matches!(target, Target::Ring { .. })
                    && !native.iter().any(|r| r.target == target)
                {
                    native.push(Row {
                        target,
                        label: row_owner::label(&a, s),
                        place: String::new(),
                        category: candidates::category(&a, s),
                        keys: vec![],
                        mouse: vec![],
                        gestures: vec![],
                        ring: vec![],
                        conflict: false,
                        inactive: false,
                    });
                }
            }
        }
    }
    let native_rows = native;
    values.extend(native_rows.iter().cloned());
    for s in screens(settings, opened) {
        let inputs = [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ]
        .into_iter()
        .map(Input::Button)
        .chain(RingDirection::all().iter().copied().map(Input::Ring))
        .chain(patterns.iter().cloned().map(Input::Gesture));
        for input in inputs {
            let assigned = model::resolved(&settings.ring_shortcuts, s, &input, opened);
            if assigned.action == RingActionId::None {
                continue;
            }
            if !visible_assignment(&assigned, s, &input, opened) {
                continue;
            }
            let owner = row_owner::resolved_target(&assigned, s, input.kind());
            let action = assigned.action;
            // Keep an unsupported saved native value visible, with its reason
            // in the editor, rather than attributing it to unrelated key rows.
            if !values.iter().any(|r| r.target == owner) {
                values.push(Row {
                    target: owner.clone(),
                    label: row_owner::label(&action, s),
                    place: String::new(),
                    category: candidates::category(&action, s),
                    keys: vec![],
                    mouse: vec![],
                    gestures: vec![],
                    ring: vec![],
                    conflict: false,
                    inactive: false,
                });
            }
            for row in values.iter_mut().filter(|r| r.target == owner) {
                let groups = match &input {
                    Input::Button(_) => &mut row.mouse,
                    Input::Ring(_) => &mut row.ring,
                    Input::Gesture(_) => &mut row.gestures,
                    _ => continue,
                };
                if let Some(g) = groups.iter_mut().find(|g| g.input == input) {
                    g.screens.push(s);
                } else {
                    groups.push(InputGroup {
                        input: input.clone(),
                        screens: vec![s],
                    });
                }
            }
        }
    }
    for binding in &settings.ring_shortcuts.mouse_gestures_edit.bindings {
        let input = Input::Gesture(binding.pattern.clone());
        if binding.action == RingActionId::None
            || Screen::all().filter(|s| s.is_edit()).any(|s| {
                model::resolved(&settings.ring_shortcuts, s, &input, opened).source
                    == route::AssignmentSource::EditCommon
            })
        {
            continue;
        }
        let assigned = route::ResolvedAssignment {
            action: binding.action.clone(),
            source: route::AssignmentSource::EditCommon,
        };
        let owner = row_owner::resolved_target(&assigned, Screen::Erase, input.kind());
        if !values.iter().any(|r| r.target == owner) {
            values.push(Row {
                target: owner.clone(),
                label: row_owner::label(&binding.action, Screen::Erase),
                place: String::new(),
                category: candidates::category(&binding.action, Screen::Erase),
                keys: vec![],
                mouse: vec![],
                gestures: vec![],
                ring: vec![],
                conflict: false,
                inactive: true,
            });
        }
        values
            .iter_mut()
            .find(|r| r.target == owner)
            .unwrap()
            .gestures
            .push(InputGroup {
                input,
                screens: Vec::new(),
            });
    }
    let screens = screens(settings, opened);
    for row in &mut values {
        row.place = row_owner::place(&row.target, &screens, opened);
        row.inactive = row
            .mouse
            .iter()
            .chain(&row.gestures)
            .chain(&row.ring)
            .any(|g| {
                (g.screens.is_empty()
                    && super::screen::assignment::common_reason(settings, &g.input, true).is_some())
                    || g.screens.iter().any(|&screen| {
                        super::screen::assignment::reason(settings, screen, &g.input, true)
                            .is_some()
                    })
            });
    }
    Arc::new(values)
}

pub(super) fn select_targets(
    settings: &Settings,
    opened: &[Screen],
    filter_screen: Option<Screen>,
    target: &Target,
) -> Vec<Screen> {
    let available: Vec<_> = screens(settings, opened)
        .into_iter()
        .filter(|&s| {
            route::AssignmentInput::all().iter().any(|&i| {
                row_owner::accepts(target, s, i, opened)
                    || row_owner::stored_settings(settings, opened, target, s, i)
            })
        })
        .collect();
    if let Some(s) = filter_screen {
        available.into_iter().filter(|v| *v == s).collect()
    } else {
        let primary: Vec<_> = available
            .iter()
            .copied()
            .filter(|s| model::PRIMARY.contains(s))
            .collect();
        if primary.is_empty() {
            available
        } else {
            let a = match target {
                Target::Key(k) => RingActionId::Key(*k),
                Target::Ring { action, .. } => action.clone(),
            };
            let usual: Vec<_> = primary
                .iter()
                .copied()
                .filter(|&screen| {
                    let mut routes = route::AssignmentInput::all()
                        .into_iter()
                        .filter(|&input| row_owner::accepts(target, screen, input, opened))
                        .map(|input| {
                            route::assigned_route(
                                &route::canonical(a.clone(), screen, input),
                                screen,
                                input,
                                opened,
                            )
                        })
                        .peekable();
                    routes.peek().is_none()
                        || !routes.all(|r| {
                            r.execution
                                .is_ok_and(|r| !r.condition.works_for_usual_content())
                        })
                })
                .collect();
            if usual.is_empty() { primary } else { usual }
        }
    }
}
