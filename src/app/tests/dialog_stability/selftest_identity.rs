//! Identity checks for recycled raw ids and ComboBox accessibility names.
use super::probe::{Snapshot, Widget};
use super::*;

fn widget(id: &str, role: accesskit::Role, text: &str, occurrence: usize) -> Widget {
    let id = egui::Id::unique(id);
    Widget {
        id,
        layer: egui::LayerId::background(),
        rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20.0, 20.0)),
        interact: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(20.0, 20.0)),
        enabled: true,
        clickable: true,
        role,
        text: text.into(),
        value: String::new(),
        occurrence,
        state: String::new(),
        selection: false,
        selected: false,
        ancestors: vec![id],
        clipped: false,
    }
}

fn snapshot(widgets: Vec<Widget>, invisible: Vec<Widget>) -> Snapshot {
    Snapshot {
        rect: None,
        widgets,
        invisible,
        hidden: 0,
    }
}

#[test]
fn dialog_stability_selftest_custom_header_text_is_selection_state() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut frames = Vec::new();
    for expanded in [false, false, false, false, false, true] {
        let output = ctx.run_pass(
            Screen {
                size: [800.0, 600.0],
                scale: 1.0,
            }
            .input(Vec::new()),
            |ctx| {
                egui::Window::new("Header state")
                    .id(egui::Id::unique("header_state"))
                    .show(ctx, |ui| {
                        let _ = ui
                            .selectable_label(false, if expanded { "v Group" } else { "> Group" });
                    });
            },
        );
        frames.push(Snapshot::capture(
            &ctx,
            &output,
            egui::Id::unique("header_state"),
        ));
        output.drop_without_applying_deltas();
    }
    let before = frames[4]
        .widgets
        .iter()
        .find(|w| w.text == "> Group")
        .unwrap();
    let after = frames[5].find(before).unwrap();
    assert_eq!(before.id, after.id);
    assert_ne!(
        before.state, after.state,
        "custom expansion changes its semantic label"
    );
}

#[test]
fn dialog_stability_selftest_find_prefers_exact_named_id_then_occurrence() {
    let old = widget("first", accesskit::Role::CheckBox, "Target", 0);
    let mut exact = old.clone();
    exact.occurrence = 1;
    let same_name = widget("second", old.role, "Target", 0);
    let current = snapshot(vec![same_name.clone(), exact], Vec::new());
    assert_eq!(current.find(&old).unwrap().id, old.id);

    let recycled = widget("first", old.role, "Other", 0);
    let current = snapshot(vec![recycled, same_name.clone()], Vec::new());
    assert_eq!(current.find(&old).unwrap().id, same_name.id);
}

#[test]
fn dialog_stability_selftest_find_rejects_recycled_id_when_original_is_clipped() {
    let old = widget("first", accesskit::Role::CheckBox, "Target", 0);
    let recycled = widget("first", old.role, "Other", 0);
    let clipped = widget("second", old.role, "Target", 4);
    let current = snapshot(vec![recycled], vec![clipped]);
    assert!(current.find(&old).is_none());
}

#[test]
fn dialog_stability_selftest_find_allows_changed_text_only_with_same_role_and_no_original_name() {
    let old = widget("first", accesskit::Role::Button, "Old", 0);
    let changed = widget("first", old.role, "New", 0);
    let current = snapshot(vec![changed], Vec::new());
    assert_eq!(current.find(&old).unwrap().text, "New");
    let wrong_role = widget("first", accesskit::Role::CheckBox, "New", 0);
    assert!(snapshot(vec![wrong_role], Vec::new()).find(&old).is_none());
}

fn footer_labels(ctx: &egui::Context, inserted: bool) -> Snapshot {
    let output = ctx.run_pass(
        Screen {
            size: [1000.0, 700.0],
            scale: 1.0,
        }
        .input(Vec::new()),
        |ctx| {
            egui::Window::new("Recycled label identity")
                .id(egui::Id::unique("recycled_label_identity"))
                .fixed_size(egui::vec2(400.0, 300.0))
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Heading");
                    if inserted {
                        ui.label("Inserted");
                    }
                    ui.label("Footer");
                });
        },
    );
    let result = Snapshot::capture(ctx, &output, egui::Id::unique("recycled_label_identity"));
    output.drop_without_applying_deltas();
    result
}

#[test]
fn dialog_stability_selftest_inserted_label_recycles_footer_id_without_hiding_footer_movement() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    for _ in 0..4 {
        footer_labels(&ctx, false);
    }
    let before = footer_labels(&ctx, false);
    let footer = before.widgets.iter().find(|w| w.text == "Footer").unwrap();
    let after = footer_labels(&ctx, true);
    let inserted = after.widgets.iter().find(|w| w.text == "Inserted").unwrap();
    assert_eq!(
        inserted.id, footer.id,
        "real labels must recycle the positional id"
    );
    let current = after
        .find(footer)
        .expect("Footer must match by role/name/occurrence");
    assert_eq!(current.text, "Footer");
    assert_ne!(current.id, footer.id);
    assert!(current.rect.top() - footer.rect.top() > super::probe::EPSILON);

    let mut report = super::probe::Report::default();
    report.stable(
        "identity",
        "screen",
        "footer insertion",
        &before,
        &after,
        1,
        "insert Label",
    );
    assert!(
        report.findings.iter().any(|finding| {
            finding.component == footer.name() && finding.delta[1] > super::probe::EPSILON
        }),
        "{}",
        report.table()
    );
}

