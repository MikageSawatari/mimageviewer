use super::*;
use crate::ui_main::numeric_commit_tests::{
    NUMERIC_COMMIT_ACTIONS, assert_numeric_commit_transition, calendar_commit_cases,
    calendar_range, size_range,
};
use egui_kittest::kittest::{NodeT, Queryable};

#[test]
fn numeric_commit_subfolder_date_both_endpoints_and_components_wait_for_commit() {
    for action in NUMERIC_COMMIT_ACTIONS {
        for (field, text, expected) in calendar_commit_cases() {
            let initial = SubfolderExpansionScanFilter {
                date_preset: Some(calendar_range()),
                ..Default::default()
            };
            let expected = SubfolderExpansionScanFilter {
                date_preset: Some(expected),
                ..Default::default()
            };
            assert_numeric_commit_transition(
                initial,
                expected,
                field,
                text,
                action,
                |ui, filter| {
                    let before = filter.clone();
                    draw_date_filter(ui, filter);
                    *filter != before
                },
            );
        }
    }
}

#[test]
fn numeric_commit_subfolder_size_both_endpoints_swap_only_after_commit() {
    for action in NUMERIC_COMMIT_ACTIONS {
        for (field, text, expected) in [
            (0, "300", size_range(200, 300)),
            (1, "50", size_range(50, 100)),
        ] {
            let initial = SubfolderExpansionScanFilter {
                size_preset: Some(size_range(100, 200)),
                ..Default::default()
            };
            let expected = SubfolderExpansionScanFilter {
                size_preset: Some(expected),
                ..Default::default()
            };
            assert_numeric_commit_transition(
                initial,
                expected,
                field,
                text,
                action,
                |ui, filter| {
                    let before = filter.clone();
                    draw_size_filter(ui, filter);
                    *filter != before
                },
            );
        }
    }
}

fn dialog_harness(date: bool) -> egui_kittest::Harness<'static, crate::app::AppTestEnvForTest> {
    let mut app = crate::app::setup_app_for_test();
    app.current_folder = None; // Confirming cannot start a filesystem scan in this fixture.
    app.show_subfolder_expansion_dialog = true;
    app.settings.subfolder_expansion_filter_date_preset = date.then_some(calendar_range());
    app.settings.subfolder_expansion_filter_size_preset = (!date).then_some(size_range(100, 200));
    crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::ime_focus::install_ime_input_policy(ctx);
        })
        .with_size(egui::vec2(1000.0, 800.0))
        .build_ui_state(
            |ui, app: &mut crate::app::AppTestEnvForTest| {
                app.update_ime_state(ui.ctx());
                app.show_subfolder_expansion_dialog_window(ui.ctx());
            },
            app,
        )
}

fn focus_first_number(harness: &mut egui_kittest::Harness<'_, crate::app::AppTestEnvForTest>) {
    harness.run_steps(3);
    harness
        .get_all_by_role(egui::accesskit::Role::SpinButton)
        .next()
        .unwrap()
        .click();
    harness.run_steps(2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.run_steps(1);
}

#[test]
fn numeric_commit_subfolder_dialog_enter_reads_committed_date_and_size_before_execute() {
    for date in [false, true] {
        let mut harness = dialog_harness(date);
        focus_first_number(&mut harness);
        let original_date = harness
            .state()
            .settings
            .subfolder_expansion_filter_date_preset;
        let original_size = harness
            .state()
            .settings
            .subfolder_expansion_filter_size_preset;
        for character in if date { "2030" } else { "300" }.chars() {
            harness.event(egui::Event::Text(character.to_string()));
            harness.run_steps(2);
            assert!(harness.state().show_subfolder_expansion_dialog);
            assert_eq!(
                harness
                    .state()
                    .settings
                    .subfolder_expansion_filter_date_preset,
                original_date
            );
            assert_eq!(
                harness
                    .state()
                    .settings
                    .subfolder_expansion_filter_size_preset,
                original_size
            );
        }
        harness.key_press(egui::Key::Enter);
        harness.run_steps(3);
        assert!(!harness.state().show_subfolder_expansion_dialog);
        assert!(harness.state().subfolder_expansion_pending.is_none());
        if date {
            assert_eq!(
                harness
                    .state()
                    .settings
                    .subfolder_expansion_filter_date_preset,
                Some(FacetDatePreset::Range {
                    start: Some(FacetCalendarDate::new(2025, 12, 25)),
                    end: Some(FacetCalendarDate::new(2030, 2, 20))
                })
            );
        } else {
            assert_eq!(
                harness
                    .state()
                    .settings
                    .subfolder_expansion_filter_size_preset,
                Some(size_range(200, 300))
            );
        }
    }
}

#[test]
fn numeric_commit_subfolder_dialog_ime_preedit_waits_for_terminal_commit_and_normal_enter() {
    let mut harness = dialog_harness(false);
    focus_first_number(&mut harness);
    let enter = || egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: Some(egui::Key::Enter),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    harness.input_mut().events = vec![
        egui::Event::Ime(egui::ImeEvent::Enabled),
        egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "300".into(),
            active_range_chars: None,
        }),
    ];
    // The native bridge does not deliver a normal Key::Enter for the key the
    // IME used to commit. Keep that delivery distinct from a subsequent Enter.
    harness.step();
    assert!(harness.state().show_subfolder_expansion_dialog);
    assert_eq!(
        harness
            .state()
            .settings
            .subfolder_expansion_filter_size_preset,
        Some(size_range(100, 200))
    );
    harness.input_mut().events = vec![
        egui::Event::Ime(egui::ImeEvent::Commit("300".into())),
        egui::Event::Ime(egui::ImeEvent::Disabled),
    ];
    harness.step();
    harness.run_steps(1);
    assert!(harness.state().show_subfolder_expansion_dialog);
    assert_eq!(
        harness
            .state()
            .settings
            .subfolder_expansion_filter_size_preset,
        Some(size_range(100, 200))
    );
    harness.input_mut().events = vec![enter()];
    harness.step();
    harness.run_steps(2);
    assert!(!harness.state().show_subfolder_expansion_dialog);
    assert_eq!(
        harness
            .state()
            .settings
            .subfolder_expansion_filter_size_preset,
        Some(size_range(200, 300))
    );
}
