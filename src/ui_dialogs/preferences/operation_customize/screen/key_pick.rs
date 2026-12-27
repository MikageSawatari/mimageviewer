use super::*;
pub(super) fn error(e: &change::KeyError) -> String {
    match e {
        change::KeyError::Full => "3 つまでです。先に外してください".into(),
        change::KeyError::Invalid(e) => controls::key_input_error_message(e).into(),
    }
}
pub(super) fn body(ui: &mut egui::Ui, key_owners: &KeyOwners, k: &mut KeyPick) {
    ui.horizontal(|ui| {
        let width = (ui.available_width() * 0.28).floor();
        if k.mode == EntryMode::Text {
            let response = crate::ime_focus::add_singleline(ui, k.text_mut(), None, |e| {
                e.hint_text("キーを入力")
                    .desired_width(width)
                    .align(egui::Align2::LEFT_CENTER)
            });
            super::super::access(
                &response,
                if k.purpose == KeyPurpose::Inspect {
                    "調べるキー"
                } else {
                    "追加するキー"
                },
            );
            if response.changed() {
                k.remove_peers = false;
                k.preview = None;
            }
        } else {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_min_width(width);
                ui.label(
                    egui::RichText::new(if k.display().is_empty() {
                        "キーを押してください"
                    } else {
                        k.display()
                    })
                    .size(18.0),
                );
            });
        }
        ui.add(
            egui::Label::new(if k.mode == EntryMode::Text {
                "使えるキーの名前を入力します (例: Ctrl+K)"
            } else if k.purpose == KeyPurpose::Inspect {
                "調べたいキーを押すか、下の図から選びます"
            } else {
                "追加したいキーを押すか、下の図から選びます"
            })
            .truncate(),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .button(if k.mode == EntryMode::Text {
                    "押して選ぶ"
                } else {
                    "文字で入力"
                })
                .clicked()
            {
                k.mode = if k.mode == EntryMode::Text {
                    EntryMode::Capture
                } else {
                    EntryMode::Text
                };
            }
        });
    });
    if k.action.binding_policy() == crate::keymap::BindingPolicy::SingleModifier {
        ui.horizontal_wrapped(|ui| {
            for &kind in crate::keymap::ModKind::all() {
                if ui
                    .selectable_label(k.key_text() == kind.settings_name(), kind.display_name())
                    .clicked()
                {
                    k.select(kind.settings_name().into());
                }
            }
        });
    } else {
        ui.horizontal(|ui| {
            ui.label("図で使う修飾キー");
            for (i, name) in ["Ctrl", "Shift", "Alt"].iter().enumerate() {
                if ui
                    .add(egui::Button::new(*name).selected(k.modifiers[i]))
                    .clicked()
                {
                    k.modifiers[i] = !k.modifiers[i];
                    if k.purpose == KeyPurpose::Inspect {
                        k.select(
                            ["Ctrl", "Shift", "Alt"]
                                .into_iter()
                                .zip(k.modifiers)
                                .filter_map(|(s, on)| on.then_some(s))
                                .collect::<Vec<_>>()
                                .join("+"),
                        );
                    }
                }
            }
            let modifiers = ["Ctrl", "Shift", "Alt"]
                .into_iter()
                .zip(k.modifiers)
                .filter_map(|(s, on)| on.then_some(s))
                .collect::<Vec<_>>()
                .join("+");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(if modifiers.is_empty() {
                    "使用中".into()
                } else {
                    format!("{modifiers} と組み合わせて使用中")
                });
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, used_color(ui));
                ui.painter().rect_stroke(
                    rect,
                    2.0,
                    ui.visuals().widgets.inactive.bg_stroke,
                    egui::StrokeKind::Inside,
                );
            });
        });
        diagram(ui, k, key_owners);
    }
}
fn short(key: crate::keymap::KeyName, label: Option<&str>) -> String {
    use crate::keymap::KeySlot::*;
    match key {
        Delete => "Del",
        PageUp => "PgUp",
        PageDown => "PgDn",
        Backspace => "BS",
        Enter | NumpadEnter => "Ent",
        Left => "←",
        Right => "→",
        Up => "↑",
        Down => "↓",
        _ => label
            .unwrap_or(key.display_name())
            .trim_start_matches("Num"),
    }
    .into()
}
fn diagram(ui: &mut egui::Ui, k: &mut KeyPick, key_owners: &KeyOwners) {
    let padding = ui.spacing().button_padding;
    ui.spacing_mut().button_padding = egui::vec2(2.0, 2.0);
    let gap = 4.0;
    let unit = ((ui.available_width() - 108.0) / 22.0).floor().min(38.0);
    let h = 26.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().floor(), 6.0 * (h + gap)),
        egui::Sense::hover(),
    );
    let main = controls::keyboard_picker_main_rows();
    for (row, cells) in main.iter().enumerate() {
        let mut col = 0.0;
        for cell in *cells {
            match *cell {
                controls::KeyboardPickerCell::Key(key, label) => {
                    let span = if key == crate::keymap::KeyName::Space {
                        3.0
                    } else {
                        1.0
                    };
                    let pos = rect.min + egui::vec2(col * (unit + gap), row as f32 * (h + gap));
                    key_button(
                        ui,
                        k,
                        key_owners,
                        key,
                        label,
                        egui::Rect::from_min_size(
                            pos,
                            egui::vec2(unit * span + gap * (span - 1.0), h),
                        ),
                    );
                    col += span;
                }
                controls::KeyboardPickerCell::KeyIndent => col += 0.5,
                _ => {}
            }
        }
    }
    let nav = controls::keyboard_picker_navigation_rows();
    let x = rect.left() + 15.0 * (unit + gap) + 12.0;
    for (row, cells) in nav.iter().enumerate() {
        for (i, cell) in cells.iter().enumerate() {
            let (cx, cy) = if i < 3 {
                (i as f32, row as f32)
            } else if row == 0 {
                (1.0, 3.0)
            } else {
                ((i - 3) as f32, 4.0)
            };
            let rect = egui::Rect::from_min_size(
                egui::pos2(x + cx * (unit + gap), rect.top() + cy * (h + gap)),
                egui::vec2(unit, h),
            );
            match *cell {
                controls::KeyboardPickerCell::Key(key, label) => {
                    key_button(ui, k, key_owners, key, label, rect)
                }
                controls::KeyboardPickerCell::Disabled(_) => {
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    let response = child
                        .add_enabled(false, egui::Button::new("").min_size(rect.size()))
                        .on_disabled_hover_text("Insert");
                    super::super::access(&response, "Insert");
                    paint_key(ui, response.rect, "Ins", ui.visuals().weak_text_color());
                }
                _ => {}
            }
        }
    }
    let x = x + 3.0 * (unit + gap) + 12.0;
    for (row, cells) in controls::keyboard_picker_numpad_rows().iter().enumerate() {
        for (col, cell) in cells.iter().take(4).enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(
                    x + col as f32 * (unit + gap),
                    rect.top() + row as f32 * (h + gap),
                ),
                egui::vec2(unit, h),
            );
            match *cell {
                controls::KeyboardPickerCell::Key(key, label) => {
                    key_button(ui, k, key_owners, key, label, rect)
                }
                controls::KeyboardPickerCell::Disabled(label) => {
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                    let response = child
                        .add_enabled(false, egui::Button::new("").min_size(rect.size()))
                        .on_disabled_hover_text(label);
                    super::super::access(&response, label);
                    paint_key(ui, response.rect, "Num", ui.visuals().weak_text_color());
                }
                _ => {}
            }
        }
    }
    ui.spacing_mut().button_padding = padding;
}
fn key_button(
    ui: &mut egui::Ui,
    k: &mut KeyPick,
    key_owners: &KeyOwners,
    key: crate::keymap::KeyName,
    label: Option<&str>,
    rect: egui::Rect,
) {
    let chord = Chord::new(k.modifiers[0], k.modifiers[1], k.modifiers[2], key);
    let selected = k.key_text() == chord.display_name();
    let mut button = egui::Button::new("")
        .min_size(rect.size())
        .selected(selected);
    if key_owners.contains_key(&chord) && !selected {
        button = button.fill(used_color(ui));
    }
    let response = ui.put(rect, button).on_hover_ui(|ui| {
        ui.label(key_description(key_owners, chord));
    });
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_description(key_description(key_owners, chord))
    });
    super::super::access(&response, key.display_name());
    paint_key(
        ui,
        response.rect,
        &short(key, label),
        if selected {
            ui.visuals().selection.stroke.color
        } else {
            ui.visuals().text_color()
        },
    );
    if response.clicked() {
        k.select(chord.display_name());
    }
}

