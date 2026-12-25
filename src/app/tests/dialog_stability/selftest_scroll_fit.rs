//! The new scroll-end branch uses the same probe on real ScrollArea frames.
use super::*;
#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    ExtraRow,
    Offset,
    Top,
    Bar,
    NotFit,
}
struct Frame {
    snapshot: probe::Snapshot,
    viewport: egui::Rect,
    body: egui::Rect,
    heading: egui::Rect,
    window: egui::Rect,
    bar_width: f32,
}
struct Fixture {
    ctx: egui::Context,
    frame: u64,
    collapsed: bool,
    fault: Fault,
}
impl Fixture {
    fn new(fault: Fault) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        Self {
            ctx,
            frame: 0,
            collapsed: false,
            fault,
        }
    }
    fn tick(&mut self, events: Vec<egui::Event>) -> Frame {
        self.frame += 1;
        let mut raw = Screen {
            size: [800.0, 700.0],
            scale: 1.0,
        }
        .input(events);
        set_frame_time(&mut raw, self.frame);
        let id = egui::Id::unique("scroll fit fixture");
        let mut viewport = egui::Rect::NOTHING;
        let mut body = viewport;
        let mut heading = viewport;
        let mut window = viewport;
        let mut bar_width = 0.0;
        let output = self.ctx.run_pass(raw, |ctx| {
            window = egui::Window::new("Scroll fit")
                .id(id)
                .fixed_pos(egui::pos2(30.0, 30.0))
                .collapsible(false)
                .resizable(false)
                .auto_sized()
                .show(ctx, |ui| {
                    let mut style = egui::style::ScrollStyle::solid();
                    // Include a nonzero outer margin; measure the entire reserved slot.
                    style.bar_outer_margin = style.bar_width;
                    bar_width = style.allocated_width();
                    ui.spacing_mut().scroll = style;
                    let extra = if self.collapsed && matches!(self.fault, Fault::Bar) {
                        bar_width
                    } else {
                        0.0
                    };
                    ui.set_width(320.0 + extra);
                    if self.collapsed && matches!(self.fault, Fault::Top) {
                        ui.add_space(12.0);
                    }
                    let height = if self.collapsed && matches!(self.fault, Fault::NotFit) {
                        280.0
                    } else {
                        320.0
                    };
                    let mut scroll = egui::ScrollArea::vertical()
                        .id_salt("fit")
                        .max_height(height)
                        .auto_shrink([false, true]);
                    if matches!(self.fault, Fault::Bar) {
                        scroll = scroll.scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                        );
                    }
                    if self.collapsed && matches!(self.fault, Fault::Offset) {
                        scroll = scroll.vertical_scroll_offset(20.0);
                    }
                    let shown = scroll.show(ui, |ui| {
                        // Fill the viewport, so the probed body follows its width.
                        ui.set_width(ui.available_width());
                        ui.add_space(220.0);
                        if self.collapsed && matches!(self.fault, Fault::ExtraRow) {
                            let _ = ui.label("Inserted row");
                        }
                        heading = ui.button("Heading").rect;
                        ui.add_space(if !self.collapsed {
                            240.0
                        } else if matches!(self.fault, Fault::NotFit) {
                            200.0
                        } else {
                            10.0
                        });
                        let _ = ui.button("Bottom");
                        body = ui.min_rect();
                    });
                    viewport = shown.inner_rect;
                })
                .unwrap()
                .response
                .rect;
        });
        let snapshot = probe::Snapshot::capture(&self.ctx, &output, id);
        output.drop_without_applying_deltas();
        Frame {
            snapshot,
            viewport,
            body,
            heading,
            window,
            bar_width,
        }
    }
}
fn run(fault: Fault, expected: bool) {
    let mut f = Fixture::new(fault);
    for _ in 0..5 {
        f.tick(Vec::new());
    }
    let initial = f.tick(Vec::new());
    let bottom = initial
        .snapshot
        .widgets
        .iter()
        .chain(&initial.snapshot.invisible)
        .find(|w| w.text == "Bottom")
        .unwrap();
    f.tick(vec![scroll_event(bottom.id)]);
    for _ in 0..4 {
        f.tick(Vec::new());
    }
    let before = f.tick(Vec::new());
    f.collapsed = true;
    // Inspect the requested nonzero origin before egui clamps the new range.
    if !matches!(fault, Fault::Offset) {
        for _ in 0..4 {
            f.tick(Vec::new());
        }
    }
    let after = f.tick(Vec::new());
    let old = anchor_widget(&before.snapshot, accesskit::Role::Button, "Heading").unwrap();
    let now = anchor_widget(&after.snapshot, accesskit::Role::Button, "Heading").unwrap();
    let eps = probe::EPSILON;
    assert!((old.rect.top() - before.heading.top()).abs() <= eps);
    assert!((now.rect.top() - after.heading.top()).abs() <= eps);
    for frame in [&before, &after] {
        assert!((frame.snapshot.rect.unwrap().height() - frame.window.height()).abs() <= eps);
    }
    let offset = before.viewport.top() - before.body.top();
    assert!(offset > eps);
    assert!(
        (before.body.bottom() - before.viewport.bottom()).abs() <= eps,
        "fixture must start at the bottom"
    );
    match fault {
        Fault::None => {
            assert!(after.body.height() <= before.viewport.height() + eps);
            assert!((after.body.top() - after.viewport.top()).abs() <= eps);
            assert!((after.heading.top() - before.heading.top() - offset).abs() <= eps);
            let width = after.viewport.width() - before.viewport.width();
            assert!(width > eps && width <= before.bar_width + eps);
        }
        Fault::ExtraRow => {
            assert!(after.body.height() <= before.viewport.height());
            assert!(after.heading.top() - before.heading.top() > offset + eps);
        }
        Fault::Offset => assert!((after.body.top() - after.viewport.top()).abs() > eps),
        Fault::Top => assert!((after.viewport.top() - before.viewport.top()).abs() > eps),
        Fault::Bar => {
            assert!(
                after
                    .snapshot
                    .widgets
                    .iter()
                    .any(|w| w.role == accesskit::Role::ScrollBar)
            );
            assert!(after.viewport.width() > before.viewport.width() + eps);
        }
        Fault::NotFit => {
            assert!(after.body.height() > before.viewport.height() + eps);
            assert!((after.viewport.height() - before.viewport.height()).abs() > eps);
        }
    }
    let (actual, description) = movement::explain(&before.snapshot, &after.snapshot, old, now);
    assert_eq!(actual, expected, "{fault:?}: {description}");
}
#[test]
fn dialog_stability_selftest_scroll_fit_all_content() {
    run(Fault::None, true);
}
#[test]
fn dialog_stability_selftest_scroll_fit_extra_row() {
    run(Fault::ExtraRow, false);
}
#[test]
fn dialog_stability_selftest_scroll_fit_nonzero_offset() {
    run(Fault::Offset, false);
}
#[test]
fn dialog_stability_selftest_scroll_fit_moved_top() {
    run(Fault::Top, false);
}
#[test]
fn dialog_stability_selftest_scroll_fit_retained_bar() {
    run(Fault::Bar, false);
}
#[test]
fn dialog_stability_selftest_scroll_fit_still_overflowing() {
    run(Fault::NotFit, false);
}
