use super::*;

/// All widgets fit the inset, and every new row starts at its left edge.
pub(crate) fn assert_wrapped_rows(rects: &[egui::Rect], parent: egui::Rect, indent: f32) {
    assert!(!rects.is_empty());
    let left = parent.left() + indent;
    let mut row_y = f32::NEG_INFINITY;
    let mut rows = 0;
    for rect in rects {
        assert!(rect.left() >= left - 0.5, "{rect:?}, left={left}");
        assert!(rect.right() <= parent.right() + 0.5, "{rect:?}, {parent:?}");
        if (rect.center().y - row_y).abs() > 0.5 {
            assert!((rect.left() - left).abs() <= 0.5, "row {rows}: {rect:?}");
            row_y = rect.center().y;
            rows += 1;
        }
    }
    assert!(rows >= 2, "fixture must wrap: {rects:?}");
}

#[test]
fn indented_wrapped_1095_rows_bounds_height_return_and_ids() {
    let draw = |old: bool| {
        let ctx = egui::Context::default();
        let mut parent = egui::Rect::NOTHING;
        let mut rects = Vec::new();
        let mut ids = Vec::new();
        let mut after = egui::Rect::NOTHING;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(180.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                parent = ui.available_rect_before_wrap();
                rects.clear();
                ids.clear();
                let mut contents = |ui: &mut egui::Ui| {
                    for _ in 0..10 {
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(50.0, 18.0), egui::Sense::click());
                        rects.push(rect);
                        ids.push(response.id);
                    }
                    1095
                };
                let result = if old {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(14.0);
                        contents(ui)
                    })
                } else {
                    indented_wrapped(ui, 14.0, contents)
                };
                assert_eq!(result.inner, 1095);
                after = ui
                    .allocate_exact_size(egui::vec2(50.0, 18.0), egui::Sense::hover())
                    .0;
            },
        );
        crate::egui_output::discard_headless_output(output);
        (parent, rects, ids, after)
    };
    let (parent, rects, ids, after) = draw(false);
    assert_wrapped_rows(&rects, parent, 14.0);
    let last_bottom = rects.iter().map(|rect| rect.bottom()).fold(0.0, f32::max);
    assert!(
        after.top() > last_bottom,
        "after={after:?}, last={last_bottom}"
    );

    // Negative control: the released shape puts later rows at the parent edge.
    let (old_parent, old_rects, old_ids, _) = draw(true);
    assert_eq!(ids, old_ids, "same child depth and auto-ID allocation");
    assert!((rects[0].left() - old_rects[0].left()).abs() <= 0.5);
    let second_row = old_rects
        .iter()
        .find(|rect| rect.top() > old_rects[0].bottom())
        .unwrap();
    assert!((second_row.left() - old_parent.left()).abs() <= 0.5);
    assert!((second_row.left() - rects[0].left()).abs() > 0.5);
}

#[test]
fn indented_wrapped_1095_tiny_parent_and_negative_indent_keep_nonnegative_width() {
    for indent in [72.0, -12.0] {
        let ctx = egui::Context::default();
        let mut parent = egui::Rect::NOTHING;
        let mut child = egui::Rect::NOTHING;
        let mut response = egui::Rect::NOTHING;
        let mut rects = Vec::new();
        let mut after = egui::Rect::NOTHING;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(40.0, 1200.0),
                )),
                ..Default::default()
            },
            |ui| {
                parent = ui.available_rect_before_wrap();
                rects.clear();
                response = indented_wrapped(ui, indent, |ui| {
                    child = ui.max_rect();
                    assert!(child.width() >= 0.0, "{child:?}");
                    rects.push(
                        ui.add(egui::Label::new("Long wrapped label at a tiny width").wrap())
                            .rect,
                    );
                    for label in ["one", "two", "three"] {
                        rects.push(ui.button(label).rect);
                    }
                })
                .response
                .rect;
                after = ui.label("after").rect;
            },
        );
        crate::egui_output::discard_headless_output(output);
        assert!((parent.width() - 40.0).abs() <= 0.5, "{parent:?}");
        let expected_left = parent.left() + indent.max(0.0);
        assert!((child.left() - expected_left).abs() <= 0.5);
        assert!((response.left() - expected_left).abs() <= 0.5);
        if indent > parent.width() {
            assert_eq!(child.width(), 0.0);
        }
        assert_eq!(rects.len(), 4);
        for rect in &rects {
            assert!(rect.left() >= parent.left() - 0.5, "{rect:?}, {parent:?}");
        }
        let last_bottom = rects.iter().map(|rect| rect.bottom()).fold(0.0, f32::max);
        assert!(
            after.top() > last_bottom,
            "after={after:?}, last={last_bottom}"
        );
    }
}

#[test]
fn indented_wrapped_1095_long_label_uses_inset_for_text_wrap() {
    for old in [true, false] {
        let ctx = egui::Context::default();
        let mut parent = egui::Rect::NOTHING;
        let mut label = egui::Rect::NOTHING;
        let mut after = egui::Rect::NOTHING;
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(180.0, 400.0),
                )),
                ..Default::default()
            },
            |ui| {
                parent = ui.available_rect_before_wrap();
                let contents = |ui: &mut egui::Ui| {
                    ui.add(egui::Label::new("Place: a long operation name ".repeat(8)).wrap())
                        .rect
                };
                label = if old {
                    ui.horizontal_wrapped(|ui| {
                        ui.add_space(12.0);
                        contents(ui)
                    })
                    .inner
                } else {
                    indented_wrapped(ui, 12.0, contents).inner
                };
                assert!(label.height() > ui.spacing().interact_size.y * 2.0);
                after = ui.label("after").rect;
            },
        );
        crate::egui_output::discard_headless_output(output);
        let expected_left = parent.left() + if old { 0.0 } else { 12.0 };
        assert!((label.left() - expected_left).abs() <= 0.5, "{label:?}");
        assert!(label.right() <= parent.right() + 0.5);
        assert!(after.top() > label.bottom());
    }
}
