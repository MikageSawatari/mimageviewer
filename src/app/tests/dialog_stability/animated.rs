//! Animation-phase coverage, independent of the animation-free fixtures.
use super::*;

const INTERVALS: [f64; 6] = [0.003, 0.007, 0.011, 0.016, 0.023, 0.041];
pub(super) struct Clock {
    pub start: usize,
    next: usize,
}
impl Clock {
    pub fn new(start: usize) -> Self {
        assert!(start < INTERVALS.len());
        Self { start, next: start }
    }
    pub fn next_dt(&mut self) -> f64 {
        let dt = INTERVALS[self.next];
        self.next = (self.next + 1) % INTERVALS.len();
        dt
    }
}
impl Harness {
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

pub(super) fn starts(origin: &str) -> &'static [usize] {
    if origin.ends_with("width_tabs") || origin.ends_with("width_fresh") {
        &[0, 1, 2, 3, 4, 5]
    } else if execution::width_screens(origin).is_some() {
        &[0, 3]
    } else {
        &[0]
    }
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
            }
        }
    }
    assert_eq!(starts("operation_customize_width_tabs").len(), 6);
    assert_eq!(starts("operation_customize_width_fresh").len(), 6);
    for kind in ["commands", "candidates", "narrow"] {
        assert_eq!(
            starts(&format!("operation_customize_width_{kind}")),
            &[0, 3]
        );
    }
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
) -> Option<f32> {
    let mut h = Harness::new(screen);
    if let Some(start) = start {
        h.enable_animated_clock(start);
    }
    (case.open)(&mut h.env, &h.ctx);
    // This pass audits opening width only; interaction/phase rules run in the normal suite.
    let mut opening = probe::Report::default();
    let mut ready_at = None;
    let mut last = None;
    let mut quiet = 0;
    for _ in 0..120 {
        h.tick(case, Vec::new(), &mut opening);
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
            return Some(rect.width());
        }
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

pub(super) const OPENING_SHARDS: usize = 64;
pub(super) fn opening_shard(shard: usize) {
    let started = Instant::now();
    let mut registered = cases();
    registered.sort_by_key(|c| c.name);
    let plan = opening_plan(&registered);
    let total: usize = registered
        .iter()
        .map(|c| if c.execution.is_some() { 1 } else { 2 })
        .sum();
    eprintln!(
        "animated-opening-plan registered={} run={} omitted={} shards={OPENING_SHARDS}",
        total,
        plan.len(),
        total - plan.len()
    );
    let mut report = probe::Report::default();
    for (_, &(case_index, screen)) in plan
        .iter()
        .enumerate()
        .filter(|(index, _)| index % OPENING_SHARDS == shard)
    {
        let case = &registered[case_index];
        let case = match checked_case(case) {
            Ok(case) => case,
            Err(error) => {
                report.issue(
                    case.name,
                    "declaration",
                    "animated-opening",
                    "invalid case",
                    0,
                    &error,
                );
                continue;
            }
        };
        {
            let base = open_width(case, screen, None, &mut report);
            for start in [0, 3] {
                let animated = open_width(case, screen, Some(start), &mut report);
                if let (Some(a), Some(b)) = (base, animated) {
                    eprintln!(
                        "animated-opening case={} screen={} start={start} baseline={a:.4} animated={b:.4}",
                        case.name,
                        screen.label()
                    );
                    if !a.is_finite()
                        || !b.is_finite()
                        || (b - a).abs() > settled_size::SETTLED_SIZE_EPSILON
                    {
                        report.issue(
                            case.name,
                            &screen.label(),
                            "animated-opening",
                            "settled width differs",
                            0,
                            &format!("start={start} before={a:.4} after={b:.4}"),
                        );
                    }
                }
            }
        }
    }
    eprintln!(
        "animated-opening-shard shard={shard} seconds={:.4}",
        started.elapsed().as_secs_f64()
    );
    assert!(report.findings.is_empty(), "{}", report.table());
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
        let mut time = 0.0;
        let mut first = None;
        let mut last = None;
        let mut witnessed = false;
        let mut report = probe::Report::default();
        let case = cases_a::cases().remove(0);
        for frame in 0..65 {
            let dt = clock.next_dt();
            time += dt;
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
