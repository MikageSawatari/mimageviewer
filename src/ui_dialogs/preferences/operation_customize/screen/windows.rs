use super::*;
#[derive(Clone, Copy)]
pub(super) enum Command {
    None,
    Cancel,
    Accept,
    TextInput,
    Popup,
    PaintOnly,
}
pub(super) fn keyboard(ctx: &egui::Context, small: &mut SmallWindow) -> Command {
    // A discard pass paints the same input again. Its new child must not become
    // the owner of the press that opened it during pass zero.
    if ctx.current_pass_index() != 0 {
        return Command::PaintOnly;
    }
    if crate::ime_focus::ime_input_active(ctx) {
        return Command::TextInput;
    }
    if egui::Popup::is_any_open(ctx) {
        return Command::Popup;
    }
    for key in [egui::Key::Enter, egui::Key::Escape] {
        if ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e,egui::Event::Key{key:k,pressed:true,repeat:true,..} if *k==key))
        }) {
            crate::app::App::consume_dialog_key(ctx, key);
            return Command::None;
        }
    }
    if matches!(small, SmallWindow::None) {
        return Command::None;
    }
    let escape = ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        })
    });
    if escape {
        if !crate::keyboard_input::app_escape_allowed(ctx) {
            return Command::Popup;
        }
        crate::app::App::consume_dialog_key(ctx, egui::Key::Escape);
        return Command::Cancel;
    }
    let (enter_modifiers, earlier_key) = ctx.input(|i| {
        let mut earlier = false;
        for event in &i.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat: false,
                modifiers,
                ..
            } = event
            {
                if *key == egui::Key::Enter {
                    return (Some(*modifiers), earlier);
                }
                earlier = true;
            }
        }
        (None, earlier)
    });
    let enter = enter_modifiers.is_some();
    let modified_enter = enter_modifiers.is_some_and(|m| m.ctrl || m.shift || m.alt);
    let capture = matches!(small,SmallWindow::KeyPick(k) if k.mode==EntryMode::Capture && (k.key_text().is_empty() || !enter || modified_enter || earlier_key));
    if capture {
        if let SmallWindow::KeyPick(k) = small {
            let event_modifiers = ctx.input(|i| {
                i.events
                    .iter()
                    .find_map(|event| match event {
                        egui::Event::Key {
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } => Some([modifiers.ctrl, modifiers.shift, modifiers.alt]),
                        _ => None,
                    })
                    .unwrap_or([i.modifiers.ctrl, i.modifiers.shift, i.modifiers.alt])
            });
            if let Some(value) = controls::poll_command_chord_capture(ctx, k.action, false) {
                k.modifiers = match &value {
                    controls::CommandChordCapture::Captured(text) => {
                        crate::keymap::parse_operation_chord(text)
                            .ok()
                            .and_then(|c| c.key_modifiers())
                            .map(|(c, s, a)| [c, s, a])
                            .unwrap_or(event_modifiers)
                    }
                    _ => event_modifiers,
                };
                match value {
                    controls::CommandChordCapture::Captured(t) => k.select(t),
                    controls::CommandChordCapture::Cancelled => return Command::Cancel,
                    controls::CommandChordCapture::Rejected(t) => k.reject(t),
                }
                return Command::None;
            }
            if k.purpose == KeyPurpose::Inspect {
                if capture_modifier(ctx, k) {
                    return Command::None;
                }
                let mods = ctx.input(|i| [i.modifiers.ctrl, i.modifiers.shift, i.modifiers.alt]);
                if mods != k.modifiers && mods.iter().any(|v| *v) {
                    k.modifiers = mods;
                    k.select(
                        ["Ctrl", "Shift", "Alt"]
                            .into_iter()
                            .zip(mods)
                            .filter_map(|(s, on)| on.then_some(s))
                            .collect::<Vec<_>>()
                            .join("+"),
                    );
                    return Command::None;
                }
            }
            if k.action.binding_policy() == crate::keymap::BindingPolicy::SingleModifier {
                if capture_modifier(ctx, k) {
                    return Command::None;
                }
                let modifiers =
                    ctx.input(|i| [i.modifiers.ctrl, i.modifiers.shift, i.modifiers.alt]);
                if modifiers != k.modifiers {
                    k.modifiers = modifiers;
                    let names = ["Ctrl", "Shift", "Alt"];
                    let text = names
                        .into_iter()
                        .zip(modifiers)
                        .filter_map(|(name, on)| on.then_some(name))
                        .collect::<Vec<_>>()
                        .join("+");
                    if !text.is_empty() {
                        k.select(text);
                        return Command::None;
                    }
                }
            }
        }
        return Command::None;
    }
    if enter {
        crate::app::App::consume_dialog_key(ctx, egui::Key::Enter);
        if !matches!(small, SmallWindow::Confirm(_)) {
            return Command::Accept;
        }
    }
    Command::None
}
pub(super) fn show(
    ctx: &egui::Context,
    s: &mut Settings,
    state: &mut State,
    command: Command,
) -> Option<Outcome> {
    if matches!(state.small, SmallWindow::None) {
        return None;
    }
    if matches!(command, Command::Cancel) {
        state.small = SmallWindow::None;
        return None;
    }
    let key_owners = state.cache.as_ref().unwrap().key_owners.clone();
    let mut small = std::mem::replace(&mut state.small, SmallWindow::None);
    let mut outcome = None;
    let mut close = false;
    let (width, height, result_height): (f32, f32, f32) = match &small {
        SmallWindow::KeyPick(_) => (1000.0, 480.0, 140.0),
        SmallWindow::InputAdd(a) => (
            640.0,
            if a.kind == route::AssignmentInput::Ring {
                550.0
            } else if a.available.iter().any(|s| s.is_edit()) {
                450.0
            } else {
                370.0
            },
            80.0,
        ),
        SmallWindow::GestureDraw(g) if matches!(g.purpose, GestureUse::New) => (600.0, 350.0, 80.0),
        SmallWindow::GestureDraw(g) if matches!(g.purpose, GestureUse::Redraw(_)) => {
            (600.0, 400.0, 120.0)
        }
        SmallWindow::GestureDraw(_) => (600.0, 470.0, 150.0),
        SmallWindow::Confirm(Confirm::Reset(_)) => (720.0, 0.0, 0.0),
        SmallWindow::Confirm(Confirm::Discard) => (560.0, 0.0, 20.0),
        SmallWindow::Confirm(Confirm::Remove(_)) => (560.0, 0.0, 0.0),
        SmallWindow::ActionPick(d) => (
            880.0,
            760.0,
            if matches!(
                d.usage,
                action_pick::Use::Assignment(model::CandidateTarget::Grouped, _)
            ) {
                80.0
            } else {
                60.0
            },
        ),
        SmallWindow::RightDrag(_) => (720.0, 325.0, 25.0),
        SmallWindow::Confirm(Confirm::Change { .. }) => (560.0, 0.0, 0.0),
        SmallWindow::None => unreachable!("handled before drawing the modal"),
    };
    // Kind widths include the frame. Leave 12 points outside its border.
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(18.0);
    let margin = frame.total_margin().sum();
    let content_width = (width - margin.x)
        .min(ctx.content_rect().width() - 24.0 - margin.x)
        .floor();
    egui::Modal::new(egui::Id::unique("operation_screen_small"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.spacing_mut().scroll = super::super::operation_scroll_style();
            let top = ui.cursor().min;
            let action_height = ui
                .spacing()
                .interact_size
                .y
                .max(
                    ui.text_style_height(&egui::TextStyle::Button)
                        + 2.0 * ui.spacing().button_padding.y,
                )
                .ceil();
            let title = title(&small, s);
            let heading_height = ui
                .painter()
                .layout(
                    title.clone(),
                    egui::TextStyle::Heading.resolve(ui.style()),
                    ui.visuals().text_color(),
                    content_width.floor(),
                )
                .size()
                .y
                .ceil();
            let removal = if let SmallWindow::Confirm(Confirm::Remove(request)) = &small {
                removal_rows(s, request)
            } else if let SmallWindow::Confirm(Confirm::Change { request, .. }) = &small {
                input_windows::change_rows(s, request)
            } else if let SmallWindow::Confirm(Confirm::Reset(d)) = &small {
                d.rows.clone()
            } else {
                Vec::new()
            };
            let result_height = if removal.is_empty() {
                result_height
            } else {
                let width = (content_width - ui.spacing().scroll.allocated_width()).floor();
                removal_height(ui, &removal, width)
                    + if matches!(
                        &small,
                        SmallWindow::Confirm(Confirm::Change {
                            request: change::Request::DeleteGesture(_),
                            ..
                        })
                    ) {
                        ui.painter()
                            .layout(
                                input_windows::DELETE_HELP.into(),
                                egui::TextStyle::Body.resolve(ui.style()),
                                ui.visuals().text_color(),
                                width,
                            )
                            .size()
                            .y
                            .ceil()
                            + ui.spacing().item_spacing.y
                    } else {
                        0.0
                    }
            };
            let desired_height = if matches!(small, SmallWindow::Confirm(_)) {
                heading_height + 8.0 + result_height + 12.0 + action_height
            } else {
                height
            };
            let size = egui::vec2(
                content_width,
                desired_height.min(ctx.content_rect().height() - 24.0 - margin.y),
            );
            ui.set_min_size(size);
            ui.set_max_size(size);
            let result_height = if matches!(small, SmallWindow::Confirm(_)) {
                (size.y - heading_height - 8.0 - 12.0 - action_height).max(0.0)
            } else {
                result_height
            };
            let footer = egui::Rect::from_min_size(
                egui::pos2(top.x, top.y + size.y - action_height),
                egui::vec2(size.x, action_height),
            );
            let result_rect = egui::Rect::from_min_size(
                egui::pos2(top.x, footer.top() - result_height - 12.0),
                egui::vec2(size.x, result_height),
            );
            let heading_rect = egui::Rect::from_min_size(top, egui::vec2(size.x, heading_height));
            let mut heading = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(heading_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            heading.heading(title);
            if !matches!(small, SmallWindow::Confirm(_)) {
                let body_rect = egui::Rect::from_min_max(
                    egui::pos2(top.x, heading_rect.bottom() + ui.spacing().item_spacing.y),
                    egui::pos2(top.x + size.x, result_rect.top() - 8.0),
                );
                let mut body = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body_rect)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                if let SmallWindow::ActionPick(d) = &mut small {
                    action_pick::body(&mut body, s, d, body_rect.height());
                } else {
                    scroll(
                        &mut body,
                        "operation_screen_small_body",
                        body_rect.height(),
                        |ui| match &mut small {
                            SmallWindow::KeyPick(k) => key_pick::body(ui, &key_owners, k),
                            SmallWindow::InputAdd(a) => input_add::body(ui, s, a),
                            SmallWindow::GestureDraw(g) => {
                                gesture::body(ui, s, g, body_rect.height())
                            }
                            SmallWindow::ActionPick(d) => {
                                action_pick::body(ui, s, d, body_rect.height())
                            }
                            SmallWindow::RightDrag(values) => input_windows::right_drag(ui, values),
                            SmallWindow::Confirm(_) => {}
                            SmallWindow::None => {}
                        },
                    );
                }
            }
            let mut result_ui = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(result_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );

            scroll(
                &mut result_ui,
                "operation_screen_small_result",
                result_rect.height(),
                |ui| match &mut small {
                    SmallWindow::KeyPick(k) if k.purpose == KeyPurpose::Inspect => {
                        key_pick::inspect_result(ui, &key_owners, k);
                    }
                    SmallWindow::KeyPick(k) => {
                        key_pick::result(ui, s, k);
                    }
                    SmallWindow::InputAdd(a) => {
                        if let Some(message) = input_add_prompt(a) {
                            ui.label(message);
                        } else {
                            let _ = show_diff_inner(ui, s, request(a), false, false);
                        }
                    }
                    SmallWindow::GestureDraw(g) => {
                        if !matches!(g.purpose, GestureUse::Redraw(_)) {
                            gesture::result(ui, s, g);
                        }
                        if matches!(g.purpose, GestureUse::Assign) {
                            let _ = show_diff_inner(ui, s, request(&g.add), false, false);
                        } else if let Some(message) = input_windows::gesture_reason(s, g) {
                            ui.label(message);
                        } else if let Some(request) = input_windows::gesture_request(g) {
                            let _ = show_diff(ui, s, Some(request));
                        } else {
                            ui.label("この形を選ぶと、操作を選んで登録できます");
                        }
                        if matches!(g.purpose, GestureUse::Redraw(_)) {
                            gesture::result(ui, s, g);
                        }
                    }
                    SmallWindow::ActionPick(d) => action_pick::result(ui, s, d),
                    SmallWindow::RightDrag(values) => {
                        ui.label(
                            if values
                                .iter()
                                .any(|(c, v)| s.ring_shortcuts.right_drag_mode(*c) != *v)
                            {
                                "変更は決めるまで保存されません"
                            } else {
                                "変わりません (今の設定と同じです)"
                            },
                        );
                    }
                    SmallWindow::Confirm(Confirm::Change { request, .. }) => {
                        removal_table(ui, &removal);
                        if matches!(request, change::Request::DeleteGesture(_)) {
                            ui.label(input_windows::DELETE_HELP);
                        }
                    }
                    SmallWindow::Confirm(Confirm::Reset(_)) => {
                        removal_table(ui, &removal);
                    }
                    SmallWindow::Confirm(Confirm::Discard) => {
                        ui.label("保存していない変更を捨てます。");
                    }
                    SmallWindow::Confirm(Confirm::Remove(_)) => {
                        removal_table(ui, &removal);
                    }
                    _ => {}
                },
            );
            let eligible = can_accept(&small, s);
            let mut buttons = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(footer)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            let accept_button = buttons
                .add_enabled(eligible, egui::Button::new(accept_label(&small)))
                .on_disabled_hover_text(match &small {
                    SmallWindow::ActionPick(d) => action_pick::reason(s, d).unwrap_or_default(),
                    SmallWindow::GestureDraw(g) if !matches!(g.purpose, GestureUse::Assign) => {
                        input_windows::gesture_reason(s, g).unwrap_or_default()
                    }
                    _ => disabled_reason(s, &small),
                });
            let accept = activated(&accept_button, command)
                || eligible && matches!(command, Command::Accept);
            let cancel = activated(&buttons.button("やめる"), command);

            if cancel {
                close = true;
            } else if accept {
                match &small {
                    SmallWindow::KeyPick(k) if k.purpose == KeyPurpose::Inspect => {
                        state.inspected = crate::keymap::parse_operation_chord(k.key_text()).ok();
                        close = true;
                    }
                    SmallWindow::ActionPick(d) => {
                        action_pick::accept(s, state, d);
                        close = true;
                    }
                    SmallWindow::RightDrag(values) => {
                        for (c, v) in values {
                            s.ring_shortcuts.set_right_drag_mode(*c, v.clone());
                        }
                        state.changed();
                        close = true;
                    }
                    SmallWindow::Confirm(Confirm::Change { request, .. }) => {
                        input_windows::finish_change(s, state, request);
                        close = true;
                    }
                    SmallWindow::GestureDraw(g) if !matches!(g.purpose, GestureUse::Assign) => {
                        input_windows::finish_gesture(s, state, g);
                        close = true;
                    }
                    SmallWindow::KeyPick(k) => {
                        if let Ok(value) =
                            change::add_key(&s.keymap, k.action, k.key_text(), k.remove_peers)
                        {
                            s.keymap = value;
                            state.changed();
                            close = true;
                        }
                    }
                    SmallWindow::InputAdd(a) => {
                        if let Some(r) = request(a) {
                            apply(s, state, &r);
                            close = true;
                        }
                    }
                    SmallWindow::GestureDraw(g) => {
                        if let Some(r) = request(&g.add) {
                            apply(s, state, &r);
                            close = true;
                        }
                    }
                    SmallWindow::Confirm(Confirm::Reset(d)) => {
                        settings_page::commit(s, state, d);
                        close = true;
                    }
                    SmallWindow::Confirm(Confirm::Discard) => {
                        outcome = Some(Outcome::Discard);
                        close = true;
                    }
                    SmallWindow::Confirm(Confirm::Remove(r)) => {
                        apply(s, state, r);
                        close = true;
                    }
                    _ => {}
                }
            }
            ui.allocate_rect(egui::Rect::from_min_size(top, size), egui::Sense::hover());
        });
    if !close {
        state.small = small;
    }
    outcome
}
pub(super) fn show_diff(ui: &mut egui::Ui, s: &Settings, request: Option<change::Request>) -> bool {
    show_diff_inner(ui, s, request, true, false)
}
pub(super) fn action_diff(
    ui: &mut egui::Ui,
    s: &Settings,
    request: Option<change::Request>,
) -> bool {
    show_diff_inner(ui, s, request, true, true)
}
fn show_diff_inner(
    ui: &mut egui::Ui,
    s: &Settings,
    request: Option<change::Request>,
    inherited: bool,
    notes: bool,
) -> bool {
    let Some(request) = request else {
        ui.label("使う画面と入力を選んでください");
        return false;
    };
    if matches!(&request,change::Request::Assign(a) if a.is_empty()) {
        ui.label("使う画面を選んでください");
        return false;
    }
    match change::calculate(&s.ring_shortcuts, &request, OPEN) {
        Ok(diff) => {
            if let change::Request::Assign(assignments) = &request {
                for a in assignments {
                    if !diff
                        .saved
                        .iter()
                        .any(|c| c.destination == a.destination && c.input == a.input)
                    {
                        let name = match a.destination {
                            change::Destination::Screen(screen) => screen.label(),
                            change::Destination::EditCommon => "編集画面で共通",
                        };
                        ui.label(format!("{name}: 変わりません (今の設定と同じです)"));
                    }
                }
            }
            if let change::Request::Redraw { from, to } = &request {
                ui.label(format!(
                    "{} を → {} に変えます",
                    format_mouse_gesture_pattern(from),
                    format_mouse_gesture_pattern(to)
                ));
                for c in diff
                    .saved
                    .iter()
                    .filter(|c| c.input == change::Input::Gesture(to.clone()))
                {
                    let name = match c.destination {
                        change::Destination::Screen(screen) => {
                            assignment::screens(&assignment::Row {
                                input: model::Input::Gesture(from.clone()),
                                screens: Screen::all()
                                    .filter(|&s2| {
                                        let resolved = model::resolved(
                                            &s.ring_shortcuts,
                                            s2,
                                            &model::Input::Gesture(from.clone()),
                                            OPEN,
                                        );
                                        let source =
                                            if resolved.source == route::AssignmentSource::Image {
                                                Screen::Image
                                            } else {
                                                s2
                                            };
                                        source == screen
                                            && super::super::catalog::visible_assignment(
                                                &resolved,
                                                s2,
                                                &model::Input::Gesture(from.clone()),
                                                OPEN,
                                            )
                                    })
                                    .collect(),
                                destinations: vec![c.destination],
                            })
                        }
                        change::Destination::EditCommon => "編集画面で共通".into(),
                    };
                    ui.label(format!(
                        "{name}: {}",
                        value(&diff.settings, &c.input, &c.after, c.destination)
                    ));
                }
                return !diff.saved.is_empty();
            }
            for c in &diff.saved {
                let name = match c.destination {
                    change::Destination::Screen(Screen::Image) if !inherited => {
                        let linked = assignment::linked_page(
                            s,
                            Some(&c.input),
                            &model::resolved(
                                &diff.settings,
                                Screen::Image,
                                &input::as_model(&c.input),
                                OPEN,
                            )
                            .action,
                            c.input.kind(),
                        );
                        let page_write = matches!(&request,change::Request::Assign(a) if a.iter().any(|a|a.destination==change::Destination::Screen(Screen::PageOverview)));
                        linked.image(!page_write)
                    }
                    change::Destination::Screen(s) => s.label(),
                    change::Destination::EditCommon => "編集画面で共通",
                };
                let note = if notes {
                    match c.destination {
                        change::Destination::Screen(screen) => assignment::reason_for(
                            &diff.settings,
                            s.gamepad_enabled,
                            screen,
                            &input::as_model(&c.input),
                            ui.available_width() >= 730.0,
                        ),
                        change::Destination::EditCommon => assignment::mode_reason(
                            &s.ring_shortcuts.right_drag_mode(RightDragContext::EditMode),
                            c.input.kind(),
                            s.gamepad_enabled,
                            ui.available_width() >= 730.0,
                        ),
                    }
                } else {
                    None
                };
                ui.label(format!(
                    "{}: {} → {}{}",
                    name,
                    value(&s.ring_shortcuts, &c.input, &c.before, c.destination),
                    value(&diff.settings, &c.input, &c.after, c.destination),
                    note.map_or_else(String::new, |text| format!(" {text}")),
                ));
            }
            for c in &diff.screens {
                if inherited && c.inherited {
                    let note = if notes {
                        assignment::reason_for(
                            &diff.settings,
                            s.gamepad_enabled,
                            c.screen,
                            &input::as_model(&c.input),
                            ui.available_width() >= 730.0,
                        )
                    } else {
                        None
                    };
                    ui.label(format!(
                        "{}も同じに変わります{}",
                        c.screen.label(),
                        note.map_or_else(String::new, |text| format!(" {text}"))
                    ));
                }
            }
            !diff.saved.is_empty()
        }
        Err(_) => {
            ui.label("この画面では使えません");
            false
        }
    }
}
fn value(
    settings: &RingShortcutSettings,
    input: &change::Input,
    v: &change::SavedValue,
    d: change::Destination,
) -> String {
    let screen = match d {
        change::Destination::Screen(s) => s,
        change::Destination::EditCommon => Screen::Erase,
    };
    match v {
        change::SavedValue::Absent => {
            if d != change::Destination::EditCommon && screen.is_added() {
                let input = match input {
                    change::Input::Button(b) => model::Input::Button(*b),
                    change::Input::Ring(d) => model::Input::Ring(*d),
                    change::Input::Gesture(p) => model::Input::Gesture(p.clone()),
                };
                let old = model::resolved(settings, screen, &input, OPEN);
                return row_owner::inherited_label(&old, screen);
            }
            "なし".into()
        }
        change::SavedValue::None => "なし".into(),
        change::SavedValue::Action(a) => {
            let name = row_owner::label(a, screen);
            let route = route::assigned_route(a, screen, input.kind(), OPEN);
            if let Ok(execution) = route.execution {
                if execution.condition != route::Condition::Always {
                    return format!("{name} ({})", execution.condition.inline_message());
                }
            }
            name
        }
    }
}

