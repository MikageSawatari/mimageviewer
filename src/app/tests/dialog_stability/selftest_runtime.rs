//! Pass-wide audits, sample completeness, and logical time.
use super::*;
#[test]
fn dialog_stability_selftest_representative_respects_individual_choices() {
    let mut case = cases_a::cases().remove(0);
    let mut row = control();
    row.role = accesskit::Role::Button;
    row.text = "Row: one".into();
    case.choices = vec![Choice::skip(row.role, "Row: one", "Sibling case")];
    assert!(!representative_row(&case, &row, row.role, "Row: "));
    case.choices[0] = Choice::not_shown(row.role, "Row: one", "Other state");
    assert!(!representative_row(&case, &row, row.role, "Row: "));
    case.choices[0] = Choice::click_witness(row.role, "Row: one", "Witness");
    assert!(representative_row(&case, &row, row.role, "Row: "));
    assert!(matches!(
        case.choices
            .iter()
            .find(|choice| row.matches(choice))
            .unwrap()
            .action,
        ChoiceAction::ClickWitness("Witness")
    ));
    // A changed row cannot substitute for an unchanged declared witness.
    assert!(click_state_changed("row before", Some("row after")));
    assert!(!click_state_changed("witness", Some("witness")));
    assert!(!click_state_changed("witness", None));
}
fn control() -> probe::Widget {
    let id = egui::Id::unique("transient");
    let rect = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(60.0, 20.0));
    probe::Widget {
        id,
        layer: egui::LayerId::background(),
        rect,
        interact: rect,
        enabled: true,
        clickable: true,
        role: accesskit::Role::CheckBox,
        text: "Transient".into(),
        value: String::new(),
        occurrence: 0,
        state: String::new(),
        selection: true,
        selected: false,
        ancestors: vec![id],
        clipped: false,
    }
}
#[test]
fn dialog_stability_selftest_transient_selection_is_audited_once() {
    let mut case = cases_a::cases().remove(0);
    case.choices.clear();
    let mut snapshot = probe::Snapshot {
        rect: None,
        widgets: vec![control()],
        invisible: vec![],
        hidden: 0,
    };
    let mut report = probe::Report::default();
    let mut seen = HashSet::new();
    audit_choices(
        &case,
        &snapshot,
        &mut seen,
        &mut report,
        "small",
        1,
        "phase without choices",
    );
    snapshot.widgets.clear();
    audit_choices(
        &case,
        &snapshot,
        &mut seen,
        &mut report,
        "small",
        2,
        "next sample",
    );
    snapshot.widgets.push(control());
    audit_choices(
        &case,
        &snapshot,
        &mut seen,
        &mut report,
        "small",
        3,
        "scroll",
    );
    assert_eq!(report.findings.len(), 1);
}
#[test]
fn dialog_stability_selftest_partial_combo_is_not_complete() {
    let mut case = cases_a::cases().remove(0);
    case.choices = vec![Choice::combo("Mode", &["A", "B"])];
    let name = case.choices[0].name();
    let mut selected = HashSet::new();
    let snapshot = probe::Snapshot {
        rect: None,
        widgets: vec![],
        invisible: vec![],
        hidden: 0,
    };
    assert!(record_combo_sample(&case, &name, "A", Some("B"), &snapshot, &mut selected).is_err());
    assert!(selected.is_empty());
    assert!(record_combo_sample(&case, &name, "A", None, &snapshot, &mut selected).is_err());
    assert!(record_combo_sample(&case, &name, "A", Some("A"), &snapshot, &mut selected).is_ok());
    assert!(selected.contains(&(name.clone(), "A".into())));
    case.combo_displays
        .push(("ComboBox:Mode#0", "B", ComboExpected::Value("Short B")));
    assert!(combo_display_errors(&case).is_empty());
    assert!(
        record_combo_sample(&case, &name, "B", Some("Short B"), &snapshot, &mut selected).is_ok()
    );
    let choice = Choice::combo("Mode", &["A", "B"]);
    let mut coverage = ChoiceCoverage::default();
    coverage.seen.insert(choice.name());
    coverage.pressed.insert(choice.name());
    coverage.samples.insert((choice.name(), "A".into()));
    let mut report = probe::Report::default();
    coverage.validate_on_screen("partial", "small", &[choice], &mut report);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.operation.contains("sample never selected: B"))
    );
}
#[test]
fn dialog_stability_selftest_row_families_do_not_cover_individual_choices() {
    let mut case = cases_a::cases().remove(0);
    let widget = control();
    case.choices = vec![Choice::click(widget.role, "Transient")];
    case.row_families = vec![RowFamily {
        may_be_absent: false,
        role: widget.role,
        prefix: "Trans",
        reason: "Repeated synthetic rows",
    }];
    assert!(row_family_errors(&case.row_families).is_empty());
    let mut invalid = case.row_families.clone();
    invalid[0].reason = "";
    assert_eq!(row_family_errors(&invalid).len(), 1);
    invalid[0].reason = "reason";
    invalid[0].prefix = "";
    assert_eq!(row_family_errors(&invalid).len(), 1);
    let snapshot = probe::Snapshot {
        rect: None,
        widgets: vec![widget],
        invisible: vec![],
        hidden: 0,
    };
    let mut report = probe::Report::default();
    audit_choices(
        &case,
        &snapshot,
        &mut HashSet::new(),
        &mut report,
        "screen",
        0,
        "audit",
    );
    assert!(report.findings.is_empty());
    let mut coverage = ChoiceCoverage::default();
    coverage.seen.insert(case.choices[0].name());
    coverage.validate_on_screen(case.name, "screen", &case.choices, &mut report);
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.operation.contains("never activated"))
    );
    report.findings.clear();
    case.choices.clear();
    case.row_families[0].prefix = "Other";
    audit_choices(
        &case,
        &snapshot,
        &mut HashSet::new(),
        &mut report,
        "screen",
        0,
        "audit",
    );
    assert_eq!(report.findings.len(), 1);
    report.findings.clear();
    report_row_families(
        &case,
        &HashSet::new(),
        &HashSet::new(),
        "screen",
        &mut report,
    );
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.operation.contains("row family never seen"))
    );
}
#[test]
fn dialog_stability_selftest_invisible_skip_still_requires_reason() {
    assert_eq!(
        choice_reason_errors(&[Choice::skip(accesskit::Role::CheckBox, "absent", " ")]).len(),
        1
    );
}
#[test]
fn dialog_stability_selftest_combo_display_overlap_and_witness() {
    let mut case = cases_a::cases().remove(0);
    case.choices = vec![Choice::combo("日付:", &["30日以内", "日数を指定"])];
    let name = "ComboBox:日付:#0";
    case.combo_displays = vec![(name, "日数を指定", ComboExpected::Value("30日以内"))];
    assert!(
        combo_display_errors(&case)
            .iter()
            .any(|error| error.contains("overlapping"))
    );
    case.combo_displays[0].2 =
        ComboExpected::WithControl("30日以内", accesskit::Role::SpinButton, "日付:");
    assert!(combo_display_errors(&case).is_empty());
    let mut snapshot = probe::Snapshot {
        rect: None,
        widgets: vec![],
        invisible: vec![],
        hidden: 0,
    };
    let mut samples = HashSet::new();
    assert!(
        record_combo_sample(
            &case,
            name,
            "日数を指定",
            Some("30日以内"),
            &snapshot,
            &mut samples
        )
        .is_err()
    );
    assert!(samples.is_empty());
    assert!(
        record_combo_sample(
            &case,
            name,
            "30日以内",
            Some("30日以内"),
            &snapshot,
            &mut samples
        )
        .is_ok()
    );
    let mut input = control();
    input.role = accesskit::Role::SpinButton;
    input.text = "日付:".into();
    snapshot.widgets.push(input);
    assert!(
        record_combo_sample(
            &case,
            name,
            "30日以内",
            Some("30日以内"),
            &snapshot,
            &mut samples
        )
        .is_err()
    );
    assert!(
        record_combo_sample(
            &case,
            name,
            "日数を指定",
            Some("30日以内"),
            &snapshot,
            &mut samples
        )
        .is_ok()
    );
}

