use super::*;
pub(super) fn draw(ui: &mut egui::Ui, s: &Settings, state: &mut State) {
    let search_width = (ui.available_width() - 130.0 - ui.spacing().item_spacing.x)
        .max(80.0)
        .floor();
    ui.horizontal(|ui| {
        let name = crate::ime_focus::add_singleline(ui, &mut state.filters.name, None, |e| {
            e.id_salt("operation_screen_name_filter")
                .hint_text("操作の名前で検索")
                .desired_width(search_width)
        });
        super::super::access(&name, "操作の名前で検索");
        let key = crate::ime_focus::add_singleline(ui, &mut state.filters.key, None, |e| {
            e.id_salt("operation_screen_key_filter")
                .hint_text("キーで絞り込む")
                .desired_width(130.0)
        });
        super::super::access(&key, "キーで絞り込む");
    });
    let mut count_slot = None;
    ui.horizontal_wrapped(|ui| {
        let screen_combo = egui::ComboBox::from_id_salt("screen_filter")
            .width(filter_width(ui, "画面: すべて"))
            .truncate()
            .selected_text(format!(
                "画面: {}",
                state.filters.screen.map_or("すべて", |v| v.label())
            ))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.filters.screen, None, "すべて");
                for v in Screen::all() {
                    ui.selectable_value(&mut state.filters.screen, Some(v), v.label());
                }
            });
        super::super::access(&screen_combo.response, "画面");
        screen_combo
            .response
            .on_hover_text(state.filters.screen.map_or("すべて", Screen::label));
        let categories = state.cache.as_ref().unwrap().categories.clone();
        let category_combo = egui::ComboBox::from_id_salt("category_filter")
            .width(filter_width(ui, "分類: すべて"))
            .truncate()
            .selected_text(format!(
                "分類: {}",
                if state.filters.category.is_empty() {
                    "すべて"
                } else {
                    &state.filters.category
                }
            ))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.filters.category, String::new(), "すべて");
                for c in categories {
                    ui.selectable_value(&mut state.filters.category, c.into(), c);
                }
            });
        super::super::access(&category_combo.response, "分類");
        category_combo
            .response
            .on_hover_text(if state.filters.category.is_empty() {
                "すべて"
            } else {
                &state.filters.category
            });
        let assignment_combo = egui::ComboBox::from_id_salt("assignment_filter")
            .width(filter_width(ui, "割り当て: すべて"))
            .truncate()
            .selected_text(format!("割り当て: {}", state.filters.assignment.label()))
            .show_ui(ui, |ui| {
                for value in AssignmentFilter::ALL {
                    ui.selectable_value(&mut state.filters.assignment, value, value.label());
                }
            });
        super::super::access(&assignment_combo.response, "割り当て");
        assignment_combo
            .response
            .on_hover_text(state.filters.assignment.label());
        count_slot = Some(ui.allocate_exact_size(
            egui::vec2(52.0, ui.spacing().interact_size.y),
            egui::Sense::hover(),
        ));
        if ui
            .add_enabled(
                !state.filters.is_empty(),
                egui::Button::new("絞り込みを消す"),
            )
            .clicked()
        {
            state.filters = Filters::default();
        }
        let count = state.cache.as_ref().unwrap().conflicts.len();
        if count > 0 && ui.button(format!("重なり {count} 件")).clicked() {
            state.filters = Filters::default();
            state.filters.assignment = AssignmentFilter::Conflicts;
        }
    });
    let rows = state.cache.as_ref().unwrap().rows.clone();
    let query = controls::command_query(&state.filters.name);
    let key = state.filters.key.to_lowercase();
    let visible: Vec<_> = rows
        .iter()
        .filter(|r| {
            let name = query.is_empty()
                || match r.target {
                    Target::Key(k) => controls::command_matches_query(k, &query),
                    _ => format!(
                        "{} {} {}",
                        r.label,
                        r.place,
                        action(&r.target)
                            .label_for_context(route::legacy_context(screen_of(&r.target)))
                    )
                    .to_lowercase()
                    .contains(&query),
                };
            let screen = state.filters.screen.is_none_or(|screen| {
                r.mouse.iter().chain(&r.gestures).chain(&r.ring).any(|g| g.screens.contains(&screen)) || matches!(r.target, Target::Key(k) if route::action_screens(k).contains(&screen))
                    || route::AssignmentInput::all()
                        .iter()
                        .any(|&kind| row_owner::accepts(&r.target, screen, kind, OPEN))
            });
            name && screen
                && (state.filters.category.is_empty() || state.filters.category == r.category)
                && (key.is_empty() || r.keys.join(" ").to_lowercase().contains(&key))
                && match state.filters.assignment {
                    AssignmentFilter::All => true,
                    AssignmentFilter::Any => {
                        !r.keys.is_empty()
                            || !r.mouse.is_empty()
                            || !r.gestures.is_empty()
                            || !r.ring.is_empty()
                    }
                    AssignmentFilter::Keys => !r.keys.is_empty(),
                    AssignmentFilter::Mouse => !r.mouse.is_empty(),
                    AssignmentFilter::Gestures => !r.gestures.is_empty(),
                    AssignmentFilter::Ring => !r.ring.is_empty(),
                    AssignmentFilter::ChangedKeys => matches!(r.target, Target::Key(k)
                        if s.keymap.overrides.iter().any(|v| v.action == k.ini_name())),
                    AssignmentFilter::Conflicts => r.conflict,
                    AssignmentFilter::Inactive => r.inactive,
                }
        })
        .collect();
    if state
        .selected
        .as_ref()
        .is_some_and(|t| !visible.iter().any(|r| r.target == *t))
    {
        state.selected = None;
    }
    let grouped = state.filters.name.is_empty()
        && state.filters.key.is_empty()
        && state.filters.assignment == AssignmentFilter::All;
    let entries = if grouped {
        super::super::families::arrange(
            &visible,
            |r| match r.target {
                Target::Key(k) => Some(k),
                _ => None,
            },
            &Default::default(),
        )
    } else {
        (0..visible.len())
            .map(super::super::families::Entry::Action)
            .collect()
    };

    if let Some((rect, response)) = count_slot {
        let text = format!("{} 件", entries.len());
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            &text,
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        );
        super::super::access(&response, text);
    }
    let compact = ui.available_width() < 640.0;
    let header = if compact {
        vec![
            super::super::Cell::new("操作", 2.5),
            super::super::Cell::new("キー", 1.0),
            super::super::Cell::new("そのほか", 2.0),
        ]
    } else {
        vec![
            super::super::Cell::new("操作", 2.5),
            super::super::Cell::new("キー", 1.0),
            super::super::Cell::new("マウス", 1.0),
            super::super::Cell::new("ジェスチャ", 1.0),
            super::super::Cell::new("リング", 1.0),
        ]
    };
    let (header_rect, header_response) = ui.allocate_exact_size(
        egui::vec2(
            super::super::scroll_content_width(ui),
            super::super::ROW_HEIGHT,
        ),
        egui::Sense::hover(),
    );
    header_response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Label,
            ui.is_enabled(),
            "操作の一覧の見出し",
        )
    });
    super::super::access(&header_response, "操作の一覧の見出し");
    super::super::paint_cells(ui, header_rect, &header, false, true);
    let content_width = super::super::scroll_content_width(ui);
    let reveal = state.revealed_operation().and_then(|target| {
        entries.iter().position(|entry| match entry {
            super::super::families::Entry::Action(n) => visible[*n].target == *target,
            super::super::families::Entry::Family { members, .. } => {
                members.iter().any(|&n| visible[n].target == *target)
            }
        })
    });
    let mut area = egui::ScrollArea::vertical()
        .id_salt("operation_screen_rows")
        .auto_shrink([false, false]);
    if let Some(i) = reveal {
        area = area.vertical_scroll_offset(i as f32 * super::super::row_step(ui));
    }
    let conflicts = state.cache.as_ref().unwrap().conflicts.clone();
    area.show_rows(ui, super::super::ROW_HEIGHT, entries.len(), |ui, range| {
        ui.set_max_width(content_width);
        for i in range {
            draw_row(ui, s, state, &visible, &entries[i], &conflicts, i, compact);
        }
    });
    if reveal.is_some() {
        state.reveal = None;
    }
}
fn row_parts<'a>(
    visible: &[&'a super::super::catalog::Row],
    entry: &super::super::families::Entry,
) -> (&'a super::super::catalog::Row, String, Vec<usize>, bool) {
    match entry {
        super::super::families::Entry::Action(n) => {
            (visible[*n], visible[*n].label.clone(), vec![*n], false)
        }
        super::super::families::Entry::Family { id, members } => (
            visible[members[0]],
            crate::keymap::OPERATION_FAMILIES[*id].title.to_owned(),
            members.clone(),
            true,
        ),
    }
}
fn draw_row(
    ui: &mut egui::Ui,
    s: &Settings,
    state: &mut State,
    visible: &[&super::super::catalog::Row],
    entry: &super::super::families::Entry,
    conflicts: &[crate::keymap::BindingConflict],
    i: usize,
    compact: bool,
) {
    let (row, title, members, group) = row_parts(visible, entry);
    let summary = |get: fn(&super::super::catalog::Row) -> bool| {
        let count = members.iter().filter(|&&n| get(&visible[n])).count();
        if count == 0 {
            "-".into()
        } else {
            format!("{count} 個")
        }
    };
    let keys = if group {
        summary(|r| !r.keys.is_empty())
    } else {
        row.keys.join("、")
    };
    let mouse = if group {
        summary(|r| !r.mouse.is_empty())
    } else {
        groups(&row.mouse)
    };
    let gestures = if group {
        vec![(summary(|r| !r.gestures.is_empty()), true)]
    } else {
        parts(s, &row.gestures, route::AssignmentInput::Gesture)
    };
    let rings = if group {
        vec![(summary(|r| !r.ring.is_empty()), true)]
    } else {
        parts(s, &row.ring, route::AssignmentInput::Ring)
    };
    let mut other = Vec::new();
    for (has, mut values) in [
        (!row.mouse.is_empty(), vec![(mouse.clone(), true)]),
        (!row.gestures.is_empty(), gestures.clone()),
        (!row.ring.is_empty(), {
            let mut p = rings.clone();
            if !group {
                p.insert(0, ("リング ".into(), true));
            }
            p
        }),
    ] {
        if has || group && values.iter().any(|p| p.0 != "-") {
            if !other.is_empty() {
                other.push((" / ".into(), true));
            }
            other.append(&mut values);
        }
    }
    let key_values = if group {
        vec![keys.clone()]
    } else {
        row.keys.clone()
    };
    let warning_keys: Vec<_> = if group && members.iter().any(|&n| visible[n].conflict) {
        key_values.clone()
    } else {
        conflicts
            .iter()
            .filter(|c| matches!(row.target,Target::Key(k) if c.action==k||c.other_action==Some(k)))
            .map(|c| c.chord.display_name())
            .collect()
    };
    let mut cells = vec![
        super::super::Cell::new(&title, 2.5).suffix(Some(&row.place)),
        if group {
            super::super::Cell::new(" ", 1.0)
        } else {
            super::super::Cell::new(if keys.is_empty() { "-" } else { &keys }, 1.0).kind(
                super::super::CellKind::WarningKeys(&key_values, &warning_keys),
            )
        },
    ];
    if compact {
        cells.push(super::super::Cell::new("", 2.0).kind(super::super::CellKind::Segments(&other)));
    } else {
        cells.push(super::super::Cell::new(&mouse, 1.0));
        cells.push(
            super::super::Cell::new("", 1.0).kind(super::super::CellKind::Segments(&gestures)),
        );
        cells.push(super::super::Cell::new("", 1.0).kind(super::super::CellKind::Segments(&rings)));
    }
    let selected = members
        .iter()
        .any(|&n| state.selected.as_ref() == Some(&visible[n].target));
    let response = super::super::table_row(
        ui,
        ("operation_screen_row", i),
        &format!("操作を選ぶ: {} / {}", row.place, title),
        selected,
        false,
        &cells,
    );
    if group {
        let total = if compact { 5.5 } else { 6.5 };
        let x = response.rect.left() + response.rect.width() * 2.5 / total + 4.0;
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = (response.rect.width() / total - 8.0).floor();
        job.wrap.max_rows = 1;
        job.append(
            &keys,
            0.0,
            egui::TextFormat {
                font_id: egui::TextStyle::Body.resolve(ui.style()),
                color: ui.visuals().text_color(),
                ..Default::default()
            },
        );
        if members.iter().any(|&n| visible[n].conflict) {
            job.append(
                " 重なりあり",
                0.0,
                egui::TextFormat {
                    font_id: egui::TextStyle::Body.resolve(ui.style()),
                    color: ui.visuals().warn_fg_color,
                    ..Default::default()
                },
            );
        }
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(x, response.rect.center().y - galley.size().y * 0.5),
            galley,
            ui.visuals().text_color(),
        );
    }
    if group {
        let numbers: Vec<_> = members
            .iter()
            .filter_map(|&n| {
                if let Target::Key(k) = visible[n].target {
                    let family = crate::keymap::operation_family(k)?;
                    let index = crate::keymap::OPERATION_FAMILIES[family]
                        .actions
                        .iter()
                        .position(|a| *a == k)?;
                    (!visible[n].keys.is_empty()
                        || !visible[n].mouse.is_empty()
                        || !visible[n].gestures.is_empty()
                        || !visible[n].ring.is_empty())
                    .then_some((index + 1).to_string())
                } else {
                    None
                }
            })
            .collect();
        response
            .clone()
            .on_hover_text(format!("割り当てのある番号: {}", numbers.join("、")));
    }
    let explanation = match &row.target {
        Target::Key(action) => controls::key_action_detail_label(*action),
        Target::Ring { action, context } => controls::ring_action_detail_label(action, *context),
    };
    let mut description = format!(
        "{title} ({})\n{explanation}\nキー: {keys}\nマウス: {}\nジェスチャ: {}\nリング: {}",
        row.place,
        if group {
            mouse.clone()
        } else {
            full_groups(s, &row.mouse)
        },
        if group {
            gestures.iter().map(|p| p.0.as_str()).collect::<String>()
        } else {
            full_groups(s, &row.gestures)
        },
        if group {
            rings.iter().map(|p| p.0.as_str()).collect::<String>()
        } else {
            full_groups(s, &row.ring)
        }
    );
    if group && members.iter().any(|&n| visible[n].conflict) {
        description.push_str("\n重なりあり");
    }
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_description(description.clone());
    });
    response.clone().on_hover_text(description);
    if response.clicked() && !selected {
        state.selected = Some(row.target.clone());
    }
    if members
        .iter()
        .any(|&n| state.revealed_operation() == Some(&visible[n].target))
    {
        response.scroll_to_me(Some(egui::Align::Center));
        state.reveal = None;
    }
}

