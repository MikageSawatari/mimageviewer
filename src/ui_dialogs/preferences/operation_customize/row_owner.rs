//! The single logical row for one screen's physical assignment.
use super::*;
use controls::OperationOverviewTarget as Target;
use std::sync::OnceLock;

type Owners = Vec<(Screen, Vec<(RingActionId, KeyAction)>)>;
fn owners() -> &'static Owners {
    static OWNERS: OnceLock<Owners> = OnceLock::new();
    OWNERS.get_or_init(|| {
        let declared: Vec<_> = KeyAction::all()
            .iter()
            .copied()
            .filter(|k| k.is_user_facing())
            .flat_map(|k| {
                crate::ring_shortcut::ring_bindings_for_key_action(k)
                    .into_iter()
                    // A per-press toggle is not the held zoom operation.
                    .filter(move |(_, a)| {
                        !(k == KeyAction::FsZoomMode && *a == RingActionId::ImageZoomMode)
                    })
                    .map(move |(c, a)| (route::screen_for_context(c), a, k))
            })
            .collect();
        Screen::all()
            .map(|s| {
                let mut actions = RingActionId::available_for_context(route::legacy_context(s));
                actions.extend(
                    declared
                        .iter()
                        .filter(|(screen, _, _)| *screen == s)
                        .map(|(_, a, _)| a.clone()),
                );
                let mut rows = Vec::new();
                for a in actions {
                    if rows.iter().any(|(old, _)| *old == a) {
                        continue;
                    }
                    let key = a
                        .script_slot_key_action()
                        .or_else(|| a.saved_group_key_action())
                        .or_else(|| {
                            declared
                                .iter()
                                .find(|(screen, action, _)| *screen == s && *action == a)
                                .map(|(_, _, k)| *k)
                        })
                        .or_else(|| route::row_key(&a, s));
                    if let Some(k) = key {
                        rows.push((a, k));
                    }
                }
                (s, rows)
            })
            .collect()
    })
}
pub(super) fn key(action: &RingActionId, screen: Screen) -> Option<KeyAction> {
    if let RingActionId::Key(k) = action {
        return Some(*k);
    }
    owners()
        .iter()
        .find(|(s, _)| *s == screen)
        .and_then(|(_, rows)| rows.iter().find(|(a, _)| a == action).map(|(_, k)| *k))
}
pub(super) fn target(action: &RingActionId, screen: Screen) -> Target {
    key(action, screen)
        .map(Target::Key)
        .unwrap_or_else(|| Target::Ring {
            context: route::legacy_context(screen),
            action: action.clone(),
        })
}
pub(super) fn accepts(
    target: &Target,
    screen: Screen,
    input: route::AssignmentInput,
    opened: &[Screen],
) -> bool {
    let action = match target {
        Target::Key(k) => RingActionId::Key(*k),
        Target::Ring { action, .. } => action.clone(),
    };
    let action = route::canonical(action, screen, input);
    self::target(&action, screen) == *target
        && route::assigned_route(&action, screen, input, opened)
            .selectable
            .is_ok()
}

