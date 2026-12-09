//! Exercise the real constrained numeric rows without opening menus or loading media.
use super::*;
use egui_kittest::kittest::{NodeT, Queryable};

#[derive(Clone, Copy, Debug)]
pub(crate) enum NumericCommitAction {
    Enter,
    Escape,
    Blur,
}

pub(crate) const NUMERIC_COMMIT_ACTIONS: [NumericCommitAction; 3] = [
    NumericCommitAction::Enter,
    NumericCommitAction::Escape,
    NumericCommitAction::Blur,
];

pub(crate) fn assert_numeric_commit_transition<S: Clone + PartialEq + std::fmt::Debug + 'static>(
    initial: S,
    expected: S,
    spin_index: usize,
    text: &str,
    action: NumericCommitAction,
    mut draw: impl FnMut(&mut egui::Ui, &mut S) -> bool + 'static,
) {
    let _input = crate::key_input::lock_test_input();
    let mut harness = crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(900.0, 700.0))
        .build_ui_state(
            move |ui, state: &mut (S, usize)| {
                if draw(ui, &mut state.0) {
                    state.1 += 1;
                }
                let _ = ui.button("Finish numeric edit");
            },
            (initial.clone(), 0_usize),
        );
    harness.run_steps(3);
    assert_eq!(
        harness.state().0,
        initial,
        "initial constraints must already hold"
    );
    harness.state_mut().1 = 0;
    harness
        .get_all_by_role(egui::accesskit::Role::SpinButton)
        .nth(spin_index)
        .expect("production numeric row")
        .click();
    harness.run_steps(2);
    let focused = harness
        .ctx
        .memory(|memory| memory.focused())
        .expect("numeric focus");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_steps(1);
    for character in text.chars() {
        harness.event(egui::Event::Text(character.to_string()));
        harness.run_steps(2);
        assert_eq!(harness.ctx.memory(|memory| memory.focused()), Some(focused));
        assert_eq!(
            harness.state().0,
            initial,
            "field {spin_index}, after {character:?}, {action:?}"
        );
        assert_eq!(harness.state().1, 0, "typing must not trigger the handler");
    }
    match action {
        NumericCommitAction::Enter => harness.key_press(egui::Key::Enter),
        NumericCommitAction::Escape => harness.key_press(egui::Key::Escape),
        NumericCommitAction::Blur => harness.get_by_label("Finish numeric edit").click(),
    }
    harness.run_steps(3);
    let expected = if matches!(action, NumericCommitAction::Escape) {
        initial.clone()
    } else {
        expected
    };
    assert_eq!(
        harness.state().0,
        expected,
        "field {spin_index}, {action:?}"
    );
    assert_eq!(
        harness.state().1,
        usize::from(expected != initial),
        "one commit, no per-digit writes"
    );
    harness.run_steps(3);
    assert_eq!(harness.state().0, expected);
    assert_eq!(harness.state().1, usize::from(expected != initial));
}

pub(crate) fn calendar_range() -> FacetDatePreset {
    FacetDatePreset::Range {
        start: Some(FacetCalendarDate::new(2020, 2, 20)),
        end: Some(FacetCalendarDate::new(2025, 12, 25)),
    }
}

pub(crate) fn calendar_commit_cases() -> Vec<(usize, &'static str, FacetDatePreset)> {
    [
        (0, "2030", (2030, 2, 20), (2025, 12, 25)),
        (1, "12", (2020, 12, 20), (2025, 12, 25)),
        (2, "28", (2020, 2, 28), (2025, 12, 25)),
        (3, "2010", (2020, 2, 20), (2010, 12, 25)),
        (4, "1", (2020, 2, 20), (2025, 1, 25)),
        (5, "1", (2020, 2, 20), (2025, 12, 1)),
    ]
    .into_iter()
    .map(|(field, text, start, end)| {
        (
            field,
            text,
            FacetDatePreset::Range {
                start: Some(FacetCalendarDate::new(start.0, start.1, start.2)),
                end: Some(FacetCalendarDate::new(end.0, end.1, end.2)),
            }
            .sanitized(),
        )
    })
    .collect()
}

#[test]
fn numeric_commit_facet_date_both_endpoints_and_calendar_components_wait_for_commit() {
    for action in NUMERIC_COMMIT_ACTIONS {
        for (field, text, expected) in calendar_commit_cases() {
            assert_numeric_commit_transition(
                calendar_range(),
                expected,
                field,
                text,
                action,
                |ui, preset| {
                    let FacetDatePreset::Range { mut start, mut end } = *preset else {
                        unreachable!()
                    };
                    let changed = draw_facet_calendar_date_row(ui, "開始", &mut start)
                        | draw_facet_calendar_date_row(ui, "終了", &mut end);
                    if changed {
                        *preset = FacetDatePreset::Range { start, end }.sanitized();
                    }
                    changed
                },
            );
        }
    }
}