fn combo_names(ctx: &egui::Context, selected: &str) -> Snapshot {
    let output = ctx.run_pass(
        Screen {
            size: [1000.0, 700.0],
            scale: 1.0,
        }
        .input(Vec::new()),
        |ctx| {
            egui::Window::new("Identity names")
                .id(egui::Id::unique("identity_names"))
                .fixed_size(egui::vec2(400.0, 300.0))
                .show(ctx, |ui| {
                    let label = ui.label("Format");
                    for index in 0..3 {
                        let response = egui::ComboBox::from_id_salt(index)
                            .selected_text(selected)
                            .show_ui(ui, |_| {})
                            .response;
                        if index == 0 {
                            response.clone().labelled_by(label.id);
                        }
                        if index == 2 {
                            // Exercise the real hover-description naming path.
                            response.on_hover_text(selected);
                        } else {
                            ctx.accesskit_node_builder(response.id, |node| {
                                node.set_label(if index == 1 { "Codec" } else { selected });
                                node.set_value(selected);
                            });
                        }
                    }
                });
        },
    );
    let result = Snapshot::capture(ctx, &output, egui::Id::unique("identity_names"));
    output.drop_without_applying_deltas();
    result
}

#[test]
fn dialog_stability_selftest_combo_names_ignore_value_labels_and_prioritize_labelled_by() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    for _ in 0..4 {
        combo_names(&ctx, "Alpha");
    }
    let before = combo_names(&ctx, "Alpha");
    let after = combo_names(&ctx, "Beta");
    let combos: Vec<_> = before
        .widgets
        .iter()
        .filter(|widget| widget.role == accesskit::Role::ComboBox)
        .collect();
    assert_eq!(combos.len(), 3);
    assert_eq!(
        combos
            .iter()
            .map(|widget| widget.text.as_str())
            .collect::<Vec<_>>(),
        vec!["Format", "Codec", "(unnamed ComboBox)"]
    );
    for combo in combos {
        let current = after
            .find(combo)
            .expect("stable name across selected values");
        assert_eq!(current.name(), combo.name());
        assert_eq!(current.value, "Beta");
        let mut shifted = combo.clone();
        shifted.id = egui::Id::unique("no such combo");
        assert_eq!(after.find(&shifted).unwrap().name(), combo.name());
    }
}

#[test]
fn dialog_stability_selftest_clipped_pressed_control_retains_state() {
    let mut previous = widget("pressed", accesskit::Role::RadioButton, "Destination", 0);
    previous.state = "unchecked".into();
    let mut clipped = previous.clone();
    clipped.interact = egui::Rect::NOTHING;
    clipped.state = "checked".into();
    clipped.clipped = true;
    let current = snapshot(Vec::new(), vec![clipped]);
    assert!(current.find(&previous).is_none());
    assert_eq!(current.find_any(&previous).unwrap().state, "checked");
}

#[test]
fn dialog_stability_selftest_window_layer_transition() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let area = egui::Id::unique("layer_transition");
    for order in [egui::Order::Foreground, egui::Order::Middle] {
        let mut last = None;
        for _ in 0..6 {
            let mut actual = None;
            let output = ctx.run_pass(
                Screen {
                    size: [800.0, 600.0],
                    scale: 1.0,
                }
                .input(Vec::new()),
                |ctx| {
                    actual = egui::Window::new("Layer transition")
                        .id(area)
                        .order(order)
                        .resizable(false)
                        .collapsible(false)
                        .show(ctx, |ui| {
                            ui.label("Layer body");
                        })
                        .map(|shown| shown.response.rect);
                },
            );
            let snapshot = Snapshot::capture(&ctx, &output, area);
            // Headless fixture has no renderer to apply texture uploads/frees.
            output.drop_without_applying_deltas();
            if snapshot.marker("Layer body") {
                let observed = snapshot.rect.unwrap();
                let actual = actual.unwrap();
                for difference in [
                    observed.left() - actual.left(),
                    observed.top() - actual.top(),
                    observed.width() - actual.width(),
                    observed.height() - actual.height(),
                ] {
                    assert!(difference.abs() <= probe::EPSILON);
                }
                assert!(
                    snapshot
                        .widgets
                        .iter()
                        .all(|w| w.layer == egui::LayerId::new(order, area))
                );
            }
            last = Some(snapshot);
        }
        assert!(
            last.unwrap().marker("Layer body"),
            "current Window layer must be observed"
        );
    }
}
