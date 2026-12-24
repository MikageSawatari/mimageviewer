//! The opening probe must catch growth that stops before the idle baseline.
//! No App, renderer, workers, native window or profile is created.
use super::probe::{EPSILON, Report, Snapshot};
use super::{Screen, egui};

const AREA: &str = "dialog_stability_selftest_opening";
const SCREEN: &str = "640x480@1";
const INITIAL_BODY_HEIGHT: f32 = 64.0;
const BODY_LIMIT: f32 = 96.0;

struct Observation {
    snapshot: Snapshot,
    // Independent Window::show Response, never read back from area memory.
    window: egui::Rect,
    frame: u64,
}

struct OpeningFixture {
    ctx: egui::Context,
    faulty: bool,
    body_height: f32,
    visible: bool,
    frame: u64,
}

impl OpeningFixture {
    fn new(faulty: bool) -> Self {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        ctx.enable_accesskit();
        Self {
            ctx,
            faulty,
            body_height: INITIAL_BODY_HEIGHT,
            visible: false,
            frame: 0,
        }
    }

    fn tick(&mut self) -> Observation {
        self.frame += 1;
        // Delay the intentional fault until the first genuinely visible frame.
        // Two increments reach the limit inside the four opening frames,
        // leaving room for the Window's prior-pass size to catch up as well.
        if self.faulty && self.visible {
            self.body_height = (self.body_height + 16.0).min(BODY_LIMIT);
        }
        let mut input = Screen {
            size: [640.0, 480.0],
            scale: 1.0,
        }
        .input(Vec::new());
        input.time = Some(self.frame as f64 / 60.0);
        let body_height = self.body_height;
        let mut window_rect = None;
        let output = self.ctx.run_pass(input, |ctx| {
            let window = egui::Window::new("Opening self test")
                .id(egui::Id::unique(AREA))
                .default_pos(egui::pos2(40.0, 30.0))
                .collapsible(false)
                .resizable(false)
                .auto_sized()
                .show(ctx, |ui| {
                    ui.label("Opening ready");
                    ui.allocate_exact_size(egui::vec2(240.0, body_height), egui::Sense::hover());
                    let _ = ui.button("Opening footer");
                })
                .expect("opening selftest window");
            window_rect = Some(window.response.rect);
        });
        let snapshot = Snapshot::capture(&self.ctx, &output, egui::Id::unique(AREA));
        output.drop_without_applying_deltas();
        self.visible |= snapshot.marker("Opening ready") && snapshot.marker("Opening footer");
        Observation {
            snapshot,
            window: window_rect.unwrap(),
            frame: self.frame,
        }
    }

    fn first_visible(&mut self) -> Observation {
        for _ in 0..8 {
            let current = self.tick();
            if current.snapshot.marker("Opening ready") && current.snapshot.marker("Opening footer")
            {
                return current;
            }
        }
        panic!("opening selftest never became visible");
    }
}

fn height_delta(before: &Observation, after: &Observation) -> f32 {
    let response_delta = after.window.height() - before.window.height();
    let probe_delta =
        after.snapshot.rect.unwrap().height() - before.snapshot.rect.unwrap().height();
    assert!(
        (response_delta - probe_delta).abs() <= EPSILON,
        "independent Response/probe height delta: {response_delta} / {probe_delta}"
    );
    assert!(
        after.window.bottom() < 440.0,
        "screen edge must not clamp the fixture"
    );
    response_delta
}

fn exercise(faulty: bool) -> (Report, Report) {
    let mut fixture = OpeningFixture::new(faulty);
    let first = fixture.first_visible();
    let mut opening_report = Report::default();
    let mut observations = Vec::new();
    for _ in 0..4 {
        let current = fixture.tick();
        assert!(current.snapshot.marker("Opening ready"));
        let growth = height_delta(&first, &current);
        if faulty {
            assert!(growth >= -EPSILON);
        } else {
            assert!(growth.abs() <= EPSILON);
        }
        opening_report.opening(
            "opening_selftest",
            SCREEN,
            &first.snapshot,
            &current.snapshot,
            current.frame,
            "opening frame",
        );
        observations.push(current);
    }
    let last = observations.last().unwrap();
    let previous = &observations[observations.len() - 2];
    // This is the distinguishing case: the faulty window has already stopped
    // growing before the common idle baseline is captured.
    assert!(height_delta(previous, last).abs() <= EPSILON);
    if faulty {
        let heights: Vec<_> = std::iter::once(first.window.height())
            .chain(observations.iter().map(|current| current.window.height()))
            .collect();
        assert!(
            heights
                .windows(2)
                .filter(|pair| pair[1] > pair[0] + EPSILON)
                .count()
                >= 2,
            "independent responses must show repeated opening growth: {heights:?}"
        );
        assert!((height_delta(&first, last) - (BODY_LIMIT - INITIAL_BODY_HEIGHT)).abs() <= EPSILON);
        let findings: Vec<_> = opening_report
            .findings
            .iter()
            .filter(|finding| finding.component == "window" && finding.delta[3] > EPSILON)
            .collect();
        assert!(!findings.is_empty(), "{}", opening_report.table());
        for current in &observations {
            let expected = height_delta(&first, current);
            let found = findings
                .iter()
                .filter(|finding| finding.frame == current.frame)
                .count();
            assert_eq!(
                found,
                usize::from(expected > EPSILON),
                "{}",
                opening_report.table()
            );
        }
        for finding in findings {
            let current = observations
                .iter()
                .find(|current| current.frame == finding.frame)
                .unwrap();
            assert!((finding.delta[3] - height_delta(&first, current)).abs() <= EPSILON);
        }
    }
    let mut idle_report = Report::default();
    for _ in 0..60 {
        let current = fixture.tick();
        assert!(height_delta(last, &current).abs() <= EPSILON);
        idle_report.stable(
            "opening_selftest",
            SCREEN,
            "1",
            &last.snapshot,
            &current.snapshot,
            current.frame,
            "idle after opening",
        );
    }
    (opening_report, idle_report)
}

#[test]
fn dialog_stability_selftest_opening_growth_stops_before_idle_is_rejected() {
    let (opening, idle) = exercise(true);
    assert!(
        !opening.findings.is_empty(),
        "opening growth must fail the common probe"
    );
    assert!(idle.findings.is_empty(), "{}", idle.table());
}

#[test]
fn dialog_stability_selftest_stable_opening_is_accepted() {
    let (opening, idle) = exercise(false);
    assert!(opening.findings.is_empty(), "{}", opening.table());
    assert!(idle.findings.is_empty(), "{}", idle.table());
}
