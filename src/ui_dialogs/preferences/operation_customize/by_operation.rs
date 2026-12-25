use super::*;
use crate::ring_shortcut::format_mouse_gesture_pattern;
use controls::OperationOverviewTarget as Target;
use std::sync::Arc;

pub(crate) struct Rows {
    revision: u64,
    opened: &'static [Screen],
    values: Arc<Vec<Row>>,
    native_rows: Arc<Vec<Row>>,
}
#[derive(Clone)]
pub struct InputGroup {
    pub input: Input,
    pub screens: Vec<Screen>,
}
fn input_label(input: &Input) -> String {
    match input {
        Input::Ring(d) => d.label().into(),
        _ => input.label(),
    }
}
fn group_values(groups: &[InputGroup], screen: Option<Screen>) -> String {
    groups
        .iter()
        .filter_map(|g| {
            if let Some(screen) = screen {
                g.screens.contains(&screen).then(|| input_label(&g.input))
            } else {
                Some(format!(
                    "{} ({})",
                    input_label(&g.input),
                    g.screens
                        .iter()
                        .map(|s| s.label())
                        .collect::<Vec<_>>()
                        .join("、")
                ))
            }
        })
        .collect::<Vec<_>>()
        .join("、")
}
#[derive(Clone)]
pub struct Row {
    pub target: Target,
    pub label: String,
    pub place: String,
    pub category: &'static str,
    pub keys: Vec<String>,
    pub mouse: Vec<InputGroup>,
    pub gestures: Vec<InputGroup>,
    pub ring: Vec<InputGroup>,
    pub conflict: bool,
}
fn matches(target: &Target, action: &RingActionId, screen: Screen) -> bool {
    row_owner::target(action, screen) == *target
}

pub(in crate::ui_dialogs::preferences) fn build(state: &mut PreferencesState) -> Arc<Vec<Row>> {
    let revision = state.operation_revision();
    if let Some(rows) = &state.operation_view.rows {
        if rows.revision == revision {
            return Arc::clone(&rows.values);
        }
    }
    state.operation_view.cache.rebuilds[2] += 1;
    let cache = state.command_keymap();
    let patterns = by_input::cached_patterns(state);
    let mut values: Vec<Row> = if let Some(previous) = &state.operation_view.rows {
        previous
            .values
            .iter()
            .cloned()
            .map(|mut row| {
                row.mouse.clear();
                row.ring.clear();
                row.gestures.clear();
                if let Target::Key(k) = row.target {
                    row.keys = cache.keymap.chord_labels(k);
                    row.conflict = cache
                        .conflicts
                        .iter()
                        .any(|c| c.action == k || c.other_action == Some(k));
                }
                row
            })
            .collect()
    } else {
        KeyAction::all()
            .iter()
            .copied()
            .filter(|a| a.is_user_facing())
            .map(|a| Row {
                target: Target::Key(a),
                place: String::new(),
                label: row_owner::key_label(a),
                category: a.assignment_category(),
                keys: cache.keymap.chord_labels(a),
                mouse: vec![],
                gestures: vec![],
                ring: vec![],
                conflict: cache
                    .conflicts
                    .iter()
                    .any(|c| c.action == a || c.other_action == Some(a)),
            })
            .collect()
    };
    values.retain(|r| matches!(r.target, Target::Key(_)));
    let native_rows = if let Some(previous) = state
        .operation_view
        .rows
        .as_ref()
        .filter(|r| r.opened == state.assignment_screens)
    {
        Arc::clone(&previous.native_rows)
    } else {
        let mut native = Vec::new();
        {
            for &context in RingShortcutContext::all() {
                let s = route::screen_for_context(context);
                for a in RingActionId::available_for_context(context)
                    .into_iter()
                    .filter(|a| *a != RingActionId::None && row_owner::key(a, s).is_none())
                {
                    native.push(Row {
                        label: row_owner::label(&a, s),
                        place: String::new(),
                        category: candidates::category(&a, s),
                        target: Target::Ring { context, action: a },
                        keys: vec![],
                        mouse: vec![],
                        gestures: vec![],
                        ring: vec![],
                        conflict: false,
                    });
                }
            }
        }
        for s in model::display_screens(state) {
            for input in route::AssignmentInput::all() {
                for (a, result) in candidates::inventory(s, input, state.assignment_screens) {
                    if a == RingActionId::None || result.is_err() {
                        continue;
                    }
                    let target = row_owner::target(&a, s);
                    if matches!(target, Target::Ring { .. })
                        && !native.iter().any(|r| r.target == target)
                    {
                        native.push(Row {
                            target,
                            label: row_owner::label(&a, s),
                            place: String::new(),
                            category: candidates::category(&a, s),
                            keys: vec![],
                            mouse: vec![],
                            gestures: vec![],
                            ring: vec![],
                            conflict: false,
                        });
                    }
                }
            }
        }
        Arc::new(native)
    };
    values.extend(native_rows.iter().cloned());
    for s in model::display_screens(state) {
        let inputs = [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ]
        .into_iter()
        .map(Input::Button)
        .chain(RingDirection::all().iter().copied().map(Input::Ring))
        .chain(patterns.iter().cloned().map(Input::Gesture));
        for input in inputs {
            let assigned = model::resolved(
                &state.settings.ring_shortcuts,
                s,
                &input,
                state.assignment_screens,
            );
            if assigned.action == RingActionId::None {
                continue;
            }
            // An inherited value that does nothing here is not an assignment of
            // this screen; the input tab still shows it with its reason.
            if matches!(
                assigned.source,
                route::AssignmentSource::Image | route::AssignmentSource::EditCommon
            ) && assigned
                .unavailable_message(s, input.kind(), state.assignment_screens)
                .is_some()
            {
                continue;
            }
            let action = route::canonical(assigned.action, s, input.kind());
            let owner = row_owner::target(&action, s);
            // Keep an unsupported saved native value visible, with its reason
            // in the editor, rather than attributing it to unrelated key rows.
            if !values.iter().any(|r| r.target == owner) {
                values.push(Row {
                    target: owner.clone(),
                    label: row_owner::label(&action, s),
                    place: String::new(),
                    category: candidates::category(&action, s),
                    keys: vec![],
                    mouse: vec![],
                    gestures: vec![],
                    ring: vec![],
                    conflict: false,
                });
            }
            for row in values.iter_mut().filter(|r| r.target == owner) {
                let groups = match &input {
                    Input::Button(_) => &mut row.mouse,
                    Input::Ring(_) => &mut row.ring,
                    Input::Gesture(_) => &mut row.gestures,
                    _ => continue,
                };
                if let Some(g) = groups.iter_mut().find(|g| g.input == input) {
                    g.screens.push(s);
                } else {
                    groups.push(InputGroup {
                        input: input.clone(),
                        screens: vec![s],
                    });
                }
            }
        }
    }
    let screens = model::display_screens(state);
    for row in &mut values {
        row.place = row_owner::place(&row.target, &screens, state.assignment_screens);
    }
    let values = Arc::new(values);
    state.operation_view.rows = Some(Rows {
        revision,
        opened: state.assignment_screens,
        values: Arc::clone(&values),
        native_rows,
    });
    values
}
pub(super) const EDITOR_HEIGHT: f32 = 288.0;