pub(super) fn can_accept(small: &SmallWindow, s: &Settings) -> bool {
    match small {
        SmallWindow::None => false,
        SmallWindow::Confirm(Confirm::Reset(d)) => d.changed,
        SmallWindow::Confirm(Confirm::Discard) => true,
        SmallWindow::KeyPick(k) if k.purpose == KeyPurpose::Inspect => {
            crate::keymap::parse_operation_chord(k.key_text()).is_ok()
        }
        SmallWindow::ActionPick(d) => action_pick::reason(s, d).is_none(),
        SmallWindow::RightDrag(values) => values
            .iter()
            .any(|(c, v)| s.ring_shortcuts.right_drag_mode(*c) != *v),
        SmallWindow::Confirm(Confirm::Change { request, .. }) => {
            change::calculate(&s.ring_shortcuts, request, OPEN).is_ok_and(|d| !d.saved.is_empty())
        }
        SmallWindow::GestureDraw(g) if !matches!(g.purpose, GestureUse::Assign) => {
            input_windows::gesture_reason(s, g).is_none()
        }
        SmallWindow::KeyPick(k) => {
            !matches!(k.value, KeyValue::Rejected(_))
                && !k
                    .preview
                    .as_ref()
                    .is_some_and(|p| p.owners.contains(&k.action))
                && k.preview.as_ref().is_some_and(|p| {
                    (if k.remove_peers { &p.remove } else { &p.keep })
                        .as_ref()
                        .is_ok_and(|keys| *keys != s.keymap)
                })
        }
        SmallWindow::InputAdd(a) => request(a)
            .and_then(|r| change::calculate(&s.ring_shortcuts, &r, OPEN).ok())
            .is_some_and(|c| !c.saved.is_empty()),
        SmallWindow::GestureDraw(g) => {
            !g.pattern.is_empty()
                && g.pattern.len() <= MOUSE_GESTURE_MAX_STROKES
                && (!gesture::occupied(s, g) || g.replace)
                && request(&g.add)
                    .and_then(|r| change::calculate(&s.ring_shortcuts, &r, OPEN).ok())
                    .is_some_and(|c| !c.saved.is_empty())
        }
        SmallWindow::Confirm(Confirm::Remove(r)) => {
            change::calculate(&s.ring_shortcuts, r, OPEN).is_ok_and(|c| !c.saved.is_empty())
        }
    }
}

