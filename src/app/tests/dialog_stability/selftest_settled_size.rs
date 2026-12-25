//! Actual Window responses independently witness every injected size change.
use super::*;
struct Fixture {
    ctx: egui::Context,
    frame: u64,
    offset: egui::Vec2,
    step: egui::Vec2,
    pulse: bool,
    button: egui::Rect,
    time: f64,
    delayed: bool,
    due: Option<f64>,
    phase: bool,
    allow: Option<&'static str>,
}
impl Fixture {
    fn new(step: egui::Vec2, pulse: bool) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        Self {
            ctx,
            frame: 0,
            offset: egui::Vec2::ZERO,
            step,
            pulse,
            button: egui::Rect::NOTHING,
            time: 0.0,
            delayed: false,
            due: None,
            phase: false,
            allow: None,
        }
    }
    fn tick(&mut self, events: Vec<egui::Event>) -> (probe::Snapshot, egui::Rect) {
        self.tick_dt(events, 1.0 / 60.0)
    }
    fn tick_dt(&mut self, events: Vec<egui::Event>, dt: f64) -> (probe::Snapshot, egui::Rect) {
        self.frame += 1;
        self.time += dt;
        let mut raw = Screen {
            size: [1000.0, 800.0],
            scale: 20.0,
        }
        .input(events);
        raw.time = Some(self.time);
        raw.input_clock = Some(self.time);
        let id = egui::Id::unique("settled size fixture");
        let mut response = None;
        let ctx = self.ctx.clone();
        let output = ctx.run_pass(raw, |ctx| {
            response = egui::Window::new("Size")
                .id(id)
                .fixed_pos(egui::pos2(30.0, 30.0))
                .resizable(false)
                .collapsible(false)
                .auto_sized()
                .show(ctx, |ui| {
                    let button = ui.button("Grow");
                    self.button = button.rect;
                    if self.delayed && button.clicked() {
                        self.due = Some(self.time + 0.9);
                    }
                    if self.due.is_some_and(|due| self.time >= due) {
                        self.offset += self.step;
                        self.due = None;
                    }
                    let change = if button.clicked() && !self.delayed {
                        self.step
                    } else {
                        egui::Vec2::ZERO
                    };
                    let size = if self.pulse {
                        self.offset + change
                    } else {
                        self.offset += change;
                        self.offset
                    };
                    ui.allocate_exact_size(egui::vec2(240.0, 80.0) + size, egui::Sense::hover());
                })
                .map(|shown| shown.response.rect);
        });
        let snapshot = probe::Snapshot::capture(&self.ctx, &output, id);
        output.drop_without_applying_deltas();
        let rect = response.unwrap();
        if self.frame > 5 {
            assert!(
                snapshot
                    .widgets
                    .iter()
                    .any(|w| w.role == accesskit::Role::Button && w.text == "Grow")
            );
            assert!((snapshot.rect.unwrap().width() - rect.width()).abs() < 0.01);
            assert!((snapshot.rect.unwrap().height() - rect.height()).abs() < 0.01);
        }
        (snapshot, rect)
    }
    fn baseline(&mut self) -> egui::Rect {
        for _ in 0..4 {
            self.tick(Vec::new());
        }
        let previous = self.tick(Vec::new()).1;
        let current = self.tick(Vec::new()).1;
        assert_eq!(previous.size(), current.size());
        current
    }
    fn click(
        &mut self,
        tracker: &mut settled_size::SettledSize,
        epoch: u64,
        report: &mut probe::Report,
    ) -> (egui::Rect, egui::Vec2) {
        tracker.begin(
            epoch,
            if self.phase {
                "phase Grow"
            } else {
                "click Grow"
            },
            false,
            false,
            self.phase,
            self.allow,
            "fixture",
            "fixture",
            report,
        );
        let pos = self.button.center();
        let mut last = egui::Rect::NOTHING;
        let mut peak = egui::Vec2::ZERO;
        for events in [
            vec![egui::Event::PointerMoved(pos)],
            vec![pointer(pos, true)],
            vec![pointer(pos, false)],
            vec![],
            vec![],
            vec![],
            vec![],
        ] {
            let input = !events.is_empty();
            let (_, rect) = self.tick(events);
            tracker.observe(rect, self.frame, input);
            last = rect;
            peak = peak.max(rect.size());
        }
        if self.delayed {
            for _ in 0..LATE_STEPS {
                let (_, rect) = self.tick_dt(Vec::new(), LATE_DT);
                tracker.observe(rect, self.frame, false);
                last = rect;
                peak = peak.max(rect.size());
            }
            assert!(self.due.is_none());
        }
        tracker.finish("fixture", "fixture", report);
        (last, peak)
    }
}
fn persistent(step: egui::Vec2, pulse: bool, expected_failure: bool) {
    let mut fixture = Fixture::new(step, pulse);
    let before = fixture.baseline();
    let mut tracker = settled_size::SettledSize::new(before, false, fixture.frame);
    let mut report = probe::Report::default();
    let (after, peak) = fixture.click(&mut tracker, 1, &mut report);
    let axis = if step.x != 0.0 { 0 } else { 1 };
    let actual = (after.size() - before.size())[axis];
    if pulse {
        assert!(actual.abs() <= 0.1);
        assert!((peak - before.size())[axis] > 0.1);
    } else if step[axis] > 0.1 {
        assert!(
            actual > 0.1,
            "fault must occur in the actual Window response"
        );
        assert!(
            (actual - step[axis]).abs() <= 0.1,
            "actual change {actual}, requested {}",
            step[axis]
        );
    } else {
        assert!(actual.abs() <= 0.1);
    }
    assert_eq!(
        !report.findings.is_empty(),
        expected_failure,
        "actual={actual} {}",
        report.table()
    );
}
#[test]
fn dialog_stability_selftest_settled_width() {
    persistent(egui::vec2(0.4, 0.0), false, true);
}
#[test]
fn dialog_stability_selftest_settled_height() {
    persistent(egui::vec2(0.0, 0.4), false, true);
}
#[test]
fn dialog_stability_selftest_settled_transient() {
    persistent(egui::vec2(0.4, 0.0), true, false);
}
#[test]
fn dialog_stability_selftest_settled_rounding() {
    persistent(egui::vec2(0.05, 0.0), false, false);
}
#[test]
fn dialog_stability_selftest_settled_allowed_height() {
    persistent(egui::vec2(0.0, 28.0), false, false);
}
#[test]
fn dialog_stability_selftest_settled_accumulation() {
    let mut f = Fixture::new(egui::vec2(0.08, 0.0), false);
    let initial = f.baseline();
    let mut t = settled_size::SettledSize::new(initial, false, f.frame);
    let mut r = probe::Report::default();
    let mut previous = initial;
    for epoch in 1..=3 {
        let (now, _) = f.click(&mut t, epoch, &mut r);
        assert!((now.width() - previous.width()).abs() <= settled_size::SETTLED_SIZE_EPSILON);
        previous = now;
    }
    assert!(previous.width() - initial.width() > settled_size::SETTLED_SIZE_EPSILON);
    assert!(
        r.findings
            .iter()
            .any(|finding| finding.component == "initial window width"),
        "{}",
        r.table()
    );
    assert!(
        !r.findings
            .iter()
            .any(|finding| finding.component == "window width")
    );
}

