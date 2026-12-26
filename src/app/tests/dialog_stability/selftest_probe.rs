//! Probe identity regressions with real headless egui controls and pointer input.
use super::probe::{Report, Snapshot, Widget};
use super::*;

struct ComboFixture {
    ctx: egui::Context,
    selected: [usize; 3],
    frame: u64,
}

impl ComboFixture {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.set_theme(egui::Theme::Light);
        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        ctx.enable_accesskit();
        Self {
            ctx,
            selected: [0; 3],
            frame: 0,
        }
    }

    fn tick(&mut self, events: Vec<egui::Event>) -> (Snapshot, Vec<Widget>) {
        self.frame += 1;
        let mut input = Screen {
            size: [1000.0, 700.0],
            scale: 1.0,
        }
        .input(events);
        input.time = Some(self.frame as f64 / 60.0);
        let selected = &mut self.selected;
        let output = self.ctx.run_pass(input, |ctx| {
            egui::Window::new("Probe selftest")
                .id(egui::Id::unique("probe_selftest"))
                .default_pos(egui::pos2(60.0, 40.0))
                .fixed_size(egui::vec2(340.0, 240.0))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    for (index, value) in selected.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            let label = (index == 0).then(|| ui.label("Format"));
                            let response = egui::ComboBox::from_id_salt(index)
                                .width(150.0)
                                .show_index(ui, value, 2, |i| ["Alpha", "Beta"][i]);
                            if let Some(label) = label {
                                response.labelled_by(label.id);
                            }
                        });
                    }
                });
        });
        let snapshot = Snapshot::capture(&self.ctx, &output, egui::Id::unique("probe_selftest"));
        let layers = self
            .ctx
            .viewport(|v| v.prev_pass.widgets.layer_ids().collect::<Vec<_>>());
        let widgets = layers
            .into_iter()
            .flat_map(|layer| Snapshot::capture_layer(&self.ctx, &output, layer).widgets)
            .collect();
        output.drop_without_applying_deltas();
        (snapshot, widgets)
    }

    fn baseline(&mut self) -> Snapshot {
        for _ in 0..4 {
            self.tick(Vec::new());
        }
        self.tick(Vec::new()).0
    }

    fn click(&mut self, widget: &Widget) {
        let pos = widget.interact.center();
        assert_eq!(self.ctx.layer_id_at(pos), Some(widget.layer));
        self.tick(vec![egui::Event::PointerMoved(pos)]);
        self.tick(vec![super::pointer(pos, true)]);
        self.tick(vec![super::pointer(pos, false)]);
    }

    fn select_beta(&mut self, combo: &Widget) -> Snapshot {
        self.click(combo);
        let mut widgets = Vec::new();
        // Include the popup's initially invisible sizing pass.
        for _ in 0..4 {
            widgets = self.tick(Vec::new()).1;
        }
        let item = widgets
            .iter()
            .find(|w| w.text == "Beta" && w.enabled && w.clickable)
            .expect("popup must expose the other choice")
            .clone();
        self.click(&item);
        for _ in 0..4 {
            self.tick(Vec::new());
        }
        assert!(!egui::ComboBox::is_open(&self.ctx, combo.id));
        self.tick(Vec::new()).0
    }
}

#[test]
fn dialog_stability_selftest_labelled_by_label_value_names_combo_after_pointer_selection() {
    let mut fixture = ComboFixture::new();
    let before = fixture.baseline();
    let combo = before
        .widgets
        .iter()
        .find(|w| w.role == accesskit::Role::ComboBox && w.text == "Format")
        .expect("Label stores text in value; labelled_by must resolve it")
        .clone();
    let after = fixture.select_beta(&combo);
    assert_eq!(
        fixture.selected[0], 1,
        "pointer selection must change the model"
    );
    let now = after.find(&combo).unwrap();
    assert_eq!(now.name(), combo.name());
    assert_eq!(now.value, "Beta");
    assert_ne!(now.state, combo.state);
    let mut shifted_id = combo.clone();
    shifted_id.id = egui::Id::unique("missing combo id");
    assert_eq!(after.find(&shifted_id).unwrap().name(), combo.name());
}

