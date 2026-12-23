//! Real egui windows with deliberate faults, measured by the production-case probe.
//! No App, workers, native windows, filesystem, or profile are involved.
use super::probe::{Report, Snapshot, Widget};
use super::*;

const AREA: &str = "dialog_stability_selftest";
const CASE: &str = "selftest";
const SCREEN: &str = "1000x700@1";

#[derive(Clone, Copy)]
enum Behavior {
    Stable,
    RedrawGrowth,
    PointerGrowth,
    CenteredChoice,
    MovingFooter,
}

struct WindowFixture {
    ctx: egui::Context,
    behavior: Behavior,
    height: f32,
    expanded: bool,
    frame: u64,
}

impl WindowFixture {
    fn new(behavior: Behavior) -> Self {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        ctx.enable_accesskit();
        Self {
            ctx,
            behavior,
            height: 150.0,
            expanded: false,
            frame: 0,
        }
    }

    fn tick(&mut self, events: Vec<egui::Event>) -> Snapshot {
        self.frame += 1;
        let mut input = Screen {
            size: [1000.0, 700.0],
            scale: 1.0,
        }
        .input(events);
        input.time = Some(self.frame as f64 / 60.0);
        let behavior = self.behavior;
        let height = &mut self.height;
        let expanded = &mut self.expanded;
        // vendor/egui/src/context.rs:1155 runs one actual pass, with prev_pass widgets
        // subsequently captured exactly as in the App harness (including visible filtering).
        let output = self.ctx.run_pass(input, |ctx| {
            match behavior {
                Behavior::RedrawGrowth => *height += 0.25,
                Behavior::PointerGrowth if ctx.input(|i| i.pointer.hover_pos().is_some()) => {
                    *height += 4.0;
                }
                _ => {}
            }
            let mut window = egui::Window::new("Self test")
                .id(egui::Id::unique(AREA))
                .collapsible(false)
                .resizable(false);
            window = match behavior {
                Behavior::CenteredChoice => window
                    .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                    .auto_sized(),
                Behavior::MovingFooter => window.default_pos(egui::pos2(60.0, 40.0)).auto_sized(),
                _ => window
                    .default_pos(egui::pos2(60.0, 40.0))
                    .fixed_size(egui::vec2(280.0, *height)),
            };
            window.show(ctx, |ui| {
                ui.set_min_width(240.0);
                ui.label("Ready");
                if matches!(behavior, Behavior::CenteredChoice | Behavior::Stable) {
                    ui.checkbox(expanded, "Expand");
                }
                if matches!(behavior, Behavior::Stable) {
                    // Change content in a reserved line, without changing layout.
                    ui.label(if *expanded { "Expanded" } else { "Waiting" });
                } else if *expanded {
                    ui.add_space(90.0);
                    ui.label("Expanded");
                }
                let _ = ui.button("Footer");
            });
        });
        let snapshot = Snapshot::capture(&self.ctx, &output, egui::Id::unique(AREA));
        output.drop_without_applying_deltas();
        snapshot
    }

    fn baseline(&mut self) -> Snapshot {
        // Same fixed four-frame settling allowance, after the initial visible pass.
        let _ = self.tick(Vec::new());
        let mut snapshot = self.tick(Vec::new());
        assert!(
            snapshot.marker("Ready"),
            "selftest must measure visible widgets"
        );
        for _ in 0..4 {
            snapshot = self.tick(Vec::new());
        }
        assert!(snapshot.rect.is_some());
        assert!(snapshot.marker("Ready"));
        snapshot
    }
}

fn widget(snapshot: &Snapshot, text: &str) -> Widget {
    snapshot
        .widgets
        .iter()
        .find(|w| w.text == text)
        .unwrap_or_else(|| panic!("selftest missing visible widget {text}"))
        .clone()
}

fn stable(
    report: &mut Report,
    fixture: &WindowFixture,
    baseline: &Snapshot,
    current: &Snapshot,
    rule: &str,
) {
    report.stable(
        CASE,
        SCREEN,
        rule,
        baseline,
        current,
        fixture.frame,
        "selftest frame",
    );
}

fn position(
    report: &mut Report,
    fixture: &WindowFixture,
    baseline: &Widget,
    current: &Snapshot,
    rule: &str,
) {
    let now = current
        .find(baseline)
        .expect("tracked selftest widget must remain visible");
    report.compare(
        CASE,
        SCREEN,
        rule,
        &baseline.name(),
        baseline.rect,
        now.rect,
        true,
        fixture.frame,
        "selftest transition",
    );
}

#[test]
fn dialog_stability_selftest_redraw_growth_is_detected_against_fixed_baseline() {
    let mut fixture = WindowFixture::new(Behavior::RedrawGrowth);
    let baseline = fixture.baseline();
    let mut report = Report::default();
    for _ in 0..60 {
        let current = fixture.tick(Vec::new());
        stable(&mut report, &fixture, &baseline, &current, "1");
    }
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "1" && f.component == "window"),
        "{}",
        report.table()
    );
}

