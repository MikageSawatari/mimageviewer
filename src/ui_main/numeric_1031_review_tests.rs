use super::*;
use crate::settings::FacetRangeSide::{Lower, Upper};
use egui_kittest::{Harness, kittest::Queryable};

fn edit<S>(h: &mut Harness<'_, S>, index: usize, text: &str) {
    h.run_steps(3);
    h.get_all_by_role(egui::accesskit::Role::SpinButton)
        .into_iter()
        .nth(index)
        .unwrap()
        .click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    let mut partial = String::new();
    for c in text.chars() {
        partial.push(c);
        h.event(egui::Event::Text(c.to_string()));
        h.run_steps(2);
        assert_eq!(
            h.get_all_by_role(egui::accesskit::Role::SpinButton)
                .into_iter()
                .nth(index)
                .unwrap()
                .value(),
            Some(partial.clone())
        );
    }
}

#[test]
fn numeric_1031_date_components_preserve_unedited_month_and_day() {
    for (side, current, sibling, component, text, expected) in [
        (
            Upper,
            (2026, 8, 20),
            (2026, 6, 15),
            0,
            "2027",
            (2027, 8, 20),
        ),
        (Upper, (2026, 8, 20), (2026, 6, 15), 1, "10", (2026, 10, 20)),
        (
            Lower,
            (2026, 6, 15),
            (2026, 8, 20),
            0,
            "2027",
            (2026, 6, 15),
        ),
        (Lower, (2027, 8, 20), (2026, 6, 15), 1, "1", (2027, 8, 20)),
    ] {
        let date = |(y, m, d)| FacetCalendarDate::new(y, m, d);
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 200.0))
            .build_ui_state(
                move |ui, value: &mut Option<FacetCalendarDate>| {
                    draw_facet_calendar_date_row(ui, "Value", value, Some(date(sibling)), side);
                },
                Some(date(current)),
            );
        edit(&mut h, component, text);
        assert_eq!(*h.state(), Some(date(expected)));
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert_eq!(*h.state(), Some(date(expected)));
    }
    let original = FacetCalendarDate::new(2026, 8, 20);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(600.0, 200.0))
        .build_ui_state(
            |ui, value: &mut Option<FacetCalendarDate>| {
                draw_facet_calendar_date_row(
                    ui,
                    "Value",
                    value,
                    Some(FacetCalendarDate::new(2026, 6, 15)),
                    Upper,
                );
            },
            Some(original),
        );
    h.run_steps(3);
    h.get_all_by_role(egui::accesskit::Role::SpinButton)
        .into_iter()
        .next()
        .unwrap()
        .click();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(*h.state(), Some(original));
}

#[test]
fn numeric_1031_enabling_integer_defaults_stops_at_sibling() {
    for duration in [false, true] {
        for side in [Lower, Upper] {
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .build_ui_state(
                    move |ui, value: &mut Option<u32>| {
                        let default = if side == Lower { 100 } else { 10 };
                        if duration {
                            draw_facet_duration_value_row(
                                ui,
                                "Value",
                                "",
                                value,
                                default,
                                Some(30),
                                side,
                            );
                        } else {
                            draw_facet_page_count_value_row(
                                ui,
                                "Value",
                                "pages",
                                "",
                                value,
                                default,
                                Some(30),
                                side,
                            );
                        }
                    },
                    None,
                );
            h.run_steps(3);
            h.get_by_role(egui::accesskit::Role::CheckBox).click();
            h.run_steps(2);
            assert_eq!(*h.state(), Some(30));
        }
    }
}

#[test]
fn numeric_1031_enabling_date_and_size_defaults_obeys_range_or_stays_disabled() {
    for side in [Lower, Upper] {
        let boundary = if side == Lower {
            FacetCalendarDate::new(1970, 1, 1)
        } else {
            FacetCalendarDate::new(9999, 12, 31)
        };
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .with_size(egui::vec2(600.0, 200.0))
            .build_ui_state(
                move |ui, value: &mut Option<FacetCalendarDate>| {
                    draw_facet_calendar_date_row(ui, "Value", value, Some(boundary), side);
                },
                None,
            );
        h.run_steps(3);
        h.get_by_role(egui::accesskit::Role::CheckBox).click();
        h.run_steps(2);
        assert_eq!(*h.state(), Some(boundary));
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, value: &mut Option<FacetSizeValue>| {
                    draw_facet_size_value_row(
                        ui,
                        "Value",
                        "",
                        "test",
                        value,
                        FacetSizeValue::new(
                            if side == Lower { 100 } else { 10 },
                            FacetSizeUnit::KB,
                        ),
                        Some(30 * 1024),
                        side,
                    );
                },
                None,
            );
        h.run_steps(3);
        h.get_by_role(egui::accesskit::Role::CheckBox).click();
        h.run_steps(2);
        assert_eq!(*h.state(), Some(FacetSizeValue::new(30, FacetSizeUnit::KB)));
    }
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .build_ui_state(
            |ui, value: &mut Option<FacetSizeValue>| {
                draw_facet_size_value_row(
                    ui,
                    "Value",
                    "",
                    "test",
                    value,
                    FacetSizeValue::new(10, FacetSizeUnit::KB),
                    Some(u64::MAX),
                    Upper,
                );
            },
            None,
        );
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::CheckBox).click();
    h.run_steps(2);
    assert_eq!(*h.state(), None);
    let mut h = crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(600.0, 200.0))
        .build_ui_state(
            |ui, value: &mut Option<FacetCalendarDate>| {
                draw_facet_calendar_date_row(
                    ui,
                    "Value",
                    value,
                    Some(FacetCalendarDate {
                        year: 10000,
                        month: 1,
                        day: 1,
                    }),
                    Upper,
                );
            },
            None,
        );
    h.run_steps(3);
    h.get_by_role(egui::accesskit::Role::CheckBox).click();
    h.run_steps(2);
    assert_eq!(*h.state(), None);
}

#[test]
fn numeric_1031_page_zero_sibling_is_unspecified_but_duration_zero_is_bound() {
    for duration in [false, true] {
        let mut h = crate::test_ui::builder()
            .with_context_setup(crate::ui_fonts::configure_fonts)
            .build_ui_state(
                move |ui, value: &mut Option<u32>| {
                    if duration {
                        draw_facet_duration_value_row(ui, "Value", "", value, 1, Some(0), Lower);
                    } else {
                        draw_facet_page_count_value_row(
                            ui,
                            "Value",
                            "pages",
                            "",
                            value,
                            1,
                            Some(0),
                            Lower,
                        );
                    }
                },
                Some(0),
            );
        edit(&mut h, 0, "20");
        assert_eq!(*h.state(), Some(if duration { 0 } else { 20 }));
    }
}