#[test]
fn dialog_stability_selftest_unnamed_combos_keep_occurrences_after_pointer_selection() {
    let mut fixture = ComboFixture::new();
    let before = fixture.baseline();
    let unnamed: Vec<_> = before
        .widgets
        .iter()
        .filter(|w| w.role == accesskit::Role::ComboBox && w.text == "(unnamed ComboBox)")
        .cloned()
        .collect();
    assert_eq!(unnamed.len(), 2);
    assert_eq!(unnamed[0].occurrence, 0);
    assert_eq!(unnamed[1].occurrence, 1);
    let after = fixture.select_beta(&unnamed[0]);
    assert_eq!(fixture.selected, [0, 1, 0]);
    for combo in &unnamed {
        assert_eq!(after.find(combo).unwrap().name(), combo.name());
    }
    assert_ne!(after.find(&unnamed[0]).unwrap().state, unnamed[0].state);
}

#[test]
fn dialog_stability_selftest_audit_findings_are_not_truncated() {
    let mut report = Report::default();
    for rule in ["choices", "ready"] {
        for index in 0..9 {
            report.issue(
                "probe",
                "screen",
                rule,
                &format!("part-{index}"),
                1,
                "audit",
            );
        }
    }
    let table = report.table();
    assert_eq!(
        table.lines().filter(|line| line.contains("part-")).count(),
        18
    );
    assert!(!table.contains("ほか"));
}

#[derive(Clone, Copy, Default)]
struct ScrollSetup {
    nested: bool,
    second: bool,
    inner_offset: Option<f32>,
    second_offset: f32,
    exterior_shift: f32,
    sibling_shift: f32,
}

struct ScrollFrame {
    snapshot: Snapshot,
    inner_offset: egui::Vec2,
    outer_offset: egui::Vec2,
    second_offset: egui::Vec2,
    inner_content: egui::Id,
    outer_content: Option<egui::Id>,
    exterior_rect: egui::Rect,
    sibling_rect: Option<egui::Rect>,
}

fn inner_scroll(ui: &mut egui::Ui, offset: Option<f32>) -> (egui::Vec2, egui::Id) {
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("inner")
        .max_height(75.0)
        .auto_shrink([false, false]);
    if let Some(offset) = offset {
        scroll = scroll.vertical_scroll_offset(offset);
    }
    let scroll = scroll.show(ui, |ui| {
        let content = ui.unique_id();
        for _ in 0..12 {
            ui.horizontal(|ui| {
                ui.label("Inside");
                ui.checkbox(&mut false, "Duplicate");
            });
        }
        content
    });
    (scroll.state.unclamped_offset(), scroll.inner)
}

fn scroll_snapshot(
    ctx: &egui::Context,
    setup: ScrollSetup,
    events: Vec<egui::Event>,
) -> ScrollFrame {
    // Response offsets are independent fixture evidence only: the probe derives
    // ownership and movement from the real last-pass widget geometry.
    let mut inner = (egui::Vec2::ZERO, egui::Id::NULL);
    let mut outer_offset = egui::Vec2::ZERO;
    let mut second_offset = egui::Vec2::ZERO;
    let mut outer_content = None;
    let mut exterior_rect = egui::Rect::NOTHING;
    let mut sibling_rect = None;
    let output = ctx.run_pass(
        Screen {
            size: [1000.0, 700.0],
            scale: 1.0,
        }
        .input(events),
        |ctx| {
            egui::Window::new("Scroll probe")
                .id(egui::Id::unique("scroll_probe_selftest"))
                .default_pos(egui::pos2(60.0, 40.0))
                .fixed_size(egui::vec2(420.0, 420.0))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(setup.exterior_shift);
                        exterior_rect = ui.label("Outside").rect;
                    });
                    if setup.nested {
                        let outer = egui::ScrollArea::vertical()
                            .id_salt("outer")
                            .max_height(160.0)
                            .auto_shrink([false, false])
                            .vertical_scroll_offset(0.0)
                            .show(ui, |ui| {
                                outer_content = Some(ui.unique_id());
                                ui.horizontal(|ui| {
                                    ui.add_space(setup.sibling_shift);
                                    sibling_rect = Some(ui.label("Outer sibling").rect);
                                });
                                inner = inner_scroll(ui, setup.inner_offset);
                                for _ in 0..18 {
                                    ui.label("Outer tail");
                                }
                            });
                        outer_offset = outer.state.unclamped_offset();
                    } else {
                        inner = inner_scroll(ui, setup.inner_offset);
                    }
                    if setup.second {
                        let second = egui::ScrollArea::vertical()
                            .id_salt("independent")
                            .max_height(75.0)
                            .auto_shrink([false, false])
                            .vertical_scroll_offset(setup.second_offset)
                            .show(ui, |ui| {
                                for _ in 0..12 {
                                    ui.label("Independent row");
                                }
                            });
                        second_offset = second.state.unclamped_offset();
                    }
                    ui.label("Footer");
                });
        },
    );
    let snapshot = Snapshot::capture(ctx, &output, egui::Id::unique("scroll_probe_selftest"));
    output.drop_without_applying_deltas();
    ScrollFrame {
        snapshot,
        inner_offset: inner.0,
        outer_offset,
        second_offset,
        inner_content: inner.1,
        outer_content,
        exterior_rect,
        sibling_rect,
    }
}

