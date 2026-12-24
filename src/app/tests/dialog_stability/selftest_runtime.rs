//! Pass-wide audits, sample completeness, and logical time.
use super::*;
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
fn dialog_stability_selftest_invisible_skip_still_requires_reason() {
    assert_eq!(
        choice_reason_errors(&[Choice::skip(accesskit::Role::CheckBox, "absent", " ")]).len(),
        1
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
            .find(|c| c.name == "operation_customize_commands")
            .unwrap(),
    )
    .remove(0);
    part.position_owner = Some(case.name);
    assert!(position_owner_error(&part, &[(case.name, case.origin)]).is_some());
    let mut declaration = Representative {
        all: vec!["row".into()],
        selected: vec!["row".into()],
        kind: "rows",
        source: "fixture",
        reason: "fixture",
        max_positions: Some(4),
        max_hover_centers: Some(3),
    };
    part.position_budget = None;
    assert!(!execution::representative_errors(&part, &declaration).is_empty());
    declaration.max_positions = None;
    assert!(!execution::representative_errors(&part, &declaration).is_empty());
    declaration.max_positions = Some(3);
    assert!(execution::representative_errors(&part, &declaration).is_empty());

    let source = cases_preferences::cases()
        .into_iter()
        .find(|case| case.name == "preferences_context_menu_layout")
        .unwrap();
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
    screens.pop();
    execution::validate(&mut screens);
    assert!(!screens[0].declaration_errors.is_empty());
}
