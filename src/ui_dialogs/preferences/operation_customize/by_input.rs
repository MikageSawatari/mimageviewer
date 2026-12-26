use super::*;
use crate::ring_shortcut::{MouseGestureDirection, format_mouse_gesture_pattern};

pub fn patterns(state: &PreferencesState) -> Vec<Vec<MouseGestureDirection>> {
    let mut patterns = Vec::new();
    for &ctx in RightDragContext::all() {
        for b in &state
            .settings
            .ring_shortcuts
            .mouse_gesture_profile(ctx)
            .bindings
        {
            if !patterns.contains(&b.pattern) {
                patterns.push(b.pattern.clone());
            }
        }
    }
    for s in model::screens(state.assignment_screens) {
        if let Some(fields) = state.settings.ring_shortcuts.screens.get(s.name()) {
            for b in &fields.gestures {
                if !patterns.contains(&b.pattern) {
                    patterns.push(b.pattern.clone());
                }
            }
        }
    }
    patterns
}
pub fn cached_patterns(
    state: &mut PreferencesState,
) -> std::sync::Arc<Vec<Vec<MouseGestureDirection>>> {
    state.operation_revision();
    if let Some(p) = &state.operation_view.cache.patterns {
        return std::sync::Arc::clone(p);
    }
    state.operation_view.cache.rebuilds[5] += 1;
    let p = std::sync::Arc::new(patterns(state));
    state.operation_view.cache.patterns = Some(std::sync::Arc::clone(&p));
    p
}
pub fn summary(state: &mut PreferencesState, input: &Input) -> String {
    state.operation_revision();
    if let Some(s) = state.operation_view.cache.summaries.get(&input.label()) {
        return s.clone();
    }
    state.operation_view.cache.rebuilds[4] += 1;
    let result = summary_uncached(state, input);
    state
        .operation_view
        .cache
        .summaries
        .insert(input.label(), result.clone());
    result
}
fn summary_uncached(state: &PreferencesState, input: &Input) -> String {
    match input {
        Input::EditCommon(_) => String::new(),
        Input::Keyboard | Input::Gestures => String::new(),
        Input::Fixed => "固定".into(),
        Input::EditCommonProfiles => format!(
            "{} 個",
            state
                .settings
                .ring_shortcuts
                .mouse_gestures_edit
                .bindings
                .len()
        ),
        _ => match model::common(
            &state.settings.ring_shortcuts,
            input,
            state.assignment_screens,
        ) {
            Some(a) => row_owner::label(
                &a,
                row_owner::label_screen(
                    &a,
                    model::CandidateTarget::Grouped,
                    input.kind(),
                    state.assignment_screens,
                ),
            ),
            None => "画面ごと".into(),
        },
    }
}
pub fn draw(ui: &mut egui::Ui, state: &mut PreferencesState) {
    if !state.operation_view.cache.in_operation_render {
        state.refresh_operation_revision();
    }
    if !matches!(
        state.operation_view.input,
        Input::Button(_) | Input::Ring(_) | Input::Gesture(_) | Input::EditCommon(_)
    ) {
        let input = state.operation_view.input.clone();
        let target = input.candidate_target(state.operation_view.input_screen);
        candidates::remember_target(state, target, &input, None);
    }
    let pending = state.operation_edit.proposal().is_some();
    let height = ui.available_height();
    let width = ui.available_width();
    if width < 720.0 {
        let mut input = state.operation_view.input.clone();
        let combo = ui
            .add_enabled_ui(!pending, |ui| {
                egui::ComboBox::from_id_salt("compact_input_picker")
                    .width(width - 12.0)
                    .truncate()
                    .selected_text(selection_label(state, &input))
                    .show_ui(ui, |ui| {
                        let patterns = cached_patterns(state);
                        let extra = unregistered_selection(state);
                        let common = match &state.operation_view.input {
                            Input::EditCommon(p) => Some(Input::EditCommon(p.clone())),
                            _ => None,
                        };
                        for value in [
                            MouseButtonSlot::Back,
                            MouseButtonSlot::Forward,
                            MouseButtonSlot::Middle,
                        ]
                        .into_iter()
                        .map(Input::Button)
                        .chain(RingDirection::all().iter().copied().map(Input::Ring))
                        .chain(patterns.iter().cloned().map(Input::Gesture))
                        .chain(extra)
                        .chain([
                            Input::Gestures,
                            Input::EditCommonProfiles,
                            Input::Fixed,
                            Input::Keyboard,
                        ])
                        .chain(common)
                        {
                            let label = selection_label(state, &value);
                            ui.push_id(("input", value.label()), |ui| {
                                ui.selectable_value(&mut input, value, label);
                            });
                        }
                        if ui.button("ジェスチャを追加").clicked() {
                            record(state, None);
                            ui.close();
                        }
                    })
            })
            .inner;
        access(&combo.response, "入力を選ぶ");
        if input != state.operation_view.input && state.operation_edit.proposal().is_none() {
            edit::switch_candidate_target(state, input, None);
        }
        if pending {
            confirmation(ui, state);
            return;
        }
        let content_width = scroll_content_width(ui);
        egui::ScrollArea::vertical()
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Always,
                ..Default::default()
            })
            .id_salt((
                "input_right",
                state.operation_view.input.label(),
                state.operation_view.input_screen,
            ))
            .max_height(ui.available_height())
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_max_width(content_width);
                align_wrapping_content(ui);
                right(ui, state);
            });
        return;
    }
    ui.horizontal_top(|ui| {
        let left = point_width(250.0 + ui.spacing().scroll.allocated_width(), true);
        ui.allocate_ui_with_layout(
            egui::vec2(left, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(left);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    if pending {
                        ui.disable();
                    }
                    let content_width = scroll_content_width(ui);
                    egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt("input_left")
                        .max_height(height - 16.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_max_width(content_width);
                            align_wrapping_content(ui);
                            ui.weak("マウスのボタン");
                            for b in [
                                MouseButtonSlot::Back,
                                MouseButtonSlot::Forward,
                                MouseButtonSlot::Middle,
                            ] {
                                selector(ui, state, Input::Button(b));
                            }
                            ui.weak("リング / パッド X+方向")
                                .on_hover_text("右ドラッグで使います。用途は動きの設定で選びます");
                            ring_picker(ui, state);
                            ui.weak("ジェスチャ")
                                .on_hover_text("右ドラッグで使います。用途は動きの設定で選びます");
                            for p in cached_patterns(state).iter() {
                                selector(ui, state, Input::Gesture(p.clone()));
                            }
                            if let Some(extra) = unregistered_selection(state) {
                                selector(ui, state, extra);
                            }
                            if ui.button("ジェスチャを追加").clicked() {
                                record(state, None);
                            }
                            selector(ui, state, Input::Gestures);
                            selector(ui, state, Input::EditCommonProfiles);
                            if let Input::EditCommon(pattern) = state.operation_view.input.clone() {
                                selector(ui, state, Input::EditCommon(pattern));
                            }
                            ui.weak("ゲームパッド");
                            selector(ui, state, Input::Fixed);
                            ui.weak("キーボード");
                            selector(ui, state, Input::Keyboard);
                        });
                });
            },
        );
        let right_width = point_width(width - left - ui.spacing().item_spacing.x, false);
        ui.allocate_ui_with_layout(
            egui::vec2(right_width, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(right_width);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    if pending {
                        confirmation(ui, state);
                        return;
                    }
                    let content_width = scroll_content_width(ui);
                    egui::ScrollArea::vertical()
                        .scroll_source(egui::scroll_area::ScrollSource {
                            drag: egui::scroll_area::DragScroll::Always,
                            ..Default::default()
                        })
                        .id_salt((
                            "input_right",
                            state.operation_view.input.label(),
                            state.operation_view.input_screen,
                        ))
                        .max_height(height - 16.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_max_width(content_width);
                            align_wrapping_content(ui);
                            right(ui, state);
                        });
                });
            },
        );
    });
}

