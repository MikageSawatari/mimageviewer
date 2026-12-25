//! Real hover/click input; exception matching uses the production KNOWN list.
use super::*;
const CASE: &str = "text_add_annotation";
const SCREEN: &str = "return fixture";
struct Fixture {
    ctx: egui::Context,
    frame: u64,
    snapshot: probe::Snapshot,
    button: egui::Rect,
    label: &'static str,
    amount: f32,
    wrong_way: bool,
    hovered: bool,
    clicked: bool,
}
impl Fixture {
    fn new(label: &'static str, amount: f32, wrong_way: bool) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        Self {
            ctx,
            frame: 0,
            snapshot: probe::Snapshot {
                rect: None,
                widgets: vec![],
                invisible: vec![],
                hidden: 0,
            },
            button: egui::Rect::NOTHING,
            label,
            amount,
            wrong_way,
            hovered: false,
            clicked: false,
        }
    }
    fn tick(&mut self, events: Vec<egui::Event>) -> egui::Rect {
        self.frame += 1;
        let mut input = Screen {
            size: [1000.0, 800.0],
            scale: 20.0,
        }
        .input(events);
        set_frame_time(&mut input, self.frame);
        let id = egui::Id::unique("size return fixture");
        let ctx = self.ctx.clone();
        let mut response = None;
        let output = ctx.run_pass(input, |ctx| {
            response = egui::Window::new("Return")
                .id(id)
                .fixed_pos(egui::pos2(30.0, 30.0))
                .collapsible(false)
                .resizable(false)
                .auto_sized()
                .show(ctx, |ui| {
                    let b = ui.add_sized([80.0, 24.0], egui::Button::new(self.label));
                    self.button = b.rect;
                    self.clicked |= b.clicked();
                    self.hovered |= b.hovered();
                    let shrink = if self.clicked {
                        0.0
                    } else if b.hovered() {
                        self.amount
                    } else if self.wrong_way && self.hovered {
                        2.0 * self.amount
                    } else {
                        0.0
                    };
                    ui.allocate_exact_size(egui::vec2(240.0, 80.0 - shrink), egui::Sense::hover());
                })
                .map(|shown| shown.response.rect);
        });
        self.snapshot = probe::Snapshot::capture(&ctx, &output, id);
        output.drop_without_applying_deltas();
        let response = response.unwrap();
        if self.frame > 5 {
            let measured = self.snapshot.rect.unwrap().size();
            assert!((measured.x - response.width()).abs() < 0.01);
            assert!((measured.y - response.height()).abs() < 0.01);
        }
        response
    }
    fn operation(
        &mut self,
        t: &mut settled_size::SettledSize,
        r: &mut probe::Report,
        epoch: u64,
        case: &str,
        events: Vec<Vec<egui::Event>>,
        forward: Option<egui::Rect>,
    ) -> egui::Rect {
        let clicked = events
            .iter()
            .flatten()
            .any(|e| matches!(e, egui::Event::PointerButton { .. }));
        t.begin(
            epoch,
            if clicked {
                "click button"
            } else {
                "pointer movement"
            },
            false,
            false,
            false,
            None,
            case,
            SCREEN,
            r,
        );
        let mut response = egui::Rect::NOTHING;
        for events in events.into_iter().chain((0..4).map(|_| Vec::new())) {
            let only = events
                .iter()
                .all(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
            let moved = events
                .iter()
                .any(|e| matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerGone));
            let hit = settled_size::pointer_hit(
                &self.snapshot,
                self.ctx.input(|i| i.pointer.hover_pos()),
            );
            let input = !events.is_empty();
            response = self.tick(events);
            t.pointer_input(hit, only, moved);
            t.observe(response, self.frame, input);
            t.pointer_after(&self.snapshot, self.ctx.input(|i| i.pointer.hover_pos()));
            if let Some(before) = forward {
                r.compare(
                    CASE,
                    SCREEN,
                    "2",
                    "window",
                    before,
                    self.snapshot.rect.unwrap(),
                    false,
                    self.frame,
                    "hover button",
                );
            }
        }
        t.finish(case, SCREEN, r);
        response
    }
}
fn accepted(f: &probe::Finding) -> bool {
    known::KNOWN.iter().any(|entry| known::matches(entry, f))
}
fn run(
    label: &'static str,
    amount: f32,
    wrong_way: bool,
    click: bool,
    prior: bool,
    expected: bool,
) {
    let mut f = Fixture::new(label, amount, wrong_way);
    for _ in 0..4 {
        f.tick(Vec::new());
    }
    let previous = f.tick(Vec::new());
    let initial = f.tick(Vec::new());
    assert_eq!(previous.size(), initial.size());
    let mut t = settled_size::SettledSize::new(initial, false, f.frame);
    let mut r = probe::Report::default();
    let center = f.button.center();
    let shrunken = f.operation(
        &mut t,
        &mut r,
        1,
        CASE,
        vec![vec![egui::Event::PointerMoved(center)]],
        prior.then_some(initial),
    );
    assert!(
        (initial.height() - shrunken.height() - amount).abs() <= 0.1,
        "intentional shrink must occur"
    );
    if prior {
        assert!(
            r.findings
                .iter()
                .any(|finding| finding.rule == "2" && accepted(finding))
        );
    }
    let start = r.findings.len();
    let events = if click {
        vec![vec![pointer(center, true)], vec![pointer(center, false)]]
    } else {
        vec![vec![egui::Event::PointerMoved(egui::pos2(1.0, 1.0))]]
    };
    let after = f.operation(&mut t, &mut r, 2, CASE, events, None);
    if wrong_way {
        assert!(after.height() < shrunken.height() - 0.5);
    } else {
        assert!((after.height() - initial.height()).abs() <= 0.1);
    }
    let findings: Vec<_> = r.findings[start..]
        .iter()
        .filter(|f| f.rule == "settled-size")
        .collect();
    assert!(!findings.is_empty(), "every return must be reported");
    assert_eq!(
        findings.iter().all(|f| accepted(f)),
        expected,
        "{}",
        r.table()
    );
    if expected {
        let valid = findings[0];
        assert_eq!(valid.component, "window height return from Button:赤#0");
        let mut wrong = (*valid).clone();
        wrong.rule = "2".into();
        assert!(!accepted(&wrong));
        wrong = (*valid).clone();
        wrong.case = "other case".into();
        assert!(!accepted(&wrong));
    } else {
        assert!(findings.iter().any(|f| !accepted(f)));
    }
}
#[test]
fn dialog_stability_selftest_size_return_red() {
    run("赤", 1.0, false, false, true, true);
}
#[test]
fn dialog_stability_selftest_size_return_other_part() {
    run("青", 1.0, false, false, true, false);
}
#[test]
fn dialog_stability_selftest_size_return_limit() {
    run("赤", 1.4, false, false, true, false);
}
#[test]
fn dialog_stability_selftest_size_return_wrong_direction() {
    run("赤", 1.0, true, false, true, false);
}
#[test]
fn dialog_stability_selftest_size_return_click() {
    run("赤", 1.0, false, true, true, false);
}
#[test]
fn dialog_stability_selftest_size_return_no_prior_exception() {
    run("赤", 1.0, false, false, false, false);
}

#[test]
fn dialog_stability_selftest_size_return_reversed_sign() {
    run("赤", -1.0, false, false, true, false);
}
