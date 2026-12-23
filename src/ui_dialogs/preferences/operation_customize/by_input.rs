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
        Input::Keyboard => "押して選ぶ・図から選ぶ".into(),
        Input::Fixed => "変更できません".into(),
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
    let width = ui.available_width();
    if width < 720.0 || state.operation_view.input == Input::Keyboard {
        ui.collapsing("入力を選ぶ", |ui| {
            for b in [
                MouseButtonSlot::Back,
                MouseButtonSlot::Forward,
                MouseButtonSlot::Middle,
            ] {
                selector(ui, state, Input::Button(b));
            }
            for &d in RingDirection::all() {
                selector(ui, state, Input::Ring(d));
            }
            for p in patterns(state) {
                selector(ui, state, Input::Gesture(p));
            }
            for input in [Input::EditCommon, Input::Fixed, Input::Keyboard] {
                selector(ui, state, input);
            }
            if ui.button("ジェスチャを追加").clicked() {
                record(state, RingActionId::None, None);
            }
        });
        right(ui, state, blocked);
        return;
    }
    ui.columns(2, |cols| {
        cols[0].set_width((width * 0.30).max(165.0));
        cols[0].heading("入力を選ぶ");
        cols[0].strong("マウスのボタン");
        for b in [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ] {
            selector(&mut cols[0], state, Input::Button(b));
        }
        cols[0].strong("右ドラッグのリング / パッド X+方向");
        ring_picker(&mut cols[0], state);
        cols[0].strong("右ドラッグのジェスチャ");
        for p in patterns(state) {
            selector(&mut cols[0], state, Input::Gesture(p));
        }
        if cols[0].button("ジェスチャを追加").clicked() {
            record(state, RingActionId::None, None);
        }
        selector(&mut cols[0], state, Input::EditCommon);
        cols[0].strong("ゲームパッド");
        selector(&mut cols[0], state, Input::Fixed);
        cols[0].strong("キーボード");
        selector(&mut cols[0], state, Input::Keyboard);
        right(&mut cols[1], state, blocked);
    });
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
                    if r.clicked() {
                        state.operation_view.input = Input::Ring(d);
                        state.operation_view.screen = None;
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
    let response = ui.add(
        egui::Button::new(format!("{}  {}", input.label(), summary(state, &input)))
            .selected(state.operation_view.input == input),
    );
    access(&response, format!("入力を選ぶ: {}", input.label()));
    if response.clicked() {
        state.operation_view.input = input;
        state.operation_view.screen = None;
    }
}
pub fn record(state: &mut PreferencesState, action: RingActionId, index: Option<usize>) {
    let context = if state.operation_view.input == Input::EditCommon {
        RightDragContext::EditMode
    } else {
        controls::right_drag_context_for_ring_context(route::legacy_context(
            state.operation_view.screen.unwrap_or(Screen::Image),
        ))
    };
    state.operation_mouse_gesture_recorder = Some(OperationMouseGestureRecorder {
        destination: state
            .operation_view
            .screen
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
    ui.heading(input.label());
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
    ui.strong(if matches!(input, Input::Gesture(_)) {
        "同じ形に同じ操作を入れる"
    } else {
        "一覧・画像・動画にまとめて設定"
    });
    ui.label(
        common
            .as_ref()
            .map(|a| a.label_for_context(RingShortcutContext::Grid))
            .unwrap_or("画面ごとに違います"),
    );
    if ui.button("まとめて設定する操作を選ぶ").clicked() {
        state.operation_view.screen = None;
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
            for s in extras {
                screen_row(ui, state, s, &input);
            }
        });
    }
    let screen = state.operation_view.screen.unwrap_or(Screen::Image);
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
    ui.strong(if state.operation_view.screen.is_some() {
        format!("{}で使う操作を選ぶ", screen.label())
    } else {
        "まとめて設定する操作を選ぶ".into()
    });
    if let Some(value) = candidates::draw(ui, state, screen, &input, Some(&current.action), inherit)
    {
        if let Some(screen) = state.operation_view.screen {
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
    ui.separator();
    if ui
        .button(format!("{}を全部の画面で既定に戻す", input.label()))
        .clicked()
    {
        model::reset_input(
            &mut state.settings.ring_shortcuts,
            &input,
            state.assignment_screens,
        );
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
                state.operation_view.screen = Some(screen);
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
    let response = ui.selectable_label(
        state.operation_view.screen == Some(screen),
        format!("{} / {}", screen.label(), text),
    );
    access(
        &response,
        format!("{}の{}の設定", screen.label(), input.label()),
    );
    if response.clicked() {
        state.operation_view.screen = Some(screen);
    }
}
pub fn gesture_profile(ui: &mut egui::Ui, state: &mut PreferencesState, context: RightDragContext) {
    ui.strong(context.label());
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
                    context.label(),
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
        crate::ime_focus::add_singleline(ui, &mut state.command_key_filter, None, |e| {
            e.desired_width(180.0).hint_text("例: Ctrl+A")
        });
        if ui.button("押して選ぶ").clicked() {
            state.command_capture_slot = Some(0);
        }
    });
    if state.command_capture_slot.is_some() {
        if let Some(result) =
            controls::poll_command_chord_capture(ui.ctx(), KeyAction::GlobalOpenFolder, blocked)
        {
            if let Ok(label) = result {
                state.command_key_filter = label;
            }
            state.command_capture_slot = None;
        }
    }
    let cache = state.command_keymap();
    ui.collapsing("キーボードの図から選ぶ", |ui| {
        controls::keyboard_chord_picker(ui, state, &cache)
    });
    if let Some(OperationAssignmentEditor {
        target: OperationAssignmentTarget::Chord(c),
        ..
    }) = state.operation_assignment_editor.clone()
    {
        state.command_key_filter = c.display_name();
        state.operation_assignment_editor = None;
    }
    let Ok(Some(chord)) = crate::keymap::parse_chord_for_action(
        KeyAction::GlobalOpenFolder,
        &state.command_key_filter,
    ) else {
        return;
    };
    ui.strong("このキーに入っている操作 (すべて)");
    for action in controls::actions_for_chord(&cache.keymap, chord, None) {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} / {}",
                action.context().description(),
                crate::keymap::compact_key_action_label(action)
            ));
            let r = ui.button("×");
            access(
                &r,
                format!(
                    "{}のキーを外す",
                    crate::keymap::compact_key_action_label(action)
                ),
            );
            if r.clicked() {
                let chords = cache
                    .keymap
                    .effective_chords(action)
                    .into_iter()
                    .filter(|c| *c != chord)
                    .collect();
                state.settings.keymap.set_override_chords(action, chords);
            }
        });
    }
    ui.strong("キーに追加する操作");
    if let Some(action) = candidates::draw_keys(ui, state) {
        let mut chords = cache.keymap.effective_chords(action);
        if !chords.contains(&chord) && chords.len() < 3 {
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
    if ui.button("このキーをすべての場所で既定に戻す").clicked() {
        let defaults = crate::keymap::Keymap::from_settings(&Default::default());
        for &action in KeyAction::all() {
            let mut chords: Vec<_> = cache
                .keymap
                .effective_chords(action)
                .into_iter()
                .filter(|c| *c != chord)
                .collect();
            if defaults.effective_chords(action).contains(&chord) {
                chords.push(chord);
            }
            if chords != cache.keymap.effective_chords(action) {
                state.settings.keymap.set_override_chords(action, chords);
            }
        }
    }
}
