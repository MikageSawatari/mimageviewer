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

/// Independent of area memory, last-pass widgets, and AccessKit used by the probe.
#[derive(Clone, Copy, Debug)]
struct Geometry {
    window: egui::Rect,
    checkbox: Option<egui::Rect>,
    footer: egui::Rect,
}

struct Observation {
    snapshot: Snapshot,
    geometry: Geometry,
    frame: u64,
}

impl Geometry {
    fn widget(self, text: &str) -> egui::Rect {
        match text {
            "Expand" => self.checkbox.expect("checkbox response must exist"),
            "Footer" => self.footer,
            _ => panic!("no independent response for {text}"),
        }
    }
}

struct WindowFixture {
    ctx: egui::Context,
    behavior: Behavior,
    height: f32,
    expanded: bool,
    frame: u64,
    geometry: Option<Geometry>,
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
            geometry: None,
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
        let mut geometry = None;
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
                _ => window.default_pos(egui::pos2(60.0, 40.0)).auto_sized(),
            };
            let response = window
                .show(ctx, |ui| {
                    ui.set_min_width(240.0);
                    ui.label("Ready");
                    let checkbox =
                        if matches!(behavior, Behavior::CenteredChoice | Behavior::Stable) {
                            Some(ui.checkbox(expanded, "Expand").rect)
                        } else {
                            None
                        };
                    if matches!(behavior, Behavior::RedrawGrowth | Behavior::PointerGrowth) {
                        // Resize::end uses the allocated content size on nonresizable axes,
                        // not Window::fixed_size. Allocate the fault's actual growing body.
                        ui.allocate_exact_size(egui::vec2(240.0, *height), egui::Sense::hover());
                    }
                    if matches!(behavior, Behavior::Stable) {
                        // Change content in a reserved line, without changing layout.
                        ui.label(if *expanded { "Expanded" } else { "Waiting" });
                    } else if *expanded {
                        ui.add_space(90.0);
                        ui.label("Expanded");
                    }
                    (checkbox, ui.button("Footer").rect)
                })
                .expect("selftest window must be shown");
            let (checkbox, footer) = response.inner.expect("selftest window is not collapsed");
            geometry = Some(Geometry {
                window: response.response.rect,
                checkbox,
                footer,
            });
        });
        self.geometry = geometry;
        let snapshot = Snapshot::capture(&self.ctx, &output, egui::Id::unique(AREA));
        output.drop_without_applying_deltas();
        snapshot
    }

    fn geometry(&self) -> Geometry {
        self.geometry
            .expect("a frame must expose response rectangles")
    }

    fn observe(&mut self, events: Vec<egui::Event>) -> Observation {
        Observation {
            snapshot: self.tick(events),
            geometry: self.geometry(),
            frame: self.frame,
        }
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

fn delta(before: egui::Rect, after: egui::Rect) -> [f32; 4] {
    [
        after.left() - before.left(),
        after.top() - before.top(),
        after.width() - before.width(),
        after.height() - before.height(),
    ]
}

fn assert_delta(actual: [f32; 4], expected: [f32; 4], component: &str) {
    for (actual, expected) in actual.into_iter().zip(expected) {
        assert!(
            actual.is_finite() && expected.is_finite() && (actual - expected).abs() <= 0.5,
            "{component}: actual {actual}, expected {expected} (response oracle)"
        );
    }
}

fn assert_probe_delta(baseline: &Snapshot, current: &Snapshot, before: Geometry, after: Geometry) {
    assert_delta(
        delta(baseline.rect.unwrap(), current.rect.unwrap()),
        delta(before.window, after.window),
        "probe window delta",
    );
    for text in ["Expand", "Footer"] {
        if text == "Expand" && before.checkbox.is_none() {
            continue;
        }
        assert_delta(
            delta(widget(baseline, text).rect, widget(current, text).rect),
            delta(before.widget(text), after.widget(text)),
            text,
        );
    }
}

fn assert_unchanged(before: Geometry, after: Geometry) {
    assert_delta(
        delta(before.window, after.window),
        [0.0; 4],
        "stable window",
    );
    assert_delta(
        delta(before.footer, after.footer),
        [0.0; 4],
        "stable footer",
    );
    if let Some(checkbox) = before.checkbox {
        assert_delta(
            delta(checkbox, after.checkbox.unwrap()),
            [0.0; 4],
            "stable checkbox",
        );
    }
}

fn assert_report_deltas(
    findings: &[super::probe::Finding],
    baseline: &Snapshot,
    before: Geometry,
    after: Geometry,
) {
    for finding in findings {
        if finding.component == "window" {
            assert_delta(
                finding.delta,
                delta(before.window, after.window),
                "reported window",
            );
        }
        for text in ["Expand", "Footer"] {
            if text == "Expand" && before.checkbox.is_none() {
                continue;
            }
            if finding.component == widget(baseline, text).name() {
                assert_delta(
                    finding.delta,
                    delta(before.widget(text), after.widget(text)),
                    text,
                );
            }
        }
    }
}

fn stable(
    report: &mut Report,
    baseline: &Snapshot,
    before: Geometry,
    current: &Observation,
    rule: &str,
) {
    assert_probe_delta(baseline, &current.snapshot, before, current.geometry);
    let start = report.findings.len();
    report.stable(
        CASE,
        SCREEN,
        rule,
        baseline,
        &current.snapshot,
        current.frame,
        "selftest frame",
    );
    assert_report_deltas(
        &report.findings[start..],
        baseline,
        before,
        current.geometry,
    );
}

fn position(
    report: &mut Report,
    baseline: &Snapshot,
    before: Geometry,
    current: &Observation,
    text: &str,
    rule: &str,
) {
    assert_probe_delta(baseline, &current.snapshot, before, current.geometry);
    let tracked = widget(baseline, text);
    let now = current
        .snapshot
        .find(&tracked)
        .expect("tracked selftest widget must remain visible");
    let start = report.findings.len();
    report.compare(
        CASE,
        SCREEN,
        rule,
        &tracked.name(),
        tracked.rect,
        now.rect,
        true,
        current.frame,
        "selftest transition",
    );
    assert_report_deltas(
        &report.findings[start..],
        baseline,
        before,
        current.geometry,
    );
}

fn assert_growth(before: Geometry, after: Geometry, growth: f32) {
    assert_delta(
        delta(before.window, after.window),
        [0.0, 0.0, 0.0, growth],
        "allocated growth window",
    );
    assert_delta(
        delta(before.footer, after.footer),
        [0.0, growth, 0.0, 0.0],
        "allocated growth footer",
    );
}

#[test]
fn dialog_stability_selftest_redraw_growth_is_detected_against_fixed_baseline() {
    let mut fixture = WindowFixture::new(Behavior::RedrawGrowth);
    let baseline = fixture.baseline();
    let before = fixture.geometry();
    let frames: Vec<_> = (0..60).map(|_| fixture.observe(Vec::new())).collect();
    // Establish the fault with actual response geometry before trusting the probe.
    for (index, current) in frames.iter().enumerate() {
        assert_growth(before, current.geometry, (index + 1) as f32 * 0.25);
    }
    assert!(frames.last().unwrap().geometry.window.height() > before.window.height() + 14.0);
    let mut report = Report::default();
    for current in &frames {
        stable(&mut report, &baseline, before, current, "1");
    }
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "1" && f.component == "window"),
        "{}",
        report.table()
    );
    // Known opening growth can be quiet for five frames and then resume in
    // the four settling frames. Keep the last quiet snapshot as rule1 baseline.
    let mut stopped = WindowFixture::new(Behavior::PointerGrowth);
    let first = stopped.baseline();
    let mut growth = super::growth::Growth::new(first.rect.unwrap(), 20.0);
    stopped.height += 20.0;
    let mut settled = first;
    for _ in 0..8 {
        settled = stopped.tick(Vec::new());
        growth.observe(settled.rect.unwrap());
    }
    assert!(growth.valid());
    let mut resumed = Report::default();
    for frame in 0..4 {
        if frame == 3 {
            stopped.height += 20.0;
        }
        let current = stopped.tick(Vec::new());
        resumed.stable(
            CASE,
            SCREEN,
            "1",
            &settled,
            &current,
            stopped.frame,
            "after opening growth",
        );
    }
    assert!(
        resumed.findings.iter().any(|f| f.rule == "1"
            && f.component == "window"
            && f.delta[3] > super::probe::EPSILON)
    );
}

