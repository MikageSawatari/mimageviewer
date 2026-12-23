use super::*;
use crate::keymap::{KeymapSettings, compact_key_action_label};
use controls::OperationOverviewTarget as Target;
use std::sync::Arc;

pub(crate) struct Rows {
    ring: crate::ring_shortcut::RingShortcutSettings,
    keys: KeymapSettings,
    opened: &'static [Screen],
    values: Arc<Vec<Row>>,
}
pub struct Row {
    pub target: Target,
    pub label: String,
    pub category: &'static str,
    pub keys: Vec<String>,
    pub mouse: Vec<String>,
    pub gestures: Vec<String>,
    pub ring: Vec<String>,
    pub conflict: bool,
}
fn matches(target: &Target, action: &RingActionId, screen: Screen) -> bool {
    match target {
        Target::Key(k) => route::row_key(action, screen) == Some(*k),
        Target::Ring { action: a, context } => {
            route::screen_for_context(*context) == screen && *a == *action
        }
    }
}
fn build(state: &mut PreferencesState) -> Arc<Vec<Row>> {
    if let Some(rows) = &state.operation_view.rows {
        if rows.ring == state.settings.ring_shortcuts
            && rows.keys == state.settings.keymap
            && rows.opened == state.assignment_screens
        {
            return Arc::clone(&rows.values);
        }
    }
    let cache = state.command_keymap();
    let patterns = by_input::patterns(state);
    let mut values: Vec<Row> = KeyAction::all()
        .iter()
        .copied()
        .filter(|a| a.is_user_facing())
        .map(|a| Row {
            target: Target::Key(a),
            label: compact_key_action_label(a),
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
        .collect();
    for &context in RingShortcutContext::all() {
        let s = route::screen_for_context(context);
        for a in RingActionId::available_for_context(context)
            .into_iter()
            .filter(|a| *a != RingActionId::None && route::row_key(a, s).is_none())
        {
            values.push(Row {
                label: a.label_for_context(context).into(),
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
    for s in model::screens(state.assignment_screens) {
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
            let action = route::canonical(assigned.action, s, input.kind());
            if let Some(row) = values.iter_mut().find(|r| matches(&r.target, &action, s)) {
                let label = format!("{}: {}", s.label(), input.label());
                match input {
                    Input::Button(_) => row.mouse.push(label),
                    Input::Ring(_) => row.ring.push(label),
                    Input::Gesture(_) => row.gestures.push(label),
                    _ => {}
                }
            }
        }
    }
    let values = Arc::new(values);
    state.operation_view.rows = Some(Rows {
        ring: state.settings.ring_shortcuts.clone(),
        keys: state.settings.keymap.clone(),
        opened: state.assignment_screens,
        values: Arc::clone(&values),
    });
    values
}
pub fn draw(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
    controls::command_filter_controls(
        ui,
        state,
        Some("キー・マウス・ジェスチャ・リングの割り当てがある操作"),
    );
    ui.horizontal_wrapped(|ui| {
        let combo = egui::ComboBox::from_id_salt("assignment_screen_filter")
            .selected_text(
                state
                    .operation_view
                    .screen
                    .map(|s| s.label())
                    .unwrap_or("画面: すべて"),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut state.operation_view.screen, None, "すべて");
                for s in model::screens(state.assignment_screens) {
                    ui.selectable_value(&mut state.operation_view.screen, Some(s), s.label());
                }
            });
        crate::ui_helpers::set_accessibility_label_with(&combo.response, || {
            "画面で絞り込む".to_owned()
        });
        candidates::category_filter(ui, &mut state.operation_view.category, "operation_category");
        let combo = egui::ComboBox::from_id_salt("operation_key_context")
            .selected_text(format!(
                "キーの場所: {}",
                operation_keyboard_context_filter_label(state.operation_keyboard_context)
            ))
            .show_ui(ui, |ui| {
                for c in controls::key_assignment_context_filters() {
                    ui.selectable_value(
                        &mut state.operation_keyboard_context,
                        c,
                        operation_keyboard_context_filter_label(c),
                    );
                }
            });
        crate::ui_helpers::set_accessibility_label_with(&combo.response, || {
            "キーの場所で絞り込む".to_owned()
        });
        let labels = [
            "入力: すべて",
            "キーあり",
            "マウスあり",
            "ジェスチャあり",
            "リングあり",
            "重なりあり",
        ];
        let combo = egui::ComboBox::from_id_salt("assignment_input_filter")
            .selected_text(labels[state.operation_view.input_filter])
            .show_ui(ui, |ui| {
                for (i, label) in labels.iter().enumerate() {
                    ui.selectable_value(&mut state.operation_view.input_filter, i, *label);
                }
            });
        crate::ui_helpers::set_accessibility_label_with(&combo.response, || {
            "入力の種類で絞り込む".to_owned()
        });
    });
    let rows = build(state);
    let query = state.command_filter.to_lowercase();
    let visible: Vec<_> = rows
        .iter()
        .filter(|r| {
            let assigned = !r.keys.is_empty()
                || !r.mouse.is_empty()
                || !r.gestures.is_empty()
                || !r.ring.is_empty();
            (match &r.target {
                Target::Key(k) => operation_keyboard_context_filter_matches(
                    state.operation_keyboard_context,
                    k.context(),
                ),
                Target::Ring { context, .. } => controls::ring_context_matches_key_context(
                    *context,
                    state.operation_keyboard_context,
                ),
            }) && (r.label.to_lowercase().contains(&query)
                || match &r.target {
                    Target::Key(k) => {
                        k.description().to_lowercase().contains(&query)
                            || k.context().description().to_lowercase().contains(&query)
                    }
                    Target::Ring { context, action } => {
                        context.label().to_lowercase().contains(&query)
                            || controls::ring_action_detail_label(action, *context)
                                .to_lowercase()
                                .contains(&query)
                    }
                })
                && (state.operation_view.category.is_empty()
                    || state.operation_view.category == r.category)
                && (state.command_key_filter.is_empty()
                    || r.keys.iter().any(|k| {
                        k.to_lowercase()
                            .contains(&state.command_key_filter.to_lowercase())
                    }))
                && (state.command_assignment_filter != CommandAssignmentFilter::Assigned
                    || assigned)
                && match state.operation_view.input_filter {
                    1 => !r.keys.is_empty(),
                    2 => !r.mouse.is_empty(),
                    3 => !r.gestures.is_empty(),
                    4 => !r.ring.is_empty(),
                    5 => r.conflict,
                    _ => true,
                }
                && state.operation_view.screen.is_none_or(|s| match &r.target {
                    Target::Key(k) => {
                        route::action_screens(*k).contains(&s)
                            || route::assigned_route(
                                &route::canonical(
                                    RingActionId::Key(*k),
                                    s,
                                    route::AssignmentInput::MouseButton,
                                ),
                                s,
                                route::AssignmentInput::MouseButton,
                                state.assignment_screens,
                            )
                            .selectable
                            .is_ok()
                    }
                    Target::Ring { context, .. } => route::screen_for_context(*context) == s,
                })
        })
        .collect();
    let width = ui.available_width();
    ui.horizontal(|ui| {
        for (name, fraction) in [
            ("操作", 0.30),
            ("キー", 0.16),
            ("マウス", 0.18),
            ("ジェスチャ", 0.18),
            ("リング / X+方向", 0.18),
        ] {
            ui.add_sized(
                [width * fraction - 8.0, 20.0],
                egui::Label::new(egui::RichText::new(name).strong()),
            );
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("operation_virtual_rows")
        .max_height(190.0)
        .show_rows(ui, 28.0, visible.len(), |ui, range| {
            for i in range {
                let r = visible[i];
                ui.horizontal(|ui| {
                    let response = ui.add_sized(
                        [width * 0.30 - 8.0, 26.0],
                        egui::Button::new(&r.label)
                            .selected(state.operation_view.selected.as_ref() == Some(&r.target))
                            .truncate(),
                    );
                    let context = match &r.target {
                        Target::Key(k) => k.context().description(),
                        Target::Ring { context, .. } => context.label(),
                    };
                    access(&response, format!("操作を選ぶ: {} / {}", context, r.label));
                    let clicked = response.clicked();
                    let hover = match &r.target {
                        Target::Key(k) => controls::key_action_detail_label(*k),
                        Target::Ring { context, action } => {
                            controls::ring_action_detail_label(action, *context)
                        }
                    };
                    controls::command_row_tooltip(response, hover);
                    if clicked {
                        state.operation_view.selected = Some(r.target.clone());
                        select_targets(state, &r.target);
                    }
                    for (index, (values, fraction)) in [
                        (&r.keys, 0.16),
                        (&r.mouse, 0.18),
                        (&r.gestures, 0.18),
                        (&r.ring, 0.18),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let text = egui::RichText::new(values.join(" / "));
                        let text = if index == 0 { text.monospace() } else { text };
                        ui.add_sized(
                            [width * fraction - 8.0, 26.0],
                            egui::Label::new(text).truncate(),
                        )
                        .on_hover_text(values.join("\n"));
                    }
                });
            }
        });
    if let Some(target) = state.operation_view.selected.clone() {
        editor(ui, state, &target, blocked);
    }
}
fn action(target: &Target) -> RingActionId {
    match target {
        Target::Key(k) => RingActionId::Key(*k),
        Target::Ring { action, .. } => action.clone(),
    }
}
fn select_targets(state: &mut PreferencesState, target: &Target) {
    let a = action(target);
    let available: Vec<_> = model::screens(state.assignment_screens)
        .into_iter()
        .filter(|s| {
            route::AssignmentInput::all().iter().any(|&input| {
                route::assigned_route(
                    &route::canonical(a.clone(), *s, input),
                    *s,
                    input,
                    state.assignment_screens,
                )
                .selectable
                .is_ok()
            })
        })
        .collect();
    state.operation_view.targets = if let Some(s) = state.operation_view.screen {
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
            primary
        }
    };
}
fn editor(ui: &mut egui::Ui, state: &mut PreferencesState, target: &Target, blocked: bool) {
    let a = action(target);
    ui.separator();
    ui.strong(match target {
        Target::Key(k) => compact_key_action_label(*k),
        Target::Ring { context, action } => action.label_for_context(*context).into(),
    });
    ui.horizontal_wrapped(|ui| {
        ui.strong("割り当てる画面:");
        for s in model::screens(state.assignment_screens) {
            if !route::AssignmentInput::all().iter().any(|&i| {
                route::assigned_route(
                    &route::canonical(a.clone(), s, i),
                    s,
                    i,
                    state.assignment_screens,
                )
                .selectable
                .is_ok()
            }) {
                continue;
            }
            let mut checked = state.operation_view.targets.contains(&s);
            if ui.checkbox(&mut checked, s.label()).changed() {
                if checked {
                    state.operation_view.targets.push(s);
                } else {
                    state.operation_view.targets.retain(|v| *v != s);
                }
            }
        }
    });
    if let Target::Key(k) = target {
        ui.collapsing("キーを追加・外す", |ui| {
            let cache = state.command_keymap();
            controls::command_editor_for_action(
                ui,
                state,
                &cache.keymap,
                &cache.conflicts,
                blocked,
                *k,
            );
            ui.collapsing("キーボードの図から選ぶ", |ui| {
                controls::keyboard_chord_picker(ui, state, &cache)
            });
            if let Some(chord) = state.command_editor_source_chord {
                if ui.button("選んだキーを追加").clicked() {
                    let mut chords = cache.keymap.effective_chords(*k);
                    if chords.len() < 3 && !chords.contains(&chord) {
                        chords.push(chord);
                        state.settings.keymap.set_override_chords(*k, chords);
                        state.command_edit_loaded_for = None;
                    }
                }
            }
        });
        if ui.button("この操作のキーを既定に戻す").clicked() {
            state.settings.keymap.remove_override(*k);
            state.command_edit_loaded_for = None;
        }
        ui.small("マウス・ジェスチャ・リングの割り当ては戻しません。");
    } else {
        ui.label("キー: この操作にはキーを追加できません。");
    }
    let targets = state.operation_view.targets.clone();
    for (title, inputs) in [
        (
            "マウスのボタン",
            vec![
                Input::Button(MouseButtonSlot::Back),
                Input::Button(MouseButtonSlot::Forward),
                Input::Button(MouseButtonSlot::Middle),
            ],
        ),
        (
            "リング (右ドラッグとパッド X+方向で共通)",
            RingDirection::all()
                .iter()
                .copied()
                .map(Input::Ring)
                .collect(),
        ),
        (
            "ジェスチャ",
            by_input::patterns(state)
                .into_iter()
                .map(Input::Gesture)
                .collect(),
        ),
    ] {
        ui.strong(title);
        let kind = if title.starts_with("リング") {
            route::AssignmentInput::Ring
        } else if title == "ジェスチャ" {
            route::AssignmentInput::Gesture
        } else {
            route::AssignmentInput::MouseButton
        };
        let usable = targets.iter().any(|&s| {
            route::assigned_route(
                &route::canonical(a.clone(), s, kind),
                s,
                kind,
                state.assignment_screens,
            )
            .selectable
            .is_ok()
        });
        if !usable {
            let reason = route::assigned_route(
                &a,
                state.operation_view.screen.unwrap_or(Screen::Image),
                kind,
                state.assignment_screens,
            )
            .selectable
            .err()
            .unwrap_or(route::Unavailable::KeyOnly);
            ui.label(reason.message());
            continue;
        }
        for input in inputs {
            for s in model::screens(state.assignment_screens) {
                let current = model::resolved(
                    &state.settings.ring_shortcuts,
                    s,
                    &input,
                    state.assignment_screens,
                );
                let canonical = route::canonical(current.action.clone(), s, input.kind());
                if !matches(target, &canonical, s) {
                    continue;
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "{} / {} / {}",
                        s.label(),
                        input.label(),
                        model::description(
                            &state.settings.ring_shortcuts,
                            s,
                            &input,
                            state.assignment_screens
                        )
                    ));
                    let inherited = matches!(
                        current.source,
                        route::AssignmentSource::Image | route::AssignmentSource::EditCommon
                    );
                    let r = ui.button(if inherited {
                        "この画面では使わない"
                    } else {
                        "×"
                    });
                    access(
                        &r,
                        format!("{}の割り当てを外す: {}", input.label(), s.label()),
                    );
                    if r.clicked() {
                        model::write(
                            &mut state.settings.ring_shortcuts,
                            s,
                            &input,
                            Some(RingActionId::None),
                        );
                    }
                });
            }
            let response = ui.small_button(format!("{}を追加", input.label()));
            access(
                &response,
                format!(
                    "{}に{}を追加",
                    input.label(),
                    a.label_for_context(RingShortcutContext::ImageFullscreen)
                ),
            );
            if response.clicked() {
                propose(state, input, a.clone(), &targets, false);
            }
        }
        if title == "ジェスチャ" && ui.button("描いて追加").clicked() {
            by_input::record(state, a.clone(), None);
            if let Some(recorder) = state.operation_mouse_gesture_recorder.as_mut() {
                recorder.destination = GestureDestination::Assign(targets.clone());
            }
        }
    }
}