fn title(small: &SmallWindow, settings: &Settings) -> String {
    match small {
        SmallWindow::KeyPick(k) => {
            if k.purpose == KeyPurpose::Inspect {
                "キーを選ぶ".into()
            } else {
                format!("「{}」にキーを追加", row_owner::key_label(k.action))
            }
        }
        SmallWindow::InputAdd(a) => format!(
            "「{}」に{}を追加",
            label(&a.target),
            if a.kind == route::AssignmentInput::Ring {
                "リングの方向"
            } else {
                "マウスのボタン"
            }
        ),
        SmallWindow::GestureDraw(g) if matches!(g.purpose, GestureUse::New) => {
            "新しい形を描く".into()
        }
        SmallWindow::GestureDraw(g) if matches!(g.purpose, GestureUse::Redraw(_)) => {
            if let GestureUse::Redraw(from) = &g.purpose {
                format!(
                    "ジェスチャ {} を描き直す",
                    format_mouse_gesture_pattern(from)
                )
            } else {
                unreachable!()
            }
        }
        SmallWindow::GestureDraw(g) => format!("「{}」のジェスチャを追加", label(&g.add.target)),
        SmallWindow::Confirm(Confirm::Reset(d)) => if d.keys_only {
            "すべてのキーを戻しますか"
        } else {
            "操作の設定をすべて戻しますか"
        }
        .into(),
        SmallWindow::Confirm(Confirm::Discard) => "変更を捨てて閉じますか".into(),
        SmallWindow::Confirm(Confirm::Remove(change::Request::Assign(a))) => format!(
            "{}の割り当てを外しますか",
            a.first().map(|a| input_name(&a.input)).unwrap_or_default()
        ),
        SmallWindow::Confirm(Confirm::Remove(_)) => "割り当てを外しますか".into(),
        SmallWindow::ActionPick(d) => match &d.usage {
            action_pick::Use::Key(c) => format!("{} に操作を追加", c.display_name()),
            action_pick::Use::Assignment(t, i) => format!(
                "{} / {} の操作を選ぶ",
                match t {
                    model::CandidateTarget::Grouped => "一覧・画像・動画",
                    model::CandidateTarget::Screen(Screen::Image) => {
                        let action = if let Some(change::Choice::Action(a)) = &d.choice {
                            a.clone()
                        } else {
                            model::resolved(
                                &settings.ring_shortcuts,
                                Screen::Image,
                                &input::as_model(i),
                                OPEN,
                            )
                            .action
                        };
                        assignment::linked_page(settings, Some(i), &action, i.kind()).image(true)
                    }
                    model::CandidateTarget::Screen(s) => s.label(),
                    model::CandidateTarget::EditCommon => "編集画面で共通",
                },
                input::as_model(i).label()
            ),
        },
        SmallWindow::RightDrag(_) => "右ドラッグの使い方".into(),
        SmallWindow::Confirm(Confirm::Change { title, .. }) => title.clone(),
        SmallWindow::None => String::new(),
    }
}
fn capture_modifier(ctx: &egui::Context, k: &mut KeyPick) -> bool {
    #[cfg(windows)]
    if crate::key_input::is_frame_active(ctx.viewport_id()) {
        let mut selected = None;
        crate::key_input::consume_key_down(ctx.viewport_id(), false, |edge| {
            use crate::keymap::ModKind;
            let kind = match edge.virtual_key {
                0x11 | 0xA2 => ModKind::Ctrl,
                0x10 | 0xA0 => ModKind::Shift,
                0x12 | 0xA4 => ModKind::Alt,
                0xA3 => ModKind::RightCtrl,
                0xA1 => ModKind::RightShift,
                0xA5 => ModKind::RightAlt,
                _ => return false,
            };
            selected = Some((kind, [edge.ctrl, edge.shift, edge.alt]));
            true
        });
        if let Some((kind, modifiers)) = selected {
            k.modifiers = modifiers;
            let text = if modifiers.into_iter().filter(|v| *v).count() > 1 {
                ["Ctrl", "Shift", "Alt"]
                    .into_iter()
                    .zip(modifiers)
                    .filter_map(|(name, on)| on.then_some(name))
                    .collect::<Vec<_>>()
                    .join("+")
            } else {
                kind.settings_name().into()
            };
            k.select(text);
            return true;
        }
    }
    let _ = (ctx, k);
    false
}

