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