#[test]
fn dialog_stability_selftest_pointer_growth_is_detected() {
    let mut fixture = WindowFixture::new(Behavior::PointerGrowth);
    let baseline = fixture.baseline();
    let before = fixture.geometry();
    let mut report = Report::default();
    for _ in 0..60 {
        let current = fixture.observe(Vec::new());
        assert_unchanged(before, current.geometry);
        stable(&mut report, &baseline, before, &current, "1");
    }
    assert!(
        report.findings.is_empty(),
        "pointer fault must be idle until input: {}",
        report.table()
    );
    let mut frames = Vec::new();
    for x in 0..7 {
        let point = before.window.center() + egui::vec2(x as f32, 0.0);
        for _ in 0..2 {
            frames.push(fixture.observe(vec![egui::Event::PointerMoved(point)]));
        }
    }
    for (index, current) in frames.iter().enumerate() {
        assert_growth(before, current.geometry, (index + 1) as f32 * 4.0);
    }
    assert!(frames.last().unwrap().geometry.window.height() > before.window.height() + 55.0);
    for current in &frames {
        stable(&mut report, &baseline, before, current, "2");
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
    let before = fixture.geometry();
    let checkbox = widget(&baseline, "Expand");
    assert!(checkbox.selection && checkbox.enabled && checkbox.clickable);
    let pos = before.checkbox.unwrap().center();
    assert_eq!(fixture.ctx.layer_id_at(pos), Some(checkbox.layer));
    let mut frames = Vec::new();
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![super::pointer(pos, true)],
        vec![super::pointer(pos, false)],
    ] {
        frames.push(fixture.observe(events));
    }
    assert!(
        fixture.expanded,
        "pointer press/release must actually toggle the checkbox"
    );
    let settled_start = frames.len();
    for _ in 0..=12 {
        frames.push(fixture.observe(Vec::new()));
    }
    let after = frames.last().unwrap().geometry;
    let growth = after.window.height() - before.window.height();
    assert!(
        growth > 90.0,
        "expanded content must actually increase window height"
    );
    assert_delta(
        delta(before.window, after.window),
        [0.0, -growth / 2.0, 0.0, growth],
        "centered window",
    );
    assert_delta(
        delta(before.checkbox.unwrap(), after.checkbox.unwrap()),
        [0.0, -growth / 2.0, 0.0, 0.0],
        "centered checkbox",
    );
    assert_delta(
        delta(before.footer, after.footer),
        [0.0, growth / 2.0, 0.0, 0.0],
        "centered footer",
    );
    let mut report = Report::default();
    let mut saw_marker = false;
    for (index, current) in frames.iter().enumerate() {
        if index >= settled_start {
            saw_marker |= current.snapshot.marker("Expanded");
            assert_ne!(
                widget(&current.snapshot, "Expand").state,
                checkbox.state,
                "AccessKit must confirm the changed selection"
            );
        }
        position(&mut report, &baseline, before, current, "Expand", "3");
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
    let before = fixture.geometry();
    fixture.expanded = true;
    let frames: Vec<_> = (0..=12).map(|_| fixture.observe(Vec::new())).collect();
    let after = frames.last().unwrap().geometry;
    let growth = after.window.height() - before.window.height();
    assert!(growth > 90.0, "phase change must allocate taller content");
    assert_growth(before, after, growth);
    let mut report = Report::default();
    let mut saw_marker = false;
    for current in &frames {
        saw_marker |= current.snapshot.marker("Expanded");
        position(&mut report, &baseline, before, current, "Footer", "4");
        report.compare(
            CASE,
            SCREEN,
            "4",
            "window",
            baseline.rect.unwrap(),
            current.snapshot.rect.unwrap(),
            true,
            current.frame,
            "Waiting -> Expanded",
        );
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
    let before = fixture.geometry();
    let mut report = Report::default();
    for _ in 0..60 {
        let current = fixture.observe(Vec::new());
        assert_unchanged(before, current.geometry);
        stable(&mut report, &baseline, before, &current, "1");
    }
    let rect = before.window;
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
            let current = fixture.observe(vec![egui::Event::PointerMoved(point)]);
            assert_unchanged(before, current.geometry);
            stable(&mut report, &baseline, before, &current, "2");
        }
    }
    assert!(report.findings.is_empty(), "{}", report.table());
}

