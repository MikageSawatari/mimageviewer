//! Explicit screen and work ownership for expensive pages.
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    Complete,
}
#[derive(Clone, Copy)]
pub(super) struct Execution {
    pub screen: Option<usize>,
    pub owner: &'static str,
    pub small: bool,
    pub stage: Stage,
}
// The first name owns each screen/work group.
const GROUPS: &[(&[&str], &[Stage])] = &[
    (
        &[
            "operation_customize_target_menu",
            "operation_customize_target_menu_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_family_toggle",
            "operation_customize_family_toggle_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_width_tabs",
            "operation_customize_width_tabs_small",
            "operation_customize_width_tabs_125",
            "operation_customize_width_tabs_100",
            "operation_customize_width_tabs_110",
            "operation_customize_width_tabs_130",
            "operation_customize_width_tabs_150",
            "operation_customize_width_tabs_170",
            "operation_customize_width_tabs_200",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_width_commands",
            "operation_customize_width_commands_small",
            "operation_customize_width_commands_125",
            "operation_customize_width_commands_100",
            "operation_customize_width_commands_170",
            "operation_customize_width_commands_200",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_width_candidates",
            "operation_customize_width_candidates_small",
            "operation_customize_width_candidates_125",
            "operation_customize_width_candidates_100",
            "operation_customize_width_candidates_170",
            "operation_customize_width_candidates_200",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_width_fresh",
            "operation_customize_width_fresh_small",
            "operation_customize_width_fresh_125",
            "operation_customize_width_fresh_110",
            "operation_customize_width_fresh_130",
            "operation_customize_width_fresh_150",
            "operation_customize_width_fresh_170",
            "operation_customize_width_fresh_200",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_width_narrow",
            "operation_customize_width_narrow_125",
            "operation_customize_width_narrow_130",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_selected_ring",
            "operation_customize_selected_ring_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_assignments_change",
            "operation_customize_assignments_change_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_browse",
            "operation_customize_browse_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_conflict",
            "operation_customize_conflict_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_conflict_only",
            "operation_customize_conflict_only_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_key_edit",
            "operation_customize_key_edit_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_key_notice",
            "operation_customize_key_notice_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_replace_confirm",
            "operation_customize_replace_confirm_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_select_rows",
            "operation_customize_select_rows_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_selected",
            "operation_customize_selected_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_button",
            "operation_customize_input_button_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_choose",
            "operation_customize_input_choose_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_edit_common",
            "operation_customize_input_edit_common_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_gamepad",
            "operation_customize_input_gamepad_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_gesture",
            "operation_customize_input_gesture_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_gestures",
            "operation_customize_input_gestures_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_gestures_repeated",
            "operation_customize_input_gestures_repeated_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_group_confirm",
            "operation_customize_input_group_confirm_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_keyboard",
            "operation_customize_input_keyboard_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_keyboard_candidates",
            "operation_customize_input_keyboard_candidates_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_ring",
            "operation_customize_input_ring_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_screens",
            "operation_customize_input_screens_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_input_switch",
            "operation_customize_input_switch_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_recorder_recorded",
            "operation_customize_recorder_recorded_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_recorder_rerecord",
            "operation_customize_recorder_rerecord_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_settings",
            "operation_customize_settings_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_settings_reset",
            "operation_customize_settings_reset_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_settings_right_drag",
            "operation_customize_settings_right_drag_small",
        ],
        &[Stage::Complete],
    ),
    (
        &[
            "operation_customize_settings_share_blocked",
            "operation_customize_settings_share_blocked_small",
        ],
        &[Stage::Complete],
    ),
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
                screen: width_screens(case.origin).map(|_| index),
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
        if let Some(screens) = width_screens(part.owner) {
            if parts.iter().filter(|p| p.owner == part.owner).count() != screens.len()
                || parts
                    .iter()
                    .any(|p| p.owner == part.owner && p.screen.is_none_or(|i| i >= screens.len()))
            {
                case.declaration_errors
                    .push("unexpected width screen partition".into());
            }
            for index in 0..screens.len() {
                if parts
                    .iter()
                    .filter(|p| {
                        p.owner == part.owner
                            && p.screen == Some(index)
                            && p.stage == Stage::Complete
                    })
                    .count()
                    != 1
                {
                    case.declaration_errors
                        .push(format!("missing/duplicate screen partition {index}"));
                }
            }
            continue;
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

pub(super) fn width_screens(origin: &str) -> Option<Vec<Screen>> {
    if !origin.starts_with("operation_customize_width_") {
        return None;
    }
    let real = |scale: f32| Screen {
        // Subtract the estimated taskbar and title band in physical pixels.
        size: [1920.0 / scale, (1200.0 - (48.0 + 23.0) * scale) / scale],
        scale,
    };
    if origin.ends_with("narrow") {
        return Some(vec![real(1.0), real(1.25), real(1.3)]);
    }
    if origin.ends_with("commands") || origin.ends_with("candidates") {
        return Some(vec![
            Screen {
                size: [1600.0, 900.0],
                scale: 1.0,
            },
            Screen {
                size: [1093.0, 614.0],
                scale: 1.5,
            },
            Screen {
                size: [1280.0, 720.0],
                scale: 1.25,
            },
            real(1.0),
            real(1.7),
            real(2.0),
        ]);
    }
    if origin.ends_with("fresh") {
        return Some(vec![
            real(1.0),
            Screen {
                size: [1093.0, 614.0],
                scale: 1.5,
            },
            Screen {
                size: [1280.0, 720.0],
                scale: 1.25,
            },
            real(1.1),
            real(1.3),
            real(1.5),
            real(1.7),
            real(2.0),
        ]);
    }
    let mut screens = vec![
        Screen {
            size: [1600.0, 900.0],
            scale: 1.0,
        },
        Screen {
            size: [1093.0, 614.0],
            scale: 1.5,
        },
        Screen {
            size: [1280.0, 720.0],
            scale: 1.25,
        },
    ];
    screens.extend([1.0, 1.1, 1.3, 1.5, 1.7, 2.0].into_iter().map(real));
    Some(screens)
}

#[test]
fn dialog_stability_selftest_width_screen_partitions() {
    let registered = cases();
    for owner in [
        "operation_customize_width_tabs",
        "operation_customize_width_commands",
        "operation_customize_width_candidates",
        "operation_customize_width_fresh",
        "operation_customize_width_narrow",
    ] {
        let expected = width_screens(owner).unwrap();
        let group: Vec<_> = registered.iter().filter(|c| c.origin == owner).collect();
        assert_eq!(group.len(), expected.len(), "{owner}");
        for index in 0..expected.len() {
            assert_eq!(
                group
                    .iter()
                    .filter(|c| {
                        c.execution
                            .is_some_and(|p| p.screen == Some(index) && p.stage == Stage::Complete)
                    })
                    .count(),
                1,
                "{owner} screen {index}"
            );
        }
    }
}

// Full-mode extras share existing screen partitions; registration remains unchanged.
pub(super) fn run_screens(origin: &str) -> Option<Vec<(usize, Screen)>> {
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
    run_screens_mode(origin, super::animated::full_mode())
}
fn run_screens_mode(origin: &str, full: bool) -> Option<Vec<(usize, Screen)>> {
    let mut screens: Vec<_> = width_screens(origin)?.into_iter().enumerate().collect();
    if full && origin.ends_with("fresh") {
        screens.push((
            0,
            Screen {
                size: [1600.0, 900.0],
                scale: 1.0,
            },
        ));
    }
    if full && (origin.ends_with("commands") || origin.ends_with("candidates")) {
        for (slot, scale) in [(3, 1.1), (4, 1.3), (5, 1.5)] {
            screens.push((
                slot,
                Screen {
                    size: [1920.0 / scale, (1200.0 - (48.0 + 23.0) * scale) / scale],
                    scale,
                },
            ));
        }
    }
    Some(screens)
}

#[test]
fn dialog_stability_selftest_full_animation_screens() {
    for kind in ["commands", "candidates"] {
        let origin = format!("operation_customize_width_{kind}");
        let normal = run_screens_mode(&origin, false).unwrap();
        let full = run_screens_mode(&origin, true).unwrap();
        assert_eq!(normal.len(), 6);
        assert_eq!(full.len(), 9);
        assert_eq!(
            full.iter()
                .map(|(_, s)| s.label())
                .collect::<HashSet<_>>()
                .len(),
            9
        );
        for (index, screen) in normal {
            assert!(
                full.iter()
                    .any(|(slot, s)| *slot == index && s.label() == screen.label())
            );
        }
        assert!(full.iter().all(|(slot, _)| *slot < 6));
    }
}
