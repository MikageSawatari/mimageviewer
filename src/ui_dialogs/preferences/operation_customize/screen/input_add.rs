use super::*;
pub(super) fn screens(ui: &mut egui::Ui, a: &mut InputAdd) {
    ui.horizontal_wrapped(|ui| {
        ui.label("使う画面:");
        for &s in &a.available {
            let mut selected = a.screens.contains(&s);
            if ui.checkbox(&mut selected, s.label()).changed() {
                if selected {
                    a.screens.push(s);
                    a.screens
                        .sort_by_key(|s| Screen::all().position(|v| v == *s));
                } else {
                    a.screens.retain(|v| *v != s);
                }
            }
        }
    });
    for &screen in &a.screens {
        let route = route::assigned_route(
            &route::canonical(action(&a.target), screen, a.kind),
            screen,
            a.kind,
            OPEN,
        );
        if let Ok(execution) = route.execution {
            if execution.condition != route::Condition::Always {
                ui.label(format!(
                    "{}: {}",
                    screen.label(),
                    execution.condition.inline_message()
                ));
            }
        }
    }
}
pub(super) fn body(ui: &mut egui::Ui, s: &Settings, a: &mut InputAdd) {
    screens(ui, a);
    let values = if a.kind == route::AssignmentInput::Ring {
        RingDirection::all()
            .iter()
            .map(|&d| change::Input::Ring(d))
            .collect::<Vec<_>>()
    } else {
        vec![
            change::Input::Button(MouseButtonSlot::Back),
            change::Input::Button(MouseButtonSlot::Forward),
            change::Input::Button(MouseButtonSlot::Middle),
        ]
    };
    let heading = if a.kind == route::AssignmentInput::Ring {
        "方向"
    } else {
        "ボタン"
    };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), super::super::ROW_HEIGHT),
        egui::Sense::hover(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Label,
            ui.is_enabled(),
            format!("{heading} / 今の操作"),
        )
    });
    super::super::paint_cells(
        ui,
        rect,
        &[
            super::super::Cell::new(" ", 0.15),
            super::super::Cell::new(heading, 1.0),
            super::super::Cell::new("今の操作", 2.0),
        ],
        false,
        true,
    );
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    for input in values {
        let name = match input {
            change::Input::Button(b) => b.label(),
            change::Input::Ring(d) => d.label(),
            _ => unreachable!(),
        };
        let descriptions = a
            .screens
            .iter()
            .map(|&screen| {
                let old = match &input {
                    change::Input::Button(b) => model::Input::Button(*b),
                    change::Input::Ring(d) => model::Input::Ring(*d),
                    _ => unreachable!(),
                };
                model::description(&s.ring_shortcuts, screen, &old, OPEN)
            })
            .collect::<Vec<_>>();
        let current = descriptions
            .first()
            .filter(|first| descriptions.iter().all(|v| v == *first))
            .map_or("画面ごと", String::as_str);
        let response = super::super::table_row(
            ui,
            ("input_add", name),
            &format!("追加する入力: {name}"),
            a.selected.as_ref() == Some(&input),
            false,
            &[
                super::super::Cell::new(" ", 0.15),
                super::super::Cell::new(name, 1.0),
                super::super::Cell::new(current, 2.0),
            ],
        );
        let center = egui::pos2(response.rect.left() + 10.0, response.rect.center().y);
        ui.painter()
            .circle_stroke(center, 5.0, ui.visuals().widgets.inactive.fg_stroke);
        if a.selected.as_ref() == Some(&input) {
            ui.painter()
                .circle_filled(center, 3.0, ui.visuals().text_color());
        }
        super::super::access(&response, format!("追加する入力: {name}"));
        response.clone().on_hover_text(descriptions.join(" / "));
        if response.clicked() {
            a.selected = Some(input);
        }
    }
}
