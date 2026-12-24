//! Explicit screen and work ownership for expensive pages.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Complete,
    Idle,
    Hover,
    Survey,
    Actions,
}
#[derive(Clone, Copy)]
pub(super) struct Execution {
    pub owner: &'static str,
    pub small: bool,
    pub stage: Stage,
}
fn stages(owner: &str) -> &'static [Stage] {
    if matches!(
        owner,
        "preferences_context_menu_layout"
            | "preferences_spread_mode"
            | "preferences_spread_mode_part2"
            | "preferences_context_menu_layout_part3"
    ) {
        &[Stage::Complete]
    } else {
        &[Stage::Idle, Stage::Hover, Stage::Survey, Stage::Actions]
    }
}
pub(super) fn split(case: Case) -> Vec<Case> {
    let names: &[&'static str] = match case.name {
        "operation_customize_commands" => &[
            "operation_customize_commands",
            "operation_customize_commands_large_hover",
            "operation_customize_commands_large_survey",
            "operation_customize_commands_large_actions",
            "operation_customize_commands_small_idle",
            "operation_customize_commands_small_hover",
            "operation_customize_commands_small_survey",
            "operation_customize_commands_small_actions",
        ],
        "operation_customize_keyboard" => &[
            "operation_customize_keyboard",
            "operation_customize_keyboard_large_hover",
            "operation_customize_keyboard_large_survey",
            "operation_customize_keyboard_large_actions",
            "operation_customize_keyboard_small_idle",
            "operation_customize_keyboard_small_hover",
            "operation_customize_keyboard_small_survey",
            "operation_customize_keyboard_small_actions",
        ],
        "preferences_context_menu_layout" => &[
            "preferences_context_menu_layout",
            "preferences_context_menu_layout_small",
        ],
        "preferences_spread_mode" => &["preferences_spread_mode", "preferences_spread_mode_small"],
        "preferences_spread_mode_part2" => &[
            "preferences_spread_mode_part2",
            "preferences_spread_mode_part2_small",
        ],
        "preferences_context_menu_layout_part3" => &[
            "preferences_context_menu_layout_part3",
            "preferences_context_menu_layout_part3_small",
        ],
        _ => return vec![case],
    };
    names
        .iter()
        .enumerate()
        .map(|(index, &name)| {
            let mut part = case.clone();
            let stages = stages(case.name);
            let stage = stages[index % stages.len()];
            part.name = name;
            part.execution = Some(Execution {
                owner: case.name,
                small: index >= stages.len(),
                stage,
            });
            if stage != Stage::Complete {
                part.position_owner = Some(case.name);
                part.position_checks = matches!(stage, Stage::Idle | Stage::Hover);
            }
            part
        })
        .collect()
}
pub(super) fn validate(cases: &mut [Case]) {
    let parts: Vec<_> = cases.iter().filter_map(|case| case.execution).collect();
    let signatures: Vec<_> = cases
        .iter()
        .filter_map(|case| {
            case.execution.map(|part| {
                let choices = case
                    .choices
                    .iter()
                    .map(|choice| {
                        let action = match &choice.action {
                            ChoiceAction::Click => "click".to_owned(),
                            ChoiceAction::ClickWitness(text) => format!("witness:{text}"),
                            ChoiceAction::Combo(items) => format!("combo:{items:?}"),
                            ChoiceAction::Skip(reason) => format!("skip:{reason}"),
                            ChoiceAction::NotShown(reason) => format!("notshown:{reason}"),
                        };
                        format!("{}:{action}", choice.name())
                    })
                    .collect::<Vec<_>>();
                (
                    part.owner,
                    choices,
                    case.position_owner,
                    case.position_checks,
                    case.position_budget,
                )
            })
        })
        .collect();
    for case in cases {
        let Some(part) = case.execution else {
            continue;
        };
        if case
            .position_budget
            .is_some_and(|(positions, _)| !(1..=3).contains(&positions))
        {
            case.declaration_errors
                .push("work partitions require max_positions in 1..=3".into());
        }
        if case.position_budget.is_none()
            && case.representative.is_none()
            && (part.stage != Stage::Complete || case.position_checks)
        {
            case.declaration_errors
                .push("work partitions require a declared position bound".into());
        }
        if part.stage != Stage::Complete
            && case.position_checks != matches!(part.stage, Stage::Idle | Stage::Hover)
        {
            case.declaration_errors
                .push("work stage has inconsistent position checks".into());
        }
        let group: Vec<_> = signatures
            .iter()
            .filter(|entry| entry.0 == part.owner)
            .collect();
        if group.windows(2).any(|pair| pair[0].1 != pair[1].1) {
            case.declaration_errors
                .push("work partitions changed the choice declarations".into());
        }
        if part.stage == Stage::Complete
            && group
                .windows(2)
                .any(|pair| (pair[0].2, pair[0].3, pair[0].4) != (pair[1].2, pair[1].3, pair[1].4))
        {
            case.declaration_errors
                .push("screen partitions changed position ownership".into());
        }
        let expected_stages = stages(part.owner);
        if !expected_stages.contains(&part.stage) {
            case.declaration_errors
                .push("unexpected work stage for owner".into());
        }
        for small in [false, true] {
            for &stage in expected_stages {
                let count = parts
                    .iter()
                    .filter(|p| p.owner == part.owner && p.small == small && p.stage == stage)
                    .count();
                if count != 1 {
                    case.declaration_errors.push(format!(
                        "work owner {} small={small} stage={stage:?}: count {count}",
                        part.owner
                    ));
                }
            }
        }
    }
}

pub(super) fn representative_errors(case: &Case, value: &Representative) -> Vec<String> {
    if case.execution.is_some()
        && !case
            .position_budget
            .map(|budget| budget.0)
            .or(value.max_positions)
            .is_some_and(|positions| (1..=3).contains(&positions))
    {
        vec![
            "work partitions require max_positions in 1..=3; Survey does not own idle/hover checks"
                .into(),
        ]
    } else {
        Vec::new()
    }
}
