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
pub fn summary(state: &PreferencesState, input: &Input) -> String {
    match input {
        Input::Keyboard => String::new(),
        Input::Fixed => "固定".into(),
        Input::EditCommon => format!(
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
            Some(a) => a.label_for_context(RingShortcutContext::Grid).into(),
            None => "画面ごと".into(),
        },
    }
}
pub fn draw(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
    let pending = state.operation_view.pending.is_some();
    let height = ui.available_height();
    let width = ui.available_width();
    if width < 720.0 {
        let mut input = state.operation_view.input.clone();
        let combo = ui
            .add_enabled_ui(!pending, |ui| {
                egui::ComboBox::from_id_salt("compact_input_picker")
                    .width(width - 12.0)
                    .truncate()
                    .selected_text(input.label())
                    .show_ui(ui, |ui| {
                        for value in all_inputs(state) {
                            ui.selectable_value(&mut input, value.clone(), value.label());
                        }
                        if ui.button("ジェスチャを追加").clicked() {
                            record(state, RingActionId::None, None);
                            ui.close();
                        }
                    })
            })
            .inner;
        access(&combo.response, "入力を選ぶ");
        if input != state.operation_view.input && state.operation_view.pending.is_none() {
            cancel_capture(state);
            state.operation_view.input = input;
            state.operation_view.input_screen = None;
        }
        if pending {
            confirmation(ui, state);
            return;
        }
        egui::ScrollArea::vertical()
            .id_salt("input_right")
            .max_height(ui.available_height())
            .auto_shrink([false, false])
            .show(ui, |ui| right(ui, state, blocked));
        return;
    }
    ui.horizontal_top(|ui| {
        let left = 250.0;
        ui.allocate_ui_with_layout(
            egui::vec2(left, height),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_width(left);
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    if pending {
                        ui.disable();
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("input_left")
                        .max_height(height - 16.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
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
                            for p in patterns(state) {
                                selector(ui, state, Input::Gesture(p));
                            }
                            if ui.button("ジェスチャを追加").clicked() {
                                record(state, RingActionId::None, None);
                            }
                            selector(ui, state, Input::EditCommon);
                            ui.weak("ゲームパッド");
                            selector(ui, state, Input::Fixed);
                            ui.weak("キーボード");
                            selector(ui, state, Input::Keyboard);
                        });
                });
            },
        );
        let right_width = (width - left - ui.spacing().item_spacing.x).max(100.0);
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
                    egui::ScrollArea::vertical()
                        .id_salt("input_right")
                        .max_height(height - 16.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| right(ui, state, blocked));
                });
            },
        );
    });
}
fn all_inputs(state: &PreferencesState) -> Vec<Input> {
    [
        MouseButtonSlot::Back,
        MouseButtonSlot::Forward,
        MouseButtonSlot::Middle,
    ]
    .into_iter()
    .map(Input::Button)
    .chain(RingDirection::all().iter().copied().map(Input::Ring))
    .chain(patterns(state).into_iter().map(Input::Gesture))
    .chain([Input::EditCommon, Input::Fixed, Input::Keyboard])
    .collect()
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
                    access(&r, format!("リングの方向を選ぶ: {}", d.label()));
                    if r.clicked() && state.operation_view.pending.is_none() {
                        cancel_capture(state);
                        state.operation_view.input = Input::Ring(d);
                        state.operation_view.input_screen = None;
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
        ("input", &label),
        &format!("入力を選ぶ: {}", label),
        state.operation_view.input == input,
        false,
        &[
            Cell::new(&label, name_width),
            Cell::new(&value, width - name_width).kind(CellKind::RightWeak),
        ],
    )
    .on_hover_text(format!("{} / {}", label, value));
    if response.clicked() && state.operation_view.pending.is_none() {
        cancel_capture(state);
        state.operation_view.input = input;
        state.operation_view.input_screen = None;
    }
}
pub fn record(state: &mut PreferencesState, action: RingActionId, index: Option<usize>) {
    let context = if state.operation_view.input == Input::EditCommon {
        RightDragContext::EditMode
    } else {
        controls::right_drag_context_for_ring_context(route::legacy_context(
            state.operation_view.input_screen.unwrap_or(Screen::Image),
        ))
    };
    state.operation_mouse_gesture_recorder = Some(OperationMouseGestureRecorder {
        destination: state
            .operation_view
            .input_screen
            .filter(|s| s.is_added())
            .filter(|_| state.operation_view.input != Input::EditCommon)
            .map(GestureDestination::Screen)
            .unwrap_or(GestureDestination::Legacy(context)),
        action,
        replace_index: index,
        pattern: vec![],
        points: vec![],
        recording: false,
        error: None,
    });
}
fn right(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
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
            keyboard(ui, state, blocked);
            return;
        }
        Input::EditCommon => {
            gesture_profile(ui, state, RightDragContext::EditMode);
            return;
        }
        _ => {}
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
        .map(|a| a.label_for_context(RingShortcutContext::Grid))
        .unwrap_or("画面ごとに違います");
    if table_row(
        ui,
        "grouped_input",
        heading,
        state.operation_view.input_screen.is_none(),
        false,
        &[Cell::new(heading, 0.52), Cell::new(value, 0.48)],
    )
    .clicked()
    {
        state.operation_view.input_screen = None;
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
        .default_open(state.operation_view.expanded_screens)
        .show(ui, |ui| {
            table_header(ui, &[("画面", 0.28), ("操作", 0.72)]);
            for s in extras {
                screen_row(ui, state, s, &input);
            }
        });
    }
    let screen = state.operation_view.input_screen.unwrap_or(Screen::Image);
    let current = model::resolved(
        &state.settings.ring_shortcuts,
        screen,
        &input,
        state.assignment_screens,
    );
    let inherit = screen.is_added().then(|| {
        let mut inherited = state.settings.ring_shortcuts.clone();
        model::write(&mut inherited, screen, &input, None);
        model::description(&inherited, screen, &input, state.assignment_screens)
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
    if let Some(value) = candidates::draw(ui, state, screen, &input, selected, inherit) {
        if let Some(screen) = state.operation_view.input_screen {
            model::write(&mut state.settings.ring_shortcuts, screen, &input, value);
        } else if let Some(action) = value {
            propose(state, input.clone(), action, model::PRIMARY, true);
        }
    }
    if matches!(input, Input::Ring(_)) {
        if !state
            .settings
            .ring_shortcuts
            .mouse_ring_enabled(route::legacy_context(screen))
        {
            ui.small("右ドラッグのリングは無効です。動きの設定で用途を変更できます。");
        }
        if !state.settings.gamepad_enabled {
            ui.small("ゲームパッドは無効です。動きの設定で有効にできます。");
        }
    }
    if let Input::Gesture(_) = &input {
        let ctx = controls::right_drag_context_for_ring_context(route::legacy_context(screen));
        egui::CollapsingHeader::new("形の描き直し・順番・削除")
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
    let rows = state
        .settings
        .ring_shortcuts
        .screens
        .get(screen.name())
        .map(|f| f.gestures.clone())
        .unwrap_or_default();
    if ui.button("この画面に描いて追加").clicked() {
        record(state, RingActionId::None, None);
    }
    if ui.button("この画面のジェスチャを既定に戻す").clicked() {
        if let Some(fields) = state.settings.ring_shortcuts.screens.get_mut(screen.name()) {
            fields.gestures.clear();
        }
    }
    for (index, b) in rows.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} / {}",
                format_mouse_gesture_pattern(&b.pattern),
                b.action.label_for_context(route::legacy_context(screen))
            ));
            if rows[..index].iter().any(|p| p.pattern == b.pattern) {
                ui.colored_label(ui.visuals().warn_fg_color, "重複: 先頭の設定が働きます");
            }
            if ui.button("描き直し").clicked() {
                record(state, b.action.clone(), Some(index));
            }
            if let Some(fields) = state.settings.ring_shortcuts.screens.get_mut(screen.name()) {
                if index > 0 && ui.button("上へ").clicked() {
                    fields.gestures.swap(index, index - 1);
                }
                if index + 1 < rows.len() && ui.button("下へ").clicked() {
                    fields.gestures.swap(index, index + 1);
                }
                let remove = ui.button("削除");
                access(
                    &remove,
                    format!(
                        "{}のジェスチャ{}を削除: {}",
                        screen.label(),
                        index + 1,
                        format_mouse_gesture_pattern(&b.pattern)
                    ),
                );
                if remove.clicked() {
                    fields.gestures.remove(index);
                }
            }
            if ui.button("操作を選ぶ").clicked() {
                state.operation_view.input = Input::Gesture(b.pattern.clone());
                state.operation_view.input_screen = Some(screen);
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
    if response.clicked() && state.operation_view.pending.is_none() {
        cancel_capture(state);
        state.operation_view.input_screen = Some(screen);
    }
}
pub fn gesture_profile(ui: &mut egui::Ui, state: &mut PreferencesState, context: RightDragContext) {
    ui.strong(drag_context_label(context));
    if ui
        .button(if context == RightDragContext::EditMode {
            "編集画面で共通のジェスチャを既定に戻す"
        } else {
            "この画面のジェスチャを既定に戻す"
        })
        .clicked()
    {
        state
            .settings
            .ring_shortcuts
            .reset_mouse_gesture_profile(context);
    }
    if ui.button("描いて追加").clicked() {
        state.operation_view.input = if context == RightDragContext::EditMode {
            Input::EditCommon
        } else {
            Input::Gesture(vec![])
        };
        record(state, RingActionId::None, None);
    }
    let rows = state
        .settings
        .ring_shortcuts
        .mouse_gesture_profile(context)
        .bindings
        .clone();
    for (index, b) in rows.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} / {}",
                format_mouse_gesture_pattern(&b.pattern),
                b.action.label_for_context(context.gesture_action_context())
            ));
            if rows[..index].iter().any(|p| p.pattern == b.pattern) {
                ui.colored_label(ui.visuals().warn_fg_color, "重複: 先頭の設定が働きます");
            }
            if ui.button("描き直し").clicked() {
                record(state, b.action.clone(), Some(index));
            }
            if index > 0 && ui.button("上へ").clicked() {
                state
                    .settings
                    .ring_shortcuts
                    .mouse_gesture_profile_mut(context)
                    .bindings
                    .swap(index, index - 1);
            }
            if index + 1 < rows.len() && ui.button("下へ").clicked() {
                state
                    .settings
                    .ring_shortcuts
                    .mouse_gesture_profile_mut(context)
                    .bindings
                    .swap(index, index + 1);
            }
            let remove = ui.button("削除");
            access(
                &remove,
                format!(
                    "{}のジェスチャ{}を削除: {}",
                    drag_context_label(context),
                    index + 1,
                    format_mouse_gesture_pattern(&b.pattern)
                ),
            );
            if remove.clicked() {
                state
                    .settings
                    .ring_shortcuts
                    .mouse_gesture_profile_mut(context)
                    .bindings
                    .remove(index);
            }
            if ui.button("操作を選ぶ").clicked() {
                state.operation_assignment_editor = Some(OperationAssignmentEditor {
                    target: OperationAssignmentTarget::MouseGesture { context, index },
                    tab: OperationAssignmentTab::MouseGesture,
                });
            }
        });
    }
    if let Some(OperationAssignmentEditor {
        target:
            OperationAssignmentTarget::MouseGesture {
                context: ctx,
                index,
            },
        ..
    }) = state.operation_assignment_editor.clone()
    {
        if ctx == context {
            if let Some(b) = rows.get(index) {
                let input = if context == RightDragContext::EditMode {
                    Input::EditCommon
                } else {
                    Input::Gesture(b.pattern.clone())
                };
                if let Some(Some(a)) = candidates::draw(
                    ui,
                    state,
                    route::screen_for_context(context.gesture_action_context()),
                    &input,
                    Some(&b.action),
                    None,
                ) {
                    let a = if context == RightDragContext::EditMode {
                        match route::edit_common_action(a) {
                            Ok(a) => a,
                            Err(_) => return,
                        }
                    } else {
                        a
                    };
                    if let Some(b) = state
                        .settings
                        .ring_shortcuts
                        .mouse_gesture_profile_mut(context)
                        .bindings
                        .get_mut(index)
                    {
                        b.action = a;
                    }
                }
            }
        }
    }
}
fn keyboard(ui: &mut egui::Ui, state: &mut PreferencesState, blocked: bool) {
    ui.horizontal(|ui| {
        ui.label("キーを押して選ぶ:");
        let response =
            crate::ime_focus::add_singleline(ui, &mut state.operation_view.key_input, None, |e| {
                e.desired_width(180.0).hint_text("キーの組み合わせ")
            });
        access(&response, "操作を決めるキーの組み合わせ");
        if ui.button("押して選ぶ").clicked() {
            state.command_capture_slot = Some(0);
        }
    });
    if state.command_capture_slot.is_some() {
        if let Some(result) =
            controls::poll_command_chord_capture(ui.ctx(), KeyAction::GlobalOpenFolder, blocked)
        {
            if let Ok(label) = result {
                state.operation_view.key_input = label;
            }
            state.command_capture_slot = None;
        }
    }
    let cache = state.command_keymap();
    ui.collapsing("キーボードの図から選ぶ", |ui| {
        egui::ScrollArea::horizontal()
            .id_salt("input_keyboard_diagram")
            .show(ui, |ui| controls::keyboard_chord_picker(ui, state, &cache));
    });
    if let Some(OperationAssignmentEditor {
        target: OperationAssignmentTarget::Chord(c),
        ..
    }) = state.operation_assignment_editor.clone()
    {
        state.operation_view.key_input = c.display_name();
        state.operation_assignment_editor = None;
    }
    let Ok(Some(chord)) = crate::keymap::parse_chord_for_action(
        KeyAction::GlobalOpenFolder,
        &state.operation_view.key_input,
    ) else {
        return;
    };
    key_assignments(ui, state, &cache.keymap, &cache.conflicts, chord);
    ui.strong("キーに追加する操作");
    if let Some(action) = candidates::draw_keys(ui, state) {
        let mut chords = cache.keymap.effective_chords(action);
        // Trigger-specific restrictions are checked by the live editor rather
        // than writing an invalid override from the candidate list.
        let valid = crate::keymap::parse_chord_for_action(action, &chord.display_name()).is_ok();
        if !chords.contains(&chord) && chords.len() < 3 && valid {
            chords.push(chord);
            state.settings.keymap.set_override_chords(action, chords);
        } else if !chords.contains(&chord) {
            state.command_editor_source_chord = Some(chord);
            state.operation_assignment_editor = Some(OperationAssignmentEditor {
                target: OperationAssignmentTarget::Key(action),
                tab: OperationAssignmentTab::Keyboard,
            });
        }
    }
    if let Some(OperationAssignmentEditor {
        target: OperationAssignmentTarget::Key(action),
        ..
    }) = state.operation_assignment_editor.clone()
    {
        controls::command_editor_for_action(
            ui,
            state,
            &cache.keymap,
            &cache.conflicts,
            blocked,
            action,
        );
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
            ui.label(action.context().description());
            let suffix = kinds
                .iter()
                .map(|&k| controls::binding_conflict_kind_label(k))
                .collect::<Vec<_>>()
                .join(" / ");
            let suffix_width = (ui
                .painter()
                .layout_no_wrap(
                    suffix.clone(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().warn_fg_color,
                )
                .size()
                .x
                + ui.spacing().item_spacing.x)
                .min(ui.available_width() * 0.55);
            let name = crate::keymap::compact_key_action_label(action);
            let name_width = (ui.available_width() - suffix_width - 32.0).max(0.0);
            ui.add_sized(
                egui::vec2(name_width, ui.spacing().interact_size.y),
                egui::Label::new(&name).truncate().halign(egui::Align::Min),
            )
            .on_hover_text(&name);
            let r = ui.button("×");
            access(&r, format!("{}のキーを外す", name));
            if r.clicked() {
                let chords = keymap
                    .effective_chords(action)
                    .into_iter()
                    .filter(|c| *c != chord)
                    .collect();
                state.settings.keymap.set_override_chords(action, chords);
            }
            if !kinds.is_empty() {
                ui.add_sized(
                    egui::vec2(suffix_width, ui.spacing().interact_size.y),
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
