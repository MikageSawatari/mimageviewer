//! A newly enabled child must be exercised before its parent is reverted.
use super::*;

#[test]
fn dialog_stability_selftest_newly_enabled_clipped_choice_precedes_reverting_visible_choice() {
    clipped_child_precedes_revert(false);
}

#[test]
fn dialog_stability_selftest_newly_added_clipped_choice_precedes_reverting_visible_choice() {
    clipped_child_precedes_revert(true);
}

fn clipped_child_precedes_revert(conditional: bool) {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    let area = egui::Id::unique(("clipped_choice_order", conditional));
    let mut enabled = false;
    let mut child = false;
    let mut tick = |events| {
        let output = ctx.run_pass(
            Screen {
                size: [900., 700.],
                scale: 1.,
            }
            .input(events),
            |ctx| {
                egui::Window::new("Clipped order")
                    .id(area)
                    .fixed_size([400., 220.])
                    .show(ctx, |ui| {
                        // C is earlier in the widget order and would disable/remove B again.
                        ui.radio_value(&mut enabled, false, "C");
                        ui.radio_value(&mut enabled, true, "A");
                        egui::ScrollArea::vertical()
                            .id_salt("clipped_child")
                            .max_height(80.)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for row in 0..40 {
                                    ui.label(format!("filler {row}"));
                                }
                                if enabled || !conditional {
                                    ui.add_enabled(enabled, egui::Checkbox::new(&mut child, "B"));
                                }
                            });
                    });
            },
        );
        let snapshot = probe::Snapshot::capture(&ctx, &output, area);
        output.drop_without_applying_deltas();
        snapshot
    };
    tick(Vec::new());
    let initial = tick(Vec::new());
    let choices = [
        Choice::click(accesskit::Role::RadioButton, "A"),
        Choice::click(accesskit::Role::RadioButton, "C"),
        Choice::click(accesskit::Role::CheckBox, "B"),
    ];
    let candidates = |snapshot: &probe::Snapshot| {
        snapshot
            .widgets
            .iter()
            .map(|widget| (widget, false))
            .chain(snapshot.invisible.iter().map(|widget| (widget, true)))
            .filter(|(widget, _)| {
                widget.enabled && choices.iter().any(|choice| widget.matches(choice))
            })
            .map(|(widget, hidden)| (widget.clone(), hidden))
            .collect::<Vec<_>>()
    };
    let previous: HashSet<_> = candidates(&initial)
        .iter()
        .map(|(widget, _)| widget.name())
        .collect();
    let a = initial
        .widgets
        .iter()
        .find(|widget| widget.text == "A")
        .unwrap();
    let point = a.interact.center();
    tick(vec![egui::Event::PointerMoved(point), pointer(point, true)]);
    tick(vec![pointer(point, false)]);
    let changed = tick(Vec::new());
    let mut next = candidates(&changed);
    next.sort_by_key(|(widget, hidden)| candidate_priority(widget, *hidden, &previous));
    assert_eq!(
        next[0].0.text, "B",
        "newly enabled clipped B must precede visible C"
    );
    assert!(
        next[0].1,
        "B must still require scrolling, rather than accidentally being visible"
    );
    let hidden_b = next[0].0.clone();
    let mut scrolled = tick(vec![scroll_event(hidden_b.id)]);
    for _ in 0..4 {
        scrolled = tick(Vec::new());
    }
    let b = scrolled
        .widgets
        .iter()
        .find(|widget| widget.text == "B" && widget.enabled)
        .expect("ScrollIntoView must reveal B before C is pressed")
        .clone();
    let mut after_scroll = candidates(&scrolled);
    // Scrolling is not an operation and must retain the pre-A enabled set.
    after_scroll.sort_by_key(|(widget, hidden)| candidate_priority(widget, *hidden, &previous));
    assert_eq!(after_scroll[0].0.text, "B");
    let point = b.interact.center();
    tick(vec![egui::Event::PointerMoved(point), pointer(point, true)]);
    tick(vec![pointer(point, false)]);
    let pressed = tick(Vec::new());
    assert_ne!(
        pressed
            .widgets
            .iter()
            .find(|widget| widget.text == "B")
            .unwrap()
            .state,
        b.state,
        "B must actually change state before the reverting control is used"
    );
    let c = pressed
        .widgets
        .iter()
        .find(|widget| widget.text == "C")
        .unwrap();
    let point = c.interact.center();
    tick(vec![egui::Event::PointerMoved(point), pointer(point, true)]);
    tick(vec![pointer(point, false)]);
    let reverted = tick(Vec::new());
    assert!(
        !reverted
            .widgets
            .iter()
            .chain(&reverted.invisible)
            .any(|widget| widget.text == "B" && widget.enabled),
        "C must really disable/remove B, making the tested order necessary"
    );
}