pub fn draw(ui: &mut egui::Ui, state: &mut PreferencesState) {
    if !state.operation_view.cache.in_operation_render {
        state.refresh_operation_revision();
    }
    // Reserve the parent width independently of child contents.
    let pixels_per_point = ui.ctx().pixels_per_point();
    let editor_width = (ui.available_width() * pixels_per_point).floor() / pixels_per_point;
    let filters_before = state.operation_view.filters.clone();
    filters(ui, state);
    let cache = state.command_keymap();
    let overridden = controls::raw_overridden_actions(&state.settings.keymap);
    let rows = build(state);
    let query = state
        .operation_view
        .filters
        .command_filter
        .trim()
        .to_lowercase();
    let visible: Vec<_> = rows
        .iter()
        .filter(|r| {
            let has = |groups: &[InputGroup]| {
                groups.iter().any(|g| {
                    state
                        .operation_view
                        .filters
                        .filter_screen
                        .is_none_or(|s| g.screens.contains(&s))
                })
            };
            let assigned = !r.keys.is_empty() || has(&r.mouse) || has(&r.gestures) || has(&r.ring);
            (r.label.to_lowercase().contains(&query)
                || match &r.target {
                    Target::Key(k) => controls::command_matches_query(*k, &query),
                    Target::Ring { context, action } => {
                        r.place.to_lowercase().contains(&query)
                            || action
                                .label_for_context(*context)
                                .to_lowercase()
                                .contains(&query)
                            || controls::ring_action_detail_label(action, *context)
                                .to_lowercase()
                                .contains(&query)
                    }
                })
                && (state.operation_view.filters.category.is_empty()
                    || state.operation_view.filters.category == r.category)
                && (state
                    .operation_view
                    .filters
                    .command_key_filter
                    .trim()
                    .is_empty()
                    || r.keys.iter().any(|k| {
                        k.to_lowercase().contains(
                            &state
                                .operation_view
                                .filters
                                .command_key_filter
                                .trim()
                                .to_lowercase(),
                        )
                    }))
                && (state.operation_view.filters.command_assignment_filter
                    != CommandAssignmentFilter::Assigned
                    || assigned)
                && match state.operation_view.filters.input_filter {
                    1 => !r.keys.is_empty(),
                    2 => has(&r.mouse),
                    3 => has(&r.gestures),
                    4 => has(&r.ring),
                    5 => r.conflict,
                    6 => matches!(r.target,Target::Key(k) if overridden.contains(&k)),
                    _ => true,
                }
                && state
                    .operation_view
                    .filters
                    .filter_screen
                    .is_none_or(|s| match &r.target {
                        Target::Key(k) => {
                            has(&r.mouse)
                                || has(&r.gestures)
                                || has(&r.ring)
                                || route::action_screens(*k).contains(&s)
                                || route::AssignmentInput::all().iter().any(|&i| {
                                    row_owner::accepts(&r.target, s, i, state.assignment_screens)
                                })
                        }
                        Target::Ring { .. } => {
                            has(&r.mouse)
                                || has(&r.gestures)
                                || has(&r.ring)
                                || route::AssignmentInput::all().iter().any(|&i| {
                                    row_owner::accepts(&r.target, s, i, state.assignment_screens)
                                })
                        }
                    })
        })
        .collect();
    // Changing the filters ends the edit, so a row they hide is no longer the one being
    // edited. An edit which removes its own row from the list keeps the editor open.
    if filters_before != state.operation_view.filters
        && !visible
            .iter()
            .any(|r| state.operation_view.selected.as_ref() == Some(&r.target))
    {
        state.operation_view.selected = None;
    }
    let width = editor_width - ui.spacing().scroll.allocated_width();
    ui.allocate_ui_with_layout(
        egui::vec2(width, ROW_HEIGHT),
        egui::Layout::top_down(egui::Align::Min),
        |ui| {
            table_header(
                ui,
                &[
                    ("操作", 0.26),
                    ("キー", 0.28),
                    ("マウス", 0.14),
                    ("ジェスチャ", 0.16),
                    ("リング / X+方向", 0.16),
                ],
            )
        },
    );
    // Content never changes these budgets. Small windows reserve 65% for the editor.
    let available = ui.available_height().max(0.0);
    let minimum_list = (5.0 * row_step(ui) - ui.spacing().item_spacing.y).min(available);
    let gap = ui
        .spacing()
        .item_spacing
        .y
        .min((available - minimum_list).max(0.0));
    let reserve = EDITOR_HEIGHT.min((available - minimum_list - gap).max(available * 0.65));
    let list_height = (available - reserve - gap).max(0.0);
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            egui::Id::unique("operation_height_budget"),
            (ui.available_height(), reserve, list_height),
        );
        d.insert_temp(
            egui::Id::unique("operation_height_spacing"),
            ui.spacing().item_spacing.y,
        )
    });
    let content_height =
        (visible.len() as f32 * row_step(ui) - ui.spacing().item_spacing.y).max(0.0);
    // The bar's width stays reserved without the bar, so the columns keep the header's place.
    let scrolls = content_height > list_height;
    let id = ui.make_persistent_id(egui::IdSalt::new("operation_virtual_rows"));
    let previous = egui::scroll_area::State::load(ui.ctx(), id).unwrap_or_default();
    let reveal = std::mem::take(&mut state.operation_view.reveal_selected);
    let position = if reveal
        && let Some(index) = visible
            .iter()
            .position(|r| state.operation_view.selected.as_ref() == Some(&r.target))
    {
        let top = index as f32 * row_step(ui);
        let offset = previous.unclamped_offset().y;
        let position = if top < offset {
            top
        } else {
            offset.max(top + ROW_HEIGHT - list_height)
        };
        egui::scroll_area::ExternalScrollPosition::Set(position)
    } else {
        egui::scroll_area::ExternalScrollPosition::Sync(previous.unclamped_offset().y)
    };
    let scroll = egui::ScrollArea::vertical()
        .scroll_source(egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::DragScroll::Always,
            ..Default::default()
        })
        .id_salt("operation_virtual_rows")
        .max_width(if scrolls { editor_width } else { width })
        .scroll_bar_visibility(if scrolls {
            egui::scroll_area::ScrollBarVisibility::AlwaysVisible
        } else {
            egui::scroll_area::ScrollBarVisibility::AlwaysHidden
        })
        .min_scrolled_height(list_height)
        .max_height(list_height)
        .content_margin(egui::Margin::ZERO)
        .auto_shrink([true, false])
        .external_vertical_scroll(egui::scroll_area::ExternalVerticalScroll {
            content_height,
            position,
            interaction_session: id,
            interaction_id: id.with("input"),
        });
    let output = scroll.show_rows(ui, ROW_HEIGHT, visible.len(), |ui, range| {
        for i in range {
            let r = visible[i];
            let context = match &r.target {
                Target::Key(k) => k.context().description(),
                Target::Ring { .. } => r.place.as_str(),
            };
            let notices = match r.target {
                Target::Key(k) => key_status::notices(&cache.conflicts, k),
                _ => vec![],
            };
            let warning_keys: Vec<_> = notices.iter().map(|n| n.chord.display_name()).collect();
            let warning = key_status::description(&notices);
            let name = format!(
                "操作を選ぶ: {} / {}{}",
                context,
                r.label,
                if warning.is_empty() {
                    String::new()
                } else {
                    format!(" / {warning}")
                }
            );
            let keys = r.keys.join(" / ");
            let mouse = group_values(&r.mouse, state.operation_view.filters.filter_screen);
            let gestures = group_values(&r.gestures, state.operation_view.filters.filter_screen);
            let ring = group_values(&r.ring, state.operation_view.filters.filter_screen);
            let response = table_row(
                ui,
                ("operation", format!("{:?}", r.target)),
                &name,
                state.operation_view.selected.as_ref() == Some(&r.target),
                i % 2 == 1,
                &[
                    Cell::new(&r.label, 0.26).suffix(
                        state
                            .operation_view
                            .filters
                            .filter_screen
                            .is_none()
                            .then_some(context),
                    ),
                    Cell::new("", 0.28).kind(CellKind::WarningKeys(&r.keys, &warning_keys)),
                    Cell::new(&mouse, 0.14),
                    Cell::new(&gestures, 0.16),
                    Cell::new(&ring, 0.16),
                ],
            );
            let clicked = response.clicked();
            let hover = match &r.target {
                Target::Key(k) => controls::key_action_detail_label(*k),
                Target::Ring { context, action } => {
                    controls::ring_action_detail_label(action, *context)
                }
            };
            let response = controls::command_row_tooltip(response, hover);
            response.ctx.accesskit_node_builder(response.id, |node| {
                let mut description = vec![hover.to_owned()];
                for (name, value) in [
                    ("キー", &keys),
                    ("マウス", &mouse),
                    ("ジェスチャ", &gestures),
                    ("リング", &ring),
                ] {
                    if !value.is_empty() {
                        description.push(format!("{name}: {value}"));
                    }
                }
                node.set_description(description.join(" / "));
            });
            response.on_hover_ui(|ui| {
                ui.label(context);
                if !warning.is_empty() {
                    ui.label(&warning);
                }
                if matches!(r.target,Target::Key(k) if overridden.contains(&k)) {
                    ui.label("キーを既定から変更しています");
                }
                if !keys.is_empty() {
                    ui.monospace(&keys);
                }
                for groups in [&r.mouse, &r.gestures, &r.ring] {
                    let text = group_values(groups, None);
                    if !text.is_empty() {
                        ui.label(text);
                    }
                }
            });
            if clicked && state.operation_edit.proposal().is_none() {
                cancel_capture(state);
                state.operation_view.selected = Some(r.target.clone());
                select_targets(state, &r.target);
            }
        }
    });
    #[cfg(test)]
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("operation_scroll_geometry"),
            (output.inner_rect, output.id),
        );
        data.insert_temp(
            egui::Id::unique("operation_scroll_sample"),
            (
                output.state.unclamped_offset().y,
                output.content_size.y,
                output.inner_rect.height(),
            ),
        )
    });
    #[cfg(not(test))]
    let _ = output;
    let confirmation_open = state.operation_edit.proposal().is_some();
    let key_action = state.operation_edit.key_action();
    let footer_height = if key_action.is_some() && !confirmation_open {
        32.0_f32.min(reserve)
    } else {
        0.0
    };
    let (frame, _) =
        ui.allocate_exact_size(egui::vec2(editor_width, reserve), egui::Sense::hover());
    let body = egui::Rect::from_min_max(
        frame.min,
        egui::pos2(frame.right(), frame.bottom() - footer_height),
    );
    let output = ui
        .scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            if confirmation_open {
                return confirmation(ui, state);
            }
            let content_width = scroll_content_width(ui);
            egui::ScrollArea::vertical()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .id_salt((
                    "operation_inline_editor",
                    format!("{:?}", state.operation_view.selected),
                    confirmation_open,
                ))
                .max_width(editor_width)
                .min_scrolled_height(body.height())
                .max_height(body.height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(content_width);
                    align_wrapping_content(ui);
                    if let Some(target) = state.operation_view.selected.clone() {
                        editor(ui, state, &target);
                    } else {
                        egui::Frame::group(ui.style()).show(ui, |ui| {
                            align_wrapping_content(ui);
                            ui.set_min_width(ui.available_width());
                            ui.weak("操作を選ぶと、ここで割り当てを変えられます");
                        });
                    }
                })
        })
        .inner;
    if footer_height > 0.0 {
        let footer = egui::Rect::from_min_max(egui::pos2(frame.left(), body.bottom()), frame.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(footer), |ui| {
            ui.set_clip_rect(footer.intersect(ui.clip_rect()));
            if let Some(action) = state.operation_edit.key_action() {
                controls::command_editor_buttons(ui, state, action);
            }
        });
    }
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(egui::Id::unique("operation_editor_frame"), frame);
        d.insert_temp(
            egui::Id::unique("operation_editor_viewport"),
            output.inner_rect,
        );
        d.insert_temp(
            egui::Id::unique("operation_editor_sample"),
            (output.content_size.y, output.inner_rect.height()),
        );
    });
    #[cfg(not(test))]
    let _ = output;
}

