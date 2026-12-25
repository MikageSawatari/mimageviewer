//! Ignore initial sizing only until the animation-free baseline is reached once.
use super::*;

#[derive(Clone, Copy)]
struct Sample {
    frame: u64,
    time: f64,
    width: f32,
}
pub(super) struct Trace {
    base: f32,
    reached: bool,
    last: Option<Sample>,
    peak: Option<Sample>,
    first_change: Option<Sample>,
}
impl Trace {
    pub(super) fn new(base: f32) -> Self {
        Self {
            base,
            reached: false,
            last: None,
            peak: None,
            first_change: None,
        }
    }
    pub(super) fn observe(&mut self, frame: u64, time: f64, width: f32) {
        let sample = Sample { frame, time, width };
        self.last = Some(sample);
        self.reached |= (width - self.base).abs() <= settled_size::SETTLED_SIZE_EPSILON;
        if self.reached {
            if !width.is_finite()
                || self
                    .peak
                    .is_none_or(|p| (width - self.base).abs() > (p.width - self.base).abs())
            {
                self.peak = Some(sample);
            }
            if self.first_change.is_none()
                && (width - self.base).abs() > settled_size::SETTLED_SIZE_EPSILON
            {
                self.first_change = Some(sample);
            }
        }
    }
    pub(super) fn finish(
        &self,
        case: &Case,
        screen: Screen,
        start: usize,
        report: &mut probe::Report,
    ) {
        let Some(last) = self.last else {
            animated::result("opening", case.name, screen, start, None, None);
            return; // Caller reports a missing/unsettled window.
        };
        let peak = self.peak.unwrap_or(last);
        let change = peak.width - self.base;
        let failed = !change.is_finite() || change.abs() > settled_size::SETTLED_SIZE_EPSILON;
        let first = self
            .first_change
            .or_else(|| (!self.reached && failed).then_some(last));
        animated::result(
            "opening",
            case.name,
            screen,
            start,
            first.map(|s| (s.frame, s.time, s.width)),
            Some(last.width),
        );
        if failed {
            report.findings.push(probe::Finding {
                kind: probe::FindingKind::Compare,
                case: case.name.into(),
                screen: screen.label(),
                rule: "animated-opening".into(),
                component: format!("window width start={start}"),
                delta: [0.0, 0.0, change, 0.0],
                frame: peak.frame,
                operation: format!(
                    "open start={start} reached={} time={:.6} before={:.6} peak={:.6} final={:.6}",
                    self.reached, peak.time, self.base, peak.width, last.width
                ),
            });
        }
    }
}

#[test]
fn dialog_stability_selftest_opening_peak_final_verdict() {
    for mode in 0..3 {
        // transient, persistent, stable
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let id = egui::Id::unique("opening peak fixture");
        let screen = Screen {
            size: [1000.0, 800.0],
            scale: 20.0,
        };
        let mut clock = animated::Clock::new(0);
        let mut trace = None;
        let mut base = 0.0;
        let mut last = 0.0;
        let mut peak = 0.0_f32;
        for frame in 0..60 {
            let (dt, time) = clock.step();
            let mut input = screen.input(Vec::new());
            input.time = Some(time);
            input.input_clock = Some(time);
            input.predicted_dt = dt as f32;
            let grow = mode != 2 && frame >= 8 && (mode == 1 || frame < 15);
            let mut actual = None;
            let output = ctx.run_pass(input, |ctx| {
                actual = egui::Window::new("Opening fixture")
                    .id(id)
                    .fixed_pos(egui::pos2(30.0, 30.0))
                    .auto_sized()
                    .show(ctx, |ui| {
                        ui.allocate_space(egui::vec2(240.0 + if grow { 1.0 } else { 0.0 }, 80.0));
                    })
                    .map(|r| r.response.rect);
            });
            let snapshot = probe::Snapshot::capture(&ctx, &output, id);
            output.drop_without_applying_deltas();
            if frame < 5 {
                continue;
            }
            let actual = actual.unwrap();
            let width = snapshot.rect.unwrap().width();
            assert!((actual.width() - width).abs() <= 0.01);
            if frame == 5 {
                base = width;
                trace = Some(Trace::new(width));
            }
            if frame > 5 {
                trace.as_mut().unwrap().observe(frame, time, width);
                peak = peak.max(width);
            }
            last = width;
        }
        assert!((last - base - if mode == 1 { 1.0 } else { 0.0 }).abs() <= 0.1);
        assert!((peak - base - if mode == 2 { 0.0 } else { 1.0 }).abs() <= 0.1);
        let mut case = cases_a::cases().remove(0);
        case.name = "opening_peak_fixture";
        let mut measured = probe::Report::default();
        trace.unwrap().finish(&case, screen, 0, &mut measured);
        let verdict = known::classify_openings(&measured, &[(case.name, screen.label(), 0)]);
        assert_eq!(
            !verdict.findings.is_empty(),
            mode != 2,
            "{}",
            verdict.table()
        );
        assert_eq!(measured.findings.len(), usize::from(mode != 2));
    }
}