fn screen_restore(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let input = &state.operation_view.input;
    if !matches!(input, Input::Button(_) | Input::Ring(_) | Input::Gesture(_)) {
        return;
    }
    let screen = state.operation_view.input_screen;
    let enabled = screen.is_some_and(|s| !(s.is_edit() && matches!(input, Input::Ring(_))));
    let label = match screen {
        Some(s) if enabled => format!(
            "{}の{}を{}",
            s.label(),
            match input {
                Input::Gesture(_) => format!("ジェスチャ {}", input.label()),
                _ => input.label(),
            },
            if s.is_added() {
                "元の動作に戻す"
            } else {
                "既定に戻す"
            }
        ),
        Some(_) => "編集画面ではリングを使いません".into(),
        None => "画面を選ぶと既定に戻せます".into(),
    };
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(&label).min_size(egui::vec2(0.0, 28.0)),
    );
    if response.on_disabled_hover_text(&label).clicked() {
        close_edit(state);
        model::reset_screen_input(
            &mut state.settings.ring_shortcuts,
            screen.unwrap(),
            &state.operation_view.input,
            state.assignment_screens,
        );
    }
}
fn ring_picker(ui: &mut egui::Ui, state: &mut PreferencesState) {
    use RingDirection::*;
    egui::Grid::new("ring_direction_picker").show(ui, |ui| {
        for row in [
            [Some(UpLeft), Some(Up), Some(UpRight)],
            [Some(Left), None, Some(Right)],
            [Some(DownLeft), Some(Down), Some(DownRight)],
        ] {
            for direction in row {
                if let Some(d) = direction {
                    let r = ui.add_sized(
                        [48.0, 26.0],
                        egui::Button::new(d.label())
                            .selected(state.operation_view.input == Input::Ring(d)),
                    );
                    let text = ring_description(state, d);
                    access(
                        &r,
                        format!("リングの方向を選ぶ: {} / {}", ring_target(state), d.label()),
                    );
                    r.clone().on_hover_text(text);
                    if r.clicked() && state.operation_edit.proposal().is_none() {
                        edit::switch_candidate_target(state, Input::Ring(d), None);
                    }
                } else {
                    ui.label("X");
                }
            }
            ui.end_row();
        }
    });
}
fn selector(ui: &mut egui::Ui, state: &mut PreferencesState, input: Input) {
    if matches!(&input, Input::Gesture(p) | Input::EditCommon(p) if !cached_patterns(state).contains(p))
    {
        let label = format!("{} (操作を選んでください)", input.label());
        let button = ui.add(
            egui::Button::new(format!("{}\n操作を選んでください", input.label()))
                .selected(state.operation_view.input == input),
        );
        access(&button, format!("入力を選ぶ: {label}"));
        if button.clicked() {
            edit::switch_candidate_target(state, input, None);
        }
        return;
    }
    let identity = input.label();
    let label = input.label();
    let value = summary(state, &input);
    let width = ui.available_width();
    let name_width = (ui
        .painter()
        .layout_no_wrap(
            label.clone(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + 8.0)
        .min(width - 20.0);
    let response = table_row(
        ui,
        ("input", &identity),
        &format!("入力を選ぶ: {}", label),
        state.operation_view.input == input,
        false,
        &[
            Cell::new(&label, name_width),
            Cell::new(&value, width - name_width).kind(CellKind::RightWeak),
        ],
    )
    .on_hover_text(format!("{} / {}", label, value));
    if response.clicked() && state.operation_edit.proposal().is_none() {
        edit::switch_candidate_target(state, input, None);
    }
}
pub fn record(state: &mut PreferencesState, index: Option<usize>) {
    let destination = if matches!(
        state.operation_view.input,
        Input::EditCommonProfiles | Input::EditCommon(_)
    ) {
        GestureDestination::Legacy(RightDragContext::EditMode)
    } else if let Some(screen) = state.operation_view.input_screen {
        if screen.is_added() {
            GestureDestination::Screen(screen)
        } else {
            GestureDestination::Legacy(right_drag_context(screen))
        }
    } else {
        GestureDestination::Grouped
    };
    record_for(state, index, destination);
}
pub(super) fn record_for(
    state: &mut PreferencesState,
    index: Option<usize>,
    destination: GestureDestination,
) {
    if !finish_key_edit(state) {
        return;
    }
    close_edit(state);
    state
        .operation_edit
        .set_recorder(Some(OperationMouseGestureRecorder {
            destination,
            replace_index: index,
            pattern: vec![],
            points: vec![],
            recording: false,
            error: None,
        }));
}
fn right(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let input = state.operation_view.input.clone();
    ui.heading(input.title());
    match input {
        Input::Fixed => {
            ui.small("固定のボタンは既定動作を使います。X+方向は右ドラッグのリングと共通です。");
            if !state.settings.gamepad_enabled {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "ゲームパッドは無効です。動きの設定で有効にできます。",
                );
            }
            for &ctx in RingShortcutContext::all() {
                ui.collapsing(ctx.label(), |ui| controls::gamepad_layout_preview(ui, ctx));
            }
            return;
        }
        Input::Keyboard => {
            keyboard(ui, state);
            return;
        }
        Input::Gestures => {
            let mut screen = state.operation_view.input_screen.unwrap_or(Screen::Image);
            let combo = egui::ComboBox::from_id_salt("gesture_profile_screen")
                .selected_text(screen.label())
                .show_ui(ui, |ui| {
                    for s in model::screens(state.assignment_screens) {
                        ui.selectable_value(&mut screen, s, s.label());
                    }
                });
            access(&combo.response, "ジェスチャを管理する画面");
            if state.operation_view.input_screen != Some(screen) {
                edit::switch_candidate_target(state, Input::Gestures, Some(screen));
            }
            right_drag_status(
                ui,
                state,
                &[screen],
                crate::ring_shortcut::RightDragMode::MouseGesture,
            );
            if screen.is_added() {
                screen_gestures(ui, state, screen);
            } else {
                gesture_profile(
                    ui,
                    state,
                    controls::right_drag_context_for_ring_context(route::legacy_context(screen)),
                );
            }
            return;
        }
        Input::EditCommon(ref pattern) => {
            right_drag_status(
                ui,
                state,
                &[Screen::Crop],
                crate::ring_shortcut::RightDragMode::MouseGesture,
            );
            let target = input.candidate_target(state.operation_view.input_screen);
            let action = state
                .settings
                .ring_shortcuts
                .mouse_gestures_edit
                .bindings
                .iter()
                .find(|b| b.pattern == *pattern)
                .map(|b| b.action.clone())
                .unwrap_or_default();
            if let Some(value) = candidates::draw(ui, state, target, &input, Some(&action), None) {
                state.write_operation_candidate(target, &input, value);
            }
            return;
        }
        Input::EditCommonProfiles => {
            right_drag_status(
                ui,
                state,
                &[Screen::Crop],
                crate::ring_shortcut::RightDragMode::MouseGesture,
            );
            gesture_profile(ui, state, RightDragContext::EditMode);
            return;
        }
        _ => {}
    }
    screen_restore(ui, state);
    if let Input::Ring(_) = input {
        ring_overview(ui, state);
    }
    let common = model::common(
        &state.settings.ring_shortcuts,
        &input,
        state.assignment_screens,
    );
    let heading = if matches!(input, Input::Gesture(_)) {
        "同じ形に同じ操作を入れる"
    } else {
        "一覧・画像・動画にまとめて設定"
    };
    let value = common
        .as_ref()
        .map(|a| {
            row_owner::label(
                a,
                row_owner::label_screen(
                    a,
                    model::CandidateTarget::Grouped,
                    input.kind(),
                    state.assignment_screens,
                ),
            )
        })
        .unwrap_or_else(|| "画面ごとに違います".into());
    if table_row(
        ui,
        "grouped_input",
        heading,
        state.operation_view.input_screen.is_none(),
        false,
        &[Cell::new(heading, 0.52), Cell::new(&value, 0.48)],
    )
    .clicked()
    {
        edit::switch_candidate_target(state, input.clone(), None);
    }
    let primary_count = model::PRIMARY
        .iter()
        .filter(|&&s| {
            model::resolved(
                &state.settings.ring_shortcuts,
                s,
                &input,
                state.assignment_screens,
            )
            .action
                != RingActionId::None
        })
        .count();
    egui::CollapsingHeader::new(format!("画面ごとの設定 ({} 画面に設定あり)", primary_count))
        .id_salt(("primary_assignments", input.label()))
        .default_open(common.is_none())
        .show(ui, |ui| {
            table_header(ui, &[("画面", 0.28), ("操作", 0.72)]);
            for &s in model::PRIMARY {
                screen_row(ui, state, s, &input);
            }
        });
    let extras: Vec<_> = model::screens(state.assignment_screens)
        .into_iter()
        .filter(|s| s.is_added())
        .collect();
    if !extras.is_empty() {
        let count = extras
            .iter()
            .filter(|s| {
                model::resolved(
                    &state.settings.ring_shortcuts,
                    **s,
                    &input,
                    state.assignment_screens,
                )
                .source
                    == route::AssignmentSource::Screen
            })
            .count();
        egui::CollapsingHeader::new(format!(
            "ページ一覧・編集画面の設定 ({} 画面に設定あり)",
            count
        ))
        .id_salt(("extra_assignments", input.label()))
        .default_open(state.operation_view.expanded_screens)
        .show(ui, |ui| {
            table_header(ui, &[("画面", 0.28), ("操作", 0.72)]);
            for s in extras {
                screen_row(ui, state, s, &input);
            }
        });
    }
    if matches!(input, Input::Gesture(_) | Input::Ring(_)) {
        let screens = state
            .operation_view
            .input_screen
            .map(|s| vec![s])
            .unwrap_or_else(|| model::PRIMARY.to_vec());
        let mode = if matches!(input, Input::Ring(_)) {
            crate::ring_shortcut::RightDragMode::RingShortcut
        } else {
            crate::ring_shortcut::RightDragMode::MouseGesture
        };
        right_drag_status(ui, state, &screens, mode);
        if matches!(input, Input::Ring(_))
            && !state.settings.gamepad_enabled
            && !state
                .operation_view
                .input_screen
                .is_some_and(|s| s.is_edit())
        {
            ui.small("ゲームパッドは無効です。動きの設定で有効にできます。");
        }
    }
    let screen = state.operation_view.input_screen.unwrap_or(Screen::Image);
    let current = model::resolved(
        &state.settings.ring_shortcuts,
        screen,
        &input,
        state.assignment_screens,
    );
    let inherit = screen.is_added().then(|| {
        state.operation_revision();
        if let Some((_, _, s)) = state
            .operation_view
            .cache
            .inherited
            .iter()
            .find(|(s, i, _)| *s == screen && *i == input)
        {
            return s.clone();
        }
        let mut inherited = state.settings.ring_shortcuts.clone();
        model::write(&mut inherited, screen, &input, None);
        let description = model::description(&inherited, screen, &input, state.assignment_screens);
        state
            .operation_view
            .cache
            .inherited
            .push((screen, input.clone(), description.clone()));
        description
    });
    ui.separator();
    ui.strong(if state.operation_view.input_screen.is_some() {
        format!("{}で使う操作を選ぶ", screen.label())
    } else {
        "まとめて設定する操作を選ぶ".into()
    });
    let selected = if state.operation_view.input_screen.is_none() {
        common.as_ref()
    } else {
        Some(&current.action)
    };
    {
        let target = input.candidate_target(state.operation_view.input_screen);
        if let Some(value) = candidates::draw(ui, state, target, &input, selected, inherit) {
            if let Some(screen) = state.operation_view.input_screen {
                state.write_operation_candidate(
                    model::CandidateTarget::Screen(screen),
                    &input,
                    value,
                );
                close_edit(state);
            } else if let Some(action) = value {
                propose(state, input.clone(), action, model::PRIMARY, true);
            }
        }
    }
    if let Input::Gesture(_) = &input {
        let ctx = right_drag_context(screen);
        egui::CollapsingHeader::new("形の描き直し・順番・削除")
            .id_salt(("gesture_detail", input.label(), screen))
            .default_open(state.operation_view.expanded_gestures)
            .show(ui, |ui| {
                if screen.is_added() {
                    screen_gestures(ui, state, screen);
                } else {
                    gesture_profile(ui, state, ctx);
                }
            });
    }
}
fn screen_gestures(ui: &mut egui::Ui, state: &mut PreferencesState, screen: Screen) {
    let (rows, ids) = state.operation_gestures(screen.name().into(), |settings| {
        model::gesture_rows(settings, screen).to_vec()
    });
    if ui.button("この画面に描いて追加").clicked() {
        record_for(state, None, GestureDestination::Screen(screen));
    }
    if ui.button("この画面のジェスチャを元の動作に戻す").clicked() {
        close_edit(state);
        if let Some(fields) = state.settings.ring_shortcuts.screens.get_mut(screen.name()) {
            fields.gestures.clear();
        }
    }
    let columns = GestureColumns::new(ui, &rows);
    columns.header(ui);
    for (index, b) in rows.iter().enumerate() {
        ui.push_id(ids[index], |ui| {
            let action = gesture_row(
                ui,
                &columns,
                b,
                index,
                rows.len(),
                rows[..index].iter().any(|p| p.pattern == b.pattern),
                route::legacy_context(screen),
                screen.label(),
            );
            match action {
                Some(GestureRowAction::Choose) => edit::switch_candidate_target(
                    state,
                    Input::Gesture(b.pattern.clone()),
                    Some(screen),
                ),
                Some(GestureRowAction::Redraw) => {
                    record_for(state, Some(index), GestureDestination::Screen(screen))
                }
                Some(action) => {
                    if let Some(fields) =
                        state.settings.ring_shortcuts.screens.get_mut(screen.name())
                    {
                        let mutation = match action {
                            GestureRowAction::Up => {
                                fields.gestures.swap(index, index - 1);
                                cache::RowMutation::Swap(index, index - 1)
                            }
                            GestureRowAction::Down => {
                                fields.gestures.swap(index, index + 1);
                                cache::RowMutation::Swap(index, index + 1)
                            }
                            GestureRowAction::Delete => {
                                fields.gestures.remove(index);
                                cache::RowMutation::Remove(index)
                            }
                            _ => unreachable!(),
                        };
                        state
                            .operation_view
                            .cache
                            .mutate_rows(screen.name(), mutation);
                        close_edit(state);
                    }
                }
                None => {}
            }
        });
    }
}

fn screen_row(ui: &mut egui::Ui, state: &mut PreferencesState, screen: Screen, input: &Input) {
    let text = model::description(
        &state.settings.ring_shortcuts,
        screen,
        input,
        state.assignment_screens,
    );
    let response = table_row(
        ui,
        ("input_screen", screen),
        &format!("{}の{}の設定", screen.label(), input.label()),
        state.operation_view.input_screen == Some(screen),
        false,
        &[Cell::new(screen.label(), 0.28), Cell::new(&text, 0.72)],
    )
    .on_hover_text(&text);
    if response.clicked() && state.operation_edit.proposal().is_none() {
        edit::switch_candidate_target(state, input.clone(), Some(screen));
    }
}
pub fn gesture_profile(ui: &mut egui::Ui, state: &mut PreferencesState, context: RightDragContext) {
    if state.operation_view.input != Input::Gestures {
        ui.strong(drag_context_label(context));
    }
    if ui
        .button(if context == RightDragContext::EditMode {
            "編集画面で共通のジェスチャを既定に戻す"
        } else {
            "この画面のジェスチャを既定に戻す"
        })
        .clicked()
    {
        close_edit(state);
        state
            .settings
            .ring_shortcuts
            .reset_mouse_gesture_profile(context);
    }
    if ui.button("描いて追加").clicked() {
        record_for(state, None, GestureDestination::Legacy(context));
    }
    let (rows, ids) = state.operation_gestures(format!("legacy:{context:?}"), |settings| {
        settings.mouse_gesture_profile(context).bindings.clone()
    });
    let columns = GestureColumns::new(ui, &rows);
    columns.header(ui);
    for (index, b) in rows.iter().enumerate() {
        ui.push_id(ids[index], |ui| {
            let action = gesture_row(
                ui,
                &columns,
                b,
                index,
                rows.len(),
                rows[..index].iter().any(|p| p.pattern == b.pattern),
                context.gesture_action_context(),
                drag_context_label(context),
            );
            match action {
                Some(GestureRowAction::Choose) => {
                    let input = if context == RightDragContext::EditMode {
                        Input::EditCommon(b.pattern.clone())
                    } else {
                        Input::Gesture(b.pattern.clone())
                    };
                    let screen = (context != RightDragContext::EditMode)
                        .then(|| route::screen_for_context(context.gesture_action_context()));
                    edit::switch_candidate_target(state, input, screen);
                }
                Some(GestureRowAction::Redraw) => {
                    record_for(state, Some(index), GestureDestination::Legacy(context))
                }
                Some(action) => {
                    close_edit(state);
                    let bindings = &mut state
                        .settings
                        .ring_shortcuts
                        .mouse_gesture_profile_mut(context)
                        .bindings;
                    let mutation = match action {
                        GestureRowAction::Up => {
                            bindings.swap(index, index - 1);
                            cache::RowMutation::Swap(index, index - 1)
                        }
                        GestureRowAction::Down => {
                            bindings.swap(index, index + 1);
                            cache::RowMutation::Swap(index, index + 1)
                        }
                        GestureRowAction::Delete => {
                            bindings.remove(index);
                            cache::RowMutation::Remove(index)
                        }
                        _ => unreachable!(),
                    };
                    state
                        .operation_view
                        .cache
                        .mutate_rows(&format!("legacy:{context:?}"), mutation);
                }
                None => {}
            }
        });
    }
}

#[derive(Clone, Copy)]
enum GestureRowAction {
    Choose,
    Redraw,
    Up,
    Down,
    Delete,
}

// Widths depend only on this frame's pane, font and rows; no Grid measurement
// or previous-frame geometry participates in deciding whether buttons move down.
struct GestureColumns {
    shape: f32,
    operation: f32,
    buttons: [f32; 5],
    stacked: bool,
    gap: f32,
}

impl GestureColumns {
    fn new(ui: &egui::Ui, rows: &[crate::ring_shortcut::MouseGestureBinding]) -> Self {
        let text_width = |text: String| {
            ui.painter()
                .layout_no_wrap(
                    text,
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().text_color(),
                )
                .size()
                .x
        };
        let gap = ui.spacing().item_spacing.x;
        let shape = rows
            .iter()
            .map(|b| text_width(format_mouse_gesture_pattern(&b.pattern)))
            .fold(text_width("形".into()), f32::max)
            + 8.0;
        let buttons = ["操作を選ぶ", "描き直し", "上へ", "下へ", "削除"].map(|s| {
            ui.painter()
                .layout_no_wrap(
                    s.into(),
                    egui::TextStyle::Button.resolve(ui.style()),
                    ui.visuals().text_color(),
                )
                .size()
                .x
                + ui.spacing().button_padding.x * 2.0
        });
        let buttons_width = buttons.iter().sum::<f32>() + gap * 4.0;
        let width = ui.available_width() - 8.0;
        let stacked = width < shape + gap * 2.0 + 120.0 + buttons_width;
        let operation =
            (width - shape - gap - if stacked { 0.0 } else { buttons_width + gap }).max(1.0);
        Self {
            shape,
            operation,
            buttons,
            stacked,
            gap,
        }
    }

    fn header(&self, ui: &mut egui::Ui) {
        let h = gesture_row_height(ui);
        let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), h));
        let x = rect.left() + 4.0;
        gesture_cell(
            ui,
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(self.shape, h)),
            |ui| {
                ui.strong("形");
            },
        );
        gesture_cell(
            ui,
            egui::Rect::from_min_size(
                egui::pos2(x + self.shape + self.gap, rect.top()),
                egui::vec2(self.operation, h),
            ),
            |ui| {
                ui.strong("操作");
            },
        );
        if !self.stacked {
            gesture_cell(
                ui,
                egui::Rect::from_min_size(
                    egui::pos2(x + self.shape + self.operation + self.gap * 2.0, rect.top()),
                    egui::vec2(self.buttons.iter().sum::<f32>() + self.gap * 4.0, h),
                ),
                |ui| {
                    ui.strong("ボタン");
                },
            );
        } else {
            ui.strong("ボタン (各行の下段)");
        }
    }
}

