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

fn scroll_snapshot(ctx: &egui::Context, offset: Option<f32>, events: Vec<egui::Event>) -> Snapshot {
    crate::ui_dialogs::clear_dialog_stability_scroll(ctx);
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
                .fixed_size(egui::vec2(340.0, 240.0))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Outside");
                    let mut content_id = None;
                    let mut scroll = egui::ScrollArea::vertical()
                        .max_height(75.0)
                        .auto_shrink([false, false]);
                    if let Some(offset) = offset {
                        scroll = scroll.vertical_scroll_offset(offset);
                    }
                    let scroll = scroll.show(ui, |ui| {
                        content_id = Some(ui.unique_id());
                        for _ in 0..12 {
                            ui.horizontal(|ui| {
                                ui.label("Inside");
                                ui.checkbox(&mut false, "Duplicate");
                            });
                        }
                    });
                    crate::ui_dialogs::record_dialog_stability_scroll(
                        ctx,
                        crate::ui_dialogs::ScrollRecord {
                            content_id: content_id.unwrap(),
                            state_id: scroll.id,
                            offset: scroll.state.unclamped_offset(),
                        },
                    );
                    ui.label("Footer");
                });
        },
    );
    let snapshot = Snapshot::capture(ctx, &output, egui::Id::unique("scroll_probe_selftest"));
    output.drop_without_applying_deltas();
    snapshot
}

#[test]
fn dialog_stability_selftest_clipped_occurrences_and_scroll_ownership_survive_scrolling() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    for _ in 0..4 {
        scroll_snapshot(&ctx, Some(0.0), Vec::new());
    }
    let before = scroll_snapshot(&ctx, Some(0.0), Vec::new());
    assert_eq!(before.scroll_positions.len(), 1);
    assert_eq!(before.scroll_positions[0].1.y, 0.0);
    for _ in 0..4 {
        scroll_snapshot(&ctx, Some(180.0), Vec::new());
    }
    let after = scroll_snapshot(&ctx, Some(180.0), Vec::new());
    assert!(after.scroll_positions[0].1.y > 0.0);
    let all: Vec<_> = after.widgets.iter().chain(&after.invisible).collect();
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
            .invisible
            .iter()
            .any(|w| w.text == "Duplicate" && w.occurrence == 0)
    );
    assert!(
        after
            .widgets
            .iter()
            .any(|w| w.text == "Duplicate" && w.occurrence > 0)
    );
    for widget in all {
        match widget.text.as_str() {
            "Inside" | "Duplicate" => assert_eq!(widget.scroll_ancestors.len(), 1),
            "Outside" | "Footer" => assert!(widget.scroll_ancestors.is_empty()),
            _ => {}
        }
    }
}

#[test]
fn dialog_stability_selftest_scroll_into_view_reveals_clipped_choice_and_keeps_exterior_stable() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    for _ in 0..4 {
        scroll_snapshot(&ctx, Some(0.0), Vec::new());
    }
    let before = scroll_snapshot(&ctx, None, Vec::new());
    let target = before
        .invisible
        .iter()
        .find(|w| {
            w.role == accesskit::Role::CheckBox && w.text == "Duplicate" && w.occurrence == 11
        })
        .expect("last duplicate must initially be clipped")
        .clone();
    assert_eq!(target.scroll_ancestors.len(), 1);
    let exterior = super::outside_scroll(&before, &target.scroll_ancestors);
    assert!(exterior.widgets.iter().any(|w| w.text == "Outside"));
    assert!(exterior.widgets.iter().any(|w| w.text == "Footer"));
    let event = egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::ScrollIntoView,
        target_node: target.id.accesskit_id(),
        target_tree: accesskit::TreeId::ROOT,
        data: None,
    });
    // Only the accessibility request moves the content. Subsequent passes use
    // persisted egui scroll state, without injecting a forced offset.
    let mut current = scroll_snapshot(&ctx, None, vec![event]);
    let mut report = Report::default();
    for frame in 0..=4 {
        let now = super::outside_scroll(&current, &target.scroll_ancestors);
        report.stable(
            "probe",
            "screen",
            "scroll exterior",
            &exterior,
            &now,
            frame,
            "ScrollIntoView",
        );
        if frame < 4 {
            current = scroll_snapshot(&ctx, None, Vec::new());
        }
    }
    assert!(report.findings.is_empty(), "{}", report.table());
    let revealed = current
        .widgets
        .iter()
        .find(|w| w.name() == target.name())
        .expect("ScrollIntoView must reveal Duplicate#11 after four settling frames");
    assert_eq!(revealed.id, target.id);
    assert!((revealed.rect.top() - target.rect.top()).abs() > super::probe::EPSILON);
    assert_eq!(before.scroll_positions.len(), 1);
    assert_eq!(current.scroll_positions.len(), 1);
    assert_eq!(current.scroll_positions[0].0, before.scroll_positions[0].0);
    assert!(current.scroll_positions[0].1.y > before.scroll_positions[0].1.y);
    assert_ne!(current.scroll_positions, before.scroll_positions);
}
