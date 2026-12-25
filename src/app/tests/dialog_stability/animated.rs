//! Animation-phase coverage, independent of the animation-free fixtures.
use super::*;

const INTERVALS: [f64; 6] = [0.003, 0.007, 0.011, 0.016, 0.023, 0.041];
pub(super) struct Clock {
    pub start: usize,
    next: usize,
    time: f64,
    fixed: bool,
    pub first_change: Option<(u64, f64, f32)>,
}
impl Clock {
    pub fn new(start: usize) -> Self {
        assert!(start < INTERVALS.len());
        Self {
            start,
            next: start,
            time: 0.0,
            fixed: false,
            first_change: None,
        }
    }
    pub fn fixed() -> Self {
        let mut clock = Self::new(0);
        clock.fixed = true;
        clock
    }
    pub fn step(&mut self) -> (f64, f64) {
        let dt = if self.fixed {
            1.0 / 60.0
        } else {
            self.next_dt()
        };
        self.time += dt;
        (dt, self.time)
    }
    pub fn separate_clicks(&mut self) {
        self.time += 30.0 / 60.0;
    }
    pub fn witness(&mut self, before: Option<egui::Rect>, after: Option<egui::Rect>, frame: u64) {
        if let (Some(a), Some(b)) = (before, after) {
            if self.first_change.is_none()
                && [
                    (b.left() - a.left()),
                    (b.right() - a.right()),
                    (b.width() - a.width()),
                ]
                .iter()
                .any(|d| d.abs() > settled_size::SETTLED_SIZE_EPSILON)
            {
                self.first_change = Some((frame, self.time, b.width()));
            }
        }
    }
    pub fn next_dt(&mut self) -> f64 {
        let dt = INTERVALS[self.next];
        self.next = (self.next + 1) % INTERVALS.len();
        dt
    }
}
impl Harness {
    pub(super) fn configure_display_defaults(&mut self, case: &Case) {
        if case.origin == "preferences_capture" {
            // This page never captures/saves; its reset button exposes the default path as hint text.
            self._display_output_dir_guard = Some(crate::capture::override_output_dir_for_test(
                display_path("captures"),
            ));
        }
    }
    pub(super) fn settle_animated_opening(&mut self, case: &Case, report: &mut probe::Report) {
        // Exempt no visible frames: tick audits width from first visibility through settling.
        let start = self.logical_time;
        let mut last = self.snapshot.rect.map(|r| r.size());
        let mut quiet = 1;
        for _ in 0..120 {
            self.tick(case, Vec::new(), report);
            let size = self.snapshot.rect.map(|r| r.size());
            quiet = if size.is_some() && size == last {
                quiet + 1
            } else {
                1
            };
            last = size;
            if quiet >= 5
                && self.logical_time - start
                    >= f64::from(egui::Style::default().animation_time) * 2.0
            {
                return;
            }
        }
        self.issue(
            case,
            report,
            "animated-opening",
            "opening did not settle in 120 frames",
        );
    }
    pub(super) fn enable_animated_clock(&mut self, start: usize) {
        assert_eq!(self.frame, 0);
        self.animated_clock = Some(Clock::new(start));
        self.ctx
            .all_styles_mut(|s| s.animation_time = egui::Style::default().animation_time);
        eprintln!(
            "animation-clock case-pending screen={} start={start}",
            self.screen.label()
        );
    }
}

pub(super) fn full_mode() -> bool {
    std::env::var("MIV_1249_ANIMATED_FULL").as_deref() == Ok("1")
}
pub(super) fn opening_starts() -> &'static [usize] {
    if full_mode() {
        &[0, 1, 2, 3, 4, 5]
    } else {
        &[0, 3]
    }
}
pub(super) fn result(
    scope: &str,
    case: &str,
    screen: Screen,
    start: usize,
    first: Option<(u64, f64, f32)>,
    width: Option<f32>,
) {
    let mode = if full_mode() { "full" } else { "normal" };
    if let Some((frame, time, w)) = first {
        eprintln!(
            "animated-result scope={scope} case={case} screen={} start={start} mode={mode} first_frame={frame} time={time:.6} width={w:.6} settled={width:?}",
            screen.label()
        );
    } else {
        eprintln!(
            "animated-result scope={scope} case={case} screen={} start={start} mode={mode} change=none settled={width:?} missing={}",
            screen.label(),
            width.is_none()
        );
    }
}
pub(super) fn starts(origin: &str, screen: Screen) -> &'static [usize] {
    if origin == "delete_confirm_many" {
        return &[6, 0, 3];
    }
    if execution::width_screens(origin).is_none() {
        return &[0];
    }
    if full_mode() {
        return &[0, 1, 2, 3, 4, 5];
    }
    if origin.ends_with("width_tabs") || origin.ends_with("width_fresh") {
        if screen.scale == 1.0 || screen.label() == "1093x614@1.5" {
            return &[0, 1, 2, 3, 4, 5];
        }
        return &[0, 2, 3];
    }
    &[0, 3]
}