pub(super) fn resolved_target(
    assigned: &route::ResolvedAssignment,
    screen: Screen,
    kind: route::AssignmentInput,
) -> Target {
    let owner = match assigned.source {
        route::AssignmentSource::Image => Screen::Image,
        route::AssignmentSource::EditCommon => Screen::Erase,
        _ => screen,
    };
    target(
        &route::canonical(assigned.action.clone(), owner, kind),
        owner,
    )
}
pub(super) fn common_execution(
    action: &RingActionId,
    kind: route::AssignmentInput,
    opened: &[Screen],
) -> Result<String, route::Unavailable> {
    let mut result = Err(route::Unavailable::WrongScreen(Screen::Erase));
    for screen in Screen::all().filter(|s| s.is_edit()) {
        let r = route::inherited_route(action, screen, kind, opened);
        match r.execution {
            Ok(execution) => return Ok(execution.condition.inline_message().into()),
            Err(reason) => result = Err(reason),
        }
    }
    result
}
pub(super) fn inherited_label(assigned: &route::ResolvedAssignment, screen: Screen) -> String {
    let name = label(&assigned.action, screen);
    match assigned.source {
        route::AssignmentSource::Image => format!("画像と同じ ({name})"),
        route::AssignmentSource::EditCommon => format!("共通と同じ ({name})"),
        _ => name,
    }
}
pub(super) fn stored_settings(
    settings: &Settings,
    opened: &[Screen],
    target: &Target,
    screen: Screen,
    kind: route::AssignmentInput,
) -> bool {
    let inputs: Vec<Input> = match kind {
        route::AssignmentInput::MouseButton => [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ]
        .into_iter()
        .map(Input::Button)
        .collect(),
        route::AssignmentInput::Ring => RingDirection::all()
            .iter()
            .copied()
            .map(Input::Ring)
            .collect(),
        route::AssignmentInput::Gesture => {
            return change::gesture_patterns(&settings.ring_shortcuts, opened)
                .iter()
                .any(|pattern| {
                    let input = Input::Gesture(pattern.clone());
                    resolved_target(
                        &model::resolved(&settings.ring_shortcuts, screen, &input, opened),
                        screen,
                        kind,
                    ) == *target
                });
        }
    };
    inputs.iter().any(|i| {
        resolved_target(
            &model::resolved(&settings.ring_shortcuts, screen, i, opened),
            screen,
            kind,
        ) == *target
    })
}
pub(super) fn shared_script(target: &Target) -> Option<KeyAction> {
    let Target::Key(key) = target else {
        return None;
    };
    let name = key.ini_name();
    let start = name.find("ScriptSlot")?;
    if start == 0 {
        return None;
    }
    KeyAction::parse_ini_name(&name[start..])
}

/// Names used only inside operation customization; runtime/agent labels stay separate.
pub(super) fn key_label(key: KeyAction) -> String {
    crate::keymap::compact_key_action_label(key)
}
pub(super) fn label(action: &RingActionId, screen: Screen) -> String {
    key(action, screen)
        .or_else(|| model::PRIMARY.iter().find_map(|&s| key(action, s)))
        .map(key_label)
        .unwrap_or_else(|| {
            action
                .label_for_context(route::legacy_context(screen))
                .into()
        })
}
pub(super) fn place(target: &Target, screens: &[Screen], opened: &[Screen]) -> String {
    if let Target::Key(k) = target {
        return k.context().description().into();
    }
    let accepted: Vec<_> = screens
        .iter()
        .copied()
        .filter(|&s| {
            route::AssignmentInput::all()
                .iter()
                .any(|&i| accepts(target, s, i, opened))
        })
        .collect();
    if accepted.is_empty() {
        if let Target::Ring { context, .. } = target {
            return context.label().into();
        }
    }
    if accepted.contains(&Screen::Image) {
        return Screen::Image.label().into();
    }
    let all_edit = Screen::all()
        .filter(|s| s.is_edit())
        .all(|s| accepted.contains(&s));
    let mut names: Vec<_> = accepted
        .iter()
        .filter(|s| !all_edit || !s.is_edit())
        .map(|s| s.label())
        .collect();
    if all_edit {
        names.push("編集画面");
    }
    names.join("・")
}

/// Group labels prefer Image, then the first selectable primary screen.
pub(super) fn label_screen(
    action: &RingActionId,
    target: model::CandidateTarget,
    input: route::AssignmentInput,
    opened: &[Screen],
) -> Screen {
    if target != model::CandidateTarget::Grouped {
        return target.screen();
    }
    std::iter::once(Screen::Image)
        .chain(model::PRIMARY.iter().copied())
        .find(|&screen| {
            let action = route::canonical(action.clone(), screen, input);
            route::assigned_route(&action, screen, input, opened)
                .selectable
                .is_ok()
        })
        .unwrap_or(Screen::Image)
}
