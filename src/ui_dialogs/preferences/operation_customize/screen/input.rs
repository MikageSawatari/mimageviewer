use super::*;
const UNREGISTERED: &str =
    "操作を 1 つ選ぶと登録されます。選ばずに別の所へ移るか閉じると残りません";
pub(super) fn selected(s: &State) -> Option<change::Input> {
    match &s.input {
        model::Input::Button(b) => Some(change::Input::Button(*b)),
        model::Input::Ring(d) => Some(change::Input::Ring(*d)),
        model::Input::Gesture(p) => Some(change::Input::Gesture(p.clone())),
        _ => None,
    }
}
pub(super) fn selector(ui: &mut egui::Ui, settings: &Settings, state: &mut State) {
    let height = ui.available_height();
    scroll(ui, "input_selectors", height, |ui| {
        ui.label("マウスのボタン");
        for b in [
            MouseButtonSlot::Back,
            MouseButtonSlot::Forward,
            MouseButtonSlot::Middle,
        ] {
            select(ui, settings, state, model::Input::Button(b));
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("右ドラッグの使い方");
            if ui.button("変更…").clicked() {
                state.small = SmallWindow::RightDrag(
                    RightDragContext::all()
                        .iter()
                        .map(|&c| (c, settings.ring_shortcuts.right_drag_mode(c)))
                        .collect(),
                );
            }
        });
        let summary = mode_summary(&settings.ring_shortcuts);
        let chunks = if let Some((base, rest)) = summary.split_once(" (") {
            let mut chunks = vec![format!("{base} (")];
            chunks.extend(rest.split_inclusive('、').map(str::to_owned));
            chunks
        } else {
            vec![summary]
        };
        let weak = ui.visuals().weak_text_color();
        let _ = token_line(ui, &chunks, weak);
        ui.horizontal(|ui| {
            ui.label("ジェスチャ");
            if ui.button("追加…").clicked() {
                state.small = SmallWindow::GestureDraw(input_windows::gesture(
                    settings,
                    state,
                    GestureUse::New,
                ));
            }
        });
        let mut patterns = state.cache.as_ref().unwrap().patterns.clone();
        if let model::Input::Gesture(p) = &state.input {
            if !patterns.contains(p) {
                patterns.push(p.clone());
                patterns.sort_by(|a, b| compare_mouse_gesture_patterns(a, b));
            }
        }
        for p in patterns {
            select(ui, settings, state, model::Input::Gesture(p));
        }
        ui.separator();
        ui.label("リング / パッド X+方向");
        for &d in RingDirection::all() {
            select(ui, settings, state, model::Input::Ring(d));
        }
        ui.separator();
        select(ui, settings, state, model::Input::Keyboard);
        select(ui, settings, state, model::Input::Fixed);
    });
}
pub(super) fn summaries(
    s: &Settings,
    patterns: &[Vec<MouseGestureDirection>],
) -> std::collections::HashMap<String, String> {
    [
        MouseButtonSlot::Back,
        MouseButtonSlot::Forward,
        MouseButtonSlot::Middle,
    ]
    .into_iter()
    .map(model::Input::Button)
    .chain(RingDirection::all().iter().copied().map(model::Input::Ring))
    .chain(patterns.iter().cloned().map(model::Input::Gesture))
    .map(|input| {
        let values: Vec<_> = model::PRIMARY
            .iter()
            .map(|&screen| {
                row_owner::label(
                    &model::resolved(&s.ring_shortcuts, screen, &input, OPEN).action,
                    screen,
                )
            })
            .collect();
        let extra = Screen::all().filter(|s| s.is_added()).any(|screen| {
            change::saved_value(
                &s.ring_shortcuts,
                change::Destination::Screen(screen),
                &assignment::input(&input),
            ) != change::SavedValue::Absent
        });
        let common = values.iter().all(|v| v == "なし")
            && change::saved_value(
                &s.ring_shortcuts,
                change::Destination::EditCommon,
                &assignment::input(&input),
            ) != change::SavedValue::Absent;
        let text = if !extra && !common && values.iter().all(|v| v == &values[0]) {
            values[0].clone()
        } else {
            "画面ごと".into()
        };
        (input.label(), text)
    })
    .collect()
}
fn select(ui: &mut egui::Ui, _s: &Settings, state: &mut State, input: model::Input) {
    let label = input.label();
    let name = assignment::input_label(&input);
    let single = matches!(input, model::Input::Keyboard | model::Input::Fixed);
    let summary = if single {
        ""
    } else {
        state
            .cache
            .as_ref()
            .unwrap()
            .input_summaries
            .get(&label)
            .map_or("なし", String::as_str)
    };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = if state.input == input {
        ui.visuals().selection.stroke.color
    } else {
        ui.visuals().text_color()
    };
    let names = [
        MouseButtonSlot::Back,
        MouseButtonSlot::Forward,
        MouseButtonSlot::Middle,
    ]
    .map(|b| b.label());
    let mut name_width = names
        .iter()
        .map(|text| {
            ui.painter()
                .layout_no_wrap((*text).into(), font.clone(), color)
                .size()
                .x
                .ceil()
                + 8.0
        })
        .fold(0.0, f32::max);
    for pattern in state
        .cache
        .as_ref()
        .unwrap()
        .patterns
        .iter()
        .chain(match &state.input {
            model::Input::Gesture(p) => Some(p),
            _ => None,
        })
    {
        name_width = name_width.max(
            ui.painter()
                .layout_no_wrap(format_mouse_gesture_pattern(pattern), font.clone(), color)
                .size()
                .x
                .ceil()
                + 8.0,
        );
    }
    let width = ui.available_width().floor();
    let name_width = if single {
        width
    } else {
        name_width.min(width - 24.0)
    };
    let left = ui
        .painter()
        .layout_no_wrap(name.clone(), font.clone(), color);
    let right = ui.painter().layout(
        summary.into(),
        font,
        ui.visuals().weak_text_color(),
        (width - name_width - 8.0).max(1.0).floor(),
    );
    let height = super::super::ROW_HEIGHT
        .max(right.size().y.ceil() + 4.0)
        .max(left.size().y.ceil() + 4.0);
    let (_, rect) = ui.allocate_space(egui::vec2(width, height));
    let revealing = matches!(&state.reveal,Some(Reveal::Input(target)) if *target==input);
    if !ui.is_rect_visible(rect) && !revealing {
        return;
    }
    let response = ui.interact(
        rect,
        ui.make_persistent_id(("select_input", &label)),
        egui::Sense::click(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::Button,
            ui.is_enabled(),
            state.input == input,
            format!("入力を選ぶ: {label}"),
        )
    });
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_description(format!("{name} / {summary}"))
    });
    if state.input == input {
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().selection.bg_fill);
    } else if response.hovered() {
        ui.painter()
            .rect_filled(rect, 0.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let text_color = if state.input == input {
        ui.visuals().selection.stroke.color
    } else {
        color
    };
    ui.painter().galley(
        egui::pos2(rect.left() + 4.0, rect.center().y - left.size().y * 0.5),
        left,
        text_color,
    );
    if !single {
        ui.painter().galley(
            egui::pos2(
                rect.left() + name_width + 4.0,
                rect.center().y - right.size().y * 0.5,
            ),
            right,
            ui.visuals().weak_text_color(),
        );
    }
    if matches!(&state.reveal, Some(Reveal::Input(target)) if *target == input) {
        response.scroll_to_me(Some(egui::Align::Center));
        state.reveal = None;
    }
    if response.clicked() {
        state.input = input;
    }
}
pub(super) fn detail(ui: &mut egui::Ui, s: &mut Settings, state: &mut State) {
    let height = ui.available_height();
    scroll(ui, "input_detail", height, |ui| {
        if state.input == model::Input::Keyboard {
            keyboard(ui, s, state);
            return;
        }
        if state.input == model::Input::Fixed {
            ui.heading("ゲームパッドの固定ボタン");
            ui.label("固定のボタンは既定動作を使います。X+方向は右ドラッグのリングと共通です。");
            if !s.gamepad_enabled {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "ゲームパッドは無効です。動きの設定で有効にできます。",
                );
            }
            for context in [
                RingShortcutContext::Grid,
                RingShortcutContext::ImageFullscreen,
                RingShortcutContext::VideoFullscreen,
            ] {
                ui.separator();
                ui.label(context.label());
                controls::gamepad_layout_contents(ui, context);
            }
            return;
        }
        let Some(input) = selected(state) else {
            return;
        };
        let registered = match &input {
            change::Input::Gesture(p) => state.cache.as_ref().unwrap().patterns.contains(p),
            _ => true,
        };
        ui.horizontal_wrapped(|ui| {
            ui.heading(if matches!(input, change::Input::Gesture(_)) {
                format!("ジェスチャ {}", state.input.label())
            } else {
                state.input.label()
            });
            ui.label("全部の画面で");
            if let change::Input::Gesture(p) = &input {
                if ui
                    .add_enabled(registered, egui::Button::new("描き直す…"))
                    .on_disabled_hover_text(UNREGISTERED)
                    .clicked()
                {
                    state.small = SmallWindow::GestureDraw(input_windows::gesture(
                        s,
                        state,
                        GestureUse::Redraw(p.clone()),
                    ));
                }
                if ui
                    .add_enabled(registered, egui::Button::new("削除…"))
                    .on_disabled_hover_text(UNREGISTERED)
                    .clicked()
                {
                    state.small = SmallWindow::Confirm(Confirm::Change {
                        title: format!(
                            "ジェスチャ {} を削除しますか",
                            format_mouse_gesture_pattern(p)
                        ),
                        request: change::Request::DeleteGesture(p.clone()),
                    });
                }
            }
            let request = change::Request::ResetInput(input.clone());
            let changed = change::calculate(&s.ring_shortcuts, &request, OPEN)
                .is_ok_and(|d| !d.saved.is_empty());
            let has_default = match &input {
                change::Input::Gesture(p) => RightDragContext::all().iter().any(|&c| {
                    default_gesture_profile_for_context(c)
                        .bindings
                        .iter()
                        .any(|b| b.pattern == *p)
                }),
                _ => true,
            };
            if ui
                .add_enabled(changed && has_default, egui::Button::new("既定に戻す…"))
                .on_disabled_hover_text(if !registered {
                    UNREGISTERED
                } else if !has_default {
                    "この形に既定の割り当てはありません。削除…を使います"
                } else {
                    "変わりません (今の設定と同じです)"
                })
                .clicked()
            {
                state.small = SmallWindow::Confirm(Confirm::Change {
                    title: format!("{} を全部の画面で既定に戻しますか", input_title(&input)),
                    request,
                });
            }
        });
        if !registered {
            ui.label(UNREGISTERED);
        }
        if ui.button("一覧・画像・動画をまとめて変更…").clicked() {
            state.small = SmallWindow::ActionPick(action_pick::Draft::assignment(
                s,
                model::CandidateTarget::Grouped,
                input.clone(),
            ));
        }
        if input.kind() == route::AssignmentInput::Ring && !s.gamepad_enabled {
            ui.label("ゲームパッドは無効です（動きの設定で変更可）");
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            wrapped_label(ui, 120.0, "画面");
            ui.label("行う操作");
        });
        ui.separator();
        let note_width = assignment::note_width(
            ui,
            input.kind(),
            s.gamepad_enabled,
            ui.available_width() >= 730.0,
        );
        for screen in Screen::all() {
            if screen == Screen::Erase && matches!(input, change::Input::Gesture(_)) {
                common_row(ui, s, state, &input, note_width);
            }
            if screen.is_edit() && input.kind() == route::AssignmentInput::Ring {
                if screen == Screen::Erase {
                    ui.horizontal(|ui| {
                        wrapped_label(ui, 120.0, "編集画面");
                        ui.weak("リングは使えません");
                    });
                }
                continue;
            }
            assignment_row(ui, s, state, screen, &input, note_width);
        }
    });
}
fn common_row(
    ui: &mut egui::Ui,
    s: &Settings,
    state: &mut State,
    input: &change::Input,
    note_width: f32,
) {
    let current = change::saved_value(&s.ring_shortcuts, change::Destination::EditCommon, input);
    let assigned = matches!(&current, change::SavedValue::Action(_));
    let text = match &current {
        change::SavedValue::Action(a) => row_owner::label(&a, Screen::Erase),
        _ => "なし".into(),
    };
    let reason = assignment::common_reason(
        s,
        &match &current {
            change::SavedValue::Action(a) => a.clone(),
            _ => RingActionId::None,
        },
        input.kind(),
        ui.available_width() >= 730.0,
    )
    .unwrap_or_default();
    ui.horizontal(|ui| {
        wrapped_label(ui, 120.0, "編集画面で共通");
        let width = (ui.available_width() - note_width - 78.0).max(40.0).floor();
        let color = if assigned && reason.is_empty() {
            ui.visuals().text_color()
        } else {
            ui.visuals().weak_text_color()
        };
        super::super::left_centered_label(
            ui,
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Label::new(egui::RichText::new(&text).color(color)).truncate(),
        )
        .on_hover_text(&text);
        let response = ui.button("変更…");
        super::super::access(
            &response,
            format!("変更: 編集画面で共通 / {}", state.input.label()),
        );
        if response.clicked() {
            state.small = SmallWindow::ActionPick(action_pick::Draft::assignment(
                s,
                model::CandidateTarget::EditCommon,
                input.clone(),
            ));
        }
        if !reason.is_empty() {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(reason)
                        .size(egui::TextStyle::Body.resolve(ui.style()).size - 1.0)
                        .color(ui.visuals().weak_text_color()),
                )
                .wrap_mode(egui::TextWrapMode::Extend),
            );
        }
    });
}
fn assignment_row(
    ui: &mut egui::Ui,
    s: &Settings,
    state: &mut State,
    screen: Screen,
    input: &change::Input,
    note_width: f32,
) {
    let m = as_model(input);
    let resolved = model::resolved(&s.ring_shortcuts, screen, &m, OPEN);
    let name = row_owner::inherited_label(&resolved, screen);
    let full_note =
        assignment::annotation(s, screen, &m, ui.available_width() >= 730.0).unwrap_or_default();
    let reason =
        if ui.available_width() < 730.0 && assignment::reason(s, screen, &m, false).is_none() {
            String::new()
        } else {
            full_note.clone()
        };
    let works = resolved.action != RingActionId::None
        && resolved
            .unavailable_message(screen, input.kind(), OPEN)
            .is_none()
        && super::super::right_drag::input_works(s, screen, input.kind());
    ui.horizontal(|ui| {
        wrapped_label(ui, 120.0, screen.label());
        let width = (ui.available_width() - note_width - 78.0).max(40.0).floor();
        let value_response = super::super::left_centered_label(
            ui,
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Label::new(egui::RichText::new(&name).color(if works {
                ui.visuals().text_color()
            } else {
                ui.visuals().weak_text_color()
            }))
            .truncate(),
        )
        .on_hover_text(format!("{name} {full_note}"));
        value_response
            .ctx
            .accesskit_node_builder(value_response.id, |node| {
                node.set_description(format!("{name} {full_note}"));
            });
        let change = ui.button("変更…");
        super::super::access(
            &change,
            format!("変更: {} / {}", screen.label(), state.input.label()),
        );
        if change.clicked() {
            state.small = SmallWindow::ActionPick(action_pick::Draft::assignment(
                s,
                model::CandidateTarget::Screen(screen),
                input.clone(),
            ));
        }
        if !reason.is_empty() {
            let size = egui::TextStyle::Body.resolve(ui.style()).size - 1.0;
            let note = ui.add(
                egui::Label::new(
                    egui::RichText::new(reason)
                        .size(size)
                        .color(ui.visuals().weak_text_color()),
                )
                .wrap_mode(egui::TextWrapMode::Extend),
            );
            note.ctx.accesskit_node_builder(note.id, |node| {
                node.set_label(format!("注記: {}", screen.label()))
            });
        }
    });
}
pub(super) fn as_model(i: &change::Input) -> model::Input {
    match i {
        change::Input::Button(b) => model::Input::Button(*b),
        change::Input::Ring(d) => model::Input::Ring(*d),
        change::Input::Gesture(p) => model::Input::Gesture(p.clone()),
    }
}
fn keyboard(ui: &mut egui::Ui, s: &mut Settings, state: &mut State) {
    let Some(chord) = state.inspected else {
        ui.label("キーを選ぶと、そのキーで行う操作が出ます");
        if ui.button("キーを選ぶ…").clicked() {
            inspect(state);
        }
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.heading(chord.display_name());
        if ui.button("別のキーを選ぶ…").clicked() {
            inspect(state);
        }
        if ui.button("このキーに操作を追加…").clicked() {
            state.small = SmallWindow::ActionPick(action_pick::Draft::key(s, chord));
        }
    });

    let cached = state.cache.as_ref().unwrap();
    let map = cached.keymap.clone();
    let conflicts = cached.conflicts.clone();
    let overlaps = cached.overlaps.clone();
    let owners = controls::actions_for_chord(&map, chord, None);
    if owners.is_empty() {
        ui.label("このキーを使う操作はありません");
        return;
    }
    let width = ui.available_width().floor();
    let widths = [
        120.0,
        (width * 0.30).floor(),
        60.0,
        (width - 120.0 - (width * 0.30).floor() - 60.0 - 3.0 * ui.spacing().item_spacing.x)
            .max(40.0),
    ];
    ui.horizontal(|ui| {
        for (i, text) in ["画面", "操作", "", "重なり"].iter().enumerate() {
            wrapped_label(ui, widths[i], *text);
        }
    });
    ui.separator();
    let row_height = ui
        .spacing()
        .interact_size
        .y
        .max(ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y)
        .ceil();
    for a in owners {
        let related = super::super::key_status::notices(&conflicts, a);
        let help = related
            .iter()
            .filter(|n| n.chord == chord)
            .map(|n| controls::binding_conflict_kind_help(n.kind))
            .collect::<Vec<_>>()
            .join("\n");
        let notices = related
            .into_iter()
            .filter(|n| n.chord == chord)
            .map(|n| {
                format!(
                    "{} - {}",
                    controls::binding_conflict_kind_label(n.kind),
                    n.label
                )
            })
            .collect::<Vec<_>>()
            .join("、");
        ui.horizontal_top(|ui| {
            wrapped_label(ui, widths[0], controls::key_action_context_label(a));
            let (_, rect) = ui.allocate_space(egui::vec2(widths[1], row_height));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let link = child
                .link(row_owner::key_label(a))
                .on_hover_text(row_owner::key_label(a));
            super::super::access(&link, format!("操作を開く: {}", row_owner::key_label(a)));
            if link.clicked() {
                open_action(state, a);
            }
            let (_, rect) = ui.allocate_space(egui::vec2(widths[2], row_height));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let remove = child.button("外す");
            super::super::access(
                &remove,
                format!(
                    "{} から {} を外す",
                    row_owner::key_label(a),
                    chord.display_name()
                ),
            );
            if remove.clicked() {
                let keys = change::remove_key(&s.keymap, a, chord);
                s.keymap = keys;
                state.changed();
            }
            let mut job = Vec::new();
            for part in notices.split_inclusive('、') {
                if let Some((kind, owner)) = part.split_once(" - ") {
                    job.push(format!("{kind} - "));
                    job.push(owner.to_owned());
                } else if !part.is_empty() {
                    job.push(part.to_owned());
                }
            }
            let measured = token_height(ui, &job, widths[3]);
            let (_, rect) = ui.allocate_space(egui::vec2(widths[3], row_height.max(measured)));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            if let Some(response) = token_line(&mut child, &job, ui.visuals().warn_fg_color) {
                response.on_hover_text(&help);
            }
        });
        if let Some(message) = overlaps
            .get(&(a, chord))
            .filter(|message| !message.is_empty())
        {
            ui.colored_label(ui.visuals().warn_fg_color, message);
        }
    }
}
fn token_rects(ui: &egui::Ui, chunks: &[String], width: f32) -> Vec<egui::Rect> {
    let sizes: Vec<_> = chunks
        .iter()
        .map(|text| {
            let size = ui
                .painter()
                .layout_no_wrap(
                    text.clone(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    ui.visuals().text_color(),
                )
                .size();
            egui::vec2(size.x.ceil().min(width), size.y.ceil())
        })
        .collect();
    let height = sizes.iter().map(|s| s.y).fold(
        ui.text_style_height(&egui::TextStyle::Body).ceil(),
        f32::max,
    );
    let mut pos = egui::Pos2::ZERO;
    sizes
        .iter()
        .map(|size| {
            if pos.x > 0.0 && pos.x + size.x > width {
                pos.x = 0.0;
                pos.y += height + ui.spacing().item_spacing.y;
            }
            let rect = egui::Rect::from_min_size(pos, egui::vec2(size.x, height));
            pos.x += size.x;
            rect
        })
        .collect()
}
fn token_height(ui: &egui::Ui, chunks: &[String], width: f32) -> f32 {
    token_rects(ui, chunks, width)
        .last()
        .map_or(0.0, |r| r.bottom())
}
fn token_line(
    ui: &mut egui::Ui,
    chunks: &[String],
    color: egui::Color32,
) -> Option<egui::Response> {
    let width = ui.available_width().floor();
    let rects = token_rects(ui, chunks, width);
    let height = rects.last().map_or(0.0, |r| r.bottom());
    if height == 0.0 {
        return None;
    }
    let (area, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let full = chunks.join("");
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Label, ui.is_enabled(), &full)
    });
    for (text, rect) in chunks.iter().zip(rects) {
        let mut job = egui::text::LayoutJob::simple(
            text.clone(),
            egui::TextStyle::Body.resolve(ui.style()),
            color,
            rect.width(),
        );
        job.wrap.max_rows = 1;
        let galley = ui.painter().layout_job(job);
        ui.painter()
            .galley(area.min + rect.min.to_vec2(), galley, color);
    }
    Some(response.on_hover_text(full))
}
fn inspect(state: &mut State) {
    let mut k = KeyPick::new(KeyAction::GridMinimizeWindow);
    k.purpose = KeyPurpose::Inspect;
    state.small = SmallWindow::KeyPick(k);
}
pub(super) fn input_title(input: &change::Input) -> String {
    match input {
        change::Input::Gesture(p) => format!("ジェスチャ {}", format_mouse_gesture_pattern(p)),
        change::Input::Button(b) => format!("マウスの{}", b.label()),
        change::Input::Ring(d) => format!(
            "リング {}",
            assignment::input_label(&model::Input::Ring(*d))
        ),
    }
}
pub(super) fn mode_summary(settings: &RingShortcutSettings) -> String {
    let contexts = RightDragContext::all();
    let values: Vec<_> = contexts
        .iter()
        .map(|&c| settings.right_drag_mode(c))
        .collect();
    let mut first = 0;
    let mut most = 0;
    for (i, v) in values.iter().enumerate() {
        let count = values.iter().filter(|x| *x == v).count();
        if count > most {
            most = count;
            first = i;
        }
    }
    let other = contexts
        .iter()
        .zip(&values)
        .filter(|(_, v)| **v != values[first])
        .map(|(&c, v)| format!("{}: {}", context_name(c), mode_name(v)))
        .collect::<Vec<_>>();
    if other.is_empty() {
        mode_name(&values[first]).into()
    } else {
        format!("{} ({})", mode_name(&values[first]), other.join("、"))
    }
}
pub(super) fn context_name(c: RightDragContext) -> &'static str {
    match c {
        RightDragContext::Grid => "一覧",
        RightDragContext::ImageFullscreen => "画像・ページ一覧",
        RightDragContext::VideoFullscreen => "動画・音声",
        RightDragContext::EditMode => "編集画面",
    }
}
pub(super) fn mode_name(m: &RightDragMode) -> &'static str {
    match m {
        RightDragMode::Disabled => "未使用",
        RightDragMode::MouseGesture => "ジェスチャ",
        RightDragMode::RingShortcut => "リング",
        RightDragMode::Unknown(_) => "未使用",
    }
}