pub(super) fn print_comparisons(report: &probe::Report) {
    let mut groups = std::collections::BTreeMap::new();
    for finding in report
        .findings
        .iter()
        .filter(|f| f.rule == "animated-width")
    {
        let key = (
            &finding.case,
            &finding.screen,
            &finding.component,
            finding.operation.split(" frame=").next().unwrap(),
        );
        let pair = groups.entry(key).or_insert((finding, finding));
        if finding
            .delta
            .iter()
            .map(|v| v.abs())
            .fold(0.0_f32, f32::max)
            > pair.1.delta.iter().map(|v| v.abs()).fold(0.0_f32, f32::max)
        {
            pair.1 = finding;
        }
    }
    for (_, (first, peak)) in groups {
        for (kind, f) in [("first", first), ("max", peak)] {
            eprintln!(
                "animated-width {kind} case={} screen={} {}",
                f.case, f.screen, f.operation
            );
        }
    }
}

fn opening_plan(registered: &[Case]) -> Vec<(usize, Screen)> {
    let mut seen = HashSet::new();
    let mut plan = Vec::new();
    for (index, case) in registered.iter().enumerate() {
        if execution::width_screens(case.origin).is_some() {
            continue;
        }
        for (small, screen) in [
            (
                false,
                Screen {
                    size: [1600.0, 900.0],
                    scale: 1.0,
                },
            ),
            (
                true,
                Screen {
                    size: [1093.0, 614.0],
                    scale: 1.5,
                },
            ),
        ] {
            if case.execution.is_some_and(|part| part.small != small) {
                continue;
            }
            if seen.insert((case.opening_group, screen.label())) {
                plan.push((index, screen));
            }
        }
    }
    plan
}

#[test]
fn dialog_stability_selftest_opening_plan_coverage() {
    let registered = cases();
    let plan = opening_plan(&registered);
    let mut keys = HashSet::new();
    for &(index, screen) in &plan {
        assert!(
            keys.insert((registered[index].opening_group, screen.label())),
            "duplicate opening"
        );
        assert!(execution::width_screens(registered[index].origin).is_none());
    }
    for case in &registered {
        if execution::width_screens(case.origin).is_some() {
            assert!(
                case.exercise.is_some() && case.execution.is_some(),
                "width opening owner: {}",
                case.name
            );
            continue;
        }
        assert!(!case.opening_group.is_empty(), "{}", case.name);
        for (small, label) in [(false, "1600x900@1"), (true, "1093x614@1.5")] {
            if case.execution.is_none_or(|p| p.small == small) {
                assert!(
                    keys.contains(&(case.opening_group, label.to_owned())),
                    "uncovered original opening: {} / {label}",
                    case.name
                );
                let owners = plan
                    .iter()
                    .filter(|(i, s)| {
                        registered[*i].opening_group == case.opening_group && s.label() == label
                    })
                    .count();
                assert_eq!(
                    owners, 1,
                    "exactly one compare/no-scrollbar decision: {} / {label}",
                    case.name
                );
            }
        }
    }

    let large = Screen {
        size: [1920.0, 1129.0],
        scale: 1.0,
    };
    let small = Screen {
        size: [1093.0, 614.0],
        scale: 1.5,
    };
    let fractional = Screen {
        size: [1280.0, 720.0],
        scale: 1.25,
    };
    assert_eq!(starts("operation_customize_width_tabs", large).len(), 6);
    assert_eq!(starts("operation_customize_width_fresh", small).len(), 6);
    assert_eq!(
        starts("operation_customize_width_tabs", fractional),
        if full_mode() {
            &[0, 1, 2, 3, 4, 5][..]
        } else {
            &[0, 2, 3][..]
        }
    );
}

