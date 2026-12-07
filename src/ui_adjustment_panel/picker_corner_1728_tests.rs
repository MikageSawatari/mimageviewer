//! Production picker windows: painted resize grips must own corner drags.
use super::*;
use egui_kittest::kittest::Queryable;

type H = egui_kittest::Harness<'static, (crate::app::AppTestEnvForTest, String)>;

const TITLES: [&str; 3] = ["マスク種類変更", "補正レイヤーを追加", "加工内容を選択"];
const INSETS: [egui::Vec2; 4] = [
    egui::vec2(12.0, 4.0),
    egui::vec2(4.0, 12.0),
    egui::vec2(12.0, 12.0),
    egui::vec2(8.0, 8.0),
];

fn window_rect(ctx: &egui::Context, title: &str) -> egui::Rect {
    ctx.memory(|m| m.area_rect(egui::Id::unique(Some(title))))
        .expect("picker window must remain open")
}

fn harness(which: usize) -> H {
    let mut app = crate::app::setup_app_for_test();
    app.local_adjust_change_mask_dialog_open = true;
    app.local_adjust_add_layer_dialog_open = true;
    app.local_adjust_effect_picker_dialog_open = true;
    let layers = vec![layer_with_local_mask("corner", MaskKind::Full, (32, 32))];
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1920.0, 1080.0))
        .build_ui_state(
            move |root, (app, query)| match which {
                0 => app.draw_local_adjust_change_mask_dialog(root.ctx(), &layers, 0, &mut None),
                1 => app.draw_local_adjust_add_layer_dialog(root.ctx(), (32, 32), &mut None),
                2 => app.draw_local_adjust_effect_picker_dialog(root.ctx(), 0, query, &mut None),
                _ => unreachable!(),
            },
            (app, String::new()),
        )
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn assert_origin(title: &str, inset: egui::Vec2, before: egui::Rect, after: egui::Rect) {
    assert!(
        (after.left() - before.left()).abs() < 0.5,
        "{title}, inset={inset:?}: left edge moved: {before:?} -> {after:?}"
    );
    assert!(
        (after.top() - before.top()).abs() < 0.5,
        "{title}, inset={inset:?}: top edge moved: {before:?} -> {after:?}"
    );
}

fn drag_corner(h: &mut H, title: &str, inset: egui::Vec2, delta: egui::Vec2) -> egui::Rect {
    let before = window_rect(&h.ctx, title);
    let from = before.max - inset;
    let area = egui::Id::unique(Some(title));
    let handle = egui::Id::unique(egui::LayerId::new(egui::Order::Debug, area))
        .with("edge_drag")
        .with("right_bottom");
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    for step in 1..=6 {
        h.event(egui::Event::PointerMoved(
            from + delta * (step as f32 / 6.0),
        ));
        h.run_steps(1);
        assert_eq!(
            h.ctx.dragged_id(),
            Some(handle),
            "{title}, inset={inset:?}, step={step}: corner handle must own the drag"
        );
        assert_origin(title, inset, before, window_rect(&h.ctx, title));
    }
    h.event(button(from + delta, false));
    h.run_steps(3);
    let after = window_rect(&h.ctx, title);
    assert_origin(title, inset, before, after);
    after
}

fn assert_effect_list_fits(h: &H) {
    let inner = h
        .ctx
        .data_mut(|d| d.get_temp::<egui::Rect>(egui::Id::unique(Some("effect_picker_scroll_1727"))))
        .expect("production effect picker scroll geometry");
    let mut last_bottom = inner.top();
    for group in EFFECT_GROUPS {
        for kind in group.kinds {
            let rect = h
                .get_by_role_and_label(egui::accesskit::Role::Button, kind.picker_label())
                .rect();
            assert!(
                rect.top() >= inner.top() - 0.5,
                "{}: {rect:?}, {inner:?}",
                kind.picker_label()
            );
            last_bottom = last_bottom.max(rect.bottom());
        }
    }
    // Include the trailing group spacing, so this case cannot rely on a scroll drag.
    assert!(
        last_bottom + 6.0 < inner.bottom(),
        "list must fit: bottom={last_bottom}, viewport={inner:?}"
    );
}

fn assert_picker_grip_resizes(which: usize, enlarged: bool) {
    let title = TITLES[which];
    // Four windows x four presses: sixteen harness builds in total.
    for inset in INSETS {
        let mut h = harness(which);
        h.run_steps(4);
        if enlarged {
            let before = window_rect(&h.ctx, title);
            let from = before.max - egui::vec2(8.0, 8.0);
            drag_corner(
                &mut h,
                title,
                egui::vec2(8.0, 8.0),
                egui::pos2(1880.0, 1050.0) - from,
            );
            assert_effect_list_fits(&h);
        }

        let before = window_rect(&h.ctx, title);
        let after = drag_corner(&mut h, title, inset, egui::vec2(-120.0, 0.0));
        assert!(
            after.width() < before.width() - 1.0,
            "{title}, enlarged={enlarged}, inset={inset:?}: must shrink: {before:?} -> {after:?}"
        );
        // Re-grab after shrinking: a long drag must clamp size, not move the window.
        let minimum = drag_corner(&mut h, title, inset, egui::vec2(-1920.0, 0.0));
        assert!(minimum.width() > 0.0);
        assert!(
            minimum.width() <= after.width() + 0.5,
            "{title}, inset={inset:?}: long drag enlarged the window"
        );
        let clamped = drag_corner(&mut h, title, inset, egui::vec2(-400.0, 0.0));
        assert!(
            (clamped.width() - minimum.width()).abs() < 0.5,
            "{title}, inset={inset:?}: minimum must stay clamped: {minimum:?} -> {clamped:?}"
        );
        assert_origin(title, inset, before, clamped);
    }
}

#[test]
fn section1728_change_mask_painted_grip_resizes() {
    assert_picker_grip_resizes(0, false);
}

#[test]
fn section1728_add_layer_painted_grip_resizes() {
    assert_picker_grip_resizes(1, false);
}

#[test]
fn section1728_effect_picker_painted_grip_resizes() {
    assert_picker_grip_resizes(2, false);
}

#[test]
fn section1728_effect_picker_without_scroll_painted_grip_resizes() {
    assert_picker_grip_resizes(2, true);
}
