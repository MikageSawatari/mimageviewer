use super::*;
pub(crate) enum Use {
    Assignment(model::CandidateTarget, change::Input),
    Key(Chord),
}
pub(crate) struct Row {
    pub action: RingActionId,
    pub label: String,
    pub category: &'static str,
    pub reason: Option<String>,
    pub search: String,
    pub keys: String,
    pub places: String,
    pub current: bool,
    pub owner: Option<KeyAction>,
}
pub(crate) struct Draft {
    pub usage: Use,
    pub rows: Vec<Row>,
    pub search: String,
    pub category: String,
    pub unavailable: bool,
    pub choice: Option<change::Choice>,
    pub key: Option<KeyPick>,
    pub screen: Option<Screen>,
    pub offset: f32,
}
impl Draft {
    pub fn assignment(s: &Settings, target: model::CandidateTarget, input: change::Input) -> Self {
        let old = match target {
            model::CandidateTarget::Screen(screen) => match change::saved_value(
                &s.ring_shortcuts,
                change::Destination::Screen(screen),
                &input,
            ) {
                change::SavedValue::Action(a) => Some(a),
                _ => None,
            },
            model::CandidateTarget::EditCommon => match change::saved_value(
                &s.ring_shortcuts,
                change::Destination::EditCommon,
                &input,
            ) {
                change::SavedValue::Action(a) => Some(a),
                _ => None,
            },
            model::CandidateTarget::Grouped => {
                model::common(&s.ring_shortcuts, &input::as_model(&input), OPEN)
            }
        };
        let map = Keymap::for_assignment_preview(&s.keymap);
        let screens = model::screens(OPEN);
        let mut rows: Vec<_> = super::super::candidates::build_rows(target, input.kind(), OPEN)
            .into_iter()
            .map(|r| {
                let screen = row_owner::label_screen(&r.action, target, input.kind(), OPEN);
                let owner = row_owner::key(&r.action, screen);
                let place = row_owner::place(&row_owner::target(&r.action, screen), &screens, OPEN);
                let search = format!(
                    "{}\n{}\n{}\n{}",
                    r.accessible,
                    place,
                    r.action.label_for_context(route::legacy_context(screen)),
                    owner.map(controls::command_search_text).unwrap_or_default()
                )
                .to_lowercase();
                Row {
                    owner,
                    current: r.matches(old.as_ref().filter(|a| **a != RingActionId::None)),
                    places: model::PRIMARY
                        .iter()
                        .filter(|&&screen| {
                            route::assigned_route(
                                &route::canonical(r.action.clone(), screen, input.kind()),
                                screen,
                                input.kind(),
                                OPEN,
                            )
                            .selectable
                            .is_ok()
                        })
                        .map(|screen| screen.label())
                        .collect::<Vec<_>>()
                        .join("、"),
                    keys: owner
                        .map(|k| {
                            map.effective_chords(k)
                                .iter()
                                .map(|c| c.display_name())
                                .collect::<Vec<_>>()
                                .join("、")
                        })
                        .unwrap_or_default(),
                    category: super::super::candidates::category(&r.action, screen),
                    label: r.accessible,
                    reason: r.result.err().map(|r| r.message()),
                    search,
                    action: r.action,
                }
            })
            .collect();
        rows.sort_by_key(|r| {
            (
                !r.current,
                if target == model::CandidateTarget::Grouped {
                    model::PRIMARY
                        .iter()
                        .filter(|&&screen| {
                            route::assigned_route(
                                &route::canonical(r.action.clone(), screen, input.kind()),
                                screen,
                                input.kind(),
                                OPEN,
                            )
                            .selectable
                            .is_err()
                        })
                        .count()
                } else {
                    0
                },
            )
        });
        Self {
            usage: Use::Assignment(target, input),
            rows,
            search: String::new(),
            category: String::new(),
            unavailable: false,
            choice: None,
            key: None,
            screen: None,
            offset: 0.0,
        }
    }
    pub fn key(s: &Settings, chord: Chord) -> Self {
        let map = Keymap::for_assignment_preview(&s.keymap);
        let rows = KeyAction::all()
            .iter()
            .copied()
            .filter(|a| a.is_user_facing())
            .map(|a| {
                let reason = if map.effective_chords(a).contains(&chord) {
                    Some("この操作にもう入っています".into())
                } else if a.binding_policy() == crate::keymap::BindingPolicy::SingleModifier {
                    Some("修飾キー長押しの操作には追加できません".into())
                } else {
                    crate::keymap::parse_chord_for_action(a, &chord.display_name())
                        .err()
                        .map(|e| controls::key_input_error_message(&e).into())
                        .or_else(|| {
                            (map.effective_chords(a).len() >= 3
                                && !map.effective_chords(a).contains(&chord))
                            .then(|| key_pick::error(&change::KeyError::Full))
                        })
                };
                Row {
                    owner: Some(a),
                    current: false,
                    places: String::new(),
                    keys: map
                        .effective_chords(a)
                        .iter()
                        .map(|c| c.display_name())
                        .collect::<Vec<_>>()
                        .join("、"),
                    action: RingActionId::Key(a),
                    label: controls::contextual_key_action_label(a),
                    category: a.assignment_category(),
                    reason,
                    search: controls::command_search_text(a),
                }
            })
            .collect();
        Self {
            usage: Use::Key(chord),
            rows,
            search: String::new(),
            category: String::new(),
            unavailable: false,
            choice: None,
            key: None,
            screen: None,
            offset: 0.0,
        }
    }
}
pub(super) fn request(d: &Draft) -> Option<change::Request> {
    let Use::Assignment(target, input) = &d.usage else {
        return None;
    };
    let choice = d.choice.clone()?;
    let destinations: Vec<change::Destination> = match target {
        model::CandidateTarget::Grouped => model::PRIMARY
            .iter()
            .copied()
            .map(change::Destination::Screen)
            .collect(),
        model::CandidateTarget::Screen(s) => vec![change::Destination::Screen(*s)],
        model::CandidateTarget::EditCommon => vec![change::Destination::EditCommon],
    };
    let assignments = destinations
        .into_iter()
        .filter(|dest| match (&choice, dest) {
            (change::Choice::Action(a), change::Destination::Screen(s)) => {
                target != &model::CandidateTarget::Grouped
                    || route::assigned_route(
                        &route::canonical(a.clone(), *s, input.kind()),
                        *s,
                        input.kind(),
                        OPEN,
                    )
                    .selectable
                    .is_ok()
            }
            _ => true,
        })
        .map(|destination| change::Assignment {
            destination,
            input: input.clone(),
            choice: choice.clone(),
        })
        .collect();
    Some(change::Request::Assign(assignments))
}
pub(super) fn reason(s: &Settings, d: &Draft) -> Option<String> {
    if let Use::Key(_) = d.usage {
        let Some(k) = &d.key else {
            return Some("操作を選んでください".into());
        };
        let Some(p) = &k.preview else {
            return Some("操作を選んでください".into());
        };
        return match if k.remove_peers { &p.remove } else { &p.keep } {
            Ok(keys) if *keys != s.keymap && !p.owners.contains(&k.action) => None,
            Ok(_) => Some("この操作にもう入っています".into()),
            Err(e) => Some(key_pick::error(e)),
        };
    }
    let Some(r) = request(d) else {
        return Some("操作を選んでください".into());
    };
    match change::calculate(&s.ring_shortcuts, &r, OPEN) {
        Ok(c) if !c.saved.is_empty() => None,
        Ok(_) => Some("変わりません (今の設定と同じです)".into()),
        Err(_) => Some("この画面では使えません".into()),
    }
}
fn filter_control<R>(ui: &mut egui::Ui, width: f32, draw: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let (_, rect) = ui.allocate_space(egui::vec2(width, 32.0));
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    draw(&mut child)
}
fn family(row: &Row) -> Option<usize> {
    row.owner.and_then(crate::keymap::operation_family)
}
fn same_choice(
    a: &change::Choice,
    b: &change::Choice,
    a_family: Option<usize>,
    b_family: Option<usize>,
) -> bool {
    match (a, b) {
        (change::Choice::None, change::Choice::None)
        | (change::Choice::Inherit, change::Choice::Inherit) => true,
        (change::Choice::Action(a), change::Choice::Action(b)) => {
            a == b || a_family.is_some_and(|f| Some(f) == b_family)
        }
        _ => false,
    }
}