#[test]
fn dialog_stability_selftest_pointer_growth_is_detected() {
    let mut fixture = WindowFixture::new(Behavior::PointerGrowth);
    let baseline = fixture.baseline();
    let mut report = Report::default();
    for _ in 0..60 {
        let current = fixture.tick(Vec::new());
        stable(&mut report, &fixture, &baseline, &current, "1");
    }
    assert!(
        report.findings.is_empty(),
        "pointer fault must be idle until input: {}",
        report.table()
    );
    for x in 0..7 {
        let point = baseline.rect.unwrap().center() + egui::vec2(x as f32, 0.0);
        for _ in 0..2 {
            let current = fixture.tick(vec![egui::Event::PointerMoved(point)]);
            stable(&mut report, &fixture, &baseline, &current, "2");
        }
    }
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "2" && f.component == "window"),
        "{}",
        report.table()
    );
}

#[test]
fn dialog_stability_selftest_centered_choice_movement_is_detected_after_real_click() {
    let mut fixture = WindowFixture::new(Behavior::CenteredChoice);
    let baseline = fixture.baseline();
    let checkbox = widget(&baseline, "Expand");
    assert!(checkbox.selection && checkbox.enabled && checkbox.clickable);
    let pos = checkbox.interact.center();
    assert_eq!(fixture.ctx.layer_id_at(pos), Some(checkbox.layer));
    let mut report = Report::default();
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![super::pointer(pos, true)],
        vec![super::pointer(pos, false)],
    ] {
        let current = fixture.tick(events);
        position(&mut report, &fixture, &checkbox, &current, "3");
    }
    assert!(
        fixture.expanded,
        "pointer press/release must actually toggle the checkbox"
    );
    let mut saw_marker = false;
    for _ in 0..=12 {
        let current = fixture.tick(Vec::new());
        saw_marker |= current.marker("Expanded");
        assert_ne!(
            widget(&current, "Expand").state,
            checkbox.state,
            "AccessKit must confirm the changed selection"
        );
        position(&mut report, &fixture, &checkbox, &current, "3");
    }
    assert!(saw_marker, "expanded state must actually have been drawn");
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "3" && f.component.contains("Expand")),
        "{}",
        report.table()
    );
}

#[test]
fn dialog_stability_selftest_state_transition_footer_movement_is_detected() {
    let mut fixture = WindowFixture::new(Behavior::MovingFooter);
    let baseline = fixture.baseline();
    let footer = widget(&baseline, "Footer");
    fixture.expanded = true;
    let mut report = Report::default();
    let mut saw_marker = false;
    for _ in 0..=12 {
        let current = fixture.tick(Vec::new());
        saw_marker |= current.marker("Expanded");
        report.compare(
            CASE,
            SCREEN,
            "4",
            "window",
            baseline.rect.unwrap(),
            current.rect.unwrap(),
            true,
            fixture.frame,
            "Waiting -> Expanded",
        );
        position(&mut report, &fixture, &footer, &current, "4");
    }
    assert!(saw_marker, "new phase must actually have been drawn");
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "4" && f.component.contains("Footer")),
        "{}",
        report.table()
    );
}

#[test]
fn dialog_stability_selftest_stable_window_passes_idle_and_pointer_rules() {
    let mut fixture = WindowFixture::new(Behavior::Stable);
    let baseline = fixture.baseline();
    let mut report = Report::default();
    for _ in 0..60 {
        let current = fixture.tick(Vec::new());
        stable(&mut report, &fixture, &baseline, &current, "1");
    }
    let rect = baseline.rect.unwrap();
    let points = (0..7)
        .flat_map(|x| {
            (0..5).map(move |y| {
                egui::pos2(
                    rect.left() + rect.width() * (x as f32 + 0.5) / 7.0,
                    rect.top() + rect.height() * (y as f32 + 0.5) / 5.0,
                )
            })
        })
        .chain(
            baseline
                .widgets
                .iter()
                .filter(|w| w.clickable)
                .map(|w| w.interact.center()),
        )
        .chain(std::iter::once(egui::pos2(1.0, 1.0)));
    for point in points {
        for _ in 0..2 {
            let current = fixture.tick(vec![egui::Event::PointerMoved(point)]);
            stable(&mut report, &fixture, &baseline, &current, "2");
        }
    }
    assert!(report.findings.is_empty(), "{}", report.table());
}