pub(super) fn snapshot(scene: &str) -> snapshots::OperationScreenSnapshot {
    let mut settings = Settings::default();
    settings
        .ring_shortcuts
        .set_right_drag_mode(RightDragContext::Grid, RightDragMode::MouseGesture);
    settings.ring_shortcuts.set_right_drag_mode(
        RightDragContext::ImageFullscreen,
        RightDragMode::MouseGesture,
    );
    settings.ring_shortcuts.set_right_drag_mode(
        RightDragContext::VideoFullscreen,
        RightDragMode::RingShortcut,
    );
    let chord = Chord::key(crate::keymap::KeyName::F13);
    settings
        .keymap
        .set_override_chords(KeyAction::GridCopyPath, vec![chord]);
    settings
        .keymap
        .set_override_chords(KeyAction::GridMinimizeWindow, vec![chord]);
    if scene.contains("reset") {
        settings.ring_shortcuts = change::calculate(
            &settings.ring_shortcuts,
            &change::Request::Assign(vec![change::Assignment {
                destination: change::Destination::Screen(Screen::Grid),
                input: change::Input::Gesture(vec![MouseGestureDirection::Up]),
                choice: change::Choice::Action(RingActionId::MinimizeWindow),
            }]),
            OPEN,
        )
        .expect("reset snapshot uses an accepted grid action")
        .settings;
    }
    let mut state = State::new(&settings);
    state.tab = Tab::Input;
    state.input = if scene.contains("ring") {
        model::Input::Ring(RingDirection::Down)
    } else if scene.contains("mouse") {
        model::Input::Button(MouseButtonSlot::Back)
    } else if scene.contains("keyboard") || scene.contains("key_add") {
        model::Input::Keyboard
    } else if scene.contains("pad") {
        model::Input::Fixed
    } else {
        model::Input::Gesture(vec![MouseGestureDirection::Up])
    };
    if scene.contains("overlap") || scene.contains("key_add") {
        state.inspected = Some(chord);
    }
    if scene.contains("pick_single") {
        state.small = SmallWindow::ActionPick(action_pick::Draft::assignment(
            &settings,
            model::CandidateTarget::Screen(Screen::Image),
            change::Input::Gesture(vec![MouseGestureDirection::Up]),
        ));
    }
    if scene.contains("pick_group") {
        state.small = SmallWindow::ActionPick(action_pick::Draft::assignment(
            &settings,
            model::CandidateTarget::Grouped,
            change::Input::Gesture(vec![MouseGestureDirection::Up]),
        ));
    }
    if scene.contains("key_add") {
        state.small = SmallWindow::ActionPick(action_pick::Draft::key(&settings, chord));
    }
    if scene.contains("redraw") {
        let mut g = input_windows::gesture(
            &settings,
            &state,
            GestureUse::Redraw(vec![MouseGestureDirection::Up]),
        );
        g.pattern = vec![MouseGestureDirection::Down];
        g.points = vec![egui::pos2(80.0, 20.0), egui::pos2(80.0, 100.0)];
        state.small = SmallWindow::GestureDraw(g);
    }
    if scene.contains("new_shape") {
        state.input = model::Input::Gesture(vec![
            MouseGestureDirection::Left,
            MouseGestureDirection::Up,
            MouseGestureDirection::Right,
        ]);
    }
    if scene.contains("delete") || scene.contains("reset") {
        state.small = SmallWindow::Confirm(Confirm::Change {
            title: if scene.contains("delete") {
                "ジェスチャ ↑ を削除しますか"
            } else {
                "ジェスチャ ↑ を全部の画面で既定に戻しますか"
            }
            .into(),
            request: if scene.contains("delete") {
                change::Request::DeleteGesture(vec![MouseGestureDirection::Up])
            } else {
                change::Request::ResetInput(change::Input::Gesture(vec![MouseGestureDirection::Up]))
            },
        });
    }
    if scene.contains("right_drag") {
        state.small = SmallWindow::RightDrag(
            RightDragContext::all()
                .iter()
                .map(|&c| (c, settings.ring_shortcuts.right_drag_mode(c)))
                .collect(),
        );
    }
    state.reveal = Some(Reveal::Input(state.input.clone()));
    snapshots::OperationScreenSnapshot { settings, state }
}