fn scroll_context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    ctx
}

fn settled_scroll(ctx: &egui::Context, setup: ScrollSetup) -> ScrollFrame {
    for _ in 0..4 {
        scroll_snapshot(ctx, setup, Vec::new());
    }
    scroll_snapshot(ctx, setup, Vec::new())
}

fn last_duplicate(snapshot: &Snapshot) -> Widget {
    snapshot
        .invisible
        .iter()
        .find(|w| {
            w.role == accesskit::Role::CheckBox && w.text == "Duplicate" && w.occurrence == 11
        })
        .expect("last duplicate must initially be clipped")
        .clone()
}

fn scroll_exterior_report(before: &Snapshot, after: &Snapshot, target: &Widget) -> Report {
    let roots = before.moving_roots(after, target);
    let mut report = Report::default();
    report.stable(
        "probe",
        "screen",
        "scroll exterior",
        &super::outside_scroll(before, &roots),
        &super::outside_scroll(after, &roots),
        0,
        "scroll",
    );
    report
}

#[test]
fn dialog_stability_selftest_clipped_occurrences_and_scroll_ownership_survive_scrolling() {
    let ctx = scroll_context();
    let before = settled_scroll(&ctx, ScrollSetup::default());
    let after = settled_scroll(
        &ctx,
        ScrollSetup {
            inner_offset: Some(180.0),
            ..ScrollSetup::default()
        },
    );
    assert_eq!(before.inner_offset.y, 0.0);
    assert!(after.inner_offset.y > 0.0);
    assert_ne!(
        before.snapshot.position_key(),
        after.snapshot.position_key()
    );
    let roots = before
        .snapshot
        .moving_roots(&after.snapshot, &last_duplicate(&before.snapshot));
    assert!(roots.contains(&before.inner_content));
    let all: Vec<_> = after
        .snapshot
        .widgets
        .iter()
        .chain(&after.snapshot.invisible)
        .collect();
    let duplicates: Vec<_> = all.iter().filter(|w| w.text == "Duplicate").collect();
    assert_eq!(
        duplicates.len(),
        12,
        "clipping must preserve accessible names"
    );
    let mut occurrences: Vec<_> = duplicates.iter().map(|w| w.occurrence).collect();
    occurrences.sort_unstable();
    assert_eq!(occurrences, (0..12).collect::<Vec<_>>());
    assert!(
        after
            .snapshot
            .invisible
            .iter()
            .any(|w| w.text == "Duplicate" && w.occurrence == 0 && w.clipped)
    );
    assert!(
        after
            .snapshot
            .widgets
            .iter()
            .any(|w| w.text == "Duplicate" && w.occurrence > 0)
    );
    for widget in all {
        match widget.text.as_str() {
            "Inside" | "Duplicate" => assert!(widget.ancestors.contains(&after.inner_content)),
            "Outside" | "Footer" => assert!(!widget.ancestors.contains(&after.inner_content)),
            _ => {}
        }
    }
}

#[test]
fn dialog_stability_selftest_scroll_into_view_reveals_clipped_choice_and_keeps_exterior_stable() {
    let ctx = scroll_context();
    let before = settled_scroll(&ctx, ScrollSetup::default());
    let target = last_duplicate(&before.snapshot);
    let event = egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::ScrollIntoView,
        target_node: target.id.accesskit_id(),
        target_tree: accesskit::TreeId::ROOT,
        data: None,
    });
    // Only the accessibility request moves the content. Subsequent passes use
    // persisted egui scroll state, without injecting a forced offset.
    let mut current = scroll_snapshot(&ctx, ScrollSetup::default(), vec![event]);
    for frame in 0..=4 {
        let report = scroll_exterior_report(&before.snapshot, &current.snapshot, &target);
        assert!(
            report.findings.is_empty(),
            "frame {frame}: {}",
            report.table()
        );
        if frame < 4 {
            current = scroll_snapshot(&ctx, ScrollSetup::default(), Vec::new());
        }
    }
    let revealed = current
        .snapshot
        .widgets
        .iter()
        .find(|w| w.name() == target.name())
        .expect("ScrollIntoView must reveal Duplicate#11 after four settling frames");
    assert_eq!(revealed.id, target.id);
    assert!((revealed.rect.top() - target.rect.top()).abs() > super::probe::EPSILON);
    assert!(current.inner_offset.y > before.inner_offset.y);
    assert_ne!(
        current.snapshot.position_key(),
        before.snapshot.position_key()
    );
    let roots = before.snapshot.moving_roots(&current.snapshot, &target);
    assert!(roots.contains(&before.inner_content));
    let exterior = super::outside_scroll(&before.snapshot, &roots);
    assert!(exterior.widgets.iter().any(|w| w.text == "Outside"));
    assert!(exterior.widgets.iter().any(|w| w.text == "Footer"));
}