pub(super) fn compare_frame(
    case: &Case,
    screen: Screen,
    start: usize,
    frame: u64,
    time: f64,
    before: &probe::Snapshot,
    after: &probe::Snapshot,
    operation: &str,
    report: &mut probe::Report,
) {
    let (Some(a), Some(b)) = (before.rect, after.rect) else {
        report.issue(
            case.name,
            &screen.label(),
            "animated-width",
            "window missing",
            frame,
            operation,
        );
        return;
    };
    for (edge, old, new) in [
        ("left", a.left(), b.left()),
        ("right", a.right(), b.right()),
        ("width", a.width(), b.width()),
    ] {
        if (new - old).abs() <= settled_size::SETTLED_SIZE_EPSILON {
            continue;
        }
        let mut nearby: Vec<_> = after
            .widgets
            .iter()
            .filter(|w| {
                !matches!(
                    w.role,
                    accesskit::Role::Window
                        | accesskit::Role::Dialog
                        | accesskit::Role::GenericContainer
                ) && !w.text.is_empty()
            })
            .collect();
        nearby.sort_by(|x, y| {
            (x.rect.right() - b.right())
                .abs()
                .total_cmp(&(y.rect.right() - b.right()).abs())
        });
        let parts = nearby
            .into_iter()
            .take(5)
            .map(|w| format!("{} [{:.4},{:.4}]", w.name(), w.rect.left(), w.rect.right()))
            .collect::<Vec<_>>()
            .join("; ");
        let detail = format!(
            "{operation} / start={start} frame={frame} time={time:.4} {edge} before={old:.4} after={new:.4} window=[{:.4},{:.4},{:.4}] -> [{:.4},{:.4},{:.4}] right-near=[{parts}]",
            a.left(),
            a.right(),
            a.width(),
            b.left(),
            b.right(),
            b.width()
        );

        report.findings.push(probe::Finding {
            kind: probe::FindingKind::Compare,
            case: case.name.into(),
            screen: screen.label(),
            rule: "animated-width".into(),
            component: format!("window {edge}"),
            delta: if edge == "width" {
                [0.0, 0.0, new - old, 0.0]
            } else {
                [new - old, 0.0, 0.0, 0.0]
            },
            frame,
            operation: detail,
        });
    }
}

fn open_width(
    case: &Case,
    screen: Screen,
    start: Option<usize>,
    report: &mut probe::Report,
    baseline: Option<f32>,
) -> Option<f32> {
    let mut h = Harness::new(screen);
    h.configure_display_defaults(case);
    if let Some(start) = start {
        h.enable_animated_clock(start);
    }
    (case.open)(&mut h.env, &h.ctx);
    // This pass audits opening width only; interaction/phase rules run in the normal suite.
    let mut opening = probe::Report::default();
    let mut ready_at = None;
    let mut last = None;
    let mut quiet = 0;
    let mut first_change = None;
    for _ in 0..120 {
        h.tick(case, Vec::new(), &mut opening);
        if let Some(rect) = h.snapshot.rect {
            if first_change.is_none()
                && baseline
                    .is_some_and(|a| (rect.width() - a).abs() > settled_size::SETTLED_SIZE_EPSILON)
            {
                first_change = Some((h.frame, h.logical_time, rect.width()));
            }
        }
        if !(case.ready)(&h.env) || !h.snapshot.marker(case.marker) {
            continue;
        }
        let Some(rect) = h.snapshot.rect else {
            continue;
        };
        let since = *ready_at.get_or_insert(h.logical_time);
        quiet = if last == Some(rect.size()) {
            quiet + 1
        } else {
            0
        };
        last = Some(rect.size());
        if quiet >= 5
            && h.logical_time - since >= f64::from(egui::Style::default().animation_time) * 2.0
        {
            if let Some(start) = start {
                result(
                    "opening",
                    case.name,
                    screen,
                    start,
                    first_change,
                    Some(rect.width()),
                );
            }
            return Some(rect.width());
        }
    }
    if let Some(start) = start {
        result("opening", case.name, screen, start, first_change, None);
    }
    report.issue(
        case.name,
        &screen.label(),
        "animated-opening",
        "opening did not settle",
        h.frame,
        &format!("start={start:?}"),
    );
    None
}

