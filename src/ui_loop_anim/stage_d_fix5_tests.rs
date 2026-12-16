use super::*;
use crate::test_ui::scroll_layout::ScrollLayout;
use egui_kittest::kittest::Queryable;

#[derive(Default)]
struct PopupState {
    ids: [Option<egui::Id>; 2],
    menus: [Option<ScrollLayout>; 2],
    body: Option<ScrollLayout>,
}

fn popup_harness(
    close_behavior: egui::PopupCloseBehavior,
) -> egui_kittest::Harness<'static, PopupState> {
    crate::test_ui::builder()
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::keyboard_input::install_popup_escape_policy(ctx);
        })
        .with_size(egui::vec2(700.0, 600.0))
        .build_ui_state(
            move |ui, state: &mut PopupState| {
                let layer = modal_layer();
                egui::Area::new(layer.id)
                    .order(layer.order)
                    .fixed_pos(ui.ctx().content_rect().min)
                    .movable(false)
                    .show(ui.ctx(), |ui| {
                        ui.set_min_size(egui::vec2(680.0, 580.0));
                        ui.horizontal(|ui| {
                            for (index, label) in
                                ["最初のpopup", "別のpopup"].into_iter().enumerate()
                            {
                                let button = ui.button(label);
                                state.ids[index] = Some(button.id.with("popup"));
                                let shown = egui::Popup::menu(&button)
                                    .close_behavior(close_behavior)
                                    .show(|ui| {
                                        let scroll = egui::ScrollArea::vertical()
                                            .id_salt(("fix5_popup_scroll", index))
                                            .max_height(120.0)
                                            .show(ui, |ui| {
                                                for row in 0..60 {
                                                    ui.label(format!("popup {index} の行 {row}"));
                                                }
                                            });
                                        ScrollLayout::from_output(&scroll)
                                    });
                                state.menus[index] = shown.as_ref().map(|shown| shown.inner);
                                // Exercise the production owner with exactly the
                                // live return value that disappears on Toggle-close.
                                own_popup(ui.ctx(), &button, shown.is_some());
                            }
                        });
                        let body = egui::ScrollArea::vertical()
                            .id_salt("fix5_body_scroll")
                            .max_height(350.0)
                            .show(ui, |ui| {
                                for row in 0..100 {
                                    ui.label(format!("本文の行 {row}"));
                                }
                            });
                        state.body = Some(ScrollLayout::from_output(&body));
                    });
            },
            PopupState::default(),
        )
}

fn line_notch(harness: &mut egui_kittest::Harness<'_, PopupState>, index: usize) {
    let viewport = harness.state().menus[index]
        .expect("source popup is open")
        .inner;
    harness.event(egui::Event::PointerMoved(viewport.center()));
    harness.run_steps(1);
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -1.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(1);
    assert!(harness.state().menus[index].unwrap().offset.y > 0.0);
}

fn assert_idle_body_does_not_move(harness: &mut egui_kittest::Harness<'_, PopupState>) {
    let before = harness.state().body.unwrap();
    harness.event(egui::Event::PointerMoved(before.inner.center()));
    harness.run_steps(20);
    assert_eq!(
        harness.state().body.unwrap().offset,
        before.offset,
        "a popup's smoothing tail must not reach the body ScrollArea"
    );
}

#[test]
fn stage_d_popup_toggle_close_ends_tail_before_body_scroll() {
    let mut harness = popup_harness(egui::PopupCloseBehavior::CloseOnClickOutside);
    harness.run_steps(3);
    harness.get_by_label("最初のpopup").click();
    harness.run_steps(3);
    line_notch(&mut harness, 0);
    harness.get_by_label("最初のpopup").click();
    harness.run_steps(1);
    assert!(egui::Popup::current_open_id_for(&harness.ctx, egui::ViewportId::ROOT).is_none());
    assert_idle_body_does_not_move(&mut harness);
}

#[test]
fn stage_d_popup_replacement_ends_previous_tail_before_new_owner_scrolls() {
    let labels = ["最初のpopup", "別のpopup"];
    for source in [0, 1] {
        // Exercise both draw orders. Do not let an outside-click dismissal
        // close the old owner first and mask the Memory replacement boundary.
        let mut harness = popup_harness(egui::PopupCloseBehavior::IgnoreClicks);
        harness.run_steps(3);
        harness.get_by_label(labels[source]).click();
        harness.run_steps(3);
        line_notch(&mut harness, source);
        let target = 1 - source;
        harness.get_by_label(labels[target]).click();
        harness.run_steps(1);
        assert_eq!(
            egui::Popup::current_open_id_for(&harness.ctx, egui::ViewportId::ROOT),
            harness.state().ids[target]
        );
        let before = harness.state().menus[target].expect("replacement popup is open");
        harness.event(egui::Event::PointerMoved(before.inner.center()));
        harness.run_steps(20);
        assert_eq!(
            harness.state().menus[target].unwrap().offset,
            before.offset,
            "the previous popup's tail must not scroll its replacement"
        );
        harness.get_by_label(labels[target]).click();
        harness.run_steps(1);
        assert_idle_body_does_not_move(&mut harness);
    }
}

fn count_text(shape: &egui::Shape, text: &str) -> usize {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().map(|shape| count_text(shape, text)).sum(),
        egui::Shape::Text(shape) => usize::from(shape.galley.job.text == text),
        _ => 0,
    }
}

#[test]
fn stage_d_status_has_one_elided_tooltip_and_none_for_short_notice() {
    for (notice, expected) in [
        ("短い通知", 0),
        (
            "マスクの処理結果の長い通知です。省略された全文は標準のtooltip一つだけで表示されます。",
            1,
        ),
    ] {
        let mut harness = crate::test_ui::builder()
            .with_context_setup(|ctx| {
                crate::ui_fonts::configure_fonts(ctx);
                ctx.all_styles_mut(|style| {
                    style.interaction.tooltip_delay = 0.0;
                    style.interaction.tooltip_grace_time = 0.0;
                    style.interaction.show_tooltips_only_when_still = false;
                });
            })
            .with_size(egui::vec2(600.0, 400.0))
            .build_ui_state(
                move |ui, tooltip_count: &mut usize| {
                    ui.scope_builder(
                        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
                            egui::pos2(20.0, 20.0),
                            egui::vec2(200.0, 25.0),
                        )),
                        |ui| editing_status(ui, false, notice),
                    );
                    let layers: Vec<_> = ui.ctx().memory(|m| {
                        m.layer_ids()
                            .filter(|layer| layer.order == egui::Order::Tooltip)
                            .collect()
                    });
                    *tooltip_count = ui.ctx().graphics(|graphics| {
                        layers
                            .iter()
                            .filter_map(|layer| graphics.get(*layer))
                            .flat_map(|list| list.all_entries())
                            .map(|shape| count_text(&shape.shape, notice))
                            .sum()
                    });
                },
                0,
            );
        harness.run_steps(3);
        let rect = harness.get_by_label(notice).rect();
        harness.event(egui::Event::PointerMoved(rect.center()));
        harness.run_steps(8);
        assert_eq!(*harness.state(), expected, "{notice}");
    }
}
