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
        eprintln!(
            "animated-width case={} screen={} {detail}",
            case.name,
            screen.label()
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

const OPENING_SHARDS: usize = 96;
fn opening_shard(shard: usize) {
    let started = Instant::now();
    let mut registered = cases();
    registered.sort_by_key(|c| c.name);
    let mut report = probe::Report::default();
    for (_, case) in registered
        .iter()
        .enumerate()
        .filter(|(index, _)| index % OPENING_SHARDS == shard)
    {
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
        let screens = execution::width_screens(case.origin).unwrap_or_else(|| {
            vec![
                Screen {
                    size: [1600.0, 900.0],
                    scale: 1.0,
                },
                Screen {
                    size: [1093.0, 614.0],
                    scale: 1.5,
                },
            ]
        });
        for (index, screen) in screens.into_iter().enumerate() {
            if case.execution.is_some_and(|p| {
                p.screen
                    .map_or((screen.scale > 1.0) != p.small, |n| index != n)
            }) {
                continue;
            }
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
                response = egui::Window::new("Animated scroll fixture")
                    .id(id)
                    .fixed_pos(egui::pos2(30.0, 30.0))
                    .default_size(egui::vec2(200.0, 160.0))
                    .min_width(0.0)
                    .resizable(mode != 2)
                    .collapsible(false)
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

macro_rules! opening_tests { ($($name:ident => $shard:expr),* $(,)?) => { $(#[test] fn $name() { opening_shard($shard); })* }; }
opening_tests! {
    dialog_stability_animated_openings_00 => 0,
    dialog_stability_animated_openings_01 => 1,
    dialog_stability_animated_openings_02 => 2,
    dialog_stability_animated_openings_03 => 3,
    dialog_stability_animated_openings_04 => 4,
    dialog_stability_animated_openings_05 => 5,
    dialog_stability_animated_openings_06 => 6,
    dialog_stability_animated_openings_07 => 7,
    dialog_stability_animated_openings_08 => 8,
    dialog_stability_animated_openings_09 => 9,
    dialog_stability_animated_openings_10 => 10,
    dialog_stability_animated_openings_11 => 11,
    dialog_stability_animated_openings_12 => 12,
    dialog_stability_animated_openings_13 => 13,
    dialog_stability_animated_openings_14 => 14,
    dialog_stability_animated_openings_15 => 15,
    dialog_stability_animated_openings_16 => 16,
    dialog_stability_animated_openings_17 => 17,
    dialog_stability_animated_openings_18 => 18,
    dialog_stability_animated_openings_19 => 19,
    dialog_stability_animated_openings_20 => 20,
    dialog_stability_animated_openings_21 => 21,
    dialog_stability_animated_openings_22 => 22,
    dialog_stability_animated_openings_23 => 23,
    dialog_stability_animated_openings_24 => 24,
    dialog_stability_animated_openings_25 => 25,
    dialog_stability_animated_openings_26 => 26,
    dialog_stability_animated_openings_27 => 27,
    dialog_stability_animated_openings_28 => 28,
    dialog_stability_animated_openings_29 => 29,
    dialog_stability_animated_openings_30 => 30,
    dialog_stability_animated_openings_31 => 31,
    dialog_stability_animated_openings_32 => 32,
    dialog_stability_animated_openings_33 => 33,
    dialog_stability_animated_openings_34 => 34,
    dialog_stability_animated_openings_35 => 35,
    dialog_stability_animated_openings_36 => 36,
    dialog_stability_animated_openings_37 => 37,
    dialog_stability_animated_openings_38 => 38,
    dialog_stability_animated_openings_39 => 39,
    dialog_stability_animated_openings_40 => 40,
    dialog_stability_animated_openings_41 => 41,
    dialog_stability_animated_openings_42 => 42,
    dialog_stability_animated_openings_43 => 43,
    dialog_stability_animated_openings_44 => 44,
    dialog_stability_animated_openings_45 => 45,
    dialog_stability_animated_openings_46 => 46,
    dialog_stability_animated_openings_47 => 47,
    dialog_stability_animated_openings_48 => 48,
    dialog_stability_animated_openings_49 => 49,
    dialog_stability_animated_openings_50 => 50,
    dialog_stability_animated_openings_51 => 51,
    dialog_stability_animated_openings_52 => 52,
    dialog_stability_animated_openings_53 => 53,
    dialog_stability_animated_openings_54 => 54,
    dialog_stability_animated_openings_55 => 55,
    dialog_stability_animated_openings_56 => 56,
    dialog_stability_animated_openings_57 => 57,
    dialog_stability_animated_openings_58 => 58,
    dialog_stability_animated_openings_59 => 59,
    dialog_stability_animated_openings_60 => 60,
    dialog_stability_animated_openings_61 => 61,
    dialog_stability_animated_openings_62 => 62,
    dialog_stability_animated_openings_63 => 63,
    dialog_stability_animated_openings_64 => 64,
    dialog_stability_animated_openings_65 => 65,
    dialog_stability_animated_openings_66 => 66,
    dialog_stability_animated_openings_67 => 67,
    dialog_stability_animated_openings_68 => 68,
    dialog_stability_animated_openings_69 => 69,
    dialog_stability_animated_openings_70 => 70,
    dialog_stability_animated_openings_71 => 71,
    dialog_stability_animated_openings_72 => 72,
    dialog_stability_animated_openings_73 => 73,
    dialog_stability_animated_openings_74 => 74,
    dialog_stability_animated_openings_75 => 75,
    dialog_stability_animated_openings_76 => 76,
    dialog_stability_animated_openings_77 => 77,
    dialog_stability_animated_openings_78 => 78,
    dialog_stability_animated_openings_79 => 79,
    dialog_stability_animated_openings_80 => 80,
    dialog_stability_animated_openings_81 => 81,
    dialog_stability_animated_openings_82 => 82,
    dialog_stability_animated_openings_83 => 83,
    dialog_stability_animated_openings_84 => 84,
    dialog_stability_animated_openings_85 => 85,
    dialog_stability_animated_openings_86 => 86,
    dialog_stability_animated_openings_87 => 87,
    dialog_stability_animated_openings_88 => 88,
    dialog_stability_animated_openings_89 => 89,
    dialog_stability_animated_openings_90 => 90,
    dialog_stability_animated_openings_91 => 91,
    dialog_stability_animated_openings_92 => 92,
    dialog_stability_animated_openings_93 => 93,
    dialog_stability_animated_openings_94 => 94,
    dialog_stability_animated_openings_95 => 95,
}
