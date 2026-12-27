//! Explicit screen and work ownership for expensive pages.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Complete,
}
#[derive(Clone, Copy)]
pub(super) struct Execution {
    pub owner: &'static str,
    pub small: bool,
    pub stage: Stage,
}
// The first name owns each screen/work group.
const GROUPS: &[(&[&str], &[Stage])] = &[
    (
        &[
            "preferences_context_menu_layout",
            "preferences_context_menu_layout_small",
        ],
        &[Stage::Complete],
    ),
    (
        &["preferences_spread_mode", "preferences_spread_mode_small"],
        &[Stage::Complete],
    ),
    (
        &[
            "preferences_spread_mode_part2",
            "preferences_spread_mode_part2_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "preferences_context_menu_layout_part3",
            "preferences_context_menu_layout_part3_small",
        ],
        &[Stage::Complete],
    ),
    (
        &["preferences_menu_tools", "preferences_menu_tools_small"],
        &[Stage::Complete],
    ),
    (
        &[
            "preferences_context_separators_containers",
            "preferences_context_separators_containers_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "preferences_context_separators_surfaces_part2",
            "preferences_context_separators_surfaces_part2_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "preferences_context_separators_first_part2",
            "preferences_context_separators_first_part2_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "preferences_context_separators_surfaces",
            "preferences_context_separators_surfaces_small",
        ],
        &[Stage::Complete],
    ),
    (
        &["preferences_menu_books", "preferences_menu_books_small"],
        &[Stage::Complete],
    ),
    (
        &[
            "preferences_menu_collections",
            "preferences_menu_collections_small",
        ],
        &[Stage::Complete],
    ),
];
fn work_group(owner: &str) -> Option<(&'static [&'static str], &'static [Stage])> {
    GROUPS.iter().copied().find(|(names, _)| names[0] == owner)
}
pub(super) fn split(case: Case) -> Vec<Case> {
    let Some((names, stages)) = work_group(case.name) else {
        return vec![case];
    };
    names
        .iter()
        .enumerate()
        .map(|(index, &name)| {
            let mut part = case.clone();
            let stage = stages[index % stages.len()];
            part.name = name;
            part.execution = Some(Execution {
                owner: case.name,
                small: index >= stages.len(),
                stage,
            });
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
        let Some((_, expected_stages)) = work_group(part.owner) else {
            case.declaration_errors
                .push(format!("unknown work owner {}", part.owner));
            continue;
        };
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

// Small-window geometry uses three explicit screens; existing deletion cases retain theirs.
pub(super) fn run_screens(origin: &str) -> Option<Vec<(usize, Screen)>> {
    if origin.starts_with("operation_screen_") {
        return Some(vec![
            (
                0,
                Screen {
                    size: [1600.0, 900.0],
                    scale: 1.0,
                },
            ),
            (
                1,
                Screen {
                    size: [1093.0, 614.0],
                    scale: 1.0,
                },
            ),
            (
                2,
                Screen {
                    size: [960.0, 540.0],
                    scale: 2.0,
                },
            ),
        ]);
    }

    if origin == "delete_confirm_many_fresh" {
        return Some(vec![(
            0,
            Screen {
                size: [1920.0, 1129.0],
                scale: 1.0,
            },
        )]);
    }
    if origin.starts_with("delete_confirm_many") {
        return Some(vec![
            (
                0,
                Screen {
                    size: [1600.0, 900.0],
                    scale: 1.0,
                },
            ),
            (
                1,
                Screen {
                    size: [1093.0, 614.0],
                    scale: 1.5,
                },
            ),
            (
                2,
                Screen {
                    size: [1920.0, 1129.0],
                    scale: 1.0,
                },
            ),
        ]);
    }
    None
}