#[test]
fn dialog_stability_selftest_stable_choice_and_state_transition_pass() {
    let mut fixture = WindowFixture::new(Behavior::Stable);
    let baseline = fixture.baseline();
    let before = fixture.geometry();
    let checkbox = widget(&baseline, "Expand");
    let pos = before.checkbox.unwrap().center();
    assert_eq!(fixture.ctx.layer_id_at(pos), Some(checkbox.layer));
    let mut report = Report::default();
    for events in [
        vec![egui::Event::PointerMoved(pos)],
        vec![super::pointer(pos, true)],
        vec![super::pointer(pos, false)],
    ] {
        let current = fixture.observe(events);
        assert_unchanged(before, current.geometry);
        position(&mut report, &baseline, before, &current, "Expand", "3");
    }
    assert!(fixture.expanded);
    let mut before_phase = fixture.observe(Vec::new());
    assert_unchanged(before, before_phase.geometry);
    assert!(before_phase.snapshot.marker("Expanded"));
    for _ in 0..12 {
        before_phase = fixture.observe(Vec::new());
        assert_unchanged(before, before_phase.geometry);
        position(&mut report, &baseline, before, &before_phase, "Expand", "3");
    }
    fixture.expanded = false;
    for _ in 0..=12 {
        let current = fixture.observe(Vec::new());
        assert_unchanged(before_phase.geometry, current.geometry);
        position(
            &mut report,
            &before_phase.snapshot,
            before_phase.geometry,
            &current,
            "Footer",
            "4",
        );
        assert!(current.snapshot.marker("Waiting"));
        report.compare(
            CASE,
            SCREEN,
            "4",
            "window",
            before_phase.snapshot.rect.unwrap(),
            current.snapshot.rect.unwrap(),
            true,
            current.frame,
            "Expanded -> Waiting",
        );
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
        assert_delta(
            delta(baseline, current),
            [frame as f32 * 0.25, 0.0, 0.0, 0.0],
            "synthetic translation",
        );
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
        kind: super::probe::FindingKind::Compare,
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
        kind: super::probe::FindingKind::Compare,
        case: CASE,
        screen: None,
        rule: "1",
        component,
        limit: super::known::Limit {
            position: 180.0,
            size: 180.0,
        },
        amount: "grows every frame",
        operation: "redraw",
        backlog: "§1.1249",
        reason: "Deliberate selftest fault",
        opening_growth: None,
    }
}

