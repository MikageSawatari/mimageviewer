use super::*;
use crate::test_ui::scroll_layout::ScrollLayout;
use egui_kittest::kittest::Queryable;

#[derive(Default)]
struct PopupState {
    ids: [Option<egui::Id>; 2],
    menus: [Option<ScrollLayout>; 2],
    body: Option<ScrollLayout>,
    hide_popups: bool,
    footer_combo: bool,
    ratio: usize,
    incoming_smooth: egui::Vec2,
}

fn popup_harness(
    close_behavior: egui::PopupCloseBehavior,
) -> egui_kittest::Harness<'static, PopupState> {
    crate::test_ui::builder()
        // A click uses press/release passes. At the old 0.25s default the
        // queued Line delta was already exhausted before either boundary.
        .with_step_dt(1.0 / 60.0)
        .with_context_setup(|ctx| {
            crate::ui_fonts::configure_fonts(ctx);
            crate::keyboard_input::install_popup_escape_policy(ctx);
        })
        .with_size(egui::vec2(700.0, 600.0))
        .build_ui_state(
            move |ui, state: &mut PopupState| {
                state.incoming_smooth = ui.ctx().input(|input| input.smooth_scroll_delta);
                let wheel = panel_wheel_input(ui.ctx());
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
                                if state.hide_popups {
                                    continue;
                                }
                                let button = ui.button(label);
                                state.ids[index] = Some(button.id.with("popup"));
                                let shown = egui::Popup::menu(&button)
                                    .close_behavior(close_behavior)
                                    .show(|ui| {
                                        let scroll = egui::ScrollArea::vertical()
                                            .id_salt(("fix6_popup_scroll", index))
                                            .max_height(120.0)
                                            .show(ui, |ui| {
                                                for row in 0..60 {
                                                    ui.label(format!("popup {index} の行 {row}"));
                                                }
                                            });
                                        ScrollLayout::from_output(&scroll)
                                    });
                                state.menus[index] = shown.as_ref().map(|shown| shown.inner);
                                own_popup(ui.ctx(), &button, shown.is_some());
                            }
                        });
                        let body = egui::ScrollArea::vertical()
                            .id_salt("fix6_body_scroll")
                            .scroll_source(wheel.scroll_source())
                            .max_height(350.0)
                            // Match the production fixed panel. ScrollAreaOutput
                            // reports the pre-auto-shrink inner rect; shrinking to
                            // the short labels would leave its center/right side
                            // outside the actual end-pass wheel hit rectangle.
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for row in 0..100 {
                                    ui.label(format!("本文の行 {row}"));
                                }
                            });
                        state.body = Some(ScrollLayout::from_output(&body));
                        // This real production ComboBox is deliberately drawn only
                        // AFTER the body has had its opportunity to consume input.
                        if state.footer_combo {
                            choice(
                                ui,
                                "フッターの比率",
                                &mut state.ratio,
                                &[(0, "元の比率"), (1, "正方形"), (2, "横長")],
                            );
                        }
                    });
                finish_panel_wheel_input(ui.ctx(), wheel);
            },
            PopupState::default(),
        )
}

fn wheel_event() -> egui::Event {
    egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0.0, -1.0),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    }
}

fn click(harness: &mut egui_kittest::Harness<'_, PopupState>, label: &str) {
    let pos = harness.get_by_label(label).rect().center();
    harness.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        harness.run_steps(1);
    }
}

fn line_notch(harness: &mut egui_kittest::Harness<'_, PopupState>, index: usize) {
    let viewport = harness.state().menus[index]
        .expect("source popup is open")
        .inner;
    harness.event(egui::Event::PointerMoved(viewport.center()));
    harness.run_steps(1);
    harness.event(wheel_event());
    harness.run_steps(1);
    assert!(harness.state().menus[index].unwrap().offset.y > 0.0);
}

fn open_source(index: usize) -> egui_kittest::Harness<'static, PopupState> {
    let mut h = popup_harness(egui::PopupCloseBehavior::IgnoreClicks);
    h.run_steps(3);
    click(&mut h, ["最初のpopup", "別のpopup"][index]);
    h.run_steps(3);
    line_notch(&mut h, index);
    h
}

// The same timing as two click passes plus moving to the body. This control
// proves the boundary is reached while the smoothing tail is still alive.
fn assert_same_timing_keeps_popup_tail(index: usize) {
    let mut h = open_source(index);
    let first = h.state().menus[index].unwrap().offset.y;
    h.run_steps(3);
    assert!(
        h.state().incoming_smooth.y < -0.1,
        "the boundary timing must still have a real queued wheel delta"
    );
    assert!(
        h.state().menus[index].unwrap().offset.y > first + 1.0,
        "the unchanged popup must still receive the queued Line remainder"
    );
}

