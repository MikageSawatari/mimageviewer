use super::*;
pub(super) fn screens(ui: &mut egui::Ui, settings: &Settings, a: &mut InputAdd) {
    let linked = assignment::linked_page(settings, a.selected.as_ref(), &action(&a.target), a.kind);
    let label_width = ui
        .painter()
        .layout_no_wrap(
            "使う画面:".into(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        .ceil();
    let height = screens_height(ui, a);
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width().floor(), height));
    let mut block = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    for primary in [true, false] {
        block.horizontal_wrapped(|ui| {
            if primary {
                wrapped_label(ui, label_width, "使う画面:");
            } else {
                ui.allocate_space(egui::vec2(label_width, ui.spacing().interact_size.y));
            }
            for &screen in a.available.iter().filter(|s| !s.is_added() == primary) {
                let mut checked = a.screens.contains(&screen);
                let caption = if screen == Screen::Image {
                    linked.image(a.screens.contains(&Screen::Image))
                } else if screen == Screen::PageOverview {
                    linked.page()
                } else {
                    screen.label()
                };
                if ui.checkbox(&mut checked, caption).changed() {
                    if checked {
                        a.screens.push(screen);
                    } else {
                        a.screens.retain(|s| *s != screen);
                    }
                }
            }
        });
    }
    a.screens
        .sort_by_key(|s| Screen::all().position(|x| x == *s));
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
    screens(ui, s, a);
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

pub(super) fn screens_height(ui: &egui::Ui, a: &InputAdd) -> f32 {
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(
                text.into(),
                egui::TextStyle::Body.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x
            .ceil()
    };
    let gap = ui.spacing().item_spacing.x;
    let width = ui.available_width().floor();
    let height = ui
        .spacing()
        .interact_size
        .y
        .max(ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y)
        .ceil();
    let mut maximum = 2;
    for linked in [false, true] {
        for page in [
            "ページ一覧",
            "ページ一覧だけ別に決める",
            "ページ一覧 (戻る・進むは画像と連動しません)",
            "ページ一覧 (別に決めてあります)",
        ] {
            let mut total = 0;
            for primary in [true, false] {
                let mut rows = 1;
                let mut x = measure("使う画面:") + gap;
                for &screen in a.available.iter().filter(|s| !s.is_added() == primary) {
                    let caption = if screen == Screen::Image {
                        assignment::image_name(linked)
                    } else if screen == Screen::PageOverview {
                        page
                    } else {
                        screen.label()
                    };
                    let w = measure(caption)
                        + ui.spacing().icon_width
                        + gap
                        + 2.0 * ui.spacing().button_padding.x;
                    if x + w > width {
                        rows += 1;
                        x = 0.0;
                    }
                    x += w + gap;
                }
                total += rows;
            }
            maximum = maximum.max(total);
        }
    }
    maximum as f32 * height + (maximum - 1) as f32 * ui.spacing().item_spacing.y
}
