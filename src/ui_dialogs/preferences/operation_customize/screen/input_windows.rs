use super::*;
pub(super) const DELETE_HELP: &str =
    "1 つの画面だけやめる時は、その画面の「変更…」で「なし」を選びます";
pub(super) fn gesture(s: &Settings, state: &State, purpose: GestureUse) -> GestureDraw {
    GestureDraw {
        purpose,
        add: add(
            s,
            state,
            &Target::Key(KeyAction::GridMinimizeWindow),
            route::AssignmentInput::Gesture,
        ),
        points: Vec::new(),
        pattern: Vec::new(),
        replace: false,
    }
}
pub(super) fn gesture_request(g: &GestureDraw) -> Option<change::Request> {
    match &g.purpose {
        GestureUse::Assign => request(&g.add),
        GestureUse::New => None,
        GestureUse::Redraw(from) => Some(change::Request::Redraw {
            from: from.clone(),
            to: g.pattern.clone(),
        }),
    }
}
pub(super) fn gesture_reason(s: &Settings, g: &GestureDraw) -> Option<String> {
    if g.pattern.is_empty() {
        return Some("ジェスチャを描いてください".into());
    }
    if g.pattern.len() > MOUSE_GESTURE_MAX_STROKES {
        return Some("8 動作までです。もう一度描いてください。".into());
    }
    match &g.purpose {
        GestureUse::Assign => None,
        GestureUse::New => change::gesture_patterns(&s.ring_shortcuts, OPEN)
            .contains(&g.pattern)
            .then(|| "この形はもう登録されています。左の一覧から選べます".into()),
        GestureUse::Redraw(_) => {
            match change::calculate(&s.ring_shortcuts, &gesture_request(g).unwrap(), OPEN) {
                Ok(d) if !d.saved.is_empty() => None,
                Ok(_) => Some("変わりません (今の設定と同じです)".into()),
                Err(change::ChangeError::Occupied(places)) => {
                    let mut used = String::new();
                    let mut none = Vec::new();
                    for &destination in &places {
                        let label = match destination {
                            change::Destination::Screen(s) => s.label(),
                            change::Destination::EditCommon => "編集画面で共通",
                        };
                        if change::saved_value(
                            &s.ring_shortcuts,
                            destination,
                            &change::Input::Gesture(g.pattern.clone()),
                        ) == change::SavedValue::None
                        {
                            none.push(format!("「{label}」に「なし」で登録されています"));
                        } else {
                            used.push_str(&format!("「{label}」"));
                        }
                    }
                    let mut message = format!("{} は", format_mouse_gesture_pattern(&g.pattern));
                    if !used.is_empty() {
                        message.push_str(&format!("{used}でもう使っています。"));
                    }
                    if !none.is_empty() {
                        message.push_str(&none.join("、"));
                        message.push('。');
                    }
                    message.push_str("別の形を描いてください");
                    Some(message)
                }
                Err(_) => Some("使えない形です".into()),
            }
        }
    }
}
pub(super) fn finish_gesture(s: &mut Settings, state: &mut State, g: &GestureDraw) {
    if let Some(request) = gesture_request(g) {
        apply(s, state, &request)
    }
    state.input = model::Input::Gesture(g.pattern.clone());
    state.reveal = Some(Reveal::Input(state.input.clone()));
}
pub(super) fn right_drag(ui: &mut egui::Ui, values: &mut [(RightDragContext, RightDragMode)]) {
    right_drag_table(ui, values, None);
}
pub(super) fn right_drag_table(
    ui: &mut egui::Ui,
    values: &mut [(RightDragContext, RightDragMode)],
    mut settings: Option<&mut RingShortcutSettings>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("全部の画面を");
        for mode in [
            RightDragMode::Disabled,
            RightDragMode::MouseGesture,
            RightDragMode::RingShortcut,
        ] {
            if ui
                .button(format!("{}にする", input::mode_name(&mode)))
                .clicked()
            {
                for (c, v) in values.iter_mut() {
                    if *c != RightDragContext::EditMode || mode != RightDragMode::RingShortcut {
                        *v = mode.clone()
                    }
                }
            }
        }
    });
    ui.weak("編集画面はリングを使えないので変わりません");
    let sizes = [
        RightDragMode::Disabled,
        RightDragMode::MouseGesture,
        RightDragMode::RingShortcut,
    ]
    .map(|mode| button_size(ui, input::mode_name(&mode)));
    let mode_width =
        sizes.iter().map(|size| size.x).sum::<f32>() + 2.0 * ui.spacing().item_spacing.x;
    let mode_height = sizes.iter().map(|size| size.y).fold(0.0, f32::max);
    ui.horizontal(|ui| {
        wrapped_label(ui, 130.0, "画面");
        wrapped_label(ui, mode_width, "右ドラッグ");
        if settings.is_some() {
            ui.label("短い右クリック");
        }
    });
    ui.separator();
    for (context, value) in values.iter_mut() {
        ui.horizontal_wrapped(|ui| {
            wrapped_label(ui, 130.0, input::context_name(*context));
            let (_, rect) = ui.allocate_space(egui::vec2(mode_width, mode_height));
            let mut buttons = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            for (index, mode) in [
                RightDragMode::Disabled,
                RightDragMode::MouseGesture,
                RightDragMode::RingShortcut,
            ]
            .into_iter()
            .enumerate()
            {
                let enabled =
                    *context != RightDragContext::EditMode || mode != RightDragMode::RingShortcut;
                let response = buttons.add_enabled(
                    enabled,
                    egui::Button::new(input::mode_name(&mode))
                        .min_size(sizes[index])
                        .selected(*value == mode),
                );
                super::super::access(
                    &response,
                    format!(
                        "{} / 右ドラッグ: {}",
                        input::context_name(*context),
                        input::mode_name(&mode)
                    ),
                );
                response
                    .clone()
                    .on_disabled_hover_text("編集画面では使えません");
                if response.clicked() {
                    *value = mode;
                }
            }
            if let Some(s) = settings.as_deref_mut() {
                match context {
                    RightDragContext::ImageFullscreen | RightDragContext::VideoFullscreen => {
                        controls::viewer_short_right_click_combo(ui, s, *context)
                    }
                    RightDragContext::Grid => {
                        ui.label("右クリックメニュー (固定)");
                    }
                    RightDragContext::EditMode => {
                        ui.label(if *value == RightDragMode::Disabled {
                            "消しゴム・隠蔽加工の確定"
                        } else {
                            "使いません"
                        });
                    }
                }
            }
        });
    }
    ui.weak("編集画面でジェスチャに使うと、消しゴム・隠蔽加工では右クリックで確定できません");
    if settings.is_some() {
        ui.weak("画像と動画・音声で、右ドラッグを未使用、短い右クリックを「何もしない」にしても、長押しのメニューは使えます");
    }
}
pub(super) fn change_rows(s: &Settings, request: &change::Request) -> Vec<(String, String)> {
    let Ok(diff) = change::calculate(&s.ring_shortcuts, request, OPEN) else {
        return vec![];
    };
    let deleting = matches!(request, change::Request::DeleteGesture(_));
    let mut rows = vec![(
        "画面".into(),
        if deleting {
            "できなくなる操作"
        } else {
            "今 → 既定"
        }
        .into(),
    )];
    for c in &diff.saved {
        let screen = match c.destination {
            change::Destination::Screen(s) => s,
            change::Destination::EditCommon => Screen::Erase,
        };
        let name = match c.destination {
            change::Destination::Screen(s) => s.label(),
            change::Destination::EditCommon => "編集画面で共通",
        };
        let val = |v: &change::SavedValue| match v {
            change::SavedValue::Action(a) => row_owner::label(a, screen),
            change::SavedValue::None => "なし".into(),
            change::SavedValue::Absent => "独自の設定なし".into(),
        };
        rows.push((
            name.into(),
            if deleting {
                val(&c.before)
            } else {
                format!("{} → {}", val(&c.before), val(&c.after))
            },
        ));
    }
    for c in &diff.screens {
        if c.inherited {
            rows.push((
                c.screen.label().into(),
                if deleting {
                    row_owner::label(&c.before.action, c.screen)
                } else {
                    "引き継いで同じに変わります".into()
                },
            ));
        }
    }
    rows
}
pub(super) fn finish_change(s: &mut Settings, state: &mut State, request: &change::Request) {
    let before = state.cache.as_ref().unwrap().patterns.clone();
    let index = if let model::Input::Gesture(p) = &state.input {
        before.iter().position(|v| v == p).unwrap_or(0)
    } else {
        0
    };
    apply(s, state, request);
    if matches!(request, change::Request::DeleteGesture(_)) {
        let patterns = change::gesture_patterns(&s.ring_shortcuts, OPEN);
        if let model::Input::Gesture(p) = &state.input {
            if !patterns.contains(p) {
                if let Some(p) = patterns.get(index.min(patterns.len().saturating_sub(1))) {
                    state.input = model::Input::Gesture(p.clone());
                }
            }
        }
        state.reveal = Some(Reveal::Input(state.input.clone()));
    }
}