pub(super) fn result(ui: &mut egui::Ui, s: &Settings, k: &mut KeyPick) {
    if let KeyValue::Rejected(message) = &k.value {
        ui.colored_label(ui.visuals().warn_fg_color, message);
        return;
    }
    if k.display().is_empty() {
        ui.label("キーを選んでください");
        return;
    }

    key_preview(s, k);
    let p = k.preview.as_ref().unwrap();
    match &p.addition {
        Err(e) => {
            ui.colored_label(ui.visuals().warn_fg_color, error(e));
        }
        Ok(addition) => {
            if p.owners.contains(&k.action) {
                ui.colored_label(ui.visuals().warn_fg_color, "この操作にもう入っています");
                return;
            }
            if p.owners.is_empty() {
                ui.label("今はどの操作にも使われていません");
            }
            for &owner in &p.owners {
                let kind = p
                    .notices
                    .iter()
                    .find(|n| n.peer == Some(owner) && n.chord == addition.chord)
                    .map(|n| controls::binding_conflict_kind_label(n.kind));
                let name = controls::contextual_key_action_label(owner);
                let text = if p.relinquished_owners.contains(&owner) {
                    format!("{name} (このキーは外れます)")
                } else {
                    kind.map_or(name.clone(), |kind| format!("{name} - {kind}"))
                };
                if kind.is_some() {
                    ui.colored_label(ui.visuals().warn_fg_color, text);
                } else {
                    ui.label(text);
                }
            }
            for n in p
                .notices
                .iter()
                .filter(|n| n.peer.is_none() && n.chord == addition.chord)
            {
                ui.colored_label(ui.visuals().warn_fg_color, &n.label);
            }
            if !addition.peers.is_empty() {
                ui.checkbox(&mut k.remove_peers, "重なるほかの操作から外す");
                ui.label(format!(
                    "外す操作: {}",
                    addition
                        .peers
                        .iter()
                        .map(|&a| controls::contextual_key_action_label(a))
                        .collect::<Vec<_>>()
                        .join("、")
                ));
            }
            if !k.remove_peers {
                if let Some(message) = &p.overlap {
                    ui.colored_label(ui.visuals().warn_fg_color, message);
                } else if let Some(message) = &p.slot_message {
                    ui.label(message);
                }
            }
        }
    }
}