#[test]
fn dialog_stability_selftest_stable_choice_and_state_transition_pass() {
    let mut fixture = WindowFixture::new(Behavior::Stable);
    let baseline = fixture.baseline();
    let checkbox = widget(&baseline, "Expand");
    let pos = checkbox.interact.center();
    assert_eq!(fixture.ctx.layer_id_at(pos), Some(checkbox.layer));
    let mut report = Report::default();
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![super::pointer(pos, true)],
        vec![super::pointer(pos, false)],
    ] {
        let current = fixture.tick(events);
        position(&mut report, &fixture, &checkbox, &current, "3");
    }
    assert!(fixture.expanded);
    let mut before_phase = fixture.tick(Vec::new());
    assert!(before_phase.marker("Expanded"));
    for _ in 0..12 {
        before_phase = fixture.tick(Vec::new());
        position(&mut report, &fixture, &checkbox, &before_phase, "3");
    }
    let footer = widget(&before_phase, "Footer");
    fixture.expanded = false;
    for _ in 0..=12 {
        let current = fixture.tick(Vec::new());
        assert!(current.marker("Waiting"));
        report.compare(
            CASE,
            SCREEN,
            "4",
            "window",
            before_phase.rect.unwrap(),
            current.rect.unwrap(),
            true,
            fixture.frame,
            "Expanded -> Waiting",
        );
        position(&mut report, &fixture, &footer, &current, "4");
    }
    assert!(report.findings.is_empty(), "{}", report.table());
}

#[test]
fn dialog_stability_selftest_subthreshold_steps_accumulate_against_baseline() {
    let baseline = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 50.0));
    let mut cumulative = Report::default();
    let mut consecutive = Report::default();
    let mut previous = baseline;
    for frame in 1..=4 {
        let current = baseline.translate(egui::vec2(frame as f32 * 0.25, 0.0));
        cumulative.compare(
            CASE,
            SCREEN,
            "1",
            "window",
            baseline,
            current,
            true,
            frame,
            "cumulative",
        );
        consecutive.compare(
            CASE,
            SCREEN,
            "1",
            "window",
            previous,
            current,
            true,
            frame,
            "consecutive",
        );
        previous = current;
    }
    assert!(consecutive.findings.is_empty());
    assert_eq!(cumulative.findings.len(), 2);
    assert_eq!(cumulative.findings[0].delta[0], 0.75);
}

fn finding(component: &str, frame: u64, delta: [f32; 4]) -> super::probe::Finding {
    super::probe::Finding {
        case: CASE.into(),
        screen: SCREEN.into(),
        rule: "1".into(),
        component: component.into(),
        delta,
        frame,
        operation: format!("operation {frame}"),
    }
}

fn exception(component: &'static str) -> super::known::Exception {
    super::known::Exception {
        case: CASE,
        screen: None,
        rule: "1",
        component,
        amount: "grows every frame",
        operation: "redraw",
        backlog: "§1.1249",
        reason: "Deliberate selftest fault",
    }
}

#[test]
fn dialog_stability_selftest_exception_ignores_amount_and_operation() {
    let report = Report {
        findings: (1..=60)
            .map(|frame| finding("window", frame, [0.0, 0.0, 0.0, frame as f32 * 3.0]))
            .collect(),
    };
    let known = [exception("window")];
    assert!(
        super::known::classify(&report, &[CASE], &known, &[])
            .findings
            .is_empty()
    );
    let allowed = [exception("window")];
    assert!(
        super::known::classify(&report, &[CASE], &[], &allowed)
            .findings
            .is_empty()
    );
    let mut different = finding("window", 1, [900.0; 4]);
    different.operation = "another operation".into();
    assert!(super::known::matches(&known[0], &different));
    different.component = "window child".into();
    assert!(!super::known::matches(&known[0], &different));
    different.component = "window".into();
    different.case = "another case".into();
    assert!(!super::known::matches(&known[0], &different));
    different.case = CASE.into();
    different.rule = "2".into();
    assert!(!super::known::matches(&known[0], &different));
}

#[test]
fn dialog_stability_selftest_exception_wildcard_screen_and_allowed_policy() {
    let mut wildcard = exception("*");
    let f = finding("checkbox", 7, [-10.0; 4]);
    assert!(super::known::matches(&wildcard, &f));
    wildcard.screen = Some("other screen");
    assert!(!super::known::matches(&wildcard, &f));
    wildcard.screen = Some(SCREEN);
    assert!(super::known::matches(&wildcard, &f));
    let report = Report { findings: vec![f] };
    assert!(
        super::known::classify(&report, &[CASE], &[wildcard], &[])
            .findings
            .is_empty()
    );
    let rejected = super::known::classify(&report, &[CASE], &[], &[exception("*")]);
    assert!(
        rejected
            .findings
            .iter()
            .any(|f| f.rule == "invalid exception")
    );
    assert!(rejected.findings.iter().any(|f| f.component == "checkbox"));
}