#[test]
fn dialog_stability_selftest_logical_click_and_tooltip_time() {
    fn sequence(raw_time: f64) -> Option<u64> {
        let ctx = egui::Context::default();
        let mut center = egui::pos2(30.0, 30.0);
        let mut tooltip = None;
        let mut clicks = 0;
        for frame in 1..=120 {
            let mut input = Screen {
                size: [1000.0, 700.0],
                scale: 1.0,
            }
            .input(Vec::new());
            // input_state/mod.rs:1270-1282 updates last_move_time on every
            // PointerMoved, even at the same coordinate. Move onto the measured
            // button once; do not reset tooltip_delay during quiet frames.
            // tooltip.rs:374-383 suppresses the tooltip after a click until a
            // later movement. Frame49 is >0.1s after the release at41; move 1pt
            // within the button, then let velocity and tooltip_delay settle.
            if [1, 2].contains(&frame) {
                input.events.push(egui::Event::PointerMoved(center));
            } else if frame == 49 {
                input
                    .events
                    .push(egui::Event::PointerMoved(center + egui::vec2(1.0, 0.0)));
            }
            input.time = Some(raw_time);
            input.input_clock = Some(raw_time);
            set_frame_time(&mut input, frame);
            if [5, 6, 40, 41].contains(&frame) {
                input.events.push(egui::Event::PointerButton {
                    pos: center,
                    button: egui::PointerButton::Primary,
                    pressed: frame == 5 || frame == 40,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let response = ui.button("target").on_hover_text("tip");
                    center = response.rect.center();
                    clicks += usize::from(response.clicked());
                    assert!(!response.double_clicked());
                    if response.is_tooltip_open() && tooltip.is_none() {
                        assert!(frame > 49, "tooltip must follow post-click hover delay");
                        tooltip = Some(frame);
                    }
                });
                assert!((ui.input(|i| i.time) - frame as f64 / 60.0).abs() < 0.000001);
                assert_eq!(ui.input(|i| i.raw.input_clock), Some(frame as f64 / 60.0));
            });
            output.drop_without_applying_deltas();
        }
        assert_eq!(clicks, 2, "both timestamped clicks must reach the button");
        tooltip
    }
    let first = sequence(0.0);
    let second = sequence(9000.0);
    assert!(first.is_some());
    assert_eq!(first, second);
}
#[test]
fn dialog_stability_selftest_split_origin_and_position_bound() {
    let case = cases_a::cases().remove(0);
    let mut part = execution::split(
        cases_preferences::cases()
            .into_iter()
            .find(|c| c.name == "preferences_spread_mode")
            .unwrap(),
    )
    .remove(0);
    part.position_owner = Some(case.name);
    assert!(position_owner_error(&part, &[(case.name, case.origin)]).is_some());
    part.position_budget = Some((4, 3));
    let mut invalid = vec![part];
    execution::validate(&mut invalid);
    assert!(
        invalid[0]
            .declaration_errors
            .iter()
            .any(|error| error.contains("max_positions"))
    );
    for (name, screen) in [
        ("preferences_spread_mode", "1600x900@1"),
        ("preferences_spread_mode_small", "1093x614@1.5"),
    ] {
        let entries: Vec<_> = known::KNOWN
            .iter()
            .filter(|entry| entry.case == name)
            .collect();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|entry| entry.screen == Some(screen)));
    }
    let source_cases = cases_preferences::cases();
    for (name, owner, checks) in [
        (
            "preferences_context_menu_layout",
            Some("preferences_context_menu_layout"),
            true,
        ),
        (
            "preferences_spread_mode",
            Some("preferences_spread_mode"),
            true,
        ),
        (
            "preferences_spread_mode_part2",
            Some("preferences_spread_mode"),
            false,
        ),
        (
            "preferences_context_menu_layout_part3",
            Some("preferences_context_menu_layout"),
            false,
        ),
        ("preferences_menu_tools", None, true),
        (
            "preferences_context_separators_containers",
            Some("preferences_context_menu_layout"),
            false,
        ),
        (
            "preferences_context_separators_surfaces_part2",
            Some("preferences_context_menu_layout"),
            false,
        ),
        (
            "preferences_context_separators_first_part2",
            Some("preferences_context_menu_layout"),
            false,
        ),
        (
            "preferences_context_separators_surfaces",
            Some("preferences_context_menu_layout"),
            false,
        ),
        ("preferences_menu_books", None, true),
        ("preferences_menu_collections", None, true),
    ] {
        let source = source_cases.iter().find(|case| case.name == name).unwrap();
        assert_eq!(source.position_owner, owner);
        assert_eq!(source.position_checks, checks);
        let mut screens = execution::split(source.clone());
        assert_eq!(screens.len(), 2);
        execution::validate(&mut screens);
        assert!(
            screens
                .iter()
                .all(|case| case.declaration_errors.is_empty())
        );
        for (small, case) in [false, true].into_iter().zip(&screens) {
            let work = case.execution.unwrap();
            assert_eq!(work.small, small);
            assert_eq!(work.stage, execution::Stage::Complete);
            assert_eq!(case.position_owner, source.position_owner);
            assert_eq!(case.position_checks, source.position_checks);
            assert_eq!(case.position_budget, source.position_budget);
        }
        let mut changed = screens.clone();
        changed[1].position_checks = !source.position_checks;
        execution::validate(&mut changed);
        assert!(changed.iter().all(|case| {
            case.declaration_errors
                .iter()
                .any(|error| error.contains("changed position ownership"))
        }));
        screens.pop();
        execution::validate(&mut screens);
        assert!(!screens[0].declaration_errors.is_empty());
    }
}
