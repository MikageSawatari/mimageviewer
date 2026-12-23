//! The real former footer reservation, checked with the common rule-1 probe.
//! Response rectangles provide an oracle independent of area/widget memory.
use super::probe::{EPSILON, Report, Snapshot};
use super::{Screen, egui};
use crate::ui_dialogs::measured_footer::MeasuredFooter;

const AREA: &str = "dialog_stability_selftest_footer";
const SCREEN: &str = "1000x20000@1";
const MESSAGE: &str = "The selected settings cannot be applied until all validation and preparation steps have finished. Please review the settings above.";
// AccessKit may split a wrapped Label into line nodes. Resolve only the two
// single-line buttons; the Label Response remains the independent wrap oracle.
const FOOTER_TEXT: [&str; 2] = ["Apply changes", "Cancel changes"];

#[derive(Clone, Copy, Debug)]
struct Geometry {
    window: egui::Rect,
    footer: [egui::Rect; 3],
}

struct Observation {
    snapshot: Snapshot,
    geometry: Geometry,
    frame: u64,
}

struct FooterFixture {
    ctx: egui::Context,
    measured: bool,
    frame: u64,
}

fn draw_footer(ui: &mut egui::Ui) -> [egui::Rect; 3] {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        [
            ui.button("Apply changes").rect,
            ui.button("Cancel changes").rect,
            ui.label(MESSAGE).rect,
        ]
    })
    .inner
}

impl FooterFixture {
    fn new(measured: bool) -> Self {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        ctx.enable_accesskit();
        Self {
            ctx,
            measured,
            frame: 0,
        }
    }

    fn tick(&mut self) -> Observation {
        self.frame += 1;
        // A tall virtual screen prevents edge clamping from hiding growth.
        // No native viewport or application/profile is created.
        let mut input = Screen {
            size: [1000.0, 20000.0],
            scale: 1.0,
        }
        .input(Vec::new());
        input.time = Some(self.frame as f64 / 60.0);
        let measured = self.measured;
        let mut geometry = None;
        let output = self.ctx.run_pass(input, |ctx| {
            let window = egui::Window::new("Footer reserve regression")
                .id(egui::Id::unique(AREA))
                .default_pos(egui::pos2(60.0, 40.0))
                .default_size(egui::vec2(240.0, 300.0))
                .show(ctx, |ui| {
                    let footer = measured.then(|| MeasuredFooter::new(ui, draw_footer));
                    let body_height = match &footer {
                        Some(footer) => footer.body_height(ui),
                        // Exact old reservation from measured_footer.rs's control.
                        None => (ui.available_height() - 36.0 - 12.0).max(200.0),
                    };
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(body_height)
                        .show(ui, |ui| {
                            for _ in 0..80 {
                                ui.label("Scrollable preferences body");
                            }
                        });
                    match footer {
                        Some(footer) => footer.show(ui, draw_footer),
                        None => draw_footer(ui),
                    }
                })
                .expect("footer fixture window must exist");
            geometry = Some(Geometry {
                window: window.response.rect,
                footer: window.inner.expect("footer fixture must not be collapsed"),
            });
        });
        let snapshot = Snapshot::capture(&self.ctx, &output, egui::Id::unique(AREA));
        output.drop_without_applying_deltas();
        Observation {
            snapshot,
            geometry: geometry.expect("fixture must record actual responses"),
            frame: self.frame,
        }
    }

    fn baseline(&mut self) -> (Observation, Vec<Geometry>) {
        // Only wait for visibility, never for stable geometry. Then use the
        // production rule's fixed four-frame allowance, even for the faulty case.
        let mut visible = None;
        for _ in 0..8 {
            let observation = self.tick();
            if FOOTER_TEXT
                .iter()
                .all(|text| observation.snapshot.marker(text))
            {
                visible = Some(observation);
                break;
            }
        }
        let mut baseline = visible.expect("footer fixture must become visible");
        let mut opening = Vec::new();
        for _ in 0..4 {
            opening.push(baseline.geometry);
            baseline = self.tick();
            assert!(
                FOOTER_TEXT
                    .iter()
                    .all(|text| baseline.snapshot.marker(text))
            );
        }
        assert!(
            baseline.geometry.footer[2].height() > baseline.geometry.footer[0].height(),
            "the validation message must actually wrap at the fixture width"
        );
        (baseline, opening)
    }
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
            actual.is_finite() && expected.is_finite() && (actual - expected).abs() <= EPSILON,
            "{component}: probe/response delta {actual}, expected {expected}"
        );
    }
}

