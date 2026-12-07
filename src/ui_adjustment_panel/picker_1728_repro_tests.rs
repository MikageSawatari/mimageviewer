//! §1.728 investigation: production drawing, synthetic input, no native windows.
use super::*;

type H = egui_kittest::Harness<'static, (crate::app::AppTestEnvForTest, String)>;

fn window_rect(ctx: &egui::Context, title: &str) -> egui::Rect {
    ctx.memory(|m| m.area_rect(egui::Id::unique(Some(title))))
        .unwrap()
}

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

const TITLES: [&str; 3] = ["マスク種類変更", "補正レイヤーを追加", "加工内容を選択"];

fn harness(which: usize) -> H {
    let mut app = crate::app::setup_app_for_test();
    app.local_adjust_change_mask_dialog_open = true;
    app.local_adjust_add_layer_dialog_open = true;
    app.local_adjust_effect_picker_dialog_open = true;
    let layers = vec![layer_with_local_mask("repro", MaskKind::Full, (32, 32))];
    crate::test_ui::builder()
        .with_context_setup(crate::ui_fonts::configure_fonts)
        .with_size(egui::vec2(1920.0, 1080.0))
        .build_ui_state(
            move |root, (app, query)| match which {
                0 => app.draw_local_adjust_change_mask_dialog(root.ctx(), &layers, 0, &mut None),
                1 => app.draw_local_adjust_add_layer_dialog(root.ctx(), (32, 32), &mut None),
                _ => app.draw_local_adjust_effect_picker_dialog(root.ctx(), 0, query, &mut None),
            },
            (app, String::new()),
        )
}

fn drag(h: &mut H, from: egui::Pos2, to: egui::Pos2, steps: usize) -> Option<egui::Id> {
    h.event(egui::Event::PointerMoved(from));
    h.run_steps(1);
    h.event(button(from, true));
    h.run_steps(1);
    let mut owner = None;
    for i in 1..=steps {
        let p = from.lerp(to, i as f32 / steps as f32);
        h.event(egui::Event::PointerMoved(p));
        h.run_steps(1);
        owner = owner.or(h.ctx.dragged_id());
    }
    h.event(button(to, false));
    h.run_steps(3);
    owner
}

fn describe(owner: Option<egui::Id>, title: &str) -> String {
    let Some(owner) = owner else {
        return "none".into();
    };
    let area = egui::Id::unique(Some(title));
    let edge = egui::Id::unique(egui::LayerId::new(egui::Order::Debug, area)).with("edge_drag");
    for name in [
        "right_bottom",
        "right",
        "bottom",
        "right_top",
        "left_bottom",
        "left",
        "top",
        "left_top",
    ] {
        if owner == edge.with(name) {
            return format!("edge:{name}");
        }
    }
    if owner == area {
        return "AREA-MOVE".into();
    }
    format!("other:{owner:?}")
}

/// Map which widget owns a drag pressed at (corner - inset) for each picker.
#[test]
#[ignore = "§1.728 investigation"]
fn investigate_1728_corner_press_owner_grid() {
    let style = egui::Style::default();
    let r = style.visuals.window_corner_radius.se as f32;
    let offset = ((2.0_f32.sqrt() * (1.0 + r) - r) * 45.0_f32.to_radians().cos()).max(2.0);
    eprintln!(
        "grab_corner={} interact_radius={} painted grip inset {}..{}",
        style.interaction.resize_grab_radius_corner,
        style.interaction.interact_radius,
        offset,
        offset + style.visuals.resize_corner_size
    );
    for (which, title) in TITLES.iter().enumerate() {
        for dy in [2.0, 6.0, 9.0, 11.0, 13.0, 16.0] {
            let mut row = String::new();
            for dx in [2.0, 6.0, 9.0, 11.0, 13.0, 16.0] {
                let mut h = harness(which);
                h.run_steps(4);
                let before = window_rect(&h.ctx, title);
                let from = before.max - egui::vec2(dx, dy);
                let owner = drag(&mut h, from, from - egui::vec2(120.0, 0.0), 6);
                let after = window_rect(&h.ctx, title);
                row.push_str(&format!(
                    " ({dx},{dy})={} L{:+.0} W{:+.0} |",
                    describe(owner, title),
                    after.left() - before.left(),
                    after.width() - before.width()
                ));
            }
            eprintln!("GRID {title}:{row}");
        }
    }
}

/// Grabbed corner: small steps, one big jump, and a second drag from minimum width.
#[test]
#[ignore = "§1.728 investigation"]
fn investigate_1728_corner_drag_sequences() {
    for (which, title) in TITLES.iter().enumerate() {
        for (label, steps) in [("small", 60usize), ("jump", 1usize)] {
            let mut h = harness(which);
            h.run_steps(4);
            let before = window_rect(&h.ctx, title);
            let from = before.max - egui::vec2(3.0, 3.0);
            let owner = drag(&mut h, from, from - egui::vec2(380.0, 0.0), steps);
            let mid = window_rect(&h.ctx, title);
            let from2 = mid.max - egui::vec2(3.0, 3.0);
            let owner2 = drag(&mut h, from2, from2 - egui::vec2(200.0, 0.0), steps);
            let after = window_rect(&h.ctx, title);
            let from3 = after.max - egui::vec2(3.0, 3.0);
            let owner3 = drag(&mut h, from3, from3 + egui::vec2(0.0, 150.0), steps);
            let tall = window_rect(&h.ctx, title);
            let from4 = tall.max - egui::vec2(3.0, 3.0);
            let owner4 = drag(&mut h, from4, from4 - egui::vec2(300.0, 0.0), steps);
            let last = window_rect(&h.ctx, title);
            eprintln!(
                "SEQ {title} {label}: before={before:?} [{}] mid={mid:?} [{}] after={after:?} [{}] tall={tall:?} [{}] last={last:?}",
                describe(owner, title),
                describe(owner2, title),
                describe(owner3, title),
                describe(owner4, title)
            );
        }
    }
}

/// The effect picker without a vertical scrollbar (enlarged), pressed just inside the corner.
#[test]
#[ignore = "§1.728 investigation"]
fn investigate_1728_large_effect_picker_inner_press() {
    let title = TITLES[2];
    let mut h = harness(2);
    h.run_steps(4);
    let start = window_rect(&h.ctx, title);
    let from = start.max - egui::vec2(3.0, 3.0);
    drag(&mut h, from, egui::pos2(1880.0, 1050.0), 10);
    let big = window_rect(&h.ctx, title);
    for inset in [12.0, 16.0, 24.0] {
        let before = window_rect(&h.ctx, title);
        let from = before.max - egui::vec2(inset, inset);
        let owner = drag(&mut h, from, from - egui::vec2(120.0, 0.0), 6);
        let after = window_rect(&h.ctx, title);
        eprintln!(
            "LARGE start={start:?} big={big:?} inset={inset}: [{}] before={before:?} after={after:?}",
            describe(owner, title)
        );
    }
}