#[test]
fn dialog_stability_selftest_scroll_detects_moving_exterior_widget() {
    let ctx = scroll_context();
    let before = settled_scroll(&ctx, ScrollSetup::default());
    let target = last_duplicate(&before.snapshot);
    let after = settled_scroll(
        &ctx,
        ScrollSetup {
            inner_offset: Some(180.0),
            exterior_shift: 12.0,
            ..ScrollSetup::default()
        },
    );
    assert!(after.inner_offset.y > before.inner_offset.y);
    assert_eq!(
        after.exterior_rect.left() - before.exterior_rect.left(),
        12.0
    );
    let roots = before.snapshot.moving_roots(&after.snapshot, &target);
    assert!(roots.contains(&before.inner_content));
    let report = scroll_exterior_report(&before.snapshot, &after.snapshot, &target);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.component.contains("Outside")),
        "{}",
        report.table()
    );
}

#[test]
fn dialog_stability_selftest_scroll_detects_unrelated_scroll_area_movement() {
    let ctx = scroll_context();
    let setup = ScrollSetup {
        second: true,
        ..ScrollSetup::default()
    };
    let before = settled_scroll(&ctx, setup);
    let target = last_duplicate(&before.snapshot);
    let after = settled_scroll(
        &ctx,
        ScrollSetup {
            inner_offset: Some(180.0),
            second_offset: 40.0,
            ..setup
        },
    );
    assert!(after.inner_offset.y > before.inner_offset.y);
    assert!(after.second_offset.y > before.second_offset.y);
    let roots = before.snapshot.moving_roots(&after.snapshot, &target);
    assert!(roots.contains(&before.inner_content));
    let exterior = super::outside_scroll(&before.snapshot, &roots);
    assert!(exterior.widgets.iter().any(|w| w.text == "Independent row"));
    let report = scroll_exterior_report(&before.snapshot, &after.snapshot, &target);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.component.contains("Independent row")),
        "{}",
        report.table()
    );
}

#[test]
fn dialog_stability_selftest_nested_inner_scroll_preserves_stationary_outer_siblings() {
    let ctx = scroll_context();
    let setup = ScrollSetup {
        nested: true,
        ..ScrollSetup::default()
    };
    let before = settled_scroll(&ctx, setup);
    let target = last_duplicate(&before.snapshot);
    let after = settled_scroll(
        &ctx,
        ScrollSetup {
            inner_offset: Some(180.0),
            ..setup
        },
    );
    assert!(after.inner_offset.y > before.inner_offset.y);
    assert_eq!(after.outer_offset, before.outer_offset);
    let roots = before.snapshot.moving_roots(&after.snapshot, &target);
    assert!(roots.contains(&before.inner_content));
    assert!(!roots.contains(&before.outer_content.unwrap()));
    let exterior = super::outside_scroll(&before.snapshot, &roots);
    assert!(exterior.widgets.iter().any(|w| w.text == "Outer sibling"));
    let report = scroll_exterior_report(&before.snapshot, &after.snapshot, &target);
    assert!(report.findings.is_empty(), "{}", report.table());

    let moved = settled_scroll(
        &ctx,
        ScrollSetup {
            inner_offset: Some(180.0),
            sibling_shift: 12.0,
            ..setup
        },
    );
    assert_eq!(moved.outer_offset, before.outer_offset);
    assert_eq!(
        moved.sibling_rect.unwrap().left() - before.sibling_rect.unwrap().left(),
        12.0
    );
    let report = scroll_exterior_report(&before.snapshot, &moved.snapshot, &target);
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.component.contains("Outer sibling")),
        "{}",
        report.table()
    );
}
