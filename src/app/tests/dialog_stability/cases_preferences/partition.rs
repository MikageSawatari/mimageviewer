//! Partition explicit declarations below the action cap; never infer actions from widgets.
use super::*;

fn action_signature(choices: &[Choice]) -> Vec<String> {
    let mut result: Vec<_> = choices
        .iter()
        .filter_map(|choice| {
            let action = match choice.action {
                ChoiceAction::Click => "click".to_owned(),
                ChoiceAction::ClickWitness(witness) => format!("witness:{witness}"),
                ChoiceAction::Combo(items) => format!("combo:{items:?}"),
                _ => return None,
            };
            Some(format!(
                "{:?}:{}#{}:{action}",
                choice.role, choice.text, choice.occurrence
            ))
        })
        .collect();
    result.sort();
    result
}
fn exif_open(app: &mut App, index: usize) {
    preferences(app, PreferencesPage::ExifDisplay);
    app.pref_state
        .as_mut()
        .unwrap()
        .dialog_stability_group("exif-open", index);
}
fn exif_shooting(app: &mut App, _: &egui::Context) {
    exif_open(app, 1);
}
fn exif_image(app: &mut App, _: &egui::Context) {
    exif_open(app, 2);
}
fn exif_gps(app: &mut App, _: &egui::Context) {
    exif_open(app, 3);
}
pub(super) fn cases(input: Vec<Case>) -> Vec<Case> {
    let mut result = Vec::new();
    for mut case in input {
        let names: &'static [&'static str] = match case.name {
            "preferences_thumbnail" => &[
                "preferences_thumbnail",
                "preferences_thumbnail_part2",
                "preferences_thumbnail_part3",
                "preferences_thumbnail_part4",
            ],
            "preferences_spread_mode" => &[
                "preferences_spread_mode",
                "preferences_spread_mode_part2",
                "preferences_spread_mode_part3",
                "preferences_spread_mode_part4",
            ],
            "preferences_context_menu_layout" => &[
                "preferences_context_menu_layout",
                "preferences_context_menu_layout_part2",
                "preferences_context_menu_layout_part3",
                "preferences_context_menu_layout_part4",
                "preferences_context_menu_layout_part5",
            ],
            "preferences_exif_shooting" => &[
                "preferences_exif_shooting",
                "preferences_exif_shooting_part2",
                "preferences_exif_shooting_part3",
            ],
            "preferences_exif_image" => &["preferences_exif_image", "preferences_exif_image_part2"],
            "preferences_exif_gps" => &["preferences_exif_gps", "preferences_exif_gps_part2"],
            _ => {
                result.push(case);
                continue;
            }
        };
        if !case.phases.is_empty() {
            case.declaration_errors.push(format!(
                "partition {} requires no phases; found {}",
                case.name,
                case.phases.len()
            ));
        }
        let (mut group, mut weight) = (0, 0);
        let declared_cost = |choice: &Choice| match &choice.action {
            ChoiceAction::Click if choice.role == Role::CheckBox => 2,
            ChoiceAction::Click | ChoiceAction::ClickWitness(_) => 1,
            ChoiceAction::Combo(items) => items.len(),
            _ => 0,
        };
        let total_cost: usize = case.choices.iter().map(declared_cost).sum();
        if total_cost == 0 {
            case.declaration_errors.push(format!(
                "partition {} has no executable action cost",
                case.name
            ));
        }
        let mut groups: Vec<_> = case
            .choices
            .iter()
            .map(|choice| {
                let cost = match &choice.action {
                    ChoiceAction::Click if choice.role == Role::CheckBox => 2,
                    ChoiceAction::Click | ChoiceAction::ClickWitness(_) => 1,
                    ChoiceAction::Combo(items) => items.len(),
                    _ => 0,
                };
                if case.name == "preferences_context_menu_layout" {
                    // ContextMenuItemId::ALL contains 47 Root rows. Ten rows per
                    // partition cost at most 40 (checkbox round trip + separator).
                    let order = crate::context_menu_model::ContextMenuLayoutSettings::default()
                        .resolved_order(crate::context_menu_model::ContextMenuParentId::Root);
                    if let Some(index) = order.iter().position(|item| {
                        choice.text == item.label()
                            || choice.text == format!("{}の前の区切り線", item.label())
                    }) {
                        group = index / 10;
                    } else {
                        group = 0;
                    }
                    return group;
                }
                if case.name == "preferences_spread_mode" {
                    group = (weight * names.len() / total_cost.max(1)).min(names.len() - 1);
                    weight += cost;
                    // pages.rs:12001/settings.rs:11983 keep the last fit mode
                    // selected. Leave Page selected while part4 checks its peers.
                    if choice.role == Role::CheckBox && choice.text == "ページ全体" {
                        return 2;
                    }
                } else {
                    if cost != 0 && weight + cost > 40 {
                        group += 1;
                        weight = 0;
                    }
                    weight += cost;
                }
                group
            })
            .collect();
        // Distribute the current explicit action costs across all declared parts.
        let actual_groups = groups.iter().copied().max().map_or(0, |last| last + 1);
        if actual_groups != names.len() {
            case.declaration_errors.push(format!(
                "partition declaration drift for {}: actual {actual_groups}, declared {}",
                case.name,
                names.len()
            ));
        }
        // Preserve every action even if a future census produces too many
        // groups. All derived cases retain the error and fail before opening.
        for owner in &mut groups {
            if *owner >= names.len() {
                *owner = names.len() - 1;
            }
        }
        let first_part = result.len();
        for (index, &name) in names.iter().enumerate() {
            let choices = case
                .choices
                .iter()
                .zip(&groups)
                .map(|(choice, &owner)| {
                    let action = if owner != index
                        && matches!(
                            choice.action,
                            ChoiceAction::Click
                                | ChoiceAction::ClickWitness(_)
                                | ChoiceAction::Combo(_)
                        ) {
                        ChoiceAction::Skip(
                            "Explicit control is exercised in a sibling partition of this page",
                        )
                    } else {
                        match &choice.action {
                            ChoiceAction::Click => ChoiceAction::Click,
                            ChoiceAction::ClickWitness(witness) => {
                                ChoiceAction::ClickWitness(*witness)
                            }
                            ChoiceAction::Combo(items) => ChoiceAction::Combo(*items),
                            ChoiceAction::Skip(reason) => ChoiceAction::Skip(*reason),
                            ChoiceAction::NotShown(reason) => ChoiceAction::NotShown(*reason),
                        }
                    };
                    Choice {
                        role: choice.role,
                        text: choice.text,
                        occurrence: choice.occurrence,
                        action,
                    }
                })
                .collect();
            let open = if index == 0 {
                case.open
            } else {
                match case.name {
                    "preferences_exif_shooting" => exif_shooting,
                    "preferences_exif_image" => exif_image,
                    "preferences_exif_gps" => exif_gps,
                    _ => case.open,
                }
            };
            result.push(Case {
                exercise: case.exercise,
                watch_parent: case.watch_parent,
                expect_visible: case.expect_visible,
                name,
                reason: case.reason,
                area: case.area,
                marker: case.marker,
                open,
                ready: case.ready,
                choices,
                phases: case.phases.clone(),
                declaration_errors: case.declaration_errors.clone(),
                origin: case.origin,
                // EXIF later parts use a different open fixture; other parts copy open/before_frame.
                opening_group: if index > 0
                    && matches!(
                        case.name,
                        "preferences_exif_shooting"
                            | "preferences_exif_image"
                            | "preferences_exif_gps"
                    ) {
                    names[1]
                } else {
                    case.opening_group
                },
                screen_exceptions: case.screen_exceptions.clone(),
                row_families: case.row_families.clone(),
                visible_rows: case.visible_rows,
                combo_displays: case.combo_displays.clone(),
                execution: case.execution,
                before_frame: case.before_frame,
                ordered_choices: case.ordered_choices,
                position_checks: index == 0 && case.position_checks,
                position_owner: Some(names[0]),
                position_budget: if index == 0
                    && matches!(
                        case.name,
                        "preferences_thumbnail"
                            | "preferences_spread_mode"
                            | "preferences_context_menu_layout"
                    ) {
                    Some((3, 3))
                } else {
                    case.position_budget
                },
                representative: case.representative,
            });
        }
        let expected = action_signature(&case.choices);
        let mut actual: Vec<_> = result[first_part..]
            .iter()
            .flat_map(|part| action_signature(&part.choices))
            .collect();
        actual.sort();
        if actual != expected {
            for part in &mut result[first_part..] {
                part.declaration_errors.push(format!(
                    "partition lost or duplicated an action: {} (expected {expected:?}, actual {actual:?})",
                    case.name
                ));
            }
        }
    }
    let mut split = Vec::new();
    for case in result {
        let name = match case.name {
            "preferences_spread_mode_part3" => "preferences_spread_mode_part3b",
            "preferences_thumbnail_part3" => "preferences_thumbnail_part3b",
            "preferences_video" => "preferences_video_part2",
            _ => {
                split.push(case);
                continue;
            }
        };
        let mut sibling = case.clone();
        let expected = action_signature(&case.choices);
        sibling.name = name;
        if case.name == "preferences_video" {
            sibling.position_owner = Some("preferences_video");
            sibling.position_checks = false;
            sibling.position_budget = None;
        }
        let cost = |c: &Choice| match c.action {
            ChoiceAction::Combo(items) => items.len() * 2 + 1,
            ChoiceAction::Click | ChoiceAction::ClickWitness(_) => 1,
            _ => 0,
        };
        let total: usize = case.choices.iter().map(cost).sum();
        let speed_labels = (case.name == "preferences_video").then(|| {
            crate::video::clock::PLAYBACK_SPEED_CHOICES
                .iter()
                .map(|speed| crate::video::clock::format_playback_speed(*speed))
                .collect::<Vec<_>>()
        });
        let mut left = case;
        if left.name == "preferences_video" {
            left.position_owner = Some("preferences_video");
            left.position_budget = Some((3, 3));
        }
        let mut weight = 0;
        for i in 0..left.choices.len() {
            let value = cost(&left.choices[i]);
            if value != 0 {
                // pages.rs:10089 keeps two speeds enabled. Each draft leaves the
                // sibling's speeds selected, so every declared speed can change.
                let speed = speed_labels
                    .as_ref()
                    .and_then(|labels| {
                        labels
                            .iter()
                            .position(|label| label == left.choices[i].text)
                    })
                    .filter(|_| left.choices[i].role == Role::CheckBox);
                // audio_output.rs:222: sample rate shares the mode-gate owner.
                let on_left = if speed_labels.is_some() && left.choices[i].text == "サンプルレート:"
                {
                    false
                } else {
                    speed.map_or(weight * 2 < total, |index| index % 2 == 0)
                };
                if on_left {
                    sibling.choices[i].action =
                        ChoiceAction::Skip("Sibling partition exercises this control");
                } else {
                    left.choices[i].action =
                        ChoiceAction::Skip("Sibling partition exercises this control");
                }
                weight += value;
            }
        }
        let mut split_errors = Vec::new();
        if let Some(labels) = &speed_labels {
            for part in [&left, &sibling] {
                let assigned = part
                    .choices
                    .iter()
                    .filter(|choice| {
                        choice.role == Role::CheckBox
                            && labels.iter().any(|label| label == choice.text)
                            && matches!(choice.action, ChoiceAction::Click)
                    })
                    .count();
                if assigned == 0 || assigned > labels.len().saturating_sub(2) {
                    split_errors.push(format!("speed partition must keep two sibling speeds enabled: {} (assigned {assigned}, speeds {})", part.name, labels.len()));
                }
            }
        }
        let mut actual = action_signature(&left.choices);
        if actual.is_empty() {
            left.declaration_errors
                .push(format!("split has no executable actions: {}", left.name));
        }
        let other = action_signature(&sibling.choices);
        if other.is_empty() {
            sibling
                .declaration_errors
                .push(format!("split has no executable actions: {}", sibling.name));
        }
        actual.extend(other);
        actual.sort();
        if expected != actual {
            split_errors.push(format!(
                "split lost or duplicated an action: {} (expected {expected:?}, actual {actual:?})",
                left.name
            ));
        }
        left.declaration_errors.extend(split_errors.iter().cloned());
        sibling.declaration_errors.extend(split_errors);
        split.extend([left, sibling]);
    }
    split
}
macro_rules! tests { ($($test:ident => $name:literal),* $(,)?) => { $(#[test] fn $test() { super::super::run($name); })* }; }
tests! {
    dialog_stability_preferences_menu_tools_small => "preferences_menu_tools_small",
    dialog_stability_preferences_context_separators_containers_small => "preferences_context_separators_containers_small",
    dialog_stability_preferences_context_separators_surfaces_part2_small => "preferences_context_separators_surfaces_part2_small",
    dialog_stability_preferences_context_separators_first_part2_small => "preferences_context_separators_first_part2_small",
    dialog_stability_preferences_context_separators_surfaces_small => "preferences_context_separators_surfaces_small",
    dialog_stability_preferences_menu_books_small => "preferences_menu_books_small",
    dialog_stability_preferences_menu_collections_small => "preferences_menu_collections_small",

    dialog_stability_preferences_thumbnail_part2 => "preferences_thumbnail_part2",
    dialog_stability_preferences_thumbnail_part3 => "preferences_thumbnail_part3",
    dialog_stability_preferences_thumbnail_part4 => "preferences_thumbnail_part4",
    dialog_stability_preferences_spread_mode_part2 => "preferences_spread_mode_part2",
    dialog_stability_preferences_spread_mode_part3 => "preferences_spread_mode_part3",
    dialog_stability_preferences_spread_mode_part4 => "preferences_spread_mode_part4",
    dialog_stability_preferences_context_menu_layout_part2 => "preferences_context_menu_layout_part2",
    dialog_stability_preferences_context_menu_layout_part3 => "preferences_context_menu_layout_part3",
    dialog_stability_preferences_context_menu_layout_part4 => "preferences_context_menu_layout_part4",
    dialog_stability_preferences_context_menu_layout_part5 => "preferences_context_menu_layout_part5",
    dialog_stability_preferences_context_menu_layout_small => "preferences_context_menu_layout_small",
    dialog_stability_preferences_spread_mode_small => "preferences_spread_mode_small",
    dialog_stability_preferences_spread_mode_part2_small => "preferences_spread_mode_part2_small",
    dialog_stability_preferences_context_menu_layout_part3_small => "preferences_context_menu_layout_part3_small",
    dialog_stability_preferences_exif_shooting_part2 => "preferences_exif_shooting_part2",
    dialog_stability_preferences_exif_shooting_part3 => "preferences_exif_shooting_part3",
    dialog_stability_preferences_exif_image_part2 => "preferences_exif_image_part2",
    dialog_stability_preferences_exif_gps_part2 => "preferences_exif_gps_part2",
}

#[test]
fn dialog_stability_preferences_spread_mode_part3b() {
    super::super::run("preferences_spread_mode_part3b");
}
#[test]
fn dialog_stability_preferences_thumbnail_part3b() {
    super::super::run("preferences_thumbnail_part3b");
}

#[test]
fn dialog_stability_preferences_video_part2() {
    super::super::run("preferences_video_part2");
}
