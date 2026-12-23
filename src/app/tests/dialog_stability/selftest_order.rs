//! A newly enabled child must be exercised before its parent is reverted.
use super::*;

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
