//! Independent model/Response evidence for the stage 2 observation paths.
use super::probe::{Report, Snapshot};
use super::*;

#[test]
fn dialog_stability_selftest_cumulative_checkbox_has_explicit_witness() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    let mut stage = 2;
    let mut draw = |events| {
        let mut actual = [egui::Rect::NOTHING; 3];
        let output = ctx.run_pass(
            Screen {
                size: [800.0, 600.0],
                scale: 1.0,
            }
            .input(events),
            |ctx| {
                egui::Window::new("Cumulative choice")
                    .id(egui::Id::unique("cumulative_choice"))
                    .default_pos(egui::pos2(60.0, 40.0))
                    .show(ctx, |ui| {
                        for (index, label) in ["Edits", "AI", "Display"].into_iter().enumerate() {
                            let mut included = index <= stage;
                            let response = ui.checkbox(&mut included, label);
                            actual[index] = response.rect;
                            if response.clicked() {
                                stage = index;
                            }
                        }
                    });
            },
        );
        let snapshot = Snapshot::capture(&ctx, &output, egui::Id::unique("cumulative_choice"));
        output.drop_without_applying_deltas();
        (snapshot, actual)
    };
    for _ in 0..4 {
        draw(Vec::new());
    }
    let (before, actual_before) = draw(Vec::new());
    let target = before.widgets.iter().find(|w| w.text == "Edits").unwrap();
    let witness = before.widgets.iter().find(|w| w.text == "AI").unwrap();
    let point = target.interact.center();
    draw(vec![egui::Event::PointerMoved(point)]);
    draw(vec![super::pointer(point, true)]);
    draw(vec![super::pointer(point, false)]);
    let (after, actual_after) = draw(Vec::new());
    drop(draw);
    assert_eq!(
        stage, 0,
        "the model must change although Edits stays included"
    );
    assert_eq!(actual_before, actual_after);
    assert_eq!(after.find(target).unwrap().state, target.state);
    assert_ne!(after.find(witness).unwrap().state, witness.state);
    assert!(
        (after.find(target).unwrap().rect.min - actual_after[0].min).length() <= probe::EPSILON
    );
    let mut report = Report::default();
    report.compare(
        "cumulative",
        "screen",
        "3",
        &target.name(),
        target.rect,
        after.find(target).unwrap().rect,
        true,
        1,
        "click Edits; observe AI",
    );
    assert!(report.findings.is_empty(), "{}", report.table());
}

#[test]
fn dialog_stability_selftest_virtual_rows_scroll_without_offscreen_nodes() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    ctx.all_styles_mut(|style| style.animation_time = 0.0);
    let draw = |events| {
        let mut offset = egui::Vec2::ZERO;
        let mut actual_window = egui::Rect::NOTHING;
        let output = ctx.run_pass(
            Screen {
                size: [800.0, 600.0],
                scale: 1.0,
            }
            .input(events),
            |ctx| {
                actual_window = egui::Window::new("Virtual rows")
                    .id(egui::Id::unique("virtual_rows"))
                    .default_pos(egui::pos2(60.0, 40.0))
                    .fixed_size(egui::vec2(340.0, 260.0))
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        super::instant_accessibility_scroll(ui);
                        ui.label("Outside");
                        let scroll = egui::ScrollArea::vertical()
                            .max_height(120.0)
                            .auto_shrink([false, false])
                            .show_rows(ui, 20.0, 100, |ui, range| {
                                for row in range {
                                    ui.label(format!("Row {row}"));
                                }
                            });
                        offset = scroll.state.unclamped_offset();
                        ui.label("Footer");
                    })
                    .unwrap()
                    .response
                    .rect;
            },
        );
        let snapshot = Snapshot::capture(&ctx, &output, egui::Id::unique("virtual_rows"));
        output.drop_without_applying_deltas();
        (snapshot, offset, actual_window)
    };
    for _ in 0..4 {
        draw(Vec::new());
    }
    let (before, old_offset, old_window) = draw(Vec::new());
    assert!(!before.scroll_bodies().is_empty());
    assert!(
        !before
            .widgets
            .iter()
            .chain(&before.invisible)
            .any(|w| w.text == "Row 99")
    );
    let target = before.widgets.iter().find(|w| w.text == "Row 0").unwrap();
    draw(vec![egui::Event::AccessKitActionRequest(
        accesskit::ActionRequest {
            action: accesskit::Action::ScrollDown,
            target_node: target.id.accesskit_id(),
            target_tree: accesskit::TreeId::ROOT,
            data: None,
        },
    )]);
    for _ in 0..4 {
        draw(Vec::new());
    }
    let (after, offset, window) = draw(Vec::new());
    assert!(
        offset.y - old_offset.y > probe::EPSILON,
        "real ScrollArea offset must change"
    );
    assert_eq!(old_window, window);
    let roots = before.moving_roots(&after, target);
    assert!(!roots.is_empty());
    let mut report = Report::default();
    report.stable(
        "virtual",
        "screen",
        "scroll exterior",
        &super::outside_scroll(&before, &roots),
        &super::outside_scroll(&after, &roots),
        1,
        "ScrollDown",
    );
    assert!(report.findings.is_empty(), "{}", report.table());
    let (idle, _, _) = draw(Vec::new());
    report.stable(
        "virtual",
        "screen",
        "1",
        &after,
        &idle,
        2,
        "idle at scrolled position",
    );
    assert!(report.findings.is_empty(), "{}", report.table());
}