fn action(target: &Target) -> RingActionId {
    match target {
        Target::Key(k) => RingActionId::Key(*k),
        Target::Ring { action, .. } => action.clone(),
    }
}
pub(in crate::ui_dialogs::preferences) fn select_targets(
    state: &mut PreferencesState,
    target: &Target,
) {
    let available: Vec<_> = model::display_screens(state)
        .into_iter()
        .filter(|&s| {
            route::AssignmentInput::all().iter().any(|&i| {
                row_owner::accepts(target, s, i, state.assignment_screens)
                    || row_owner::stored(state, target, s, i)
            })
        })
        .collect();
    state.operation_view.targets = if let Some(s) = state.operation_view.filters.filter_screen {
        available.into_iter().filter(|v| *v == s).collect()
    } else {
        let primary: Vec<_> = available
            .iter()
            .copied()
            .filter(|s| model::PRIMARY.contains(s))
            .collect();
        if primary.is_empty() {
            available
        } else {
            let a = action(target);
            let usual: Vec<_> = primary
                .iter()
                .copied()
                .filter(|&screen| {
                    let mut routes = route::AssignmentInput::all()
                        .into_iter()
                        .filter(|&input| {
                            row_owner::accepts(target, screen, input, state.assignment_screens)
                        })
                        .map(|input| {
                            route::assigned_route(
                                &route::canonical(a.clone(), screen, input),
                                screen,
                                input,
                                state.assignment_screens,
                            )
                        })
                        .peekable();
                    routes.peek().is_none()
                        || !routes.all(|r| {
                            r.execution
                                .is_ok_and(|r| !r.condition.works_for_usual_content())
                        })
                })
                .collect();
            if usual.is_empty() { primary } else { usual }
        }
    };
}
pub(in crate::ui_dialogs::preferences) fn filters(ui: &mut egui::Ui, state: &mut PreferencesState) {
    ui.horizontal_top(|ui| {
        let clear_width = candidates::combo_width(ui, "クリア");
        let key_width = 150.0;
        let search_width = (ui.available_width()
            - key_width
            - clear_width
            - ui.spacing().item_spacing.x * 2.0
            - 8.0)
            .max(40.0);
        let r = filter_slot(ui, search_width, |ui| {
            crate::ime_focus::add_singleline(
                ui,
                &mut state.operation_view.filters.command_filter,
                None,
                |e| e.desired_width(search_width).hint_text("操作の名前で検索"),
            )
        })
        .inner;
        access(&r, "操作を検索");
        let r = filter_slot(ui, key_width, |ui| {
            crate::ime_focus::add_singleline(
                ui,
                &mut state.operation_view.filters.command_key_filter,
                None,
                |e| e.desired_width(key_width).hint_text("キーで絞り込む"),
            )
        })
        .inner;
        access(&r, "キーで絞り込む");
        if filter_slot(ui, clear_width, |ui| ui.button("クリア"))
            .inner
            .clicked()
        {
            state.operation_view.filters.command_filter.clear();
            state.operation_view.filters.command_key_filter.clear();
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let names = [
            "すべて",
            "キーあり",
            "マウスあり",
            "ジェスチャあり",
            "リングあり",
            "重なりあり",
            "キーを変更済み",
        ];
        let sw = model::display_screens(state)
            .iter()
            .map(|s| candidates::combo_width(ui, &format!("画面: {}", s.label())))
            .fold(candidates::combo_width(ui, "画面: すべて"), f32::max);
        let iw = candidates::combo_width(ui, "入力: ジェスチャあり");
        let text_width = |text: &str| {
            ui.painter()
                .layout_no_wrap(
                    text.into(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().text_color(),
                )
                .size()
                .x
        };
        let aw = text_width("割り当てのあるものだけ")
            + ui.spacing().icon_width
            + ui.spacing().icon_spacing
            + 12.0;
        let c = filter_slot(ui, sw, |ui| {
            egui::ComboBox::from_id_salt("assignment_screen_filter")
                .width(sw)
                .truncate()
                .selected_text(format!(
                    "画面: {}",
                    state
                        .operation_view
                        .filters
                        .filter_screen
                        .map(|s| s.label())
                        .unwrap_or("すべて")
                ))
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut state.operation_view.filters.filter_screen,
                        None,
                        "すべて",
                    );
                    for s in model::display_screens(state) {
                        ui.selectable_value(
                            &mut state.operation_view.filters.filter_screen,
                            Some(s),
                            s.label(),
                        );
                    }
                })
        })
        .inner;
        access(&c.response, "画面で絞り込む");
        candidates::category_filter(
            ui,
            &mut state.operation_view.filters.category,
            "operation_category",
        );
        let c = filter_slot(ui, iw, |ui| {
            egui::ComboBox::from_id_salt("assignment_input_filter")
                .width(iw)
                .truncate()
                .selected_text(format!(
                    "入力: {}",
                    names[state.operation_view.filters.input_filter]
                ))
                .show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut state.operation_view.filters.input_filter, i, *n);
                    }
                })
        })
        .inner;
        access(&c.response, "入力の種類で絞り込む");
        let mut assigned = state.operation_view.filters.command_assignment_filter
            == CommandAssignmentFilter::Assigned;
        if filter_slot(ui, aw, |ui| {
            ui.checkbox(&mut assigned, "割り当てのあるものだけ")
        })
        .inner
        .changed()
        {
            state.operation_view.filters.command_assignment_filter = if assigned {
                CommandAssignmentFilter::Assigned
            } else {
                CommandAssignmentFilter::All
            };
        }
        let count = state.command_keymap().conflicts.len();
        let width = candidates::combo_width(ui, "重なりだけ表示 (999999)");
        let text = egui::RichText::new(format!("重なりだけ表示 ({count})"));
        let text = if count > 0 {
            text.color(ui.visuals().warn_fg_color)
        } else {
            text
        };
        let r = filter_slot(ui, width, |ui| {
            ui.add_enabled(
                count > 0,
                egui::Button::new(text).min_size(egui::vec2(width, 28.0)),
            )
        })
        .inner;
        access(&r, "重なりだけ表示");
        if r.clicked() {
            key_status::clear_filters(state);
            state.operation_view.filters.input_filter = 5;
        }
    });
}
fn editor(ui: &mut egui::Ui, state: &mut PreferencesState, target: &Target) {
    let a = action(target);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        align_wrapping_content(ui);
        ui.horizontal(|ui| {
            let width = ui.available_width();
            let title = match target {
                Target::Key(k) => row_owner::key_label(*k),
                Target::Ring { context, action } => {
                    row_owner::label(action, route::screen_for_context(*context))
                }
            };
            let title_width = ui
                .painter()
                .layout_no_wrap(
                    title.clone(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().strong_text_color(),
                )
                .size()
                .x
                .min((width - 300.0).max(100.0));
            ui.allocate_ui_with_layout(
                egui::vec2(title_width, 28.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(title_width);
                    ui.add(egui::Label::new(egui::RichText::new(&title).strong()).truncate())
                        .on_hover_text(&title);
                },
            );
            let place = build(state)
                .iter()
                .find(|r| &r.target == target)
                .map(|r| r.place.clone())
                .unwrap_or_default();
            ui.weak(place);
            if let Target::Key(k) = target {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            state.settings.keymap.override_chord_labels(*k).is_some(),
                            egui::Button::new("この操作のキーを既定に戻す"),
                        )
                        .on_disabled_hover_text("既定のままです")
                        .on_hover_text("マウス・ジェスチャ・リングは戻しません")
                        .clicked()
                    {
                        let defaults = crate::keymap::Keymap::from_settings(&Default::default())
                            .effective_chords(*k);
                        if let Err(error) =
                            model::write_keys(&mut state.settings.keymap, *k, defaults)
                        {
                            state.command_edit_error = Some(error);
                            return;
                        }
                        state.settings.keymap.remove_override(*k);
                        operation_customize::close_edit(state);
                    }
                });
            }
        });
        #[cfg(test)]
        let key_top = ui.cursor().min.y;
        let mut key_toggle = false;
        edit_row(
            ui,
            "キー",
            false,
            |ui| {
                if let Target::Key(k) = target {
                    let cache = state.command_keymap();
                    let chords = cache.keymap.effective_chords(*k);
                    ui.horizontal_wrapped(|ui| {
                        if chords.is_empty() {
                            ui.weak("なし");
                        }
                        for chord in chords {
                            egui::Frame::group(ui.style())
                                .inner_margin(2.0)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.monospace(chord.display_name());
                                        let r = ui.small_button("×");
                                        access(
                                            &r,
                                            format!(
                                                "{}のキーを外す: {}",
                                                row_owner::key_label(*k),
                                                chord.display_name()
                                            ),
                                        );
                                        if r.clicked() {
                                            let chords = cache
                                                .keymap
                                                .effective_chords(*k)
                                                .into_iter()
                                                .filter(|c| *c != chord)
                                                .collect();
                                            let _ = model::write_keys(
                                                &mut state.settings.keymap,
                                                *k,
                                                chords,
                                            );
                                            operation_customize::close_edit(state);
                                        }
                                    });
                                });
                        }
                    });
                } else {
                    ui.weak("この操作にはキーを追加できません");
                }
            },
            |ui| {
                if matches!(target, Target::Key(_)) {
                    key_toggle = ui.button("キーを追加").clicked();
                }
            },
        );
        if key_toggle {
            if state.operation_edit.key_open() {
                close_edit(state);
            } else if let Target::Key(k) = target {
                open_key_edit(state, *k);
            }
        }
        if state.operation_edit.key_open() {
            if let Target::Key(k) = target {
                let cache = state.command_keymap();
                controls::command_editor_fields(ui, state, &cache.keymap, &cache.conflicts, *k);
                if state.operation_edit.key_action() != Some(*k) {
                    ui.ctx().request_discard("operation key editor changed");
                    return;
                }
                if k.trigger() != crate::keymap::KeyTrigger::ModifierHold {
                    let diagram = egui::ScrollArea::horizontal()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt("operation_keyboard_diagram")
                        .show(ui, |ui| controls::keyboard_chord_picker(ui, state, &cache));
                    #[cfg(test)]
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(
                            egui::Id::unique("operation_keyboard_diagram_viewport"),
                            diagram.inner_rect,
                        );
                    });
                    #[cfg(not(test))]
                    let _ = diagram;
                    let source = state.key_edit().source;
                    if ui
                        .add_enabled(source.is_some(), egui::Button::new("選んだキーを追加"))
                        .clicked()
                    {
                        if let Some(chord) = source {
                            edit::append_diagram_chord(state, *k, chord);
                        }
                    }
                }
                controls::command_editor_conflicts(ui, state, &cache.conflicts, *k);
                if state.operation_edit.key_action() != Some(*k) {
                    ui.ctx().request_discard("operation key editor changed");
                    return;
                }
            }
        }
        #[cfg(test)]
        let notices_top = ui.cursor().min.y;
        if let Target::Key(k) = target {
            let cache = state.command_keymap();
            if key_status::draw_notices(ui, state, &cache.conflicts, *k) {
                ui.ctx()
                    .request_discard("operation editor opened conflict peer");
                return;
            }
        }
        #[cfg(test)]
        let notices_bottom = ui.cursor().min.y;
        let screen_row = if row_owner::shared_script(target).is_none() {
            Some(
                ui.horizontal_wrapped(|ui| {
                    ui.label("マウス・ジェスチャ・リングを割り当てる画面:");
                    for screen in model::display_screens(state) {
                        if !route::AssignmentInput::all().iter().any(|&i| {
                            row_owner::accepts(target, screen, i, state.assignment_screens)
                                || row_owner::stored(state, target, screen, i)
                        }) {
                            continue;
                        }
                        let mut checked = state.operation_view.targets.contains(&screen);
                        if ui.checkbox(&mut checked, screen.label()).changed() {
                            if !state.operation_edit.key_open() {
                                close_edit(state);
                            }
                            if checked {
                                state.operation_view.targets.push(screen);
                            } else {
                                state.operation_view.targets.retain(|s| *s != screen);
                            }
                        }
                    }
                })
                .response
                .rect,
            )
        } else {
            None
        };
        let targets = state.operation_view.targets.clone();
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::unique("operation_editor_mouse_targets"),
                targets.clone(),
            )
        });
        #[cfg(test)]
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                egui::Id::unique("operation_editor_order"),
                (
                    key_top,
                    notices_top,
                    notices_bottom,
                    screen_row,
                    ui.cursor().min.y,
                ),
            )
        });
        #[cfg(not(test))]
        let _ = screen_row;
        for (title, kind, inputs, menu) in [
            (
                "マウスのボタン",
                route::AssignmentInput::MouseButton,
                vec![
                    Input::Button(MouseButtonSlot::Back),
                    Input::Button(MouseButtonSlot::Forward),
                    Input::Button(MouseButtonSlot::Middle),
                ],
                "ボタンを追加",
            ),
            (
                "ジェスチャ",
                route::AssignmentInput::Gesture,
                by_input::cached_patterns(state)
                    .iter()
                    .cloned()
                    .map(Input::Gesture)
                    .collect(),
                "形を追加",
            ),
            (
                "リング (右ドラッグとパッド X+方向で共通)",
                route::AssignmentInput::Ring,
                RingDirection::all()
                    .iter()
                    .copied()
                    .map(Input::Ring)
                    .collect(),
                "方向を追加",
            ),
        ] {
            if let Some(owner) = row_owner::shared_script(target) {
                let moved = ui
                    .horizontal_wrapped(|ui| {
                        ui.label(format!(
                            "{}: 全体共通の『{}』の行で割り当てます",
                            title,
                            row_owner::key_label(owner)
                        ));
                        if ui
                            .button(format!(
                                "全体共通の『{}』を開く",
                                row_owner::key_label(owner)
                            ))
                            .clicked()
                        {
                            return key_status::open_peer(state, owner);
                        }
                        false
                    })
                    .inner;
                if moved {
                    return;
                }
                continue;
            }
            let usable = targets
                .iter()
                .any(|&s| row_owner::accepts(target, s, kind, state.assignment_screens));
            let mut removal = Vec::new();
            let mut gesture_removals = Vec::new();
            let mut addition = None;
            let mut draw_new = false;
            edit_row(
                ui,
                title,
                title != "ジェスチャ",
                |ui| {
                    if !usable {
                        let reason = route::assigned_route(
                            &a,
                            targets
                                .first()
                                .copied()
                                .or(state.operation_view.filters.filter_screen)
                                .unwrap_or(Screen::Image),
                            kind,
                            state.assignment_screens,
                        )
                        .selectable
                        .err()
                        .unwrap_or(route::Unavailable::KeyOnly)
                        .message();
                        ui.label(reason);
                    }
                    ui.horizontal_wrapped(|ui| {
                        let mut any = false;
                        if kind == route::AssignmentInput::Gesture {
                            let mut removals = Vec::new();
                            for &screen in &targets {
                                let rows =
                                    model::gesture_rows(&state.settings.ring_shortcuts, screen);
                                for (index, binding) in rows.iter().enumerate() {
                                    if !matches(target, &binding.action, screen) {
                                        continue;
                                    }
                                    any = true;
                                    ui.monospace(format!(
                                        "{} ({})",
                                        format_mouse_gesture_pattern(&binding.pattern),
                                        screen.label()
                                    ));
                                    let r = ui.small_button("×");
                                    access(
                                        &r,
                                        format!(
                                            "{}のジェスチャ{}を外す: {}",
                                            screen.label(),
                                            index + 1,
                                            format_mouse_gesture_pattern(&binding.pattern)
                                        ),
                                    );
                                    if r.clicked() {
                                        removals.push((screen, index, binding.clone()));
                                    }
                                }
                            }
                            gesture_removals.extend(removals);
                        }
                        for input in &inputs {
                            let assigned: Vec<_> = targets
                                .iter()
                                .copied()
                                .filter(|s| {
                                    let r = model::resolved(
                                        &state.settings.ring_shortcuts,
                                        *s,
                                        input,
                                        state.assignment_screens,
                                    );
                                    (kind != route::AssignmentInput::Gesture
                                        || matches!(
                                            r.source,
                                            route::AssignmentSource::Image
                                                | route::AssignmentSource::EditCommon
                                        ))
                                        && matches(
                                            target,
                                            &route::canonical(r.action, *s, kind),
                                            *s,
                                        )
                                })
                                .collect();
                            if assigned.is_empty() {
                                continue;
                            }
                            any = true;
                            let same_source = assigned.iter().all(|s| {
                                model::resolved(
                                    &state.settings.ring_shortcuts,
                                    *s,
                                    input,
                                    state.assignment_screens,
                                )
                                .source
                                    == model::resolved(
                                        &state.settings.ring_shortcuts,
                                        assigned[0],
                                        input,
                                        state.assignment_screens,
                                    )
                                    .source
                            });
                            let groups = if assigned.len() == targets.len() && same_source {
                                vec![assigned]
                            } else {
                                assigned.into_iter().map(|s| vec![s]).collect()
                            };
                            for screens in groups {
                                let inherited = screens.iter().any(|s| {
                                    matches!(
                                        model::resolved(
                                            &state.settings.ring_shortcuts,
                                            *s,
                                            input,
                                            state.assignment_screens
                                        )
                                        .source,
                                        route::AssignmentSource::Image
                                            | route::AssignmentSource::EditCommon
                                    )
                                });
                                let suffix = if screens.len() == targets.len() {
                                    String::new()
                                } else {
                                    format!(" ({})", screens[0].label())
                                };
                                let value = format!(
                                    "{}{}{}",
                                    input_label(input),
                                    suffix,
                                    if inherited {
                                        if model::resolved(
                                            &state.settings.ring_shortcuts,
                                            screens[0],
                                            input,
                                            state.assignment_screens,
                                        )
                                        .source
                                            == route::AssignmentSource::Image
                                        {
                                            " (画像と同じ)"
                                        } else {
                                            " (編集画面で共通)"
                                        }
                                    } else {
                                        ""
                                    }
                                );
                                let value_width = ui
                                    .painter()
                                    .layout_no_wrap(
                                        value.clone(),
                                        egui::TextStyle::Body.resolve(ui.style()),
                                        ui.visuals().text_color(),
                                    )
                                    .size()
                                    .x;
                                let group_width = (value_width + 32.0).min(ui.max_rect().width());
                                ui.allocate_ui_with_layout(
                                    egui::vec2(group_width, ui.spacing().interact_size.y),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                                        let label_width = (group_width - 32.0).max(0.0);
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(label_width, ui.spacing().interact_size.y),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.set_width(label_width);
                                                ui.add(egui::Label::new(&value).truncate())
                                                    .on_hover_text(&value);
                                            },
                                        );
                                        let r = ui.small_button("×").on_hover_text(if inherited {
                                            "この画面では使わない"
                                        } else {
                                            "割り当てを外す"
                                        });
                                        access(
                                            &r,
                                            format!(
                                                "{}{}の割り当てを外す: {}",
                                                if inherited {
                                                    "この画面では使わない: "
                                                } else {
                                                    ""
                                                },
                                                input.label(),
                                                screens
                                                    .iter()
                                                    .map(|s| s.label())
                                                    .collect::<Vec<_>>()
                                                    .join("、")
                                            ),
                                        );
                                        if r.clicked() {
                                            for s in screens {
                                                removal.push((s, input.clone()));
                                            }
                                        }
                                    },
                                );
                            }
                        }
                        if !any {
                            ui.weak("なし");
                        }
                    });
                },
                |ui| {
                    if !usable {
                        return;
                    }
                    ui.menu_button(menu, |ui| {
                        egui::ScrollArea::vertical()
                            .scroll_source(egui::scroll_area::ScrollSource {
                                drag: egui::scroll_area::DragScroll::Always,
                                ..Default::default()
                            })
                            .id_salt(("assignment_add_menu", menu))
                            .max_height((ui.ctx().content_rect().height() * 0.55).max(80.0))
                            .show(ui, |ui| {
                                align_wrapping_content(ui);
                                if kind == route::AssignmentInput::Gesture
                                    && ui.button("描いて追加…").clicked()
                                {
                                    draw_new = true;
                                    ui.close();
                                }

                                for input in &inputs {
                                    let current = targets
                                        .iter()
                                        .map(|s| {
                                            model::description(
                                                &state.settings.ring_shortcuts,
                                                *s,
                                                input,
                                                state.assignment_screens,
                                            )
                                        })
                                        .collect::<Vec<_>>()
                                        .join(" / ");
                                    let proposal = model::Proposal::new(
                                        &state.settings.ring_shortcuts,
                                        input.clone(),
                                        a.clone(),
                                        &targets,
                                        state.assignment_screens,
                                        false,
                                    );
                                    let enabled = !proposal.changes.is_empty();
                                    let mut reasons = Vec::new();
                                    if !enabled {
                                        for (_, reason) in proposal.unchanged {
                                            let reason = match reason {
                                                model::UnchangedReason::Same => {
                                                    "割り当て済み".to_owned()
                                                }
                                                other => other.full(),
                                            };
                                            if !reasons.contains(&reason) {
                                                reasons.push(reason);
                                            }
                                        }
                                    }
                                    let detail = if reasons.is_empty() {
                                        current.clone()
                                    } else {
                                        format!("{} / {}", reasons.join(" / "), current)
                                    };
                                    let font = egui::TextStyle::Button.resolve(ui.style());
                                    let mut text = egui::text::LayoutJob::default();
                                    text.append(
                                        &input.label(),
                                        0.0,
                                        egui::TextFormat {
                                            font_id: font.clone(),
                                            color: ui.visuals().text_color(),
                                            ..Default::default()
                                        },
                                    );
                                    text.append(
                                        &format!(" {}", detail),
                                        0.0,
                                        egui::TextFormat {
                                            font_id: font,
                                            color: ui.visuals().weak_text_color(),
                                            ..Default::default()
                                        },
                                    );
                                    let r = ui.add_enabled(
                                        enabled,
                                        egui::Button::new(text).truncate().min_size(egui::vec2(
                                            0.0,
                                            ui.spacing().interact_size.y,
                                        )),
                                    );
                                    access(
                                        &r,
                                        format!(
                                            "{}に{}を追加",
                                            input.label(),
                                            row_owner::label(
                                                &a,
                                                targets.first().copied().unwrap_or(Screen::Image)
                                            )
                                        ),
                                    );
                                    r.ctx.accesskit_node_builder(r.id, |node| {
                                        node.set_description(detail.clone())
                                    });
                                    let clicked = r.clicked();
                                    r.on_hover_text(&detail).on_disabled_hover_text(&detail);
                                    if clicked {
                                        addition = Some(input.clone());
                                        ui.close();
                                    }
                                }
                            });
                    });
                },
            );
            if matches!(
                kind,
                route::AssignmentInput::Gesture | route::AssignmentInput::Ring
            ) {
                let screens: Vec<_> = targets
                    .iter()
                    .copied()
                    .filter(|&s| row_owner::accepts(target, s, kind, state.assignment_screens))
                    .collect();
                right_drag_status(
                    ui,
                    state,
                    &screens,
                    if kind == route::AssignmentInput::Gesture {
                        crate::ring_shortcut::RightDragMode::MouseGesture
                    } else {
                        crate::ring_shortcut::RightDragMode::RingShortcut
                    },
                    true,
                );
            }
            for (s, input) in removal {
                close_edit(state);
                model::remove(&mut state.settings.ring_shortcuts, s, &input);
            }
            if !gesture_removals.is_empty() {
                model::remove_gesture_rows(state, gesture_removals);
            }
            if let Some(input) = addition {
                propose(state, input, a.clone(), &targets, false);
            }
            if draw_new {
                by_input::record(state, None);
                if let Some(recorder) = state.operation_edit.recorder_mut() {
                    recorder.destination = GestureDestination::Assign {
                        targets: targets.clone(),
                        action: a.clone(),
                    };
                }
            }
        }
        ui.weak("ほかの操作が入っている入力を選ぶと、何と入れ替わるかを先に示します。");
    });
}