fn full_groups(s: &Settings, rows: &[super::super::catalog::InputGroup]) -> String {
    if rows.is_empty() {
        "-".into()
    } else {
        rows.iter()
            .map(|g| {
                if g.screens.is_empty() {
                    let reason = assignment::common_reason(s, &g.input, true).unwrap_or_default();
                    return format!("{} (編集画面で共通: {reason})", g.input.label());
                }
                format!(
                    "{} ({})",
                    g.input.label(),
                    g.screens
                        .iter()
                        .map(|&screen| {
                            model::resolved(&s.ring_shortcuts, screen, &g.input, OPEN)
                                .unavailable_message(screen, g.input.kind(), OPEN)
                                .or_else(|| assignment::reason(s, screen, &g.input, true))
                                .map_or_else(
                                    || screen.label().to_owned(),
                                    |reason| format!("{}: {reason}", screen.label()),
                                )
                        })
                        .collect::<Vec<_>>()
                        .join("、")
                )
            })
            .collect::<Vec<_>>()
            .join("、")
    }
}
fn groups(rows: &[super::super::catalog::InputGroup]) -> String {
    if rows.is_empty() {
        "-".into()
    } else {
        rows.iter()
            .map(|g| assignment::input_label(&g.input))
            .collect::<Vec<_>>()
            .join("、")
    }
}

fn parts(
    s: &Settings,
    groups: &[super::super::catalog::InputGroup],
    kind: route::AssignmentInput,
) -> Vec<(String, bool)> {
    let mut parts = Vec::new();
    for group in groups {
        if !parts.is_empty() {
            parts.push(("、".into(), true));
        }
        parts.push((
            assignment::input_label(&group.input),
            group
                .screens
                .iter()
                .any(|&screen| super::super::right_drag::input_works(s, screen, kind)),
        ));
    }
    if parts.is_empty() {
        parts.push(("-".into(), false));
    }
    parts
}

fn filter_width(ui: &egui::Ui, label: &str) -> f32 {
    (ui.painter()
        .layout_no_wrap(
            label.into(),
            egui::TextStyle::Button.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + 2.0 * ui.spacing().button_padding.x
        + ui.spacing().interact_size.y
        + 8.0)
        .ceil()
}