// The standard interact height is lower than a line of Japanese text, which would
// clip the buttons and leave their text below the operation name.
fn gesture_row_height(ui: &egui::Ui) -> f32 {
    let text = ui
        .text_style_height(&egui::TextStyle::Button)
        .max(ui.text_style_height(&egui::TextStyle::Body));
    ui.spacing()
        .interact_size
        .y
        .max(text + ui.spacing().button_padding.y * 2.0)
        .ceil()
}

fn gesture_cell<R>(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    draw: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    draw(&mut child)
}

fn gesture_row(
    ui: &mut egui::Ui,
    columns: &GestureColumns,
    binding: &crate::ring_shortcut::MouseGestureBinding,
    index: usize,
    len: usize,
    shadowed: bool,
    context: RingShortcutContext,
    owner_label: &str,
) -> Option<GestureRowAction> {
    let h = gesture_row_height(ui);
    let gap_y = ui.spacing().item_spacing.y;
    let warning = "先の行が使われるため働きません";
    let warning_galley = shadowed.then(|| {
        ui.painter().layout(
            warning.into(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui.visuals().warn_fg_color,
            columns.operation
                + if columns.stacked {
                    0.0
                } else {
                    columns.buttons.iter().sum::<f32>() + columns.gap * 5.0
                },
        )
    });
    let warning_height = warning_galley.as_ref().map_or(0.0, |g| g.size().y + gap_y);
    let height = h + warning_height + if columns.stacked { h + gap_y } else { 0.0 } + 8.0;
    let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), height));
    if index % 2 == 1 {
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().faint_bg_color);
    }
    ui.painter().hline(
        rect.x_range(),
        rect.bottom(),
        ui.visuals().widgets.noninteractive.bg_stroke,
    );
    let shape = format_mouse_gesture_pattern(&binding.pattern);
    let x = rect.left() + 4.0;
    let y = rect.top() + 4.0;
    let op_x = x + columns.shape + columns.gap;
    gesture_cell(
        ui,
        egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(columns.shape, h)),
        |ui| {
            ui.add(egui::Label::new(&shape).extend());
        },
    );
    let operation = row_owner::label(&binding.action, route::screen_for_context(context));
    gesture_cell(
        ui,
        egui::Rect::from_min_size(egui::pos2(op_x, y), egui::vec2(columns.operation, h)),
        |ui| {
            ui.add(egui::Label::new(&operation).truncate())
                .on_hover_text(&operation);
        },
    );
    if let Some(galley) = warning_galley {
        gesture_cell(
            ui,
            egui::Rect::from_min_size(egui::pos2(op_x, y + h + gap_y), galley.size()),
            |ui| {
                ui.add(egui::Label::new(galley));
            },
        );
    }
    let button_x = if columns.stacked {
        x
    } else {
        op_x + columns.operation + columns.gap
    };
    let button_y = if columns.stacked {
        y + h + warning_height + gap_y
    } else {
        y
    };
    let mut clicked = None;
    let mut bx = button_x;
    for (i, (label, action, enabled, reason)) in [
        ("操作を選ぶ", GestureRowAction::Choose, !shadowed, warning),
        (
            "描き直し",
            GestureRowAction::Redraw,
            !shadowed && binding.action != RingActionId::None,
            if shadowed {
                warning
            } else {
                "操作が「なし」の行は描き直せません。操作を選んでください"
            },
        ),
        ("上へ", GestureRowAction::Up, index > 0, "先頭の行です"),
        (
            "下へ",
            GestureRowAction::Down,
            index + 1 < len,
            "最後の行です",
        ),
        ("削除", GestureRowAction::Delete, true, ""),
    ]
    .into_iter()
    .enumerate()
    {
        let r = gesture_cell(
            ui,
            egui::Rect::from_min_size(egui::pos2(bx, button_y), egui::vec2(columns.buttons[i], h)),
            |ui| {
                ui.add_enabled(
                    enabled,
                    egui::Button::new(label).min_size(egui::vec2(columns.buttons[i], h)),
                )
            },
        );
        if i == 4 {
            access(
                &r,
                format!("{}のジェスチャ{}を削除: {}", owner_label, index + 1, shape),
            );
        }
        if r.clicked() {
            clicked = Some(action);
        }
        r.on_disabled_hover_text(reason);
        bx += columns.buttons[i] + columns.gap;
    }
    clicked
}