#[test]
fn dialog_stability_selftest_phase_width_declaration() {
    for (amount, allow, fail) in [
        (1.0, None, true),
        (1.0, Some("intentional content width"), false),
        (0.0, Some("stale width"), true),
    ] {
        let mut f = Fixture::new(egui::vec2(amount, 0.0), false);
        f.phase = true;
        f.allow = allow;
        let before = f.baseline();
        let mut tracker = settled_size::SettledSize::new(before, false, f.frame);
        let mut report = probe::Report::default();
        let (after, _) = f.click(&mut tracker, 1, &mut report);
        assert!((after.width() - before.width() - amount).abs() <= 0.1);
        assert_eq!(!report.findings.is_empty(), fail, "{}", report.table());
    }
}
#[test]
fn dialog_stability_selftest_late_size_change() {
    for (amount, fail) in [(0.4, true), (0.0, false)] {
        let mut f = Fixture::new(egui::vec2(amount, 0.0), false);
        f.delayed = true;
        let before = f.baseline();
        let mut tracker = settled_size::SettledSize::new(before, false, f.frame);
        let mut report = probe::Report::default();
        let (after, _) = f.click(&mut tracker, 1, &mut report);
        assert!((after.width() - before.width() - amount).abs() <= 0.1);
        assert_eq!(!report.findings.is_empty(), fail, "{}", report.table());
    }
}