pub(crate) fn size_range(min: u32, max: u32) -> FacetSizePreset {
    FacetSizePreset::Range {
        min: Some(FacetSizeValue::new(min, FacetSizeUnit::KB)),
        max: Some(FacetSizeValue::new(max, FacetSizeUnit::KB)),
    }
}

#[test]
fn numeric_commit_facet_size_both_endpoints_swap_only_after_commit() {
    for action in NUMERIC_COMMIT_ACTIONS {
        for (field, text, expected) in [
            (0, "300", size_range(200, 300)),
            (1, "50", size_range(50, 100)),
        ] {
            assert_numeric_commit_transition(
                size_range(100, 200),
                expected,
                field,
                text,
                action,
                |ui, preset| {
                    let FacetSizePreset::Range { mut min, mut max } = *preset else {
                        unreachable!()
                    };
                    let changed = draw_facet_size_value_row(
                        ui,
                        "下限",
                        "以上",
                        "numeric_min",
                        &mut min,
                        FacetSizeValue::new(100, FacetSizeUnit::KB),
                    ) | draw_facet_size_value_row(
                        ui,
                        "上限",
                        "未満",
                        "numeric_max",
                        &mut max,
                        FacetSizeValue::new(200, FacetSizeUnit::KB),
                    );
                    if changed {
                        *preset = FacetSizePreset::Range { min, max }.sanitized();
                    }
                    changed
                },
            );
        }
    }
}

#[test]
fn numeric_commit_facet_duration_both_endpoints_swap_only_after_commit() {
    let initial = FacetDurationPreset::Range {
        min: Some(10),
        max: Some(20),
    };
    for action in NUMERIC_COMMIT_ACTIONS {
        for (field, text, expected) in [
            (
                0,
                "30",
                FacetDurationPreset::Range {
                    min: Some(20),
                    max: Some(30),
                },
            ),
            (
                1,
                "5",
                FacetDurationPreset::Range {
                    min: Some(5),
                    max: Some(10),
                },
            ),
        ] {
            assert_numeric_commit_transition(
                initial,
                expected,
                field,
                text,
                action,
                |ui, preset| {
                    let FacetDurationPreset::Range { mut min, mut max } = *preset else {
                        unreachable!()
                    };
                    let changed = draw_facet_duration_value_row(ui, "下限", "以上", &mut min, 1)
                        | draw_facet_duration_value_row(ui, "上限", "未満", &mut max, 10);
                    if changed {
                        *preset = FacetDurationPreset::Range { min, max }.sanitized();
                    }
                    changed
                },
            );
        }
    }
}

#[test]
fn numeric_commit_color_search_hsl_rebuilds_rgb_only_at_commit() {
    for action in NUMERIC_COMMIT_ACTIONS {
        for (field, text) in [(0, "150"), (1, "75"), (2, "25")] {
            let initial = [160, 96, 96];
            let (h, s, l) = crate::color_search::rgb_to_hsl(initial);
            let mut channels = [h.round(), (s * 100.0).round(), (l * 100.0).round()];
            channels[field] = text.parse::<f32>().unwrap();
            let expected = crate::color_search::hsl_to_rgb(
                channels[0],
                channels[1] / 100.0,
                channels[2] / 100.0,
            );
            let mut app = crate::app::setup_app_for_test();
            app.color_filter.input_mode = crate::color_search::ColorInputMode::Hsl;
            app.color_filter.enabled = true;
            assert_numeric_commit_transition(
                initial,
                expected,
                field,
                text,
                action,
                move |ui, rgb| {
                    app.color_filter.query_rgb = *rgb;
                    app.color_filter.input_has_focus = false;
                    let changed = app.draw_image_color_inputs(ui);
                    *rgb = app.color_filter.query_rgb;
                    changed
                },
            );
        }
    }
}

#[test]
fn numeric_commit_color_search_gray_hue_remains_rgb_owned_after_commit() {
    for action in NUMERIC_COMMIT_ACTIONS {
        let mut app = crate::app::setup_app_for_test();
        app.color_filter.input_mode = crate::color_search::ColorInputMode::Hsl;
        app.color_filter.enabled = true;
        assert_numeric_commit_transition(
            [128, 128, 128],
            [128, 128, 128],
            0,
            "150",
            action,
            move |ui, rgb| {
                app.color_filter.query_rgb = *rgb;
                app.color_filter.input_has_focus = false;
                let changed = app.draw_image_color_inputs(ui);
                *rgb = app.color_filter.query_rgb;
                // Hue cannot persist when the RGB-owned color has no saturation.
                assert_eq!(crate::color_search::rgb_to_hsl(*rgb).0, 0.0);
                changed
            },
        );
    }
}