#[test]
fn dialog_stability_selftest_known_limit_exact() {
    let mut known = exception("window");
    known.limit = super::known::Limit {
        position: 14.0,
        size: 14.0,
    };
    let report = Report {
        findings: vec![finding("window", 1, [14.5, -14.5, 14.5, -14.5])],
    };
    assert!(
        super::known::classify(&report, &[CASE], &[known], &[])
            .findings
            .is_empty()
    );
}

#[test]
fn dialog_stability_selftest_known_limit_exceeded() {
    let mut known = exception("window");
    known.limit = super::known::Limit {
        position: 14.0,
        size: 14.0,
    };
    let report = Report {
        findings: vec![finding("window", 1, [0.0, -14.5001, 0.0, 0.0])],
    };
    assert_eq!(
        super::known::classify(&report, &[CASE], &[known], &[])
            .findings
            .len(),
        1
    );
}

#[test]
fn dialog_stability_selftest_known_zero_limit_moves() {
    let mut known = exception("hidden");
    known.limit = super::known::Limit {
        position: 0.0,
        size: 0.0,
    };
    let report = Report {
        findings: vec![finding("hidden", 1, [0.0, 0.0, 1.0, 0.0])],
    };
    assert_eq!(
        super::known::classify(&report, &[CASE], &[known], &[])
            .findings
            .len(),
        1
    );
    // A newly hidden control cannot witness a geometric KNOWN, even at delta0.
    let mut geometric = exception("control");
    let mut report = Report::default();
    report.issue(
        CASE,
        SCREEN,
        "1",
        "control",
        2,
        "pressed control became hidden",
    );
    let unexpected = super::known::classify(&report, &[CASE], &[geometric], &[]);
    assert!(
        unexpected
            .findings
            .iter()
            .any(|f| f.operation == "pressed control became hidden")
    );
    assert!(
        unexpected
            .findings
            .iter()
            .any(|f| f.rule == "stale exception")
    );
    geometric = exception("control");
    geometric.kind = super::probe::FindingKind::Issue;
    geometric.limit = super::known::Limit {
        position: 0.0,
        size: 0.0,
    };
    assert!(
        super::known::classify(&report, &[CASE], &[geometric], &[])
            .findings
            .is_empty()
    );
    let mut issue_only = exception("control");
    issue_only.kind = super::probe::FindingKind::Issue;
    let compare = Report {
        findings: vec![finding("control", 3, [1.0; 4])],
    };
    let unexpected = super::known::classify(&compare, &[CASE], &[issue_only], &[]);
    assert!(
        unexpected
            .findings
            .iter()
            .any(|f| f.kind == super::probe::FindingKind::Compare)
    );
    assert!(
        unexpected
            .findings
            .iter()
            .any(|f| f.rule == "stale exception")
    );
    let mut mixed = report;
    mixed.findings.extend(compare.findings);
    assert_eq!(
        mixed.summaries().len(),
        2,
        "Issue and Compare must not share an aggregate identity"
    );
}