// Opening-only coverage deliberately excludes bars that appear after a phase/click.
// The operation-customization width sequences exercise those transitions.
pub(super) fn audit_opening(
    case: &Case,
    screen: Screen,
    baseline: &probe::Snapshot,
    report: &mut probe::Report,
) {
    let Some(base) = baseline.rect.map(|r| r.width()) else {
        report.issue(
            case.name,
            &screen.label(),
            "animated-opening",
            "baseline missing",
            0,
            "open",
        );
        return;
    };
    let has_bar = baseline
        .widgets
        .iter()
        .chain(&baseline.invisible)
        .any(|w| w.role == accesskit::Role::ScrollBar);
    let mut scopes = Vec::new();
    let mut measured = probe::Report::default();
    for &start in opening_starts() {
        scopes.push((case.name, screen.label(), start));
        if !has_bar && !full_mode() {
            eprintln!(
                "animated-result scope=opening case={} screen={} start={start} reason=no-scrollbar change=not-compared",
                case.name,
                screen.label()
            );
            continue;
        }
        if let Some(width) = open_width(case, screen, Some(start), &mut measured, Some(base)) {
            if (width - base).abs() > settled_size::SETTLED_SIZE_EPSILON || !width.is_finite() {
                measured.findings.push(probe::Finding {
                    kind: probe::FindingKind::Compare,
                    case: case.name.into(),
                    screen: screen.label(),
                    rule: "animated-opening".into(),
                    component: format!("window width start={start}"),
                    delta: [0.0, 0.0, width - base, 0.0],
                    frame: 0,
                    operation: format!("open start={start} before={base:.6} after={width:.6}"),
                });
            }
        }
    }
    report
        .findings
        .extend(known::classify_openings(&measured, &scopes).findings);
}

pub(super) fn owns_opening(registered: &[Case], case: &Case, screen: Screen) -> bool {
    opening_plan(registered)
        .iter()
        .any(|(i, s)| registered[*i].name == case.name && s.label() == screen.label())
}

#[test]
fn dialog_stability_selftest_animated_scrollbar_width() {
    // Inject the rounded-content overhang only while a real scrollbar animates.
    for mode in [0, 1, 2] {
        // sticky, already visible, transient
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let screen = Screen {
            size: [1000.0, 800.0],
            scale: 20.0,
        };
        let id = egui::Id::unique("animated scrollbar fixture");
        let mut clock = Clock::new(0);
        let mut first = None;
        let mut last = None;
        let mut witnessed = false;
        let mut report = probe::Report::default();
        let case = cases_a::cases().remove(0);
        for frame in 0..65 {
            let (dt, time) = clock.step();
            let mut input = screen.input(Vec::new());
            input.time = Some(time);
            input.input_clock = Some(time);
            input.predicted_dt = dt as f32;
            let active = mode == 1 || frame >= 20;
            let mut response = None;
            let mut overhang = false;
            let output = ctx.run_pass(input, |ctx| {
                let factor = ctx.animate_bool_responsive(id.with("bar timing"), active);
                overhang = factor > 0.0 && factor < 1.0;
                let mut window = egui::Window::new("Animated scroll fixture")
                    .id(id)
                    .fixed_pos(egui::pos2(30.0, 30.0))
                    .default_size(egui::vec2(200.0, 160.0))
                    .min_width(0.0)
                    .resizable(mode != 2)
                    .collapsible(false);
                if mode == 2 {
                    window = window.auto_sized();
                }
                response = window
                    .show(ctx, |ui| {
                        // Resize retains this minimum after the fractional phase ends.
                        let requested: f32 = 300.0 + if overhang { 0.47 } else { 0.0 };
                        let width = if mode == 2 {
                            requested
                        } else {
                            requested.max(ui.available_width())
                        };
                        ui.allocate_exact_size(egui::vec2(width, 1.0), egui::Sense::hover());
                        egui::ScrollArea::vertical()
                            .id_salt("real animated bar")
                            .max_width(240.0)
                            .max_height(80.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.allocate_exact_size(
                                    egui::vec2(100.0, if active { 400.0 } else { 40.0 }),
                                    egui::Sense::hover(),
                                );
                            });
                    })
                    .map(|r| r.response.rect);
            });
            let snapshot = probe::Snapshot::capture(&ctx, &output, id);
            output.drop_without_applying_deltas();
            let actual = response.unwrap();
            let measured = snapshot.rect.expect("fixture window must be measured");
            assert!((actual.width() - measured.width()).abs() <= 0.01);
            if frame == 19 {
                first = Some(snapshot.clone());
            }
            if frame >= 20 {
                compare_frame(
                    &case,
                    screen,
                    0,
                    frame,
                    time,
                    first.as_ref().unwrap(),
                    &snapshot,
                    "toggle scroll content",
                    &mut report,
                );
                witnessed |= overhang
                    && actual.width() - first.as_ref().unwrap().rect.unwrap().width() > 0.1;
            }
            last = Some(actual);
        }
        let before = first.unwrap().rect.unwrap();
        let after = last.unwrap();
        if mode == 1 {
            assert!(!witnessed);
            assert!((after.width() - before.width()).abs() <= 0.1);
            assert!(report.findings.is_empty(), "{}", report.table());
        } else {
            assert!(
                witnessed,
                "the actual window must grow during the fractional phase"
            );
            if mode == 0 {
                assert!((after.width() - before.width() - 0.47).abs() <= 0.1);
            } else {
                assert!((after.width() - before.width()).abs() <= 0.1);
            }
            assert!(!report.findings.is_empty(), "{}", report.table());
        }
    }
}

