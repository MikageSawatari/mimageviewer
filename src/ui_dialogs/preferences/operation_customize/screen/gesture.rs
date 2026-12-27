use super::*;
pub(super) fn occupied(s: &Settings, g: &GestureDraw) -> bool {
    g.add.screens.iter().any(|&screen| {
        let old = model::resolved(
            &s.ring_shortcuts,
            screen,
            &model::Input::Gesture(g.pattern.clone()),
            OPEN,
        );
        old.action != RingActionId::None
            && row_owner::resolved_target(&old, screen, route::AssignmentInput::Gesture)
                != g.add.target
    })
}

pub(super) fn body(ui: &mut egui::Ui, s: &Settings, g: &mut GestureDraw, body_height: f32) {
    let top = ui.cursor().min.y;
    let instruction =
        "枠の中で、右ボタンを押したまま動かします (8 動作まで)。描き直すと置き換わります。";
    let mut font = egui::TextStyle::Body.resolve(ui.style());
    let width = ui
        .painter()
        .layout_no_wrap(instruction.into(), font.clone(), ui.visuals().text_color())
        .size()
        .x;
    font.size *= ((ui.available_width() - 2.0) / width).min(1.0);
    ui.add(
        egui::Label::new(egui::RichText::new(instruction).font(font))
            .wrap_mode(egui::TextWrapMode::Extend),
    );

    let screens = if matches!(g.purpose, GestureUse::Assign) {
        input_add::screens_height(ui, &g.add)
    } else {
        0.0
    };
    let consumed = ui.cursor().min.y - top;
    let drawing_height = (body_height
        - consumed
        - screens
        - ui.text_style_height(&egui::TextStyle::Body)
        - 3.0 * ui.spacing().item_spacing.y)
        .clamp(70.0, 150.0);
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().floor(), drawing_height),
        egui::Sense::drag(),
    );
    super::super::access(&response, "ジェスチャを描く枠");
    ui.painter().rect_stroke(
        rect,
        2.0,
        ui.visuals().widgets.noninteractive.bg_stroke,
        egui::StrokeKind::Inside,
    );
    if response.drag_started_by(egui::PointerButton::Secondary) {
        g.points.clear();
        g.pattern.clear();
        g.replace = false;
        g.add.selected = None;
        if let Some(pos) = ui.input(|i| i.pointer.press_origin()) {
            g.points.push(pos - rect.min.to_vec2());
        }
    }
    if response.dragged_by(egui::PointerButton::Secondary) {
        if let Some(pos) = response.interact_pointer_pos() {
            let pos = pos - rect.min.to_vec2();
            if let Some(last) = g.points.last() {
                let delta = pos - *last;
                if delta.length() >= MOUSE_GESTURE_STEP_THRESHOLD_PX {
                    if let Some(direction) = mouse_gesture_direction_from_delta(delta) {
                        if g.pattern.last() != Some(&direction) {
                            g.pattern.push(direction);
                        }
                        g.points.push(pos);
                    }
                }
            } else {
                g.points.push(pos);
            }
        }
    }
    for points in g.points.windows(2) {
        ui.painter().line_segment(
            [
                points[0] + rect.min.to_vec2(),
                points[1] + rect.min.to_vec2(),
            ],
            egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
        );
    }
    if let Some(first) = g.points.first() {
        ui.painter().circle_filled(
            *first + rect.min.to_vec2(),
            3.0,
            ui.visuals().selection.stroke.color,
        );
    }
    if g.points.len() > 1 {
        let end = *g.points.last().unwrap();
        let delta = end - g.points[g.points.len() - 2];
        if delta.length_sq() > 0.0 {
            ui.painter().arrow(
                end + rect.min.to_vec2() - delta.normalized() * 22.0,
                delta.normalized() * 22.0,
                egui::Stroke::new(2.0, ui.visuals().selection.stroke.color),
            );
        }
    }
    ui.label(format!(
        "描いた形: {}",
        format_mouse_gesture_pattern(&g.pattern)
    ));
    if matches!(g.purpose, GestureUse::Assign) {
        input_add::screens(ui, s, &mut g.add);
    }
    if g.pattern.is_empty() {
        if !g.points.is_empty() {
            ui.label("短すぎます。もう少し長く描いてください。");
        }
        g.add.selected = None;
    } else if g.pattern.len() > MOUSE_GESTURE_MAX_STROKES {
        ui.label("8 動作までです。もう一度描いてください。");
        g.add.selected = None;
    } else {
        g.add.selected = Some(change::Input::Gesture(g.pattern.clone()));
    }
}

pub(super) fn result(ui: &mut egui::Ui, s: &Settings, g: &mut GestureDraw) {
    if matches!(g.purpose, GestureUse::Redraw(_)) {
        ui.label(
            "1 つの画面だけ形を変える時は、新しい形を追加し、元の形をその画面で「なし」にします",
        );
    }
    if matches!(g.purpose, GestureUse::Assign) && occupied(s, g) {
        ui.horizontal(|ui| {
            ui.label(format!(
                "{} はもう使っています。",
                format_mouse_gesture_pattern(&g.pattern)
            ));
            ui.checkbox(&mut g.replace, "今の操作と入れ替える");
        });
    }
}
