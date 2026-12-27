use super::*;
pub(super) fn draw(ui: &mut egui::Ui, s: &mut Settings, state: &mut State) {
    let Some(target) = state.selected.clone() else {
        ui.weak("操作を選ぶと、ここで割り当てを変えられます");
        return;
    };
    let cached = state.cache.as_ref().unwrap();
    let map = cached.keymap.clone();
    let conflicts = cached.conflicts.clone();
    let rows = cached.rows.clone();
    let overlaps = cached.overlaps.clone();
    let height = ui.available_height();
    scroll(ui, "operation_screen_detail", height, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.heading(label(&target));
            if let Some(row) = rows.iter().find(|r| r.target == target) {
                ui.weak(&row.place);
            }
        });
        if let Target::Key(k) = target {
            if k.description() != label(&target) {
                ui.label(k.description());
            }
            if let Some(id) = crate::keymap::operation_family(k) {
                let family = &crate::keymap::OPERATION_FAMILIES[id];
                let mut chosen = k;
                let number = egui::ComboBox::from_id_salt("operation_number")
                    .selected_text(format!(
                        "番号 {}",
                        family.actions.iter().position(|a| *a == k).unwrap() + 1
                    ))
                    .show_ui(ui, |ui| {
                        for (i, &a) in family.actions.iter().enumerate() {
                            ui.selectable_value(&mut chosen, a, (i + 1).to_string());
                        }
                    });
                super::super::access(&number.response, "番号");
                if chosen != k {
                    state.selected = Some(Target::Key(chosen));
                }
                let used: Vec<_> = family
                    .actions
                    .iter()
                    .enumerate()
                    .filter(|(_, a)| {
                        rows.iter().any(|r| {
                            r.target == Target::Key(**a)
                                && (!r.keys.is_empty()
                                    || !r.mouse.is_empty()
                                    || !r.gestures.is_empty()
                                    || !r.ring.is_empty())
                        })
                    })
                    .collect();
                if !used.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.weak("使っている番号:");
                        for (i, a) in &used {
                            if ui.small_button((i + 1).to_string()).clicked() {
                                state.selected = Some(Target::Key(**a));
                            }
                        }
                    });
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("キー");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let response = ui
                        .add_enabled(
                            map.effective_chords(k).len() < 3,
                            egui::Button::new("キーを追加…"),
                        )
                        .on_disabled_hover_text("3 つまでです。先に外してください");
                    if response.clicked() {
                        state.small = SmallWindow::KeyPick(KeyPick::new(k));
                    }

                    if ui
                        .add_enabled(
                            s.keymap.override_chord_labels(k).is_some(),
                            egui::Button::new("キーを既定に戻す"),
                        )
                        .on_disabled_hover_text("既定のままです")
                        .clicked()
                    {
                        if let Ok(keys) = change::reset_action_keys(&s.keymap, k) {
                            s.keymap = keys;
                            state.changed();
                        }
                    }
                });
            });
            if map.effective_chords(k).len() >= 3 {
                ui.weak("3 つまでです。先に外してください");
            }
            let keys = map.effective_chords(k);
            if keys.is_empty() {
                ui.weak("なし");
            }
            ui.horizontal_wrapped(|ui| {
                for &chord in &keys {
                    let width = ui
                        .painter()
                        .layout_no_wrap(
                            chord.display_name(),
                            egui::TextStyle::Body.resolve(ui.style()),
                            ui.visuals().text_color(),
                        )
                        .size()
                        .x
                        .ceil()
                        + 36.0
                        + ui.spacing().item_spacing.x;
                    let height = ui
                        .spacing()
                        .interact_size
                        .y
                        .max(
                            ui.text_style_height(&egui::TextStyle::Button)
                                + 2.0 * ui.spacing().button_padding.y,
                        )
                        .ceil();
                    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
                    let mut pair = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    let ui = &mut pair;
                    ui.label(chord.display_name());
                    let remove = ui.button("×");
                    super::super::access(
                        &remove,
                        format!(
                            "{}から{}を外す",
                            row_owner::key_label(k),
                            chord.display_name()
                        ),
                    );
                    if remove.clicked() {
                        let keys = change::remove_key(&s.keymap, k, chord);
                        s.keymap = keys;
                        state.changed();
                    }
                }
            });
            for chord in keys {
                for notice in super::super::key_status::notices(&conflicts, k)
                    .into_iter()
                    .filter(|n| n.chord == chord)
                {
                    ui.horizontal(|ui| {
                        let message = format!(
                            "{}: {} - {}",
                            chord.display_name(),
                            controls::binding_conflict_kind_label(notice.kind),
                            notice.label
                        );
                        let button_width = ui
                            .painter()
                            .layout_no_wrap(
                                "相手を開く".into(),
                                egui::TextStyle::Button.resolve(ui.style()),
                                ui.visuals().text_color(),
                            )
                            .size()
                            .x
                            + 2.0 * ui.spacing().button_padding.x
                            + ui.spacing().item_spacing.x;
                        let width = (ui.available_width()
                            - if notice.peer.is_some() {
                                button_width
                            } else {
                                0.0
                            })
                        .floor();
                        wrapped_label(
                            ui,
                            width,
                            egui::RichText::new(&message).color(ui.visuals().warn_fg_color),
                        )
                        .on_hover_text(controls::binding_conflict_kind_help(notice.kind));
                        if let Some(peer) = notice.peer {
                            let open = ui.button("相手を開く");
                            super::super::access(
                                &open,
                                format!(
                                    "相手を開く: {}",
                                    controls::contextual_key_action_label(peer)
                                ),
                            );
                            if open.clicked() {
                                open_action(state, peer);
                            }
                        }
                    });
                }
                if let Some(message) = overlaps.get(&(k, chord)).filter(|m| !m.is_empty()) {
                    ui.colored_label(ui.visuals().warn_fg_color, message);
                }
            }
            for raw in s
                .keymap
                .overrides
                .iter()
                .filter(|r| r.action == k.ini_name())
                .flat_map(|r| &r.chords)
            {
                if crate::keymap::parse_chord_for_action(k, raw).is_err() {
                    ui.label(format!("{raw}: 読めない設定"));
                }
            }
        }
        if let Some(shared) = row_owner::shared_script(&target) {
            ui.separator();
            ui.label("マウスのボタン・ジェスチャ・リング");
            ui.horizontal(|ui| {
                ui.weak("全体共通の行で割り当てます");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("その行を開く").clicked() {
                        open_action(state, shared);
                    }
                });
            });
            return;
        }

        let mut shown_reasons = Vec::new();
        for (title, kind) in [
            ("マウスのボタン", route::AssignmentInput::MouseButton),
            ("ジェスチャ", route::AssignmentInput::Gesture),
            ("リング / パッド X+方向", route::AssignmentInput::Ring),
        ] {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(title);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let caption = if kind == route::AssignmentInput::Gesture {
                        "描いて追加…"
                    } else {
                        "追加…"
                    };
                    let reason = unavailable_reason(&target, kind);
                    let available =
                        Screen::all().any(|screen| row_owner::accepts(&target, screen, kind, OPEN));
                    let response = ui
                        .add_enabled(available, egui::Button::new(caption))
                        .on_disabled_hover_text(reason.clone().unwrap_or_default());
                    super::super::access(&response, format!("{}に{}を追加", label(&target), title));
                    if response.clicked() {
                        let a = add(s, state, &target, kind);
                        state.small = if kind == route::AssignmentInput::Gesture {
                            SmallWindow::GestureDraw(GestureDraw {
                                purpose: GestureUse::Assign,
                                add: a,
                                points: vec![],
                                pattern: vec![],
                                replace: false,
                            })
                        } else {
                            SmallWindow::InputAdd(a)
                        };
                    }
                });
            });
            let row = rows.iter().find(|r| r.target == target);
            let groups = if let Some(row) = row {
                match kind {
                    route::AssignmentInput::MouseButton => row.mouse.clone(),
                    route::AssignmentInput::Gesture => row.gestures.clone(),
                    route::AssignmentInput::Ring => row.ring.clone(),
                }
            } else {
                vec![]
            };
            if let Some(reason) = unavailable_reason(&target, kind) {
                if !shown_reasons.contains(&reason) {
                    shown_reasons.push(reason.clone());
                    let response = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(&reason).color(ui.visuals().weak_text_color()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(&reason);
                    response.ctx.accesskit_node_builder(response.id, |node| {
                        node.set_description(reason.clone())
                    });
                }
            } else if groups.is_empty() {
                ui.weak("なし");
            }
            for row in assignment::rows(s, groups) {
                let input = assignment::input(&row.input);
                let screen_names = assignment::screens(&row);

                let reason = if row.destinations == [change::Destination::EditCommon] {
                    assignment::common_reason(
                        s,
                        &model::resolved(&s.ring_shortcuts, row.screens[0], &row.input, OPEN)
                            .action,
                        row.input.kind(),
                        ui.available_width() >= 730.0,
                    )
                } else {
                    let wide = ui.available_width() >= 730.0;
                    assignment::reason(s, row.screens[0], &row.input, wide).or_else(|| {
                        let note = assignment::annotation(s, row.screens[0], &row.input, wide);
                        row.screens
                            .iter()
                            .all(|&screen| {
                                assignment::annotation(s, screen, &row.input, wide) == note
                            })
                            .then_some(note)
                            .flatten()
                    })
                }
                .unwrap_or_default();
                let input_name = assignment::input_label(&row.input);
                ui.horizontal(|ui| {
                    ui.label(&input_name);
                    let remove = ui.button("×").on_hover_text("この画面で割り当てをやめる");
                    super::super::access(
                        &remove,
                        format!("{}の割り当てを外す: {}", row.input.label(), screen_names),
                    );
                    if remove.clicked() {
                        let request = change::Request::Assign(
                            row.destinations
                                .iter()
                                .map(|&destination| change::Assignment {
                                    destination,
                                    input: input.clone(),
                                    choice: change::Choice::None,
                                })
                                .collect(),
                        );
                        if row.destinations.len() > 1 {
                            state.small = SmallWindow::Confirm(Confirm::Remove(request));
                        } else {
                            apply(s, state, &request);
                        }
                    }
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        &screen_names,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::TextStyle::Body.resolve(ui.style()),
                            color: ui.visuals().text_color(),
                            ..Default::default()
                        },
                    );
                    if !reason.is_empty() {
                        let mut font = egui::TextStyle::Body.resolve(ui.style());
                        font.size -= 1.0;
                        job.append(
                            &format!(" {reason}"),
                            0.0,
                            egui::TextFormat {
                                font_id: font,
                                color: ui.visuals().weak_text_color(),
                                ..Default::default()
                            },
                        );
                    }
                    ui.add(egui::Label::new(job).wrap());
                });
            }
        }
    });
}

fn unavailable_reason(target: &Target, kind: route::AssignmentInput) -> Option<String> {
    if Screen::all().any(|s| row_owner::accepts(target, s, kind, OPEN)) {
        return None;
    }
    let screen = screen_of(target);
    route::assigned_route(&action(target), screen, kind, OPEN)
        .selectable
        .err()
        .map(|e| e.message())
}