fn key_assignment_cell(ui: &mut egui::Ui, width: f32, label: egui::Label) -> egui::Response {
    ui.allocate_ui_with_layout(
        egui::vec2(width, ui.spacing().interact_size.y),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_width(width);
            ui.add(label)
        },
    )
    .inner
}

fn keyboard(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let mut key_input = state.operation_view.key_input.clone();
    ui.horizontal(|ui| {
        ui.label("キーを押して選ぶ:");
        let response = crate::ime_focus::add_singleline(ui, &mut key_input, None, |e| {
            e.desired_width(180.0).hint_text("キーの組み合わせ")
        });
        access(&response, "操作を決めるキーの組み合わせ");
        if response.changed() && finish_key_edit(state) {
            edit::set_candidate_key(state, key_input.clone());
            close_edit(state);
        }
        if response.has_focus() && matches!(state.operation_edit, OperationEdit::InputCapture) {
            close_edit(state);
        }
        if ui.button("押して選ぶ").clicked() && finish_key_edit(state) {
            close_edit(state);
            if let Some(id) = ui.ctx().memory(|m| m.focused()) {
                ui.ctx().memory_mut(|m| m.surrender_focus(id));
            }
            state.operation_edit = OperationEdit::InputCapture;
        }
    });
    let cache = state.command_keymap();
    egui::CollapsingHeader::new("キーボードの図から選ぶ")
        .id_salt(egui::Id::unique("input_keyboard_diagram_header"))
        .default_open(state.operation_view.keyboard_diagram_open)
        .show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .scroll_source(egui::scroll_area::ScrollSource {
                    drag: egui::scroll_area::DragScroll::Always,
                    ..Default::default()
                })
                .id_salt("input_keyboard_diagram")
                .show(ui, |ui| controls::keyboard_chord_picker(ui, state, &cache));
        });
    let Ok(Some(chord)) = crate::keymap::parse_chord_for_action(
        KeyAction::GlobalOpenFolder,
        &state.operation_view.key_input,
    ) else {
        return;
    };
    key_assignments(ui, state, &cache.keymap, &cache.conflicts, chord);
    ui.strong("キーに追加する操作");
    if let Some(action) = candidates::draw_keys(ui, state) {
        if !finish_key_edit(state) {
            return;
        }
        let mut chords = state.command_keymap().keymap.effective_chords(action);
        // Trigger-specific restrictions are checked by the live editor rather
        // than writing an invalid override from the candidate list.
        let valid = crate::keymap::parse_chord_for_action(action, &chord.display_name()).is_ok();
        if !chords.contains(&chord) && chords.len() < 3 && valid {
            chords.push(chord);
            let _ = model::write_keys(&mut state.settings.keymap, action, chords);
            close_edit(state);
        } else if !chords.contains(&chord) {
            open_key_edit(state, action);
            state.key_edit_mut().source = Some(chord);
        }
    }
    if let Some(action) = state.operation_edit.key_action() {
        controls::command_editor_for_action(ui, state, &cache.keymap, &cache.conflicts, action);
    }
}