fn disabled_reason(s: &Settings, small: &SmallWindow) -> String {
    match small {
        SmallWindow::GestureDraw(g) if !matches!(g.purpose, GestureUse::Assign) => {
            "形を選んでください".into()
        }
        SmallWindow::KeyPick(k) if k.purpose == KeyPurpose::Inspect => {
            if let KeyValue::Rejected(message) = &k.value {
                return message.clone();
            }
            if k.key_text().is_empty() {
                "キーを選んでください".into()
            } else {
                crate::keymap::parse_operation_chord(k.key_text())
                    .err()
                    .map(|e| controls::key_input_error_message(&e).to_string())
                    .unwrap_or_default()
            }
        }
        SmallWindow::KeyPick(k) => {
            if let KeyValue::Rejected(message) = &k.value {
                return message.clone();
            }
            if let Some(p) = &k.preview {
                if let Err(e) = if k.remove_peers { &p.remove } else { &p.keep } {
                    return key_pick::error(e);
                }
            }
            "変わりません (今の設定と同じです)".into()
        }
        SmallWindow::InputAdd(a) if input_add_prompt(a).is_some() => {
            input_add_prompt(a).unwrap().into()
        }
        SmallWindow::GestureDraw(g) if g.add.screens.is_empty() => {
            "使う画面を選んでください".into()
        }
        SmallWindow::GestureDraw(g) if g.pattern.is_empty() => "ジェスチャを描いてください".into(),
        SmallWindow::GestureDraw(g) if g.pattern.len() > MOUSE_GESTURE_MAX_STROKES => {
            "8 動作までです。もう一度描いてください。".into()
        }
        SmallWindow::GestureDraw(g) if !g.replace && gesture::occupied(s, g) => {
            "今の操作と入れ替えるを選んでください".into()
        }
        _ => "変わりません (今の設定と同じです)".into(),
    }
}