#[test]
fn dialog_stability_selftest_stale_known_and_allowed_fail() {
    let result = super::known::classify(
        &Report::default(),
        &[CASE],
        &[exception("window")],
        &[exception("footer")],
    );
    assert_eq!(result.findings.len(), 2);
    assert!(result.findings.iter().all(|f| f.rule == "stale exception"));
    let mut wrong_screen = exception("window");
    wrong_screen.screen = Some("other screen");
    let result = super::known::classify(
        &Report {
            findings: vec![finding("window", 1, [1.0; 4])],
        },
        &[CASE],
        &[wrong_screen],
        &[],
    );
    assert!(result.findings.iter().any(|f| f.rule == "stale exception"));
}

#[test]
fn dialog_stability_selftest_report_aggregates_first_peak_and_distinct_frames() {
    let mut report = Report {
        findings: vec![
            finding("window", 9, [1.0, -8.0, 2.0, 0.0]),
            finding("window", 3, [-4.0, 2.0, 1.0, 0.0]),
            finding("window", 9, [0.0; 4]),
        ],
    };
    let mut other = finding("window", 4, [30.0; 4]);
    other.screen = "other screen".into();
    report.findings.push(other);
    let summaries = report.summaries();
    assert_eq!(summaries.len(), 2);
    let summary = summaries.iter().find(|s| s.first.screen == SCREEN).unwrap();
    assert_eq!(summary.first.frame, 3);
    assert_eq!(summary.first.operation, "operation 3");
    assert_eq!(summary.peak, [-4.0, -8.0, 2.0, 0.0]);
    assert_eq!(summary.frames, 2);
    assert_eq!(report.findings.len(), 4);
}

#[test]
fn dialog_stability_selftest_report_limits_display_without_losing_failures() {
    let mut report = Report::default();
    for frame in 1..=60 {
        for index in 0..8 {
            report
                .findings
                .push(finding(&format!("part-{index}"), frame, [frame as f32; 4]));
        }
        report
            .findings
            .push(finding("window", frame, [frame as f32; 4]));
    }
    let table = report.table();
    assert_eq!(table.lines().count(), 9); // Header, divider, window, five parts, remainder.
    assert!(table.lines().nth(2).unwrap().contains("| window |"));
    assert!(table.contains("ほか 3 個"));
    assert!(!table.contains("part-7"));
    assert_eq!(report.findings.len(), 540);
    let known = [
        exception("window"),
        exception("part-0"),
        exception("part-1"),
        exception("part-2"),
        exception("part-3"),
        exception("part-4"),
    ];
    let unexpected = super::known::classify(&report, &[CASE], &known, &[]);
    assert_eq!(unexpected.findings.len(), 180);
    assert!(unexpected.findings.iter().any(|f| f.component == "part-7"));
}

#[test]
fn dialog_stability_selftest_choices_require_seen_and_activated_across_screens() {
    let choices = [
        Choice::click(accesskit::Role::CheckBox, "Expand"),
        Choice::combo("Mode", &["A", "B"]),
    ];
    let mut coverage = ChoiceCoverage::default();
    let mut report = Report::default();
    coverage.validate(CASE, &choices, &mut report);
    assert_eq!(report.findings.len(), 2);
    // A visible but disabled/no-op choice must still fail.
    coverage.seen.extend(choices.iter().map(Choice::name));
    let mut report = Report::default();
    coverage.validate(CASE, &choices, &mut report);
    assert_eq!(report.findings.len(), 2);
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.operation.contains("never activated"))
    );
    // Only the large screen contributed observations; the small one may be empty.
    coverage.pressed.extend(choices.iter().map(Choice::name));
    let mut report = Report::default();
    coverage.validate(CASE, &choices, &mut report);
    assert!(report.findings.is_empty());
}

#[test]
fn dialog_stability_selftest_not_shown_rejects_actual_visible_control() {
    let mut fixture = WindowFixture::new(Behavior::Stable);
    let baseline = fixture.baseline();
    let choices = [Choice::not_shown(
        accesskit::Role::CheckBox,
        "Expand",
        "Deliberate stale declaration",
    )];
    let mut coverage = ChoiceCoverage::default();
    let mut report = Report::default();
    coverage.validate(CASE, &choices, &mut report);
    assert!(report.findings.is_empty());
    coverage
        .seen
        .extend(baseline.widgets.iter().map(Widget::name));
    coverage.validate(CASE, &choices, &mut report);
    assert_eq!(report.findings.len(), 1);
    assert_eq!(report.findings[0].operation, "NotShown was visible");
    assert!(!fixture.expanded, "NotShown never authorizes a click");
    let mut report = Report::default();
    ChoiceCoverage::default().validate(
        CASE,
        &[Choice::not_shown(accesskit::Role::CheckBox, "Missing", "")],
        &mut report,
    );
    assert_eq!(report.findings[0].operation, "NotShown requires a reason");
}