fn assert_idle_body_does_not_move(h: &mut egui_kittest::Harness<'_, PopupState>) {
    let before = h.state().body.unwrap();
    h.event(egui::Event::PointerMoved(egui::pos2(
        before.inner.right() - 20.0,
        before.inner.center().y,
    )));
    h.run_steps(20);
    assert_eq!(
        h.state().body.unwrap().offset,
        before.offset,
        "a popup's tail must never reach the body ScrollArea"
    );
}

#[test]
fn stage_d_popup_toggle_close_ends_tail_before_body_scroll() {
    assert_same_timing_keeps_popup_tail(0);
    let mut h = open_source(0);
    click(&mut h, "最初のpopup");
    assert!(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_none());
    assert_idle_body_does_not_move(&mut h);
}

#[test]
fn stage_d_popup_replacement_ends_previous_tail_before_new_owner_scrolls() {
    for source in [0, 1] {
        assert_same_timing_keeps_popup_tail(source);
        let mut h = open_source(source);
        let target = 1 - source;
        click(&mut h, ["最初のpopup", "別のpopup"][target]);
        assert_eq!(
            egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT),
            h.state().ids[target]
        );
        let before = h.state().menus[target].unwrap();
        h.event(egui::Event::PointerMoved(before.inner.center()));
        h.run_steps(20);
        assert_eq!(h.state().menus[target].unwrap().offset, before.offset);
        click(&mut h, ["最初のpopup", "別のpopup"][target]);
        assert_idle_body_does_not_move(&mut h);
    }
}

#[test]
fn stage_d_removed_popup_widget_cannot_scroll_body_on_its_last_pass() {
    assert_same_timing_keeps_popup_tail(0);
    let mut h = open_source(0);
    let before = h.state().body.unwrap();
    h.state_mut().hide_popups = true;
    h.event(egui::Event::PointerMoved(before.inner.center()));
    // The component and its own_popup call are both absent. Memory retires
    // its popup at end_pass, after this frame's body already ran.
    h.run_steps(1);
    assert!(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_none());
    assert_eq!(h.state().body.unwrap().offset, before.offset);
    assert_idle_body_does_not_move(&mut h);
}

#[test]
fn stage_d_footer_popup_owns_wheel_before_the_earlier_body_scrollarea() {
    assert_body_without_popup_has_live_tail();
    let mut h = popup_harness(egui::PopupCloseBehavior::IgnoreClicks);
    h.state_mut().footer_combo = true;
    h.run_steps(3);
    click(&mut h, "フッターの比率");
    h.run_steps(2);
    assert!(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_some());
    let before = h.state().body.unwrap();
    let pos = egui::pos2(before.inner.right() - 20.0, before.inner.center().y);
    h.event(egui::Event::PointerMoved(pos));
    h.event(wheel_event());
    h.run_steps(1);
    assert_eq!(
        h.state().body.unwrap().offset,
        before.offset,
        "body must not receive this frame's delta before footer popup draws"
    );
    h.run_steps(20);
    assert_eq!(h.state().body.unwrap().offset, before.offset);
}

#[test]
fn stage_d_body_without_popup_keeps_normal_smooth_wheel_scrolling() {
    assert_body_without_popup_has_live_tail();
}

fn assert_body_without_popup_has_live_tail() {
    let mut h = popup_harness(egui::PopupCloseBehavior::IgnoreClicks);
    h.run_steps(3);
    let body = h.state().body.unwrap();
    assert!(body.content.y > body.inner.height(), "body must overflow");
    assert!(egui::Popup::current_open_id_for(&h.ctx, egui::ViewportId::ROOT).is_none());
    // Use the same blank right-hand part of the fixed viewport as the
    // footer-popup/idle-body checks, rather than only hovering the text.
    h.event(egui::Event::PointerMoved(egui::pos2(
        body.inner.right() - 20.0,
        body.inner.center().y,
    )));
    h.run_steps(1);
    h.event(wheel_event());
    h.run_steps(1);
    let first = h.state().body.unwrap().offset.y;
    assert!(first > 0.0);
    h.run_steps(3);
    assert!(
        h.state().body.unwrap().offset.y > first + 1.0,
        "without a popup the body must keep consuming the smoothing tail"
    );
    assert!(h.state().incoming_smooth.y < -0.1);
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