fn edit_row(
    ui: &mut egui::Ui,
    title: &str,
    stripe: bool,
    values: impl FnOnce(&mut egui::Ui),
    add: impl FnOnce(&mut egui::Ui),
) {
    let width = ui.available_width();
    let gap = point_width(6.0_f32.min(width / 2.0), false);
    let add_width = point_width(114.0_f32.min(width - 2.0 * gap), false);
    let name_width =
        point_width(width * 0.30, true).min(point_width(width - add_width - 2.0 * gap, false));
    let value_width = point_width(width - name_width - add_width - 2.0 * gap, false);
    let top = ui.cursor().min;
    let background = ui.painter().add(egui::Shape::Noop);
    ui.allocate_ui_with_layout(
        egui::vec2(width, 28.0),
        egui::Layout::left_to_right(egui::Align::TOP),
        |ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.allocate_ui_with_layout(
                egui::vec2(name_width, 28.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(name_width);
                    ui.label(title);
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(value_width, 28.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(value_width);
                    values(ui);
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(add_width, 28.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(add_width);
                    add(ui);
                },
            );
        },
    );
    if stripe {
        ui.painter().set(
            background,
            egui::Shape::rect_filled(
                egui::Rect::from_min_max(top, egui::pos2(top.x + width, ui.cursor().min.y)),
                0.0,
                ui.visuals().faint_bg_color,
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_groups_filter_screens_and_omit_redundant_ring_prefix() {
        let groups = vec![
            InputGroup {
                input: Input::Button(MouseButtonSlot::Back),
                screens: vec![Screen::Grid, Screen::Image],
            },
            InputGroup {
                input: Input::Button(MouseButtonSlot::Forward),
                screens: vec![Screen::Video],
            },
        ];
        assert_eq!(
            group_values(&groups, None),
            "戻るボタン (一覧、画像)、進むボタン (動画・音声)"
        );
        assert_eq!(group_values(&groups, Some(Screen::Image)), "戻るボタン");
        assert_eq!(group_values(&groups, Some(Screen::Video)), "進むボタン");
        assert_eq!(input_label(&Input::Ring(RingDirection::Up)), "↑ 上");
    }
}

#[cfg(test)]
mod screen_choice_edit_state_tests {
    use super::*;
    use egui_kittest::kittest::{NodeT, Queryable};

    fn state() -> PreferencesState {
        let mut s = PreferencesState::for_commit(
            &crate::settings::Settings::default(),
            #[cfg(windows)]
            &[],
        );
        select_targets(&mut s, &Target::Key(KeyAction::GridCopyFiles));
        s
    }

    #[test]
    fn screen_checkbox_keeps_key_draft_capture_messages_bindings_and_position() {
        for capturing in [false, true] {
            let mut s = state();
            open_key_edit(&mut s, KeyAction::GridCopyFiles);
            s.key_edit_mut().inputs = ["Ctrl+F13".into(), "F14".into(), String::new()];
            s.key_edit_mut().source = Some(crate::keymap::Chord::key(crate::keymap::KeyName::F24));
            s.key_edit_mut().capture = capturing.then_some(1);
            s.command_edit_error = Some("キーの指定を確認してください。".into());
            s.command_edit_notice = Some("編集中のキーがあります。".into());
            let draft = s.key_edit().clone();
            let context = s.operation_assignment_keyboard_context;
            let settings = s.settings.keymap.clone();
            let ring = s.settings.ring_shortcuts.clone();
            let error = s.command_edit_error.clone();
            let notice = s.command_edit_notice.clone();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 1400.0))
                .build_ui_state(
                    |ui, s| {
                        editor(ui, s, &Target::Key(KeyAction::GridCopyFiles));
                        edit::capture(ui.ctx(), s, false);
                    },
                    s,
                );
            h.run();
            let row = h
                .ctx
                .data(|d| {
                    d.get_temp::<(f32, f32, f32, Option<egui::Rect>, f32)>(egui::Id::unique(
                        "operation_editor_order",
                    ))
                })
                .unwrap()
                .3
                .unwrap();
            let checkbox = h
                .get_all_by_label(Screen::Grid.label())
                .find(|n| row.contains(n.rect().center()) && n.accesskit_node().toggled().is_some())
                .unwrap();
            checkbox.click();
            h.run_steps(1);
            let s = h.state();
            assert!(s.operation_edit.key_open());
            let now = s.key_edit();
            assert_eq!(now.action, draft.action);
            assert_eq!(now.inputs, draft.inputs);
            assert_eq!(now.original_inputs, draft.original_inputs);
            assert_eq!(now.original, draft.original);
            assert_eq!(now.source, draft.source);
            assert_eq!(now.capture, draft.capture);
            assert_eq!(s.operation_assignment_keyboard_context, context);
            assert_eq!(s.command_edit_error, error);
            assert_eq!(s.command_edit_notice, notice);
            assert_eq!(s.settings.keymap, settings);
            assert_eq!(s.settings.ring_shortcuts, ring);
            assert!(!s.operation_view.targets.contains(&Screen::Grid));
            assert_eq!(
                h.ctx
                    .data(|d| d.get_temp::<Vec<Screen>>(egui::Id::unique(
                        "operation_editor_mouse_targets"
                    )))
                    .unwrap(),
                s.operation_view.targets
            );
            assert_eq!(
                h.ctx
                    .data(|d| d.get_temp::<(f32, f32, f32, Option<egui::Rect>, f32)>(
                        egui::Id::unique("operation_editor_order")
                    ))
                    .unwrap()
                    .3,
                Some(row)
            );
            h.run();
            assert_eq!(h.state().key_edit().capture, draft.capture);
        }
    }

    #[test]
    fn screen_checkbox_still_closes_other_edit_owners_and_clears_their_messages() {
        for owner in 0..3 {
            let mut s = state();
            s.operation_edit = match owner {
                0 => OperationEdit::InputCapture,
                1 => OperationEdit::Recording(OperationMouseGestureRecorder {
                    destination: GestureDestination::Assign {
                        targets: s.operation_view.targets.clone(),
                        action: RingActionId::Key(KeyAction::GridCopyFiles),
                    },
                    replace_index: None,
                    pattern: vec![],
                    points: vec![],
                    recording: false,
                    error: None,
                }),
                _ => OperationEdit::Confirmation(model::Proposal::new(
                    &s.settings.ring_shortcuts,
                    Input::Button(MouseButtonSlot::Back),
                    RingActionId::Key(KeyAction::GridCopyFiles),
                    &[Screen::Grid],
                    s.assignment_screens,
                    false,
                )),
            };
            s.command_edit_error = Some("編集中の誤り".into());
            s.command_edit_notice = Some("編集中の通知".into());
            let keys = s.settings.keymap.clone();
            let mut h = crate::test_ui::builder()
                .with_context_setup(crate::ui_fonts::configure_fonts)
                .with_size(egui::vec2(1600.0, 900.0))
                .build_ui_state(
                    |ui, s| editor(ui, s, &Target::Key(KeyAction::GridCopyFiles)),
                    s,
                );
            h.run();
            let row = h
                .ctx
                .data(|d| {
                    d.get_temp::<(f32, f32, f32, Option<egui::Rect>, f32)>(egui::Id::unique(
                        "operation_editor_order",
                    ))
                })
                .unwrap()
                .3
                .unwrap();
            h.get_all_by_label(Screen::Grid.label())
                .find(|n| row.contains(n.rect().center()) && n.accesskit_node().toggled().is_some())
                .unwrap()
                .click();
            h.run();
            assert!(matches!(h.state().operation_edit, OperationEdit::Idle));
            assert!(h.state().command_edit_error.is_none());
            assert!(h.state().command_edit_notice.is_none());
            assert_eq!(h.state().settings.keymap, keys);
            assert!(!h.state().operation_view.targets.contains(&Screen::Grid));
        }
    }
}

#[cfg(test)]
mod pixel_column_width_tests {
    use super::*;
    #[test]
    fn editor_content_never_exceeds_fractional_widths_at_any_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let ctx = egui::Context::default();
            crate::ui_fonts::configure_fonts(&ctx);
            ctx.set_pixels_per_point(scale);
            let mut state = PreferencesState::for_commit(
                &crate::settings::Settings::default(),
                #[cfg(windows)]
                &[],
            );
            select_targets(&mut state, &Target::Key(KeyAction::GridCopyFiles));
            for base in (500..=900).step_by(2) {
                for fraction in [0.0, 0.125, 0.5, 0.875] {
                    let width = base as f32 + fraction;
                    if width > 900.0 {
                        continue;
                    }
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(2000.0, 12000.0),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            let mut content = ui.new_child(
                                egui::UiBuilder::new()
                                    .max_rect(egui::Rect::from_min_size(
                                        egui::Pos2::ZERO,
                                        egui::vec2(width, 10000.0),
                                    ))
                                    .layout(egui::Layout::top_down(egui::Align::Min)),
                            );
                            content.set_width(width);
                            editor(
                                &mut content,
                                &mut state,
                                &Target::Key(KeyAction::GridCopyFiles),
                            );
                            assert!(
                                content.min_rect().width() <= width + 1.0 / 32.0,
                                "{scale}/{width}: {:?}",
                                content.min_rect()
                            );
                        },
                    );
                    output.textures_delta.clear();
                }
            }
        }
    }
}