// Keep widget keyboard activation under the same owner as the explicit Enter
// route. Pointer/accessibility handling otherwise stays with egui's buttons.
pub(super) fn activated(response: &egui::Response, command: Command) -> bool {
    match command {
        Command::Popup | Command::PaintOnly => false,
        Command::TextInput => response.clicked_by(egui::PointerButton::Primary),
        _ => response.clicked(),
    }
}

pub(super) fn accept_label(small: &SmallWindow) -> &'static str {
    match small {
        SmallWindow::KeyPick(k) if k.purpose == KeyPurpose::Inspect => "選ぶ",
        SmallWindow::ActionPick(d) if matches!(d.usage, action_pick::Use::Key(_)) => "追加",
        SmallWindow::ActionPick(_) | SmallWindow::RightDrag(_) => "変更",
        SmallWindow::GestureDraw(g) if matches!(g.purpose, GestureUse::Redraw(_)) => "変更",
        SmallWindow::Confirm(Confirm::Change {
            request: change::Request::DeleteGesture(_),
            ..
        }) => "削除",
        SmallWindow::Confirm(Confirm::Change { .. }) => "戻す",
        SmallWindow::Confirm(Confirm::Reset(_)) => "戻す",
        SmallWindow::Confirm(Confirm::Discard) => "捨てて閉じる",
        SmallWindow::Confirm(_) => "外す",
        _ => "追加",
    }
}
fn input_name(input: &change::Input) -> String {
    match input {
        change::Input::Button(b) => format!("マウスの{}", b.label()),
        change::Input::Ring(d) => format!("リング {}", d.label()),
        change::Input::Gesture(p) => format!("ジェスチャ {}", format_mouse_gesture_pattern(p)),
    }
}
fn input_add_prompt(a: &InputAdd) -> Option<&'static str> {
    if a.screens.is_empty() {
        Some("使う画面を選んでください")
    } else if a.selected.is_none() {
        Some(if a.kind == route::AssignmentInput::Ring {
            "方向を選んでください"
        } else {
            "ボタンを選んでください"
        })
    } else {
        None
    }
}
fn removal_rows(s: &Settings, r: &change::Request) -> Vec<(String, String)> {
    let mut rows = vec![("画面".into(), "できなくなる操作".into())];
    if let change::Request::Assign(assignments) = r {
        for a in assignments {
            let name = match a.destination {
                change::Destination::Screen(owner) => {
                    let m = input::as_model(&a.input);
                    let screens = Screen::all()
                        .filter(|&screen| {
                            let assigned = model::resolved(&s.ring_shortcuts, screen, &m, OPEN);
                            let source = match assigned.source {
                                route::AssignmentSource::Image => Screen::Image,
                                _ => screen,
                            };
                            source == owner
                                && super::super::catalog::visible_assignment(
                                    &assigned, screen, &m, OPEN,
                                )
                        })
                        .collect();
                    assignment::screens(&assignment::Row {
                        input: m,
                        screens,
                        destinations: vec![a.destination],
                    })
                }
                change::Destination::EditCommon => "編集画面で共通".into(),
            };
            let before = change::saved_value(&s.ring_shortcuts, a.destination, &a.input);
            rows.push((
                name.into(),
                value(&s.ring_shortcuts, &a.input, &before, a.destination),
            ));
        }
    }
    rows
}
fn removal_name_width(ui: &egui::Ui, rows: &[(String, String)], width: f32) -> f32 {
    rows.iter()
        .map(|(name, _)| {
            egui::WidgetText::from(name.as_str())
                .into_galley(
                    ui,
                    Some(egui::TextWrapMode::Extend),
                    f32::INFINITY,
                    egui::TextStyle::Body,
                )
                .size()
                .x
                .ceil()
        })
        .fold(0.0, f32::max)
        .min((width * 0.5).floor())
}
fn removal_row_height(ui: &egui::Ui, left: &str, text: &str, width: f32, name_width: f32) -> f32 {
    let right = (width - name_width - ui.spacing().item_spacing.x).floor();
    let height = |text: &str, width| {
        egui::WidgetText::from(text)
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Wrap),
                width,
                egui::TextStyle::Body,
            )
            .size()
            .y
            .ceil()
    };
    height(left, name_width).max(height(text, right))
}
fn removal_height(ui: &egui::Ui, rows: &[(String, String)], width: f32) -> f32 {
    let name_width = removal_name_width(ui, rows, width);
    rows.iter()
        .map(|(left, text)| removal_row_height(ui, left, text, width, name_width))
        .sum::<f32>()
        + ui.spacing().item_spacing.y * rows.len().saturating_sub(1) as f32
        + 2.0
}
fn removal_table(ui: &mut egui::Ui, rows: &[(String, String)]) {
    let width = ui.available_width().floor();
    let name_width = removal_name_width(ui, rows, width);
    for (i, (screen, text)) in rows.iter().enumerate() {
        let height = removal_row_height(ui, screen, text, width, name_width);
        let (_, rect) = ui.allocate_space(egui::vec2(width, height));
        // A horizontal scope assumes an interactive minimum row height. Use
        // the measured rectangle directly so measurement and painting agree.
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Min)),
        );
        wrapped_label(&mut row, name_width, screen.as_str());
        let remaining = row.available_width().floor();
        wrapped_label(&mut row, remaining, text.as_str());
        if i == 0 {
            ui.painter().hline(
                rect.x_range(),
                rect.bottom(),
                ui.visuals().widgets.noninteractive.bg_stroke,
            );
        }
    }
}