#[test]
fn dialog_stability_selftest_scroll_position_ignores_added_clipped_rows() {
    let root = egui::Id::unique("position-root");
    let row = egui::Id::unique("position-row");
    let other = egui::Id::unique("position-other");
    let before = [(root, egui::vec2(0.0, -20.0))];
    let with_row = [
        (root, egui::vec2(0.0, -20.0)),
        (row, egui::vec2(0.0, 400.0)),
    ];
    assert!(same_position(&before, &with_row));
    assert!(same_position(&with_row, &before));
    assert!(!same_position(&before, &[(root, egui::vec2(0.0, -21.0))]));
    assert!(!same_position(&before, &[(other, egui::vec2(0.0, -20.0))]));
    assert!(same_position(&[], &[]));
    assert!(!same_position(&before, &[]));
}

#[test]
fn dialog_stability_selftest_newly_enabled_choice_has_priority() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|s| s.animation_time = 0.0);
    let area = egui::Id::unique("choice_order_selftest");
    let mut show_page = false;
    let mut child = false;
    let mut tick = |events| {
        let output = ctx.run_pass(
            Screen {
                size: [900.0, 700.0],
                scale: 1.0,
            }
            .input(events),
            |ctx| {
                egui::Window::new("Order").id(area).show(ctx, |ui| {
                    ui.radio_value(&mut show_page, false, "List");
                    ui.radio_value(&mut show_page, true, "Page");
                    ui.add_enabled_ui(show_page, |ui| {
                        ui.checkbox(&mut child, "Child");
                    });
                });
            },
        );
        let snapshot = probe::Snapshot::capture(&ctx, &output, area);
        output.drop_without_applying_deltas();
        snapshot
    };
    let _ = tick(Vec::new());
    let initial = tick(Vec::new());
    let choices = [
        Choice::click(accesskit::Role::RadioButton, "List"),
        Choice::click(accesskit::Role::RadioButton, "Page"),
        Choice::click(accesskit::Role::CheckBox, "Child"),
    ];
    let candidates = |snapshot: &probe::Snapshot| {
        snapshot
            .widgets
            .iter()
            .filter(|w| w.enabled)
            .filter_map(|w| {
                choices
                    .iter()
                    .find(|c| w.matches(c))
                    .map(|c| (w.clone(), c))
            })
            .collect::<Vec<_>>()
    };
    let mut first = candidates(&initial);
    let previous = first.iter().map(|(w, _)| w.name()).collect();
    prioritize_candidates(&mut first, &HashSet::new());
    assert_eq!(first[0].0.text, "Page");
    let point = first[0].0.interact.center();
    tick(vec![egui::Event::PointerMoved(point)]);
    tick(vec![pointer(point, true)]);
    tick(vec![pointer(point, false)]);
    let changed = tick(Vec::new());
    let old_list = initial.widgets.iter().find(|w| w.text == "List").unwrap();
    let new_list = changed.widgets.iter().find(|w| w.text == "List").unwrap();
    assert_ne!(
        action_key(old_list),
        action_key(new_list),
        "changed selection must be eligible for another examination"
    );
    let mut next = candidates(&changed);
    assert!(next.iter().any(|(w, _)| w.text == "List" && !w.selected));
    prioritize_candidates(&mut next, &previous);
    assert_eq!(next[0].0.text, "Child");
    let point = next[0].0.interact.center();
    tick(vec![egui::Event::PointerMoved(point)]);
    tick(vec![pointer(point, true)]);
    tick(vec![pointer(point, false)]);
    let final_frame = tick(Vec::new());
    assert_ne!(
        final_frame
            .widgets
            .iter()
            .find(|w| w.text == "Child")
            .unwrap()
            .state,
        next[0].0.state
    );
}