pub(super) fn inspect_result(ui: &mut egui::Ui, key_owners: &KeyOwners, k: &KeyPick) {
    if let KeyValue::Rejected(message) = &k.value {
        ui.label(message);
        return;
    }
    if k.key_text().is_empty() {
        ui.label("キーを選んでください");
        return;
    }
    match crate::keymap::parse_operation_chord(k.key_text()) {
        Ok(chord) => {
            let owners: Vec<_> = key_owners
                .get(&chord)
                .into_iter()
                .flatten()
                .copied()
                .filter(|a| a.is_user_facing())
                .collect();
            if owners.is_empty() {
                ui.label("今はどの操作にも使われていません");
            }
            for a in owners {
                ui.label(controls::contextual_key_action_label(a));
            }
        }
        Err(e) => {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                controls::key_input_error_message(&e),
            );
        }
    }
}

fn used_color(ui: &egui::Ui) -> egui::Color32 {
    let a = ui.visuals().window_fill();
    let b = ui.visuals().warn_fg_color;
    let mix = |x: u8, y: u8| (x as f32 * 0.65 + y as f32 * 0.35).round() as u8;
    egui::Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}
fn paint_key(ui: &egui::Ui, rect: egui::Rect, text: &str, color: egui::Color32) {
    let mut font = egui::TextStyle::Button.resolve(ui.style());
    let natural = ui
        .painter()
        .layout_no_wrap(text.into(), font.clone(), color);
    let room = rect.shrink(2.0).size();
    font.size *= (room.x / natural.size().x)
        .min(room.y / natural.size().y)
        .min(1.0);
    let galley = ui.painter().layout_no_wrap(text.into(), font, color);
    ui.painter()
        .galley(rect.center() - galley.size() * 0.5, galley, color);
}

fn key_description(key_owners: &KeyOwners, chord: Chord) -> String {
    let owners = key_owners
        .get(&chord)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let destinations = owners
        .iter()
        .filter(|a| a.is_user_facing())
        .map(|&a| {
            format!(
                "{} / {}",
                controls::key_action_context_label(a),
                row_owner::key_label(a)
            )
        })
        .collect::<Vec<_>>();
    format!(
        "{}\n{}",
        chord.display_name(),
        if destinations.is_empty() {
            "割り当てなし".into()
        } else {
            destinations.join("\n")
        }
    )
}