pub(super) fn key_assignments(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    keymap: &crate::keymap::Keymap,
    conflicts: &[crate::keymap::BindingConflict],
    chord: crate::keymap::Chord,
) {
    ui.strong("このキーに入っている操作 (すべて)");
    let actions = controls::actions_for_chord(keymap, chord, None);
    let rows: Vec<_> = actions
        .iter()
        .map(|&action| {
            (
                action,
                key_status::notices(conflicts, action)
                    .into_iter()
                    .filter(|n| n.chord == chord)
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let overlapping = rows
        .iter()
        .filter(|(_, notices)| !notices.is_empty())
        .count();
    if overlapping > 0 {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!("このキーは {} 個の操作で重なっています", overlapping),
        );
    }
    let mut fixed = Vec::new();
    for (action, notices) in rows {
        if let Some((message, false)) =
            controls::command_slot_message(conflicts, action, &chord.display_name())
        {
            ui.label(message);
        }
        let mut kinds = Vec::new();
        for n in notices {
            if !kinds.contains(&n.kind) {
                kinds.push(n.kind);
            }
            if n.peer.is_none() && !fixed.contains(&n.label) {
                fixed.push(n.label);
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = (ui.available_width() - 12.0).max(0.0);
            key_assignment_cell(
                ui,
                width * 0.18,
                egui::Label::new(action.context().description())
                    .truncate()
                    .halign(egui::Align::Min),
            )
            .on_hover_text(action.context().description());
            let suffix = kinds
                .iter()
                .map(|&k| controls::binding_conflict_kind_label(k))
                .collect::<Vec<_>>()
                .join(" / ");
            let suffix_width = width * 0.31;
            let name = row_owner::key_label(action);
            let name_width = width * 0.43;
            key_assignment_cell(
                ui,
                name_width,
                egui::Label::new(&name).truncate().halign(egui::Align::Min),
            )
            .on_hover_text(&name);
            let r = ui
                .allocate_ui_with_layout(
                    egui::vec2(width * 0.08, ui.spacing().interact_size.y),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| ui.small_button("×"),
                )
                .inner;
            access(
                &r,
                format!(
                    "{} / {}のキーを外す: {}",
                    action.context().description(),
                    name,
                    chord.display_name()
                ),
            );
            if r.clicked() && finish_key_edit(state) {
                let chords = state
                    .command_keymap()
                    .keymap
                    .effective_chords(action)
                    .into_iter()
                    .filter(|c| *c != chord)
                    .collect();
                let _ = model::write_keys(&mut state.settings.keymap, action, chords);
                close_edit(state);
            }
            if !kinds.is_empty() {
                key_assignment_cell(
                    ui,
                    suffix_width,
                    egui::Label::new(
                        egui::RichText::new(&suffix).color(ui.visuals().warn_fg_color),
                    )
                    .truncate()
                    .halign(egui::Align::Min),
                )
                .on_hover_ui(|ui| {
                    for kind in kinds {
                        ui.label(controls::binding_conflict_kind_label(kind));
                        ui.label(controls::binding_conflict_kind_help(kind));
                    }
                });
            }
        });
    }
    if !state.operation_edit.key_open() {
        let cache = state.command_keymap();
        let messages: Vec<_> = actions
            .iter()
            .filter_map(|a| cache.overlap_messages.get(&(*a, chord)))
            .collect();
        if let Some(first) = messages.first() {
            ui.label(if messages.iter().all(|m| m == first) {
                first.as_str()
            } else {
                key_status::OVERLAP_MESSAGE
            });
        }
    }
    for name in fixed {
        let text = format!("固定のキーと重なり — {}", name);
        ui.add(
            egui::Label::new(egui::RichText::new(&text).color(ui.visuals().warn_fg_color))
                .truncate(),
        )
        .on_hover_text(format!(
            "{}\n{}",
            text,
            controls::binding_conflict_kind_help(crate::keymap::BindingConflictKind::Reserved)
        ));
    }
}

fn ring_target(state: &PreferencesState) -> &'static str {
    state
        .operation_view
        .input_screen
        .map(|s| s.label())
        .unwrap_or("一覧・画像・動画")
}
fn ring_description(state: &mut PreferencesState, direction: RingDirection) -> String {
    let input = Input::Ring(direction);
    let value = match state.operation_view.input_screen {
        Some(screen) => model::description(
            &state.settings.ring_shortcuts,
            screen,
            &input,
            state.assignment_screens,
        ),
        None => summary(state, &input),
    };
    format!("{}: {}", direction.label(), value)
}
fn ring_overview(ui: &mut egui::Ui, state: &mut PreferencesState) {
    let target = ring_target(state);
    ui.strong(format!("{}のリング (8方向)", target));
    let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    for pair in RingDirection::all().chunks(2) {
        ui.horizontal_top(|ui| {
            for &direction in pair {
                let input = Input::Ring(direction);
                let text = ring_description(state, direction);
                let r = ui.add_sized(
                    [width, ui.spacing().interact_size.y],
                    egui::Button::new(egui::RichText::new(&text))
                        .truncate()
                        .selected(state.operation_view.input == input),
                );
                access(
                    &r,
                    format!("リング全体から選ぶ: {} / {}", target, direction.label()),
                );
                let clicked = r.clicked();
                r.on_hover_text(&text);
                if clicked {
                    let screen = state.operation_view.input_screen;
                    edit::switch_candidate_target(state, input, screen);
                }
            }
        });
    }
}

fn unregistered_selection(state: &mut PreferencesState) -> Option<Input> {
    if let Input::Gesture(p) = &state.operation_view.input {
        let p = p.clone();
        if !cached_patterns(state).contains(&p) {
            return Some(Input::Gesture(p));
        }
    }
    None
}
fn is_unregistered(state: &PreferencesState, input: &Input) -> bool {
    match input {
        Input::EditCommon(p) => !state
            .settings
            .ring_shortcuts
            .mouse_gestures_edit
            .bindings
            .iter()
            .any(|b| b.pattern == *p),
        Input::Gesture(p) => {
            if let Some(screen) = state.operation_view.input_screen {
                !model::gesture_rows(&state.settings.ring_shortcuts, screen)
                    .iter()
                    .any(|b| b.pattern == *p)
            } else {
                !model::PRIMARY.iter().any(|s| {
                    model::gesture_rows(&state.settings.ring_shortcuts, *s)
                        .iter()
                        .any(|b| b.pattern == *p)
                })
            }
        }
        _ => false,
    }
}

fn selection_label(state: &PreferencesState, input: &Input) -> String {
    let mut label = input.label();
    if *input == state.operation_view.input && is_unregistered(state, input) {
        label.push_str(" (操作を選んでください)");
    }
    label
}

#[cfg(test)]
mod stage10_geometry_tests {
    use super::*;
    use crate::ring_shortcut::{MouseGestureBinding, MouseGestureDirection as D};

    #[test]
    fn stage10_gesture_columns_and_whole_button_groups_align_at_three_sizes() {
        for (size, scale) in [
            (egui::vec2(1400.0, 900.0), 1.0),
            (egui::vec2(1093.0, 614.0), 1.0),
            (egui::vec2(546.5, 307.0), 2.0),
        ] {
            let pattern = vec![
                D::Up,
                D::Right,
                D::Down,
                D::Left,
                D::Up,
                D::Right,
                D::Down,
                D::Left,
            ];
            let rows = vec![
                MouseGestureBinding::new(pattern.clone(), RingActionId::CopyFiles),
                MouseGestureBinding::new(pattern.clone(), RingActionId::CopyFiles),
                MouseGestureBinding::new(
                    pattern.iter().copied().rev().collect(),
                    RingActionId::CopyFiles,
                ),
            ];
            // Actual row renderer at the right pane's width (900pt dialog),
            // or the compact pane's width on the 200% desktop. This isolates
            // the rows from scrolling while retaining the real font and scale.
            let texts = super::super::tests::stage10_painted_texts(size, scale, |ui| {
                ui.set_width(if scale == 1.0 { 594.0 } else { size.x - 32.0 });
                let columns = GestureColumns::new(ui, &rows);
                columns.header(ui);
                for (index, binding) in rows.iter().enumerate() {
                    ui.push_id(index, |ui| {
                        gesture_row(
                            ui,
                            &columns,
                            binding,
                            index,
                            rows.len(),
                            index == 1,
                            RingShortcutContext::ImageFullscreen,
                            "画像",
                        );
                    });
                }
            });
            let find = |label: &str| {
                texts
                    .iter()
                    .filter(|(t, _)| t == label)
                    .map(|(_, r)| *r)
                    .collect::<Vec<_>>()
            };
            let choose = find("操作を選ぶ");
            assert_eq!(choose.len(), rows.len(), "{size:?} x{scale}");
            for label in ["描き直し", "上へ", "下へ", "削除"] {
                let buttons = find(label);
                assert_eq!(buttons.len(), choose.len(), "{label}");
                assert!(
                    buttons
                        .iter()
                        .all(|r| (r.left() - buttons[0].left()).abs() < 1.0)
                );
                for (a, b) in choose.iter().zip(buttons) {
                    assert!(
                        (a.top() - b.top()).abs() < 1.0,
                        "{size:?} x{scale}: {label} {a:?} {b:?}"
                    );
                    assert!(b.right() <= size.x, "button clipped: {b:?}");
                }
            }
            assert!(
                choose
                    .iter()
                    .all(|r| (r.left() - choose[0].left()).abs() < 1.0)
            );
            let operation = row_owner::label(&RingActionId::CopyFiles, Screen::Image);
            let operations = find(&operation);
            assert_eq!(operations.len(), rows.len());
            assert!(
                operations
                    .iter()
                    .all(|r| (r.left() - operations[0].left()).abs() < 1.0)
            );
            assert!((find("操作")[0].left() - operations[0].left()).abs() < 1.0);
            let mut shapes: Vec<_> = rows
                .iter()
                .map(|b| format_mouse_gesture_pattern(&b.pattern))
                .collect();
            shapes.sort();
            shapes.dedup();
            let mut shape_rects: Vec<_> = shapes
                .iter()
                .flat_map(|p| {
                    assert_eq!(p.chars().count(), 8);
                    find(p)
                })
                .collect();
            shape_rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
            assert_eq!(shape_rects.len(), rows.len());
            assert!(
                shape_rects
                    .iter()
                    .all(|r| (r.left() - find("形")[0].left()).abs() < 1.0)
            );
            for ((shape, operation), button) in shape_rects.iter().zip(&operations).zip(&choose) {
                assert!((shape.center().y - operation.center().y).abs() < 1.0);
                assert!(
                    shape.right() <= operation.left(),
                    "eight motions must fit their column"
                );
                if scale == 2.0 {
                    assert!(
                        button.top() > operation.bottom(),
                        "whole group must move down"
                    );
                } else {
                    assert!(
                        (button.center().y - operation.center().y).abs() < 1.0,
                        "{size:?} x{scale}: {button:?} {operation:?}"
                    );
                }
            }
            let warning = find("先の行が使われるため働きません");
            assert_eq!(warning.len(), 1);
            assert!((warning[0].left() - operations[1].left()).abs() < 1.0);
            assert!(warning[0].top() > operations[1].bottom());
        }
    }
}