#[test]
fn dialog_stability_selftest_known_position_size_independent() {
    let mut known = exception("window");
    known.limit = super::known::Limit {
        position: 5.0,
        size: 52.0,
    };
    assert!(super::known::matches(
        &known,
        &finding("window", 1, [5.5, -5.5, 52.5, -52.5])
    ));
    assert!(!super::known::matches(
        &known,
        &finding("window", 1, [6.0, 0.0, 0.0, 0.0])
    ));
    assert!(!super::known::matches(
        &known,
        &finding("window", 1, [0.0, 0.0, 53.0, 0.0])
    ));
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
    let mut different = finding("window", 1, [14.0; 4]);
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
    // Large-screen success does not supply observations or samples to small.
    coverage.pressed.extend(choices.iter().map(Choice::name));
    coverage.samples.extend([
        (choices[1].name(), "A".to_owned()),
        (choices[1].name(), "B".to_owned()),
    ]);
    let mut report = Report::default();
    coverage.validate_on_screen(CASE, "large", &choices, &mut report);
    assert!(report.findings.is_empty());
    let small = ChoiceCoverage::default();
    let mut report = Report::default();
    small.validate_on_screen(CASE, "small", &choices, &mut report);
    assert!(!report.findings.is_empty());
    assert!(report.findings.iter().all(|f| f.screen == "small"));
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

#[test]
fn dialog_stability_selftest_declaration_failure_is_local() {
    let mut neighbors = super::cases_a::cases();
    neighbors[0].declaration_errors.extend([
        "deliberate first error".into(),
        "deliberate second error".into(),
    ]);
    let mut fixture = WindowFixture::new(Behavior::Stable);
    let mut results = Vec::new();
    for case in &neighbors[..2] {
        results.push(checked_case(case).map(|_| {
            fixture.tick(Vec::new());
        }));
    }
    let error = results[0].as_ref().unwrap_err();
    assert!(error.contains("first error") && error.contains("second error"));
    assert!(results[1].is_ok());
    assert_eq!(fixture.frame, 1, "only the valid neighbor draws a frame");
}