fn check_probe(case: &str, baseline: &Observation, frames: &[Observation]) -> Report {
    let mut report = Report::default();
    for current in frames {
        assert!(FOOTER_TEXT.iter().all(|text| current.snapshot.marker(text)));
        assert_delta(
            delta(
                baseline.snapshot.rect.unwrap(),
                current.snapshot.rect.unwrap(),
            ),
            delta(baseline.geometry.window, current.geometry.window),
            "window",
        );
        for (index, text) in FOOTER_TEXT.iter().enumerate() {
            let rect = |snapshot: &Snapshot| {
                snapshot
                    .widgets
                    .iter()
                    .find(|widget| widget.text == *text)
                    .unwrap_or_else(|| panic!("missing visible footer widget {text}"))
                    .rect
            };
            assert_delta(
                delta(rect(&baseline.snapshot), rect(&current.snapshot)),
                delta(
                    baseline.geometry.footer[index],
                    current.geometry.footer[index],
                ),
                text,
            );
        }
        report.stable(
            case,
            SCREEN,
            "1",
            &baseline.snapshot,
            &current.snapshot,
            current.frame,
            "idle",
        );
    }
    // Check every window finding, not just the largest or first growth.
    for current in frames {
        let expected = delta(baseline.geometry.window, current.geometry.window);
        let findings: Vec<_> = report
            .findings
            .iter()
            .filter(|finding| finding.component == "window" && finding.frame == current.frame)
            .collect();
        if expected.iter().any(|value| value.abs() > EPSILON) {
            assert_eq!(findings.len(), 1, "{}", report.table());
            assert_delta(findings[0].delta, expected, "reported window");
        } else {
            assert!(findings.is_empty(), "{}", report.table());
        }
    }
    report
}

#[test]
fn dialog_stability_selftest_fixed_reserve_wrapped_footer_grows() {
    let mut fixture = FooterFixture::new(false);
    let (baseline, opening) = fixture.baseline();
    let frames: Vec<_> = (0..60).map(|_| fixture.tick()).collect();
    // Establish the actual defect before consulting any probe verdict.
    let heights: Vec<_> = opening
        .iter()
        .map(|geometry| geometry.window.height())
        .chain(std::iter::once(baseline.geometry.window.height()))
        .chain(frames.iter().map(|frame| frame.geometry.window.height()))
        .collect();
    assert!(
        heights
            .windows(2)
            .filter(|pair| pair[1] > pair[0] + EPSILON)
            .count()
            >= 2,
        "old reservation must repeatedly grow: {heights:?}"
    );
    assert!(
        frames.last().unwrap().geometry.window.height() > baseline.geometry.window.height() + 16.0,
        "old reservation must grow after the fixed baseline: {heights:?}"
    );
    assert!(
        frames
            .iter()
            .all(|frame| frame.geometry.window.bottom() < 19000.0)
    );
    let report = check_probe("fixed_reserve_wrapped_footer", &baseline, &frames);
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.rule == "1" && finding.component == "window"),
        "{}",
        report.table()
    );
}

#[test]
fn dialog_stability_selftest_measured_wrapped_footer_stays_stable() {
    let mut fixture = FooterFixture::new(true);
    let (baseline, _) = fixture.baseline();
    let frames: Vec<_> = (0..60).map(|_| fixture.tick()).collect();
    // The real helper's response geometry must be stable before probing it.
    for current in &frames {
        assert_delta(
            delta(baseline.geometry.window, current.geometry.window),
            [0.0; 4],
            "measured window",
        );
        for (before, after) in baseline.geometry.footer[..2]
            .iter()
            .copied()
            .zip(current.geometry.footer[..2].iter().copied())
        {
            assert_delta(delta(before, after), [0.0; 4], "measured footer");
        }
    }
    let report = check_probe("measured_wrapped_footer", &baseline, &frames);
    assert!(report.findings.is_empty(), "{}", report.table());
}