#[test]
fn dialog_stability_selftest_animated_clock_offsets() {
    for start in 0..6 {
        let mut clock = Clock::new(start);
        let mut now = 0.0;
        for index in 0..18 {
            let dt = clock.next_dt();
            assert_eq!(dt, INTERVALS[(start + index) % 6]);
            let next = now + dt;
            assert!(next > now);
            now = next;
        }
    }
}

#[test]
fn dialog_stability_selftest_animated_opening_marks() {
    let e = known::KNOWN
        .iter()
        .find(|e| {
            e.case == "agent_integration"
                && e.rule == "animated-opening"
                && e.screen == Some("1600x900@1")
                && e.component == "window width start=0"
        })
        .unwrap();
    let witness = probe::Finding {
        kind: probe::FindingKind::Compare,
        case: e.case.into(),
        screen: e.screen.unwrap().into(),
        rule: e.rule.into(),
        component: e.component.into(),
        delta: [0.0, 0.0, e.limit.size, 0.0],
        frame: 1,
        operation: "open".into(),
    };
    let scopes = [(e.case, e.screen.unwrap().to_owned(), 0)];
    let mut report = probe::Report::default();
    report.findings.push(witness.clone());
    assert!(
        known::classify_openings(&report, &scopes)
            .findings
            .is_empty()
    );
    let mut boundary = witness.clone();
    boundary.delta[2] += settled_size::SETTLED_SIZE_EPSILON;
    assert!(known::matches(e, &boundary));
    for bad in 0..6 {
        let mut f = witness.clone();
        match bad {
            0 => f.delta[2] = e.limit.size + 0.101,
            1 => f.delta[2] = -e.limit.size,
            2 => f.component = "window width start=3".into(),
            3 => f.screen = "1093x614@1.5".into(),
            4 => f.rule = "3".into(),
            _ => f.case = "other".into(),
        }
        assert!(!known::matches(e, &f), "{bad}");
    }
    let stale = known::classify_openings(&probe::Report::default(), &scopes);
    assert!(stale.findings.iter().any(|f| f.rule == "stale exception"));
    // A shard that owns no matching opening cannot report this mark as stale.
    assert!(
        known::classify_openings(&probe::Report::default(), &[])
            .findings
            .is_empty()
    );
}

#[test]
fn dialog_stability_selftest_clock_repeatability() {
    for start in 0..6 {
        let stream = || {
            let mut clock = Clock::new(start);
            (0..120).map(|_| clock.step()).collect::<Vec<_>>()
        };
        assert_eq!(stream(), stream());
        assert_eq!(stream(), stream());
    }
}