pub(super) fn body(ui: &mut egui::Ui, s: &Settings, d: &mut Draft, body_height: f32) {
    let top = ui.cursor().min.y;
    let category_width = super::super::candidates::category_width(ui).ceil();
    let key = matches!(d.usage, Use::Key(_));
    let screen_width = if key {
        Screen::all()
            .map(|s| super::super::candidates::combo_width(ui, &format!("画面: {}", s.label())))
            .fold(0.0, f32::max)
            .ceil()
    } else {
        0.0
    };
    let check_width = (ui
        .painter()
        .layout_no_wrap(
            "選べない操作と理由".into(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + ui.spacing().icon_width
        + ui.spacing().item_spacing.x
        + 2.0 * ui.spacing().button_padding.x)
        .ceil();
    let search_width = (ui.available_width()
        - category_width
        - screen_width
        - check_width
        - ui.spacing().item_spacing.x * if key { 3.0 } else { 2.0 })
    .floor()
    .max(120.0);
    ui.horizontal_wrapped(|ui| {
        let response = filter_control(ui, search_width, |ui| {
            crate::ime_focus::add_singleline(ui, &mut d.search, None, |e| {
                e.hint_text("操作を検索")
                    .desired_width((search_width - 8.0).max(1.0))
            })
        });
        super::super::access(&response, "操作を検索");
        super::super::candidates::category_filter(ui, &mut d.category, "pick_category");
        if key {
            let combo =
                filter_control(ui, screen_width, |ui| {
                    egui::ComboBox::from_id_salt("pick_screen")
                        .width(screen_width)
                        .selected_text(d.screen.map_or_else(
                            || "画面: すべて".into(),
                            |s| format!("画面: {}", s.label()),
                        ))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.screen, None, "すべて");
                            for screen in Screen::all() {
                                ui.selectable_value(&mut d.screen, Some(screen), screen.label());
                            }
                        })
                });
            super::super::access(&combo.response, "画面");
        }
        filter_control(ui, check_width, |ui| {
            ui.checkbox(&mut d.unavailable, "選べない操作と理由")
        });
    });
    let query = controls::command_query(&d.search);
    let mut special = Vec::new();
    if !d.unavailable {
        if let Use::Assignment(target, input) = &d.usage {
            let inherit = matches!(target, model::CandidateTarget::Screen(screen) if screen.is_added())
                && !matches!(
                    input,
                    change::Input::Button(MouseButtonSlot::Back | MouseButtonSlot::Forward)
                );
            let inherited = if let model::CandidateTarget::Screen(screen) = target {
                Some((
                    *screen,
                    change::inherited(&s.ring_shortcuts, *screen, input, OPEN),
                ))
            } else {
                None
            };
            if inherit {
                if let Some((screen, value)) = &inherited {
                    special.push((
                        row_owner::inherited_label(&value, *screen),
                        change::Choice::Inherit,
                    ));
                }
            }
            if !inherit
                || inherited
                    .as_ref()
                    .is_some_and(|(_, v)| v.action != RingActionId::None)
            {
                special.push(("なし".into(), change::Choice::None));
            }
        }
    }
    special.retain(|(text, _)| {
        !d.unavailable
            && (query.is_empty() || text.to_lowercase().contains(&query))
            && d.category.is_empty()
    });
    let mut seen = std::collections::HashSet::new();
    let visible: Vec<_> = d
        .rows
        .iter()
        .filter(|row| {
            if row.action == RingActionId::None
                || row.reason.is_some() != d.unavailable
                || (!query.is_empty() && !controls::search_matches(&row.search, &query))
                || (!d.category.is_empty() && row.category != d.category)
            {
                return false;
            }
            if let (Some(screen), RingActionId::Key(k)) = (d.screen, &row.action) {
                if !route::action_screens(*k).contains(&screen) {
                    return false;
                }
            }
            if !row.current {
                if let Some(f) = family(row) {
                    if !seen.insert(f) {
                        return false;
                    }
                }
            }
            true
        })
        .collect();
    let selected_family = match &d.choice {
        Some(change::Choice::Action(a)) => d.rows.iter().find(|r| r.action == *a).and_then(family),
        _ => None,
    };
    if d.choice.as_ref().is_some_and(|choice| {
        !special
            .iter()
            .any(|(_, c)| same_choice(choice, c, selected_family, None))
            && !visible.iter().any(|r| {
                r.reason.is_none()
                    && same_choice(
                        choice,
                        &change::Choice::Action(r.action.clone()),
                        selected_family,
                        family(r),
                    )
            })
    }) {
        d.choice = None;
        d.key = None;
    }
    let exact_visible = matches!(&d.choice, Some(change::Choice::Action(a)) if visible.iter().any(|r| r.action == *a));
    let current_count = visible.iter().take_while(|r| r.current).count();
    let width = super::super::scroll_content_width(ui);
    let columns = if matches!(d.usage, Use::Assignment(model::CandidateTarget::Grouped, _)) {
        "使える画面"
    } else {
        "今のキー"
    };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(width, super::super::ROW_HEIGHT),
        egui::Sense::hover(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Label,
            ui.is_enabled(),
            "候補の一覧の見出し",
        )
    });
    super::super::access(&response, "候補の一覧の見出し");
    super::super::paint_cells(
        ui,
        rect,
        &[
            super::super::Cell::new("操作", 2.5),
            super::super::Cell::new("分類", 1.5),
            super::super::Cell::new(columns, 1.0),
        ],
        false,
        true,
    );
    ui.separator();
    let remaining = (body_height - (ui.cursor().min.y - top)).max(0.0);
    let mut picked = None;
    let output = egui::ScrollArea::vertical()
        .id_salt("pick_rows")
        .vertical_scroll_offset(d.offset)
        .max_height(remaining)
        .auto_shrink([false, false])
        .show_rows(
            ui,
            super::super::ROW_HEIGHT,
            visible.len() + special.len(),
            |ui, range| {
                ui.set_width(width);
                for i in range {
                    if i >= current_count && i < current_count + special.len() {
                        let (text, choice) = &special[i - current_count];
                        let selected = matches!(
                            (&d.choice, choice),
                            (Some(change::Choice::None), change::Choice::None)
                                | (Some(change::Choice::Inherit), change::Choice::Inherit)
                        );
                        if super::super::table_row(
                            ui,
                            ("special", i),
                            text,
                            selected,
                            false,
                            &[
                                super::super::Cell::new(text, 2.5),
                                super::super::Cell::new("", 1.5),
                                super::super::Cell::new("", 1.0),
                            ],
                        )
                        .clicked()
                        {
                            picked = Some(choice.clone());
                        }
                        continue;
                    }
                    let index = if i < current_count {
                        i
                    } else {
                        i - special.len()
                    };
                    let row = visible[index];
                    let family = family(row);
                    let label = if row.current {
                        format!("{} (今の設定)", row.label)
                    } else {
                        family.map_or_else(
                            || row.label.clone(),
                            |f| {
                                format!(
                                    "{} ({})",
                                    crate::keymap::OPERATION_FAMILIES[f].title,
                                    row.owner
                                        .map(controls::key_action_context_label)
                                        .unwrap_or("")
                                )
                            },
                        )
                    };
                    let name = if row.current {
                        format!("今の設定: {}", row.label)
                    } else {
                        format!("操作の候補: {}", row.label)
                    };
                    let keys =
                        if matches!(d.usage, Use::Assignment(model::CandidateTarget::Grouped, _)) {
                            &row.places
                        } else {
                            &row.keys
                        };
                    let selected = d.choice.as_ref().is_some_and(|c| {
                        same_choice(
                            c,
                            &change::Choice::Action(row.action.clone()),
                            selected_family,
                            family,
                        ) && (!exact_visible
                            || matches!(c, change::Choice::Action(a) if *a == row.action))
                    });
                    let response = ui
                        .add_enabled_ui(row.reason.is_none(), |ui| {
                            super::super::table_row(
                                ui,
                                ("pick", i),
                                &name,
                                selected,
                                false,
                                &[
                                    super::super::Cell::new(&label, 2.5),
                                    super::super::Cell::new(
                                        row.reason.as_deref().unwrap_or(row.category),
                                        1.5,
                                    ),
                                    super::super::Cell::new(keys, 1.0),
                                ],
                            )
                        })
                        .inner;
                    if let Some(reason) = &row.reason {
                        response.clone().on_disabled_hover_text(reason);
                    }
                    if response.clicked() {
                        picked = Some(change::Choice::Action(row.action.clone()));
                    }
                }
            },
        );
    d.offset = output.state.clamped_offset().y;
    if let Some(choice) = picked {
        if let (Use::Key(chord), change::Choice::Action(RingActionId::Key(a))) = (&d.usage, &choice)
        {
            let mut k = KeyPick::new(*a);
            k.select(chord.display_name());
            key_preview(s, &mut k);
            d.key = Some(k);
        }
        d.choice = Some(choice);
    }
}

pub(super) fn result(ui: &mut egui::Ui, s: &Settings, d: &mut Draft) {
    if let Some(change::Choice::Action(action)) = &d.choice {
        if let Some(owner) = d
            .rows
            .iter()
            .find(|r| r.action == *action)
            .and_then(|r| r.owner)
        {
            if let Some(family) = d.rows.iter().find(|r| r.action == *action).and_then(family) {
                let mut selected = owner;
                let number = egui::ComboBox::from_id_salt("pick_number")
                    .selected_text(format!(
                        "番号 {}",
                        crate::keymap::OPERATION_FAMILIES[family]
                            .actions
                            .iter()
                            .position(|a| *a == owner)
                            .unwrap()
                            + 1
                    ))
                    .show_ui(ui, |ui| {
                        for (i, &a) in crate::keymap::OPERATION_FAMILIES[family]
                            .actions
                            .iter()
                            .enumerate()
                        {
                            let response =
                                ui.selectable_value(&mut selected, a, (i + 1).to_string());
                            super::super::access(&response, format!("候補の番号: {}", i + 1));
                        }
                    });
                super::super::access(&number.response, "候補の番号");
                if selected != owner {
                    if let Some(row) = d.rows.iter().find(|r| r.owner == Some(selected)) {
                        d.choice = Some(change::Choice::Action(row.action.clone()));
                        if let Use::Key(chord) = d.usage {
                            let mut k = KeyPick::new(selected);
                            k.select(chord.display_name());
                            key_preview(s, &mut k);
                            d.key = Some(k);
                        }
                    }
                }
            }
        }
    }
    if let Some(k) = &mut d.key {
        key_pick::result(ui, s, k);
        return;
    }
    if let Some(change::Choice::Action(a)) = &d.choice {
        if let Some(owner) = d
            .rows
            .iter()
            .find(|row| row.action == *a)
            .and_then(|row| row.owner)
        {
            ui.add(egui::Label::new(owner.description()).truncate())
                .on_hover_text(owner.description());
        }
    }
    if d.choice.is_none() {
        if let Some(message) = reason(s, d) {
            ui.label(message);
        }
    } else {
        let _ = windows::action_diff(ui, s, request(d));
        if let (
            Use::Assignment(model::CandidateTarget::Grouped, input),
            Some(change::Choice::Action(action)),
        ) = (&d.usage, &d.choice)
        {
            for &screen in model::PRIMARY {
                if let Err(reason) = route::assigned_route(
                    &route::canonical(action.clone(), screen, input.kind()),
                    screen,
                    input.kind(),
                    OPEN,
                )
                .selectable
                {
                    ui.label(format!(
                        "{}: 変わりません ({})",
                        screen.label(),
                        reason.message()
                    ));
                }
            }
        }
    }
}
pub(super) fn accept(s: &mut Settings, state: &mut State, d: &Draft) {
    if let Some(k) = &d.key {
        if let Ok(map) = change::add_key(&s.keymap, k.action, k.key_text(), k.remove_peers) {
            s.keymap = map;
            state.changed();
        }
    } else if let Some(r) = request(d) {
        apply(s, state, &r);
    }
}
